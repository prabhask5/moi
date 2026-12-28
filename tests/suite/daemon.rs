//! The daemon: scheduling, the check and daily jobs, `moi status` (ARCHITECTURE.md § Daemon).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cestmoi::checks::Memory;
use cestmoi::cli;
use cestmoi::config::{self, Paths};
use cestmoi::daemon::{self, Daemon, Outcome};
use cestmoi::host::{FixtureHost, Host, parse_rfc3339, unix_seconds};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
}

/// The atlas fixture: Thursday 26 November 2026, 17:00 UTC — noon in New York.
fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    Server { host: fixture.clone(), fixture }
}

impl Server {
    fn daemon(&self) -> Daemon {
        let loaded = config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        Daemon::new(self.host.clone(), loaded).unwrap()
    }

    fn db(&self) -> Db {
        StateDir::new("/var/lib/moi").open_db(self.host.as_ref()).unwrap()
    }

    fn edit_config(&self, edit: impl FnOnce(String) -> String) {
        let path = Path::new("/etc/moi/moi.toml");
        let text = edit(self.host.read_to_string(path).unwrap());
        self.host.write(path, text.as_bytes(), 0o644).unwrap();
    }

    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }

    /// Pushes Kuma received, as `token status msg` (everything else on the network answers 200).
    fn kuma(&self) -> Arc<Mutex<Vec<String>>> {
        let seen: Arc<Mutex<Vec<String>>> = Arc::default();
        let log = seen.clone();
        self.fixture.set_http(Arc::new(move |_, raw| {
            let line = String::from_utf8_lossy(raw).lines().next().unwrap_or_default().to_string();
            if let Some(rest) = line.strip_prefix("GET /api/push/") {
                let (token, query) = rest.split_once('?').unwrap();
                let param = |name: &str| {
                    query
                        .split(['&', ' '])
                        .find_map(|p| p.strip_prefix(&format!("{name}=")))
                        .unwrap_or_default()
                        .replace("%20", " ")
                        .replace("%3A", ":")
                        .replace("%2C", ",")
                        .replace("%25", "%")
                        .replace("%2F", "/")
                        .replace("%3B", ";")
                        .replace("%28", "(")
                        .replace("%29", ")")
                        .replace("%2B", "+")
                        .replace("%5B", "[")
                        .replace("%5D", "]")
                };
                log.lock().unwrap().push(format!("{token} {} {}", param("status"), param("msg")));
            }
            b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}".to_vec()
        }));
        seen
    }

    fn bind(&self, owner: &str, token: &str) {
        self.db()
            .conn()
            .execute("INSERT INTO monitor_bindings (owner, push_token, updated_at) VALUES (?1, ?2, 0)", (owner, token))
            .unwrap();
    }
}

fn at(time: &str) -> i64 {
    unix_seconds(parse_rfc3339(time).unwrap())
}

/// (name, next) of every job that has a time to run at.
fn plan(daemon: &Daemon) -> Vec<(String, i64)> {
    daemon.jobs().iter().filter(|j| j.next != i64::MAX).map(|j| (j.name.clone(), j.next)).collect()
}

fn next(daemon: &Daemon, job: &str) -> i64 {
    daemon.jobs().iter().find(|j| j.name == job).unwrap_or_else(|| panic!("no job {job}")).next
}

fn names(ran: &[(String, Outcome)]) -> Vec<&str> {
    ran.iter().map(|(name, _)| name.as_str()).collect()
}

const START: &str = "2026-11-26T17:00:00Z";

#[test]
fn checks_run_at_start_and_then_on_their_interval_without_drift() {
    let s = server("daemon-intervals");
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    let mut daemon = s.daemon();
    let start = at(START);
    assert_eq!(
        plan(&daemon),
        [
            ("check:resources".to_string(), start),
            ("check:storage".to_string(), start),
            ("check:services".to_string(), start),
            ("daily".to_string(), at("2026-11-27T10:00:00Z")),
            ("backup".to_string(), at("2026-11-27T08:30:00Z")),
            ("drill".to_string(), at("2026-11-29T10:30:00Z")),
            ("storage:short-test".to_string(), at("2026-11-27T07:00:00Z")),
            ("storage:long-test".to_string(), at("2026-11-29T06:00:00Z")),
            ("monitors".to_string(), start + 300),
            ("boot".to_string(), start),
            ("verify".to_string(), start + 240),
        ],
        "checks are due at once; the daily job at 05:00 local time; the restore drill on Sunday at 05:30; self-tests at 02:00 and on Sunday at 01:00; the monitors every five minutes; this is the first start since the machine booted"
    );
    let ran = daemon.tick().unwrap();
    assert_eq!(names(&ran), ["check:resources", "check:storage", "check:services", "boot"]);
    assert_eq!((ran[0].1.status.as_str(), ran[0].1.message.as_str()), ("up", "OK: RAM 38%, swap 2%, CPU 48C"));
    assert_eq!(ran[2].1.message, "All 35 containers + 7 swarm services running, 17 app, 4 database, 10 edge checks OK");
    // recorded: results, and what the next run needs
    let db = s.db();
    assert_eq!(db.conn().query_row("SELECT count(*) FROM check_results", [], |r| r.get::<_, i64>(0)).unwrap(), 3);
    assert_eq!(Memory::load(&db, "resources").unwrap().values["cpu"], "9362000 8050000");
    // in the journal under each check's own tag
    let tags: Vec<String> = s
        .fixture
        .journal_entries()
        .iter()
        .map(|e| e.iter().find(|(k, _)| k == "SYSLOG_IDENTIFIER").unwrap().1.clone())
        .collect();
    assert_eq!(
        tags,
        ["moi-check-resources", "moi-check-storage", "moi-check-services", "moi", "moi", "moi"],
        "{:?}",
        s.fixture.journal_entries()
    );
    // after them, what the boot job changed, under moi's own tag, each with its job
    for entry in &s.fixture.journal_entries()[3..] {
        assert!(entry.contains(&("MOI_JOB".to_string(), "the daemon's job boot".to_string())), "{entry:?}");
    }
    assert_eq!(s.fixture.journal_entries()[0][0].1, "up: OK: RAM 38%, swap 2%, CPU 48C");

    // nothing is due until five minutes have passed
    assert_eq!(daemon.tick().unwrap(), []);
    s.fixture.advance(Duration::from_secs(299));
    // (four minutes after this boot its verification ran; no check did)
    assert_eq!(names(&daemon.tick().unwrap()), ["verify"]);
    s.fixture.advance(Duration::from_secs(1));
    // (the three checks, and the look at the monitors)
    assert_eq!(names(&daemon.tick().unwrap()), ["check:resources", "check:storage", "check:services", "monitors"]);
    // a run that starts late does not push the schedule back: still on the five-minute grid
    s.fixture.advance(Duration::from_secs(317));
    // (and the boot's verification, which found the fixture's daemon not running: while the boot settles
    // it looks again each minute, up to ten minutes after it)
    let ran = daemon.tick().unwrap();
    assert_eq!(names(&ran), ["check:resources", "check:storage", "check:services", "monitors", "verify"]);
    assert_eq!(daemon.jobs()[0].next, start + 900);
    // ticks that passed while nothing could run are skipped, not made up for
    s.fixture.advance(Duration::from_secs(3 * 3600));
    // (the verification looks again at what is still not back since the boot, once)
    let ran = daemon.tick().unwrap();
    assert_eq!(names(&ran), ["check:resources", "check:storage", "check:services", "monitors", "verify"]);
    assert_eq!(daemon.tick().unwrap(), []);
    let next = daemon.jobs()[0].next;
    assert_eq!(((next - start) % 300, next > start + 3 * 3600 + 617), (0, true));
    assert_eq!(db.conn().query_row("SELECT count(*) FROM check_results", [], |r| r.get::<_, i64>(0)).unwrap(), 12);
}

#[test]
fn every_scheduled_check_is_pushed_once_and_a_manual_check_changes_nothing() {
    let s = server("daemon-push");
    // not the first start since boot: no boot tasks and no post-boot verification (which pushes too)
    s.daemon();
    s.db().conn().execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('daemon.boot_id', '3f2c1a9e-7b4d-4c1e-9a55-0d6f2b8e4c11')", []).unwrap();
    s.db().conn().execute("DELETE FROM settings WHERE key = 'verify.pending_boot'", []).unwrap();
    let pushes = s.kuma();
    let mut daemon = s.daemon();
    s.bind("check:resources", "FAKEresourcesTok01");
    s.bind("check:storage", "FAKEstorageTok0003");
    daemon.tick().unwrap();
    assert_eq!(
        *pushes.lock().unwrap(),
        [
            "FAKEresourcesTok01 up OK: RAM 38%, swap 2%, CPU 48C",
            "FAKEstorageTok0003 up OK: nvme0n1 3% worn, nvme0n1 34C, sda 31C, / 31% used, /mnt/storage 19% used"
        ],
        "the services check has no bound monitor yet: nothing is pushed for it"
    );
    // the machine works hard for five minutes
    s.host.write(Path::new("/proc/stat"), b"cpu  1028500 2000 300000 8001000 50500 0 10000 0 0 0\n", 0o644).unwrap();
    // someone runs the check by hand, several times: what the daemon stored stays exactly as it was
    let stored = Memory::load(&s.db(), "resources").unwrap();
    for _ in 0..3 {
        assert_eq!(s.moi(&["check", "resources"]).1, "up: OK: CPU 95%, RAM 38%, swap 2%, CPU 48C\n");
    }
    assert_eq!(Memory::load(&s.db(), "resources").unwrap(), stored);
    assert_eq!(pushes.lock().unwrap().len(), 2, "and nothing was pushed");
    // the daemon's next run counts it once: hot for one run is not an alert yet
    s.fixture.advance(Duration::from_secs(300));
    let ran = daemon.tick().unwrap();
    assert_eq!(ran[0].1.message, "OK: CPU 95%, RAM 38%, swap 2%, CPU 48C");
    assert_eq!(Memory::load(&s.db(), "resources").unwrap().sustained["cpu"], 1);
    assert_eq!(pushes.lock().unwrap().len(), 4);
}

