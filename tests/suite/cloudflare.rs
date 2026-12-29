//! What moi has at Cloudflare and how it looks after it (ARCHITECTURE.md § Cloudflare): the pinned
//! program, `moi cloudflare status`, and the daemon's daily look. The names that use the
//! pieces are `tests/suite/routes.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::cloudflare;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::cloudflare::pieces::{self, Account};
use cestmoi::cloudflare::tunnel;
use cestmoi::host::{FixtureHost, Host, HttpHandler};
use cestmoi::pinned::Pinned;
use cloudflare::FakeCloudflare;
use serde_json::{Value, json};

/// A public name of a program on the server itself, with a rule of its own in the tunnel.
const HOSTNAME: &str = "server.example.com";
const SERVICE: &str = "http://127.0.0.1:8471";
const METRICS: &str = "127.0.0.1:20241";

/// A program as moi pins one: the checksum is that of `FAKE program`.
const TOOL: Pinned = Pinned {
    name: "tool",
    version: "1.2.3",
    url: "https://downloads.example.com/{version}/tool-linux-{cpu}",
    builds: &[("x86_64", "amd64", "27da5ac7fb6d57cb738378ac8e385fb0e510337b6d547f1d7524aa8090bfaeb6")],
    member: None,
};

fn serve(fixture: &FixtureHost, authority: &str, status: u16, headers: &'static str, body: &'static [u8]) {
    let handler: HttpHandler = Arc::new(move |_, _| {
        let mut out = format!("HTTP/1.1 {status} X\r\n{headers}Content-Length: {}\r\n\r\n", body.len()).into_bytes();
        out.extend(body);
        out
    });
    fixture.set_http_at(authority, handler);
}

