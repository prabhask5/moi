//! Check engine, custom checks, pushing and `moi check` (ARCHITECTURE.md § Checks (Engine)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cestmoi::checks::{self, Check, Cx, Memory, Mode, Outcome, Status};
use cestmoi::cli;
use cestmoi::config::{self, Config, Paths};
use cestmoi::host::{FixtureHost, Host};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    overlay: PathBuf,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    Server { host: fixture.clone(), fixture, overlay }
}

impl Server {
    fn config(&self) -> Arc<Config> {
        Arc::new(config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config)
    }

    fn edit_config(&self, edit: impl FnOnce(String) -> String) {
        let path = Path::new("/etc/moi/moi.toml");
        let text = edit(self.host.read_to_string(path).unwrap());
        self.host.write(path, text.as_bytes(), 0o644).unwrap();
    }

    fn db(&self) -> Db {
        let state = StateDir::new("/var/lib/moi");
        state.ensure(self.host.as_ref()).unwrap();
        state.open_db(self.host.as_ref()).unwrap()
    }

    fn check(&self, name: &str) -> Arc<dyn Check> {
        checks::enabled(&self.config())
            .into_iter()
            .find(|c| c.name() == name)
            .unwrap_or_else(|| panic!("{name} not enabled"))
    }

    /// (exit code, stdout) of an in-process `moi …`.
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        let code = match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => 0,
            Err(e) => {
                if e.exit_code() != 1 {
                    out.extend_from_slice(e.to_string().as_bytes());
                }
                e.exit_code()
            }
        };
        (code, String::from_utf8(out).unwrap())
    }
}

// ------------------------------------------------------------------ memory: deltas and sustained conditions

#[test]
fn a_condition_is_reported_only_after_holding_for_the_configured_number_of_runs() {
    let mut m = Memory::default();
    assert!(!m.sustain("cpu", true, 3));
    assert!(!m.sustain("cpu", true, 3));
    assert!(m.sustain("cpu", true, 3), "third run in a row");
    assert!(m.sustain("cpu", true, 3), "and it keeps being reported while it holds");
    assert!(!m.sustain("cpu", false, 3));
    assert!(!m.sustain("cpu", true, 3), "a pause starts the count again");
    assert!(m.sustain("swap", true, 1), "one run is enough when asked for");
}

