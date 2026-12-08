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

// ------------------------------------------------------------------------------------ who owns what

/// cestmoi with moi set up on it (the fixture's own configuration).
fn set_up(test: &str) -> Server {
    server("cestmoi", test, &[])
}

fn foreign(s: &Server) -> Vec<init::inventory::Foreign> {
    let config = s.config();
    let state = cestmoi::state::StateDir::new(config.state.dir.clone());
    init::inventory::inventory(&s.host, &config, &state)
}

fn keys(items: &[init::inventory::Foreign]) -> Vec<&str> {
    items.iter().map(|item| item.key.as_str()).collect()
}

#[test]
fn a_swarm_service_scaled_to_zero_keeps_its_image_network_and_volume() {
    let s = set_up("init-scaled-to-zero");
    // an app that was built on this server and is switched off for now: no task, no container, and
    // an image no registry has
    let read = |file: &str| -> serde_json::Value {
        serde_json::from_slice(&std::fs::read(common::fixture_dir("cestmoi").join("docker").join(file)).unwrap())
            .unwrap()
    };
    let mut services = read("services.json");
    services.as_array_mut().unwrap().push(serde_json::json!({
        "ID": "FAKEservice0000000000000a",
        "Spec": {
            "Name": "paused-app",
            "Labels": {},
            "TaskTemplate": {
                "ContainerSpec": {
                    "Image": "paused-app:local",
                    "Mounts": [{ "Type": "volume", "Source": "paused-app-data", "Target": "/data" }]
                },
                "Networks": [{ "Target": "FAKEnetwork00000000000000000000000000000000000000000000000000000a" }]
            },
            "Mode": { "Replicated": { "Replicas": 0 } }
        }
    }));
    let mut images = read("images/json.json");
    images.as_array_mut().unwrap().extend([
        serde_json::json!({ "Id": "sha256:FAKEimage0a", "RepoTags": ["paused-app:local"], "RepoDigests": [], "Size": 250_000_000, "Containers": 0 }),
        serde_json::json!({ "Id": "sha256:FAKEimage0b", "RepoTags": ["forgotten:1"], "RepoDigests": [], "Size": 90_000_000, "Containers": 0 }),
    ]);
    let mut networks = read("networks.json");
    networks.as_array_mut().unwrap().extend([
        serde_json::json!({ "Name": "paused-app-net", "Id": "FAKEnetwork00000000000000000000000000000000000000000000000000000a", "Scope": "swarm", "Driver": "overlay", "Containers": {} }),
        serde_json::json!({ "Name": "forgotten-net", "Id": "FAKEnetwork00000000000000000000000000000000000000000000000000000b", "Scope": "local", "Driver": "bridge", "Containers": {} }),
    ]);
    let mut volumes = read("volumes.json");
    volumes["Volumes"].as_array_mut().unwrap().extend([
        serde_json::json!({ "Name": "paused-app-data", "Driver": "local", "Mountpoint": "/var/lib/docker/volumes/paused-app-data/_data" }),
        serde_json::json!({ "Name": "forgotten-data", "Driver": "local", "Mountpoint": "/var/lib/docker/volumes/forgotten-data/_data" }),
    ]);
    s.fixture.set_docker("/services", &services.to_string());
    s.fixture.set_docker("/images/json", &images.to_string());
    s.fixture.set_docker("/networks", &networks.to_string());
    s.fixture.set_docker("/volumes", &volumes.to_string());

    let items = foreign(&s);
    let keys = keys(&items);
    for workload in ["image:paused-app:local", "network:paused-app-net", "volume:paused-app-data"] {
        assert!(!keys.contains(&workload), "{workload} belongs to a service, whatever its replicas: {keys:?}");
    }
    // the same things with nothing behind them are what the list is for
    for unused in ["image:forgotten:1", "network:forgotten-net", "volume:forgotten-data"] {
        assert!(keys.contains(&unused), "{unused} is not offered: {keys:?}");
    }
    let volume = items.iter().find(|item| item.key == "volume:forgotten-data").unwrap();
    assert!(volume.group.data() && !volume.group.remove_by_default(), "a volume is data");
}

