//! `moi update`: moi itself (ARCHITECTURE.md § Distribution, moi updates itself), against a made-up server
//! whose `moi` is a line of text, a release server in the tests' own network, and a systemd that starts
//! whatever is at `/usr/local/bin/moi`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::io::Write as _;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cestmoi::cli;
use cestmoi::host::{Cmd, CmdOutput, Conn, FixtureHost, Host};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;
use cestmoi::update::{self, Outcome, RUNNING};
use sha2::Digest as _;

const BINARY: &str = "/usr/local/bin/moi";
const DB: &str = "/var/lib/moi/moi.db";

/// What the made-up machine does.
#[derive(Default)]
struct World {
    /// The newest release, where the release server says one.
    newest: Option<String>,
    /// What the daemon of the new release does as it starts.
    sick: Option<&'static str>,
    /// The new release does not take the configuration.
    picky: bool,
    /// What `SHA256SUMS` says instead of the truth.
    wrong_sum: bool,
    /// Jobs of the daemon that run, for so many more questions.
    busy: usize,
    runs: bool,
    /// moi-app is there, and answers this.
    app: Option<&'static str>,
    /// What it answers once the new release runs, and the file it was started from then.
    app_after: Option<(&'static str, &'static str)>,
    did: Vec<String>,
    pushed: Vec<String>,
}

struct Server {
    host: Arc<dyn Host>,
    fixture: Arc<FixtureHost>,
    world: Arc<Mutex<World>>,
}

/// One answer, for whatever was asked.
#[derive(Debug)]
struct Says(std::io::Cursor<Vec<u8>>);

impl std::io::Read for Says {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        self.0.read(buf)
    }
}