#[test]
fn a_recorded_run_stores_its_memory_and_result_and_a_dry_run_stores_nothing() {
    let s = server("checks-modes");
    let (config, db, resources) = (s.config(), s.db(), s.check("resources"));
    // dry: the first-ever run has no CPU delta, and leaves nothing behind
    let dry = checks::run(&s.host, &config, &db, &resources, Mode::Dry).unwrap();
    assert_eq!((dry.status, dry.message.as_str()), (Status::Up, "OK: RAM 38%, swap 2%, CPU 48C"));
    assert_eq!(Memory::load(&db, "resources").unwrap(), Memory::default());
    assert_eq!(db.conn().query_row("SELECT count(*) FROM check_results", [], |r| r.get::<_, i64>(0)).unwrap(), 0);

    // recorded: counters are kept for the next run; restart counts are the services check's
    checks::run(&s.host, &config, &db, &resources, Mode::Record).unwrap();
    let memory = Memory::load(&db, "resources").unwrap();
    assert_eq!(memory.values["cpu"], "9362000 8050000");
    assert!(!memory.values.contains_key("restarts"), "{:?}", memory.values);
    checks::run(&s.host, &config, &db, &s.check("services"), Mode::Record).unwrap();
    let services = Memory::load(&db, "services").unwrap();
    assert!(services.values["restarts"].contains("\"jellyfin\":0"), "{:?}", services.values);
    let (status, message): (String, String) = db
        .conn()
        .query_row("SELECT status, message FROM check_results WHERE check_name = 'resources'", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!((status.as_str(), message.as_str()), ("up", "OK: RAM 38%, swap 2%, CPU 48C"));

    // the machine works for five minutes at 95 % CPU: a dry run sees it, any number of times, without counting it
    s.host.write(Path::new("/proc/stat"), b"cpu  1028500 2000 300000 8001000 50500 0 10000 0 0 0\n", 0o644).unwrap();
    for _ in 0..3 {
        let dry = checks::run(&s.host, &config, &db, &resources, Mode::Dry).unwrap();
        assert_eq!(dry.message, "OK: CPU 95%, RAM 38%, swap 2%, CPU 48C");
    }
    assert_eq!(Memory::load(&db, "resources").unwrap().sustained.get("cpu"), None);
    // recorded runs count: half an hour of it is an alert, less is a build
    let mut memory = Memory::load(&db, "resources").unwrap();
    memory.sustained.insert("cpu".into(), 4);
    memory.save(&db, "resources", 0).unwrap();
    let first = checks::run(&s.host, &config, &db, &resources, Mode::Record).unwrap();
    assert_eq!(first.status, Status::Up);
    s.host.write(Path::new("/proc/stat"), b"cpu  1057000 2000 300000 8002000 51000 0 10000 0 0 0\n", 0o644).unwrap();
    let second = checks::run(&s.host, &config, &db, &resources, Mode::Record).unwrap();
    assert_eq!(
        (second.status, second.message.as_str()),
        (Status::Down, "Problem: CPU 95% for 30+ min | CPU 95%, RAM 38%, swap 2%, CPU 48C")
    );
    // it cools down: the condition is forgotten
    s.host.write(Path::new("/proc/stat"), b"cpu  1058000 2000 300000 8030000 52000 0 10000 0 0 0\n", 0o644).unwrap();
    let third = checks::run(&s.host, &config, &db, &resources, Mode::Record).unwrap();
    assert_eq!(third.status, Status::Up);
    assert_eq!(Memory::load(&db, "resources").unwrap().sustained.get("cpu"), None);
    // four of resources, one of services
    assert_eq!(db.conn().query_row("SELECT count(*) FROM check_results", [], |r| r.get::<_, i64>(0)).unwrap(), 5);
}

#[test]
fn the_sustain_text_follows_the_configured_runs_and_interval() {
    let s = server("checks-sustain-text");
    s.edit_config(|t| {
        t.replace("[checks.resources]\n", "[checks.resources]\ninterval = \"2m\"\ncpu_sustain_runs = 3\n")
    });
    let (config, db, resources) = (s.config(), s.db(), s.check("resources"));
    let mut memory = Memory::default();
    memory.values.insert("cpu".into(), "9332000 8048500".into());
    memory.sustained.insert("cpu".into(), 2);
    memory.save(&db, "resources", 0).unwrap();
    let result = checks::run(&s.host, &config, &db, &resources, Mode::Dry).unwrap();
    assert_eq!(result.message, "Problem: CPU 95% for 6+ min | CPU 95%, RAM 38%, swap 2%, CPU 48C");
}

// ------------------------------------------------------------------ a check that dies still reports

struct Fake {
    behaviour: fn() -> Outcome,
    timeout: Duration,
}

impl Check for Fake {
    fn name(&self) -> String {
        "fake".into()
    }
    fn timeout(&self, _: &Config) -> Duration {
        self.timeout
    }
    fn interval(&self, _: &Config) -> Duration {
        Duration::from_secs(300)
    }
    fn monitor(&self, _: &Config) -> Option<String> {
        None
    }
    fn run(&self, _: &Cx, memory: &mut Memory) -> Outcome {
        memory.values.insert("touched".into(), "yes".into());
        (self.behaviour)()
    }
}

#[test]
fn a_check_that_panics_or_hangs_is_reported_as_down_and_remembers_nothing() {
    let s = server("checks-crash");
    let (config, db) = (s.config(), s.db());
    let crashing: Arc<dyn Check> =
        Arc::new(Fake { behaviour: || panic!("division by zero"), timeout: Duration::from_secs(5) });
    let result = checks::run(&s.host, &config, &db, &crashing, Mode::Record).unwrap();
    assert_eq!((result.status, result.message.as_str()), (Status::Down, "check crashed: division by zero"));

    let hanging: Arc<dyn Check> = Arc::new(Fake {
        behaviour: || {
            std::thread::sleep(Duration::from_secs(3));
            Outcome::up("late")
        },
        timeout: Duration::from_millis(100),
    });
    let started = std::time::Instant::now();
    let result = checks::run(&s.host, &config, &db, &hanging, Mode::Record).unwrap();
    assert!(started.elapsed() < Duration::from_secs(2), "a hung check must not hang the engine");
    assert_eq!((result.status, result.message.as_str()), (Status::Down, "check crashed: timed out after 0s"));
    assert_eq!(
        Memory::load(&db, "fake").unwrap(),
        Memory::default(),
        "a run that did not finish leaves the memory as it was"
    );
    assert_eq!(
        db.conn()
            .query_row("SELECT count(*) FROM check_results WHERE status = 'down'", [], |r| r.get::<_, i64>(0))
            .unwrap(),
        2
    );
}

// ------------------------------------------------------------------ storage details

#[test]
fn the_write_test_cleans_up_after_itself() {
    let s = server("checks-storage-probe");
    let (config, db, storage) = (s.config(), s.db(), s.check("storage"));
    let result = checks::run(&s.host, &config, &db, &storage, Mode::Dry).unwrap();
    assert_eq!(result.message, "OK: nvme0n1 3% worn, nvme0n1 34C, sda 31C, / 31% used, /mnt/storage 19% used");
    assert!(!s.host.exists(Path::new("/mnt/storage/.storage-check")));
    assert!(!s.overlay.join("mnt/storage/.storage-check").exists());
}

#[test]
fn disks_are_discovered_when_not_listed() {
    let s = server("checks-storage-auto");
    s.edit_config(|t| {
        let start = t.find("disks = [").unwrap();
        let end = t[start..].find("]\n").unwrap() + start + 2;
        format!("{}{}", &t[..start], &t[end..])
    });
    // discovery finds nvme0n1 (type nvme) and sda (type auto); loop devices are not disks
    s.fixture.add_command(
        "smartctl --json -H -A -i -l selftest -n standby,3 -d auto /dev/sda",
        0,
        r#"{"ata_smart_attributes":{"table":[{"id":194,"raw":{"string":"33"}}]}}"#,
    );
    let result = checks::run(&s.host, &s.config(), &s.db(), &s.check("storage"), Mode::Dry).unwrap();
    assert_eq!(result.message, "OK: nvme0n1 3% worn, nvme0n1 34C, sda 33C, / 31% used, /mnt/storage 19% used");
    assert!(!s.fixture.commands_run().iter().any(|c| c.contains("loop0")));
}

// ------------------------------------------------------------------ storage: baselines, self-tests, --ack

const SDA_ASLEEP_OK: &str = "smartctl --json -H -A -i -l selftest -n standby,3 -d sat /dev/sda";
const SDA_WOKEN: &str = "smartctl --json -H -A -i -l selftest -d sat /dev/sda";

/// The fixture's report for sda, changed by `edit`, canned for both ways the disk is read.
fn sda_reports(s: &Server, edit: impl Fn(&mut serde_json::Value)) {
    let file = common::fixture_dir("atlas").join(format!("commands/{}.out", FixtureHost::command_key(SDA_ASLEEP_OK)));
    let mut report: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    edit(&mut report);
    for line in [SDA_ASLEEP_OK, SDA_WOKEN] {
        s.fixture.add_command(line, 0, &report.to_string());
    }
}

/// Set a raw value of sda's attribute.
fn attribute(report: &mut serde_json::Value, id: u64, raw: u64) {
    let table = report["ata_smart_attributes"]["table"].as_array_mut().unwrap();
    let entry = table.iter_mut().find(|a| a["id"] == id).unwrap();
    entry["raw"] = serde_json::json!({ "value": raw, "string": raw.to_string() });
}

/// Make the newest finished self-test of sda an extended one that failed, 24 power-on hours ago.
fn failed_long_test(report: &mut serde_json::Value) {
    report["ata_smart_self_test_log"]["standard"]["table"][0] = serde_json::json!({
        "type": { "value": 2, "string": "Extended offline" },
        "status": { "value": 115, "string": "Completed: read failure", "passed": false },
        "lifetime_hours": 14176,
        "lba": 1_834_228_771u64
    });
}

fn storage_values(db: &Db) -> std::collections::BTreeMap<String, String> {
    Memory::load(db, "storage").unwrap().values
}

#[test]
fn a_disks_baseline_is_taken_by_recorded_runs_only_and_a_rise_stays_reported() {
    let s = server("checks-storage-baseline");
    let (config, db, storage) = (s.config(), s.db(), s.check("storage"));
    checks::run(&s.host, &config, &db, &storage, Mode::Dry).unwrap();
    assert!(storage_values(&db).is_empty(), "a manual run writes no baseline");

    let now = "1795712400";
    let first = checks::run(&s.host, &config, &db, &storage, Mode::Record).unwrap();
    assert_eq!(first.status, Status::Up);
    let values = storage_values(&db);
    for id in [5, 10, 196, 197, 198, 199] {
        assert_eq!(values[&format!("baseline.FAKESERIAL01.{id}")], format!("0 {now}"), "attribute {id}");
    }
    assert_eq!(values["read./dev/sda"], now);
    assert_eq!(values["read./dev/nvme0n1"], now);
    assert!(!values.keys().any(|k| k.starts_with("baseline.FAKESERIAL02")), "NVMe has no ATA counters: {values:?}");

    // the link starts to fail: reported against the baseline, by a manual run too
    sda_reports(&s, |r| attribute(r, 199, 12));
    let expected = "Problem: sda (CRC errors 0 → 12 since 2026-11-26: cable or USB bridge) ";
    for mode in [Mode::Dry, Mode::Record, Mode::Record] {
        let result = checks::run(&s.host, &config, &db, &storage, mode).unwrap();
        assert_eq!((result.status, result.message.as_str()), (Status::Down, expected), "{mode:?}");
    }
    assert_eq!(storage_values(&db)["baseline.FAKESERIAL01.199"], format!("0 {now}"), "a rise never clears itself");
    // a counter that goes back down is no longer a problem
    sda_reports(&s, |r| attribute(r, 199, 0));
    assert_eq!(checks::run(&s.host, &config, &db, &storage, Mode::Dry).unwrap().status, Status::Up);
}

#[test]
fn ack_makes_the_current_values_the_baseline_and_is_the_only_manual_run_that_writes() {
    let s = server("checks-storage-ack");
    let (config, db, storage) = (s.config(), s.db(), s.check("storage"));
    checks::run(&s.host, &config, &db, &storage, Mode::Record).unwrap();
    sda_reports(&s, |r| {
        attribute(r, 199, 40);
        failed_long_test(r);
    });
    let before = storage_values(&db);
    let (code, out) = s.moi(&["check", "storage"]);
    assert_eq!(
        (code, out.as_str()),
        (
            1,
            "down: Problem: sda (CRC errors 0 → 40 since 2026-11-26: cable or USB bridge) sda (long self-test failed 2026-11-25) \n"
        )
    );
    assert_eq!(storage_values(&db), before, "moi check without --ack writes nothing");

    let (code, out) = s.moi(&["check", "storage", "--ack", "sda"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "sda FAKESERIAL01: acknowledged CRC errors 0 → 40, long self-test failed 2026-11-25\n")
    );
    let values = storage_values(&db);
    assert_eq!(values["baseline.FAKESERIAL01.199"], "40 1795712400");
    assert_eq!(values["baseline.FAKESERIAL01.self-test"], "14176");
    assert_eq!(s.moi(&["check", "storage"]).0, 0, "acknowledged: up again");

    // every disk, or one by serial number; nothing new is said as such
    let (code, out) = s.moi(&["check", "storage", "--ack"]);
    assert_eq!(
        (code, out.as_str()),
        (
            0,
            "nvme0n1 FAKESERIAL02: baseline set to the current values (nothing had risen)\nsda FAKESERIAL01: baseline set to the current values (nothing had risen)\n"
        )
    );
    let (code, out) = s.moi(&["check", "storage", "--ack", "FAKESERIAL02", "--json"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["acknowledged"].as_array().unwrap().len(), 1);
    assert_eq!(v["acknowledged"][0]["device"], "/dev/nvme0n1");
    assert_eq!(v["acknowledged"][0]["serial"], "FAKESERIAL02");
    assert_eq!(v["acknowledged"][0]["changes"], serde_json::json!([]));

    let (code, out) = s.moi(&["check", "storage", "--ack", "sdz"]);
    assert_eq!((code, out.as_str()), (2, "no disk sdz: name a device (nvme0n1, sda) or a serial number"));
    // a disk that cannot be read is said, and makes the run exit 1
    s.fixture.add_command(SDA_WOKEN, 2, "");
    let (code, out) = s.moi(&["check", "storage", "--ack", "/dev/sda"]);
    assert_eq!((code, out.as_str()), (1, "sda: not acknowledged: SMART unreadable\n"));
}

#[test]
fn a_sleeping_disk_is_left_asleep_until_it_has_not_been_read_for_too_long() {
    let s = server("checks-storage-asleep");
    s.fixture.add_command(SDA_ASLEEP_OK, 3, r#"{"smartctl":{"messages":[{"string":"Device is in STANDBY mode, exit(3)","severity":"information"}],"exit_status":3}}"#);
    let (config, db, storage) = (s.config(), s.db(), s.check("storage"));
    let result = checks::run(&s.host, &config, &db, &storage, Mode::Record).unwrap();
    assert_eq!(result.message, "OK: nvme0n1 3% worn, nvme0n1 34C, sda asleep, / 31% used, /mnt/storage 19% used");
    assert!(!s.fixture.commands_run().iter().any(|c| c == SDA_WOKEN), "not woken");
    // asleep since this run, as far as moi knows; a week later it is read once anyway
    assert_eq!(storage_values(&db)["read./dev/sda"], "1795712400");
    s.fixture.advance(Duration::from_secs(7 * 86_400));
    let result = checks::run(&s.host, &config, &db, &storage, Mode::Record).unwrap();
    assert_eq!(result.message, "OK: nvme0n1 3% worn, nvme0n1 34C, sda 31C, / 31% used, /mnt/storage 19% used");
    assert_eq!(s.fixture.commands_run().iter().filter(|c| *c == SDA_WOKEN).count(), 1);
    // and then left alone again
    let result = checks::run(&s.host, &config, &db, &storage, Mode::Record).unwrap();
    assert!(result.message.contains("sda asleep"), "{}", result.message);
}

// ------------------------------------------------------------------ custom checks

#[test]
fn a_custom_check_is_up_on_exit_0_and_its_first_line_is_the_message() {
    let s = server("checks-custom");
    s.edit_config(|t| {
        format!("{t}\n[[checks.custom]]\nname = \"certs\"\nrun = \"/usr/local/bin/check-certs --days 14\"\ninterval = \"1h\"\nmonitor = \"Certificates\"\n\n[[checks.custom]]\nname = \"quiet\"\nrun = \"/usr/local/bin/quiet\"\n\n[[checks.custom]]\nname = \"gone\"\nrun = \"/usr/local/bin/gone\"\n")
    });
    let (config, db) = (s.config(), s.db());
    let names: Vec<String> = checks::enabled(&config).iter().map(|c| c.name()).collect();
    assert_eq!(names, ["resources", "storage", "services", "certs", "quiet", "gone"]);

    s.fixture.add_command(
        "/usr/local/bin/check-certs --days 14",
        0,
        "all certificates valid for 60+ days\nsecond line ignored\n",
    );
    let up = checks::run(&s.host, &config, &db, &s.check("certs"), Mode::Dry).unwrap();
    assert_eq!(
        (up.status, up.message.as_str(), up.monitor.as_deref()),
        (Status::Up, "all certificates valid for 60+ days", Some("Certificates"))
    );

    s.fixture.add_command("/usr/local/bin/check-certs --days 14", 2, "notes.example.com expires in 3 days\n");
    let down = checks::run(&s.host, &config, &db, &s.check("certs"), Mode::Dry).unwrap();
    assert_eq!((down.status, down.message.as_str()), (Status::Down, "notes.example.com expires in 3 days"));

    // silent scripts get a message anyway
    s.fixture.add_command("/usr/local/bin/quiet", 0, "");
    assert_eq!(checks::run(&s.host, &config, &db, &s.check("quiet"), Mode::Dry).unwrap().message, "OK");
    s.fixture.add_command("/usr/local/bin/quiet", 3, "");
    assert_eq!(checks::run(&s.host, &config, &db, &s.check("quiet"), Mode::Dry).unwrap().message, "exit status 3");
    // a script that cannot be started is a failing check, not a crash
    let gone = checks::run(&s.host, &config, &db, &s.check("gone"), Mode::Dry).unwrap();
    assert_eq!(gone.status, Status::Down);
    assert!(gone.message.starts_with("cannot run /usr/local/bin/gone: "), "{}", gone.message);
}

// ------------------------------------------------------------------ pushing

fn bind(db: &Db, check: &str, token: &str) {
    db.conn()
        .execute(
            "INSERT INTO monitor_bindings (owner, push_token, updated_at) VALUES (?1, ?2, 0)",
            (format!("check:{check}"), token),
        )
        .unwrap();
}

/// A fake Kuma that records every request line it gets and answers 200 (as does everything else on this
/// network: the apps the services check asks are all fine).
fn kuma(s: &Server) -> Arc<Mutex<Vec<String>>> {
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = seen.clone();
    s.fixture.set_http(Arc::new(move |authority, raw| {
        let line = String::from_utf8_lossy(raw).lines().next().unwrap_or_default().to_string();
        if authority == "uptime.home:80" {
            log.lock().unwrap().push(format!("{authority} {line}"));
        }
        b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}".to_vec()
    }));
    seen
}

#[test]
fn moi_check_without_push_never_contacts_kuma() {
    let s = server("checks-no-push");
    let requests = kuma(&s);
    bind(&s.db(), "resources", "FAKEresourcesTok01");
    let (code, out) = s.moi(&["check"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        out,
        "[resources] up: OK: RAM 38%, swap 2%, CPU 48C\n[storage] up: OK: nvme0n1 3% worn, nvme0n1 34C, sda 31C, / 31% used, /mnt/storage 19% used\n[services] up: All 35 containers + 7 swarm services running, 17 app, 4 database, 10 edge checks OK\n"
    );
    assert_eq!(*requests.lock().unwrap(), Vec::<String>::new());
    assert_eq!(s.fixture.journal_entries().len(), 0);
}

#[test]
fn push_sends_one_status_and_one_message_to_the_bound_monitor() {
    let s = server("checks-push");
    let requests = kuma(&s);
    bind(&s.db(), "storage", "FAKEstorageTok0003");
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    let (code, out) = s.moi(&["check", "storage", "--push"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "up: OK: nvme0n1 3% worn, nvme0n1 34C, sda 31C, / 31% used, /mnt/storage 19% used\n")
    );
    let sent = requests.lock().unwrap().clone();
    assert_eq!(
        sent,
        [
            "uptime.home:80 GET /api/push/FAKEstorageTok0003?status=up&msg=OK%3A%20nvme0n1%203%25%20worn%2C%20nvme0n1%2034C%2C%20sda%2031C%2C%20%2F%2031%25%20used%2C%20%2Fmnt%2Fstorage%2019%25%20used&ping= HTTP/1.1"
        ]
    );
    assert_eq!(sent[0].matches("status=").count(), 1, "exactly one status");
    assert_eq!(sent[0].matches("msg=").count(), 1);
    // the result is in the journal under the check's tag
    let entry = &s.fixture.journal_entries()[0];
    assert_eq!(entry[0].1, "up: OK: nvme0n1 3% worn, nvme0n1 34C, sda 31C, / 31% used, /mnt/storage 19% used");
    assert_eq!(entry[2], ("SYSLOG_IDENTIFIER".to_string(), "moi-check-storage".to_string()));
}

#[test]
fn a_push_that_cannot_happen_says_why_and_never_fails_the_check() {
    let s = server("checks-push-problems");
    let requests = kuma(&s);
    // not bound yet
    let (code, out) = s.moi(&["check", "resources", "--push"]);
    assert_eq!(code, 0);
    assert_eq!(
        out,
        "up: OK: RAM 38%, swap 2%, CPU 48C\nnot pushed: Uptime Kuma has no monitor \"Server Resources\" of moi's yet (`moi monitors sync` makes it)\n"
    );
    // bound, but Kuma answers with an error: three attempts (curl --retry 2), then the reason
    bind(&s.db(), "resources", "FAKEresourcesTok01");
    s.fixture.set_http(Arc::new({
        let log = requests.clone();
        move |_, _| {
            log.lock().unwrap().push("attempt".into());
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec()
        }
    }));
    let (code, out) = s.moi(&["check", "resources", "--push", "--json"]);
    assert_eq!(code, 0);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(v["checks"][0]["pushed"], "push failed: HTTP 404");
    assert_eq!(requests.lock().unwrap().len(), 3);
}

// ------------------------------------------------------------------ the command

#[test]
fn moi_check_exits_1_when_something_is_down_and_prints_json_on_request() {
    let s = server("checks-cli");
    s.host
        .write(
            Path::new("/proc/meminfo"),
            b"MemTotal: 16163412 kB\nMemAvailable: 9876540 kB\nSwapTotal: 4194300 kB\nSwapFree: 400000 kB\n",
            0o644,
        )
        .unwrap();
    // read back at 2 MB/s since the run five minutes ago, and busy for ten minutes before it
    s.host.write(Path::new("/proc/vmstat"), b"pswpin 1146485\n", 0o644).unwrap();
    let mut memory = Memory::default();
    let before = cestmoi::host::unix_seconds(s.host.now()) - 300;
    memory.values.insert("swap_in".to_string(), format!("{before} {} {}", 1_000_000_u64 * 4096, before - 600));
    memory.save(&s.db(), "resources", 0).unwrap();
    let (code, out) = s.moi(&["check"]);
    assert_eq!(code, 1);
    assert!(
        out.starts_with(
            "[resources] down: Problem: swap read back at 2 MB/s for 15+ min (memory pressure) | RAM 38%, swap 90%, CPU 48C\n[storage] up: "
        ),
        "{out}"
    );
    // one check alone prints exactly `status: message`
    let (code, out) = s.moi(&["check", "resources"]);
    assert_eq!(
        (code, out.as_str()),
        (1, "down: Problem: swap read back at 2 MB/s for 15+ min (memory pressure) | RAM 38%, swap 90%, CPU 48C\n")
    );

    let (code, out) = s.moi(&["check", "--json"]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!((v["ok"].as_bool(), v["down"].as_u64()), (Some(true), Some(1)));
    assert_eq!(v["checks"][0]["name"], "resources");
    assert_eq!(v["checks"][0]["status"], "down");
    assert_eq!(v["checks"][0]["monitor"], "Server Resources");
    assert!(v["checks"][0]["pushed"].is_null());
    assert_eq!(v["checks"][1]["status"], "up");

    let (code, out) = s.moi(&["check", "nope"]);
    assert_eq!((code, out.as_str()), (2, "no such check: nope (enabled: resources, storage, services)"));
}

#[test]
fn a_server_without_checks_says_how_to_add_one() {
    let overlay = common::scratch("checks-none");
    let host: Arc<dyn Host> =
        Arc::new(FixtureHost::open(&common::fixture_dir("minimal")).unwrap().with_overlay(&overlay).unwrap());
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["check"]).unwrap(), host, &mut out).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "no checks are enabled: add [checks.resources], [checks.storage], [checks.services] or [[checks.custom]] to moi.toml\n"
    );
}

// ------------------------------------------------------------------ services: healing, the probe log, the edge on its own

fn heal_requests(s: &Server) -> Vec<String> {
    s.fixture.docker_requests().into_iter().filter(|r| r.starts_with("POST") && !r.contains("/exec")).collect()
}

/// The atlas fixture's container `name`, as Docker would answer for it.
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

/// Gluetun not running (and therefore without an address), its state set by `edit`.
fn gluetun_stopped(s: &Server, edit: impl Fn(&mut serde_json::Value)) {
    let (id, mut gluetun) = container("gluetun");
    gluetun["State"]["Status"] = "exited".into();
    gluetun["State"]["Running"] = false.into();
    edit(&mut gluetun["State"]);
    for (_, network) in gluetun["NetworkSettings"]["Networks"].as_object_mut().unwrap() {
        network["IPAddress"] = "".into();
    }
    s.fixture.set_docker(&format!("/containers/{id}/json"), &gluetun.to_string());
    s.fixture.set_docker("/containers/gluetun/json", &gluetun.to_string());
}

/// Gluetun crashed: exited with an error.
fn gluetun_down(s: &Server) {
    gluetun_stopped(s, |state| state["ExitCode"] = 1.into());
}

const VPN_DOWN: &str = "Failing: gluetun (exited) qbittorrent (no IP) sabnzbd (no IP) gluetun-portforward (no IP) ";

/// What the services check found when Gluetun is down, as the heal rule's reason says it.
const VPN_FOUND: &str =
    "the services check found gluetun (exited), qbittorrent (no IP), sabnzbd (no IP), gluetun-portforward (no IP)";

/// Restarting Gluetun fixes it: it runs again, with its addresses.
fn restart_fixes_gluetun(s: &Server) {
    let (id, gluetun) = container("gluetun");
    for path in [format!("/containers/{id}/json"), "/containers/gluetun/json".to_string()] {
        s.fixture.set_docker_after("POST /containers/gluetun/restart", &path, &gluetun.to_string());
    }
}

#[test]
fn a_manual_check_reports_what_is_failing_and_heals_nothing() {
    let s = server("checks-services-dry");
    gluetun_down(&s);
    let result = checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Dry).unwrap();
    assert_eq!(result.message, format!("{VPN_DOWN}[vpn-stack: not healed by a manual check] "));
    assert_eq!(heal_requests(&s), Vec::<String>::new(), "nothing was restarted");
    assert_eq!(s.db().conn().query_row("SELECT count(*) FROM heal_cooldowns", [], |r| r.get::<_, i64>(0)).unwrap(), 0);
}