#[test]
fn what_is_moi_s_the_system_s_a_workload_s_or_kept_is_never_listed() {
    let s = set_up("init-ownership");
    // a package's files, by dpkg's own list
    s.host.create_dir_all(Path::new("/var/lib/dpkg/info"), 0o755).unwrap();
    s.host
        .write(
            Path::new("/var/lib/dpkg/info/ctop.list"),
            b"/usr/local/bin/yt-dlp\n/etc/cron.d/storage-check\n/etc/systemd/system/yams.service\n/var/lib/private-app\n",
            0o644,
        )
        .unwrap();
    // what moi and devbox installed
    s.host.write(Path::new(init::UNIT_PATH), init::unit_text("/usr/local/bin/moi").as_bytes(), 0o644).unwrap();
    s.host
        .write(
            Path::new("/etc/systemd/system/devbox-gateway.service"),
            b"[Service]\nExecStart=/usr/local/bin/devbox-gateway\n",
            0o644,
        )
        .unwrap();
    s.host
        .write(
            Path::new("/etc/systemd/system/cloudflared.service"),
            b"[Service]\nExecStart=/usr/bin/cloudflared tunnel run\n",
            0o644,
        )
        .unwrap();
    // what the owner kept earlier
    let path = Path::new("/etc/moi/moi.toml");
    let text = s.host.read_to_string(path).unwrap();
    let text = text
        .replace("[server]\n", "[server]\nkeep = [\"/opt/scripts/disk-audit.sh\", \"/etc/cron.d/service-check\"]\n");
    s.host.write(path, text.as_bytes(), 0o644).unwrap();

    let items = foreign(&s);
    let keys = keys(&items);
    for never in [
        // moi's, devbox's and the connector's
        "/etc/systemd/system/moi.service",
        "/usr/local/bin/moi",
        "/etc/systemd/system/devbox-gateway.service",
        "/etc/systemd/system/cloudflared.service",
        // a package's
        "/usr/local/bin/yt-dlp",
        "/etc/cron.d/storage-check",
        "/etc/systemd/system/yams.service",
        "/var/lib/private-app",
        // kept
        "/opt/scripts/disk-audit.sh",
        "/etc/cron.d/service-check",
        // a tool somebody installed is not a script
        "/usr/local/bin/ctop",
    ] {
        assert!(!keys.contains(&never), "{never} is listed: {keys:?}");
    }
    // nothing of the system's, of Docker's or of a compose project's
    for item in &items {
        for prefix in [
            "/home",
            "/etc/ssh",
            "/etc/netplan",
            "/etc/fstab",
            "/var/lib/docker",
            "/var/lib/incus",
            "/opt/services",
            "/opt/yams",
            "/mnt",
            "/etc/moi",
            "/var/lib/moi",
        ] {
            assert!(!item.key.starts_with(prefix), "{} is the system's or a workload's", item.key);
        }
        assert!(!item.key.starts_with("container:") || !item.starts.contains("running"), "{item:?}");
    }
    // and what is left is still foreign
    for listed in ["/etc/cron.d/resource-check", "/opt/scripts/offsite-backup.sh", "/var/lib/AdGuardHome-legacy"] {
        assert!(keys.contains(&listed), "{listed} is not listed: {keys:?}");
    }
    // the audit reads the same list
    let (_, audit) = s.moi(&["audit"]);
    assert!(audit.contains("/etc/cron.d/resource-check") && !audit.contains("/etc/cron.d/service-check"), "{audit}");
}

// ------------------------------------------------------------------------------------- approving

#[test]
fn a_number_keeps_one_item_and_the_rest_of_its_group_goes() {
    let s = before("init-partial");
    s.daemon();
    // in the scripts group: look at item 3, then keep it
    let scripts = "\nscripts (5)\n";
    let seen = Arc::new(Mutex::new(0));
    let count = seen.clone();
    s.fixture.answer_with(Arc::new(move |question| {
        if question.starts_with(scripts) {
            let mut times = count.lock().unwrap();
            *times += 1;
            return Some(["v 3", "3", ""][(*times - 1).min(2)].to_string());
        }
        Some(if question.contains(REMOVE) { "yes".to_string() } else { String::new() })
    }));
    let (code, all) = s.at_terminal(&["init"], &[]);
    assert_eq!(code, 0, "{all}");
    assert!(
        all.contains("  ---- /opt/scripts/disk-audit.sh\n  #!/usr/bin/env bash\n"),
        "the item's contents are shown: {all}"
    );
    assert!(all.contains("   3. [ ] /opt/scripts/disk-audit.sh"), "{all}");
    assert!(
        s.host.exists(Path::new("/opt/scripts/disk-audit.sh"))
            && !s.host.exists(Path::new("/opt/scripts/offsite-backup.sh"))
    );
    assert!(s.config().server.keep.contains(&"/opt/scripts/disk-audit.sh".to_string()));
}