impl std::io::Write for Says {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Ok(buf.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl Conn for Says {
    fn set_timeout(&mut self, _: Option<Duration>) -> std::io::Result<()> {
        Ok(())
    }
}

/// The program of a release, as this machine has it.
fn program(version: &str) -> String {
    format!("moi {version}")
}

fn archive(version: &str) -> Vec<u8> {
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    let body = program(version);
    let mut header = tar::Header::new_gnu();
    header.set_size(body.len() as u64);
    header.set_mode(0o755);
    header.set_cksum();
    archive.append_data(&mut header, format!("moi-{version}-x86_64-unknown-linux-musl/moi"), body.as_bytes()).unwrap();
    archive.into_inner().unwrap().finish().unwrap()
}

fn server(test: &str, newest: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    host.write(Path::new(BINARY), program(RUNNING).as_bytes(), 0o755).unwrap();
    StateDir::new("/var/lib/moi").ensure(host.as_ref()).unwrap();
    host.create_dir_all(Path::new("/sys/fs/selinux"), 0o755).unwrap();
    host.write(Path::new("/sys/fs/selinux/enforce"), b"1", 0o644).unwrap();
    let world = Arc::new(Mutex::new(World { newest: Some(newest.to_string()), runs: true, ..World::default() }));
    fixture.set_env("MOI_RELEASES_URL", "https://releases.example.com/moi/releases/");

    let w = Arc::clone(&world);
    fixture.set_http(Arc::new(move |_, raw| {
        let mut w = w.lock().unwrap();
        let line = String::from_utf8_lossy(raw).lines().next().unwrap_or_default().to_string();
        let path = line.split(' ').nth(1).unwrap_or_default().to_string();
        let ok = |body: &[u8]| {
            let mut out = format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\n\r\n", body.len()).into_bytes();
            out.extend(body);
            out
        };
        if let Some(rest) = path.strip_prefix("/api/push/") {
            w.pushed.push(rest.replace("%20", " "));
            return ok(b"{\"ok\":true}");
        }
        if path == "/health" {
            return format!("HTTP/1.1 {}\r\nContent-Length: 0\r\n\r\n", w.app.unwrap_or("404 Not Found")).into_bytes();
        }
        if path == "/moi/releases/latest" {
            return match &w.newest {
                Some(v) => format!("HTTP/1.1 302 Found\r\nLocation: https://releases.example.com/moi/releases/tag/v{v}\r\nContent-Length: 0\r\n\r\n").into_bytes(),
                None => b"HTTP/1.1 503 Busy\r\nContent-Length: 0\r\n\r\n".to_vec(),
            };
        }
        let version = path.split("/download/v").nth(1).and_then(|p| p.split('/').next()).unwrap_or_default();
        if version.is_empty() || version == "9.9.9" {
            return b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\n\r\n".to_vec();
        }
        let file = archive(version);
        if path.ends_with("/SHA256SUMS") {
            let sum: String = sha2::Sha256::digest(&file).iter().map(|b| format!("{b:02x}")).collect();
            let sum = if w.wrong_sum { "0".repeat(64) } else { sum };
            return ok(format!("{sum}  moi-{version}-x86_64-unknown-linux-musl.tar.gz\n").as_bytes());
        }
        ok(&file)
    }));

    let (w, at) = (Arc::clone(&world), Arc::downgrade(&fixture));
    fixture.set_programs(Arc::new(move |cmd: &Cmd| {
        let line = cmd.line();
        let fixture = at.upgrade()?;
        let mut w = w.lock().unwrap();
        let said = |status: i32, out: &str, err: &str| {
            Some(CmdOutput {
                status,
                stdout: out.as_bytes().to_vec(),
                stderr: err.as_bytes().to_vec(),
                timed_out: false,
            })
        };
        if line == "uname -m" {
            return said(0, "x86_64\n", "");
        }
        if line.starts_with("/usr/local/lib/moi/moi-") {
            let program = fixture.read_to_string(Path::new(line.split(' ').next()?)).unwrap_or_default();
            return match line.ends_with("--version") {
                true => said(0, &format!("{program} (FAKE 2027-01-01 x86_64)\n"), ""),
                false if w.picky => said(2, "", "moi.toml: [checks] unknown key\n"),
                false => said(0, "", ""),
            };
        }
        if line.starts_with(BINARY) {
            w.did.push("the new release tells the monitor".into());
            return said(0, "", "");
        }
        match line.as_str() {
            "systemctl stop moi.service" => {
                w.runs = false;
                w.did.push("stop".into());
            }
            "systemctl start moi.service" => {
                let program = fixture.read_to_string(Path::new(BINARY)).unwrap();
                w.did.push(format!("start {program}"));
                if program != self::program(RUNNING) {
                    // a new release gives what moi keeps a new form as it starts
                    let db = StateDir::new("/var/lib/moi").open_db(fixture.as_ref()).unwrap();
                    db.set_setting("made.by", "the new one");
                    db.conn().pragma_update(None, "user_version", 999).unwrap();
                    if let Some((answers, file)) = w.app_after {
                        w.app = Some(answers);
                        fixture.remove_file(Path::new("/proc/77/exe")).unwrap();
                        fixture.symlink(Path::new(file), Path::new("/proc/77/exe")).unwrap();
                    }
                    if w.sick == Some("it ends") {
                        return said(1, "", "Job for moi.service failed.");
                    }
                }
                w.runs = true;
            }
            "systemctl show -p MainPID --value moi-app.service" => return said(0, "77\n", ""),
            // only this makes the app run the program that is there now
            "systemctl try-restart moi-app.service moi-terminal.service" if w.app.is_some() => {
                w.app = Some("200 OK");
                fixture.remove_file(Path::new("/proc/77/exe")).unwrap();
                fixture.symlink(Path::new(BINARY), Path::new("/proc/77/exe")).unwrap();
            }
            _ if line.starts_with("systemctl") => {}
            _ if line.starts_with("journalctl -u moi.service") => return said(0, "cannot read the moon\n", ""),
            _ => return None,
        }
        said(0, "", "")
    }));

    let (w, at) = (Arc::clone(&world), Arc::downgrade(&fixture));
    fixture.set_unix(
        Path::new("/run/moi.sock"),
        Arc::new(move || {
            let mut w = w.lock().unwrap();
            let program = at.upgrade().and_then(|f| f.read_to_string(Path::new(BINARY)).ok()).unwrap_or_default();
            if !w.runs || (w.sick == Some("it is deaf") && program != self::program(RUNNING)) {
                return Err(std::io::ErrorKind::ConnectionRefused.into());
            }
            let running = w.busy > 0;
            w.busy = w.busy.saturating_sub(1);
            let version = program.trim_start_matches("moi ");
            let status = serde_json::json!({ "version": version, "jobs": [{ "name": "backup", "running": running }] });
            Ok(Box::new(Says(std::io::Cursor::new(format!("{status}\n").into_bytes()))) as Box<dyn Conn>)
        }),
    );
    Server { host, fixture, world }
}

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        let code = match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => 0,
            Err(e) => {
                if e.exit_code() != 1 {
                    out.write_all(e.to_string().as_bytes()).unwrap();
                }
                e.exit_code()
            }
        };
        (code, String::from_utf8(out).unwrap())
    }

    fn state(&self) -> StateDir {
        StateDir::new("/var/lib/moi")
    }

    fn db(&self) -> Db {
        self.state().ensure(self.host.as_ref()).unwrap();
        self.state().open_db(self.host.as_ref()).unwrap()
    }

    fn installed(&self) -> String {
        self.host.read_to_string(Path::new(BINARY)).unwrap()
    }

    fn did(&self) -> Vec<String> {
        self.world.lock().unwrap().did.clone()
    }

    fn last(&self) -> update::Report {
        update::last(self.host.as_ref(), &self.state()).unwrap()
    }

    /// Nothing of an update is left lying about.
    fn tidy(&self) {
        assert!(!self.host.exists(Path::new("/var/lib/moi/moi.db.before-update")));
        let left = self.host.read_dir(Path::new("/usr/local/lib/moi")).unwrap_or_default();
        assert!(!left.iter().any(|n| n.starts_with("moi-")), "{left:?}");
    }
}