#[test]
fn a_recorded_check_restarts_the_vpn_stack_in_order_and_then_waits_out_the_cooldown() {
    let s = server("checks-services-heal");
    gluetun_down(&s);
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    let (config, db, services) = (s.config(), s.db(), s.check("services"));
    let first = checks::run(&s.host, &config, &db, &services, Mode::Record).unwrap();
    // what it restarted has until the next look to be well
    assert_eq!(first.status, Status::Up, "{}", first.message);
    assert!(first.message.ends_with("; being repaired: gluetun"), "{}", first.message);
    assert_eq!(
        heal_requests(&s),
        [
            "POST /containers/gluetun/restart",
            "POST /containers/qbittorrent/restart",
            "POST /containers/sabnzbd/restart"
        ]
    );
    // what triggered it is in the journal
    let entry =
        s.fixture.journal_entries().into_iter().find(|e| e[0].1.starts_with("heal vpn-stack")).expect("heal is logged");
    assert_eq!(entry[0].1, format!("heal vpn-stack: {VPN_FOUND}"));
    assert!(entry.contains(&("MOI_RULE".to_string(), "vpn-stack".to_string())), "{entry:?}");

    // five minutes later it is still down: no second restart
    s.fixture.advance(Duration::from_secs(300));
    let second = checks::run(&s.host, &config, &db, &services, Mode::Record).unwrap();
    assert_eq!(second.message, format!("{VPN_DOWN}[auto-restart already tried in the last 30 min, needs a look] "));
    assert_eq!(heal_requests(&s).len(), 3);
    // and the journal says it was held back, under the rule's name, as the heal was
    let held = s
        .fixture
        .journal_entries()
        .into_iter()
        .find(|e| e[0].1.starts_with("heal vpn-stack not run"))
        .expect("a heal held back by its cooldown is logged");
    assert_eq!(
        held[0].1,
        format!(
            "heal vpn-stack not run: {VPN_FOUND}; it has found something failing since 12:00 EST, but it ran less than 30m ago (its cooldown); needs a look"
        )
    );
    assert!(held.contains(&("MOI_RULE".to_string(), "vpn-stack".to_string())), "{held:?}");
    // after the cooldown it is tried again
    s.fixture.advance(Duration::from_secs(1500));
    let third = checks::run(&s.host, &config, &db, &services, Mode::Record).unwrap();
    assert!(
        third.message.ends_with(
            "[vpn-stack: restarted gluetun with qbittorrent and sabnzbd; gluetun (exited) still fails, needs a look] "
        ),
        "{}",
        third.message
    );
    assert_eq!(heal_requests(&s).len(), 6);
}