/// The end-to-end tests' stand-in for a pinned program (cloudflared has no edge to reach from CI):
/// named by `MOI_PINNED_<NAME>`, downloaded and checked as the real one is, and put in its place.
#[test]
fn a_stand_in_for_a_pinned_program_is_checked_as_the_real_one_is() {
    let fixture = Arc::new(common::minimal().with_overlay(&common::scratch("pinned-stand-in")).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    assert_eq!(TOOL.stand_in_variable(), "MOI_PINNED_TOOL");
    // any CPU: the stand-in is what the test made for this machine
    fixture.add_command("uname -m", 0, "riscv64\n");
    serve(&fixture, "stand-in.example.com:443", 200, "", b"FAKE stand-in\n");
    // a checksum that is not the file's: refused, nothing kept
    let wrong = "0".repeat(64);
    fixture.set_env("MOI_PINNED_TOOL", &format!("https://stand-in.example.com/tool {wrong}"));
    let refused = TOOL.install(&host).unwrap_err();
    assert!(refused.contains("is not the one moi knows"), "{refused}");
    assert!(!host.exists(&TOOL.path()));
    // a value that is not `<url> <sha256>`
    fixture.set_env("MOI_PINNED_TOOL", "https://stand-in.example.com/tool");
    assert_eq!(
        TOOL.install(&host).unwrap_err(),
        "MOI_PINNED_TOOL must be an address and its SHA-256, with a space between"
    );
    // the right one: in the real program's place, runnable
    fixture.set_env(
        "MOI_PINNED_TOOL",
        "https://stand-in.example.com/tool a294f5f589f3d829acccc24444b337238cad472a46b66e0d4908a9a43e396951",
    );
    TOOL.install(&host).unwrap();
    assert_eq!(host.read(&TOOL.path()).unwrap(), b"FAKE stand-in\n");
    assert!(TOOL.installed(host.as_ref()));
}

#[test]
fn a_pinned_program_is_kept_only_when_its_checksum_is_the_one_moi_knows() {
    let fixture = Arc::new(common::minimal().with_overlay(&common::scratch("pinned-program")).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    let path = TOOL.path();
    assert_eq!(path, Path::new("/usr/local/lib/moi/tool-1.2.3/tool"));
    // a CPU moi has no build for
    fixture.add_command("uname -m", 0, "riscv64\n");
    assert_eq!(TOOL.install(&host).unwrap_err(), "moi has no tool for this CPU (riscv64): it knows x86_64");
    fixture.add_command("uname -m", 0, "x86_64\n");
    // another file than the one moi knows: nothing of it is kept
    serve(&fixture, "downloads.example.com:443", 200, "", b"FAKE program, changed\n");
    let refused = TOOL.install(&host).unwrap_err();
    assert!(refused.starts_with("tool 1.2.3 was not installed: the file at https://downloads.example.com/1.2.3/tool-linux-amd64 is not the one moi knows (sha256 "), "{refused}");
    assert!(!host.exists(&path) && !TOOL.installed(host.as_ref()));
    serve(&fixture, "downloads.example.com:443", 404, "", b"");
    assert!(TOOL.install(&host).unwrap_err().ends_with("answered HTTP 404"));
    assert!(!host.exists(&path));
    // the release, by way of the redirect a release download is
    serve(&fixture, "downloads.example.com:443", 302, "Location: https://objects.example.net/tool\r\n", b"");
    serve(&fixture, "objects.example.net:443", 200, "", b"FAKE program\n");
    TOOL.install(&host).unwrap();
    assert_eq!(host.read(&path).unwrap(), b"FAKE program\n");
    assert_eq!(host.metadata(&path).unwrap().mode & 0o777, 0o755);
    assert!(TOOL.installed(host.as_ref()));
    // in place: nothing is downloaded again
    serve(&fixture, "downloads.example.com:443", 500, "", b"");
    TOOL.install(&host).unwrap();
    // another version beside it is what there is to go back to, until it is removed
    host.create_dir_all(Path::new("/usr/local/lib/moi/tool-1.2.2"), 0o755).unwrap();
    host.write(Path::new("/usr/local/lib/moi/tool-1.2.2/tool"), b"old", 0o755).unwrap();
    let others = TOOL.others(host.as_ref());
    assert_eq!(others, [Path::new("/usr/local/lib/moi/tool-1.2.2")]);
    TOOL.remove(host.as_ref(), &others[0]);
    assert!(TOOL.others(host.as_ref()).is_empty() && TOOL.installed(host.as_ref()));
}

#[test]
fn cloudflared_is_pinned_for_both_cpus_and_never_updates_itself() {
    let program = tunnel::PROGRAM;
    assert_eq!(program.builds.iter().map(|b| b.0).collect::<Vec<_>>(), ["x86_64", "aarch64"]);
    assert!(program.builds.iter().all(|b| b.2.len() == 64 && b.2.chars().all(|c| c.is_ascii_hexdigit())));
    assert!(program.url.starts_with("https://github.com/cloudflare/cloudflared/releases/download/{version}/"));
    let unit = tunnel::unit(&program.path(), METRICS);
    assert!(unit.contains(&format!("ExecStart=/usr/local/lib/moi/cloudflared-{}/cloudflared tunnel --no-autoupdate --metrics 127.0.0.1:20241 run --token-file %d/token\n", program.version)), "{unit}");
    for line in [
        "LoadCredential=token:/etc/moi/tunnel-token",
        "DynamicUser=yes",
        "Restart=always",
        "NoNewPrivileges=yes",
        "ProtectSystem=strict",
        "WantedBy=multi-user.target",
    ] {
        assert!(unit.contains(&format!("\n{line}\n")), "{line}: {unit}");
    }
}

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    api: FakeCloudflare,
}

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
        }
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

    /// The screen's problems about Cloudflare, and how many of its lines are the tunnel's.
    fn screen(&self) -> (Vec<(String, Option<i64>, String)>, usize) {
        let loaded = self.loaded();
        let state = cestmoi::state::StateDir::new("/var/lib/moi");
        let facts = cestmoi::screen::gather(&self.host, &loaded.config, &state, &self.db(), &loaded.masker);
        let problems = facts
            .problems
            .into_iter()
            .filter(|p| p.what.starts_with("Cloudflare: "))
            .map(|p| (p.what, p.since, p.command));
        let lines = facts.services.iter().filter(|s| s.name == "tunnel").count();
        (problems.collect(), lines)
    }

    /// One run of the daemon's `cloudflare` job.
    fn job(&self) -> cestmoi::cloudflare::Report {
        cestmoi::cloudflare::keep(&self.host, &self.loaded(), &self.db(), true)
    }
}