#[test]
fn the_daily_job_snapshots_audits_and_reports_freshness() {
    let s = server("daemon-daily");
    let pushes = s.kuma();
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    let mut daemon = s.daemon();
    s.bind("freshness:snapshot", "FAKEfreshnessTok05");
    daemon.tick().unwrap();
    assert!(!s.host.exists(Path::new("/var/lib/moi/state/CONTEXT.md")), "not before its time");
    s.fixture.set_now(parse_rfc3339("2026-11-27T10:00:00Z").unwrap());
    let ran = daemon.tick().unwrap();
    let daily = ran.iter().find(|(name, _)| name == "daily").expect("the daily job ran at 05:00 local time");
    assert_eq!((daily.1.status.as_str(), daily.1.message.as_str()), ("ok", "snapshot OK, 1 changes today"));
    for file in ["state/snapshot/meta/hostname", "state/CONTEXT.md", "state/audit.md"] {
        assert!(s.host.exists(&Path::new("/var/lib/moi").join(file)), "{file}");
    }
    assert_eq!(pushes.lock().unwrap().last().unwrap(), "FAKEfreshnessTok05 up snapshot OK, 1 changes today");
    assert!(
        s.fixture.docker_requests().iter().all(|r| r.starts_with("GET ") || r.contains("/exec")),
        "the daemon changed nothing in Docker"
    );
    // tomorrow, same time; nothing changed on the machine, so nothing new is recorded
    assert_eq!(daemon.jobs().iter().find(|j| j.name == "daily").unwrap().next, at("2026-11-28T10:00:00Z"));
    s.fixture.set_now(parse_rfc3339("2026-11-28T10:00:00Z").unwrap());
    let ran = daemon.tick().unwrap();
    assert_eq!(ran.iter().find(|(name, _)| name == "daily").unwrap().1.message, "snapshot OK, 0 changes today");
}

// ------------------------------------------------------------------ SMART self-tests

const SELF_TEST_PROBES: [&str; 2] =
    ["smartctl --json -c -l selftest -d nvme /dev/nvme0n1", "smartctl --json -c -l selftest -d sat /dev/sda"];

/// What the self-test jobs asked smartctl since the last call.
fn smartctl_since(s: &Server, before: usize) -> Vec<String> {
    s.fixture
        .commands_run()
        .into_iter()
        .skip(before)
        .filter(|c| c.starts_with("smartctl") && !c.contains(" -H "))
        .collect()
}

fn run_job(daemon: &mut Daemon, job: &str) -> Outcome {
    assert!(daemon.trigger(job), "no job {job}");
    let ran = daemon.tick().unwrap();
    ran.into_iter().find(|(name, _)| name == job).unwrap_or_else(|| panic!("{job} did not run")).1
}

#[test]
fn smart_self_tests_start_on_one_disk_after_the_other_at_their_times() {
    let s = server("daemon-self-tests");
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    let before = s.fixture.commands_run().len();
    let short = run_job(&mut daemon, "storage:short-test");
    assert_eq!((short.status.as_str(), short.message.as_str()), ("ok", "short self-test started on nvme0n1, sda"));
    assert_eq!(
        smartctl_since(&s, before),
        [
            SELF_TEST_PROBES[0],
            "smartctl -t short -d nvme /dev/nvme0n1",
            SELF_TEST_PROBES[1],
            "smartctl -t short -d sat /dev/sda"
        ]
    );
    // the next one tomorrow at 02:00 local time; the long test on Sunday
    assert_eq!(next(&daemon, "storage:short-test"), at("2026-11-27T07:00:00Z"));
    let before = s.fixture.commands_run().len();
    let long = run_job(&mut daemon, "storage:long-test");
    assert_eq!(long.message, "long self-test started on nvme0n1, sda");
    assert!(smartctl_since(&s, before).contains(&"smartctl -t long -d sat /dev/sda".to_string()));
    assert_eq!(next(&daemon, "storage:long-test"), at("2026-11-29T06:00:00Z"));
    // smartctl refusing to start one is a failed job that names the disk
    s.fixture.add_command("smartctl -t short -d sat /dev/sda", 4, "");
    let failed = run_job(&mut daemon, "storage:short-test");
    assert_eq!(
        (failed.status.as_str(), failed.message.as_str()),
        ("failed", "short self-test started on nvme0n1; not started on sda (smartctl exit 4)")
    );
}

#[test]
fn a_self_test_waits_for_a_backup_and_never_starts_over_a_running_one() {
    let s = server("daemon-self-tests-skipped");
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    // a backup reads the disks: the test is skipped until its next time
    assert!(daemon.begin("backup"));
    let before = s.fixture.commands_run().len();
    let skipped = run_job(&mut daemon, "storage:long-test");
    assert_eq!((skipped.status.as_str(), skipped.message.as_str()), ("skipped", "skipped: the backup is running"));
    assert_eq!(smartctl_since(&s, before), Vec::<String>::new());
    assert_eq!(next(&daemon, "storage:long-test"), at("2026-11-29T06:00:00Z"));

    // a disk that is testing already is left to finish
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cases/self-test-running");
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&common::scratch("daemon-self-tests-running"))
            .unwrap(),
    );
    let s = Server { host: fixture.clone(), fixture };
    let mut daemon = s.daemon();
    let before = s.fixture.commands_run().len();
    let running = run_job(&mut daemon, "storage:short-test");
    assert_eq!(
        (running.status.as_str(), running.message.as_str()),
        ("ok", "a self-test is running already on nvme0n1, sda")
    );
    assert_eq!(smartctl_since(&s, before), SELF_TEST_PROBES);
}

#[test]
fn a_self_test_schedule_can_be_turned_off_and_a_bad_one_is_refused() {
    let s = server("daemon-self-tests-config");
    s.edit_config(|t| {
        t.replace("[checks.storage]\n", "[checks.storage]\nself_test = { short = \"off\", long = \"Sat 03:00\" }\n")
    });
    let daemon = s.daemon();
    assert!(!daemon.jobs().iter().any(|j| j.name == "storage:short-test"));
    assert_eq!(next(&daemon, "storage:long-test"), at("2026-11-28T08:00:00Z"));
    let (code, out) = s.moi(&["config", "check"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("[checks.storage.self_test]\nlong = \"Sat 03:00\"\nshort = \"off\"\n"), "{out}");
    s.edit_config(|t| t.replace("long = \"Sat 03:00\"", "long = \"sometimes\""));
    let (code, out) = s.moi(&["config", "check"]);
    assert_eq!(code, 2);
    assert!(out.contains("checks.storage.self_test.long"), "{out}");
    assert!(out.contains("or \"off\""), "{out}");
}

#[test]
fn a_calendar_job_missed_while_the_machine_was_off_runs_five_minutes_after_start() {
    let daily = |daemon: &Daemon| daemon.jobs().iter().find(|j| j.name == "daily").unwrap().next;
    let start = at(START);
    let last_run = |s: &Server, when: &str| {
        s.daemon();
        s.db()
            .conn()
            .execute(
                "INSERT OR REPLACE INTO schedule_runs (job, last_run, last_status) VALUES ('daily', ?1, 'ok')",
                [at(when)],
            )
            .unwrap();
    };
    // never run (a new install): wait for its time
    let s = server("daemon-persistent-new");
    assert_eq!(daily(&s.daemon()), at("2026-11-27T10:00:00Z"));
    // ran this morning: next is tomorrow
    let s = server("daemon-persistent-today");
    last_run(&s, "2026-11-26T10:00:04Z");
    assert_eq!(daily(&s.daemon()), at("2026-11-27T10:00:00Z"));
    // last ran two days ago — the machine was off this morning: catch up shortly after start, not at once
    let s = server("daemon-persistent-missed");
    last_run(&s, "2026-11-24T10:00:04Z");
    let mut daemon = s.daemon();
    assert_eq!(daily(&daemon), start + 300);
    assert!(!names(&daemon.tick().unwrap()).contains(&"daily"));
    s.fixture.advance(Duration::from_secs(300));
    assert!(names(&daemon.tick().unwrap()).contains(&"daily"));
    assert_eq!(daily(&daemon), at("2026-11-27T10:00:00Z"), "then back on its calendar");
    // and a restart right after does not run it again
    assert_eq!(daily(&s.daemon()), at("2026-11-27T10:00:00Z"));
}

#[test]
fn a_job_that_fails_is_reported_and_tried_again_at_its_next_time() {
    // a machine on which part of the state directory cannot be written (a full or failing disk)
    let case = common::scratch("daemon-failure-case");
    std::fs::write(case.join("unwritable"), "/var/lib/moi/state/snapshot\n").unwrap();
    let overlay = common::scratch("daemon-failure");
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&overlay)
            .unwrap(),
    );
    let s = Server { host: fixture.clone(), fixture };
    let pushes = s.kuma();
    let mut daemon = s.daemon();
    s.bind("freshness:snapshot", "FAKEfreshnessTok05");
    daemon.trigger("daily");
    let ran = daemon.tick().unwrap();
    let daily = &ran.iter().find(|(name, _)| name == "daily").unwrap().1;
    assert_eq!(daily.status, "failed", "{}", daily.message);
    assert!(
        pushes.lock().unwrap().last().unwrap().starts_with("FAKEfreshnessTok05 down snapshot failed: "),
        "{:?}",
        pushes.lock().unwrap()
    );
    // the daemon lives on: the other jobs ran, and the daily job waits for its next time
    assert_eq!(names(&ran)[..3], ["check:resources", "check:storage", "check:services"]);
    assert_eq!(daemon.jobs().iter().find(|j| j.name == "daily").unwrap().next, at("2026-11-27T10:00:00Z"));
    assert_eq!(
        s.db()
            .conn()
            .query_row("SELECT last_status FROM schedule_runs WHERE job = 'daily'", [], |r| r.get::<_, String>(0))
            .unwrap(),
        "failed"
    );
}

#[test]
fn status_says_what_ran_and_what_comes_next() {
    let s = server("daemon-status");
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    let status = daemon.status();
    assert_eq!(
        (status["running"].as_bool(), status["started"].as_str(), status["jobs"].as_array().unwrap().len()),
        (Some(true), Some(START), 16)
    );
    assert_eq!(
        status["jobs"][0],
        serde_json::json!({
            "name": "check:resources", "running": false, "next": "2026-11-26T17:05:00Z",
            "last": { "at": START, "status": "up", "message": "OK: RAM 38%, swap 2%, CPU 48C", "duration_ms": status["jobs"][0]["last"]["duration_ms"] },
        })
    );
    assert_eq!(
        status["jobs"][3],
        serde_json::json!({ "name": "daily", "running": false, "next": "2026-11-27T10:00:00Z", "last": null })
    );
    // asking for a job by name makes it due now; an unknown name is refused
    assert!(daemon.trigger("daily") && !daemon.trigger("nope"));
    assert!(names(&daemon.tick().unwrap()).contains(&"daily"));
}