#[test]
fn a_repair_that_works_is_checked_again_and_sends_nothing_but_is_kept_with_why() {
    let s = server("checks-services-repaired");
    gluetun_down(&s);
    restart_fixes_gluetun(&s);
    let (config, db, services) = (s.config(), s.db(), s.check("services"));
    let result = checks::run(&s.host, &config, &db, &services, Mode::Record).unwrap();
    // repaired first and checked again: nothing is failing, so the monitor hears nothing but "up"
    assert_eq!(result.status.as_str(), "up", "{}", result.message);
    assert!(result.message.starts_with("All ") && result.message.ends_with(" checks OK"), "{}", result.message);
    assert_eq!(
        heal_requests(&s),
        [
            "POST /containers/gluetun/restart",
            "POST /containers/qbittorrent/restart",
            "POST /containers/sabnzbd/restart"
        ]
    );
    // each container from how it was to how it is, why, and the rule
    let changes = s.host.changes().take();
    let said: Vec<(String, String, String)> = changes
        .iter()
        .map(|c| (c.what.clone(), c.before.clone().unwrap_or_default(), c.after.clone().unwrap_or_default()))
        .collect();
    assert_eq!(
        said,
        [
            ("the container gluetun".to_string(), "exited".to_string(), "restarted, running".to_string()),
            ("the container qbittorrent".to_string(), "running".to_string(), "restarted, running".to_string()),
            ("the container sabnzbd".to_string(), "running".to_string(), "restarted, running".to_string()),
        ]
    );
    assert_eq!(
        changes[0].why,
        format!("{VPN_FOUND}; the heal rule vpn-stack restarts gluetun, then qbittorrent and sabnzbd")
    );
    // kept for `moi status` until `moi log` shows it
    let unseen = cestmoi::heal::unseen(&db);
    assert_eq!(unseen.len(), 1);
    assert_eq!(
        unseen[0].repaired(&cestmoi::daemon::zone::load(s.host.as_ref())),
        "gluetun at 12:00 EST: moi restarted gluetun with qbittorrent and sabnzbd"
    );
}