/// A server with an API token, and everything a tunnel's connector talks to.
fn server(test: &str) -> Server {
    let fixture = Arc::new(common::minimal().with_overlay(&common::scratch(test)).unwrap());
    let api = FakeCloudflare::new();
    api.serve(&fixture);
    let s = Server { host: fixture.clone(), fixture, api };
    let write = |path: &str, text: &str, mode: u32| {
        s.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        s.host.write(Path::new(path), text.as_bytes(), mode).unwrap();
    };
    write(
        "/etc/moi/secrets.toml",
        &format!("[secrets]\ncloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN),
        0o600,
    );
    write(
        "/etc/moi/moi.toml",
        &format!(
            "{}\n[cloudflare]\ndomain = \"example.com\"\n",
            s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap_or_default()
        ),
        0o644,
    );
    write("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\nowner:x:1000:1000:Owner:/home/owner:/bin/bash\n", 0o644);
    write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
    s.host.create_dir_all(Path::new("/etc/systemd/system"), 0o755).unwrap();
    s.fixture.set_env("SUDO_USER", "owner");
    for command in [
        "systemctl daemon-reload",
        "systemctl enable moi-tunnel.service",
        "systemctl restart moi-tunnel.service",
        "systemctl disable --now moi-tunnel.service",
        "systemctl is-active --quiet moi-tunnel.service",
    ] {
        s.fixture.add_command(command, 0, "");
    }
    cloudflare::serve_metrics(&s.fixture, METRICS, 4);
    s
}

/// moi's settings of [`HOSTNAME`].
fn book() -> cestmoi::routes::Book {
    let to = serde_json::to_value(cestmoi::proxy::To::Host { port: 8471 });
    let entry =
        json!({ "name": HOSTNAME, "public": true, "to": to.unwrap(), "app": "moi", "who": "me", "direct": true });
    cestmoi::routes::Book { names: vec![serde_json::from_value(entry).unwrap()], ..Default::default() }
}

/// [`server`] with one public name, which moi made: its settings, and its pieces at Cloudflare.
fn set_up(test: &str) -> Server {
    let s = server(test);
    let db = s.db();
    book().save(&db);
    pieces::Pieces {
        account: cloudflare::ACCOUNT.to_string(),
        email: Some("owner@example.com".to_string()),
        routes: vec![pieces::Route {
            hostname: HOSTNAME.to_string(),
            service: SERVICE.to_string(),
            zone: cloudflare::ZONE.to_string(),
            app_kind: pieces::SIGN_IN.to_string(),
            ..pieces::Route::default()
        }],
        ..pieces::Pieces::default()
    }
    .save(&db);
    let made = s.job();
    assert!(made.problems.is_empty(), "{made:?}");
    s
}

fn golden(name: &str) -> std::path::PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/cloudflare").join(name)
}

