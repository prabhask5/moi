//! No record is not a verdict. Every function that reads a record moi keeps in `moi.db` is named here:
//! those that compare now with it in [`RECORDED`], each with the test of its case where the record is
//! missing (it gives no verdict: never "came back", "changed", "gone" or "left over"), and the others
//! in [`NO_VERDICT`], with what they read. A new reader of a record that is in neither fails
//! [`every_reader_of_a_record_is_named_with_its_missing_record_case`].

#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::config::{self, Config, Paths};
use cestmoi::state::StateDir;
use common::server::{self, Server};

/// Each function that compares now with a record, `file::function`, and the test (`file::test`) where
/// the record is missing and it gives no verdict. Each of those tests also has the record there, so
/// that it is known to reach the comparison.
const RECORDED: &[(&str, &str)] = &[
    ("src/boot.rs::came_back", "tests/suite/records.rs::a_stack_with_no_record_from_before_the_boot_never_came_back"),
    (
        "src/boot.rs::came_back_now",
        "tests/suite/records.rs::a_stack_with_no_record_from_before_the_boot_never_came_back",
    ),
    (
        "src/boot.rs::stopped_before",
        "tests/suite/records.rs::a_stack_with_no_record_of_the_last_look_was_not_started_outside_moi",
    ),
    ("src/boot.rs::keep_before", "tests/suite/records.rs::a_stack_with_no_record_from_before_the_boot_never_came_back"),
    (
        "src/devbox.rs::updates_since",
        "tests/suite/records.rs::devbox_updates_with_no_record_of_the_last_look_are_none_since",
    ),
    (
        "src/clean/stacks.rs::seen",
        "tests/suite/clean.rs::the_backup_leaves_a_compose_project_out_once_it_was_left_over_for_a_week",
    ),
    (
        "src/clean/names.rs::tidy",
        "tests/suite/clean.rs::the_name_of_a_container_that_is_gone_leaves_the_settings_after_two_weeks",
    ),
    ("src/clean.rs::kept_ids", "tests/suite/records.rs::a_leftover_with_no_record_of_a_no_is_not_kept"),
    (
        "src/network.rs::keep",
        "tests/suite/records.rs::a_shared_network_gone_with_no_record_is_not_called_somebody_elses",
    ),
    (
        "src/firewall/firewalld.rs::record",
        "tests/suite/records.rs::with_no_record_of_what_moi_opened_nothing_is_closed",
    ),
    (
        "src/monitors.rs::look_for_foreign",
        "tests/suite/monitors.rs::a_push_monitor_with_no_record_of_what_moi_sent_gets_no_foreign_reports",
    ),
    ("src/beszel.rs::sleep_or_wake", "tests/suite/beszel.rs::a_devbox_found_asleep_with_no_record_has_no_since"),
    ("src/app/alerts.rs::look", "tests/suite/app.rs::what_was_down_before_the_first_look_does_not_ring"),
    (
        "src/backup/run.rs::may_go",
        "tests/suite/records.rs::with_no_record_of_an_upload_no_local_backup_is_held_off_this_server",
    ),
];