/// The restarted VPN runs at once, and its forwarded port takes a moment more: no alert, and it is
/// kept as a repair that worked. One that is still not well at the next look is told.
#[test]
fn what_a_repair_restarted_has_until_the_next_look_to_be_well() {
    let run = |s: &Server| checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Record).unwrap();
    for works in [true, false] {
        let s = server(&format!("checks-services-repair-takes-a-moment-{works}"));
        gluetun_down(&s);
        let first = run(&s);
        assert_eq!(first.status, Status::Up, "{}", first.message);
        assert!(first.message.ends_with("; being repaired: gluetun"), "{}", first.message);
        assert!(cestmoi::heal::unseen(&s.db()).is_empty(), "not known yet whether it worked");
        s.fixture.advance(Duration::from_secs(300));
        if works {
            let (id, gluetun) = container("gluetun");
            for path in [format!("/containers/{id}/json"), "/containers/gluetun/json".to_string()] {
                s.fixture.set_docker(&path, &gluetun.to_string());
            }
            let next = run(&s);
            assert!(next.status == Status::Up && next.message.ends_with(" checks OK"), "{}", next.message);
            assert_eq!(cestmoi::heal::unseen(&s.db()).len(), 1, "for `moi status`");
        } else {
            let next = run(&s);
            assert_eq!(
                next.message,
                format!("{VPN_DOWN}[auto-restart already tried in the last 30 min, needs a look] ")
            );
            assert_eq!(cestmoi::heal::needing_a_look(&s.db()).len(), 1);
            // tried again after its cooldown while the "down" is out: that takes nothing back
            s.fixture.advance(Duration::from_secs(1800));
            assert_eq!(run(&s).status, Status::Down);
        }
    }
}