#[test]
fn status_shows_every_piece_what_is_wrong_and_what_the_token_lacks() {
    // nothing made yet
    let s = server("cloudflare-status-nothing");
    let (code, out) = s.moi(&["cloudflare", "status"]);
    assert_eq!(
        (code, out.as_str()),
        (
            0,
            "moi has nothing at Cloudflare yet: `moi route add` makes a public name for an app, and this server's tunnel with the first, `moi cloudflare r2` the buckets for backups and shared links\n"
        )
    );
    assert!(s.api.changes().is_empty());

    let s = set_up("cloudflare-status");
    let made = s.api.changes().len();
    let (code, out) = s.moi(&["cloudflare", "status"]);
    assert_eq!(code, 0, "{out}");
    common::assert_golden(&golden("status.txt"), &out);
    let (code, out) = s.moi(&["cloudflare", "status", "--json"]);
    assert_eq!(code, 0, "{out}");
    common::assert_golden(&golden("status.json"), &out);
    assert!(!out.contains("FAKEtunnelsecret") && !out.contains(cloudflare::API_TOKEN), "{out}");

    // what is wrong is said, and status changes nothing
    let record = s.api.records_of(HOSTNAME)[0]["id"].as_str().unwrap().to_string();
    s.api.state().records.retain(|r| r["id"] != record.as_str());
    s.api.state().apps[0]["session_duration"] = json!("24h");
    s.api.state().lacks = vec!["r2"];
    cloudflare::serve_metrics(&s.fixture, METRICS, 0);
    let (code, out) = s.moi(&["cloudflare", "status"]);
    assert_eq!(code, 1, "{out}");
    for line in [
        "  ✗ connector    moi-tunnel.service (cloudflared 2026.12.0): it runs, but has no connection to Cloudflare: this server may not reach Cloudflare (outgoing port 7844), or the tunnel's secret is no longer the tunnel's\n",
        "  ✗ application  server.example.com (moi): wrong (session_duration)\n",
        "  ✗ record       CNAME server.example.com: gone\n",
        "  · the API token will need Account → Workers R2 Storage → Edit (for moi's R2 buckets)\n",
        "  To add a permission and keep the token's value: https://dash.cloudflare.com/profile/api-tokens → ⋯ next to the token → Edit → + Add more → Continue to summary → Update token\n",
        "  ✓ the API token may do what moi needs\n",
    ] {
        assert!(out.contains(line), "{line}: {out}");
    }
    s.api.state().lacks = vec!["dns"];
    let (code, out) = s.moi(&["cloudflare", "status", "--json"]);
    assert_eq!(code, 1, "{out}");
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!((&doc["ok"], &doc["cloudflare"]["token_lacks"]), (&json!(false), &json!(["Zone → DNS → Edit"])));
    assert_eq!(s.api.changes().len(), made, "status only looks");
}