#[test]
fn what_an_update_left_that_was_cut_off_goes_with_the_next_look() {
    let left = |s: &Server| {
        s.db();
        let at = Path::new("/usr/local/lib/moi/moi-99.1.0");
        s.host.create_dir_all(at, 0o755).unwrap();
        s.host.create_dir_all(Path::new("/usr/local/lib/moi/cloudflared-2026.12.0"), 0o755).unwrap();
        s.host.write(&at.join("moi"), b"fetched", 0o755).unwrap();
        s.host.write(Path::new("/usr/local/lib/moi/cloudflared-2026.12.0/cloudflared"), b"in use", 0o755).unwrap();
        s.host.write(Path::new("/var/lib/moi/moi.db.before-update"), b"as it was", 0o600).unwrap();
    };
    let s = server("update-cut-off", RUNNING);
    left(&s);
    // a look changes nothing
    assert_eq!(s.moi(&["update", "--dry-run"]).0, 0);
    assert!(s.host.exists(Path::new("/var/lib/moi/moi.db.before-update")));
    assert_eq!(s.moi(&["update", "--yes"]).0, 0);
    s.tidy();
    assert!(s.host.exists(Path::new("/usr/local/lib/moi/cloudflared-2026.12.0/cloudflared")));
    // the copy somebody was told of stays
    left(&s);
    let told = r#"{"at": 1, "from": "0.1.0", "to": "99.1.0", "outcome": "put-back", "message": "moi.db as it was is /var/lib/moi/moi.db.before-update", "refused": null}"#;
    s.host.write(Path::new("/var/lib/moi/update.json"), told.as_bytes(), 0o600).unwrap();
    assert_eq!(s.moi(&["update", "--yes"]).0, 0);
    assert!(s.host.exists(Path::new("/var/lib/moi/moi.db.before-update")));
}

#[test]
fn a_new_release_is_checked_tried_and_started() {
    let s = server("update-new", "99.1.0");
    drop(s.db());
    let (code, out) = s.moi(&["update", "--yes"]);
    assert_eq!((code, out.trim()), (0, format!("moi updated from {RUNNING} to 99.1.0.").as_str()));
    assert_eq!(s.installed(), program("99.1.0"));
    // stopped while its database is copied, started once, and told by the one that reads the database now
    assert_eq!(s.did(), ["stop", "start moi 99.1.0", "the new release tells the monitor"]);
    assert_eq!((s.last().outcome, s.last().refused), (Outcome::Updated, None));
    // where it was tried is gone again, and SELinux's policy has no word of it
    assert!(!s.fixture.commands_run().iter().any(|c| c.starts_with("semanage")));
    s.tidy();
}