#[test]
fn without_a_terminal_nothing_is_removed_and_the_list_is_printed() {
    let s = before("init-no-terminal");
    s.daemon();
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    // set up all the same, with what moi proposes
    assert!(s.host.exists(Path::new("/etc/moi/moi.toml")) && s.host.exists(Path::new("/var/lib/moi/state/snapshot")));
    assert!(
        out.contains("Nobody is at a terminal to approve, so nothing is removed. This is what `moi init` offers:\ncron jobs (4): removed unless you say otherwise\n"),
        "{out}"
    );
    assert!(s.host.exists(Path::new("/etc/cron.d/resource-check")) && s.config().server.keep.is_empty());
    assert!(!s.host.read_dir(Path::new("/var/lib/moi/archive")).unwrap().iter().any(|f| f.starts_with("removed-")));
}

#[test]
fn yes_answers_the_setup_questions_and_never_approves_a_removal() {
    let s = before("init-yes");
    s.daemon();
    // whoever is there says yes to everything they are asked: the removals are still theirs to approve
    let (code, all) = s.at_terminal(&["init", "--yes"], &[]);
    assert_eq!(code, 0, "{all}");
    assert!(!all.contains("Step 1 of 8") && all.contains("wrote /etc/moi/moi.toml"), "no setup question is put: {all}");
    assert!(all.contains("Nobody is at a terminal to approve, so nothing is removed."), "{all}");
    assert!(s.host.exists(Path::new("/etc/cron.d/resource-check")));

    // with someone there, --yes still leaves every removal to them
    let s = before("init-yes-person");
    s.daemon();
    person(&s, &[]);
    let (_, all) = s.at_terminal(&["init", "--yes"], &[]);
    assert!(
        all.contains("\ncron jobs (4)\n") && all.contains("Remove them? Type yes: ⏎\nnothing was removed\n"),
        "{all}"
    );
    assert!(s.host.exists(Path::new("/etc/cron.d/resource-check")));
}

#[test]
fn a_tool_of_moi_s_that_does_not_work_blocks_every_removal_and_the_next_run_goes_on() {
    let s = before("init-blocked");
    // the daemon does not answer
    person(&s, &[(REMOVE, "yes")]);
    let (code, all) = s.at_terminal(&["init"], &[]);
    assert_eq!(code, 1, "{all}");
    assert!(
        all.contains("\nNothing is removed, because not all of moi works yet:\n  the daemon does not answer (`systemctl status moi` says why)\n"),
        "{all}"
    );
    assert!(!all.contains(REMOVE) && s.host.exists(Path::new("/etc/cron.d/resource-check")));
    // the same command again, once it works: nothing is asked twice, and the removal is offered
    s.daemon();
    let (code, all) = s.at_terminal(&["init"], &[]);
    assert_eq!(code, 0, "{all}");
    assert!(!all.contains("Step 1 of 8") && all.contains("This is how moi runs this server:"), "{all}");
    assert!(
        all.contains("Remove them? Type yes: yes⏎") && !s.host.exists(Path::new("/etc/cron.d/resource-check")),
        "{all}"
    );
}

#[test]
fn without_a_backup_nothing_that_holds_data_is_offered() {
    let s = before("init-no-backup");
    s.daemon();
    person(&s, &[("Where should the archives be kept?", "off"), ("\ndirectories (", "all"), (REMOVE, "yes")]);
    let (code, all) = s.at_terminal(&["init"], &[]);
    assert_eq!(code, 0, "{all}");
    assert!(
        all.contains("\nThere is no backup, so there is no copy of anything on this server. moi offers only what holds no data.\n"),
        "{all}"
    );
    assert!(
        all.contains(
            "directories (2): not offered. There is no backup, so there would be no copy of what they hold.\n"
        ),
        "{all}"
    );
    assert!(
        s.host.exists(Path::new("/var/lib/private-app")) && !s.host.exists(Path::new("/etc/cron.d/resource-check"))
    );
    assert!(
        all.contains("  no backups: there is no copy of anything on this server\n"),
        "the report says what is off: {all}"
    );
    assert!(!s.config().backup.enabled);
}