#[test]
fn the_daily_look_puts_moi_s_own_right_and_says_what_it_cannot() {
    let s = set_up("cloudflare-daily");
    let name = cestmoi::cloudflare::pieces::tunnel_name(&s.loaded().config.server.name);
    let made = s.api.changes().len();
    // as it should be: nothing is written
    let report = s.job();
    assert!(report.fixed.is_empty() && report.problems.is_empty(), "{report:?}");
    assert_eq!((report.pieces.len(), s.api.changes().len()), (7, made));

    // somebody deleted the record, changed the application, and took the rule out
    s.host.changes().take();
    let before = s.api.everything();
    let record = s.api.records_of(HOSTNAME)[0]["id"].as_str().unwrap().to_string();
    s.api.state().records.retain(|r| r["id"] != record.as_str());
    s.api.state().apps[0]["session_duration"] = json!("24h");
    s.api.state().policies[0]["include"] = json!([{ "everyone": {} }]);
    s.api.state().tunnels[0].config = json!({ "ingress": [{ "hostname": "notes.example.com", "service": "http://localhost:3000" }, { "service": "http_status:404" }] });
    let report = s.job();
    assert!(report.problems.is_empty(), "{report:?}");
    assert_eq!(
        report.fixed,
        [
            "policy Only me (moi) (owner@example.com) was wrong (it lets in someone else, or for another time): put right",
            "application server.example.com (moi) was wrong (session_duration): put right",
            "rule server.example.com → http://127.0.0.1:8471 was gone: made again",
            "record CNAME server.example.com was gone: made again",
        ]
    );
    // each is a change of its own, kept for `moi log`, with what it was before
    let changes = s.host.changes().take();
    let what: Vec<&str> = changes.iter().map(|c| c.what.as_str()).collect();
    assert_eq!(
        what,
        [
            "Access policy \"Only me (moi)\"",
            "Access application \"server.example.com (moi)\"",
            "rule for server.example.com in the tunnel moi-myserver (where the tunnel sends a visitor of that name)",
            "DNS record server.example.com",
        ],
        "{changes:#?}"
    );
    assert!(changes.iter().all(|c| c.place == cestmoi::talk::Place::Cloudflare && c.after.is_some()));
    assert_eq!(changes[3].before.as_deref(), Some("none: the zone had none"), "the record was gone");
    let after = s.api.everything();
    assert_eq!((&after["apps"], &after["policies"]), (&before["apps"], &before["policies"]));
    assert_eq!(s.api.records_of(HOSTNAME)[0]["content"], before["records"][0]["content"]);
    // a rule moi does not know stays
    let rules: Vec<String> =
        s.api.rules(&name).iter().map(|r| r["hostname"].as_str().unwrap_or("*").to_string()).collect();
    assert_eq!(rules, ["notes.example.com", HOSTNAME, "*"]);
    assert!(s.job().fixed.is_empty());

    // the record changed by hand: put back, and the change says that a change on purpose cannot be
    // kept while the name is moi's, and how to give it up
    s.host.changes().take();
    s.api
        .state()
        .records
        .iter_mut()
        .filter(|r| r["name"] == HOSTNAME)
        .for_each(|r| r["content"] = json!("elsewhere.example.net"));
    let report = s.job();
    assert_eq!(report.fixed.len(), 1, "{report:?}");
    let changes = s.host.changes().take();
    let record = changes.iter().find(|c| c.what == format!("DNS record {HOSTNAME}")).expect("the record's change");
    assert!(
        record
            .undo
            .as_deref()
            .is_some_and(|u| u.contains("cannot be kept")
                && u.contains(&format!("`moi route remove {HOSTNAME}` gives the name up"))),
        "{record:?}"
    );

    // the connector's unit was edited: written again and restarted
    s.host.write(Path::new(tunnel::UNIT), b"[Service]\nExecStart=/bin/false\n", 0o644).unwrap();
    let report = s.job();
    assert_eq!(report.fixed.len(), 1, "{report:?}");
    assert_eq!(s.host.read_to_string(Path::new(tunnel::UNIT)).unwrap(), tunnel::unit(&tunnel::PROGRAM.path(), METRICS));

    // what cannot be put right is a problem, said, and nothing is worked around
    let changes = s.api.changes().len();
    s.api.add(json!({ "type": "A", "name": HOSTNAME, "content": "203.0.113.7", "proxied": false, "ttl": 1 }));
    let mine = s.api.records_of(HOSTNAME)[0]["id"].as_str().unwrap().to_string();
    s.api.state().records.retain(|r| r["id"] != mine.as_str());
    cloudflare::serve_metrics(&s.fixture, METRICS, 0);
    let report = s.job();
    assert_eq!(
        report.problems,
        [
            "connector moi-tunnel.service (cloudflared 2026.12.0): it runs, but has no connection to Cloudflare: this server may not reach Cloudflare (outgoing port 7844), or the tunnel's secret is no longer the tunnel's",
            "record CNAME server.example.com: server.example.com has a record that is not moi's (A 203.0.113.7)",
        ]
    );
    assert_eq!(s.api.changes().len(), changes, "somebody's record is not replaced without a question");
    // the screen says so from what this look stored, without asking Cloudflare; the first time
    // something was wrong is kept while something is
    let since = cestmoi::cloudflare::standing(&s.db()).unwrap().since.unwrap();
    s.fixture.advance(std::time::Duration::from_secs(3600));
    s.api.state().lacks = vec!["dns"];
    assert_eq!(s.job().problems.len(), 3);
    let asked = s.api.state().requests.len();
    let (problem, tunnel) = s.screen();
    assert_eq!(
        problem,
        [(
            "Cloudflare: the API token lacks Zone → DNS → Edit (and 2 more)".to_string(),
            Some(since),
            "moi cloudflare status".to_string()
        )]
    );
    assert_eq!(tunnel, 1, "one line for the tunnel");
    assert_eq!(s.api.state().requests.len(), asked);
    // a server that has nothing at Cloudflare has nothing to look at
    let s = server("cloudflare-daily-nothing");
    assert_eq!(s.job(), cestmoi::cloudflare::Report::default());
    assert!(s.api.state().requests.is_empty());
}