#[test]
fn a_release_that_is_not_well_goes_back_with_the_database_as_it_was() {
    for sick in ["it ends", "it is deaf"] {
        let s = server(&format!("update-{}", sick.replace(' ', "-")), "99.1.0");
        s.db().set_setting("mine", "kept");
        s.world.lock().unwrap().sick = Some(sick);
        let (code, out) = s.moi(&["update", "--yes"]);
        assert_eq!(code, 1, "{out}");
        assert!(out.starts_with(&format!("moi 99.1.0 was put back, and {RUNNING} runs again: ")), "{out}");
        assert!(out.contains("the last it said is `cannot read the moon`"), "{out}");
        assert_eq!(s.installed(), program(RUNNING));
        assert_eq!(s.did(), ["stop", "start moi 99.1.0", "stop", &format!("start moi {RUNNING}")]);
        // the new one had given the database a form this one refuses
        let db = s.db();
        assert_eq!((db.setting("mine").as_deref(), db.setting("made.by")), (Some("kept"), None));
        s.tidy();
        // said where the user looks, until a later one is in
        let (what, command) = update::waiting(s.host.as_ref(), &s.state()).unwrap();
        assert_eq!(what, format!("moi 99.1.0 was put back and {RUNNING} runs: try it again with"));
        assert_eq!(command, "moi update");
        // the nights leave that release alone, and take the next one
        s.fixture.set_env("MOI_UPDATE_WAIT", "1");
        let before = s.did().len();
        let (code, out) = s.moi(&["update", "--yes"]);
        assert!(code == 0 && out.contains("the nights leave it alone"), "{out}");
        assert_eq!(s.did().len(), before);
        let mut w = s.world.lock().unwrap();
        (w.sick, w.newest) = (None, Some("99.1.1".into()));
        drop(w);
        assert_eq!(s.moi(&["update", "--yes"]).0, 0);
        assert_eq!(s.installed(), program("99.1.1"));
        assert!(update::waiting(s.host.as_ref(), &s.state()).is_none());
    }
}

#[test]
fn the_app_and_the_connector_are_part_of_it() {
    for (before, answers, file, well) in [
        ("200 OK", "200 OK", "/usr/local/bin/moi", true),
        ("200 OK", "500 Broken", "/usr/local/bin/moi", false),
        // it answers, and is still the one that was started before
        ("200 OK", "200 OK", "/usr/local/bin/moi (deleted)", false),
        // what was not well before is not the new release's fault
        ("500 Broken", "500 Broken", "/usr/local/bin/moi", true),
    ] {
        let s = server(&format!("update-app-{}-{}-{}", &before[..3], &answers[..3], file.len()), "99.1.0");
        let config = Path::new("/etc/moi/moi.toml");
        let text = s.host.read_to_string(config).unwrap();
        s.host.write(config, format!("{text}\n[app]\nenabled = true\n").as_bytes(), 0o644).unwrap();
        s.host.create_dir_all(Path::new("/proc/77"), 0o755).unwrap();
        s.host.symlink(Path::new(BINARY), Path::new("/proc/77/exe")).unwrap();
        let mut w = s.world.lock().unwrap();
        (w.app, w.app_after) = (Some(before), Some((answers, file)));
        drop(w);
        let (code, out) = s.moi(&["update", "--yes"]);
        assert_eq!(code == 0, well, "{before} {answers} {file}: {out}");
        if !well {
            assert!(out.contains("the app does not answer within 90 seconds"), "{out}");
            assert_eq!(s.last().outcome, Outcome::PutBack);
            assert_eq!(s.installed(), program(RUNNING));
        }
    }
}