#[test]
fn data_goes_only_for_someone_who_types_its_group_s_name() {
    let s = before("init-data");
    s.daemon();
    // marked, but the name is not typed: kept for now, and asked about again
    s.fixture.answer_with(Arc::new(|question| {
        Some(
            if question.starts_with("\ndirectories (2)\n") && question.contains("1. [ ]") {
                "all"
            } else if question.contains("Type the group's name (directories)") || question.contains(REMOVE) {
                "yes"
            } else {
                ""
            }
            .to_string(),
        )
    }));
    let (_, all) = s.at_terminal(&["init"], &[]);
    assert!(all.contains("  kept for now: directories is asked about again next time\n"), "{all}");
    assert!(s.host.exists(Path::new("/var/lib/private-app/app.conf")));
    assert!(!s.config().server.keep.iter().any(|k| k.starts_with("/var/lib/")));

    // typed: gone, and no copy in the archive
    s.fixture.answer_with(Arc::new(|question| {
        Some(
            if question.starts_with("\ndirectories (2)\n") && question.contains("1. [ ]") {
                "all"
            } else if question.contains("Type the group's name (directories)") {
                "directories"
            } else if question.contains(REMOVE) {
                "yes"
            } else {
                ""
            }
            .to_string(),
        )
    }));
    let (code, all) = s.at_terminal(&["init"], &[]);
    assert_eq!(code, 0, "{all}");
    assert!(
        !s.host.exists(Path::new("/var/lib/private-app")) && !s.host.exists(Path::new("/var/lib/AdGuardHome-legacy")),
        "{all}"
    );
}

#[test]
fn when_the_archive_cannot_be_written_nothing_is_deleted() {
    let s = set_up("init-no-archive");
    let config = s.config();
    let state = cestmoi::state::StateDir::new(config.state.dir.clone());
    // something that is not a directory where the archive belongs
    s.host.create_dir_all(Path::new("/var/lib/moi"), 0o700).unwrap();
    s.host.write(Path::new("/var/lib/moi/archive"), b"in the way\n", 0o600).unwrap();
    let items = foreign(&s);
    let log = cestmoi::log::Logger::new(s.host.clone(), "moi");
    let paths = Paths::new("/etc/moi/moi.toml".into(), None);
    let failed = init::remove::execute(&s.host, &config, &paths, &state, &items, &log).unwrap_err();
    assert!(failed.starts_with("cannot create the directory of /var/lib/moi/archive/removed-"), "{failed}");
    for item in &items {
        for file in item.files() {
            assert!(s.host.exists(Path::new(file)), "{file} was deleted without a copy");
        }
    }
    assert!(!s.fixture.commands_run().iter().any(|c| c.starts_with("systemctl disable")));
    assert!(s.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
}

// ------------------------------------------------------------------------- a file that does not load

#[test]
fn a_0_3_10_server_is_upgraded_by_running_init() {
    let s = set_up("init-upgrade");
    s.daemon();
    let now = s.config();
    let old = std::fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/configs/cestmoi-0.3.10.toml"),
    )
    .unwrap();
    s.host.write(Path::new("/etc/moi/moi.toml"), old.as_bytes(), 0o644).unwrap();
    // every other command says what to run
    let (code, said) = s.moi(&["check"]);
    assert_eq!(code, 2, "{said}");
    assert!(said.contains("migrate: unknown key"), "{said}");

    person(&s, &[]);
    let (code, all) = s.at_terminal(&["init"], &[]);
    // the repair, and the first screen after it: the run goes on as any later run does (the fixture
    // has no network, so its Kuma and off-site repository are out of reach, which that run reports)
    let repair = all.split_once("  Type a section's number").map(|(start, _)| start.to_string()).unwrap_or_default();
    golden("upgrade-0.3.10.txt", &repair);
    assert_eq!(code, 1, "{all}");
    assert!(all.contains("\nNothing is removed, because not all of moi works yet:\n"), "{all}");
    // the file as it was is in the archive, and everything that still exists survived
    let archived: Vec<String> = s
        .host
        .read_dir(Path::new("/var/lib/moi/archive"))
        .unwrap()
        .into_iter()
        .filter(|f| f.starts_with("moi.toml-"))
        .collect();
    assert!(!archived.is_empty());
    assert_eq!(s.host.read_to_string(&Path::new("/var/lib/moi/archive").join(&archived[0])).unwrap(), old);
    let mut after = s.config();
    after.server.keep.clear();
    assert_eq!(after.checks, now.checks);
    assert_eq!(after.heal, now.heal);
    assert_eq!(after.backup, now.backup);
    assert_eq!(after.firewall, now.firewall);
    assert_eq!(after.monitors, now.monitors);
    assert_eq!(after.boot, now.boot);
    assert_eq!(after, now, "the whole configuration");
}