/// A file may say `tell = "always"`: it loads, and a repair that worked is no alert all the same.
#[test]
fn a_repair_that_works_is_no_alert_whatever_the_file_says_of_telling() {
    let s = server("checks-services-tell-always");
    s.edit_config(|t| t.replace("name = \"vpn-stack\"\n", "name = \"vpn-stack\"\ntell = \"always\"\n"));
    gluetun_down(&s);
    restart_fixes_gluetun(&s);
    let result = checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Record).unwrap();
    assert_eq!(result.status, Status::Up, "{}", result.message);
    assert_eq!(heal_requests(&s).len(), 3);
}

#[test]
fn a_rule_without_reports_gets_plain_ones_and_a_failed_action_says_why() {
    let s = server("checks-services-heal-defaults");
    gluetun_down(&s);
    s.edit_config(|t| {
        let start = t.find("[[heal]]\nname = \"vpn-stack\"").unwrap();
        let end = t[start..].find("\n\n").unwrap() + start;
        format!("{}[[heal]]\nname = \"vpn\"\nwhen = {{ failing = [\"gluetun\"] }}\naction = {{ run = \"/usr/local/bin/fix-vpn --now\" }}\ncooldown = \"10m\"{}", &t[..start], &t[end..])
    });
    let (config, db, services) = (s.config(), s.db(), s.check("services"));
    // the script is not there
    let failed = checks::run(&s.host, &config, &db, &services, Mode::Record).unwrap();
    assert!(
        failed.message.starts_with(&format!("{VPN_DOWN}[vpn: heal failed: cannot run /usr/local/bin/fix-vpn: ")),
        "{}",
        failed.message
    );
    // a failed attempt counts for the cooldown too
    let cooling = checks::run(&s.host, &config, &db, &services, Mode::Record).unwrap();
    assert_eq!(cooling.message, format!("{VPN_DOWN}[vpn: already tried in the last 10m, needs a look] "));
    s.fixture.advance(Duration::from_secs(600));
    s.fixture.add_command("/usr/local/bin/fix-vpn --now", 0, "restarted\n");
    let healed = checks::run(&s.host, &config, &db, &services, Mode::Record).unwrap();
    assert_eq!(
        healed.message,
        format!("{VPN_DOWN}[vpn: ran `/usr/local/bin/fix-vpn --now`; gluetun (exited) still fails, needs a look] ")
    );
}

#[test]
fn a_container_stopped_on_purpose_is_not_failing() {
    // `docker stop` ends with 0, 130, 137 or 143: someone stopped it, so it is not news by itself
    for code in [0, 130, 137, 143] {
        let s = server(&format!("checks-services-stopped-{code}"));
        // the last health result it had while it ran stays on a stopped container and says nothing now:
        // one that was stopped is not "exited, unhealthy"
        gluetun_stopped(&s, |state| {
            state["ExitCode"] = code.into();
            state["Health"] = serde_json::json!({ "Status": "unhealthy" });
        });
        let result = checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Dry).unwrap();
        // what depends on it still cannot be reached and says so (and the user's rule for those still applies)
        assert_eq!(
            result.message,
            "Failing: qbittorrent (no IP) sabnzbd (no IP) gluetun-portforward (no IP) [vpn-stack: not healed by a manual check] ",
            "exit {code}"
        );
    }
}

#[test]
fn a_container_in_trouble_is_failing_whatever_its_restart_policy() {
    type Edit = fn(&mut serde_json::Value);
    let trouble: [(&str, Edit); 4] = [
        ("gluetun (exited) ", |state| {
            state["ExitCode"] = 137.into();
            state["OOMKilled"] = true.into();
        }),
        ("gluetun (restarting) ", |state| state["Status"] = "restarting".into()),
        ("gluetun (dead) ", |state| state["Status"] = "dead".into()),
        ("gluetun (exited) ", |state| state["ExitCode"] = 2.into()),
    ];
    for (i, (shown, edit)) in trouble.into_iter().enumerate() {
        let s = server(&format!("checks-services-trouble-{i}"));
        gluetun_stopped(&s, edit);
        let result = checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Dry).unwrap();
        assert!(result.message.starts_with(&format!("Failing: {shown}qbittorrent (no IP)")), "{}", result.message);
    }
}

#[test]
fn a_swarm_task_is_judged_by_its_service_unless_it_says_it_is_unhealthy() {
    let s = server("checks-services-swarm-task");
    let tasks: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    let task = tasks
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["Labels"]["com.docker.swarm.service.name"] == "stencil-planner-x7k2");
    let id = task.unwrap()["Id"].as_str().unwrap().to_string();
    let file = common::fixture_dir("atlas").join(format!("docker/containers/{id}/json.json"));
    let mut inspect: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    // a task that stopped is the service's business (its replicas), not a failing container
    inspect["State"]["Status"] = "exited".into();
    inspect["State"]["ExitCode"] = 1.into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &inspect.to_string());
    let stopped = checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Dry).unwrap();
    assert!(!stopped.message.contains("stencil-planner"), "{}", stopped.message);
    // a running task whose health check fails is named by its service
    inspect["State"]["Status"] = "running".into();
    inspect["State"]["Health"] = serde_json::json!({"Status": "unhealthy"});
    s.fixture.set_docker(&format!("/containers/{id}/json"), &inspect.to_string());
    let sick = checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Dry).unwrap();
    assert!(sick.message.contains("stencil-planner-x7k2 (unhealthy) "), "{}", sick.message);
}

/// Dokploy deploys each pull request as a Swarm service of its own (`preview-<the app's
/// service>-<six characters>`), and takes it away again with the pull request.
fn with_previews(s: &Server, previews: &[(&str, u64)], replicas: &[(&str, u64)]) {
    let file = common::fixture_dir("atlas").join("docker/services.json");
    let mut list: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let all = list.as_array_mut().unwrap();
    let app = all.iter().find(|x| x["Spec"]["Name"] == "shelfmark-app-p9q1").unwrap().clone();
    for (name, _) in previews {
        let mut preview = app.clone();
        preview["ID"] = format!("FAKE{name}").into();
        preview["Spec"]["Name"] = (*name).into();
        all.push(preview);
    }
    for service in all.iter_mut() {
        let name = service["Spec"]["Name"].as_str().unwrap().to_string();
        if let Some((_, running)) = previews.iter().chain(replicas).find(|(n, _)| *n == name) {
            service["ServiceStatus"] = serde_json::json!({ "RunningTasks": running, "DesiredTasks": 1 });
        }
    }
    s.fixture.set_docker("/services", &list.to_string());
}