#[test]
fn moi_status_asks_the_running_daemon_and_says_when_there_is_none() {
    let s = server("daemon-ipc");
    // no daemon: exit 1, and what the last one left behind
    let (code, out) = s.moi(&["status"]);
    assert_eq!(
        (code, out.as_str()),
        (1, "daemon: not running: nothing reports to Uptime Kuma, and no backups run. `moi doctor --fix` starts it\n")
    );
    s.daemon().tick().unwrap();
    let (code, out) = s.moi(&["status"]);
    assert_eq!(code, 1);
    // the last run, local with the zone's name, with what it said: kept for the next daemon too
    assert!(out.contains("  check:resources    up at 12:00 EST"), "{out}");
    assert!(out.contains(": OK: RAM 38%, swap 2%, CPU 48C\n"), "{out}");
    assert!(!out.contains("UTC"), "{out}");

    // the service, as systemd would start it
    s.fixture.set_env("NOTIFY_SOCKET", "/run/systemd/notify");
    s.fixture.set_env("WATCHDOG_USEC", "60000000");
    let daemon = s.daemon();
    std::thread::spawn(move || daemon.run());
    let asked = (0..200).find_map(|_| {
        std::thread::sleep(Duration::from_millis(25));
        daemon::ask(s.host.as_ref(), &serde_json::json!({ "cmd": "status" }))
            // jobs run on threads of their own: wait for all three checks and systemd's two notices
            // (what a job did before the daemon started is remembered, message and all)
            .filter(|status| {
                (0..3).all(|job| status["jobs"][job]["last"].is_object() && status["jobs"][job]["running"] == false)
                    && s.fixture.notifications().len() >= 2
            })
    });
    let status = asked.expect("the daemon answers on its socket and has run its checks");
    assert_eq!(status["jobs"][0]["last"]["message"], "OK: RAM 38%, swap 2%, CPU 48C");
    let told = s.fixture.notifications();
    assert_eq!(told[0], "READY=1");
    assert!(told[1].starts_with("WATCHDOG=1\nSTATUS=16 jobs, "), "{told:?}");
    assert!(
        !told.iter().any(|t| t.contains("heal:")),
        "jobs that wait to be asked for are not announced as next: {told:?}"
    );

    let (code, out) = s.moi(&["status"]);
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], format!("daemon: running since 12:00 EST (moi {})", env!("CARGO_PKG_VERSION")));
    // the daemon's first start since the boot: until its limit, what is not back is starting
    assert_eq!(lines[1], "starting after a reboot (0s)");
    assert!(lines[2].starts_with("  check:resources    up at 12:00 EST"), "{out}");
    assert!(lines[2].ends_with(": OK: RAM 38%, swap 2%, CPU 48C"), "{out}");
    assert_eq!(lines[3], "                     next 12:05 EST");
    assert_eq!(lines[8], "  daily              not run yet");
    assert_eq!(lines[9], "                     next tomorrow 05:00 EST");
    // every job says when it runs: a job with no time of its own, what starts it
    assert!(
        out.contains(
            "  snapshot           not run yet\n                     runs after the next change on the server\n"
        ),
        "{out}"
    );
    assert!(!out.contains("UTC"), "{out}");
    let (_, json) = s.moi(&["status", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(
        (v["ok"].as_bool(), v["running"].as_bool(), v["jobs"][3]["name"].as_str()),
        (Some(true), Some(true), Some("daily"))
    );
    // the socket is private to root, and requests it does not know are refused
    use std::os::unix::fs::PermissionsExt;
    let socket = common::scratch_path("daemon-ipc").join("run/moi.sock");
    assert_eq!(std::fs::metadata(socket).unwrap().permissions().mode() & 0o777, 0o600);
    assert_eq!(
        daemon::ask(s.host.as_ref(), &serde_json::json!({ "cmd": "run", "job": "nope" })).unwrap(),
        serde_json::json!({ "ok": false, "error": "no such job: nope" })
    );
    assert_eq!(
        daemon::ask(s.host.as_ref(), &serde_json::json!({ "cmd": "run", "job": "daily" })).unwrap(),
        serde_json::json!({ "ok": true })
    );
    // (the daily job does a good deal: up to 30 s on a loaded machine; a run remembered from before the
    // daemon started is not this one)
    let ran = (0..1200).any(|_| {
        std::thread::sleep(Duration::from_millis(25));
        daemon::ask(s.host.as_ref(), &serde_json::json!({ "cmd": "status" })).is_some_and(|status| {
            let last = &status["jobs"][3]["last"];
            last["status"] == "ok" && last["message"] != "before the daemon last started"
        })
    });
    let last = daemon::ask(s.host.as_ref(), &serde_json::json!({ "cmd": "status" })).map(|st| st["jobs"][3].clone());
    assert!(ran, "a triggered job runs without waiting for its time: {last:?}");
}

// ------------------------------------------------------------------ watching: changes, debounce, heal triggers

use cestmoi::daemon::watch::{self, Debounce};
use cestmoi::docker::Event;
use common::fake_kuma::FakeKuma;

fn docker_event(kind: &str, action: &str, name: &str) -> Event {
    Event {
        kind: kind.into(),
        action: action.into(),
        id: "0123abcd".into(),
        attributes: [("name".to_string(), name.to_string())].into(),
        time: 0,
    }
}

#[test]
fn a_burst_of_changes_is_one_snapshot_and_endless_changes_do_not_postpone_it_forever() {
    let mut debounce = Debounce::default();
    assert_eq!(debounce.due_at(), None);
    // fifty events within a second
    for _ in 0..50 {
        debounce.note(1000);
    }
    assert_eq!(debounce.due_at(), Some(1120), "two minutes of quiet");
    debounce.note(1100);
    assert_eq!(debounce.due_at(), Some(1220), "a later change waits again");
    // changes that never stop: fifteen minutes after the first one, no later
    for t in (1100..3000).step_by(60) {
        debounce.note(t);
    }
    assert_eq!(debounce.due_at(), Some(1900));
    assert!(debounce.take());
    assert_eq!((debounce.due_at(), debounce.take()), (None, false));
}

#[test]
fn the_daemon_snapshots_once_after_a_burst_and_keeps_up_with_continuous_change() {
    let s = server("daemon-debounce");
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    let start = at(START);
    assert_eq!(next(&daemon, "snapshot"), i64::MAX, "nothing changed: no snapshot is planned");
    // a deploy: fifty container events in ten seconds
    for i in 0..50 {
        if i % 5 == 0 {
            s.fixture.advance(Duration::from_secs(1));
        }
        daemon.docker_event(&docker_event("container", "start", "jellyfin"));
    }
    assert_eq!(next(&daemon, "snapshot"), start + 10 + 120);
    s.fixture.advance(Duration::from_secs(119));
    assert!(!names(&daemon.tick().unwrap()).contains(&"snapshot"), "still within the quiet time");
    s.fixture.advance(Duration::from_secs(1));
    let ran = daemon.tick().unwrap();
    let snapshot = &ran.iter().find(|(name, _)| name == "snapshot").expect("one snapshot").1;
    assert_eq!(
        (snapshot.status.as_str(), snapshot.message.as_str()),
        // Traefik's files in /etc/dokploy are Dokploy's data
        ("ok", "154 files changed: initial snapshot of atlas; state bundle pushed")
    );
    assert_eq!(next(&daemon, "snapshot"), i64::MAX);
    s.fixture.advance(Duration::from_secs(600));
    assert!(!names(&daemon.tick().unwrap()).contains(&"snapshot"), "one burst, one snapshot");

    // a machine that never rests: an event every minute. A snapshot every fifteen minutes, not never.
    let began = unix_seconds(s.host.now());
    let mut snapshots = Vec::new();
    for minute in 0..40 {
        daemon.file_changed(Path::new("/etc/hosts"));
        s.fixture.advance(Duration::from_secs(60));
        if names(&daemon.tick().unwrap()).contains(&"snapshot") {
            snapshots.push(minute + 1);
        }
    }
    assert_eq!(snapshots, [15, 30], "minutes after the first change (began at {began})");
}

#[test]
fn only_changes_to_the_setup_count() {
    // engine events: moi's own exec calls and health checks must not make it snapshot itself
    for (kind, action, counts) in [
        ("container", "start", true),
        ("container", "die", true),
        ("container", "create", true),
        ("container", "destroy", true),
        ("container", "exec_create: pg_isready -q", false),
        ("container", "exec_start: pg_isready -q", false),
        ("container", "health_status: healthy", false),
        ("container", "attach", false),
        ("network", "create", true),
        ("network", "connect", false),
        ("volume", "destroy", true),
        ("service", "update", true),
        ("image", "pull", false),
    ] {
        assert_eq!(watch::matters(&docker_event(kind, action, "x")), counts, "{kind} {action}");
    }
    // files: editors and package tools leave droppings
    for (path, noise) in [
        ("/etc/hosts", false),
        ("/etc/systemd/system/moi.service", false),
        ("/etc/cron.d/backup", false),
        ("/etc/.hosts.swp", true),
        ("/etc/hosts~", true),
        ("/etc/4913", true),
        ("/etc/ssh/sshd_config.dpkg-new", true),
        ("/etc/ld.so.cache", true),
        ("/etc/mtab", true),
        ("/etc/moi/.moi.toml.moi-tmp.4242", true),
        ("/etc/.pwd.lock", true),
        // what no walker records wakes no snapshot: a lock and a log, by the names of the one list
        ("/opt/yams/config/qbittorrent/qBittorrent/lockfile", true),
        ("/opt/services/n8n/app.log.1.gz", true),
        ("/opt/services/n8n/flake.lock", false),
    ] {
        assert_eq!(watch::noise(Path::new(path)), noise, "{path}");
    }
    let s = server("daemon-noise");
    let mut daemon = s.daemon();
    daemon.docker_event(&docker_event("container", "exec_start: redis-cli ping", "outline-redis"));
    daemon.file_changed(Path::new("/etc/.hosts.swp"));
    assert_eq!(next(&daemon, "snapshot"), i64::MAX);
    daemon.file_changed(Path::new("/etc/hosts"));
    assert_eq!(next(&daemon, "snapshot"), at(START) + 120);
}

#[test]
fn the_right_directories_are_watched() {
    let s = server("daemon-watch-dirs");
    let config = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config;
    let dirs = watch::dirs(s.host.as_ref(), &config, &cestmoi::docker::Docker::new(s.host.clone()));
    let has = |dir: &str| dirs.iter().any(|d| d == Path::new(dir));
    // /etc and everything below it, the scripts, compose projects, the file a heal rule waits for
    for dir in [
        "/etc",
        "/etc/moi",
        "/etc/cron.d",
        "/etc/systemd/system",
        "/etc/dokploy/traefik",
        "/opt/scripts",
        "/opt/yams",
        "/opt/services/monitoring/uptime-kuma",
    ] {
        assert!(has(dir), "{dir} should be watched: {dirs:?}");
    }
    assert!(!has("/var/lib/moi") && !has("/var/lib/moi/state"), "never moi's own state");
    // what a deployer writes again and an app's logs change on their own (`deployers::remade`): not
    // watched, also with nothing in `capture.etc_exclude` to say so
    let mut bare = config.clone();
    bare.capture.etc_exclude.clear();
    let watched = watch::dirs(s.host.as_ref(), &bare, &cestmoi::docker::Docker::new(s.host.clone()));
    assert!(watched.iter().any(|d| d == Path::new("/etc/dokploy/traefik")), "{watched:?}");
    assert!(!watched.iter().any(|d| d.starts_with("/etc/dokploy/logs")), "{watched:?}");
    assert!(
        !has("/var/spool/cron/crontabs") || s.host.exists(Path::new("/var/spool/cron/crontabs")),
        "directories that are not there are left out"
    );
    let mut sorted = dirs.clone();
    sorted.sort();
    sorted.dedup();
    assert_eq!(dirs, sorted, "sorted, each once");
}

/// dokploy-traefik without the homelab network.
fn traefik_off_network(s: &Server) {
    let list: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    let id = list.as_array().unwrap().iter().find(|c| c["Names"][0] == "/dokploy-traefik").unwrap()["Id"]
        .as_str()
        .unwrap()
        .to_string();
    let mut traefik: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join(format!("docker/containers/{id}/json.json"))).unwrap(),
    )
    .unwrap();
    traefik["NetworkSettings"]["Networks"].as_object_mut().unwrap().remove("homelab");
    s.fixture.set_docker(&format!("/containers/{id}/json"), &traefik.to_string());
    s.fixture.set_docker("/containers/dokploy-traefik/json", &traefik.to_string());
}