#[test]
fn a_file_that_does_not_load_is_put_right_by_answering() {
    let s = set_up("init-repair");
    s.daemon();
    let path = Path::new("/etc/moi/moi.toml");
    let good = s.host.read_to_string(path).unwrap();
    let broken = good
        .replace("[server]\nname = \"cestmoi\"", "[server]\nnmae = \"cestmoi\"\ncolour = \"blue\"")
        .replace("cpu_limit = 90", "cpu_limit = \"high\"")
        .replace("password = \"secret:kuma_password\"", "password = \"secret:kuma_pass\"");
    assert_ne!(broken, good);
    s.host.write(path, broken.as_bytes(), 0o644).unwrap();
    // the limit: a word is refused with the reason, a number is taken; the secret is typed; then
    // the result is refused once, and nothing is written
    person(&s, &[("Write /etc/moi/moi.toml with these", "n")]);
    let (code, all) = s.at_terminal(&["init"], &["high", "85", "FAKE-kuma_password-value"]);
    golden("repair.txt", &all);
    assert_eq!(code, 2, "{all}");
    assert_eq!(s.host.read_to_string(path).unwrap(), broken, "refused: the file is as it was");

    // accepted
    person(&s, &[]);
    let (_, all) = s.at_terminal(&["init"], &["85"]);
    assert!(all.contains("wrote /etc/moi/moi.toml\n"), "{all}");
    let config = s.config();
    assert_eq!((config.server.name.as_str(), config.checks.resources.cpu_limit), ("cestmoi", 85));
    assert!(!s.host.read_to_string(path).unwrap().contains("colour"));

    // not TOML at all: started again from the server, the file kept
    s.host.write(path, b"[server\nname = cestmoi\n", 0o644).unwrap();
    let (_, all) = s.at_terminal(&["init"], &["y"]);
    assert!(
        all.contains("it is not TOML (") && all.contains("Start again from what is on this server? [y/N] y⏎"),
        "{all}"
    );
    assert_eq!(s.config().server.name, "cestmoi");
    let kept = s.host.read_dir(Path::new("/var/lib/moi/archive")).unwrap();
    assert!(kept.iter().filter(|f| f.starts_with("moi.toml-")).count() >= 1, "{kept:?}");
}

// --------------------------------------------------------------------------------- the walkthrough

/// A server that was just installed: the `minimal` fixture with a disk, a network, sshd, an empty
/// firewall, and one program somebody left listening.
fn empty(test: &str) -> Server {
    let s = server("minimal", test, &["/etc/moi"]);
    std::fs::write(
        common::scratch_path(&format!("{test}-case")).join("statvfs"),
        "/ 60000000 42330000 39330000 15000000 14250000\n",
    )
    .unwrap();
    let s = Server { fixture: reopen(&s, "minimal", test), host: s.host };
    let s = Server { host: s.fixture.clone(), fixture: s.fixture };
    s.host.create_dir_all(Path::new("/proc/self"), 0o755).unwrap();
    s.host
        .write(Path::new("/proc/self/mountinfo"), b"29 1 8:2 / / rw,relatime shared:1 - ext4 /dev/sda2 rw\n", 0o444)
        .unwrap();
    s.host.create_dir_all(Path::new("/usr/local/bin"), 0o755).unwrap();
    s.host.write(Path::new("/usr/local/bin/moi"), b"#!moi\n", 0o755).unwrap();
    let empty = "*filter\n:INPUT ACCEPT [0:0]\n:FORWARD ACCEPT [0:0]\n:OUTPUT ACCEPT [0:0]\nCOMMIT\n";
    for (command, out) in [
        ("iptables-save", empty),
        ("ip6tables-save", empty),
        ("iptables -S INPUT", "-P INPUT ACCEPT\n"),
        ("ip6tables -S INPUT", "-P INPUT ACCEPT\n"),
        ("iptables-restore --noflush", ""),
        ("ip6tables-restore --noflush", ""),
        ("sshd -T", "port 22\npasswordauthentication no\n"),
        ("ip -br addr", "lo UNKNOWN 127.0.0.1/8 ::1/128\neth0 UP 192.168.1.20/24 fe80::1/64\n"),
        (
            "ss -tulpnH",
            "tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=700,fd=3))\ntcp LISTEN 0 128 0.0.0.0:8000 0.0.0.0:* users:((\"python3\",pid=911,fd=4))\ntcp LISTEN 0 128 127.0.0.1:631 0.0.0.0:* users:((\"cupsd\",pid=800,fd=7))\n",
        ),
        ("systemctl daemon-reload", ""),
        ("systemctl enable --now moi.service", ""),
        ("systemctl restart moi.service", ""),
    ] {
        s.fixture.add_command(command, 0, out);
    }
    s
}