/// The other readers of a record: what they read is no comparison with now. Grouped by what it is.
const NO_VERDICT: &[(&str, &str)] = &[
    ("src/app/terminal.rs::keep_keys", "when somebody was signed out last: without it, no open shell is closed for it"),
    (
        "src/init/app.rs::keep_name",
        "the paths moi opened last without the sign-in: without it, they are opened once more",
    ),
    (
        "src/context/link.rs::now",
        "the address of the context link: without it, nothing is shared and the first copy makes one",
    ),
    ("src/context/link.rs::read", "how often the link was read: without it, never"),
    ("src/context/link.rs::expire", "the copy the link shows: without it, there is none to remove"),
    ("src/context/link.rs::answer", "the copy the link shows: without it, the link is closed"),
    // an answer of the user's, remembered so that it is not asked again: without it, moi asks
    ("src/audit/etc.rs::declined", "a no of the user's"),
    ("src/audit/large.rs::declined", "a no of the user's"),
    ("src/audit.rs::rebuilt", "the containers the user said their image makes again: without it, none"),
    ("src/audit.rs::keep_rebuilt", "the same record as it was, for the undo: without it, the undo removes it"),
    ("src/boot.rs::kept_on_list", "the user's yes to a stack on the boot list"),
    ("src/boot.rs::keep_on_list", "the user's yes to a stack on the boot list"),
    ("src/bundle.rs::kept_off", "the user's no to the bundle"),
    ("src/cli.rs::names_to_take_over", "the user's answer about a name"),
    ("src/cloudflare/rivals.rs::left_running", "the user's no to stopping a DDNS container"),
    ("src/devbox.rs::hand_made", "the user's no to a file of theirs in the proxy's folder"),
    ("src/beszel/install.rs::port", "the port moi's hub has on this server: without it, the first free one, kept"),
    ("src/snapshot/files.rs::open", "whether the history was looked at once: without it, it is, and counted"),
    ("src/fit.rs::kept", "a no of the user's to replacing an app of theirs: without it, asked"),
    (
        "src/fit.rs::replacing",
        "the containers the command that replaces an app marked, each until a time: without it, none is being replaced",
    ),
    (
        "src/fit.rs::waiting",
        "the apps of the user's that do not fit, for moi's screen: without it, no line until the daemon's next look",
    ),
    ("src/init/monitors.rs::replace", "what was decided about the watchdog and the status page: without one, asked"),
    (
        "src/monitors/install.rs::port",
        "the port moi's Uptime Kuma has on this server: without it, the first free one, kept",
    ),
    ("src/init/beszel.rs::decided", "an answer to init"),
    ("src/init/beszel.rs::look", "an answer to init"),
    ("src/init/beszel.rs::turn_off", "an answer to init"),
    ("src/init/groups.rs::domain_look", "an answer to init"),
    ("src/init/groups.rs::domain_ask", "an answer to init"),
    ("src/init/groups.rs::login_look", "an answer to init"),
    ("src/init/groups.rs::login_ask", "an answer to init"),
    ("src/init/homepage.rs::answer", "an answer to init"),
    ("src/init/monitors.rs::decided", "an answer to init"),
    ("src/init/monitors.rs::look", "an answer to init"),
    ("src/init/monitors.rs::where_alerts_go", "the phone, chosen for alerts: without it, asked"),
    (
        "src/monitors/alerts.rs::ntfy_leaves",
        "that ntfy is still to go: without it, it stays, and the next test push says so",
    ),
    ("src/daemon/jobs.rs::keep_monitors", "the same record: without it, nothing is asked of Uptime Kuma"),
    ("src/routes/doubles.rs::kept", "the user's choice between two routes"),
    ("src/routes/doubles.rs::keep_theirs", "the user's choice between two routes"),
    ("src/routes/recheck.rs::kept", "the user's choice about a route"),
    ("src/secret.rs::remove_unused", "the user's no to an unused secret, and the ones the cleanup removed before"),
    // what the last look found, said as of its time: without it, nothing is said
    ("src/beszel.rs::standing", "the last look"),
    ("src/clean.rs::standing", "the last look"),
    ("src/clean.rs::agreed", "the user's yes to something too large for the archive: without it, moi asks"),
    ("src/clean.rs::last_daily", "what the cleanup of the daily job did"),
    ("src/clean/held.rs::last", "what the last upload sent: without it, no backup holds anything"),
    ("src/clean/held.rs::wanted", "what the cleanup asked the next upload to take along"),
    ("src/clean/held.rs::room", "the repository's size after the last upload: without it, it counts as empty"),
    ("src/cloudflare.rs::standing", "the last look"),
    ("src/cloudflare/r2.rs::standing", "the last look"),
    ("src/firewall/ports.rs::standing", "the last look"),
    ("src/monitors.rs::standing", "the last look"),
    ("src/network.rs::standing", "the last look"),
    ("src/proxy/own.rs::standing", "the last look"),
    ("src/proxy/own.rs::declined", "the user's no to a reverse proxy of moi's: without it, moi asks"),
    ("src/proxy/own.rs::rival", "the user's choice between two reverse proxies: without it, moi asks"),
    ("src/screen.rs::waiting", "what the last looks left waiting"),
    ("src/devbox.rs::sleeps_warning", "devbox's last word on its sleeps"),
    ("src/init/groups.rs::not_connected", "what the last look could not reach"),
    ("src/monitors.rs::foreign", "what the last look found: `look_for_foreign`'s case holds it"),
    ("src/monitors.rs::paused", "the monitors moi paused, to resume them"),
    ("src/cloudflare/rivals.rs::overwrites", "what the last look found overwritten"),
    // an answer kept for a minute, asked again when it is older or missing
    ("src/devbox.rs::health_kept", "devbox's answer, asked again without it"),
    ("src/devbox.rs::status_kept", "devbox's answer, asked again without it"),
    ("src/devbox.rs::now_kept", "devbox's answer, asked again without it"),
    ("src/devbox.rs::seen", "when the gateway last said the devbox went to sleep: without it, the gateway is asked"),
    // when moi last did something, so that it does it again in time: without it, it is done now
    ("src/monitors.rs::keep_in_sync", "when the sync last ran: without it, it runs"),
    ("src/daemon.rs::note_update", "the last release noted"),
    ("src/restore/verify.rs::settling", "when the boot began settling: without it, it is not"),
    (
        "src/monitors/apply.rs::restarts",
        "when moi last made a Kuma 1.x start a push monitor: without it, nothing is waited for",
    ),
    ("src/restore/verify.rs::starting_look", "the last look at a boot that settles: without it, only since when"),
    ("src/beszel.rs::look", "when the hub was last asked"),
    ("src/monitors/apply.rs::export_once", "whether Kuma's monitors were exported once"),
    ("src/app/push.rs::sent", "the last pushes, for Settings"),
    ("src/app/activity.rs::booted", "the boot that was shown on lock screens last: without it, this one is"),
    ("src/app/push.rs::key_pair", "moi's own key for pushes: without it, a new one is made"),
    ("src/app/apps.rs::ink", "the inks each app has: without them, it is given some"),
    ("src/app/apps.rs::stopped", "the apps the user stopped: without it, none is"),
    ("src/backup/progress.rs::stored", "how far the backup is that runs"),
    ("src/backup/progress.rs::databases", "how many databases the last backup held"),
    ("src/devbox.rs::newest", "the newest devbox there is, as the daily look found it"),
    ("src/init/app.rs::keep", "the moi its services were started as: without it, they are started again"),
    ("src/init/app.rs::look", "the user's no to the app: without it, moi offers it"),
    ("src/init/app.rs::look_mcp", "the user's no to the connector: without it, moi offers it"),
    // what moi made, to know its own: without it, moi makes nothing of it its own, and names it so
    ("src/boot.rs::policies", "the restart policies moi set, to put them back"),
    (
        "src/clean/replaced.rs::all",
        "the containers moi's own replaced, with where their data was: without it, what they left is nobody's like any other",
    ),
    ("src/certificate.rs::kept", "the certificates moi made"),
    ("src/cloudflare/r2.rs::load", "the buckets moi made"),
    ("src/heal.rs::repairs", "the repairs moi made"),
    ("src/monitors/alerts.rs::made", "the alerts moi made"),
    ("src/monitors/names.rs::read", "the names moi gave its monitors"),
    (
        "src/state/record.rs::load",
        "a record moi keeps of what it made (the names, the cards, Cloudflare's pieces, the house, the router's port), with what it held when read",
    ),
    ("src/uninstall.rs::anything", "the status page moi made"),
    ("src/uninstall.rs::kuma", "the status page moi made"),
];