// -------------------------------------------------------------------------------- the pieces, over one another

#[test]
fn a_rule_goes_before_the_wildcards_and_the_catch_all_stays_last() {
    let rules = json!([
        { "hostname": "status.example.com", "service": "http://uptime-kuma:3001", "originRequest": { "noTLSVerify": true } },
        { "hostname": "*.example.com", "service": "http://traefik:80" },
        { "service": "http_status:404" },
    ]);
    let rules = rules.as_array().unwrap();
    let (with, changed) = pieces::with_rule(rules, HOSTNAME, "http://127.0.0.1:8471");
    assert!(changed);
    assert_eq!(with.len(), 4);
    assert_eq!((&with[0], &with[2], &with[3]), (&rules[0], &rules[1], &rules[2]), "every other rule as it was");
    assert_eq!(with[1], json!({ "hostname": HOSTNAME, "service": "http://127.0.0.1:8471" }));
    // there and right: nothing to do
    assert_eq!(pieces::with_rule(&with, HOSTNAME, "http://127.0.0.1:8471"), (with.clone(), false));
    // a wildcard goes after the exact names, before the catch-all
    let (wild, _) = pieces::with_rule(&with[..1], "*.example.org", "http://localhost:80");
    assert_eq!(wild.len(), 3, "a list without a catch-all gets one");
    assert_eq!((wild[1]["hostname"].as_str(), wild[2].get("hostname")), (Some("*.example.org"), None));
    // another service: only that changes
    let mut old = with.clone();
    old[1] =
        json!({ "hostname": HOSTNAME, "service": "http://172.17.0.1:8471", "originRequest": { "connectTimeout": 10 } });
    let (put, changed) = pieces::with_rule(&old, HOSTNAME, "http://127.0.0.1:8471");
    assert!(changed);
    assert_eq!(
        put[1],
        json!({ "hostname": HOSTNAME, "service": "http://127.0.0.1:8471", "originRequest": { "connectTimeout": 10 } })
    );
    // a tunnel without any rule gets the catch-all Cloudflare insists on
    let (first, _) = pieces::with_rule(&[], HOSTNAME, "http://127.0.0.1:8471");
    assert_eq!(
        first,
        [json!({ "hostname": HOSTNAME, "service": "http://127.0.0.1:8471" }), json!({ "service": "http_status:404" })]
    );
    assert_eq!(pieces::without_rule(&with, HOSTNAME), (rules.clone(), true));
    assert_eq!(pieces::without_rule(rules, HOSTNAME), (rules.clone(), false));
}

#[test]
fn an_empty_list_from_access_is_never_taken_for_nothing_there() {
    // the permission goes once everything is made: Access now answers with empty lists, as it does a token
    // that may not look
    let s = set_up("cloudflare-empty-lists");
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
        assert!(account.ensure_app(HOSTNAME, &mut None, "p", "o", act).is_err());
    }
    assert_eq!(s.api.changes().len(), made, "no second application, no second policy");
    // the daily look says so and makes nothing either
    let report = cestmoi::cloudflare::keep(&s.host, &loaded, &s.db(), true);
    assert!(report.problems.iter().any(|p| p.contains("no Access policies")), "{report:?}");
    assert_eq!(s.api.changes().len(), made);
    let after = s.api.everything();
    assert_eq!((after["apps"].as_array().unwrap().len(), after["policies"].as_array().unwrap().len()), (1, 1));
}

fn changes_of(s: &Server, start: &str) -> usize {
    s.api.changes().iter().filter(|c| c.starts_with(start)).count()
}