/// The same fixture and overlay again, after the case directory gained a file.
fn reopen(_: &Server, fixture: &str, test: &str) -> Arc<FixtureHost> {
    Arc::new(
        FixtureHost::open(&common::fixture_dir(fixture))
            .unwrap()
            .with_case(&common::scratch_path(&format!("{test}-case")))
            .unwrap()
            .with_overlay(&common::scratch_path(test))
            .unwrap(),
    )
}

#[test]
fn a_first_run_on_a_fresh_server_by_someone_who_presses_enter_at_everything() {
    let s = empty("init-fresh");
    s.daemon();
    person(&s, &[]);
    let (code, all) = s.at_terminal(&["init"], &[]);
    golden("fresh-enter.txt", &all);
    assert_eq!(code, 0, "{all}");
    golden("fresh-moi.toml", &s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap());
    assert!(all.contains("Nothing on this server is left over from another way of running it."), "{all}");
}

#[test]
fn back_returns_to_the_question_before_and_keeps_what_was_answered() {
    let s = before("init-back");
    person(&s, &[]);
    // step 1 Enter (and the app that does not answer), step 2 Enter, step 3: back, back; then on
    let (code, all) = s.at_terminal(&["init", "--dry-run"], &["", "", "back", "back"]);
    assert_eq!(code, 0, "{all}");
    let walk = all.split_once("\nThis is what moi will set up:").map(|(walk, _)| walk.to_string()).unwrap_or_default();
    golden("cestmoi-back.txt", &walk);
    let steps: Vec<&str> = walk.lines().filter(|line| line.starts_with("Step ")).collect();
    assert_eq!(
        steps[..6],
        [
            "Step 1 of 8: Apps to check",
            "Step 2 of 8: Heal rules",
            "Step 3 of 8: Firewall",
            "Step 2 of 8: Heal rules",
            "Step 1 of 8: Apps to check",
            "Step 2 of 8: Heal rules"
        ]
    );
    assert!(
        !walk.lines().take(12).any(|line| line.contains("\"back\" returns")),
        "the first question has none before it"
    );
}

#[test]
fn a_later_run_shows_each_section_in_one_line_and_changes_the_one_that_is_picked() {
    let s = before("init-later");
    s.daemon();
    person(&s, &[]);
    assert_eq!(s.at_terminal(&["init"], &[]).0, 0);
    let first = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    s.fixture.advance(Duration::from_secs(3600));

    // section 4, Backup: the directory stays, the time changes; everything else is Enter
    let (code, all) = s.at_terminal(&["init"], &["4", "", "04:15"]);
    let walk = all.split_once("\nmoi init: report\n").map(|(walk, _)| walk.to_string()).unwrap_or_default();
    golden("cestmoi-later.txt", &walk);
    assert_eq!(code, 0, "{all}");
    assert_eq!(s.config().backup.schedule, "04:15");
    let now = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert_eq!(now.replace("schedule = \"04:15\"\n", ""), first, "nothing else changed");
    // the file as it was is kept
    let kept: Vec<String> = s
        .host
        .read_dir(Path::new("/var/lib/moi/archive"))
        .unwrap()
        .into_iter()
        .filter(|f| f.starts_with("moi.toml-"))
        .collect();
    assert!(
        kept.iter().any(|f| s.host.read_to_string(&Path::new("/var/lib/moi/archive").join(f)).unwrap() == first),
        "{kept:?}"
    );

    // a run where nothing is changed writes nothing and asks for no confirmation
    let (_, all) = s.at_terminal(&["init"], &[]);
    assert!(!all.contains("Set this up now?") && !all.contains("wrote /etc/moi/moi.toml"), "{all}");
}