fn posts(s: &Server) -> Vec<String> {
    s.fixture.docker_requests().into_iter().filter(|r| r.starts_with("POST") && !r.contains("/exec")).collect()
}

#[test]
fn the_proxy_is_put_back_on_its_network_when_docker_restarts_it() {
    let s = server("daemon-heal-event");
    // the user hears of every repair of the proxy's network: its reports are what the services message says
    s.edit_config(|t| t.replace("name = \"traefik-homelab\"\n", "name = \"traefik-homelab\"\ntell = \"always\"\n"));
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    // it restarts and is where it belongs: the rule looks and does nothing
    daemon.docker_event(&docker_event("container", "start", "dokploy-traefik"));
    let ran = daemon.tick().unwrap();
    assert_eq!(ran.iter().find(|(name, _)| name == "heal:traefik-homelab").unwrap().1.message, "nothing to do");
    assert_eq!(posts(&s), Vec::<String>::new());
    // other containers and other actions do not fire it
    daemon.docker_event(&docker_event("container", "start", "jellyfin"));
    daemon.docker_event(&docker_event("container", "die", "dokploy-traefik"));
    assert_eq!(next(&daemon, "heal:traefik-homelab"), i64::MAX);

    // a Dokploy update recreates it without the network
    traefik_off_network(&s);
    daemon.docker_event(&docker_event("container", "start", "dokploy-traefik"));
    let ran = daemon.tick().unwrap();
    let healed = &ran.iter().find(|(name, _)| name == "heal:traefik-homelab").unwrap().1;
    assert_eq!(healed.message, "[traefik had lost the homelab network: reconnected; next check confirms the fix]");
    assert_eq!(posts(&s), ["POST /networks/homelab/connect"]);
    let logged: Vec<String> = s.fixture.journal_entries().iter().map(|e| e[0].1.clone()).collect();
    assert!(logged.iter().any(|m| m == "heal traefik-homelab: dokploy-traefik start"), "{logged:?}");

    // the next services message says so, once (the fixture's traefik is still off the network, so the
    // check also fires the rule itself: both reports appear)
    let (_, manual) = s.moi(&["check", "services"]);
    assert!(
        manual.contains("[traefik had lost the homelab network: reconnected; next check confirms the fix] "),
        "{manual}"
    );
    s.fixture.advance(Duration::from_secs(300));
    let ran = daemon.tick().unwrap();
    let services = &ran.iter().find(|(name, _)| name == "check:services").unwrap().1;
    assert_eq!(
        services
            .message
            .matches("[traefik had lost the homelab network: reconnected; next check confirms the fix] ")
            .count(),
        2,
        "{}",
        services.message
    );
    s.fixture.advance(Duration::from_secs(300));
    let ran = daemon.tick().unwrap();
    let services = &ran.iter().find(|(name, _)| name == "check:services").unwrap().1;
    assert_eq!(
        services.message.matches("[traefik had lost").count(),
        1,
        "the queued report was said once: {}",
        services.message
    );
}

#[test]
fn a_changed_file_runs_its_rule_and_what_the_rule_says_joins_the_services_message() {
    let s = server("daemon-heal-path");
    // the user hears of every repair of this rule: what it says is the services message
    s.edit_config(|t| {
        t.replace("name = \"traefik-config-guard\"\n", "name = \"traefik-config-guard\"\ntell = \"always\"\n")
    });
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    let guard = "/etc/moi/hooks/traefik-config-guard.py";
    // the guard looks and finds nothing to fix: nothing is reported
    s.fixture.add_command(guard, 0, "");
    daemon.file_changed(Path::new("/etc/dokploy/traefik/traefik.yml"));
    let ran = daemon.tick().unwrap();
    assert_eq!(ran.iter().find(|(name, _)| name == "heal:traefik-config-guard").unwrap().1.message, "nothing to do");
    assert!(s.fixture.commands_run().iter().any(|c| c == guard));
    // another file in that directory is not the rule's business
    daemon.file_changed(Path::new("/etc/dokploy/traefik/dynamic.yml"));
    assert_eq!(next(&daemon, "heal:traefik-config-guard"), i64::MAX);

    // Dokploy rewrote the file: the guard repairs it and says what it did
    s.fixture.add_command(guard, 0, "restored the http and https entry points\n");
    daemon.file_changed(Path::new("/etc/dokploy/traefik/traefik.yml"));
    assert_ne!(next(&daemon, "snapshot"), i64::MAX, "a change under /etc also means a snapshot");
    daemon.tick().unwrap();
    // past the ten minutes a boot settles in, when a message is no longer "starting after a reboot"
    s.fixture.advance(Duration::from_secs(900));
    let ran = daemon.tick().unwrap();
    // exactly what service-check.sh section 4f printed for the same guard output
    assert_eq!(
        ran.iter().find(|(name, _)| name == "check:services").unwrap().1.message,
        "Failing: [restored the http and https entry points; next check confirms] "
    );
    s.fixture.advance(Duration::from_secs(300));
    let ran = daemon.tick().unwrap();
    assert!(ran.iter().find(|(name, _)| name == "check:services").unwrap().1.message.starts_with("All 35 containers"));
}

#[test]
fn a_compose_up_rule_brings_its_stack_up() {
    let s = server("daemon-heal-compose");
    s.edit_config(|t| format!("{t}\n[[heal]]\nname = \"media\"\nwhen = {{ path_changed = \"/opt/yams/.env\" }}\naction = {{ compose_up = \"/opt/yams\" }}\n"));
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    s.fixture.add_command("docker compose --project-directory /opt/yams up -d", 0, "");
    daemon.file_changed(Path::new("/opt/yams/.env"));
    let ran = daemon.tick().unwrap();
    assert_eq!(
        ran.iter().find(|(name, _)| name == "heal:media").unwrap().1.message,
        "[media: healed; next check confirms]"
    );
    assert!(s.fixture.commands_run().iter().any(|c| c == "docker compose --project-directory /opt/yams up -d"));
}

const KERNEL_LOG: &str = "journalctl -k --since -1min --no-pager -q";
/// A recorded kernel message of a network card that hangs, said every two seconds while it does.
const HANG: &str =
    "Dec 08 21:40:11 atlas kernel: e1000e 0000:00:1f.6 eno1: Detected Hardware Unit Hang:\n  TDH <0>\n  TDT <5>\n";

fn interface(host: &dyn Host, name: &str, file: &str, value: &str) {
    let path = format!("/sys/class/net/{name}/{file}");
    host.create_dir_all(Path::new(&path).parent().unwrap(), 0o755).unwrap();
    host.write(Path::new(&path), format!("{value}\n").as_bytes(), 0o644).unwrap();
}

fn sent(host: &dyn Host, packets: u64) {
    interface(host, "eno1", "statistics/tx_packets", &packets.to_string());
}

/// atlas with a rule for its network card, which has sent 1000 packets when the daemon starts.
fn with_network_rule(test: &str) -> (Server, Daemon) {
    let s = server(test);
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    s.edit_config(|t| format!("{t}\n[[heal]]\nname = \"eno1-hang\"\nwhen = {{ network_hang = \"eno1\" }}\naction = {{ reset_network = \"eno1\" }}\nreport = \"[eno1 hung: reset]\"\n"));
    sent(s.host.as_ref(), 1000);
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    (s, daemon)
}

/// Half a minute later: what the rule's job said, if it ran.
fn half_a_minute_later(s: &Server, daemon: &mut Daemon) -> Option<String> {
    s.fixture.advance(Duration::from_secs(30));
    let ran = daemon.tick().unwrap();
    ran.into_iter().find(|(name, _)| name == "heal:eno1-hang").map(|(_, outcome)| outcome.message)
}

fn resets(s: &Server) -> usize {
    s.fixture.commands_run().iter().filter(|c| *c == "ethtool -r eno1").count()
}