#[test]
fn two_runs_at_once_take_turns_and_lose_no_rule() {
    let s = set_up("cloudflare-two-runs");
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
        { "hostname": HOSTNAME, "service": "http://127.0.0.1:8471" },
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

#[test]
fn a_rebuild_connects_the_tunnel_from_the_new_machine_and_says_when_the_old_one_still_serves_it() {
    let old = set_up("cloudflare-restore-old");
    let name = old.tunnel();
    let text = |s: &Server, path: &str| s.host.read_to_string(Path::new(path)).unwrap();
    // the new machine: the bundle, and the old moi.db, which came back with the data
    let s = Server { api: old.api.clone(), ..server("cloudflare-restore") };
    s.api.serve(&s.fixture);
    let bundle = "/root/moi-bundle";
    s.host.create_dir_all(&Path::new(bundle).join("var/lib/moi/state/snapshot"), 0o700).unwrap();
    s.host.create_dir_all(&Path::new(bundle).join("etc/moi"), 0o700).unwrap();
    let config = text(&old, "/etc/moi/moi.toml");
    s.host.write(&Path::new(bundle).join("etc/moi/moi.toml"), config.as_bytes(), 0o644).unwrap();
    let secrets = text(&old, "/etc/moi/secrets.toml");
    s.host.write(&Path::new(bundle).join("etc/moi/secrets.toml"), secrets.as_bytes(), 0o600).unwrap();
    // as a moi.db that came back whole: a record of its own here, not one loaded from another database
    let kept = serde_json::to_value(pieces::Pieces::load(&old.db())).unwrap();
    let kept: pieces::Pieces = serde_json::from_value(kept).unwrap();
    kept.save(&s.db());
    book().save(&s.db());
    let made = s.api.changes().len();
    // the old server is still on
    s.api.state().tunnels[0].connectors = vec![
        json!({ "id": "FAKEconnector", "version": "2026.12.0", "conns": [{ "origin_ip": "198.51.100.7", "colo_name": "FRA" }] }),
    ];
    let (code, out) = s.moi(&["restore", "--bundle", bundle, "--only", "tunnel", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("the tunnel {name} is still served from 198.51.100.7 (cloudflared 2026.12.0): that is the old server. Switch it off")), "{out}");
    assert!(
        out.contains(&format!("    [dry-run] the tunnel {name}'s connector here, with its secret and cloudflared ")),
        "{out}"
    );
    assert!(!s.host.exists(Path::new(tunnel::UNIT)));

    s.api.state().tunnels[0].connectors.clear();
    let (code, out) = s.moi(&["restore", "--bundle", bundle, "--only", "tunnel", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("still served from"), "{out}");
    assert!(
        out.contains(&format!("✓ the tunnel {name} and its connector moi-tunnel.service as on the old server")),
        "{out}"
    );
    assert!(s.host.exists(Path::new(tunnel::UNIT)) && tunnel::PROGRAM.installed(s.host.as_ref()), "{out}");
    assert_eq!(text(&s, tunnel::TOKEN_FILE).trim(), format!("FAKEtunnelsecret-of-{}", kept.tunnel.unwrap()));
    assert_eq!(s.api.changes().len(), made, "nothing at Cloudflare is made twice: {:?}", s.api.changes());
    // the phase comes after config and before the stacks: it does not wait for Docker
    let phases: Vec<&str> = cestmoi::restore::PHASES.iter().map(|(name, _)| *name).collect();
    let at = |name: &str| phases.iter().position(|p| *p == name).unwrap();
    assert!(at("config") < at("tunnel") && at("tunnel") < at("docker"));
}

#[test]
fn the_tunnel_check_says_whether_the_connector_is_connected() {
    let s = set_up("cloudflare-check");
    let check = || {
        let (code, out) = s.moi(&["check", "tunnel"]);
        (code, out.lines().find(|line| line.contains("Tunnel")).unwrap_or_default().trim().to_string())
    };
    assert_eq!(check(), (0, "up: Tunnel up: 4 edge connections".to_string()));
    cloudflare::serve_metrics(&s.fixture, METRICS, 0);
    assert_eq!(check(), (1, "down: Tunnel down: no edge connections".to_string()));
    s.fixture.add_command("systemctl is-active --quiet moi-tunnel.service", 3, "");
    assert_eq!(check(), (1, "down: Tunnel down: cloudflared not running".to_string()));
}