#[test]
fn an_answer_that_does_not_work_is_refused_with_the_reason_and_asked_again() {
    let s = before("init-refused");
    s.daemon();
    person(&s, &[]);
    assert_eq!(s.at_terminal(&["init"], &[]).0, 0);
    // section 3, the firewall: closing SSH is refused, so is a port that is none; 8080 for the LAN is taken
    let typed = ["3", "close 22", "open 99999", "open 8080 from 192.168.1.0/24", "", ""];
    let (code, all) = s.at_terminal(&["init"], &typed);
    let walk = all.split_once("\nSet this up now?").map(|(walk, _)| walk.to_string()).unwrap_or_default();
    golden("cestmoi-refused.txt", &walk);
    assert_eq!(code, 0, "{all}");
    assert!(
        all.contains("  That did not work: 22 is the port SSH listens on: closing it would lock you out\n"),
        "{all}"
    );
    let rules = s.host.read_to_string(Path::new("/etc/moi/firewall/rules4.txt")).unwrap();
    assert!(rules.contains("-A INPUT -s 192.168.1.0/24 -p tcp -m tcp --dport 8080 -j ACCEPT\n"), "{rules}");
    assert!(
        rules.contains("--dport 22 -j ACCEPT") && rules.contains("-A DOCKER-USER -j DROP"),
        "the rest is as it was: {rules}"
    );
    // applied through the guarded apply, in this run
    assert!(all.contains("applied 11 rules (v4), 2 rules (v6) to INPUT, DOCKER-USER\n"), "{all}");
}

// --------------------------------------------------------------------------------------- uninstall