/// A preview that is being built, or failed, is its pull request's business: the services check neither
/// counts nor judges it. The app it is a preview of, and a service that is only called like one, are.
#[test]
fn a_preview_deployment_is_neither_counted_nor_judged_by_the_services_check() {
    let run = |s: &Server| checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Record).unwrap();
    let s = server("checks-services-previews");
    let whole = run(&s).message;
    let preview = "preview-shelfmark-app-p9q1-r0fvwy";
    with_previews(&s, &[(preview, 0)], &[]);
    let starting = run(&s);
    assert_eq!((starting.status, starting.message.as_str()), (Status::Up, whole.as_str()));
    // its tasks fail one after the other
    s.fixture.advance(Duration::from_secs(60));
    s.fixture.set_docker(
        "/tasks",
        &serde_json::json!([{
            "ID": "FAKEtask1", "ServiceID": format!("FAKE{preview}"), "DesiredState": "shutdown",
            "Status": { "State": "failed", "Timestamp": "2026-11-26T17:00:30.5Z" }
        }])
        .to_string(),
    );
    let failing = run(&s);
    assert_eq!((failing.status, failing.message.as_str()), (Status::Up, whole.as_str()));

    // the app itself at 0 of 1 is down as ever, and so is the deployer
    with_previews(&s, &[(preview, 0)], &[("shelfmark-app-p9q1", 0), ("dokploy", 0)]);
    let down = run(&s);
    assert_eq!(down.status, Status::Down);
    assert_eq!(down.message, "Failing: dokploy (swarm 0/1) shelfmark-app-p9q1 (swarm 0/1) ");
    // an app somebody called "preview-…" is an app
    with_previews(&s, &[("preview-gallery-x7k2", 0)], &[]);
    assert_eq!(run(&s).message, "Failing: preview-gallery-x7k2 (swarm 0/1) ");
}

/// The atlas services with this one at so many of its one task, last changed at `updated`.
fn deployed(s: &Server, name: &str, running: u64, updated: &str) {
    let file = common::fixture_dir("atlas").join("docker/services.json");
    let mut list: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    let service = list.as_array_mut().unwrap().iter_mut().find(|x| x["Spec"]["Name"] == name).unwrap();
    service["ServiceStatus"] = serde_json::json!({ "RunningTasks": running, "DesiredTasks": 1 });
    service["UpdatedAt"] = updated.into();
    s.fixture.set_docker("/services", &list.to_string());
}

/// A deploy starts the new task beside the old one, or stops the old one first: neither is a failure
/// while it is going on, and a deploy that never ends is one.
#[test]
fn a_service_that_is_being_deployed_is_told_only_when_it_does_not_come_up() {
    let run = |s: &Server| checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Record).unwrap();
    let (app, just_now) = ("shelfmark-app-p9q1", "2026-11-26T16:59:00Z");
    let s = server("checks-services-deploying");
    let whole = run(&s).message;
    for running in [2, 0] {
        deployed(&s, app, running, just_now);
        let during = run(&s);
        assert_eq!(during.status, Status::Up, "{}", during.message);
        assert!(during.message.ends_with(&format!("; being deployed: {app}")), "{}", during.message);
        deployed(&s, app, 1, just_now);
        assert_eq!(run(&s).message, whole, "over, and forgotten");
    }

    // it does not come up: told at the third look, though it is deployed again and again
    deployed(&s, app, 0, just_now);
    assert_eq!((run(&s).status, run(&s).status), (Status::Up, Status::Up));
    let down = run(&s);
    assert_eq!((down.status, down.message.as_str()), (Status::Down, "Failing: shelfmark-app-p9q1 (swarm 0/1) "));

    // nobody deployed it: told at once, and what else is being deployed does not hide it
    let s = server("checks-services-not-deploying");
    deployed(&s, app, 0, "2026-11-26T16:49:00Z");
    assert_eq!(run(&s).message, "Failing: shelfmark-app-p9q1 (swarm 0/1) ");
}

/// A preview that does not start is said once in the screen's "lately", and is no problem there.
#[test]
fn a_preview_that_fails_is_a_line_in_lately_and_no_problem() {
    let s = server("checks-services-preview-lately");
    let run = || checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Record).unwrap();
    let preview = "preview-shelfmark-app-p9q1-r0fvwy";
    let what = "a preview of shelfmark-app-p9q1 does not start";
    let facts = || {
        let loaded =
            cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
                .unwrap();
        let state = cestmoi::state::StateDir::new("/var/lib/moi");
        cestmoi::screen::gather(&s.host, &loaded.config, &state, &s.db(), &loaded.masker)
    };
    with_previews(&s, &[(preview, 0)], &[]);
    run();
    assert!(!facts().lately.iter().any(|e| e.what == what), "one that only begins says nothing");
    let failed = serde_json::json!([{
        "ID": "FAKEtask1", "ServiceID": format!("FAKE{preview}"), "DesiredState": "shutdown",
        "Status": { "State": "rejected", "Timestamp": "2026-11-26T17:00:30.5Z" }
    }]);
    s.fixture.set_docker("/tasks", &failed.to_string());
    s.fixture.advance(Duration::from_secs(60));
    run();
    run();
    let shown = facts();
    assert_eq!(shown.lately.iter().filter(|e| e.what == what).count(), 1, "{:?}", shown.lately);
    assert!(!shown.problems.iter().any(|p| p.what.contains("preview")), "{:?}", shown.problems);
    // the next push of the pull request works: nothing left to say
    s.fixture.set_docker("/tasks", "[]");
    with_previews(&s, &[(preview, 1)], &[]);
    run();
    assert!(!facts().lately.iter().any(|e| e.what == what));
}

/// An app with a public name, which has its own monitor, and a name at home breaks: one alert for one
/// app. A container whose public name has its monitor is that monitor's by every name, so "Server
/// Internal Services" does not go down with it through the name at home, and the note is a sentence of
/// its own.
#[test]
fn a_name_at_home_does_not_fail_the_services_check_when_its_containers_public_name_has_a_monitor() {
    let open = |test: &str, net: &str| {
        let case = common::scratch(&format!("{test}-case"));
        std::fs::write(case.join("net"), net).unwrap();
        let overlay = common::scratch(test);
        let fixture = Arc::new(
            FixtureHost::open(&common::fixture_dir("atlas"))
                .unwrap()
                .with_case(&case)
                .unwrap()
                .with_overlay(&overlay)
                .unwrap(),
        );
        Server { host: fixture.clone(), fixture, overlay }
    };
    let entry = |name: &str, public: bool| cestmoi::routes::Entry {
        name: name.into(),
        public,
        container: "jellyfin".into(),
        to: cestmoi::proxy::To::Container { name: "jellyfin".into(), port: 8096 },
        app: "Jellyfin".into(),
        who: cestmoi::routes::Who::Anyone,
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
        direct: false,
    };
    let message = |s: &Server| checks::run(&s.host, &s.config(), &s.db(), &s.check("services"), Mode::Dry).unwrap();
    // only a name at home: the services check is what watches it, and it is down
    let s = open("checks-services-own-monitor-home", "http jellyfin.home/ 502 Bad Gateway\n");
    let mut book = cestmoi::routes::Book::load(&s.db());
    book.names.push(entry("jellyfin.home", false));
    book.save(&s.db());
    let alone = message(&s);
    assert_eq!(
        (alone.status, alone.message.as_str()),
        (Status::Down, "Failing: traefik-lan:jellyfin.home (HTTP 502) ")
    );
    // with a public name, which has its monitor: both names are that monitor's
    book.names.push(entry("watch.example.com", true));
    book.save(&s.db());
    let watched = message(&s);
    assert_eq!(watched.status, Status::Up, "{}", watched.message);
    assert!(watched.message.ends_with("; 1 has a monitor of its own"), "{}", watched.message);
    // something else fails: the note is a sentence after what fails, never "…) ; …"
    let s = open(
        "checks-services-own-monitor-other",
        "http dokploy.home/ 502 Bad Gateway\nhttp jellyfin.home/ 502 Bad Gateway\n",
    );
    let mut book = cestmoi::routes::Book::load(&s.db());
    book.names.extend([entry("jellyfin.home", false), entry("watch.example.com", true)]);
    book.save(&s.db());
    assert_eq!(message(&s).message, "Failing: traefik-lan:dokploy.home (HTTP 502). 1 has a monitor of its own.");
}