#[test]
fn a_network_card_that_hangs_is_reset_and_moi_status_says_so() {
    let (s, mut daemon) = with_network_rule("daemon-nic-hang");
    s.fixture.add_command(KERNEL_LOG, 0, HANG);
    // the second reset is the one that helps
    let (host, tries) = (s.host.clone(), Arc::new(Mutex::new(0)));
    s.fixture.add_command("ethtool -r eno1", 0, "");
    s.fixture.on_command(
        "ethtool -r eno1",
        Arc::new(move || {
            let mut tries = tries.lock().unwrap();
            *tries += 1;
            if *tries == 2 {
                sent(host.as_ref(), 1001);
            }
        }),
    );
    assert_eq!(half_a_minute_later(&s, &mut daemon).as_deref(), Some("[eno1 hung: reset]"));
    assert_eq!(resets(&s), 2);
    let logged: Vec<String> = s.fixture.journal_entries().iter().map(|e| e[0].1.clone()).collect();
    assert!(logged.iter().any(|m| m == "heal eno1-hang: eno1 hangs: nothing sent for 30 s"), "{logged:?}");

    // it sends again: left alone; the repair worked, so the monitor hears no "down" (the user chose
    // nothing: only a repair that does not fix it is told), and `moi status` says so until `moi log`
    for packets in 1002..1005 {
        sent(s.host.as_ref(), packets);
        assert_eq!(half_a_minute_later(&s, &mut daemon), None);
    }
    sent(s.host.as_ref(), 2000);
    s.fixture.advance(Duration::from_secs(300));
    let ran = daemon.tick().unwrap();
    let services = &ran.iter().find(|(name, _)| name == "check:services").unwrap().1.message;
    assert!(services.starts_with("All 35 containers") && services.ends_with(" checks OK"), "{services}");
    assert_eq!(resets(&s), 2);
    let (_, status) = s.moi(&["status"]);
    let line =
        status.lines().find(|l| l.starts_with("repaired by itself: eno1 at ")).unwrap_or_else(|| panic!("{status}"));
    assert!(line.ends_with(": moi reset the network card eno1. `moi log eno1` says why"), "{line}");
}

#[test]
fn a_network_card_is_only_reset_when_the_kernel_says_that_it_hangs() {
    let (s, mut daemon) = with_network_rule("daemon-nic-quiet");
    // it sends: not even the kernel log is read
    sent(s.host.as_ref(), 1001);
    assert_eq!(half_a_minute_later(&s, &mut daemon), None);
    // a quiet server, and another card's trouble
    for log in [
        "",
        "Dec 08 21:40:11 atlas kernel: e1000e 0000:00:1f.6 eno1: NIC Link is Up 1000 Mbps Full Duplex\n",
        "Dec 08 21:40:11 atlas kernel: igb 0000:01:00.0 eno10: Detected Tx Unit Hang\n",
        "Dec 08 21:40:11 atlas kernel: NETDEV WATCHDOG: eno10 (igb): transmit queue 0 timed out\n",
    ] {
        s.fixture.add_command(KERNEL_LOG, 0, log);
        assert_eq!(half_a_minute_later(&s, &mut daemon).as_deref(), Some("nothing to do"), "{log}");
    }
    // no cable: nothing to look for
    s.fixture.add_command(KERNEL_LOG, 0, HANG);
    interface(s.host.as_ref(), "eno1", "carrier", "0");
    assert_eq!(half_a_minute_later(&s, &mut daemon), None);
    assert_eq!(resets(&s), 0);
}

#[test]
fn a_network_card_that_stays_stuck_is_reported_once_per_message_and_tried_again() {
    let (s, mut daemon) = with_network_rule("daemon-nic-stuck");
    // what the kernel's own transmit watchdog says, on new and old kernels
    for log in [
        "Dec 08 21:40:11 atlas kernel: e1000e 0000:00:1f.6 eno1: NETDEV WATCHDOG: CPU: 2: transmit queue 0 timed out 5012 ms\n",
        "Dec 08 21:40:11 atlas kernel: NETDEV WATCHDOG: eno1 (e1000e): transmit queue 0 timed out\n",
    ] {
        s.fixture.add_command(KERNEL_LOG, 0, log);
        s.fixture.add_command("ethtool -r eno1", 0, "");
        let said = half_a_minute_later(&s, &mut daemon).unwrap();
        assert_eq!(said, "[eno1-hang: heal failed: eno1 still sends nothing after 3 resets]");
    }
    assert_eq!(resets(&s), 6);
    let (_, manual) = s.moi(&["check", "services"]);
    assert_eq!(manual.matches("eno1 still sends nothing").count(), 1, "{manual}");
    // a driver that refuses
    s.fixture.add_command("ethtool -r eno1", 1, "");
    let said = half_a_minute_later(&s, &mut daemon).unwrap();
    assert!(said.starts_with("[eno1-hang: heal failed: ethtool -r eno1 failed: "), "{said}");
}

#[test]
fn a_changed_configuration_is_taken_at_once_and_a_broken_one_is_not() {
    let s = server("daemon-reload");
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    let start = at(START);
    s.fixture.advance(Duration::from_secs(100));
    // the user switches the storage check off and adds a check of their own
    s.edit_config(|t| {
        format!(
            "{}\n[[checks.custom]]\nname = \"certs\"\nrun = \"/usr/local/bin/check-certs\"\ninterval = \"1h\"\n",
            t.replace("[checks.storage]\n", "[checks.storage]\nenabled = false\n")
        )
    });
    daemon.file_changed(Path::new("/etc/moi/moi.toml"));
    let jobs: Vec<&str> = daemon.jobs().iter().map(|j| j.name.as_str()).collect();
    assert_eq!(
        jobs,
        [
            "check:resources",
            "check:services",
            "check:certs",
            "daily",
            "backup",
            "drill",
            "monitors",
            "snapshot",
            "stacks",
            "heal:traefik-homelab",
            "heal:traefik-config-guard",
            "firewall",
            "boot",
            "verify",
        ]
    );
    // checks that stay keep their rhythm and their last result; the new one starts now
    assert_eq!(next(&daemon, "check:resources"), start + 300);
    assert!(daemon.jobs()[0].last.is_some());
    assert_eq!(next(&daemon, "check:certs"), start);
    // a configuration that does not load is refused, loudly, and the daemon goes on as it was
    s.host.write(Path::new("/etc/moi/moi.toml"), b"[checks.resources\ninterval = 5", 0o644).unwrap();
    daemon.file_changed(Path::new("/etc/moi/moi.toml"));
    assert_eq!(daemon.jobs().len(), 14);
    let logged: Vec<String> = s.fixture.journal_entries().iter().map(|e| e[0].1.clone()).collect();
    assert!(logged.iter().any(|m| m == "configuration reloaded"), "{logged:?}");
    assert!(logged.iter().any(|m| m.starts_with("configuration not reloaded, keeping the one in use: ")), "{logged:?}");
    s.fixture.advance(Duration::from_secs(200));
    s.fixture.add_command("/usr/local/bin/check-certs", 0, "all fine\n");
    // (the changed configuration is itself a change to the server: a snapshot follows)
    assert_eq!(
        names(&daemon.tick().unwrap()),
        ["check:resources", "check:services", "check:certs", "monitors", "snapshot", "verify"]
    );
}

const KUMA_DB: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";

/// The list of containers Docker gives, without some.
fn containers_without(names: &[&str]) -> String {
    let list: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    let kept: Vec<&serde_json::Value> = list
        .as_array()
        .unwrap()
        .iter()
        .filter(|c| !names.iter().any(|name| c["Names"][0] == format!("/{name}").as_str()))
        .collect();
    serde_json::json!(kept).to_string()
}

fn fake_kuma(s: &Server) -> FakeKuma {
    let kuma = FakeKuma::new("1.23.17", "FAKE-kuma_username-value", "FAKE-kuma_password-value");
    kuma.seed(&cestmoi::monitors::inventory::read(s.host.as_ref(), KUMA_DB).unwrap());
    kuma.serve(&s.fixture);
    kuma
}

/// What the `monitors` job says five minutes on.
fn monitors_job(s: &Server, daemon: &mut Daemon) -> Outcome {
    s.fixture.advance(Duration::from_secs(300));
    daemon.tick().unwrap().into_iter().find(|(name, _)| name == "monitors").expect("the monitors job ran").1
}

fn logins(kuma: &FakeKuma) -> usize {
    kuma.state().events.iter().filter(|event| event.starts_with("login")).count()
}

#[test]
fn the_daemon_makes_mois_monitors_once_the_owner_has_synced() {
    let s = server("daemon-container-monitors");
    let kuma = fake_kuma(&s);
    let mut daemon = s.daemon();
    // what the jobs of the tick after a change said (the snapshot, and the look every five minutes when it is due)
    let change = |daemon: &mut Daemon| -> String {
        daemon.docker_event(&docker_event("container", "destroy", "watchtower"));
        s.fixture.advance(Duration::from_secs(120));
        let ran = daemon.tick().unwrap();
        assert!(names(&ran).contains(&"snapshot"));
        ran.into_iter()
            .filter(|(name, _)| name == "snapshot" || name == "monitors")
            .map(|(_, outcome)| outcome.message)
            .collect::<Vec<_>>()
            .join("\n")
    };
    // the user has never synced: the daemon does not start creating monitors on its own. (A container
    // removed brings the look forward: it looks, and makes nothing)
    let said = change(&mut daemon);
    assert!(!said.contains("created"), "{said}");
    assert_eq!(monitors_job(&s, &mut daemon).message, "waiting for the first `moi monitors sync`");
    assert_eq!((kuma.changes(), logins(&kuma)), (Vec::<String>::new(), 0));
    // the screen says what the daemon last found, and asks nothing itself
    let screen = || {
        let facts = cestmoi::screen::read(s.host.as_ref()).unwrap();
        let line = facts.services.iter().find(|line| line.name == "monitors").expect("a line for the monitors").clone();
        let waiting: Vec<String> =
            facts.waiting.into_iter().filter(|w| w.command == "moi monitors sync").map(|w| w.what).collect();
        (line.state, line.says, waiting)
    };
    assert_eq!(screen(), (cestmoi::screen::State::Unknown, "none yet".to_string(), vec![]));

    // after a sync by hand, the user deletes a monitor of moi's in Uptime Kuma: the daemon makes it
    // again, nothing else (no container gets a monitor of its own)
    assert_eq!(s.moi(&["monitors", "sync"]).0, 0);
    let snapshot = kuma.monitor_named("Server Snapshot").unwrap()["id"].as_i64().unwrap();
    kuma.state().monitors.remove(&snapshot);
    let before = kuma.changes().len();
    let said = change(&mut daemon);
    assert_eq!(said.matches("1 created; ").count(), 1, "{said}");
    // nobody is there to ask: what is in the way of moi's is named, and nothing happens to it
    assert!(
        said.contains("\"AdGuard DNS\" is not moi's and has the name moi's would have: nothing is made for AdGuard Home until `moi monitors sync` has asked you"),
        "{said}"
    );
    assert!(kuma.monitor_named("Server Snapshot").is_some());
    assert!(!kuma.state().monitors.values().any(|m| m["type"] == "docker"));
    assert_eq!(kuma.changes().len(), before + 2, "one monitor added and tagged: {:?}", &kuma.changes()[before..]);
    // each monitor that only the user decides about waits on the screen, with the command that asks
    let (state, says, waiting) = screen();
    assert_eq!(state, cestmoi::screen::State::Good, "{says}");
    assert!(says.ends_with(" kept"), "{says}");
    assert_eq!(waiting.len(), 5, "{waiting:?}");
    assert!(waiting.contains(&"a question about monitor \"AdGuard DNS\" in".to_string()), "{waiting:?}");
    // Kuma gone: not green, and what waited still waits
    kuma.state().down = true;
    change(&mut daemon);
    let (state, says, still) = screen();
    assert_eq!((state, says.as_str()), (cestmoi::screen::State::Unknown, "Uptime Kuma does not answer"));
    assert_eq!(still, waiting);
}