#[test]
fn what_is_not_right_before_the_swap_changes_nothing() {
    type Break = fn(&mut World);
    let cases: [(&str, Break, &str); 3] = [
        ("sum", |w| w.wrong_sum = true, "is not the one moi knows"),
        (
            "config",
            |w| w.picky = true,
            "moi 99.1.0 does not take this server's configuration: moi.toml: [checks] unknown key",
        ),
        ("silent", |w| w.newest = None, "could not be found out"),
    ];
    for (name, breaks, says) in cases {
        let s = server(&format!("update-not-{name}"), "99.1.0");
        breaks(&mut s.world.lock().unwrap());
        let (code, out) = s.moi(&["update", "--yes"]);
        assert_eq!(code, 2, "{out}");
        assert!(out.contains(says) && out.contains("Nothing was changed"), "{out}");
        assert_eq!((s.installed(), s.did().len()), (program(RUNNING), 0));
        s.tidy();
    }
    let s = server("update-no-such", "99.1.0");
    let (code, out) = s.moi(&["update", "--yes", "--release", "9.9.9"]);
    assert!(code == 2 && out.contains("there is no release 9.9.9 of moi"), "{out}");
    let (code, out) = s.moi(&["update", "--yes", "--release", "../../etc"]);
    assert!(code == 2 && out.contains("is not a release of moi, such as 2.1.0"), "{out}");
}

#[test]
fn it_asks_first_and_a_dry_run_only_says() {
    let s = server("update-asks", "99.1.0");
    let (code, out) = s.moi(&["update", "--dry-run"]);
    assert_eq!(code, 0);
    assert!(out.starts_with(&format!("moi {RUNNING} would be updated to 99.1.0")), "{out}");
    // nobody there to ask
    let (code, out) = s.moi(&["update"]);
    assert!(code == 2 && out.contains("`moi update --yes`"), "{out}");
    s.fixture.answer("n");
    let (code, out) = s.moi(&["update"]);
    assert!(code == 0 && out.contains("nothing was changed"), "{out}");
    assert!(s.did().is_empty() && update::last(s.host.as_ref(), &s.state()).is_none());
    s.fixture.answer("y");
    assert_eq!(s.moi(&["update"]).0, 0);
    assert_eq!(s.installed(), program("99.1.0"));
    // an older one only when it is named
    let s = server("update-older", "0.1.0");
    let (code, out) = s.moi(&["update", "--yes"]);
    assert_eq!((code, out.trim()), (0, format!("moi {RUNNING} is the newest release.").as_str()));
    let (code, _) = s.moi(&["update", "--yes", "--release", "v0.1.0"]);
    assert_eq!((code, s.installed()), (0, program("0.1.0")));
}

#[test]
fn a_night_waits_for_a_backup_and_a_person_is_told_of_it() {
    let s = server("update-busy", "99.1.0");
    s.world.lock().unwrap().busy = 5;
    let (code, out) = s.moi(&["update", "--yes"]);
    assert!(code == 2 && out.contains("not now: the daemon's job backup runs"), "{out}");
    assert!(s.did().is_empty());
    s.fixture.set_env("MOI_UPDATE_WAIT", "1");
    let began = s.host.monotonic();
    assert_eq!(s.moi(&["update", "--yes"]).0, 0);
    assert_eq!(s.installed(), program("99.1.0"));
    assert!(s.host.monotonic().saturating_sub(began) >= Duration::from_secs(4 * 60));
    // it gives up before the next night, and says that it waits
    let s = server("update-busy-for-long", "99.1.0");
    s.world.lock().unwrap().busy = usize::MAX;
    s.fixture.set_env("MOI_UPDATE_WAIT", "1");
    let (code, out) = s.moi(&["update", "--yes"]);
    assert!(code == 0 && out.starts_with("moi 99.1.0 waits until nothing of moi's is at work"), "{out}");
    assert_eq!(s.installed(), program(RUNNING));
    s.tidy();
}

