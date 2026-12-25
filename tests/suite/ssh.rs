//! `moi ssh`: SSH from anywhere through moi's own tunnel, behind Cloudflare Access (ARCHITECTURE.md
//! § SSH, § Cloudflare). Cloudflare's API is `tests/fakes/cloudflare.rs`; cloudflared's metrics and the
//! public name are handlers of the fixture host's network.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::cloudflare;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::cloudflare::pieces::{self, Account};
use cestmoi::cloudflare::tunnel;
use cestmoi::host::{FixtureHost, Host};
use cloudflare::FakeCloudflare;
use serde_json::{Value, json};

const HOSTNAME: &str = "ssh.example.com";
const METRICS: &str = "127.0.0.1:20241";
const EMAIL: &str = "owner@example.com";
const KEYS_ONLY: &str = "/etc/ssh/sshd_config.d/00-moi-keys-only.conf";
const HOST_KEY: &str =
    "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEhostkeyFAKEhostkeyFAKEhostkeyFAKEhostkey0 root@server\n";
/// A real Ed25519 public key made for these tests; its private half was thrown away.
const LAPTOP_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl laptop";

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    api: FakeCloudflare,
}

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/ssh").join(name)
}

impl Server {
    fn with(fixture: FixtureHost) -> Self {
        let fixture = Arc::new(fixture);
        let api = FakeCloudflare::new();
        api.serve(&fixture);
        Self { host: fixture.clone(), fixture, api }
    }

    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
        }
    }

    /// `moi ssh up` for [`HOSTNAME`] by the user at a terminal, who gives the address when asked.
    fn up(&self) -> (u8, String) {
        self.fixture.answer(EMAIL);
        self.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"])
    }

    fn write(&self, path: &str, text: &str, mode: u32) {
        self.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        self.host.write(Path::new(path), text.as_bytes(), mode).unwrap();
    }

    fn read(&self, path: &str) -> String {
        self.host.read_to_string(Path::new(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn secrets(&self, extra: &str) {
        let existing =
            self.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap_or_else(|_| "[secrets]\n".to_string());
        self.write("/etc/moi/secrets.toml", &format!("{existing}{extra}"), 0o600);
    }

    fn loaded(&self) -> cestmoi::config::Loaded {
        cestmoi::config::load(self.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
            .unwrap()
    }

    fn db(&self) -> cestmoi::state::db::Db {
        let state = cestmoi::state::StateDir::new(self.loaded().config.state.dir.clone());
        state.ensure(self.host.as_ref()).unwrap();
        state.open_db(self.host.as_ref()).unwrap()
    }

    /// The name of moi's tunnel for this server.
    fn tunnel(&self) -> String {
        pieces::tunnel_name(&self.loaded().config.server.name)
    }

    /// Everything an apply talks to: systemd, sshd, the connector's metrics and the public name.
    /// cloudflared is in place: its download is `a_pinned_program_…` in `tests/suite/cloudflare.rs`.
    fn world(&self) {
        self.write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
        for command in [
            "systemctl daemon-reload",
            "systemctl enable moi-tunnel.service",
            "systemctl restart moi-tunnel.service",
            "systemctl disable --now moi-tunnel.service",
            "systemctl is-active --quiet moi-tunnel.service",
            "systemctl stop moi-ssh-rollback.timer",
            "systemctl try-reload-or-restart ssh.service",
            "sshd -t",
        ] {
            self.fixture.add_command(command, 0, "");
        }
        cloudflare::serve_metrics(&self.fixture, METRICS, 4);
        cloudflare::serve_ssh_over_websocket(&self.fixture, HOSTNAME, "SSH-2.0-OpenSSH_9.6p1 Ubuntu-3ubuntu13\r\n");
    }

    fn ran(&self, start: &str) -> Vec<String> {
        self.fixture.commands_run().into_iter().filter(|c| c.starts_with(start)).collect()
    }
}

/// A server with nothing on it but an API token among its secrets, and sshd.
fn fresh(test: &str) -> Server {
    let s = Server::with(common::minimal().with_overlay(&common::scratch(test)).unwrap());
    s.secrets(&format!("cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN));
    s.write("/usr/sbin/sshd", "", 0o755);
    s.write("/etc/ssh/ssh_host_ed25519_key.pub", HOST_KEY, 0o644);
    s.write("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\nowner:x:1000:1000:Owner:/home/owner:/bin/bash\n", 0o644);
    s.host.create_dir_all(Path::new("/home/owner"), 0o755).unwrap();
    s.host.create_dir_all(Path::new("/etc/systemd/system"), 0o755).unwrap();
    s.fixture.set_env("SUDO_USER", "owner");
    s.fixture.add_command("sshd -T", 0, "port 22\npermitrootlogin prohibit-password\npasswordauthentication no\n");
    s
}

/// The atlas server, which has many containers and no `[ssh]`.
fn atlas(test: &str) -> Server {
    let s = Server::with(
        FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch(test)).unwrap(),
    );
    s.secrets(&format!("cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN));
    s.write("/etc/ssh/ssh_host_ed25519_key.pub", HOST_KEY, 0o644);
    s.fixture.set_env("SUDO_USER", "alex");
    s.fixture.add_command("sshd -T", 0, "permitrootlogin no\npasswordauthentication no\n");
    s
}

/// An account that is in use: another tunnel with rules, records, applications, policies, and
/// things whose names resemble moi's without being it.
fn full(s: &Server) -> Value {
    let other = s.api.add_tunnel(
        "homelab",
        "cloudflare",
        json!([
            { "hostname": "status.example.com", "service": "http://uptime-kuma:3001" },
            { "hostname": "*.example.com", "service": "http://traefik:80" },
            { "service": "http_status:404" },
        ]),
    );
    s.api.add_tunnel(&format!("{}-old", s.tunnel()), "cloudflare", json!([{ "service": "http_status:404" }]));
    s.api.add(json!({ "type": "CNAME", "name": "status.example.com", "content": format!("{other}.cfargotunnel.com"), "proxied": true, "ttl": 1 }));
    s.api.add(json!({ "type": "A", "name": "example.com", "content": "203.0.113.7", "proxied": true, "ttl": 1, "comment": "moi: to the tunnel of another server" }));
    let mut state = s.api.state();
    state.policies.push(json!({ "id": "FAKEpolicy-theirs", "name": "Only me", "decision": "allow", "include": [{ "email": { "email": "someone@example.net" } }], "session_duration": "24h" }));
    state.apps.push(json!({ "id": "FAKEapp-theirs", "name": "status.example.com (moi)", "domain": "status.example.org", "type": "self_hosted", "policies": [{ "id": "FAKEpolicy-theirs", "precedence": 1 }] }));
    state.apps.push(json!({ "id": "FAKEapp-wild", "name": "everything", "domain": "*.example.com", "type": "self_hosted", "policies": [{ "id": "FAKEpolicy-theirs", "precedence": 1 }] }));
    drop(state);
    s.api.everything()
}

fn changes_of(s: &Server, start: &str) -> usize {
    s.api.changes().iter().filter(|c| c.starts_with(start)).count()
}

// ------------------------------------------------------------------------------------------------ pure parts

#[test]
fn a_rule_goes_before_the_wildcards_and_the_catch_all_stays_last() {
    let rules = json!([
        { "hostname": "status.example.com", "service": "http://uptime-kuma:3001", "originRequest": { "noTLSVerify": true } },
        { "hostname": "*.example.com", "service": "http://traefik:80" },
        { "service": "http_status:404" },
    ]);
    let rules = rules.as_array().unwrap();
    let (with, changed) = pieces::with_rule(rules, HOSTNAME, "ssh://localhost:22");
    assert!(changed);
    assert_eq!(with.len(), 4);
    assert_eq!((&with[0], &with[2], &with[3]), (&rules[0], &rules[1], &rules[2]), "every other rule as it was");
    assert_eq!(with[1], json!({ "hostname": HOSTNAME, "service": "ssh://localhost:22" }));
    // there and right: nothing to do
    assert_eq!(pieces::with_rule(&with, HOSTNAME, "ssh://localhost:22"), (with.clone(), false));
    // a wildcard goes after the exact names, before the catch-all
    let (wild, _) = pieces::with_rule(&with[..1], "*.example.org", "http://localhost:80");
    assert_eq!(wild.len(), 3, "a list without a catch-all gets one");
    assert_eq!((wild[1]["hostname"].as_str(), wild[2].get("hostname")), (Some("*.example.org"), None));
    // another service: only that changes
    let mut old = with.clone();
    old[1] =
        json!({ "hostname": HOSTNAME, "service": "ssh://172.17.0.1:22", "originRequest": { "connectTimeout": 10 } });
    let (put, changed) = pieces::with_rule(&old, HOSTNAME, "ssh://localhost:22");
    assert!(changed);
    assert_eq!(
        put[1],
        json!({ "hostname": HOSTNAME, "service": "ssh://localhost:22", "originRequest": { "connectTimeout": 10 } })
    );
    // a tunnel without any rule gets the catch-all Cloudflare insists on
    let (first, _) = pieces::with_rule(&[], HOSTNAME, "ssh://localhost:22");
    assert_eq!(
        first,
        [json!({ "hostname": HOSTNAME, "service": "ssh://localhost:22" }), json!({ "service": "http_status:404" })]
    );
    assert_eq!(pieces::without_rule(&with, HOSTNAME), (rules.clone(), true));
    assert_eq!(pieces::without_rule(rules, HOSTNAME), (rules.clone(), false));
}

// ------------------------------------------------------------------------------------------------ up and down

#[test]
fn a_dry_run_on_a_fresh_account_says_everything_and_changes_nothing() {
    let s = fresh("ssh-plan-fresh");
    s.world();
    // without a terminal nobody says whose address signs in
    let (code, out) = s.moi(&["ssh", "up", "--dry-run"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("moi ssh up — ssh.example.com ("), "the name is ssh.<the one zone>: {out}");
    assert!(out.contains("  STOP    access       moi does not know yet whose e-mail address may pass the sign-in: `moi ssh up` at a terminal asks for it once"), "{out}");
    assert!(s.api.changes().is_empty() && s.fixture.asked().is_empty());
    assert!(!s.host.exists(Path::new(tunnel::UNIT)));
    // what is not a host name is refused before Cloudflare is asked anything
    let asked = s.api.state().requests.len();
    for name in ["bad name", "localhost", "https://ssh.example.com/", "ssh..example.com"] {
        let (code, out) = s.moi(&["ssh", "up", "--hostname", name, "--dry-run"]);
        assert_eq!(
            (code, out),
            (2, format!("`{name}` is not a host name: give one in your zone, like ssh.example.com"))
        );
    }
    assert_eq!(s.api.state().requests.len(), asked);
    // without a token there is no name yet, and the plan says so
    s.write("/etc/moi/secrets.toml", "[secrets]\n", 0o600);
    let (code, out) = s.moi(&["ssh", "up", "--dry-run"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.starts_with("moi ssh up — the name is not known yet (Cloudflare Tunnel, behind Cloudflare Access)\n  STOP    token        `moi ssh up` needs a Cloudflare API token"), "{out}");
}

/// With two domains in the account, `ssh up` names each choice as a whole command, never a
/// placeholder to fill in.
#[test]
fn with_two_domains_ssh_up_names_each_choice_whole() {
    let s = fresh("ssh-plan-two-zones");
    s.world();
    s.api.state().zones.push("example.org".to_string());
    let (code, out) = s.moi(&["ssh", "up", "--dry-run"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("choose with `moi ssh up --hostname ssh.example.com` or `moi ssh up --hostname ssh.example.org`"),
        "{out}"
    );
    assert!(!out.contains('<'), "{out}");
}

/// Nobody edits moi.toml: what `[ssh]` holds besides the name is chosen with `up`'s flags, written
/// into moi's own block, and a later `up` without them keeps it.
#[test]
fn ups_flags_choose_the_login_and_the_terminal_and_moi_writes_them_down() {
    let s = fresh("ssh-up-flags");
    s.world();
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let (code, out) = s.moi(&["ssh", "up", "--yes", "--no-browser", "--passwords"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("write the settings this run chose into [ssh] in moi.toml"), "{out}");
    let config = s.read("/etc/moi/moi.toml");
    assert!(config.contains("browser = false\nkeys_only = false\n"), "{config}");
    assert_eq!(config.matches("[ssh]").count(), 1, "moi's block is written again, never twice: {config}");
    // what was chosen stays: nothing to do without the flags
    let (code, out) = s.moi(&["ssh", "up", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("[ssh] is in moi.toml"), "{out}");
    // and the defaults come back with theirs
    let (code, out) = s.moi(&["ssh", "up", "--yes", "--browser", "--keys-only"]);
    assert_eq!(code, 0, "{out}");
    let config = s.read("/etc/moi/moi.toml");
    assert!(!config.contains("browser = false") && !config.contains("keys_only = false"), "{config}");
}

#[test]
fn up_on_a_fresh_account_makes_everything_in_order_and_down_removes_it_all() {
    let s = fresh("ssh-up-fresh");
    s.world();
    let before = s.api.everything();
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    common::assert_golden(&golden("up-fresh.txt"), &out);
    let name = s.tunnel();
    let made = s.api.tunnel(&name).expect("moi's tunnel");
    // the order: the tunnel, the sign-in, the rule, and the record last
    let changes = s.api.changes();
    let at =
        |what: &str| changes.iter().position(|c| c.contains(what)).unwrap_or_else(|| panic!("{what}: {changes:?}"));
    assert!(at("POST /client/v4/accounts/") == 0 && changes[0].ends_with("/cfd_tunnel"), "{changes:?}");
    assert!(at("/access/policies") < at("/access/apps"));
    assert!(at("/access/apps") < at("/configurations") && at("/configurations") < at("/dns_records"), "{changes:?}");
    assert_eq!(changes.len(), 6, "{changes:?}");
    // what is at Cloudflare
    assert_eq!(
        s.api.rules(&name),
        [json!({ "hostname": HOSTNAME, "service": "ssh://localhost:22" }), json!({ "service": "http_status:404" })]
    );
    let records = s.api.records_of(HOSTNAME);
    assert_eq!(records.len(), 1);
    assert_eq!(
        (
            records[0]["type"].as_str(),
            records[0]["content"].as_str(),
            records[0]["proxied"].as_bool(),
            records[0]["comment"].as_str()
        ),
        (
            Some("CNAME"),
            Some(format!("{}.cfargotunnel.com", made.id).as_str()),
            Some(true),
            Some(format!("moi: to the tunnel {name}").as_str())
        )
    );
    let app = s.api.app("ssh.example.com (moi)").expect("moi's application");
    let policy = s.api.state().policies[0].clone();
    assert_eq!(
        (
            app["type"].as_str(),
            app["domain"].as_str(),
            app["session_duration"].as_str(),
            &app["allowed_idps"],
            &app["auto_redirect_to_identity"]
        ),
        (Some("ssh"), Some(HOSTNAME), Some("720h"), &json!(["FAKEpin"]), &json!(true))
    );
    assert_eq!(app["policies"], json!([{ "id": policy["id"], "precedence": 1 }]));
    assert_eq!(
        (policy["name"].as_str(), policy["decision"].as_str(), &policy["include"], policy["session_duration"].as_str()),
        (Some("Only me (moi)"), Some("allow"), &json!([{ "email": { "email": EMAIL } }]), Some("720h"))
    );
    // on the machine: the secret in a file of root's and on no command line, the unit, sshd
    let secret = format!("FAKEtunnelsecret-of-{}", made.id);
    assert_eq!(s.read(tunnel::TOKEN_FILE), format!("{secret}\n"));
    assert_eq!(s.host.metadata(Path::new(tunnel::TOKEN_FILE)).unwrap().mode & 0o777, 0o600);
    let unit = s.read(tunnel::UNIT);
    assert_eq!(unit, tunnel::unit(&tunnel::PROGRAM.path(), METRICS));
    assert!(
        unit.contains("run --token-file %d/token\n")
            && unit.contains("\nDynamicUser=yes\n")
            && unit.contains("--no-autoupdate"),
        "{unit}"
    );
    assert!(!out.contains(&secret) && !out.contains(cloudflare::API_TOKEN) && !unit.contains(&secret));
    assert!(!s.fixture.commands_run().iter().any(|c| c.contains(&secret)));
    assert!(s.read(cestmoi::ssh::ACCESS_CA).starts_with("ecdsa-sha2-nistp256 AAAAFAKEca"));
    let config = s.read("/etc/moi/moi.toml");
    assert!(
        config.contains("\n[cloudflare]\ndomain = \"example.com\"\napi_token = \"secret:cloudflare_api_token\"\n"),
        "{config}"
    );
    assert!(config.contains("\n[ssh]\nhostname = \"ssh.example.com\"\n"), "{config}");

    // again: nothing to do, nothing asked, nothing changed
    let asked = s.fixture.asked().len();
    let (code, out) = s.moi(&["ssh", "up", "--yes"]);
    assert_eq!(code, 0, "{out}");
    common::assert_golden(&golden("plan-up-to-date.txt"), &out);
    assert_eq!((s.api.changes().len(), s.fixture.asked().len()), (6, asked));
    let (code, out) = s.moi(&["ssh", "status"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("  rule       ssh.example.com → ssh://localhost:22\n")
            && out.contains(&format!("  dns        CNAME → {name}\n")),
        "{out}"
    );
    assert!(out.ends_with("  everything moi has at Cloudflare: `moi cloudflare status`\n"), "{out}");
    assert!(out.contains(&format!("  program    cloudflared {}\n", tunnel::PROGRAM.version)), "{out}");
    // the release shown is the one the unit starts, not the file downloaded last
    let current = tunnel::PROGRAM.path().display().to_string();
    let older = current.replace(tunnel::PROGRAM.version, "2025.1.0");
    s.host.write(Path::new(tunnel::UNIT), unit.replace(&current, &older).as_bytes(), 0o644).unwrap();
    let (_, out) = s.moi(&["ssh", "status"]);
    assert!(out.contains("  program    cloudflared 2025.1.0\n"), "{out}");
    s.host.write(Path::new(tunnel::UNIT), unit.as_bytes(), 0o644).unwrap();

    // down: what would go, then gone, in the reverse order
    let (code, out) = s.moi(&["ssh", "down", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("  would change DNS record ssh.example.com: CNAME → the tunnel ")
            && out.contains(&format!("  would change tunnel {name}: there (id ")),
        "{out}"
    );
    assert_eq!(s.api.changes().len(), 6);
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    let changes = s.api.changes()[6..].to_vec();
    let at =
        |what: &str| changes.iter().position(|c| c.starts_with(what)).unwrap_or_else(|| panic!("{what}: {changes:?}"));
    assert!(
        at("DELETE /client/v4/zones/") < at("PUT ")
            && at("PUT ") < at(&format!("DELETE /client/v4/accounts/{}/access/apps", cloudflare::ACCOUNT)),
        "{changes:?}"
    );
    assert_eq!(s.api.everything(), before, "nothing of moi's is left, and nothing else was there");
    for gone in
        [tunnel::UNIT, tunnel::TOKEN_FILE, cestmoi::ssh::ACCESS_CA, cestmoi::ssh::ACCESS_DROP_IN, "/usr/local/lib/moi"]
    {
        assert!(!s.host.exists(Path::new(gone)), "{gone}");
    }
    assert_eq!(s.ran("systemctl disable --now moi-tunnel.service").len(), 1);
    assert!(!s.read("/etc/moi/moi.toml").contains("[ssh]"));
    assert!(pieces::Pieces::load(&s.db()) == pieces::Pieces::default());
    assert!(s.moi(&["ssh", "down"]).1.contains("nothing to remove"));

    // an `up` under one name and then under another: `down` removes both
    s.write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
    assert_eq!(s.up().0, 0);
    cloudflare::serve_ssh_over_websocket(&s.fixture, "ssh2.example.com", "SSH-2.0-OpenSSH_9.6p1\r\n");
    let (code, out) = s.moi(&["ssh", "up", "--hostname", "ssh2.example.com", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.api.rules(&name).len(), 3);
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.api.everything(), before, "{out}");

    // a record deleted by hand at Cloudflare is not removed again: `down` says nothing of it
    s.write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
    assert_eq!(s.up().0, 0);
    s.api.state().records.retain(|r| r["name"] != "ssh.example.com");
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("DNS record ssh.example.com"), "{out}");
    assert!(out.contains("tunnel "), "the rest is removed, and said: {out}");
}

#[test]
fn in_a_full_account_nothing_but_moi_s_own_is_touched() {
    let s = fresh("ssh-full-account");
    s.world();
    let before = full(&s);
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let name = s.tunnel();
    // its own tunnel, beside the others; things that only resemble moi's are not taken for it
    assert_eq!(s.api.state().tunnels.len(), 3);
    assert_eq!(s.api.rules("homelab"), before["tunnels"][0]["config"]["ingress"].as_array().unwrap().clone());
    assert_eq!(s.api.state().policies.len(), 2, "\"Only me\" of somebody else is not \"Only me (moi)\"");
    assert!(
        s.api.tunnel(&name).is_some()
            && s.api.tunnel(&format!("{name}-old")).unwrap().config == before["tunnels"][1]["config"]
    );
    // every write named something of moi's
    let own = s.api.tunnel(&name).unwrap().id;
    for change in s.api.changes() {
        let theirs =
            ["FAKEtunn-0", "FAKEpolicy-theirs", "FAKEapp-theirs", "FAKEapp-wild"].iter().any(|id| change.contains(id));
        assert!(!theirs && (!change.contains("/configurations") || change.contains(&own)), "{change}");
    }
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.api.everything(), before);
}

#[test]
fn what_the_token_lacks_is_named_in_cloudflare_s_words_and_nothing_is_made() {
    let cases = [
        ("zone", "Zone → Zone → Read"),
        ("dns", "Zone → DNS → Edit"),
        ("tunnel", "Account → Cloudflare Tunnel → Edit"),
        ("access", "Account → Access: Apps and Policies → Edit"),
        ("access_org", "Account → Access: Organizations, Identity Providers, and Groups → Edit"),
    ];
    for (lacks, named) in cases {
        let s = fresh(&format!("ssh-token-lacks-{lacks}"));
        s.world();
        s.api.state().lacks = vec![lacks];
        // at a terminal the token is asked for again, nothing is typed, and the plan stops on it
        s.fixture.answer("");
        let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
        assert_eq!(code, 1, "{lacks}: {out}");
        assert!(out.contains("  STOP    token        ") && out.contains(named), "{lacks}: {out}");
        assert!(s.api.changes().is_empty(), "{lacks}: {:?}", s.api.changes());
        // the question names what is missing in Cloudflare's words, and where to add it
        let asked = s.fixture.asked_secret();
        let flat = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(
            flat.contains(&format!("But the token lacks {named} (for ssh)"))
                && flat.contains("https://dash.cloudflare.com/profile/api-tokens"),
            "{asked:?}"
        );
    }
    // what only the backups' bucket will need stops nothing
    let s = fresh("ssh-token-lacks-later");
    s.world();
    s.api.state().lacks = vec!["r2", "analytics"];
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("for the backups' bucket it will also need Account → Workers R2 Storage → Edit and Account → Account Analytics → Read"), "{out}");
}

#[test]
fn an_empty_list_from_access_is_never_taken_for_nothing_there() {
    // the permission goes after `up`: Access now answers with empty lists, as it does a token
    // that may not look
    let s = fresh("ssh-empty-lists");
    s.world();
    assert_eq!(s.up().0, 0);
    let made = s.api.changes().len();
    s.api.state().lacks = vec!["access"];
    let loaded = s.loaded();
    let api = cestmoi::cloudflare::Api::new(&s.host, cestmoi::config::Secret::new(cloudflare::API_TOKEN.to_string()));
    let account = Account { api: &api, id: cloudflare::ACCOUNT, server: &loaded.config.server.name };
    let mut kept = pieces::Pieces::load(&s.db());
    for act in [false, true] {
        let policy = account.ensure_only_me(&mut kept, act).unwrap_err();
        assert!(
            policy.contains("Cloudflare shows this token no Access policies, as it does a token that may not see them"),
            "{policy}"
        );
        assert!(account.ensure_app(HOSTNAME, "ssh", &mut None, "p", "o", act).is_err());
    }
    assert_eq!(s.api.changes().len(), made, "no second application, no second policy");
    // the daily look says so and makes nothing either
    let report = cestmoi::cloudflare::keep(&s.host, &loaded, &s.db(), true);
    assert!(report.problems.iter().any(|p| p.contains("no Access policies")), "{report:?}");
    assert_eq!(s.api.changes().len(), made);
    let after = s.api.everything();
    assert_eq!((after["apps"].as_array().unwrap().len(), after["policies"].as_array().unwrap().len()), (1, 1));
}

#[test]
fn a_fresh_account_is_led_through_its_zero_trust_organisation() {
    let s = fresh("ssh-no-organisation");
    s.world();
    s.api.state().organisation = false;
    // nobody to ask: the steps, with the values, and that a payment method is asked for
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--dry-run"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("  STOP    access       This Cloudflare account has no Zero Trust organisation yet: make it, then run `moi ssh up` again.\n"), "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("https://dash.cloudflare.com/")
            && flat.contains("Choose the Zero Trust Free plan")
            && flat.contains("Cloudflare asks for them even for the Free plan and charges nothing for it")
            && !flat.contains("press Enter"),
        "{out}"
    );
    assert!(s.api.changes().is_empty());
    // at a terminal: Enter looks again; the second look finds it
    s.fixture.answer("");
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        s.fixture.asked().iter().filter(|q| q.contains("Press Enter when it is done")).count(),
        1,
        "Enter looked again; with nobody left at the terminal it is not asked a second time"
    );
    assert!(out.contains("no Zero Trust organisation yet: nothing was changed") && s.api.changes().is_empty(), "{out}");
    s.api.state().organisation = true;
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    // an account without the one-time PIN gets it, and keeps it
    let s = fresh("ssh-no-pin");
    s.world();
    s.api.state().sign_ins.clear();
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        out.contains("sign-in by a code sent by e-mail (one-time PIN) switched on for the account")
            && flat.contains("- Zero Trust sign-in method One-time PIN: none: the account had no way to sign in by e-mail → switched on"),
        "{out}"
    );
    let pin = s.api.state().sign_ins[0]["id"].clone();
    assert_eq!(s.api.app("ssh.example.com (moi)").unwrap()["allowed_idps"], json!([pin]));
    let (_, out) = s.moi(&["ssh", "down"]);
    assert!(
        out.contains("sign-in by a code sent by e-mail (one-time PIN) stays switched on for the Cloudflare account"),
        "{out}"
    );
    assert_eq!(s.api.state().sign_ins.len(), 1);
}

#[test]
fn with_an_empty_moi_db_moi_finds_its_own_again_and_makes_nothing_twice() {
    let s = fresh("ssh-empty-db");
    s.world();
    full(&s);
    assert_eq!(s.up().0, 0);
    let made = s.api.changes().len();
    let after_up = s.api.everything();
    s.db().unset_setting("cloudflare.pieces");
    // nobody is asked for the address: the policy at Cloudflare has it
    let (code, out) = s.moi(&["ssh", "up", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("everything is already as it should be: nothing to change"), "{out}");
    assert_eq!((s.api.changes().len(), s.api.everything()), (made, after_up));
    assert_eq!(s.fixture.asked().len(), 1, "only the first run asked for the address");
    // and `down` with an empty moi.db removes all of it
    let before = {
        let t = fresh("ssh-empty-db-baseline");
        full(&t)
    };
    s.db().unset_setting("cloudflare.pieces");
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.api.everything()["apps"], before["apps"]);
    assert_eq!(s.api.everything()["policies"], before["policies"]);
    assert_eq!(s.api.everything()["records"].as_array().unwrap().len(), 2);
    assert!(s.api.tunnel(&s.tunnel()).is_none());
}

/// A name that is in use: somebody's record, their Access application, and a rule in their tunnel.
fn in_use(test: &str) -> (Server, Value) {
    let s = fresh(test);
    s.world();
    let other = s.api.add_tunnel(
        "homelab",
        "cloudflare",
        json!([{ "hostname": HOSTNAME, "service": "ssh://172.17.0.1:22" }, { "service": "http_status:404" }]),
    );
    s.api.add(json!({ "type": "CNAME", "name": HOSTNAME, "content": format!("{other}.cfargotunnel.com"), "proxied": true, "ttl": 1 }));
    s.api.state().policies.push(
        json!({ "id": "FAKEpolicy-theirs", "name": "family", "decision": "allow", "include": [{ "everyone": {} }] }),
    );
    s.api.add_app(json!({ "name": "ssh", "domain": HOSTNAME, "type": "self_hosted", "policies": [{ "id": "FAKEpolicy-theirs", "precedence": 1 }] }));
    let before = s.api.everything();
    (s, before)
}

#[test]
fn what_sits_on_the_name_is_shown_and_replaced_only_after_a_yes() {
    let (s, before) = in_use("ssh-name-in-use");
    let shown = "ssh.example.com is in use, by something moi did not make:\n    the DNS record CNAME ssh.example.com → FAKEtunn-0001.cfargotunnel.com (proxied)\n    the Access application \"ssh\" (self_hosted)\n    the rule ssh.example.com → ssh://172.17.0.1:22 in the tunnel homelab\n";
    let other = format!("`moi ssh up --hostname ssh-{}.example.com`", s.loaded().config.server.name);
    // no terminal: `--yes` does not answer this, and nobody is asked
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains(&format!("  STOP    name         {shown}")), "{out}");
    assert!(out.contains("nothing was changed. Another name works at once: ") && out.contains(&other), "{out}");
    assert!(s.fixture.asked().is_empty(), "{:?}", s.fixture.asked());
    assert_eq!((s.api.changes(), s.api.everything()), (Vec::new(), before.clone()));
    // no: the question names what is there, what a yes does, and how it is undone
    s.fixture.answer("n");
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
    assert!(code == 1 && out.contains(&other), "{out}");
    let asked = s.fixture.asked();
    assert!(
        asked[0].starts_with("\nssh.example.com is in use at Cloudflare, by something moi did not make\n")
            && asked[0].split_whitespace().collect::<Vec<_>>().join(" ").contains(
                "the DNS record CNAME ssh.example.com → FAKEtunn-0001.cfargotunnel.com (proxied); the Access application \"ssh\""
            )
            && asked[0].contains("record.json")
            && asked[0].ends_with("Replace it with moi's? [y/N] "),
        "{asked:?}"
    );
    assert_eq!((s.api.changes(), s.api.everything()), (Vec::new(), before.clone()));
    assert!(!s.host.exists(Path::new(tunnel::UNIT)));
    // a dry run asks nobody
    let asked = s.fixture.asked().len();
    assert_eq!(s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--dry-run"]).0, 1);
    assert_eq!(s.fixture.asked().len(), asked);

    // yes: theirs goes when moi's own stands — the record changes in place, their rule goes last
    s.fixture.answer("y");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(
            "  change  name         ssh.example.com is in use; replaced, as you said, once moi's own way in works:\n"
        ),
        "{out}"
    );
    let changes = s.api.changes();
    let at =
        |what: &str| changes.iter().position(|c| c.contains(what)).unwrap_or_else(|| panic!("{what}: {changes:?}"));
    let own = s.api.tunnel(&s.tunnel()).unwrap().id;
    assert!(
        at("/cfd_tunnel") < at("DELETE /client/v4/accounts/FAKEaccount0000000000000000000001/access/apps/"),
        "moi's tunnel is connected before anything of theirs goes: {changes:?}"
    );
    assert!(at(&format!("{own}/configurations")) < at("PATCH /client/v4/zones/"), "{changes:?}");
    assert!(at("PATCH /client/v4/zones/") < at("FAKEtunn-0001/configurations"), "{changes:?}");
    assert!(
        !changes.iter().any(|c| c.starts_with("DELETE /client/v4/zones/") || c.starts_with("POST /client/v4/zones/")),
        "the name never stops resolving: {changes:?}"
    );
    assert_eq!(s.api.records_of(HOSTNAME)[0]["content"], format!("{own}.cfargotunnel.com"));
    assert_eq!(s.api.rules("homelab"), [json!({ "service": "http_status:404" })]);
    assert!(s.api.app("ssh").is_none() && s.api.app("ssh.example.com (moi)").is_some());
    // down puts nothing back
    assert_eq!(s.moi(&["ssh", "down"]).0, 0);
    assert!(s.api.records_of(HOSTNAME).is_empty() && s.api.state().apps.is_empty());
    assert_eq!(s.api.rules("homelab").len(), 1);
}

#[test]
fn a_failure_at_any_step_is_finished_by_the_next_up_and_down_leaves_nothing() {
    let steps = [
        "POST /client/v4/accounts/FAKEaccount0000000000000000000001/cfd_tunnel",
        "GET /client/v4/accounts/FAKEaccount0000000000000000000001/cfd_tunnel/FAKEtunn-moi-",
        "POST /client/v4/accounts/FAKEaccount0000000000000000000001/access/policies",
        "POST /client/v4/accounts/FAKEaccount0000000000000000000001/access/apps",
        "PUT /client/v4/accounts/",
        "POST /client/v4/zones/",
    ];
    for (n, step) in steps.iter().enumerate() {
        for finish in [true, false] {
            let s = fresh(&format!("ssh-fails-at-{n}-{finish}"));
            s.world();
            let before = s.api.everything();
            s.fixture.answer(EMAIL);
            // nothing the plan asks begins like these: the apply meets the failure
            s.api.state().fail = Some((*step).to_string());
            let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
            assert_eq!(code, 2, "{step}: {out}");
            assert!(
                out.contains(
                    "`moi ssh up` again goes on from where this stopped; `moi ssh down` removes what was made so far"
                ),
                "{step}: {out}"
            );
            assert!(s.api.state().fail.is_none(), "{step}: the failure happened");
            if finish {
                let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
                assert_eq!(code, 0, "{step}: {out}");
                let state = s.api.state();
                assert_eq!(
                    (
                        state.tunnels.iter().filter(|t| !t.deleted).count(),
                        state.apps.len(),
                        state.policies.len(),
                        state.records.len()
                    ),
                    (1, 1, 1, 1),
                    "{step}: nothing twice"
                );
            }
            let (code, out) = s.moi(&["ssh", "down"]);
            assert_eq!(code, 0, "{step}: {out}");
            assert_eq!(s.api.everything(), before, "{step}, finished: {finish}");
            assert!(!s.host.exists(Path::new(tunnel::UNIT)) && !s.host.exists(Path::new(tunnel::TOKEN_FILE)), "{step}");
        }
    }
}

#[test]
fn a_connector_that_does_not_connect_stops_the_run_before_anything_leads_to_it() {
    let s = fresh("ssh-no-connection");
    s.world();
    cloudflare::serve_metrics(&s.fixture, METRICS, 0);
    let (code, out) = s.up();
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("moi's tunnel connector (moi-tunnel.service) is not connected to Cloudflare after 60 seconds")
            && out.contains("journalctl -u moi-tunnel.service"),
        "{out}"
    );
    // the tunnel exists; no sign-in, no rule, no record
    assert_eq!(s.api.changes().len(), 1, "{:?}", s.api.changes());
    assert!(s.api.records_of(HOSTNAME).is_empty());
    assert_eq!(s.moi(&["ssh", "down"]).0, 0);
    assert!(s.api.tunnel(&s.tunnel()).is_none() && !s.host.exists(Path::new(tunnel::UNIT)));
}

#[test]
fn two_runs_at_once_take_turns_and_lose_no_rule() {
    let s = fresh("ssh-two-runs");
    s.world();
    assert_eq!(s.up().0, 0);
    let loaded = s.loaded();
    let api = cestmoi::cloudflare::Api::new(&s.host, cestmoi::config::Secret::new(cloudflare::API_TOKEN.to_string()));
    let account = Account { api: &api, id: cloudflare::ACCOUNT, server: &loaded.config.server.name };
    let id = s.api.tunnel(&s.tunnel()).unwrap().id;
    // another moi on this server holds the lock: this one waits, then says so, and writes nothing
    let writes = changes_of(&s, "PUT ");
    let held = s.host.lock(Path::new("/run/moi-cloudflare.lock")).unwrap();
    assert!(held.is_some());
    let waited = account.put_rule(s.host.as_ref(), &id, "www.example.com", "http://localhost:80", true).unwrap_err();
    assert_eq!(waited, "another moi is changing the tunnel's rules and did not finish within 30 seconds");
    assert_eq!(changes_of(&s, "PUT "), writes);
    drop(held);
    // a writer elsewhere, who read the rules before this run wrote and writes just after it: its
    // list has its own new rule and not this run's. The rules are read again, and the rule is put
    // into what is there now
    s.api.state().overwrite = Some(json!([
        { "hostname": HOSTNAME, "service": "ssh://localhost:22" },
        { "hostname": "notes.example.com", "service": "http://localhost:3000" },
        { "service": "http_status:404" },
    ]));
    assert!(account.put_rule(s.host.as_ref(), &id, "www.example.com", "http://localhost:80", true).unwrap());
    let names: Vec<String> =
        s.api.rules(&s.tunnel()).iter().map(|r| r["hostname"].as_str().unwrap_or("*").to_string()).collect();
    assert_eq!(names, [HOSTNAME, "notes.example.com", "www.example.com", "*"]);
    assert_eq!(changes_of(&s, "PUT "), writes + 2);
    // the tunnel goes only with its last rule
    assert!(account.remove_rule(s.host.as_ref(), &id, "www.example.com", true).unwrap());
    assert!(!account.remove_rule(s.host.as_ref(), &id, "www.example.com", true).unwrap());
}

// ------------------------------------------------------------------------------------------------ over the tunnel

fn archive(s: &Server) -> String {
    let mut names = s.host.read_dir(Path::new("/var/lib/moi/archive/ssh")).unwrap();
    names.sort();
    format!("/var/lib/moi/archive/ssh/{}", names.last().unwrap())
}

/// A session that came in by SSH, on a server whose name is in use by somebody's tunnel.
fn over_the_tunnel(test: &str) -> (Server, Value) {
    let (s, before) = in_use(test);
    s.fixture.set_env("SSH_CONNECTION", "127.0.0.1 50000 127.0.0.1 22");
    s.write("/usr/local/bin/moi", "", 0o755);
    s.fixture.add_command_then("systemd-run ...", 0, "");
    (s, before)
}

#[test]
fn over_the_tunnel_the_way_back_is_armed_first_and_confirm_keeps_the_change() {
    let (s, before) = over_the_tunnel("ssh-safety-confirm");
    s.fixture.answer("y");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    let dir = archive(&s);
    assert_eq!(
        s.ran("systemd-run"),
        [
            format!(
                "systemd-run --quiet --collect --unit=moi-ssh-rollback --on-active=300s /usr/local/bin/moi ssh down --rollback {dir}"
            ),
            format!(
                "systemd-run --quiet --collect --wait --unit=moi-ssh-apply /usr/local/bin/moi ssh up --hostname ssh.example.com --yes --inner {dir}"
            ),
        ]
    );
    // this process changed nothing of the way in itself: that is the unit's work
    assert_eq!((s.api.changes(), s.api.everything()), (Vec::new(), before));
    assert!(
        out.contains("Now open a NEW connection (`ssh ")
            && out.contains(
                "and run `moi ssh confirm` within 5 minutes.\nWithout it, everything is put back as it was.\n"
            ),
        "{out}"
    );

    // what the unit does, with nobody to ask: the way in, into the same record
    let asked = s.fixture.asked().len();
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes", "--inner", &dir]);
    // its output goes to the journal: only the changes, which `moi log` keeps too
    assert!(code == 0 && out.starts_with("\nWhat changed in this run (10 changes):\n"), "{out}");
    assert!(
        out.split_whitespace().collect::<Vec<_>>().join(" ").contains(
            "the Access application \"ssh\" (self_hosted): there, and not moi's → gone; because you said yes to replacing what was on ssh.example.com; the old one is in /var/lib/moi/archive/ssh/"
        ),
        "{out}"
    );
    assert_eq!(s.fixture.asked().len(), asked);
    let own = s.api.tunnel(&s.tunnel()).unwrap().id;
    assert_eq!(s.api.records_of(HOSTNAME)[0]["content"], format!("{own}.cfargotunnel.com"));
    let (_, status) = s.moi(&["ssh", "status"]);
    assert!(status.contains("waits for `moi ssh confirm`"), "{status}");

    // from a new connection
    let (_, out) = s.moi(&["ssh", "confirm"]);
    assert!(out.starts_with("kept: the change stays as it is\n"), "{out}");
    assert!(out.contains("moi-ssh-rollback"), "the timer's end is a change too: {out}");
    assert_eq!(s.ran("systemctl stop moi-ssh-rollback.timer").len(), 1);
    assert_eq!(s.moi(&["ssh", "confirm"]).1, "nothing waits for confirmation: no change made over SSH is pending\n");
    assert_eq!(s.api.records_of(HOSTNAME)[0]["content"], format!("{own}.cfargotunnel.com"));
}

#[test]
fn without_a_confirmation_the_timer_puts_back_what_was_replaced_and_removes_what_was_made() {
    let (s, before) = over_the_tunnel("ssh-safety-rollback");
    s.fixture.answer("y");
    assert_eq!(s.up().0, 0);
    let dir = archive(&s);
    assert_eq!(s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes", "--inner", &dir]).0, 0);
    assert!(s.api.app("ssh").is_none() && s.api.rules("homelab").len() == 1);

    // the timer fires
    let (code, out) = s.moi(&["ssh", "down", "--rollback", &dir]);
    assert_eq!(code, 0, "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let why = "because a change made over SSH was not confirmed in time (`moi ssh confirm`), so it is undone";
    assert!(
        flat.contains(&format!("- the DNS record CNAME ssh.example.com → FAKEtunn-0001.cfargotunnel.com (proxied): moi's, for ssh.example.com → put back as it was; {why}")),
        "{out}"
    );
    assert!(flat.contains(&format!("ssh.example.com → ssh://172.17.0.1:22; {why}")), "{out}");
    let after = s.api.everything();
    let record = &after["records"][0];
    assert_eq!(
        (&record["id"], &record["content"], &record["proxied"]),
        (&before["records"][0]["id"], &before["records"][0]["content"], &json!(true))
    );
    assert_eq!(after["tunnels"], before["tunnels"], "their rule is where it was, moi's tunnel is gone");
    assert_eq!(after["policies"], before["policies"]);
    let app = s.api.app("ssh").expect("their application is back");
    assert_eq!(
        (&app["domain"], &app["type"], &app["policies"]),
        (&json!(HOSTNAME), &json!("self_hosted"), &before["apps"][0]["policies"])
    );
    assert_eq!(after["apps"].as_array().unwrap().len(), 1);
    assert!(!s.host.exists(Path::new(tunnel::UNIT)) && !s.host.exists(Path::new(cestmoi::ssh::ACCESS_CA)));
    assert_eq!(s.moi(&["ssh", "confirm"]).1, "nothing waits for confirmation: no change made over SSH is pending\n");
    // a second firing does nothing
    let changes = s.api.changes().len();
    assert_eq!(s.moi(&["ssh", "down", "--rollback", &dir]).0, 0);
    assert_eq!(s.api.changes().len(), changes);
}

#[test]
fn when_the_way_back_cannot_be_armed_nothing_is_changed() {
    let (s, before) = in_use("ssh-safety-no-timer");
    s.fixture.set_env("SSH_CONNECTION", "127.0.0.1 50000 127.0.0.1 22");
    s.write("/usr/local/bin/moi", "", 0o755);
    s.fixture.add_command_then("systemd-run ...", 1, "");
    s.fixture.answer("y");
    let (code, out) = s.up();
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("nothing was changed: you are connected through the way in this changes, and moi changes it only with a way back, but systemd-run could not schedule the automatic rollback"), "{out}");
    assert_eq!((s.api.changes(), s.api.everything()), (Vec::new(), before));
}

#[test]
fn at_the_console_or_for_a_first_setup_no_timer_is_needed() {
    // over SSH, but the name leads nowhere yet: nothing this session could have come in by changes
    let s = fresh("ssh-safety-first");
    s.world();
    s.fixture.set_env("SSH_CONNECTION", "203.0.113.9 50000 192.0.2.10 22");
    assert_eq!(s.up().0, 0);
    assert!(s.ran("systemd-run").is_empty());
    // down through the tunnel itself ends the session: the name is typed
    s.fixture.set_env("SSH_CONNECTION", "127.0.0.1 50000 127.0.0.1 22");
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("nothing was removed: this session came in through ssh.example.com"), "{out}");
    assert_eq!(s.api.records_of(HOSTNAME).len(), 1);
    // at a terminal the name is typed
    s.fixture.answer("no");
    assert_eq!(s.moi(&["ssh", "down"]).0, 2);
    assert!(
        s.fixture
            .asked()
            .last()
            .unwrap()
            .contains("You are connected through ssh.example.com, the way in this removes"),
        "{:?}",
        s.fixture.asked()
    );
    assert_eq!(s.api.records_of(HOSTNAME).len(), 1);
    s.fixture.answer(HOSTNAME);
    assert_eq!(s.moi(&["ssh", "down"]).0, 0);
    assert!(s.api.records_of(HOSTNAME).is_empty());
}

// ------------------------------------------------------------------------------------------------ sshd

const PASSWORDS_ON: &str = "port 22\npermitrootlogin prohibit-password\npubkeyauthentication yes\npasswordauthentication yes\nkbdinteractiveauthentication no\nauthorizedkeysfile .ssh/authorized_keys .ssh/authorized_keys2\nauthenticationmethods any\n";

/// A server whose sshd takes passwords, and stops when moi's file tells it to.
fn with_passwords(test: &str) -> Server {
    let s = fresh(test);
    s.world();
    s.fixture.add_command("sshd -T", 0, PASSWORDS_ON);
    let host = s.fixture.clone();
    s.fixture.on_command(
        "sshd -t",
        Arc::new(move || {
            let passwords = if host.exists(Path::new(KEYS_ONLY)) { "no" } else { "yes" };
            host.add_command(
                "sshd -T",
                0,
                &PASSWORDS_ON.replace("passwordauthentication yes", &format!("passwordauthentication {passwords}")),
            );
        }),
    );
    s
}

fn reloads(s: &Server) -> usize {
    s.fixture.commands_run().iter().filter(|c| c.contains("try-reload-or-restart")).count()
}

#[test]
fn up_turns_password_logins_off_once_a_key_may_log_in_and_down_keeps_them_off_unless_told() {
    let s = with_passwords("ssh-passwords");
    // no key yet: that would lock the user out, so it is said and the rest is done
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("  note    sshd         sshd accepts passwords (PasswordAuthentication is not `no`) — not turned off: no key may log in as owner yet, and without passwords nobody could: on this server, moi ssh connect prints the command for your computer"),
        "{out}"
    );
    assert!(!s.host.exists(Path::new(KEYS_ONLY)));
    // a key for one command only is no way in either
    s.write("/home/owner/.ssh/authorized_keys", &format!("command=\"backup\" {LAPTOP_KEY}\n"), 0o600);
    assert!(s.moi(&["ssh", "up", "--dry-run"]).1.contains("not turned off: no key may log in as owner"));
    s.host.remove_file(Path::new("/home/owner/.ssh/authorized_keys")).unwrap();

    assert_eq!(s.moi(&["ssh", "authorize", LAPTOP_KEY]).0, 0);
    let (code, out) = s.moi(&["ssh", "up", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  change  sshd         turn password logins off for every user (/etc/ssh/sshd_config.d/00-moi-keys-only.conf; "), "{out}");
    assert!(!s.host.exists(Path::new(KEYS_ONLY)), "a dry run writes nothing");
    let before = reloads(&s);
    let (code, out) = s.moi(&["ssh", "up", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("- sshd: password logins (/etc/ssh/sshd_config.d/00-moi-keys-only.conf):"),
        "{out}"
    );
    let text = s.read(KEYS_ONLY);
    assert!(text.ends_with("\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n"), "{text}");
    assert_eq!(reloads(&s), before + 1);
    // again: nothing to do
    let (code, out) = s.moi(&["ssh", "up", "--yes"]);
    assert!(code == 0 && out.contains("  ok      sshd         keys only: no password logins"), "{out}");
    assert_eq!(reloads(&s), before + 1);

    // down removes the way in; passwords stay off unless the user says otherwise
    s.fixture.answer("");
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked().last().unwrap().ends_with("Turn password logins on again? [y/N] "));
    assert!(out.contains("sshd stays on keys only: `moi ssh down` asks again whether to turn passwords on"), "{out}");
    assert!(!out.contains("sudo"), "{out}");
    assert!(s.host.exists(Path::new(KEYS_ONLY)));
    // … and with a yes they are on again (cloudflared went with the tunnel: in place again)
    s.write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
    assert_eq!(s.up().0, 0);
    s.fixture.answer("y");
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.split_whitespace().collect::<Vec<_>>().join(" ").contains(
            "- sshd: password logins (/etc/ssh/sshd_config.d/00-moi-keys-only.conf): keys only → passwords accepted"
        ),
        "{out}"
    );
    assert!(!s.host.exists(Path::new(KEYS_ONLY)));
}

#[test]
fn password_logins_stay_where_turning_them_off_is_not_moi_s_to_do() {
    let s = with_passwords("ssh-passwords-kept");
    assert_eq!(s.moi(&["ssh", "authorize", LAPTOP_KEY]).0, 0);
    assert_eq!(s.up().0, 0);
    s.host.remove_file(Path::new(KEYS_ONLY)).unwrap();
    let sshd = |from: &str, to: &str| s.fixture.add_command("sshd -T", 0, &PASSWORDS_ON.replace(from, to));
    let plan = || s.moi(&["ssh", "up", "--dry-run"]).1;
    sshd("authenticationmethods any", "authenticationmethods publickey,keyboard-interactive");
    assert!(plan().contains("not turned off: AuthenticationMethods asks for a combination of its own"), "{}", plan());
    sshd("pubkeyauthentication yes", "pubkeyauthentication no");
    assert!(plan().contains("not turned off: PubkeyAuthentication is `no`"));
    sshd(".ssh/authorized_keys .ssh/authorized_keys2", "/etc/ssh/keys/%u");
    assert!(plan().contains("not turned off: keys are read from /etc/ssh/keys/%u"));
    // PAM's questions take a password too
    sshd(
        "passwordauthentication yes\nkbdinteractiveauthentication no",
        "passwordauthentication no\nkbdinteractiveauthentication yes",
    );
    assert!(plan().contains("change  sshd         turn password logins off"));
    // the user wants them
    sshd("", "");
    let config = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &config.replace("[ssh]\n", "[ssh]\nkeys_only = false\n"), 0o644);
    assert!(
        plan().contains("left as it is (`moi ssh up --passwords` chose so; `moi ssh up --keys-only` turns them off)"),
        "{}",
        plan()
    );
}

#[test]
fn a_file_that_does_not_turn_passwords_off_is_taken_away_again() {
    let s = fresh("ssh-passwords-refused");
    s.world();
    assert_eq!(s.moi(&["ssh", "authorize", LAPTOP_KEY]).0, 0);
    // sshd_config does not read the directory: the answer stays the same
    s.fixture.add_command("sshd -T", 0, PASSWORDS_ON);
    let (code, out) = s.up();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("✗ password logins are still on: another setting of sshd's wins"), "{out}");
    assert!(!s.host.exists(Path::new(KEYS_ONLY)));
    // a configuration sshd refuses is never loaded
    let reloaded = reloads(&s);
    s.fixture.add_command("sshd -t", 255, "");
    let (code, out) = s.moi(&["ssh", "up", "--yes"]);
    assert!(code == 1 && out.contains("password logins are still on: `sshd -t` failed"), "{out}");
    assert!(!s.host.exists(Path::new(KEYS_ONLY)));
    assert_eq!(reloads(&s), reloaded);
}

#[test]
fn the_terminal_in_the_browser_needs_a_user_of_that_name_and_leaves_the_owner_s_sshd_alone() {
    // the address signs in as `me`, which is nobody here: a second name of the user's account
    let s = fresh("ssh-browser-alias");
    s.world();
    s.fixture.add_command("useradd -o -u 1000 -g 1000 -d /home/owner -M -s /bin/bash -c owner, signing in through Cloudflare Access (moi) me", 0, "");
    s.fixture.add_command("passwd -q -l me", 0, "");
    s.fixture.answer("me@example.com");
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("where me@example.com logs in as me, a second name made for the account owner"), "{out}");
    assert!(
        out.split_whitespace().collect::<Vec<_>>().join(" ").contains(
            "- user name me (a second name of owner: the same account, the same home): none: /etc/passwd has no user me → me, with owner's id 1000, its password locked"
        ),
        "{out}"
    );
    assert_eq!(s.ran("useradd").len(), 1);
    assert_eq!(s.api.app("ssh.example.com (moi)").unwrap()["type"], "ssh");
    // `moi ssh status` names the second name and why it is there
    let passwd = s.host.read_to_string(Path::new("/etc/passwd")).unwrap();
    s.write(
        "/etc/passwd",
        &format!("{passwd}me:x:1000:1000:owner, signing in through Cloudflare Access (moi):/home/owner:/bin/bash\n"),
        0o644,
    );
    let (_, status) = s.moi(&["ssh", "status"]);
    assert!(
        status.contains("  account    Cloudflare's sign-in logs in as me, a second name moi made for your account (the same user); `moi ssh down` removes it"),
        "{status}"
    );
    // another name of the same account, without moi's mark, is named too, as not moi's, which `moi ssh
    // down` leaves
    let passwd = s.host.read_to_string(Path::new("/etc/passwd")).unwrap();
    s.write("/etc/passwd", &format!("{passwd}owner.alex:x:1000:1000:owner:/home/owner:/bin/bash\n"), 0o644);
    let (_, status) = s.moi(&["ssh", "status"]);
    assert!(
        status.contains("  account    owner.alex: another name of your account (the same id and home), not made by moi; `moi ssh down` leaves it"),
        "{status}"
    );
    // sshd trusts another certificate authority already: the sign-in stands, without a terminal
    let s = fresh("ssh-browser-owner-ca");
    s.world();
    s.fixture.add_command("sshd -T", 0, "passwordauthentication no\ntrustedusercakeys /etc/ssh/company-ca.pub\n");
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  note    access       sshd trusts certificates from /etc/ssh/company-ca.pub already: moi leaves sshd's certificates as they are, so no terminal in the browser"), "{out}");
    assert_eq!(s.api.app("ssh.example.com (moi)").unwrap()["type"], "self_hosted");
    assert!(!s.host.exists(Path::new(cestmoi::ssh::ACCESS_DROP_IN)));
    // a configuration sshd refuses goes again
    let s = fresh("ssh-browser-refused");
    s.world();
    s.fixture.add_command("sshd -t", 255, "");
    let (code, out) = s.up();
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("✗ the terminal in the browser is not on: `sshd -t` failed"), "{out}");
    assert!(
        !s.host.exists(Path::new(cestmoi::ssh::ACCESS_DROP_IN)) && !s.host.exists(Path::new(cestmoi::ssh::ACCESS_CA))
    );
}

// ------------------------------------------------------------------------------------------------ the browser's session

const SESSION: &str = cestmoi::ssh::session::SCRIPT;
const DROP_IN: &str = cestmoi::ssh::ACCESS_DROP_IN;
const LIST: &str = "runuser -u owner -- tmux -L moi-browser list-sessions -F #{session_created} #{window_activity} #{session_activity} #{session_attached} #{pane_current_command}";

/// A server where the browser signs in as `me`, a second name moi has made already.
fn with_a_second_name(test: &str) -> Server {
    let s = fresh(test);
    s.world();
    s.write("/usr/local/bin/moi", "", 0o755);
    let passwd = s.read("/etc/passwd");
    s.write(
        "/etc/passwd",
        &format!("{passwd}me:x:1000:1000:owner, signing in through Cloudflare Access (moi):/home/owner:/bin/bash\n"),
        0o644,
    );
    s.fixture.answer("me@example.com");
    s
}

fn up_as_me(s: &Server, flags: &[&str]) -> (u8, String) {
    s.moi(&[&["ssh", "up", "--hostname", HOSTNAME, "--yes"], flags].concat())
}

#[test]
fn the_browser_s_terminal_keeps_its_session_and_no_other_login_is_touched() {
    let s = with_a_second_name("ssh-session");
    s.write("/usr/bin/tmux", "", 0o755);
    let (code, out) = up_as_me(&s, &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  change  session      the terminal in the browser keeps its session: a refresh, a closed tab or another device comes back to it"), "{out}");
    // the settings: for the second name alone, and closed again behind it
    let settings: Vec<String> =
        s.read(DROP_IN).lines().filter(|l| !l.starts_with('#')).map(|l| l.trim().to_string()).collect();
    assert_eq!(
        settings,
        [
            &format!("TrustedUserCAKeys {}", cestmoi::ssh::ACCESS_CA),
            "Match User me",
            &format!("ForceCommand /bin/sh {SESSION}"),
            "Match all"
        ]
    );
    // the script: the session, and a terminal all the same where it cannot be had
    let script = s.read(SESSION);
    assert!(script.contains("/usr/local/bin/moi ssh session && exit 0\nfi\nexec \"$shell\" -l\n"), "{script}");
    assert_eq!(s.host.metadata(Path::new(SESSION)).unwrap().mode & 0o777, 0o755);
    // again: nothing to do
    let reloaded = reloads(&s);
    let (code, out) = up_as_me(&s, &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  ok      session ") && out.contains("nothing to change"), "{out}");
    assert_eq!(reloads(&s), reloaded);

    // off, which is written down and stays, and on again
    let (code, out) = up_as_me(&s, &["--no-lasting-session"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("no longer keeps its session: switched off"), "{out}");
    assert!(!s.read(DROP_IN).contains("ForceCommand") && s.read(DROP_IN).contains("TrustedUserCAKeys"));
    assert!(!s.host.exists(Path::new(SESSION)));
    assert!(s.read("/etc/moi/moi.toml").contains("\nlasting_session = false\n"));
    let (code, out) = up_as_me(&s, &[]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  note    session      each opening of the terminal in the browser is a new session: switched off ([ssh] lasting_session = false)"), "{out}");
    let (code, out) = up_as_me(&s, &["--lasting-session"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.read(DROP_IN).contains("Match User me\n") && s.host.exists(Path::new(SESSION)), "{out}");
    assert!(!s.read("/etc/moi/moi.toml").contains("lasting_session"));

    // a configuration sshd refuses is taken back, and the terminal that worked goes on
    let (_, _) = up_as_me(&s, &["--no-lasting-session"]);
    let worked = s.read(DROP_IN);
    s.fixture.add_command("sshd -t", 255, "");
    let (code, out) = up_as_me(&s, &["--lasting-session"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains(
            "✗ the terminal in the browser stays as it was, without the change to its session: `sshd -t` failed"
        ),
        "{out}"
    );
    assert_eq!(s.read(DROP_IN), worked);
    assert!(!s.host.exists(Path::new(SESSION)));
    s.fixture.add_command("sshd -t", 0, "");
    let (_, _) = up_as_me(&s, &["--lasting-session"]);
    assert!(s.host.exists(Path::new(SESSION)));

    // `down` takes it away with the rest
    s.fixture.add_command("userdel -f me", 0, "");
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert!([SESSION, DROP_IN, cestmoi::ssh::ACCESS_CA].iter().all(|path| !s.host.exists(Path::new(path))), "{out}");
}

#[test]
fn where_no_session_can_be_kept_the_terminal_opens_as_before_and_the_reason_is_said() {
    // the browser signs in with a name moi did not make: whoever logs in with it keeps their shell
    let s = fresh("ssh-session-own-name");
    s.world();
    s.write("/usr/local/bin/moi", "", 0o755);
    s.write("/usr/bin/tmux", "", 0o755);
    let (code, out) = s.up();
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("  note    session      each opening of the terminal in the browser is a new session: it signs in as owner, a name moi did not make for it"), "{out}");
    assert!(!s.read(DROP_IN).contains("Match") && !s.host.exists(Path::new(SESSION)));

    // a system moi installs nothing on, without tmux
    let s = with_a_second_name("ssh-session-no-tmux");
    let (code, out) = up_as_me(&s, &[]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("each opening of the terminal in the browser is a new session: tmux is not installed"),
        "{out}"
    );
    assert!(!s.read(DROP_IN).contains("ForceCommand"));
    let (_, status) = s.moi(&["ssh", "status"]);
    assert!(
        status.contains(
            "  session    each opening of the terminal in the browser is a new session: tmux is not installed"
        ),
        "{status}"
    );

    // systemd ends what is left running: the last word on it counts
    s.write("/usr/bin/tmux", "", 0o755);
    s.write("/etc/systemd/logind.conf", "[Login]\n#KillUserProcesses=no\nKillUserProcesses=no\n", 0o644);
    s.write("/etc/systemd/logind.conf.d/50-tidy.conf", "[Login]\nKillUserProcesses=yes\n", 0o644);
    let (_, out) = up_as_me(&s, &[]);
    assert!(
        out.contains("systemd ends what a user left running at logout here (KillUserProcesses=yes in logind.conf)"),
        "{out}"
    );
    s.write("/etc/systemd/logind.conf.d/90-mine.conf", "[Login]\nKillUserProcesses=no\n", 0o644);
    let (_, status) = s.moi(&["ssh", "status"]);
    assert!(status.contains("a new session: `moi ssh up` makes it last"), "{status}");
    let (_, out) = up_as_me(&s, &[]);
    assert!(out.contains("  change  session "), "{out}");
}

#[test]
fn tmux_is_installed_with_the_plan_and_its_failure_leaves_a_terminal() {
    let debian = |test: &str| {
        let s = with_a_second_name(test);
        s.write("/etc/os-release", "ID=debian\nVERSION_ID=\"13\"\nPRETTY_NAME=\"Debian GNU/Linux 13\"\n", 0o644);
        s.write("/usr/bin/apt-get", "", 0o755);
        s
    };
    let s = debian("ssh-session-install-fails");
    // the package manager fails: the terminal is on, without a session, and the reason is said
    let (code, out) = up_as_me(&s, &[]);
    assert_eq!(code, 0, "{out}");
    let line = out.lines().find(|l| l.contains("  session ")).unwrap_or_else(|| panic!("{out}"));
    assert!(line.contains("; tmux, which keeps it, is installed: ") && line.ends_with(" tmux"), "{line}");
    let install: Vec<String> =
        line.rsplit_once("is installed: ").unwrap().1.split("; then ").map(str::to_string).collect();
    assert!(out.contains("a terminal in the browser: open https://ssh.example.com/"), "{out}");
    assert!(
        out.contains(
            "each opening of the terminal in the browser is a new session, because tmux could not be installed: "
        ),
        "{out}"
    );
    assert!(s.read(DROP_IN).contains("TrustedUserCAKeys") && !s.read(DROP_IN).contains("ForceCommand"));
    // and where it works
    let s = debian("ssh-session-install");
    for command in &install {
        s.fixture.add_command(command, 0, "");
    }
    let (code, out) = up_as_me(&s, &[]);
    assert_eq!(code, 0, "{out}");
    assert!(s.read(DROP_IN).contains("ForceCommand"), "{out}");
    assert!(out.contains("a refresh or a closed tab comes back to the same session"), "{out}");
}

#[test]
fn status_shows_the_browser_s_session_and_says_when_nobody_used_it_for_days() {
    let s = with_a_second_name("ssh-session-status");
    s.write("/usr/bin/tmux", "", 0o755);
    let (code, out) = up_as_me(&s, &[]);
    assert_eq!(code, 0, "{out}");
    let status = || s.moi(&["ssh", "status"]).1;
    s.fixture.add_command(LIST, 1, "");
    assert!(
        status().contains("  session    the terminal in the browser comes back to its session; none is open now"),
        "{}",
        status()
    );
    let now = s.host.now().duration_since(std::time::UNIX_EPOCH).unwrap().as_secs();
    s.fixture.add_command(LIST, 0, &format!("{} {} {} 1 cargo\n", now - 7200, now - 5, now - 60));
    let shown = status();
    assert!(
        shown.contains("the terminal in the browser keeps one since ")
            && shown.contains(", with cargo in it, open in a browser now\n"),
        "{shown}"
    );
    s.fixture.add_command(LIST, 0, &format!("{} {} {} 0 bash\n", now - 900_000, now - 4 * 86_400 - 5, now - 800_000));
    assert!(
        status().contains("with bash in it, unused for 4 days (`exit` in it ends it; moi never does)"),
        "{}",
        status()
    );
    let (_, json) = s.moi(&["--json", "ssh", "status"]);
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["status"]["session"]["on"], true);
    assert_eq!(json["status"]["session"]["open"]["runs"], "bash");
    assert!(json["status"]["session"].get("line").is_none(), "the line is for people: {json}");
    // tmux went away since
    s.host.remove_file(Path::new("/usr/bin/tmux")).unwrap();
    assert!(
        status()
            .contains(". The next one does not last: tmux, which keeps it, is gone (`moi ssh up` installs it again)"),
        "{}",
        status()
    );
}

/// tmux's side of the conversation, up to the first picture.
fn answers(state: &str, above: &str, under: &str, screen: &str) -> Vec<String> {
    answers_to(0, state, above, under, screen)
}

/// The same, to a later asking for the whole session.
fn answers_to(turn: u32, state: &str, above: &str, under: &str, screen: &str) -> Vec<String> {
    let block = |n: u32, text: &str| -> Vec<String> {
        let mut lines = vec![format!("%begin 1766500000 {n} 1")];
        lines.extend(text.lines().map(str::to_string));
        lines.push(format!("%end 1766500000 {n} 1"));
        lines
    };
    [
        block(1, ""),
        vec!["%session-changed $0 browser".to_string(), r"%extended-output %0 0 : too early".to_string()],
        block(2, ""),
        block(3, ""),
        block(4, &format!("moi-state {turn} {state}")),
        block(5, above),
        block(6, under),
        block(7, screen),
    ]
    .concat()
}

fn hear(client: &mut cestmoi::ssh::session::Client, lines: &[String]) -> (String, String) {
    let (mut show, mut tell) = (Vec::new(), String::new());
    for line in lines {
        let heard = client.heard(line.as_bytes());
        show.extend(heard.show);
        tell.push_str(&heard.tell);
    }
    (String::from_utf8_lossy(&show).into_owned(), tell)
}

#[test]
fn what_the_session_prints_and_what_is_typed_pass_byte_for_byte() {
    use cestmoi::ssh::session::Client;
    let (mut client, ask) = Client::new((80, 24));
    assert!(ask.starts_with("refresh-client -C 80,24\nrefresh-client -f pause-after=1\ndisplay-message -p -t =browser: 'moi-state 0 #{pane_id} "), "{ask}");
    assert!(!client.ready());
    // a new session draws nothing: what the login said stays on the screen
    let (show, _) = hear(&mut client, &answers("%0 0 0 0 0 0 0 1 0 0 1 0 0 0 0 0 0 23 ", "", "", ""));
    assert_eq!(show, "");
    assert!(client.ready());
    // every byte, tmux's escapes undone; another pane's are nobody's
    let printed = |text: &str| vec![format!("%extended-output %0 3 : {text}"), "%output %7 not here".to_string()];
    let (show, _) = hear(&mut client, &printed(r"\033[31mred\033[0m \134 : é\015\012"));
    assert_eq!(show, "\x1b[31mred\x1b[0m \\ : é\r\n");
    // a question to the terminal is tmux's to answer, also when it comes in two parts
    let (show, _) = hear(&mut client, &printed(r"a\033[6nb\033[cc\033[>0qd\033[18te\033[2"));
    assert_eq!(show, "abcde");
    let (show, _) = hear(&mut client, &printed(r"5;80Hf\033[8;5;10tg\033[1 qh"));
    assert_eq!(show, "\x1b[25;80Hf\x1b[8;5;10tg\x1b[1 qh");
    // that pasted text is marked is kept with the pane, for the next time
    let (show, tell) = hear(&mut client, &printed(r"\033[?2004h$ "));
    assert_eq!((show.as_str(), tell.as_str()), ("\x1b[?2004h$ ", "set-option -p -t %0 @moi_paste 1\n"));
    // typed: as it came, long pastes in parts
    assert_eq!(client.typed("\x02é\r".as_bytes()), "send-keys -t %0 -H 02 c3 a9 0d\n");
    assert_eq!(client.typed(&[b'x'; 450]).lines().count(), 3);
    // another size is passed on; nothing was drawn by its place, so nothing is drawn again
    assert_eq!(client.resized((80, 24), true), None);
    assert_eq!(client.resized((100, 30), true).as_deref(), Some("refresh-client -C 100,30\n"));
    assert_eq!(client.resized((0, 0), true), None, "a terminal that says no size");
    assert!(client.heard(b"%exit").over);
}

#[test]
fn on_coming_back_the_session_is_drawn_as_it_was() {
    use cestmoi::ssh::session::Client;
    // a shell: the lines above go where the browser scrolls back to
    let (mut client, _) = Client::new((80, 4));
    let (show, _) = hear(&mut client, &answers("%0 2 2 1 0 0 0 1 0 0 1 0 0 0 0 0 0 3 1", "one\ntwo", "", "three\n$ "));
    assert_eq!(
        show,
        "one\x1b[0m\r\ntwo\x1b[0m\r\n\r\n\r\n\r\n\x1b[H\x1b[J\x1b[1;1Hthree\x1b[0m\x1b[2;1H$ \x1b[0m\x1b[2;3H\x1b[?2004h"
    );
    // a full-screen program with the mouse and no cursor: the shell's screen lies under it
    let (mut client, _) = Client::new((80, 4));
    let (show, _) =
        hear(&mut client, &answers("%0 0 0 3 1 5 1 0 1 0 1 0 0 1 0 1 0 2 0", "", "$ less\nunder", "page\n\n\n:"));
    assert_eq!(
        show,
        "\r\n\r\n\r\n\x1b[H\x1b[J\x1b[1;1H$ less\x1b[0m\x1b[2;1Hunder\x1b[0m\x1b[2;6H\x1b[?1049h\x1b[H\x1b[J\x1b[1;1Hpage\x1b[0m\x1b[4;1H:\x1b[0m\x1b[4;1H\x1b7\x1b[1;3r\x1b8\x1b[?1h\x1b[?1002h\x1b[?1006h\x1b[?25l"
    );
    // what is on the screen is never taken for tmux's own words
    let (mut client, _) = Client::new((80, 4));
    let (show, _) =
        hear(&mut client, &answers("%0 0 0 2 0 0 0 1 0 0 1 0 0 0 0 0 0 3 0", "", "", "%exit\n%output %0 x"));
    assert!(show.contains("%exit") && show.contains("%output %0 x") && client.ready(), "{show:?}");

    // a browser too slow for what is printed: tmux gives up the rest, and all of it is drawn again
    let (show, tell) = hear(&mut client, &["%pause %0".to_string()]);
    assert_eq!(show, "");
    assert!(tell.starts_with("refresh-client -A '%0:continue'\ndisplay-message -p "), "{tell}");
    assert!(client.ready(), "keys still reach the program");
    assert_eq!(client.typed(b"\x03"), "send-keys -t %0 -H 03\n");
    let (show, _) = hear(&mut client, &answers_to(1, "%0 1 0 1 0 0 0 1 0 0 1 0 0 0 0 0 0 3 0", "last", "", "$"));
    assert!(show.contains("\x1b[H\x1b[J\x1b[3Jlast\x1b[0m\r\n"), "{show:?}");
}

/// What a terminal of `rows` rows holds after `bytes`: the lines above its screen, and the screen. It
/// knows what moi draws with.
fn on_a_terminal(rows: usize, bytes: &str) -> (Vec<String>, Vec<String>) {
    let (mut above, mut screen, mut row) = (Vec::new(), vec![String::new(); rows], 0);
    let mut rest = bytes;
    while let Some(c) = rest.chars().next() {
        rest = &rest[c.len_utf8()..];
        match c {
            '\n' if row + 1 == rows => {
                above.push(screen.remove(0));
                screen.push(String::new());
            }
            '\n' => row += 1,
            '\r' => {}
            '\x1b' if rest.starts_with('[') => {
                let end = rest.find(|c: char| c.is_ascii_alphabetic()).unwrap();
                match (&rest[1..end], &rest[end..=end]) {
                    (at, "H") => row = at.split(';').next().and_then(|n| n.parse().ok()).unwrap_or(1) - 1,
                    ("", "J") => screen[row..].fill(String::new()),
                    ("3", "J") => above.clear(),
                    _ => {}
                }
                rest = &rest[end + 1..];
            }
            '\x1b' => rest = &rest[1..],
            c => screen[row].push(c),
        }
    }
    (above, screen)
}

/// A page connects with a size it assumes and says its own once it is laid out, often while the session
/// is asked for or just drawn. Whenever that is, no line is lost on it.
#[test]
fn a_page_that_says_its_size_late_loses_no_line() {
    use cestmoi::ssh::session::Client;
    let lines = |from: u32, to: u32| (from..=to).map(|n| format!("line {n}")).collect::<Vec<_>>().join("\n");
    // at 4 rows: 6 lines above the screen; at 8 rows: 2 of them
    let small = ("%0 6 0 3 0 0 0 1 0 0 1 0 0 0 0 0 0 3 0", lines(1, 6), lines(7, 10));
    let large = ("%0 2 0 7 0 0 0 1 0 0 1 0 0 0 0 0 0 7 0", lines(1, 2), lines(3, 10));
    let whole = |shown: &str| {
        let (above, screen) = on_a_terminal(8, shown);
        [above, screen].concat().join("\n")
    };

    // the size comes while tmux answers: what it says of the old one is not drawn
    let old = answers(small.0, &small.1, "", &small.2);
    for heard in 0..old.len() {
        let (mut client, _) = Client::new((80, 4));
        let (first, _) = hear(&mut client, &old[..heard]);
        let tell = client.resized((80, 8), true).unwrap();
        assert!(tell.starts_with("refresh-client -C 80,8\ndisplay-message -p -t =browser: 'moi-state 1 "), "{tell}");
        let (late, _) = hear(&mut client, &old[heard..]);
        assert_eq!((first.as_str(), late.as_str()), ("", ""), "after {heard} lines");
        let (show, _) = hear(&mut client, &answers_to(1, large.0, &large.1, "", &large.2));
        assert_eq!(whole(&show), lines(1, 10), "after {heard} lines");
        assert!(client.ready());
    }

    // it comes after the session was drawn, on a page that had its size before the server heard of it
    let (mut client, _) = Client::new((80, 4));
    let (mut show, _) = hear(&mut client, &old);
    assert_ne!(whole(&show), lines(1, 10), "drawn for 4 rows on a terminal of 8");
    let tell = client.resized((80, 8), true).unwrap();
    assert!(tell.contains("moi-state 1 ") && client.ready(), "{tell}");
    show += &hear(&mut client, &answers_to(1, large.0, &large.1, "", &large.2)).0;
    assert_eq!(whole(&show), lines(1, 10));
    // later, the window's own changes of size leave what is on it to the browser
    assert_eq!(client.resized((80, 6), false).as_deref(), Some("refresh-client -C 80,6\n"));
}

/// The loop over real pipes: a tmux that never answers, one that ends at once, and one that ends after
/// the session was shown.
#[test]
fn a_tmux_that_gives_no_session_leaves_the_terminal_to_the_shell() {
    use cestmoi::host::{Pipes, RawTerminal};
    let run = |said: String| {
        // a terminal nobody types at and nobody closes
        let (quiet, held) = std::io::pipe().unwrap();
        let (mut shown, screen) = std::io::pipe().unwrap();
        let terminal = RawTerminal {
            read: Box::new(quiet),
            write: Box::new(screen),
            size: Box::new(|| (80, 24)),
            restore: Box::new(()),
        };
        let pipes =
            Pipes { read: Box::new(std::io::Cursor::new(said)), write: Box::new(Vec::new()), child: Box::new(()) };
        let ended = cestmoi::ssh::session::show(terminal, pipes);
        let mut text = String::new();
        std::io::Read::read_to_string(&mut shown, &mut text).unwrap();
        drop(held);
        (ended, text)
    };
    let (ended, shown) = run("%begin 1 1 0\nno server\n%error 1 1 0\n%exit\n".to_string());
    assert!(ended.is_err() && shown.is_empty(), "{ended:?} {shown:?}");
    assert!(run(String::new()).0.is_err());
    let mut said = answers("%0 0 0 0 0 0 0 1 0 0 1 0 0 0 0 0 0 23 0", "", "", "").join("\n");
    said.push_str("\n%output %0 bye\\015\\012\n%exit\n");
    assert_eq!(run(said), (Ok(true), "bye\r\n".to_string()));
}

// ------------------------------------------------------------------------------------------------ the client side

#[test]
fn connect_prints_the_one_command_for_a_computer() {
    let s = atlas("ssh-connect");
    s.write(
        "/etc/moi/moi.toml",
        &format!("{}\n[ssh]\nhostname = \"{HOSTNAME}\"\nuser = \"owner\"\n", s.read("/etc/moi/moi.toml")),
        0o644,
    );
    let (code, out) = s.moi(&["ssh", "connect"]);
    assert_eq!(code, 0, "{out}");
    common::assert_golden(&golden("connect.txt"), &out);
    // only public values; the computer's client is Cloudflare's own
    assert!(out.contains("\nHost atlas\n  HostName ssh.example.com\n  User owner\n  ProxyCommand $cf access ssh --hostname %h\n  UserKnownHostsFile ~/.ssh/known_hosts_atlas\n  StrictHostKeyChecking yes\n  ServerAliveInterval 15\n  ServerAliveCountMax 3\n  SendEnv COLORTERM\nMatch all\n"), "{out}");
    assert!(out.contains("printf '%s\\n' 'ssh.example.com ssh-ed25519 AAAAC3"), "{out}");
    assert!(!out.contains("root@server") && !out.contains("FAKEcloudflare"), "{out}");
    assert!(s.api.state().requests.is_empty(), "Cloudflare is not asked");
    // Windows has no command: its steps end in their own words, and pin the server's key as the
    // command does, never by typing yes
    let windows = out.split("On Windows").nth(1).unwrap_or_else(|| panic!("{out}"));
    let flat = windows.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(!flat.contains("the command ends with") && !flat.contains("the line the command printed last"), "{flat}");
    assert!(!flat.contains("type yes"), "{flat}");
    assert!(
        flat.contains("notepad $env:USERPROFILE\\.ssh\\known_hosts_atlas ssh.example.com ssh-ed25519 AAAAC3"),
        "{flat}"
    );
    assert!(flat.contains("UserKnownHostsFile ~/.ssh/known_hosts_atlas StrictHostKeyChecking yes"), "{flat}");

    // what it does on a computer: run with a home of its own (in the test's scratch directory) and
    // a stand-in for cloudflared; a ~/.ssh/config that is a link stays one, and a second run
    // changes nothing
    let command = out.split("\n\n").next().unwrap().to_string();
    let home = common::scratch("ssh-connect-home");
    let bin = home.join("bin");
    std::fs::create_dir_all(home.join(".ssh")).unwrap();
    std::fs::create_dir_all(&bin).unwrap();
    std::fs::write(bin.join("cloudflared"), "#!/bin/sh\nexit 0\n").unwrap();
    std::fs::set_permissions(bin.join("cloudflared"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    // a stand-in for ssh too (the real one reads the home of the account, not $HOME): like an ssh
    // that is not Apple's, it refuses a file that holds `UseKeychain`, for every host
    std::fs::write(
        bin.join("ssh"),
        "#!/bin/sh\nn=$(grep -n UseKeychain \"$HOME/.ssh/config\" | head -1 | cut -d: -f1)\n[ -z \"$n\" ] && exit 0\necho \"$HOME/.ssh/config: line $n: Bad configuration option: usekeychain\" >&2\nexit 255\n",
    )
    .unwrap();
    std::fs::set_permissions(bin.join("ssh"), std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    std::fs::write(home.join("dotfiles-ssh-config"), "Compression yes\nHost *\n  ServerAliveInterval 30\n").unwrap();
    std::os::unix::fs::symlink(home.join("dotfiles-ssh-config"), home.join(".ssh/config")).unwrap();
    let run = || {
        let done = std::process::Command::new("sh")
            .arg("-c")
            .arg(&command)
            .env("HOME", &home)
            .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
            .output()
            .unwrap();
        assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
        String::from_utf8(done.stdout).unwrap()
    };
    // a computer without a key gets one, and is told the one line that lets it in, its key written out
    let said = run();
    let key = std::fs::read_to_string(home.join(".ssh/id_ed25519.pub")).unwrap();
    assert_eq!(
        said,
        format!(
            "Done. Connect with: ssh atlas\nIf this computer is not let in yet, run this on the server, then ssh atlas here:\n  moi ssh authorize '{}'\n",
            key.trim_end()
        )
    );
    let first = std::fs::read_to_string(home.join(".ssh/config")).unwrap();
    assert!(
        first.starts_with("# >>> moi ssh atlas\nHost atlas\n")
            && first.ends_with("Match all\n# <<< moi ssh atlas\nCompression yes\nHost *\n  ServerAliveInterval 30\n"),
        "{first}"
    );
    // cloudflared by its full path: a program started outside a shell has no Homebrew in its PATH
    assert!(
        first.contains(&format!("\n  ProxyCommand {}/cloudflared access ssh --hostname %h\n", bin.display())),
        "{first}"
    );
    assert!(std::fs::symlink_metadata(home.join(".ssh/config")).unwrap().file_type().is_symlink());
    let pinned = std::fs::read_to_string(home.join(".ssh/known_hosts_atlas")).unwrap();
    assert!(pinned.starts_with("ssh.example.com ssh-ed25519 AAAAC3") && pinned.lines().count() == 1, "{pinned}");
    assert_eq!(run(), said, "the key it made is used again");
    assert_eq!(std::fs::read_to_string(home.join(".ssh/config")).unwrap(), first);
    assert!(!home.join(".ssh/config.moi-new").exists() && !home.join(".ssh/config.moi-was").exists());
    // the command asks ssh whether it still reads the file. With a line in it that this ssh refuses
    // (another entry's, of Apple's ssh alone), the file is put back as it was and ssh's own words are
    // shown
    let refused = format!("Host other\n  UseKeychain yes\n{first}");
    std::fs::write(home.join("dotfiles-ssh-config"), &refused).unwrap();
    let done = std::process::Command::new("sh")
        .arg("-c")
        .arg(&command)
        .env("HOME", &home)
        .env("PATH", format!("{}:/usr/bin:/bin", bin.display()))
        .output()
        .unwrap();
    let said_why = String::from_utf8_lossy(&done.stderr).to_string();
    assert!(!done.status.success() && done.stdout.is_empty(), "{said_why}");
    assert!(
        said_why.starts_with(
            "ssh does not read ~/.ssh/config with moi's entry in it, so the file was put back as it was. It said:\n"
        ) && said_why.contains("Bad configuration option: usekeychain\n")
            && said_why.ends_with("then paste this command again.\n"),
        "{said_why}"
    );
    assert_eq!(std::fs::read_to_string(home.join(".ssh/config")).unwrap(), refused);
    assert!(!home.join(".ssh/config.moi-new").exists() && !home.join(".ssh/config.moi-was").exists());
    std::fs::write(home.join("dotfiles-ssh-config"), &first).unwrap();
    // the undo is a command to paste too, which takes out exactly what this wrote
    let undo =
        out.split("(the key, if it made one, stays).\n").nth(1).expect("the undo command").trim_end().to_string();
    assert!(undo.starts_with('(') && undo.ends_with(')'), "{undo}");
    let done = std::process::Command::new("sh").arg("-c").arg(&undo).env("HOME", &home).output().unwrap();
    assert!(done.status.success(), "{}", String::from_utf8_lossy(&done.stderr));
    assert_eq!(String::from_utf8_lossy(&done.stdout), "Removed: ssh atlas no longer goes to this server from here\n");
    assert_eq!(
        std::fs::read_to_string(home.join(".ssh/config")).unwrap(),
        "Compression yes\nHost *\n  ServerAliveInterval 30\n"
    );
    assert!(std::fs::symlink_metadata(home.join(".ssh/config")).unwrap().file_type().is_symlink());
    assert!(!home.join(".ssh/known_hosts_atlas").exists() && home.join(".ssh/id_ed25519").exists());
    // without cloudflared: it says what to install and writes nothing (the subshell ends, not the terminal)
    let bare = common::scratch("ssh-connect-bare");
    let done = std::process::Command::new("sh")
        .arg("-c")
        .arg(format!("{command}\necho still-here"))
        .env("HOME", &bare)
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert!(String::from_utf8_lossy(&done.stderr).contains("First install cloudflared"), "{done:?}");
    assert_eq!(String::from_utf8_lossy(&done.stdout), "still-here\n");
    assert!(!bare.join(".ssh").exists());
}

#[test]
fn authorize_appends_a_valid_key_once_with_the_right_modes_and_owner() {
    let s = fresh("ssh-authorize");
    let (code, out) = s.moi(&["ssh", "authorize", LAPTOP_KEY, "--name", "work laptop"]);
    // the change is shown by its record: whose keys, what was added, and how to undo it
    assert_eq!(code, 0, "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("- the keys that may log in as owner (~owner/.ssh/authorized_keys): the keys already there → the key work laptop may log in too; because you ran `moi ssh authorize`; undo:"),
        "{out}"
    );
    let file = Path::new("/home/owner/.ssh/authorized_keys");
    assert_eq!(
        s.read("/home/owner/.ssh/authorized_keys"),
        "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOMqqnkVzrm0SdG6UOoqKLsabgH5C9okWi0dh2l9GKJl work laptop\n"
    );
    let (file_meta, dir_meta) = (s.host.metadata(file).unwrap(), s.host.metadata(file.parent().unwrap()).unwrap());
    assert_eq!((file_meta.mode, file_meta.uid, file_meta.gid), (0o600, 1000, 1000));
    assert_eq!((dir_meta.mode, dir_meta.uid), (0o700, 1000));
    // again, under another name: nothing changes
    let (code, out) = s.moi(&["ssh", "authorize", LAPTOP_KEY, "--name", "again"]);
    assert_eq!((code, out.as_str()), (0, "that key is already allowed to log in as owner: nothing was changed\n"));
    assert_eq!(s.read("/home/owner/.ssh/authorized_keys").lines().count(), 1);
    // from a file, keeping its comment; next to a key that was there
    s.write("/home/owner/second.pub", "ecdsa-sha2-nistp256 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTYAAABBBFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKE0= phone\n", 0o644);
    assert!(s.moi(&["ssh", "authorize", "/home/owner/second.pub"]).1.contains("→ the key phone may log in too;"));
    assert_eq!(s.read("/home/owner/.ssh/authorized_keys").lines().count(), 2);
    // what is not a key is refused, and says why
    // (put together here so that the repository's secret scan has nothing to find)
    let private_key_line = format!("-----BEGIN OPENSSH {} KEY-----", "PRIVATE");
    for (bad, why) in [
        (private_key_line.as_str(), "is not a key type moi accepts"),
        ("ssh-dss AAAAB3NzaC1kc3MAAACBAFAKE comment", "is not a key type moi accepts"),
        ("ssh-ed25519 not-base64!! x", "the key itself is not base64"),
        (
            "ssh-ed25519 AAAAE2VjZHNhLXNoYTItbmlzdHAyNTYAAAAIbmlzdHAyNTY= x",
            "does not match the type written in front of it",
        ),
        ("ssh-ed25519", "a public key line looks like"),
    ] {
        let (code, out) = s.moi(&["ssh", "authorize", "--", bad]);
        assert_eq!(code, 2, "{bad}");
        assert!(out.contains(why), "{bad}: {out}");
    }
    assert_eq!(s.read("/home/owner/.ssh/authorized_keys").lines().count(), 2);
    // the fingerprints, never the keys, are what status and the records show
    let keys = cestmoi::ssh::authorized_keys(s.host.as_ref(), "owner");
    assert_eq!(keys[0], ("SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU".to_string(), "work laptop".to_string()));
}

// ------------------------------------------------------------------------------------------------ health

#[test]
fn the_health_messages_are_what_the_check_will_say() {
    use cestmoi::ssh::{self, health};
    let s = fresh("ssh-health");
    s.world();
    assert_eq!(s.up().0, 0);
    let settings = ssh::settings(s.host.as_ref(), &s.loaded()).unwrap();
    assert_eq!(
        health(&s.host, &settings, false),
        (true, "SSH tunnel up: 4 edge connections (ssh.example.com)".to_string())
    );
    let (up, message) = health(&s.host, &settings, true);
    assert!(
        up && message.starts_with("SSH tunnel up: 4 edge connections (ssh.example.com), handshake ")
            && message.ends_with(" ms"),
        "{message}"
    );
    // what answers is not an SSH server
    cloudflare::serve_ssh_over_websocket(&s.fixture, HOSTNAME, "HTTP/1.1 400 Bad Request\r\n");
    assert_eq!(health(&s.host, &settings, true), (false, "SSH tunnel down: public handshake failed (banner: what answers is not an SSH server (\"HTTP/1.1 400 Bad Request\"))".to_string()));
    // the edge answers, but not with a WebSocket
    let handler: cestmoi::host::HttpHandler =
        Arc::new(|_, _| b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n".to_vec());
    s.fixture.set_http_at(&format!("{HOSTNAME}:443"), handler);
    assert_eq!(
        health(&s.host, &settings, true),
        (
            false,
            "SSH tunnel down: public handshake failed (websocket: answered 502 instead of switching protocols)"
                .to_string()
        )
    );
    // Cloudflare Access in front of the name: the tunnel answers with its sign-in, which the client's
    // `cloudflared access ssh` goes through; that is up, and said
    let handler: cestmoi::host::HttpHandler = Arc::new(|_, _| {
        b"HTTP/1.1 302 Found\r\nLocation: https://team.cloudflareaccess.com/cdn-cgi/access/login/ssh.example.com?kid=FAKE\r\nContent-Length: 0\r\n\r\n".to_vec()
    });
    s.fixture.set_http_at(&format!("{HOSTNAME}:443"), handler);
    assert_eq!(
        health(&s.host, &settings, true),
        (true, "SSH tunnel up: 4 edge connections (ssh.example.com), behind Cloudflare Access".to_string())
    );
    // another redirect is not that
    let handler: cestmoi::host::HttpHandler =
        Arc::new(|_, _| b"HTTP/1.1 302 Found\r\nLocation: https://example.com/\r\nContent-Length: 0\r\n\r\n".to_vec());
    s.fixture.set_http_at(&format!("{HOSTNAME}:443"), handler);
    assert!(!health(&s.host, &settings, true).0, "another redirect is not Access");
    cloudflare::serve_metrics(&s.fixture, METRICS, 0);
    assert_eq!(health(&s.host, &settings, true), (false, "SSH tunnel down: no edge connections".to_string()));
    let handler: cestmoi::host::HttpHandler =
        Arc::new(|_, _| b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec());
    s.fixture.set_http_at(METRICS, handler);
    assert_eq!(
        health(&s.host, &settings, false),
        (false, "SSH tunnel down: metrics not answering (HTTP 404 without a connection count)".to_string())
    );
    s.fixture.add_command("systemctl is-active --quiet moi-tunnel.service", 3, "");
    assert_eq!(health(&s.host, &settings, true), (false, "SSH tunnel down: cloudflared not running".to_string()));
    let (code, out) = s.moi(&["ssh", "status"]);
    assert_eq!(code, 1);
    assert!(out.contains("  ✗ SSH tunnel down: cloudflared not running\n"), "{out}");
}

// ------------------------------------------------------------------------------------------------ records

/// atlas after `moi ssh up`.
fn set_up(test: &str) -> Server {
    let s = atlas(test);
    s.world();
    s.write("/home/alex/.ssh/authorized_keys", &format!("{LAPTOP_KEY}\n"), 0o600);
    s.fixture.answer("alex@example.com");
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
    assert_eq!(code, 0, "{out}");
    s
}

#[test]
fn the_ssh_check_runs_with_the_others_and_looks_from_outside_every_quarter_of_an_hour() {
    use cestmoi::checks::{self, Mode};
    let s = set_up("ssh-check");
    let config = Arc::new(s.loaded().config);
    let check = checks::enabled(&config).into_iter().find(|c| c.name() == "ssh").expect("[ssh] switches the check on");
    assert_eq!(
        (
            check.interval(&config).as_secs(),
            check.monitor(&config).as_deref(),
            checks::journal_tag(&check.name()).as_str()
        ),
        (300, Some("SSH Tunnel"), "moi-check-ssh")
    );

    // count the looks from outside
    let looks = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let counter = looks.clone();
    let handler: cestmoi::host::HttpHandler = Arc::new(move |_, _| {
        counter.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        let banner = "SSH-2.0-OpenSSH_9.6\r\n";
        let mut out = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\n\r\n".to_vec();
        out.extend([0x82, u8::try_from(banner.len()).unwrap()]);
        out.extend(banner.as_bytes());
        out
    });
    s.fixture.set_http_at(&format!("{HOSTNAME}:443"), handler);
    let db = s.db();
    let changes = s.api.changes().len();
    let run = || checks::run(&s.host, &config, &db, &check, Mode::Record).unwrap();
    let first = run();
    assert!(
        first.message.starts_with("SSH tunnel up: 4 edge connections (ssh.example.com), handshake ")
            && first.message.ends_with(" ms"),
        "{}",
        first.message
    );
    s.fixture.advance(std::time::Duration::from_secs(300));
    assert_eq!(run().message, "SSH tunnel up: 4 edge connections (ssh.example.com)");
    s.fixture.advance(std::time::Duration::from_secs(300));
    assert_eq!(run().message, "SSH tunnel up: 4 edge connections (ssh.example.com)");
    assert_eq!(looks.load(std::sync::atomic::Ordering::SeqCst), 1, "two runs in between did not look from outside");
    s.fixture.advance(std::time::Duration::from_secs(300));
    assert!(run().message.contains("handshake"));
    assert_eq!(looks.load(std::sync::atomic::Ordering::SeqCst), 2);

    // a look that fails is remembered until the next one
    let handler: cestmoi::host::HttpHandler = Arc::new(|_, _| b"HTTP/1.1 530 X\r\nContent-Length: 0\r\n\r\n".to_vec());
    s.fixture.set_http_at(&format!("{HOSTNAME}:443"), handler);
    s.fixture.advance(std::time::Duration::from_secs(900));
    let failed = run();
    assert_eq!(
        (failed.status.as_str(), failed.message.as_str()),
        ("down", "SSH tunnel down: public handshake failed (websocket: answered 530 instead of switching protocols)")
    );
    s.fixture.advance(std::time::Duration::from_secs(300));
    assert_eq!(run().message, failed.message, "the connector is connected, but nobody gets through");
    // by hand: the whole look, every time, and on the command line
    let (code, out) = s.moi(&["check", "ssh"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("SSH tunnel down: public handshake failed"), "{out}");
    // the connector gone
    s.fixture.add_command("systemctl is-active --quiet moi-tunnel.service", 3, "");
    assert_eq!(run().message, "SSH tunnel down: cloudflared not running");
    // the check changes nothing, and asks Cloudflare nothing
    assert_eq!(s.api.changes().len(), changes);
}

#[test]
fn snapshot_context_and_audit_describe_the_way_in_without_a_secret() {
    let s = set_up("ssh-records");
    let asked = s.api.state().requests.len();
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert_eq!(s.api.state().requests.len(), asked, "a snapshot does not ask Cloudflare");
    let access = s.read("/var/lib/moi/state/snapshot/ssh/access.json");
    common::assert_golden(&golden("access.json"), &access);
    // fingerprints and comments, never a key; no token, no secret, not the address that signs in
    assert!(
        access.contains("SHA256:+DiY3wvvV6TuJJhbpZisF/zLDA0zPMSvHdkr4UvCOqU")
            && !access.contains("AAAAC3NzaC1lZDI1NTE5AAAAIOMq"),
        "{access}"
    );
    assert_eq!(s.read("/var/lib/moi/state/volatile/ssh-connector.txt"), "moi-tunnel.service unknown\n");
    // the tunnel's secret is in /etc/moi and in no copy of it
    let secret = s.read(tunnel::TOKEN_FILE);
    let mut seen = 0;
    let mut dirs = vec![PathBuf::from("/var/lib/moi")];
    while let Some(dir) = dirs.pop() {
        for name in s.host.read_dir(&dir).unwrap_or_default() {
            let path = dir.join(&name);
            assert_ne!(name, "tunnel-token", "{}", path.display());
            if s.host.metadata(&path).is_ok_and(|m| m.kind == cestmoi::host::FileKind::Dir) {
                dirs.push(path);
            } else if let Ok(text) = s.host.read(&path) {
                seen += 1;
                let text = String::from_utf8_lossy(&text);
                // the API token is where every secret is: secrets.toml, and the copy of it the bundle encrypts
                let token = name != "secrets.toml" && text.contains(cloudflare::API_TOKEN);
                assert!(!text.contains(secret.trim()) && !token, "{}", path.display());
                // the address that signs in is in moi.db, and in nothing that is shown or shared
                assert!(name == "moi.db" || !text.contains("alex@example.com"), "{}", path.display());
            }
        }
    }
    assert!(seen > 20, "{seen} files looked at");

    let context = s.read("/var/lib/moi/state/CONTEXT.md");
    let block: String = context
        .split("### SSH access\n")
        .nth(1)
        .expect("an SSH access block")
        .split("\n## ")
        .next()
        .unwrap()
        .to_string();
    common::assert_golden(&golden("context-ssh-access.md"), &block);
    assert!(
        block.contains("`ssh atlas` (user `alex`)") && block.contains("`ssh.example.com` → `ssh://localhost:22`"),
        "{block}"
    );

    // the audit: fine as it is …
    s.moi(&["audit"]);
    let audit = s.read("/var/lib/moi/state/audit.md");
    assert!(audit.contains("sshd at ssh.example.com takes public keys only; 1 keys may log in"), "{audit}");
    // … and an entry when sshd would take a password at a public name
    s.fixture.add_command("sshd -T", 0, "permitrootlogin yes\npasswordauthentication yes\n");
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert_eq!(s.moi(&["audit"]).0, 1);
    let audit = s.read("/var/lib/moi/state/audit.md");
    let section: String = audit.split("SSH from outside").nth(1).unwrap().split("\n## ").next().unwrap().to_string();
    common::assert_golden(&golden("audit-ssh.md"), &section);
}

#[test]
fn a_server_without_ssh_configured_records_nothing_of_it() {
    let s = atlas("ssh-records-absent");
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert!(!s.host.exists(Path::new("/var/lib/moi/state/snapshot/ssh")));
    assert!(!s.read("/var/lib/moi/state/CONTEXT.md").contains("SSH access"));
    let (code, out) = s.moi(&["check", "ssh"]);
    assert_eq!(code, 2, "{out}");
    assert!(s.api.state().requests.is_empty());
}

#[test]
fn a_rebuild_connects_the_tunnel_from_the_new_machine_and_says_when_the_old_one_still_serves_it() {
    // the old server made everything; at Cloudflare it is all still there
    let old = fresh("ssh-restore-old");
    old.world();
    assert_eq!(old.up().0, 0);
    let name = old.tunnel();
    // the new machine: nothing but the bundle, and an empty moi.db
    let s = Server { api: old.api.clone(), ..fresh("ssh-restore") };
    s.api.serve(&s.fixture);
    s.world();
    s.write("/etc/moi/secrets.toml", "[secrets]\n", 0o600);
    let bundle = "/root/moi-bundle";
    s.host.create_dir_all(&Path::new(bundle).join("var/lib/moi/state/snapshot"), 0o700).unwrap();
    s.write(&format!("{bundle}/etc/moi/moi.toml"), &old.read("/etc/moi/moi.toml"), 0o644);
    s.write(&format!("{bundle}/etc/moi/secrets.toml"), &old.read("/etc/moi/secrets.toml"), 0o600);
    let made = s.api.changes().len();
    // the old server is still on
    s.api.state().tunnels[0].connectors = vec![
        json!({ "id": "FAKEconnector", "version": "2026.12.0", "conns": [{ "origin_ip": "198.51.100.7", "colo_name": "FRA" }] }),
    ];

    let (code, out) = s.moi(&["restore", "--bundle", bundle, "--only", "ssh", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("==> phase: ssh — "), "{out}");
    assert!(out.contains(&format!("the tunnel {name} is still served from 198.51.100.7 (cloudflared 2026.12.0): that is the old server. Switch it off")), "{out}");
    assert!(
        out.contains(&format!("    ok      tunnel       {name} ("))
            && out.contains("    ok      dns          DNS record ssh.example.com → the tunnel"),
        "{out}"
    );
    assert!(
        out.contains("    [dry-run] moi ssh up --yes; then the look from outside through the public name"),
        "{out}"
    );
    assert!(!s.host.exists(Path::new(tunnel::UNIT)));

    s.api.state().tunnels[0].connectors.clear();
    let (code, out) = s.moi(&["restore", "--bundle", bundle, "--only", "ssh", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("still served from"), "{out}");
    assert!(
        out.split_whitespace().collect::<Vec<_>>().join(" ").contains(
            "- service moi-tunnel.service (/etc/systemd/system/moi-tunnel.service): none → cloudflared 2026.12.0 enabled at boot and running, 4 connections to Cloudflare"
        ) && out.contains("an SSH server answers at https://ssh.example.com/"),
        "{out}"
    );
    assert!(out.contains("` works again"), "{out}");
    assert!(s.host.exists(Path::new(tunnel::UNIT)) && s.host.exists(Path::new(cestmoi::ssh::ACCESS_DROP_IN)));
    // everything at Cloudflare was found by its marks and was right: nothing was made or rewritten
    assert_eq!(s.api.changes().len(), made, "{:?}", s.api.changes());
    // the phase comes after config and before the stacks: it does not wait for Docker
    let phases: Vec<&str> = cestmoi::restore::PHASES.iter().map(|(name, _)| *name).collect();
    let at = |name: &str| phases.iter().position(|p| *p == name).unwrap();
    assert!(at("config") < at("ssh") && at("ssh") < at("docker"));
}

/// Without `[ssh]`, moi's tunnel for the public names alone: the moi.db that came back with the data
/// names it, and the rebuild brings its connector back at once rather than at the daemon's daily look.
#[test]
fn a_rebuild_brings_back_the_connector_of_a_tunnel_made_for_the_public_names_alone() {
    let old = fresh("ssh-restore-names-old");
    old.world();
    assert_eq!(old.up().0, 0);
    let name = old.tunnel();
    let mut kept = pieces::Pieces::load(&old.db());
    kept.routes.clear();
    // the new machine: the bundle with a configuration without [ssh], and the old moi.db's tunnel
    let s = Server { api: old.api.clone(), ..fresh("ssh-restore-names") };
    s.api.serve(&s.fixture);
    // cloudflared is in place, as in the other tests: its download is `tests/suite/cloudflare.rs`'s
    s.world();
    let bundle = "/root/moi-bundle";
    s.host.create_dir_all(&Path::new(bundle).join("var/lib/moi/state/snapshot"), 0o700).unwrap();
    s.write(&format!("{bundle}/etc/moi/moi.toml"), &s.read("/etc/moi/moi.toml"), 0o644);
    s.write(&format!("{bundle}/etc/moi/secrets.toml"), &s.read("/etc/moi/secrets.toml"), 0o600);
    // as a moi.db that came back whole: a record of its own here, not one loaded from another database
    let kept: pieces::Pieces = serde_json::from_value(serde_json::to_value(&kept).unwrap()).unwrap();
    kept.save(&s.db());
    let made = s.api.changes().len();

    let (code, out) = s.moi(&["restore", "--bundle", bundle, "--only", "ssh", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(&format!("    [dry-run] the tunnel {name}'s connector here, with its secret and cloudflared ")),
        "{out}"
    );
    assert!(!s.host.exists(Path::new(tunnel::UNIT)));

    let (code, out) = s.moi(&["restore", "--bundle", bundle, "--only", "ssh", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(&format!("✓ the tunnel {name} and its connector moi-tunnel.service as on the old server")),
        "{out}"
    );
    assert!(s.host.exists(Path::new(tunnel::UNIT)) && tunnel::PROGRAM.installed(s.host.as_ref()), "{out}");
    assert_eq!(s.read(tunnel::TOKEN_FILE).trim(), format!("FAKEtunnelsecret-of-{}", kept.tunnel.unwrap()));
    assert_eq!(s.api.changes().len(), made, "nothing at Cloudflare is made twice: {:?}", s.api.changes());
}

/// On a server where the terminal in the browser is set up, `moi ssh up` plans nothing for the
/// access: the second name that is there is right, and a drop-in with other comments says the same as
/// moi's. A second run changes nothing and reloads nothing.
#[test]
fn ssh_up_on_a_server_where_everything_is_set_up_plans_ok_everywhere() {
    let s = fresh("ssh-up-twice");
    s.world();
    s.fixture.add_command("useradd -o -u 1000 -g 1000 -d /home/owner -M -s /bin/bash -c owner, signing in through Cloudflare Access (moi) me", 0, "");
    s.fixture.add_command("passwd -q -l me", 0, "");
    s.fixture.answer("me@example.com");
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
    assert_eq!(code, 0, "{out}");
    // what useradd made, and the drop-in with other comments than moi writes
    let passwd = s.host.read_to_string(Path::new("/etc/passwd")).unwrap();
    s.write(
        "/etc/passwd",
        &format!("{passwd}me:x:1000:1000:owner, signing in through Cloudflare Access (moi):/home/owner:/bin/bash\n"),
        0o644,
    );
    s.write(
        cestmoi::ssh::ACCESS_DROP_IN,
        &format!("# Written by `moi ssh up`.\ntrustedusercakeys   {}\n", cestmoi::ssh::ACCESS_CA),
        0o644,
    );
    let before = s.fixture.commands_run().len();
    let (code, out) = s.moi(&["ssh", "up", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("change  access"), "{out}");
    assert!(out.lines().any(|l| l.trim_start().starts_with("ok") && l.contains("access")), "{out}");
    let (code, out) = s.moi(&["ssh", "up", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let ran = &s.fixture.commands_run()[before..];
    assert!(!ran.iter().any(|c| c.contains("reload") || c.starts_with("useradd")), "{ran:?}");
    assert!(!out.contains("What changed in this run"), "{out}");
}