/// A server whose Kuma database holds monitors of moi's, as moi wants them: (id, owner, name, type, interval).
fn server_with_monitors(test: &str, rows: &[(i64, &str, &str, &str, i64)]) -> (Server, rusqlite::Connection) {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let s = Server { host: fixture.clone(), fixture };
    let copy = overlay.join(KUMA_DB.trim_start_matches('/'));
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(common::fixture_dir("atlas").join("root").join(KUMA_DB.trim_start_matches('/')), &copy).unwrap();
    let conn = rusqlite::Connection::open(&copy).unwrap();
    conn.execute("INSERT INTO tag (id, name, color) VALUES (50, 'moi', '#4B5563')", []).unwrap();
    for (id, owner, name, kind, interval) in rows {
        let token = (*kind == "push").then(|| format!("FAKEmoisOwnToken{id}"));
        // as moi wants them: a push monitor has no retries and waits its own interval (this Kuma's
        // database has no resend column, which moi then leaves alone)
        let retries = i64::from(*kind != "push");
        conn.execute(
            // a monitor of moi's has the address ntfy's alerts need
            "INSERT INTO monitor (id, name, type, active, interval, maxretries, retry_interval, push_token, description, url) VALUES (?1, ?2, ?3, 1, ?4, ?5, ?6, ?7, ?8, ?9)",
            (
                id,
                name,
                kind,
                interval,
                retries,
                interval,
                token,
                format!("Managed by moi ({owner})"),
                cestmoi::monitors::NO_ADDRESS,
            ),
        )
        .unwrap();
        conn.execute("INSERT INTO monitor_tag (monitor_id, tag_id, value) VALUES (?1, 50, '')", [id]).unwrap();
        conn.execute("INSERT INTO monitor_notification (monitor_id, notification_id) VALUES (?1, 1)", [id]).unwrap();
    }
    (s, conn)
}

/// AdGuard Home's container goes: its DNS monitor is the only one of moi's that ends with a container.
#[test]
fn a_container_that_goes_is_paused_by_the_daemon_and_resumed_when_it_is_back() {
    let (s, _conn) = server_with_monitors("daemon-monitors-gone", &[(210, "adguard:dns", "AdGuard DNS", "dns", 60)]);
    let kuma = fake_kuma(&s);
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    // the user has synced before: moi remembers its monitor
    s.db()
        .conn()
        .execute("INSERT INTO monitor_bindings (owner, kuma_id, updated_at) VALUES ('adguard:dns', 210, 0)", [])
        .unwrap();
    // it goes away on a server that has been up for a while: paused at the first look that misses it, and
    // it stays paused
    s.fixture.set_docker("/containers/json", &containers_without(&["adguard"]));
    let mut said = Vec::new();
    for _ in 0..3 {
        said.push(monitors_job(&s, &mut daemon));
        let paused = kuma.state().monitors[&210]["active"] == false;
        assert!(paused, "after {} looks: {:?}", said.len(), said.last());
    }
    assert!(said.iter().all(|outcome| outcome.status == "ok"), "{said:?}");
    assert!(kuma.changes().contains(&"pauseMonitor 210".to_string()));

    // it is back while Kuma restarts: no failed job, and the next run resumes the same monitor
    s.fixture.set_docker("/containers/json", &containers_without(&[]));
    kuma.state().down = true;
    let away = monitors_job(&s, &mut daemon);
    assert_eq!(away.status, "ok");
    assert!(away.message.starts_with("not now (") && away.message.contains("): the next run does it"), "{away:?}");
    kuma.state().down = false;
    monitors_job(&s, &mut daemon);
    assert_eq!(kuma.state().monitors[&210]["active"], true);
    assert!(kuma.changes().contains(&"resumeMonitor 210".to_string()));
    assert!(!kuma.changes().iter().any(|event| event.starts_with("deleteMonitor")), "nothing was ever deleted");
    // what somebody else made is as it was
    let theirs = cestmoi::monitors::inventory::read(s.host.as_ref(), KUMA_DB).unwrap();
    for m in theirs.monitors.iter().filter(|m| m.id != 210) {
        assert_eq!(kuma.tags_of(m.id), m.tags, "{}", m.name);
        assert_eq!(kuma.state().monitors[&m.id]["name"], m.name.as_str());
    }
}

#[test]
fn the_daemon_reads_kumas_database_and_logs_in_only_when_there_is_something_to_do() {
    // Kuma's database with moi's five monitors in it, as moi wants them
    let (s, conn) = server_with_monitors(
        "daemon-monitors-quiet",
        &[
            (200, "check:resources", "Server Resources", "push", 360),
            (201, "check:storage", "Server Storage", "push", 360),
            (202, "check:services", "Server Internal Services", "push", 360),
            (203, "check:backup", "Server Backup", "push", 90_000),
            (204, "freshness:snapshot", "Server Snapshot", "push", 93_600),
        ],
    );
    s.edit_config(|t| t.replace("[backup]\n", "[backup]\ndrill = \"off\"\n"));
    let kuma = fake_kuma(&s);
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    // an empty moi.db: the daemon waits for the user
    assert_eq!(monitors_job(&s, &mut daemon).message, "waiting for the first `moi monitors sync`");
    s.bind("check:resources", "FAKEmoisOwnToken200");
    // everything is right: said from the database alone, and every monitor is remembered from it
    let quiet = monitors_job(&s, &mut daemon);
    assert_eq!(quiet.status, "ok");
    assert!(quiet.message.starts_with("every monitor is as moi wants it"), "{quiet:?}");
    assert_eq!((logins(&kuma), kuma.state().events.len()), (0, 0), "Kuma was not asked anything");
    let remembered: i64 = s
        .db()
        .conn()
        .query_row("SELECT COUNT(*) FROM monitor_bindings WHERE push_token LIKE 'FAKEmoisOwnToken%'", [], |r| r.get(0))
        .unwrap();
    assert_eq!(remembered, 5);
    // somebody changes an interval: the daemon logs in and puts it right
    conn.execute("UPDATE monitor SET interval = 120 WHERE id = 204", []).unwrap();
    kuma.state().monitors.get_mut(&204).unwrap()["interval"] = serde_json::json!(120);
    let fixed = monitors_job(&s, &mut daemon);
    assert!(fixed.message.starts_with("1 updated"), "{fixed:?}");
    assert_eq!((logins(&kuma), &kuma.state().monitors[&204]["interval"]), (1, &serde_json::json!(93_600)));
    assert_eq!(kuma.state().monitors[&204]["pushToken"], "FAKEmoisOwnToken204");
}

#[test]
fn a_kuma_on_another_machine_is_asked_once_an_hour_and_after_a_change() {
    let s = server("daemon-monitors-remote");
    // no Uptime Kuma container here: its database cannot be read
    s.fixture.set_docker("/containers/json", &containers_without(&["uptime-kuma"]));
    let kuma = FakeKuma::new("1.23.17", "FAKE-kuma_username-value", "FAKE-kuma_password-value");
    kuma.serve(&s.fixture);
    assert_eq!(s.moi(&["monitors", "sync"]).0, 0);
    assert_eq!(logins(&kuma), 1);
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    assert_eq!(
        monitors_job(&s, &mut daemon).message,
        "Uptime Kuma's database is not on this server: looked at once an hour and after a change"
    );
    assert_eq!(logins(&kuma), 1);
    // a change on the server: asked at once
    daemon.docker_event(&docker_event("container", "destroy", "watchtower"));
    s.fixture.advance(Duration::from_secs(120));
    assert!(names(&daemon.tick().unwrap()).contains(&"snapshot"));
    assert_eq!(logins(&kuma), 2);
    // and when its hour has passed
    let mut asked = Vec::new();
    for _ in 0..13 {
        monitors_job(&s, &mut daemon);
        asked.push(logins(&kuma));
    }
    assert_eq!((asked[10], asked[12]), (2, 3), "{asked:?}");
}

#[test]
fn a_look_at_cloudflare_that_found_no_way_there_is_tried_again_a_minute_later() {
    // at boot the network may not be up yet: Cloudflare's API answers nowhere here
    let s = server("daemon-cloudflare-unreachable");
    common::with_cloudflare_token(s.host.as_ref());
    s.fixture.set_env("MOI_CF_API_URL", "http://127.0.0.1:9/client/v4");
    let mut daemon = s.daemon();
    let ran = daemon.tick().unwrap();
    let look = &ran.iter().find(|(name, _)| name == "cloudflare").expect("the look at start").1;
    assert_eq!(look.status, "failed", "{}", look.message);
    assert!(look.message.contains(cestmoi::cloudflare::UNREACHABLE), "{}", look.message);
    assert_eq!(next(&daemon, "cloudflare"), at(START) + 60, "not left for a day");
}

// ------------------------------------------------------------------ heal rules: repair first, then tell

/// The atlas fixture's container `name`, as Docker would answer for it: (id, inspect).
fn container(name: &str) -> (String, serde_json::Value) {
    let list: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    let id = list.as_array().unwrap().iter().find(|c| c["Names"][0] == format!("/{name}")).unwrap()["Id"]
        .as_str()
        .unwrap()
        .to_string();
    let file = common::fixture_dir("atlas").join(format!("docker/containers/{id}/json.json"));
    (id, serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap())
}

