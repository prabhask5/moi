//! Orphans: monitors moi did not create whose target is gone — named by `moi monitors sync`, deleted
//! only with `--prune-orphans`, after confirmation, archived first.
//! Spec: ARCHITECTURE.md § Monitors (Orphans).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::monitors::inventory;
use common::fake_kuma::FakeKuma;
use serde_json::Value;

const USER: &str = "FAKE-kuma_username-value";
const PASSWORD: &str = "FAKE-kuma_password-value";
const KUMA_DB: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    kuma: FakeKuma,
    overlay: PathBuf,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("cestmoi")).unwrap().with_overlay(&overlay).unwrap());
    stale_monitors(&fixture, &overlay);
    let kuma = FakeKuma::new("2.0.2", USER, PASSWORD);
    kuma.seed(&inventory::read(fixture.as_ref(), KUMA_DB).unwrap());
    kuma.serve(&fixture);
    Server { host: fixture.clone(), fixture, kuma, overlay }
}

/// Monitors from earlier setups, added to the fixture's Kuma for these tests only: containers and
/// ports that are gone, a push nobody sends, one tagged `keep`, one moi can adopt.
const STALE: &str = "
CREATE TABLE docker_host (id INTEGER PRIMARY KEY, user_id INTEGER, docker_daemon VARCHAR(255), docker_type VARCHAR(255), name VARCHAR(255));
INSERT INTO docker_host VALUES (1, 1, '/var/run/docker.sock', 'socket', 'cestmoi');
INSERT INTO monitor (id, name, active, user_id, interval, url, type, hostname, port, push_token, docker_container, docker_host) VALUES
  (22, 'Portainer Agent', 1, 1, 60, NULL, 'docker', NULL, NULL, NULL, 'portainer_agent', 1),
  (23, 'Scrutiny', 1, 1, 60, 'http://scrutiny-web:8080/api/health', 'http', NULL, NULL, NULL, '', NULL),
  (24, 'devbox (v1) updates', 1, 1, 93600, NULL, 'push', NULL, NULL, 'FAKEdevboxV1Tok0', '', NULL),
  (25, 'cestmoi: outline (old)', 1, 1, 60, NULL, 'docker', NULL, NULL, NULL, 'outline', 1),
  (26, 'NAS', 1, 1, 60, 'http://nas-box:5000/', 'http', NULL, NULL, NULL, '', NULL),
  (27, 'Glances API', 1, 1, 60, NULL, 'port', '127.0.0.1', 61999, NULL, '', NULL);
INSERT INTO tag (id, name, color) VALUES (2, 'keep', '#6B7280');
INSERT INTO monitor_tag (monitor_id, tag_id, value) VALUES (26, 2, '');
INSERT INTO heartbeat (monitor_id, status, time, msg) VALUES
  (22, 0, '2026-11-26 16:55:00.000', ''), (23, 0, '2026-11-26 16:55:00.000', ''), (24, 1, '2026-10-20 06:00:00.000', ''),
  (25, 1, '2026-11-26 16:55:00.000', ''), (26, 0, '2026-11-26 16:55:00.000', ''), (27, 0, '2026-11-26 16:55:00.000', '');
";

fn stale_monitors(fixture: &FixtureHost, overlay: &Path) {
    let copy = overlay.join("kuma-stale.db");
    std::fs::copy(common::fixture_dir("cestmoi").join(format!("root{KUMA_DB}")), &copy).unwrap();
    rusqlite::Connection::open(&copy).unwrap().execute_batch(STALE).unwrap();
    fixture.write(Path::new(KUMA_DB), &std::fs::read(&copy).unwrap(), 0o644).unwrap();
    std::fs::remove_file(copy).unwrap();
}

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
        }
    }

    fn snapshot(&self) {
        assert_eq!(self.moi(&["snapshot"]).0, 0);
    }

    fn orphan_lines(&self) -> Vec<String> {
        let (_, out) = self.moi(&["monitors", "sync", "--dry-run"]);
        out.lines().filter(|l| l.starts_with("orphan") || l.starts_with("delete")).map(str::to_string).collect()
    }

    fn archive(&self) -> Vec<String> {
        std::fs::read_dir(self.overlay.join("var/lib/moi/archive/kuma"))
            .map(|d| d.flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect())
            .unwrap_or_default()
    }
}

fn line_of<'a>(lines: &'a [String], monitor: &str) -> Option<&'a String> {
    lines.iter().find(|l| l.split_whitespace().nth(1).is_some_and(|_| l.contains(&format!("  {monitor}  "))))
}