/// Every function in `src/` that reads a record of `moi.db` (`db.setting(…)`), as `file::function`.
fn readers() -> std::collections::BTreeSet<String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut out = std::collections::BTreeSet::new();
    let mut dirs = vec![root.join("src")];
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|e| e != "rs") {
                continue;
            }
            let text = std::fs::read_to_string(&path).unwrap();
            let file = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
            let mut function = String::new();
            for line in text.lines() {
                let words: Vec<&str> = line.split_whitespace().collect();
                if let Some(at) = words.iter().position(|w| *w == "fn")
                    && let Some(name) = words.get(at + 1)
                {
                    function = name.split(['(', '<']).next().unwrap_or_default().to_string();
                }
                if line.contains("db") && line.contains(".setting(") {
                    out.insert(format!("{file}::{function}"));
                }
            }
        }
    }
    out
}

#[test]
fn every_reader_of_a_record_is_named_with_its_missing_record_case() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let named: std::collections::BTreeSet<String> = RECORDED
        .iter()
        .map(|(f, _)| (*f).to_string())
        .chain(NO_VERDICT.iter().map(|(f, _)| (*f).to_string()))
        .collect();
    let found = readers();
    let new: Vec<&String> = found.difference(&named).collect();
    let stale: Vec<&String> = named.difference(&found).collect();
    assert!(
        new.is_empty(),
        "these read a record of moi.db and are named neither in RECORDED (with the test of their missing record) nor in NO_VERDICT: {new:?}"
    );
    assert!(stale.is_empty(), "named here, and no longer reading a record: {stale:?}");
    // each case is a test that is there
    for (function, case) in RECORDED {
        let (file, test) = case.split_once("::").unwrap();
        let text = std::fs::read_to_string(root.join(file)).unwrap();
        assert!(text.contains(&format!("#[test]\nfn {test}()")), "{function}: its case {case} is not a test");
    }
}