#[test]
fn uninstall_removes_what_moi_installed_and_keeps_what_is_the_owners() {
    let s = server("cestmoi", "init-uninstall", &[]);
    // moi as it is after a while: unit, state, the context copy and the pointer it maintains
    s.host.write(Path::new(init::UNIT_PATH), init::unit_text("/usr/bin/moi").as_bytes(), 0o644).unwrap();
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert!(s.host.exists(Path::new("/home/prabhas/SERVER_CONTEXT.md")));
    let pointer = s.host.read_to_string(Path::new("/home/prabhas/.claude/CLAUDE.md")).unwrap();
    assert!(pointer.contains("moi:begin"));

    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.starts_with(
            "stopped and removed /etc/systemd/system/moi.service\nremoved /home/prabhas/SERVER_CONTEXT.md\n"
        ),
        "{out}"
    );
    assert!(out.contains("kept: /etc/moi (your configuration and secrets)\nkept: /var/lib/moi (history and archive; `moi uninstall --purge` deletes them)\n"), "{out}");
    assert!(out.ends_with(
        "Monitors in Uptime Kuma, firewall rules in the kernel and backups in their repository are untouched.\n"
    ));
    let systemctl: Vec<String> =
        s.fixture.commands_run().into_iter().filter(|c| c.starts_with("systemctl d")).collect();
    assert_eq!(systemctl, ["systemctl disable --now moi.service", "systemctl daemon-reload"]);
    assert!(!s.host.exists(Path::new(init::UNIT_PATH)) && !s.host.exists(Path::new("/home/prabhas/SERVER_CONTEXT.md")));
    assert!(
        !s.host
            .read_to_string(Path::new("/home/prabhas/.claude/CLAUDE.md"))
            .is_ok_and(|text| text.contains("moi:begin")),
        "the pointer block is gone"
    );
    assert!(s.host.exists(Path::new("/var/lib/moi/moi.db")) && s.host.exists(Path::new("/etc/moi/moi.toml")));
    assert!(s.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")), "nothing was touched in Docker");
    // a second time there is nothing left to remove
    assert!(s.moi(&["uninstall"]).1.starts_with("nothing of moi was installed\n"));

    // --purge deletes history for good: only for someone who names the server
    for answer in [None, Some("yes"), Some("CESTMOI")] {
        if let Some(answer) = answer {
            s.fixture.answer(answer);
        }
        assert_eq!(s.moi(&["uninstall", "--purge"]), (2, "moi: not confirmed: nothing was removed\n".to_string()));
        assert!(s.host.exists(Path::new("/var/lib/moi/moi.db")));
    }
    assert!(s.fixture.asked()[0].ends_with("Type the server's name (cestmoi) to go on: "));
    s.fixture.answer("cestmoi");
    let (code, out) = s.moi(&["uninstall", "--purge"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("deleted /var/lib/moi\n") && !out.contains("kept: /var/lib/moi"), "{out}");
    assert!(!s.host.exists(Path::new("/var/lib/moi")));
    assert!(s.host.exists(Path::new("/etc/moi/moi.toml")), "the configuration is the owner's, purge or not");
}

#[test]
fn a_heal_rule_is_built_by_choosing_and_its_script_is_copied_to_the_hooks() {
    let s = before("init-heal");
    s.daemon();
    person(&s, &[]);
    assert_eq!(s.at_terminal(&["init"], &[]).0, 0);
    let rules = s.config().heal.len();
    // section 2: when gluetun starts, run a script; a path that is no file is refused
    let typed =
        ["2", "add", "start", "gluetun", "start", "run", "tell", "/opt/scripts/nope.sh", "/opt/scripts/disk-audit.sh"];
    let (code, all) = s.at_terminal(&["init"], &typed);
    let walk = all.split_once("\nSet this up now?").map(|(walk, _)| walk.to_string()).unwrap_or_default();
    golden("cestmoi-heal.txt", &walk);
    assert_eq!(code, 0, "{all}");
    assert!(all.contains("  That did not work: there is no file at /opt/scripts/nope.sh\n"), "{all}");
    let config = s.config();
    assert_eq!(config.heal.len(), rules + 1);
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(text.contains("run = \"/etc/moi/hooks/disk-audit.sh\""), "{text}");
    assert_eq!(
        s.host.read(Path::new("/etc/moi/hooks/disk-audit.sh")).unwrap(),
        s.host.read(Path::new("/opt/scripts/disk-audit.sh")).unwrap()
    );
    assert_eq!(s.host.metadata(Path::new("/etc/moi/hooks/disk-audit.sh")).unwrap().mode & 0o777, 0o700);
}

#[test]
fn a_less_common_setting_is_changed_under_its_section_s_advanced_question() {
    let s = before("init-advanced");
    s.daemon();
    person(&s, &[]);
    assert_eq!(s.at_terminal(&["init"], &[]).0, 0);
    assert_eq!(s.config().boot.verify_after.as_secs(), 240);
    // section 6, boot order: nothing in it changes; under "advanced", a value the schema refuses, then one it takes
    let picked = std::sync::atomic::AtomicBool::new(false);
    s.fixture.answer_with(Arc::new(move |question| {
        let first = |text: &str| question.contains(text) && !picked.swap(true, std::sync::atomic::Ordering::SeqCst);
        Some(
            if question.contains("less common settings") {
                "y"
            } else if question.contains("That did not work: boot.verify_after") {
                "boot.verify_after = 10m"
            } else if question.contains("Type a setting and its new value") {
                "boot.verify_after = soon"
            } else if first("Type a section's number") {
                "6"
            } else {
                ""
            }
            .to_string(),
        )
    }));
    let (code, all) = s.at_terminal(&["init"], &[]);
    let walk = all.split_once("\nSet this up now?").map(|(walk, _)| walk.to_string()).unwrap_or_default();
    golden("cestmoi-advanced.txt", &walk);
    assert_eq!(code, 0, "{all}");
    assert_eq!(s.config().boot.verify_after.as_secs(), 600);
}

#[test]
fn an_app_that_wants_an_api_key_is_asked_with_it_and_the_key_is_kept_as_a_secret() {
    let s = before("init-api-key");
    s.daemon();
    // gluetun answers only someone who brings its key
    s.fixture.set_http_at(
        "172.19.0.34:8080",
        Arc::new(|_, raw| {
            if String::from_utf8_lossy(raw).to_lowercase().contains("x-api-key: fakegluetunkey\r\n") {
                b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()
            } else {
                b"HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n".to_vec()
            }
        }),
    );
    // a key that is not the one, then the one; Enter at everything else
    let wrong = std::sync::atomic::AtomicBool::new(false);
    s.fixture.answer_with(Arc::new(move |question| {
        let key = question.contains("API key") || question.contains("still says");
        Some(match (key, wrong.swap(true, std::sync::atomic::Ordering::SeqCst)) {
            (true, false) => "FAKEnotTHEkey".to_string(),
            (true, true) => "FAKEgluetunKEY".to_string(),
            (false, was) => {
                wrong.store(was, std::sync::atomic::Ordering::SeqCst);
                String::new()
            }
        })
    }));
    let (code, all) = s.at_terminal(&["init"], &[]);
    let walk = all.split_once("\nStep 2 of 8").map(|(walk, _)| walk.to_string()).unwrap_or_default();
    golden("cestmoi-api-key.txt", &walk);
    assert_eq!(code, 0, "{all}");
    assert!(!all.contains("FAKEgluetunKEY") && !all.contains("FAKEnotTHEkey"), "a key is never shown");
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(text.contains("api_key = \"secret:gluetun_api_key\""), "{text}");
    let secrets = s.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert!(secrets.contains("gluetun_api_key = \"FAKEgluetunKEY\""), "the key that worked is the one kept");
    assert_eq!(s.host.metadata(Path::new("/etc/moi/secrets.toml")).unwrap().mode & 0o777, 0o600);
}
