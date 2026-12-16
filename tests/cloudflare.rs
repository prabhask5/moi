//! What moi has at Cloudflare and how it looks after it (ARCHITECTURE.md § Cloudflare): the pinned
//! program, `moi cloudflare status`, and the daemon's daily look. `moi ssh up` and `down` over the same
//! pieces are `tests/ssh.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fakes/cloudflare.rs"]
mod cloudflare;
mod common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::cloudflare::tunnel;
use cestmoi::host::{FixtureHost, Host, HttpHandler};
use cestmoi::pinned::Pinned;
use cloudflare::FakeCloudflare;
use serde_json::{Value, json};

const HOSTNAME: &str = "ssh.example.com";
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
    assert_eq!(TOOL.install(&host).unwrap_err(), "MOI_PINNED_TOOL must be `<url> <sha256>`");
    // the right one: in the real program's place, runnable
    fixture.set_env(
        "MOI_PINNED_TOOL",
        "https://stand-in.example.com/tool a294f5f589f3d829acccc24444b337238cad472a46b66e0d4908a9a43e396951",
    );
    TOOL.install(&host).unwrap();
    assert_eq!(host.read(&TOOL.path()).unwrap(), b"FAKE stand-in\n");
    assert!(TOOL.installed(host.as_ref()));
}

/// A moment of trouble on the way (a name that did not resolve, a connection reset, a busy server:
/// seen in the end-to-end runs' VMs for github.com) is tried again; an answer that is final (a 404,
/// another file) is not.
#[test]
fn a_pinned_program_is_downloaded_again_after_a_moment_of_trouble() {
    let fixture = Arc::new(common::minimal().with_overlay(&common::scratch("pinned-trouble")).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    fixture.add_command("uname -m", 0, "x86_64\n");
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let handler: HttpHandler = Arc::new(move |_, _| match count.fetch_add(1, std::sync::atomic::Ordering::SeqCst) {
        // the connection ends before an answer, then the server is busy, then the file
        0 => Vec::new(),
        1 => b"HTTP/1.1 503 X\r\nContent-Length: 0\r\n\r\n".to_vec(),
        _ => b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\nFAKE program\n".to_vec(),
    });
    fixture.set_http_at("downloads.example.com:443", handler);
    TOOL.install(&host).unwrap();
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 3);
    assert_eq!(host.read(&TOOL.path()).unwrap(), b"FAKE program\n");
    // trouble that does not pass: said once, after the last try, and nothing kept
    host.remove_file(&TOOL.path()).unwrap();
    serve(&fixture, "downloads.example.com:443", 503, "", b"");
    assert!(TOOL.install(&host).unwrap_err().ends_with("answered HTTP 503"));
    assert!(!host.exists(&TOOL.path()));
    // a final answer is not asked again
    let asked = Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let count = Arc::clone(&asked);
    let handler: HttpHandler = Arc::new(move |_, _| {
        count.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        b"HTTP/1.1 404 X\r\nContent-Length: 0\r\n\r\n".to_vec()
    });
    fixture.set_http_at("downloads.example.com:443", handler);
    assert!(TOOL.install(&host).unwrap_err().ends_with("answered HTTP 404"));
    assert_eq!(asked.load(std::sync::atomic::Ordering::SeqCst), 1);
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

    /// One run of the daemon's `cloudflare` job.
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
        let lines = facts.services.iter().filter(|s| s.name == "tunnel" || s.name.contains("ssh")).count();
        (problems.collect(), lines)
    }

    fn job(&self) -> cestmoi::cloudflare::Report {
        cestmoi::cloudflare::keep(&self.host, &self.loaded(), &self.db(), true)
    }
}

/// A server with an API token and sshd, and everything `moi ssh up` talks to.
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
    write("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\nowner:x:1000:1000:Owner:/home/owner:/bin/bash\n", 0o644);
    write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
    s.host.create_dir_all(Path::new("/etc/systemd/system"), 0o755).unwrap();
    s.fixture.set_env("SUDO_USER", "owner");
    s.fixture.add_command("sshd -T", 0, "passwordauthentication no\n");
    for command in [
        "systemctl daemon-reload",
        "systemctl enable moi-tunnel.service",
        "systemctl restart moi-tunnel.service",
        "systemctl disable --now moi-tunnel.service",
        "systemctl is-active --quiet moi-tunnel.service",
        "systemctl try-reload-or-restart ssh.service",
        "sshd -t",
    ] {
        s.fixture.add_command(command, 0, "");
    }
    cloudflare::serve_metrics(&s.fixture, METRICS, 4);
    cloudflare::serve_ssh_over_websocket(&s.fixture, HOSTNAME, "SSH-2.0-OpenSSH_9.6p1\r\n");
    s
}

fn set_up(test: &str) -> Server {
    let s = server(test);
    s.fixture.answer("owner@example.com");
    let (code, out) = s.moi(&["ssh", "up", "--hostname", HOSTNAME, "--yes"]);
    assert_eq!(code, 0, "{out}");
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
            "moi has nothing at Cloudflare yet: `moi ssh up` makes this server's tunnel for SSH, `moi route add` a public name for an app, `moi cloudflare r2` the buckets for backups and shared links\n"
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
        "  ✗ application  ssh.example.com (moi): wrong (session_duration)\n",
        "  ✗ record       CNAME ssh.example.com: gone\n",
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
    // and `moi ssh status` points here
    let (_, out) = s.moi(&["ssh", "status"]);
    assert!(out.ends_with("  everything moi has at Cloudflare: `moi cloudflare status`\n"), "{out}");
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
            "application ssh.example.com (moi) was wrong (session_duration): put right",
            "rule ssh.example.com → ssh://localhost:22 was gone: made again",
            "record CNAME ssh.example.com was gone: made again",
        ]
    );
    // each is a change of its own, kept for `moi log`, with what it was before
    let changes = s.host.changes().take();
    let what: Vec<&str> = changes.iter().map(|c| c.what.as_str()).collect();
    assert_eq!(
        what,
        [
            "Access policy \"Only me (moi)\"",
            "Access application \"ssh.example.com (moi)\"",
            "rule for ssh.example.com in the tunnel moi-myserver (where the tunnel sends a visitor of that name)",
            "DNS record ssh.example.com",
        ],
        "{changes:#?}"
    );
    assert!(changes.iter().all(|c| c.place == cestmoi::talk::Place::Cloudflare && c.after.is_some()));
    assert_eq!(changes[3].before, None, "the record was gone");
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
            .is_some_and(|u| u.contains("cannot be kept") && u.contains("`moi ssh down` gives the name up")),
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
            "record CNAME ssh.example.com: ssh.example.com has a record that is not moi's (A 203.0.113.7)",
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
    assert_eq!(tunnel, 1, "one line for the tunnel, and none called ssh");
    assert_eq!(s.api.state().requests.len(), asked);
    // `moi ssh down` takes the problem with it
    s.api.state().lacks = Vec::new();
    let (code, out) = s.moi(&["ssh", "down"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!((cestmoi::cloudflare::standing(&s.db()), s.screen().0.len()), (None, 0));
    // a server that has nothing at Cloudflare has nothing to look at
    let s = server("cloudflare-daily-nothing");
    assert_eq!(s.job(), cestmoi::cloudflare::Report::default());
    assert!(s.api.state().requests.is_empty());
}