#[test]
fn failed_public_probes_are_in_the_journal_even_when_the_retry_works() {
    let s = server("checks-services-probe-log");
    let case = common::scratch("checks-services-probe-log-case");
    std::fs::write(case.join("net"), "http notes.example.com/ 502,200\nhttp books.example.com/ 503\n").unwrap();
    let overlay = common::scratch("checks-services-probe-log-overlay");
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&overlay)
            .unwrap(),
    );
    fixture.set_env("JOURNAL_STREAM", "8:1");
    let host: Arc<dyn Host> = fixture.clone();
    let result = checks::run(&host, &s.config(), &s.db(), &s.check("services"), Mode::Dry).unwrap();
    assert_eq!(
        result.message,
        "Failing: public:books.example.com/ (HTTP 503 in 0.412000s; retry failed: HTTP 503 in 0.412000s; DNS now: 203.0.113.12) "
    );
    // under the check's own name, the probe that recovered too
    let probes: Vec<String> = fixture
        .journal_entries()
        .into_iter()
        .filter(|e| e.contains(&("SYSLOG_IDENTIFIER".to_string(), "moi-check-services".to_string())))
        .map(|e| e[0].1.clone())
        .collect();
    assert_eq!(
        probes,
        [
            "public:notes.example.com/ (HTTP 502 in 0.412000s; retry OK in 0.412000s; DNS now: 203.0.113.11)",
            "public:books.example.com/ (HTTP 503 in 0.412000s; retry failed: HTTP 503 in 0.412000s; DNS now: 203.0.113.12)",
        ]
    );
    assert!(!host.exists(Path::new("/var/log/moi")), "no log file of moi's own");
}

#[test]
fn the_edge_reports_on_its_own_when_it_has_its_own_monitor() {
    let s = server("checks-edge-own");
    s.edit_config(|t| t.replace("[checks.edge]\n", "[checks.edge]\nmonitor = \"Server Edge\"\n"));
    s.fixture.add_command("iptables -S DOCKER-USER", 0, "-A DOCKER-USER -j DROP\n");
    let (config, db) = (s.config(), s.db());
    let names: Vec<String> = checks::enabled(&config).iter().map(|c| c.name()).collect();
    assert_eq!(names, ["resources", "storage", "services", "edge"]);
    let services = checks::run(&s.host, &config, &db, &s.check("services"), Mode::Dry).unwrap();
    assert_eq!(services.message, "All 35 containers + 7 swarm services running, 17 app, 4 database checks OK");
    let edge = checks::run(&s.host, &config, &db, &s.check("edge"), Mode::Dry).unwrap();
    assert_eq!((edge.status, edge.monitor.as_deref()), (Status::Down, Some("Server Edge")));
    assert_eq!(
        edge.message,
        "Failing: firewall (missing: Intra-network container traffic) firewall (missing: Swarm outbound Internet) firewall (missing: devbox: VM to Internet) "
    );
    s.fixture.add_command(
        "iptables -S DOCKER-USER",
        0,
        "Intra-network container traffic\nSwarm outbound Internet\ndevbox: VM to Internet\n-A DOCKER-USER -j DROP\n",
    );
    assert_eq!(
        checks::run(&s.host, &config, &db, &s.check("edge"), Mode::Dry).unwrap().message,
        "All 10 edge checks OK"
    );
}

#[test]
fn services_works_without_docker_swarm_or_an_edge() {
    let overlay = common::scratch("checks-services-plain");
    let fixture = FixtureHost::open(&common::fixture_dir("minimal")).unwrap().with_overlay(&overlay).unwrap();
    common::write_config(
        &fixture,
        "[checks.services]\nhttp = [{ name = \"web\", target = \"localhost\", path = \"8080/\" }]\n",
        None,
    );
    let host: Arc<dyn Host> = Arc::new(fixture);
    let config = Arc::new(config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config);
    let state = StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();
    let services = checks::enabled(&config).into_iter().find(|c| c.name() == "services").unwrap();
    let result = checks::run(&host, &config, &db, &services, Mode::Dry).unwrap();
    assert_eq!(result.message, "Failing: web (no response) ");
}

/// While a boot settles, a check that is down says it is starting and is up for its monitor; and the run
/// the user asks for is what the screen shows afterwards, though it keeps no counter of the daemon's.
#[test]
fn a_check_during_a_boots_settling_is_starting_and_a_manual_run_is_what_the_screen_shows() {
    let s = server("checks-settling");
    s.edit_config(|t| format!("{t}\n[[checks.custom]]\nname = \"certs\"\nrun = \"/usr/local/bin/check-certs\"\n"));
    let (config, db) = (s.config(), s.db());
    s.fixture.add_command("/usr/local/bin/check-certs", 2, "notes.example.com does not answer\n");
    let now = cestmoi::host::unix_seconds(s.host.now());
    cestmoi::restore::verify::expect_verification(&db, "FAKE-boot");
    cestmoi::restore::verify::start_settling(&db, now - 130);
    let run = checks::run(&s.host, &config, &db, &s.check("certs"), Mode::Record).unwrap();
    assert_eq!(
        (run.status, run.message.as_str()),
        (Status::Up, "starting after a reboot (2m 10s): notes.example.com does not answer")
    );
    // ten minutes on, it is down as it is
    cestmoi::restore::verify::start_settling(&db, now - 601);
    let run = checks::run(&s.host, &config, &db, &s.check("certs"), Mode::Record).unwrap();
    assert_eq!(run.status, Status::Down);
    // the user's `moi check certs`, now that it answers: the screen's last word is that run's
    s.fixture.add_command("/usr/local/bin/check-certs", 0, "all certificates valid\n");
    let mut out = Vec::new();
    cestmoi::cli::execute(&cestmoi::cli::parse(&["check", "certs"]).unwrap(), s.host.clone(), &mut out).unwrap();
    let last: String = db
        .conn()
        .query_row("SELECT status FROM check_results WHERE check_name = 'certs' ORDER BY id DESC LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    assert_eq!(last, "up");
}