fn config(server: &Server, text: &str) -> Arc<Config> {
    common::write_config(&server.fixture, text, None);
    Arc::new(config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config)
}

fn state(server: &Server) -> (StateDir, cestmoi::state::db::Db) {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    let db = state.open_db(server.host.as_ref()).unwrap();
    (state, db)
}

/// A server with a DDNS stack that runs, started 30 seconds after the machine came up.
fn booted_with_ddns(test: &str) -> Server {
    let mut build = server::Build::debian();
    let mut ddns = server::container("ddns", "registry.example/ddns:1").compose("ddns", "ddns");
    ddns.0["State"]["StartedAt"] = "2026-01-01T00:00:00.000000000Z".into();
    build.container(ddns);
    build.file("/opt/ddns/compose.yaml", "services:\n  ddns:\n    image: registry.example/ddns:1\n");
    let server = build.open(test);
    let started = cestmoi::host::unix_seconds(cestmoi::host::parse_rfc3339("2026-01-01T00:00:00Z").unwrap());
    let up = cestmoi::host::unix_seconds(server.host.now()) - started + 30;
    server.host.write(Path::new("/proc/uptime"), format!("{up}.00 1.00\n").as_bytes(), 0o444).unwrap();
    server
}

const STOPPED_BEFORE: &str = r#"{"at":1,"running":[],"stopped":["/opt/ddns"]}"#;

#[test]
fn a_stack_with_no_record_from_before_the_boot_never_came_back() {
    let server = booted_with_ddns("records-came-back");
    let (_, db) = state(&server);
    // no record of what was stopped before the boot: nothing came back
    cestmoi::boot::keep_before(&db);
    assert_eq!(cestmoi::boot::came_back(&server.host, &db), Vec::<String>::new());
    // with it, the stack that was stopped and started with the boot did
    db.set_setting("boot.stacks", STOPPED_BEFORE);
    cestmoi::boot::keep_before(&db);
    assert_eq!(cestmoi::boot::came_back(&server.host, &db), ["/opt/ddns"]);
}

#[test]
fn a_stack_with_no_record_of_the_last_look_was_not_started_outside_moi() {
    let server = booted_with_ddns("records-started-outside");
    let config = config(&server, "[server]\nname = \"box\"\n\n[boot]\ncompose_up = [\"/opt/ddns\"]\n");
    let (_, db) = state(&server);
    // no record of the last look: nothing was started outside moi
    cestmoi::boot::boot_done(&server.host, &db);
    cestmoi::boot::started_outside(&server.host, &config, &db);
    assert!(server.host.changes().take().is_empty());
    // with one that saw it stopped after the boot was done, it was
    db.set_setting("boot.stacks", STOPPED_BEFORE);
    cestmoi::boot::started_outside(&server.host, &config, &db);
    let changes = server.host.changes().take();
    assert!(changes.iter().any(|c| c.what == "the stack /opt/ddns"), "{changes:?}");
}

#[test]
fn devbox_updates_with_no_record_of_the_last_look_are_none_since() {
    let server = server::Build::debian().open("records-devbox-updates");
    let (_, db) = state(&server);
    let change =
        devbox_core::kept::update(Some("v1.2.0"), "v1.3.0", "devbox's daily update found a newer release", "devbox");
    let line = serde_json::to_string(&devbox_core::talk::Kept { time: "2026-01-02T00:00:00Z".into(), change }).unwrap();
    server.host.create_dir_all(Path::new("/var/lib/devbox"), 0o755).unwrap();
    server.host.write(Path::new("/var/lib/devbox/changes.jsonl"), format!("{line}\n").as_bytes(), 0o600).unwrap();
    // no record of the last look: the update is known, not one since
    assert!(cestmoi::devbox::updates_since(server.host.as_ref(), &db).is_empty());
    // with a look before it, it is
    db.set_setting("devbox.update_seen", "2026-01-01T00:00:00Z");
    assert_eq!(cestmoi::devbox::updates_since(server.host.as_ref(), &db).len(), 1);
}