#[test]
fn every_stale_monitor_is_named_with_why_and_nothing_still_wanted_is() {
    let s = server("orphans-named");
    s.snapshot();
    let lines = s.orphan_lines();
    let reason = |monitor: &str| line_of(&lines, monitor).map(|l| l.rsplit("  ").next().unwrap().to_string());
    assert_eq!(
        reason("Portainer Agent").as_deref(),
        Some("orphan: container portainer_agent does not exist"),
        "{lines:#?}"
    );
    assert_eq!(reason("Scrutiny").as_deref(), Some("orphan: container scrutiny-web does not exist"));
    assert_eq!(
        reason("devbox (v1) updates").as_deref(),
        Some("orphan: no heartbeat for 37 days and nothing on this server pushes to it")
    );
    assert_eq!(
        reason("Glances API").as_deref(),
        Some("orphan: nothing listens on 127.0.0.1:61999 and no container publishes it")
    );
    // still wanted, paused, tagged `keep`, the watchdog, external URLs: never orphans
    for wanted in [
        "cestmoi: outline (old)",
        "NAS",
        "devbox",
        "healthchecks.io watchdog",
        "Notes",
        "Gluetun leak check",
        "Cloudflare DDNS",
        "Outline",
    ] {
        assert!(line_of(&lines, wanted).is_none(), "{wanted} named as an orphan: {lines:#?}");
    }
    assert_eq!(lines.len(), 4, "{lines:#?}");
    // nothing is changed by naming them
    assert!(s.kuma.changes().is_empty());
}