#[test]
fn the_nights_are_there_from_the_start_and_go_with_one_command() {
    let s = server("update-nights", "99.1.0");
    let config = || {
        let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
        cestmoi::config::load(s.host.as_ref(), &paths).unwrap().config
    };
    update::keep(s.host.as_ref(), &config(), "moi keeps itself up to date").unwrap();
    let service = s.host.read_to_string(Path::new(update::SERVICE_FILE)).unwrap();
    assert!(
        service.contains("Environment=MOI_UPDATE_WAIT=1\nExecStart=/usr/local/bin/moi update --yes\n"),
        "{service}"
    );
    let timer = s.host.read_to_string(Path::new(update::TIMER_FILE)).unwrap();
    assert!(timer.contains("OnCalendar=*-*-* 04:00:00\nRandomizedDelaySec=1h\nPersistent=true\n"), "{timer}");
    let ran = |line: &str| s.fixture.commands_run().iter().filter(|c| *c == line).count();
    assert_eq!(ran("systemctl enable --now moi-update.timer"), 1);
    // there already: nothing to do
    update::keep(s.host.as_ref(), &config(), "moi keeps itself up to date").unwrap();
    assert_eq!(ran("systemctl enable --now moi-update.timer"), 1);
    assert!(update::nightly(s.host.as_ref(), &config()));

    let (code, out) = s.moi(&["update", "--auto", "off"]);
    assert!(code == 0 && out.contains("moi is updated only when you ask: `moi update`."), "{out}");
    assert!(out.split_whitespace().collect::<Vec<_>>().join(" ").contains("undo: `moi update --auto on`"), "{out}");
    assert!(!config().updates.moi && !s.host.exists(Path::new(update::TIMER_FILE)));
    assert_eq!(ran("systemctl disable --now moi-update.timer"), 1);
    // the daemon leaves it off
    update::keep(s.host.as_ref(), &config(), "moi keeps itself up to date").unwrap();
    assert!(!s.host.exists(Path::new(update::TIMER_FILE)));
    assert!(s.moi(&["update", "--auto", "off"]).1.contains("already: nothing was changed"));
    assert_eq!(s.moi(&["update", "--auto", "on"]).0, 0);
    assert!(config().updates.moi && s.host.exists(Path::new(update::TIMER_FILE)));
}

#[test]
fn a_package_is_the_package_managers() {
    let s = server("update-package", "99.1.0");
    s.host.remove_file(Path::new(BINARY)).unwrap();
    s.host.write(Path::new("/usr/bin/moi"), b"moi", 0o755).unwrap();
    let (code, out) = s.moi(&["update", "--yes"]);
    assert!(code == 2 && out.contains("moi came as a package here"), "{out}");
    let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
    let config = cestmoi::config::load(s.host.as_ref(), &paths).unwrap().config;
    update::keep(s.host.as_ref(), &config, "moi keeps itself up to date").unwrap();
    assert!(!s.host.exists(Path::new(update::TIMER_FILE)));
    assert!(s.host.exists(Path::new(DB)) || s.did().is_empty());
}

#[test]
fn the_monitor_hears_what_each_night_came_to() {
    let s = server("update-monitor", "99.1.0");
    s.db()
        .conn()
        .execute(
            "INSERT INTO monitor_bindings (owner, push_token, updated_at) VALUES (?1, 'FAKEupdate', 0)",
            [update::MONITOR],
        )
        .unwrap();
    s.fixture.set_env("MOI_UPDATE_WAIT", "1");
    s.world.lock().unwrap().sick = Some("it ends");
    assert_eq!(s.moi(&["update", "--yes"]).0, 1);
    assert_eq!(s.moi(&["update", "--yes"]).0, 0);
    s.world.lock().unwrap().newest = None;
    assert_eq!(s.moi(&["update", "--yes"]).0, 2);
    let pushed = s.world.lock().unwrap().pushed.clone();
    assert_eq!(pushed.len(), 3, "{pushed:?}");
    assert!(pushed[0].starts_with("FAKEupdate?status=down&msg=moi 99.1.0 was put back"), "{pushed:?}");
    // told once; and a GitHub that does not answer is nothing the user can do something about
    assert!(pushed[1].starts_with("FAKEupdate?status=up&"), "{pushed:?}");
    assert!(pushed[2].starts_with("FAKEupdate?status=up&"), "{pushed:?}");
}
