//! `moi init` and `moi uninstall` (ARCHITECTURE.md § Init).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::{Read, Write};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cestmoi::cli;
use cestmoi::config::{self, Config, Paths};
use cestmoi::host::{Conn, FixtureHost, Host};
use cestmoi::init;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
}

/// A fixture machine with the binary just installed. `absent`: paths of the fixture that are not there.
fn server(fixture: &str, test: &str, absent: &[&str]) -> Server {
    let case = common::scratch(&format!("{test}-case"));
    std::fs::write(case.join("absent"), absent.iter().map(|path| format!("{path}\n")).collect::<String>()).unwrap();
    let overlay = common::scratch(test);
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir(fixture))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&overlay)
            .unwrap(),
    );
    let s = Server { host: fixture.clone(), fixture };
    s.host.create_dir_all(Path::new("/usr/local/bin"), 0o755).unwrap();
    s.host.write(Path::new("/usr/local/bin/moi"), b"#!moi\n", 0o755).unwrap();
    for command in ["daemon-reload", "enable --now moi.service", "restart moi.service", "disable --now moi.service"] {
        s.fixture.add_command(&format!("systemctl {command}"), 0, "");
    }
    s
}

/// The daemon's side of `/run/moi.sock`: it answers one line to whatever is asked.
#[derive(Debug)]
struct Answering(std::io::Cursor<Vec<u8>>);

impl Read for Answering {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl Write for Answering {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Conn for Answering {
    fn set_timeout(&mut self, _: Option<Duration>) -> std::io::Result<()> {
        Ok(())
    }
}

/// What a test writes the command's output to, shared with the fixture's record of the terminal.
struct Shared(Arc<Mutex<Vec<u8>>>);

impl Write for Shared {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// The cestmoi machine before moi was ever set up on it.
fn before(test: &str) -> Server {
    server("cestmoi", test, &["/etc/moi"])
}

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        let code = match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => 0,
            Err(e) => {
                out.extend(format!("moi: {e}\n").bytes());
                e.exit_code()
            }
        };
        (code, String::from_utf8(out).unwrap())
    }

    /// moi's daemon runs and answers on its socket.
    fn daemon(&self) {
        self.fixture.set_unix(
            Path::new("/run/moi.sock"),
            Arc::new(|| {
                Ok(Box::new(Answering(std::io::Cursor::new(b"{\"ok\":true,\"running\":true}\n".to_vec())))
                    as Box<dyn Conn>)
            }),
        );
    }

    /// Run a command at a terminal and return everything that was on it: the output, and every
    /// question with what was typed after it.
    fn at_terminal(&self, args: &[&str], typed: &[&str]) -> (u8, String) {
        let terminal: Arc<Mutex<Vec<u8>>> = Arc::default();
        self.fixture.record_terminal(terminal.clone());
        for answer in typed {
            self.fixture.answer(answer);
        }
        let mut out = Shared(terminal.clone());
        let code = match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => 0,
            Err(e) => {
                let _ = writeln!(out, "moi: {e}");
                e.exit_code()
            }
        };
        let all = String::from_utf8(terminal.lock().unwrap().clone()).unwrap();
        (code, all)
    }

    fn config(&self) -> Config {
        config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config
    }
}

fn golden(name: &str, actual: &str) {
    common::assert_golden(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/init").join(name),
        actual,
    );
}