#[test]
fn the_dry_run_json_is_pinned() {
    let s = server("orphans-json");
    s.snapshot();
    let (code, out) = s.moi(&["--json", "monitors", "sync", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    let doc: Value = serde_json::from_str(&out).unwrap();
    let orphans: Vec<&Value> = doc["plan"].as_array().unwrap().iter().filter(|s| s["action"] == "orphan").collect();
    common::assert_golden(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/cestmoi/monitors-orphans.json"),
        &format!("{}\n", serde_json::to_string_pretty(&orphans).unwrap()),
    );
    assert_eq!(doc["changes"], 40, "the adoptions and creations; naming orphans is no change");
}

#[test]
fn a_monitor_of_a_container_moi_retired_is_replaced_by_moi_s_monitor() {
    let s = server("orphans-retired");
    s.snapshot();
    // what `moi ssh up` records when it stops the connector container
    let record = cestmoi::ssh::apply::Record {
        hostname: "ssh.example.com".to_string(),
        retired: vec![cestmoi::ssh::apply::Retired {
            id: "0796a400a882".to_string(),
            name: "cloudflared".to_string(),
            restart: "unless-stopped".to_string(),
            running: true,
            compose_dir: Some("/opt/services/cloudflared".to_string()),
            compose_moved: Vec::new(),
        }],
        ..Default::default()
    };
    let dir = Path::new("/var/lib/moi/archive/ssh/1764000000");
    s.host.create_dir_all(dir, 0o700).unwrap();
    s.host.write(&dir.join("record.json"), serde_json::to_string(&record).unwrap().as_bytes(), 0o600).unwrap();
    // a later run found the container stopped already: its own record retires nothing, and the
    // earlier one still counts (as on cestmoi, a run that failed and one that finished)
    let later = cestmoi::ssh::apply::Record { hostname: "ssh.example.com".to_string(), ..Default::default() };
    let dir = Path::new("/var/lib/moi/archive/ssh/1764000600");
    s.host.create_dir_all(dir, 0o700).unwrap();
    s.host.write(&dir.join("record.json"), serde_json::to_string(&later).unwrap().as_bytes(), 0o600).unwrap();
    let lines = s.orphan_lines();
    let line = line_of(&lines, "cloudflared ready").unwrap_or_else(|| panic!("{lines:#?}"));
    assert!(
        line.ends_with("orphan (replaced by SSH tunnel): container cloudflared was retired by `moi ssh up`"),
        "{line}"
    );
}

#[test]
fn prune_orphans_asks_archives_then_deletes() {
    let s = server("orphans-prune");
    s.snapshot();
    // asked, and the answer is no: nothing is deleted
    let (code, out) = s.moi(&["monitors", "sync", "--prune-orphans"]);
    assert!(code == 0 || code == 1, "{out}");
    let asked = s.fixture.asked();
    let question = asked.iter().find(|q| q.contains("Delete these 4 monitors")).unwrap_or_else(|| panic!("{asked:#?}"));
    for name in ["Portainer Agent", "Scrutiny", "devbox (v1) updates", "Glances API"] {
        assert!(question.contains(name), "{question}");
    }
    assert!(out.contains("no monitor deleted"), "{out}");
    assert!(s.kuma.monitor_named("Scrutiny").is_some());
    assert!(s.archive().iter().all(|f| f.starts_with("export-")), "{:?}", s.archive());

    // yes: each is archived, then deleted
    s.fixture.answer("y");
    let (_, out) = s.moi(&["monitors", "sync", "--prune-orphans"]);
    assert!(out.contains("4 deleted"), "{out}");
    for name in ["Portainer Agent", "Scrutiny", "devbox (v1) updates", "Glances API"] {
        assert!(s.kuma.monitor_named(name).is_none(), "{name} still there");
    }
    let archived: Vec<String> = s.archive().into_iter().filter(|f| !f.starts_with("export-")).collect();
    assert_eq!(archived.len(), 4, "{archived:?}");
    let scrutiny = archived.iter().find(|f| f.ends_with("-23-Scrutiny.json")).unwrap();
    let copy: Value =
        serde_json::from_slice(&std::fs::read(s.overlay.join("var/lib/moi/archive/kuma").join(scrutiny)).unwrap())
            .unwrap();
    assert_eq!(copy["monitor"]["url"], "http://scrutiny-web:8080/api/health");
    assert_eq!(copy["heartbeats"]["count"], 1);
    assert_eq!(copy["why"], "orphan: container scrutiny-web does not exist");
}

#[test]
fn yes_skips_the_question_and_prune_keeps_its_meaning() {
    let s = server("orphans-yes");
    s.snapshot();
    let (_, out) = s.moi(&["monitors", "sync", "--prune-orphans", "--yes"]);
    assert!(s.fixture.asked().iter().all(|q| !q.contains("Delete these")));
    assert!(out.contains("4 deleted"), "{out}");
    // `--prune` alone deletes only what moi created: no orphan of somebody else's
    let s = server("orphans-prune-only");
    s.snapshot();
    s.moi(&["monitors", "sync", "--prune"]);
    assert!(s.kuma.monitor_named("Scrutiny").is_some());
}

#[test]
fn nothing_is_deleted_when_an_archive_copy_cannot_be_written() {
    let s = server("orphans-archive-fails");
    s.snapshot();
    // the archive's kuma directory cannot be made: a file stands where it would go
    s.host.create_dir_all(Path::new("/var/lib/moi/archive"), 0o700).unwrap();
    s.host.write(Path::new("/var/lib/moi/archive/kuma"), b"in the way", 0o600).unwrap();
    let (code, out) = s.moi(&["monitors", "sync", "--prune-orphans", "--yes"]);
    assert_eq!(code, 2, "the export before the first change fails first: {out}");
    for name in ["Portainer Agent", "Scrutiny", "devbox (v1) updates", "Glances API"] {
        assert!(s.kuma.monitor_named(name).is_some(), "{name} deleted without its copy");
    }
}

#[test]
fn a_failed_copy_of_one_orphan_keeps_them_all() {
    let s = server("orphans-one-copy-fails");
    s.snapshot();
    // the export exists already; one monitor's copy cannot be written
    let (_, _) = s.moi(&["monitors", "sync"]);
    assert!(s.archive().iter().any(|f| f.starts_with("export-")), "the first changing sync wrote the export");
    s.kuma.state().monitors.get_mut(&23).unwrap()["name"] = Value::from("Scrutiny");
    let now = cestmoi::host::unix_seconds(s.host.now());
    s.host.create_dir_all(Path::new(&format!("/var/lib/moi/archive/kuma/{now}-23-Scrutiny.json")), 0o700).unwrap();
    let (code, out) = s.moi(&["monitors", "sync", "--prune-orphans", "--yes"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("failed: Scrutiny: cannot write"), "{out}");
    assert!(out.contains("not deleted: another monitor's copy could not be written"), "{out}");
    for name in ["Portainer Agent", "Scrutiny", "devbox (v1) updates", "Glances API"] {
        assert!(s.kuma.monitor_named(name).is_some(), "{name} deleted");
    }
}

#[test]
fn the_first_changing_sync_exports_every_monitor_once() {
    let s = server("orphans-export");
    s.snapshot();
    s.moi(&["monitors", "sync"]);
    let exports: Vec<String> = s.archive().into_iter().filter(|f| f.starts_with("export-")).collect();
    assert_eq!(exports.len(), 1, "{exports:?}");
    let export: Value =
        serde_json::from_slice(&std::fs::read(s.overlay.join("var/lib/moi/archive/kuma").join(&exports[0])).unwrap())
            .unwrap();
    assert!(export.as_object().unwrap().len() >= 27, "every monitor: {export}");
    s.fixture.advance(std::time::Duration::from_secs(3600));
    s.moi(&["monitors", "sync", "--prune-orphans", "--yes"]);
    assert_eq!(s.archive().iter().filter(|f| f.starts_with("export-")).count(), 1, "once per server");
}

#[test]
fn orphan_after_is_a_setting() {
    let s = server("orphans-after");
    s.snapshot();
    let path = Path::new("/etc/moi/moi.toml");
    let text = s
        .host
        .read_to_string(path)
        .unwrap()
        .replace("[monitors.kuma]", "[monitors]\norphan_after = \"60d\"\n\n[monitors.kuma]");
    s.host.write(path, text.as_bytes(), 0o644).unwrap();
    let lines = s.orphan_lines();
    assert!(line_of(&lines, "devbox (v1) updates").is_none(), "37 days is not 60: {lines:#?}");
}