/// Gluetun's answers, at both of its paths.
fn gluetun_is(s: &Server, gluetun: &serde_json::Value) {
    let (id, _) = container("gluetun");
    s.fixture.set_docker(&format!("/containers/{id}/json"), &gluetun.to_string());
    s.fixture.set_docker("/containers/gluetun/json", &gluetun.to_string());
}

/// Gluetun crashed: exited with an error, without its addresses.
fn gluetun_crashed() -> serde_json::Value {
    let (_, mut gluetun) = container("gluetun");
    gluetun["State"]["Status"] = "exited".into();
    gluetun["State"]["Running"] = false.into();
    gluetun["State"]["ExitCode"] = 1.into();
    for (_, network) in gluetun["NetworkSettings"]["Networks"].as_object_mut().unwrap() {
        network["IPAddress"] = "".into();
    }
    gluetun
}

/// The daemon of a server that is not starting for the first time since boot, with the services
/// check bound to its push monitor: (pushes for it, daemon).
fn healing(s: &Server) -> (Arc<Mutex<Vec<String>>>, Daemon) {
    s.daemon();
    s.db().conn().execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('daemon.boot_id', '3f2c1a9e-7b4d-4c1e-9a55-0d6f2b8e4c11')", []).unwrap();
    s.db().conn().execute("DELETE FROM settings WHERE key = 'verify.pending_boot'", []).unwrap();
    let pushes = s.kuma();
    let daemon = s.daemon();
    s.bind("check:services", "FAKEservicesTok001");
    (pushes, daemon)
}

/// What the services monitor was sent, from the `from`th push on.
fn services_pushes(pushes: &Arc<Mutex<Vec<String>>>, from: usize) -> Vec<String> {
    pushes
        .lock()
        .unwrap()
        .iter()
        .filter_map(|p| p.strip_prefix("FAKEservicesTok001 "))
        .skip(from)
        .map(str::to_string)
        .collect()
}

#[test]
fn every_repair_the_owner_wants_to_hear_of_is_a_down_with_its_note_then_an_up_that_says_what_fixed_it() {
    let s = server("daemon-heal-told");
    s.edit_config(|t| t.replace("name = \"vpn-stack\"\n", "name = \"vpn-stack\"\ntell = \"always\"\n"));
    let (pushes, mut daemon) = healing(&s);
    let (_, well) = container("gluetun");
    gluetun_is(&s, &gluetun_crashed());
    daemon.tick().unwrap();
    assert_eq!(
        services_pushes(&pushes, 0),
        [
            "down Failing: gluetun (exited) qbittorrent (no IP) sabnzbd (no IP) gluetun-portforward (no IP) [auto-restarted gluetun + qbittorrent sabnzbd; next check confirms the fix] "
        ]
    );
    // the restart worked: the next check passes, and its "up" closes the "down" with what fixed it
    gluetun_is(&s, &well);
    s.fixture.advance(Duration::from_secs(300));
    daemon.tick().unwrap();
    let up = services_pushes(&pushes, 1);
    assert_eq!(up.len(), 1);
    assert!(up[0].starts_with("up All "), "{}", up[0]);
    assert!(
        up[0].ends_with(
            " checks OK; gluetun healthy again, 5 min after moi restarted gluetun with qbittorrent and sabnzbd at 12:00 EST"
        ),
        "{}",
        up[0]
    );
    // said once: the next "up" is a plain one
    s.fixture.advance(Duration::from_secs(300));
    daemon.tick().unwrap();
    assert!(services_pushes(&pushes, 2)[0].ends_with(" checks OK"), "{:?}", services_pushes(&pushes, 2));
    // the phone heard of it: `moi status` has nothing more to say
    let (_, status) = s.moi(&["status"]);
    assert!(!status.contains("repaired by itself"), "{status}");
}

#[test]
fn a_repair_that_works_sends_no_down_and_is_in_moi_status_until_moi_log_shows_it_with_why() {
    let s = server("daemon-heal-quiet");
    let (pushes, mut daemon) = healing(&s);
    let (_, well) = container("gluetun");
    gluetun_is(&s, &gluetun_crashed());
    for path in [format!("/containers/{}/json", container("gluetun").0), "/containers/gluetun/json".to_string()] {
        s.fixture.set_docker_after("POST /containers/gluetun/restart", &path, &well.to_string());
    }
    daemon.tick().unwrap();
    // repaired first and checked again: the monitor heard only "up"
    let sent = services_pushes(&pushes, 0);
    assert_eq!(sent.len(), 1);
    assert!(sent[0].starts_with("up All ") && sent[0].ends_with(" checks OK"), "{}", sent[0]);
    let (_, status) = s.moi(&["status"]);
    assert!(
        status.contains(
            "repaired by itself: gluetun at 12:00 EST: moi restarted gluetun with qbittorrent and sabnzbd. `moi log gluetun` says why\n"
        ),
        "{status}"
    );
    // `moi log` gives each container before and after, why, and the rule
    let (_, log) = s.moi(&["log", "gluetun"]);
    for said in [
        "the container gluetun",
        "exited",
        "restarted, running",
        "the container qbittorrent",
        "the container sabnzbd",
        "the services check found gluetun (exited), qbittorrent (no IP), sabnzbd (no IP), gluetun-portforward (no IP)",
        "the heal rule vpn-stack restarts gluetun, then qbittorrent and sabnzbd",
    ] {
        assert!(log.contains(said), "{said:?} not in:\n{log}");
    }
    // the user has looked
    let (_, status) = s.moi(&["status"]);
    assert!(!status.contains("repaired by itself"), "{status}");
}

/// After a restart `moi status` still says that the backup ran and how it ended, and an update of moi is
/// in `moi log`.
#[test]
fn a_restarted_daemon_knows_what_ran_and_writes_down_an_update_of_moi() {
    let s = server("daemon-restart-remembers");
    let first = s.daemon();
    drop(first);
    let db = s.db();
    db.conn()
        .execute("INSERT INTO schedule_runs (job, last_run, last_status) VALUES ('backup', 1764160000, 'ok')", [])
        .unwrap();
    // the daemon before ran the release before
    db.set_setting("moi.version", "0.0.1");
    let daemon = s.daemon();
    let status = daemon.status();
    let backup = status["jobs"].as_array().unwrap().iter().find(|j| j["name"] == "backup").expect("a backup job");
    assert_eq!(backup["last"]["status"], "ok", "{backup}");
    assert_eq!(backup["last"]["message"], "before the daemon last started");
    let kept = cestmoi::talk::stored(&db, Some("moi"), 10).unwrap();
    let update = kept.iter().find(|k| k.change.what == "moi").expect("the update is in moi log");
    assert_eq!(update.change.transition(), format!("moi 0.0.1 → moi {}", env!("CARGO_PKG_VERSION")));
    assert_eq!(db.setting("moi.version").as_deref(), Some(env!("CARGO_PKG_VERSION")));
    // the next start writes nothing again
    drop(daemon);
    let _again = s.daemon();
    assert_eq!(
        cestmoi::talk::stored(&db, Some("moi"), 10).unwrap().iter().filter(|k| k.change.what == "moi").count(),
        1
    );
}

/// A container that stops (the user's `docker stop`) or starts again has its monitors looked at within
/// seconds, so a stop pauses them before Uptime Kuma's retries alert.
#[test]
fn a_container_that_stops_or_starts_has_its_monitors_looked_at_soon() {
    let s = server("daemon-monitors-soon");
    let mut daemon = s.daemon();
    let now = cestmoi::host::unix_seconds(s.host.now());
    let first = next(&daemon, "monitors");
    assert!(first > now + 15, "the first look is later: {first}");
    daemon.docker_event(&docker_event("container", "die", "dozzle"));
    assert_eq!(next(&daemon, "monitors"), now + 15);
    // an event that changes nothing about running does not move it
    let mut other = s.daemon();
    other.docker_event(&docker_event("container", "exec_start: true", "dozzle"));
    assert_eq!(next(&other, "monitors"), first);
    other.docker_event(&docker_event("container", "start", "dozzle"));
    assert_eq!(next(&other, "monitors"), now + 15);
    // a stopped container removed sends no "die": its removal brings the look forward too, so that `moi
    // status` does not go on saying it is stopped
    let mut removed = s.daemon();
    removed.docker_event(&docker_event("container", "destroy", "dozzle"));
    assert_eq!(next(&removed, "monitors"), now + 15);
}

/// The user stops a stack of the boot list (`docker compose stop`) and reboots minutes later: the boot
/// leaves the stack stopped. The record of which stacks run follows Docker's events, within seconds. The
/// daemon's snapshot alone would renew it too late: it waits until changes have been quiet for two
/// minutes, and every change in between, such as devbox going to sleep, starts that wait again.
#[test]
fn a_stack_stopped_minutes_before_a_reboot_is_not_brought_up_by_it() {
    let s = server("daemon-stack-stopped-then-boot");
    let mut daemon = s.daemon();
    // the machine is up and its boot dealt with; Dozzle, a stack of the list, runs
    daemon.tick().unwrap();
    let db = s.db();
    let config = Arc::new(config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config);
    cestmoi::boot::renew(&s.host, &config, &db);
    let stopped = |db: &Db| cestmoi::boot::stopped_before(db).unwrap().0;
    assert!(!stopped(&db).contains(&"/opt/services/dozzle".to_string()), "{:?}", stopped(&db));
    // the user stops it: Docker says so, and the record is renewed three seconds later, long before
    // the snapshot that follows the change
    s.fixture.set_docker("/containers/json", &containers_without(&["dozzle"]));
    let mut died = docker_event("container", "die", "dozzle");
    died.attributes.insert("com.docker.compose.project.working_dir".into(), "/opt/services/dozzle".into());
    let now = cestmoi::host::unix_seconds(s.host.now());
    daemon.docker_event(&died);
    assert_eq!(next(&daemon, "stacks"), now + 3);
    assert_eq!(next(&daemon, "snapshot"), now + 120);
    s.fixture.advance(Duration::from_secs(3));
    let ran = daemon.tick().unwrap();
    let said = &ran.iter().find(|(name, _)| name == "stacks").expect("the record is renewed").1.message;
    assert!(said.starts_with("stopped, and left stopped after a boot: "), "{said}");
    assert!(said.contains("/opt/services/dozzle"), "{said}");
    assert!(!names(&ran).contains(&"snapshot"), "the snapshot still waits for quiet");
    assert!(stopped(&db).contains(&"/opt/services/dozzle".to_string()));
    // a container that is not of a Compose project moves nothing
    daemon.docker_event(&docker_event("container", "die", "some-task"));
    assert_eq!(next(&daemon, "stacks"), i64::MAX);
    // the reboot, before any snapshot: Dozzle is left stopped
    s.host
        .write(Path::new("/proc/sys/kernel/random/boot_id"), b"11111111-2222-3333-4444-555555555555\n", 0o644)
        .unwrap();
    let before = s.fixture.commands_run().len();
    let mut rebooted = s.daemon();
    // while this boot is not dealt with, nothing renews the record: what has not started yet is not stopped
    assert_eq!(cestmoi::boot::renew(&s.host, &config, &db), Some("this boot's stacks are not brought up yet"));
    let ran = rebooted.tick().unwrap();
    let boot = &ran.iter().find(|(name, _)| name == "boot").expect("the boot job").1;
    assert!(boot.message.contains("left stopped, as they were before the boot: "), "{}", boot.message);
    assert!(boot.message.contains("/opt/services/dozzle"), "{}", boot.message);
    let brought_up: Vec<String> = s.fixture.commands_run()[before..]
        .iter()
        .filter(|c| c.starts_with("docker compose") && c.contains("/opt/services/dozzle"))
        .cloned()
        .collect();
    assert!(brought_up.is_empty(), "{brought_up:?}");
}