#[test]
fn a_dry_run_on_cestmoi_prints_the_configuration_the_steps_and_the_removal_list_and_writes_nothing() {
    let s = before("init-dry-run");
    let (code, out) = s.moi(&["init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    golden("cestmoi-dry-run.txt", &out);
    assert!(!s.host.exists(Path::new("/etc/moi/moi.toml")) && !s.host.exists(Path::new("/var/lib/moi")));
}

/// Someone who presses Enter at every question, except those containing one of `to`, where they
/// type what goes with it.
fn person(s: &Server, to: &[(&str, &str)]) {
    let to: Vec<(String, String)> = to.iter().map(|(q, a)| ((*q).to_string(), (*a).to_string())).collect();
    s.fixture.answer_with(Arc::new(move |question| {
        Some(to.iter().find(|(q, _)| question.contains(q.as_str())).map(|(_, a)| a.clone()).unwrap_or_default())
    }));
}

const REMOVE: &str = "Remove them? Type yes: ";

#[test]
fn a_first_run_on_cestmoi_by_someone_who_presses_enter_at_everything_sets_moi_up_and_removes_nothing() {
    let s = before("init-enter");
    s.daemon();
    person(&s, &[]);
    let (code, all) = s.at_terminal(&["init"], &[]);
    golden("cestmoi-enter.txt", &all);
    // the one failing check is the server's own problem: it is shown and fails nothing
    assert_eq!(code, 0, "{all}");
    golden("cestmoi-moi.toml", &s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap());
    assert!(all.contains("Remove them? Type yes: ⏎\nnothing was removed\n"), "{all}");
    for still in ["/etc/cron.d/resource-check", "/opt/scripts/disk-audit.sh", "/etc/systemd/system/yams.service"] {
        assert!(s.host.exists(Path::new(still)), "{still}");
    }
    // what Enter keeps is kept for good; what Enter would have removed is asked about again
    assert_eq!(
        s.config().server.keep,
        [
            "/etc/systemd/system/serverstate-watch.service",
            "/etc/systemd/system/traefik-homelab.service",
            "/var/lib/AdGuardHome-legacy",
            "/var/lib/private-app",
            "instance:devbox"
        ]
    );
    let (_, again) = s.at_terminal(&["init"], &[]);
    assert!(
        again.contains("\ncron jobs (4)\n") && !again.contains("\nservices (2)\n") && !again.contains("directories"),
        "{again}"
    );
    assert_eq!(
        s.host.read_to_string(Path::new("/var/lib/moi/init-report.txt")).unwrap().lines().next(),
        Some("moi init: report")
    );
}

#[test]
fn approved_at_the_terminal_everything_marked_is_archived_then_removed_and_the_server_still_verifies() {
    let s = before("init-approve");
    s.daemon();
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    person(&s, &[(REMOVE, "yes")]);
    let (code, all) = s.at_terminal(&["init"], &[]);
    let report = all.split_once("\nmoi init: report\n").map(|(_, report)| report.to_string()).unwrap_or_default();
    golden("cestmoi-report.txt", &report);
    assert_eq!(code, 0, "{all}");
    for gone in [
        "/etc/cron.d/resource-check",
        "/opt/scripts/resource-check.sh",
        "/opt/scripts/disk-audit.sh",
        "/etc/systemd/system/yams.service",
        "/etc/systemd/system/server-backup.timer",
        "/etc/systemd/system/server-backup.service",
        "/usr/local/sbin/host-firewall",
    ] {
        assert!(!s.host.exists(Path::new(gone)), "{gone} is still there");
    }
    for kept in [
        "/etc/systemd/system/traefik-homelab.service",
        "/opt/scripts/traefik-homelab.sh",
        "/var/lib/private-app",
        "/usr/local/bin/ctop",
        "/usr/local/bin/moi",
        "/etc/moi/moi.toml",
    ] {
        assert!(s.host.exists(Path::new(kept)), "{kept} is gone");
    }
    // triggers are stopped before their files go, and systemd is told once at the end
    let ran = s.fixture.commands_run();
    let at = |line: &str| ran.iter().position(|c| c == line).unwrap_or_else(|| panic!("{line} was not run: {ran:?}"));
    let reloaded = ran.iter().rposition(|c| c == "systemctl daemon-reload").unwrap();
    assert!(at("systemctl disable --now server-backup.timer") < reloaded);
    assert!(at("systemctl disable --now server-backup.service") < reloaded, "{ran:?}");
    // one archive, private, with every file that went
    let archive: Vec<String> = s
        .host
        .read_dir(Path::new("/var/lib/moi/archive"))
        .unwrap()
        .into_iter()
        .filter(|name| name.starts_with("removed-"))
        .collect();
    assert_eq!(archive.len(), 1, "{archive:?}");
    let path = Path::new("/var/lib/moi/archive").join(&archive[0]);
    assert_eq!(s.host.metadata(&path).unwrap().mode & 0o777, 0o600);
    let mut names = Vec::new();
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(s.host.open(&path).unwrap()));
    for entry in tar.entries().unwrap() {
        names.push(entry.unwrap().path().unwrap().display().to_string());
    }
    for name in ["etc/cron.d/resource-check", "opt/scripts/backup.sh", "etc/systemd/system/yams.service", "removed.txt"]
    {
        assert!(names.iter().any(|n| n == name), "{name} is not in {names:?}");
    }
    // every removal is in the journal, and the two snapshots around them are the record
    let journal = s.fixture.journal_entries();
    let field = |entry: &Vec<(String, String)>, name: &str| {
        entry.iter().find(|(key, _)| key == name).map(|(_, value)| value.clone()).unwrap_or_default()
    };
    assert!(
        journal.iter().any(|e| field(e, "MOI_JOB") == "init"
            && field(e, "MOI_ITEM") == "/etc/cron.d/resource-check"
            && field(e, "MOI_RESULT") == "removed"),
        "{journal:?}"
    );
    let (_, diff) = s.moi(&["diff"]);
    assert!(diff.contains("cron.d/resource-check"), "{diff}");
    assert!(
        s.fixture.docker_requests().iter().any(|r| r.starts_with("POST /build/prune")),
        "{:?}",
        s.fixture.docker_requests()
    );
    // a second run has nothing left to offer (the fixture's Docker forgets nothing by itself)
    s.fixture.set_docker("/system/df", "{}");
    let (code, again) = s.at_terminal(&["init"], &[]);
    assert_eq!(code, 0, "{again}");
    assert!(again.contains("Nothing on this server is left over from another way of running it."), "{again}");
}