#[test]
fn a_leftover_with_no_record_of_a_no_is_not_kept() {
    let mut build = server::Build::debian();
    build.image(server::image(&["alpine:3.20"], 7, true));
    let server = build.open("records-clean-kept");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let id = format!("image:sha256:{}", server::id("alpine:3.20"));
    // no record of a no: offered, and not called kept
    let found = cestmoi::clean::survey(&server.host, &config, &state, Some(&db));
    assert!(found.kept.is_empty() && found.items.iter().any(|i| i.what == "alpine:3.20"), "{found:?}");
    // with one, it is kept
    let ids: Vec<&String> = found.items.iter().map(|i| &i.id).collect();
    db.set_setting("clean.kept", &serde_json::json!(ids).to_string());
    let found = cestmoi::clean::survey(&server.host, &config, &state, Some(&db));
    assert!(found.kept.iter().any(|k| k == "alpine:3.20"), "{id}: {found:?}");
}

#[test]
fn a_shared_network_gone_with_no_record_is_not_called_somebody_elses() {
    let server = server::Build::debian().open("records-network");
    let config = config(&server, "[server]\nname = \"box\"\n\n[network]\nshared = \"homelab\"\n");
    let (_, db) = state(&server);
    let docker = cestmoi::docker::Docker::new(Arc::clone(&server.host));
    // no record of who made it: moi says it has none, not that moi did not make it
    let kept = cestmoi::network::keep(&server.host, &docker, &config, &db, false).unwrap();
    let said = kept.standing.problems.join("\n");
    assert!(said.contains("moi has no record of making it"), "{said}");
    assert!(!said.contains("moi did not make it"), "{said}");
    // with moi's record of it, moi makes it again, and says nothing of whose it is
    db.set_setting("network.made", "homelab");
    let kept = cestmoi::network::keep(&server.host, &docker, &config, &db, false).unwrap();
    assert!(!kept.standing.problems.iter().any(|p| p.contains("record of making it")), "{kept:?}");
}

#[test]
fn with_no_record_of_what_moi_opened_nothing_is_closed() {
    let mut build = server::Build::debian();
    build.script("/usr/bin/firewall-cmd", "#!/bin/sh\n").command("firewall-cmd --state", "running\n");
    let server = build.open("records-firewalld");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    // no record of what moi opened in firewalld: nothing of moi's to be missing from it
    assert!(cestmoi::firewall::ports::look(&server.host, &config, &state).opened.is_empty());
    // with one, what moi opened is what the boot's check looks for
    db.set_setting("firewall.firewalld.opened", r#"[{"owner":"the proxy","port":8080,"proto":"tcp"}]"#);
    let opened = cestmoi::firewall::ports::look(&server.host, &config, &state).opened;
    assert_eq!(opened.len(), 1, "{opened:?}");
}

#[test]
fn with_no_record_of_an_upload_no_local_backup_is_held_off_this_server() {
    let server = server::Build::debian().open("records-backup-room");
    let config = config(&server, "[server]\nname = \"box\"\n\n[backup]\nlocal_dir = \"/srv/backups\"\n");
    // with a copy off this server
    let mut backup = config.backup.clone();
    backup.offsite.enabled = true;
    let (_, db) = state(&server);
    for run in ["2026-11-20_0330", "2026-11-21_0330"] {
        let dir = Path::new("/srv/backups").join(run);
        server.host.create_dir_all(&dir, 0o700).unwrap();
        server.host.write(&dir.join("configs.tar.gz"), b"FAKE archive", 0o600).unwrap();
    }
    let zone = cestmoi::devbox::zone(server.host.as_ref());
    let may_go =
        || cestmoi::backup::run::may_go(server.host.as_ref(), &db, &backup, "/srv/backups", &zone, "2026-11-21_0330");
    // no record of an upload: nothing is known to be held off this server, so nothing may go
    assert_eq!(may_go(), Vec::new());
    // with one, the run made before it ended may go; never the run just made
    db.set_setting("offsite.last_upload", &i64::MAX.to_string());
    assert_eq!(may_go(), [("2026-11-20_0330".to_string(), 12)]);
}