/// While the machine goes down, the containers that stop are the shutdown's, and the record stays.
#[test]
fn the_record_of_the_stacks_is_not_renewed_while_the_machine_goes_down() {
    let s = server("daemon-stacks-going-down");
    s.daemon().tick().unwrap();
    let db = s.db();
    let config = Arc::new(config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config);
    cestmoi::boot::renew(&s.host, &config, &db);
    let before = db.setting("boot.stacks");
    s.fixture.set_docker("/containers/json", "[]");
    s.fixture.add_command("systemctl is-system-running", 1, "stopping\n");
    assert_eq!(cestmoi::boot::renew(&s.host, &config, &db), Some("the machine is going down"));
    assert_eq!(db.setting("boot.stacks"), before);
}

/// Every push monitor of moi's waits longer than whatever sends to it takes between two sends, so a
/// monitor never calls its sender down while it keeps time: a check's job and its interval, the backup
/// and the drill at their calendar times, the daily job's word to the snapshot monitor, devbox's daily
/// update and its record's job, and the routes job for a public name behind the sign-in.
#[test]
fn every_push_monitor_waits_longer_than_its_sender_takes_between_two_sends() {
    use cestmoi::daemon::Schedule;
    use cestmoi::monitors::Kind;
    let s = server("daemon-push-intervals");
    s.edit_config(|t| t.replace("[boot]\n", "[boot]\nverify_monitor = \"Server Boot\"\n"));
    // a public name of moi's behind the sign-in, without a health path: the routes job reports for it
    StateDir::new("/var/lib/moi").ensure(s.host.as_ref()).unwrap();
    // Docker answers here: the routes job runs
    s.host.create_dir_all(Path::new("/var/run"), 0o755).unwrap();
    s.host.write(Path::new(cestmoi::docker::DEFAULT_SOCKET), b"", 0o660).unwrap();
    let db = s.db();
    let mut book = cestmoi::routes::Book::load(&db);
    book.names.push(cestmoi::routes::Entry {
        name: "notes.example.com".into(),
        public: true,
        container: "notes".into(),
        to: cestmoi::proxy::To::Container { name: "notes".into(), port: 3000 },
        app: "Notes".into(),
        who: cestmoi::routes::Who::Me,
        health: String::new(),
        open: Vec::new(),
        blocked: Vec::new(),
        only: Vec::new(),
        keyword: None,
        over: false,
        problem: None,
        task: false,
        home: None,
        key: false,
    });
    book.save(&db);
    let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let config = loaded.config.clone();
    let daemon = Daemon::new(s.host.clone(), loaded).unwrap();
    let zone = daemon::zone::load(s.host.as_ref());
    let now = unix_seconds(parse_rfc3339("2026-11-26T17:00:00Z").unwrap());
    // the longest time between two runs of a job, over four weeks
    let longest = |job: &str| -> u64 {
        let found = daemon.jobs().iter().find(|j| j.name == job).unwrap_or_else(|| panic!("no job {job}"));
        match &found.schedule {
            Schedule::Every(every) => every.as_secs(),
            Schedule::At(calendar) => {
                let (mut at, mut most) = (calendar.next_after(now, &zone).unwrap(), 0);
                while at < now + 28 * 86_400 {
                    let next = calendar.next_after(at, &zone).unwrap();
                    most = most.max(next - at);
                    at = next;
                }
                u64::try_from(most).unwrap()
            }
            Schedule::OnDemand => panic!("{job} runs only when asked"),
        }
    };
    let wanted =
        cestmoi::monitors::desired(s.host.as_ref(), &config, &cestmoi::docker::Docker::new(s.host.clone()), &db);
    let pushed: Vec<_> = wanted.rows.iter().filter(|d| d.kind == Kind::Push).collect();
    assert!(pushed.iter().any(|d| d.owner == "route:notes.example.com"), "{pushed:?}");
    assert!(pushed.iter().any(|d| d.owner == "backup:drill"), "{pushed:?}");
    for monitor in pushed {
        let sender = match monitor.owner.as_str() {
            "check:backup" => longest("backup"),
            "backup:drill" => longest("drill"),
            "freshness:snapshot" => longest("daily"),
            // once a boot: nothing is expected in between
            "boot:verify" => continue,
            // devbox updates itself once a day, by its own timer
            cestmoi::monitors::DEVBOX_UPDATES => 86_400,
            cestmoi::monitors::DEVBOX_DNS => cestmoi::devbox::dns::EVERY.as_secs(),
            owner if owner.starts_with("route:") => longest("routes"),
            owner if owner.starts_with("check:") => longest(owner),
            owner => panic!("who sends to {owner}?"),
        };
        assert!(
            monitor.interval > sender,
            "{} ({}) waits {} s, and its sender takes {sender} s between two sends",
            monitor.name,
            monitor.owner,
            monitor.interval
        );
    }
}

/// Every field Kuma's rules turn on is moi's to set, for every kind. A push monitor has no retry and
/// waits its whole interval again while it is down, so a Kuma that waits the retry interval after a
/// down never goes pending before moi's next report (and pending → up is never told). No monitor has
/// a repeat: Kuma tells once when it goes down and once when it is back.
#[test]
fn every_monitor_sets_kumas_retry_and_a_push_monitor_never_goes_pending() {
    use cestmoi::monitors::Kind;
    let s = server("daemon-push-retries");
    StateDir::new("/var/lib/moi").ensure(s.host.as_ref()).unwrap();
    let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let config = loaded.config.clone();
    let db = s.db();
    let wanted =
        cestmoi::monitors::desired(s.host.as_ref(), &config, &cestmoi::docker::Docker::new(s.host.clone()), &db);
    assert!(wanted.rows.iter().any(|d| d.owner == "check:services"), "{:?}", wanted.rows);
    for d in &wanted.rows {
        assert!(d.retry_interval > 0, "{}: Kuma's form would choose its retry interval", d.owner);
        let check = d.owner.strip_prefix("check:").unwrap_or_default();
        if d.kind == Kind::Push {
            assert_eq!((d.retries, d.retry_interval), (0, d.interval), "{}", d.owner);
            // moi's next report comes within its sender's interval, which the monitor's is longer than
            let report = s_interval(&config, check).unwrap_or(d.interval * 5 / 6);
            assert!(report < d.retry_interval, "{} would go pending before moi's next report", d.owner);
        }
    }
    assert_eq!(cestmoi::monitors::RESEND, 0);
}

/// The interval of the check `name`, in seconds; `None` for what is no check (the backup).
fn s_interval(config: &cestmoi::config::Config, name: &str) -> Option<u64> {
    cestmoi::checks::enabled(config).into_iter().find(|c| c.name() == name).map(|c| c.interval(config).as_secs())
}

/// Nothing can be written (a full disk): the daemon goes on, every check still tells its monitor, and what
/// must hold for several looks in a row is counted all the same. With room again it is all written down.
#[test]
fn a_full_disk_stops_neither_the_daemon_nor_its_alerts() {
    let s = server("daemon-full-disk");
    s.daemon();
    s.db().conn().execute("INSERT OR REPLACE INTO settings (key, value) VALUES ('daemon.boot_id', '3f2c1a9e-7b4d-4c1e-9a55-0d6f2b8e4c11')", []).unwrap();
    s.db().conn().execute("DELETE FROM settings WHERE key = 'verify.pending_boot'", []).unwrap();
    let pushes = s.kuma();
    let mut daemon = s.daemon();
    s.bind("check:resources", "FAKEresourcesTok01");
    daemon.tick().unwrap();
    let db = s.db();
    let tables: Vec<String> = {
        let mut named = db
            .conn()
            .prepare("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%'")
            .unwrap();
        named.query_map([], |r| r.get(0)).unwrap().flatten().collect()
    };
    let room = |there: bool| {
        for table in &tables {
            for what in ["INSERT", "UPDATE", "DELETE"] {
                let line = if there {
                    format!("DROP TRIGGER full_{table}_{what}")
                } else {
                    format!(
                        "CREATE TRIGGER full_{table}_{what} BEFORE {what} ON {table} BEGIN SELECT RAISE(FAIL, 'database or disk is full'); END"
                    )
                };
                db.conn().execute(&line, []).unwrap();
            }
        }
    };
    room(false);
    let mut busy = 1_028_500;
    let mut hard = |daemon: &mut Daemon| {
        s.host
            .write(
                Path::new("/proc/stat"),
                format!("cpu  {busy} 2000 300000 8001000 50500 0 10000 0 0 0\n").as_bytes(),
                0o644,
            )
            .unwrap();
        busy += 100_000;
        s.fixture.advance(Duration::from_secs(300));
        daemon.tick().unwrap();
        pushes.lock().unwrap().iter().rfind(|p| p.starts_with("FAKEresources")).unwrap().clone()
    };
    let told: Vec<String> = (0..4).map(|_| hard(&mut daemon)).collect();
    assert!(told[0].starts_with("FAKEresourcesTok01 up"), "{told:#?}");
    assert!(told.last().unwrap().starts_with("FAKEresourcesTok01 down"), "{told:#?}");
    assert_eq!(Memory::load(&db, "resources").unwrap().sustained.get("cpu"), None);
    room(true);
    hard(&mut daemon);
    assert!(Memory::load(&db, "resources").unwrap().sustained["cpu"] >= 3);
}
