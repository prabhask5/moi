//! `moi init` and `moi uninstall` (ARCHITECTURE.md § Config (Discovery)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::config::{self, AutoOr, Config, Paths};
use cestmoi::host::{FixtureHost, Host};
use cestmoi::init;
use common::fake_kuma::FakeKuma;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
}

/// The cestmoi machine before moi was ever set up on it: no `/etc/moi`, the binary just installed.
fn fresh(test: &str) -> Server {
    let case = common::scratch(&format!("{test}-case"));
    std::fs::write(case.join("absent"), "/etc/moi\n").unwrap();
    let overlay = common::scratch(test);
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("cestmoi"))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&overlay)
            .unwrap(),
    );
    let s = Server { host: fixture.clone(), fixture };
    s.host.create_dir_all(Path::new("/usr/local/bin"), 0o755).unwrap();
    s.host.write(Path::new("/usr/local/bin/moi"), b"#!moi\n", 0o755).unwrap();
    s.fixture.add_command("systemctl daemon-reload", 0, "");
    s.fixture.add_command("systemctl enable --now moi.service", 0, "");
    s.fixture.add_command("systemctl disable --now moi.service", 0, "");
    s
}

/// The legacy setup of cestmoi: what `moi init` adopts.
const LEGACY: &[&str] = &[
    "/opt/scripts",
    "/etc/cron.d",
    "/usr/local/sbin/host-firewall",
    "/etc/systemd/system/homelab-selfcheck.service",
    "/etc/systemd/system/homelab-selfcheck.timer",
    "/etc/systemd/system/homelab-services.service",
    "/etc/systemd/system/host-firewall.service",
    "/etc/systemd/system/server-backup.service",
    "/etc/systemd/system/server-backup.timer",
    "/etc/systemd/system/traefik-config-guard.path",
    "/etc/systemd/system/traefik-config-guard.service",
    "/etc/systemd/system/traefik-homelab.service",
    "/etc/systemd/system/yams.service",
];

/// cestmoi without its legacy setup (the scripts, cron jobs and units moi replaces): what init writes
/// on a server that has none.
fn plain(test: &str) -> Server {
    let case = common::scratch(&format!("{test}-case"));
    std::fs::write(case.join("absent"), format!("/etc/moi\n{}\n", LEGACY.join("\n"))).unwrap();
    let overlay = common::scratch(test);
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("cestmoi"))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&overlay)
            .unwrap(),
    );
    let s = Server { host: fixture.clone(), fixture };
    s.host.create_dir_all(Path::new("/usr/local/bin"), 0o755).unwrap();
    s.host.write(Path::new("/usr/local/bin/moi"), b"#!moi\n", 0o755).unwrap();
    s.fixture.add_command("systemctl daemon-reload", 0, "");
    s.fixture.add_command("systemctl enable --now moi.service", 0, "");
    s.fixture.add_command("systemctl disable --now moi.service", 0, "");
    s
}

impl Server {
    /// What the legacy setup kept outside its scripts (the case `legacy-state`: the restic env file
    /// and password, the scripts' own state), so that every secret the adopted configuration refers to
    /// can be imported and `migrate plan` finds what the hand-written configuration's plan finds.
    fn restic_env(&self) {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cases/legacy-state/root");
        let mut stack = vec![root.clone()];
        while let Some(dir) = stack.pop() {
            for entry in std::fs::read_dir(&dir).unwrap() {
                let path = entry.unwrap().path();
                if path.is_dir() {
                    stack.push(path);
                    continue;
                }
                let at = Path::new("/").join(path.strip_prefix(&root).unwrap());
                self.host.create_dir_all(at.parent().unwrap(), 0o700).unwrap();
                self.host.write(&at, &std::fs::read(&path).unwrap(), 0o600).unwrap();
            }
        }
    }

    fn moi_out(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        let code = match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => 0,
            Err(e) => e.exit_code(),
        };
        (code, String::from_utf8(out).unwrap())
    }

    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }

    fn config(&self) -> Config {
        config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config
    }

    fn systemctl(&self) -> Vec<String> {
        // the calls that change something (the snapshot asks systemd many questions)
        let changes = ["daemon-reload", "enable", "disable", "start", "stop", "restart"];
        let changing = |c: &String| {
            c.strip_prefix("systemctl ")
                .is_some_and(|rest| changes.contains(&rest.split(' ').next().unwrap_or_default()))
        };
        self.fixture.commands_run().into_iter().filter(changing).collect()
    }
}

fn strings(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

#[test]
fn discovery_finds_disks_mounts_data_and_what_runs() {
    let s = fresh("init-discover");
    let found = init::discover(&s.host);
    assert_eq!(found.server, "cestmoi");
    // an NVMe disk, and a SATA disk behind a USB bridge (which smartctl must be told about)
    assert_eq!(
        found.disks,
        [("/dev/nvme0n1".to_string(), "nvme".to_string()), ("/dev/sda".to_string(), "sat".to_string())]
    );
    // real filesystems that are not the system's: checked for space; the removable one must be writable
    assert_eq!(found.mounts, strings(&["/", "/mnt/storage"]));
    assert_eq!(found.writable, strings(&["/mnt/storage"]));
    assert_eq!(found.data_roots, strings(&["/home", "/mnt/storage", "/opt"]));
    assert!(found.docker);
    assert_eq!(found.kuma_url.as_deref(), Some("http://172.19.0.33:3001"));
    // media is proposed as replaceable, never for backup
    assert!(found.fungible.iter().any(|p| p.starts_with("/mnt/storage/media")), "{:?}", found.fungible);
    assert!(!found.backup_paths.iter().any(|p| p.contains("/media")), "{:?}", found.backup_paths);
    // stacks and the data containers keep outside them; never system directories or single files
    assert!(found.backup_paths.contains(&"/opt/yams".to_string()), "{:?}", found.backup_paths);
    assert!(
        found
            .backup_paths
            .iter()
            .all(|p| p.starts_with("/opt") || p.starts_with("/mnt/storage") || p.starts_with("/home")),
        "{:?}",
        found.backup_paths
    );
    assert!(
        !found.backup_paths.iter().any(|p| p.starts_with("/var/run") || p.starts_with("/etc") || p == "/"),
        "{:?}",
        found.backup_paths
    );
    // databases get the check their own client offers; apps an HTTP example on their first port
    assert!(
        found.exec_examples.contains(
            &r#"{ name = "outline-postgres", container = "outline-postgres", cmd = "pg_isready -q" }"#.to_string()
        ),
        "{:?}",
        found.exec_examples
    );
    assert!(
        found.exec_examples.contains(
            &r#"{ name = "outline-redis", container = "outline-redis", cmd = "redis-cli ping", expect = "PONG" }"#
                .to_string()
        )
    );
    assert!(
        found.http_examples.iter().any(|e| e == r#"{ name = "gluetun", target = "gluetun", path = "8080/" }"#),
        "{:?}",
        found.http_examples
    );
    assert!(!found.http_examples.iter().any(|e| e.contains("dokploy.1.")), "swarm tasks are their service's business");
    // the health scripts this server already has
    assert!(
        found.legacy.iter().any(|l| l == "a script that pushes to Uptime Kuma (/opt/scripts/resource-check.sh)"),
        "{:?}",
        found.legacy
    );
}

#[test]
fn init_writes_a_configuration_takes_a_snapshot_and_starts_the_service() {
    let s = plain("init-fresh");
    let (code, out) = s.moi(&["init", "--non-interactive"]);
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().collect();
    assert_eq!(lines[0], "wrote /etc/moi/moi.toml and /etc/moi/secrets.toml");
    assert_eq!(lines[1], "found: 2 disks, 3 data roots, Docker, Uptime Kuma at http://172.19.0.33:3001");
    assert!(
        lines[2].starts_with("first snapshot: ") && lines[2].ends_with(" files in /var/lib/moi/state"),
        "{}",
        lines[2]
    );
    assert_eq!(lines[3], "moi.service installed and started (/usr/local/bin/moi daemon)");
    assert!(out.contains("  moi monitors sync --dry-run    what Uptime Kuma would be given\n"));
    assert!(out.ends_with("  moi monitors sync --dry-run    what Uptime Kuma would be given\n"), "{out}");

    // the configuration: exactly what discovery found, loadable, with nothing invented
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    common::assert_golden(
        &common::fixture_dir("cestmoi").parent().unwrap().parent().unwrap().join("expected/cestmoi/init.toml"),
        &text,
    );
    let config = s.config();
    assert!(
        config.checks.resources.common.enabled
            && config.checks.storage.common.enabled
            && config.checks.services.common.enabled
    );
    assert!(
        config.checks.services.http.is_empty() && config.checks.services.exec.is_empty(),
        "examples are comments, not checks"
    );
    assert!(config.monitors.kuma.enabled && config.monitors.kuma.username.is_none(), "no login is assumed");
    assert!(
        !config.firewall.manage && config.heal.is_empty() && !config.backup.enabled,
        "nothing that changes the machine is switched on"
    );
    assert!(text.contains("# [backup]\n# local_dir = \"/mnt/storage/backups\""), "backups are a proposal to uncomment");
    // secrets: the file exists, private, and empty of values
    let secrets = s.host.metadata(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert_eq!(secrets.mode, 0o600);
    assert_eq!(s.host.metadata(Path::new("/etc/moi/moi.toml")).unwrap().mode, 0o644);

    // the one unit, enabled and started after the first snapshot exists
    let unit = s.host.read_to_string(Path::new("/etc/systemd/system/moi.service")).unwrap();
    assert!(
        unit.contains(
            "Type=notify\nExecStart=/usr/local/bin/moi daemon\nRestart=always\nRestartSec=5\nWatchdogSec=60\n"
        ),
        "{unit}"
    );
    assert_eq!(s.systemctl(), ["systemctl daemon-reload", "systemctl enable --now moi.service"]);
    assert!(
        s.host.exists(Path::new("/var/lib/moi/state/snapshot/meta/hostname"))
            && s.host.exists(Path::new("/var/lib/moi/state/CONTEXT.md"))
    );
    // the daemon it starts would run exactly these
    let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded).unwrap();
    let jobs: Vec<&str> = daemon.jobs().iter().map(|j| j.name.as_str()).collect();
    assert_eq!(
        jobs,
        [
            "check:resources",
            "check:storage",
            "check:services",
            "daily",
            "storage:short-test",
            "storage:long-test",
            "snapshot",
            "boot",
            "verify"
        ]
    );
}

#[test]
fn what_init_writes_agrees_with_the_hand_written_cestmoi_configuration() {
    let s = plain("init-equivalent");
    assert_eq!(s.moi(&["init"]).0, 0);
    let generated = s.config();
    // the real deployment's configuration, on the same machine
    let overlay = common::scratch("init-equivalent-example");
    let host: Arc<dyn Host> =
        Arc::new(FixtureHost::open(&common::fixture_dir("cestmoi")).unwrap().with_overlay(&overlay).unwrap());
    let example = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config;

    // discovered facts are the same facts
    assert_eq!(generated.server.name, example.server.name);
    assert_eq!(generated.checks.storage.mounts, example.checks.storage.mounts);
    assert_eq!(generated.checks.storage.writable, example.checks.storage.writable);
    let disks = |c: &Config| match &c.checks.storage.disks {
        AutoOr::List(disks) => disks.iter().map(|d| (d.device.clone(), d.kind.clone())).collect::<Vec<_>>(),
        AutoOr::Auto => Vec::new(),
    };
    assert_eq!(disks(&generated), disks(&example));
    let roots = |c: &Config| match &c.capture.data_roots {
        AutoOr::List(roots) => {
            let mut roots = roots.clone();
            roots.sort();
            roots
        }
        AutoOr::Auto => Vec::new(),
    };
    assert_eq!(roots(&generated), roots(&example));
    // everything init proposes to protect or to declare replaceable, the owner dealt with one way or the other
    let dealt_with: Vec<&String> = example.backup.paths.iter().chain(&example.data.fungible).collect();
    let covered = |path: &String| {
        dealt_with
            .iter()
            .any(|have| path == *have || path.starts_with(&format!("{have}/")) || have.starts_with(&format!("{path}/")))
    };
    let proposed = init::discover(&s.host);
    assert!(!proposed.backup_paths.is_empty());
    for path in proposed.backup_paths.iter().chain(&generated.data.fungible) {
        assert!(
            covered(path),
            "{path} is proposed by init and neither backed up nor declared fungible in examples/cestmoi.toml"
        );
    }
    // and init says so itself when run on the configured machine
    let (code, out) = {
        let mut out = Vec::new();
        let code = cli::execute(&cli::parse(&["init"]).unwrap(), host.clone(), &mut out).map_or(1, |()| 0);
        (code, String::from_utf8(out).unwrap())
    };
    assert_eq!(
        (code, out.as_str()),
        (
            0,
            "/etc/moi/moi.toml exists and was not changed.\nIt covers everything `moi init` would propose for this server.\n"
        )
    );
}

#[test]
fn an_existing_configuration_is_never_overwritten_only_compared() {
    let s = fresh("init-rerun");
    s.host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    let mine =
        "# mine\n[checks.resources]\n\n[checks.storage]\ndisks = [{ device = \"/dev/nvme0n1\", type = \"nvme\" }]\n";
    s.host.write(Path::new("/etc/moi/moi.toml"), mine.as_bytes(), 0o644).unwrap();
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap(), mine);
    assert!(
        out.starts_with(
            "/etc/moi/moi.toml exists and was not changed.\nWhat `moi init` would propose that it does not have:\n"
        ),
        "{out}"
    );
    for line in [
        "  checks.storage.disks: { device = \"/dev/sda\", type = \"sat\" } is not checked",
        "  checks.storage.mounts: \"/mnt/storage\" is not checked",
        "  [checks.services] is not enabled (containers are running here)",
        "  [monitors.kuma] is not set up (Uptime Kuma runs here: url = \"http://172.19.0.33:3001\")",
        "  backup.paths: \"/opt/yams\" is neither backed up nor declared fungible",
    ] {
        assert!(out.contains(&format!("{line}\n")), "missing {line:?} in:\n{out}");
    }
    // the configuration is the owner's and stays; the service it never had is installed for it
    assert!(out.ends_with("moi.service installed and started (/usr/local/bin/moi daemon)\n"), "{out}");
    assert!(s.host.exists(Path::new("/etc/systemd/system/moi.service")));
    assert_eq!(s.systemctl(), ["systemctl daemon-reload", "systemctl enable --now moi.service"]);
    assert!(
        s.host.exists(Path::new("/var/lib/moi/state/snapshot/meta/hostname")),
        "with a first snapshot for the daemon to find"
    );
    // again: nothing more to do
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("installed and started"), "{out}");
    assert_eq!(s.systemctl().len(), 2);
    // and with --observe, or where the binary is not in a place a service can start, none is installed
    let other = fresh("init-rerun-observe");
    other.host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    other.host.write(Path::new("/etc/moi/moi.toml"), mine.as_bytes(), 0o644).unwrap();
    assert_eq!(other.moi(&["init", "--observe"]).0, 0);
    assert!(!other.host.exists(Path::new("/etc/systemd/system/moi.service")));
    assert_eq!(other.systemctl(), Vec::<String>::new());
}

#[test]
fn observe_only_describes_the_server() {
    let s = fresh("init-observe");
    s.host.remove_file(Path::new("/usr/local/bin/moi")).unwrap();
    let (code, out) = s.moi(&["init", "--observe"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("no service installed (--observe)"), "{out}");
    let config = s.config();
    assert!(
        !config.checks.resources.common.enabled
            && !config.checks.storage.common.enabled
            && !config.checks.services.common.enabled
    );
    assert!(!config.monitors.kuma.enabled && config.backup.paths.is_empty());
    assert!(!s.host.exists(Path::new("/etc/systemd/system/moi.service")));
    assert_eq!(s.systemctl(), Vec::<String>::new());
    assert!(s.host.exists(Path::new("/var/lib/moi/state/CONTEXT.md")), "but the server is described");
}

#[test]
fn nothing_is_written_when_the_service_could_not_be_installed() {
    let s = fresh("init-no-binary");
    s.host.remove_file(Path::new("/usr/local/bin/moi")).unwrap();
    let (code, err) = s.moi(&["init"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("moi is not installed where a service can start it"), "{err}");
    assert!(!s.host.exists(Path::new("/etc/moi/moi.toml")) && !s.host.exists(Path::new("/var/lib/moi/state/snapshot")));
}

#[test]
fn a_server_without_docker_gets_a_configuration_without_container_sections() {
    let overlay = common::scratch("init-minimal");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("minimal")).unwrap().with_overlay(&overlay).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    let text = init::config_text(&init::discover(&host), &init::adopt::Adoption::default(), false);
    assert!(text.contains("[checks.resources]\n") && text.contains("[checks.storage]\nmounts = [\"/\"]\n"), "{text}");
    for absent in ["[checks.services]", "[monitors.kuma]", "[backup]", "[data]"] {
        assert!(!text.contains(absent), "{absent} in:\n{text}");
    }
    // and it loads
    common::write_config(&fixture, &text, None);
    config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
}

#[test]
fn uninstall_removes_what_moi_installed_and_keeps_what_is_the_owners() {
    let overlay = common::scratch("init-uninstall");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("cestmoi")).unwrap().with_overlay(&overlay).unwrap());
    let s = Server { host: fixture.clone(), fixture };
    s.fixture.add_command("systemctl daemon-reload", 0, "");
    s.fixture.add_command("systemctl disable --now moi.service", 0, "");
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
    assert_eq!(s.systemctl(), ["systemctl disable --now moi.service", "systemctl daemon-reload"]);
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
        assert_eq!(s.moi(&["uninstall", "--purge"]), (2, "not confirmed: nothing was removed".to_string()));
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

// ---------------------------------------------------------------------------------------- adoption

/// The configuration `moi init --dry-run --json` would write, with what is left to decide.
fn dry_run(s: &Server) -> (u8, String, Vec<String>) {
    let (code, out) = s.moi_out(&["--json", "init", "--dry-run"]);
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    let decide = doc["decide"].as_array().unwrap().iter().map(|d| d.as_str().unwrap().to_string()).collect();
    (code, doc["config"].as_str().unwrap().to_string(), decide)
}

/// The fixture's own hand-written configuration, the target of adoption.
fn hand_written() -> Config {
    let overlay = common::scratch("init-hand-written");
    let host: Arc<dyn Host> =
        Arc::new(FixtureHost::open(&common::fixture_dir("cestmoi")).unwrap().with_overlay(&overlay).unwrap());
    config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config
}

/// `text` as `/etc/moi/moi.toml`, with the fixture's `secrets.toml`, loaded.
fn load_with_fixture_secrets(s: &Server, text: &str) -> Config {
    let secrets = std::fs::read(common::fixture_dir("cestmoi").join("root/etc/moi/secrets.toml")).unwrap();
    s.host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    s.host.write(Path::new("/etc/moi/secrets.toml"), &secrets, 0o600).unwrap();
    s.host.write(Path::new("/etc/moi/moi.toml"), text.as_bytes(), 0o644).unwrap();
    config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None))
        .unwrap_or_else(|e| panic!("{e}\n{text}"))
        .config
}

#[test]
fn the_dry_run_writes_nothing_and_says_what_is_left_to_decide() {
    let s = fresh("init-adopt-dry-run");
    let (code, out) = s.moi_out(&["init", "--dry-run"]);
    assert_eq!(code, 1, "decisions are left: {out}");
    assert!(out.starts_with("/etc/moi/moi.toml would be:\n\n# moi.toml"), "{out}");
    assert!(out.contains("\nand /etc/moi/hooks/traefik-config-guard.py would be written\n"), "{out}");
    assert!(out.contains("\ndecide:\n  - "), "{out}");
    assert!(!s.host.exists(Path::new("/etc/moi")) && !s.host.exists(Path::new("/var/lib/moi/state")));
    assert!(s.systemctl().is_empty() && s.fixture.asked().is_empty(), "nothing asked, nothing started");
    // the decisions are the real ones only, and stand at the top of the file too
    let (_, text, decide) = dry_run(&s);
    assert_eq!(
        decide,
        [
            "backup.drill: no restore drill runs today; a schedule there (and checks.backup.drill_monitor) proves the backups restore",
            "migrate.remove: nothing calls /opt/scripts/disk-audit.sh; list it under [migrate] remove if moi replaces it",
        ]
    );
    for line in &decide {
        assert!(text.contains(&format!("#   - {line}\n")), "{line} not in the file");
    }
}

#[test]
fn every_adopted_value_says_where_it_came_from() {
    let s = fresh("init-adopt-provenance");
    let (_, text, _) = dry_run(&s);
    for line in [
        "monitor = \"Server Resources\"        # Kuma \"Server Resources\" (push …ok01), fed by /opt/scripts/resource-check.sh",
        "journal_tag = \"service-check\"        # what /opt/scripts/service-check.sh logged as",
        "  { device = \"/dev/sda\", type = \"sat\", temp_max = 55 },        # DISKS in /opt/scripts/storage-check.sh",
        "network = \"homelab\"        # the network /opt/scripts/service-check.sh reaches containers on",
        "schedule = \"03:30\"        # OnCalendar of server-backup.timer",
        "verify_after = \"4m\"        # OnBootSec of homelab-selfcheck.timer, which runs /usr/local/sbin/homelab-selfcheck once after boot",
        "  { name = \"supabase containers reach db\", network = \"supabase_default\", host = \"db\", port = 5432 },",
        "manage = true        # host-firewall.service loads rules at boot",
        "url = \"http://uptime.home\"        # the address the legacy scripts push to",
        "notifications = [\"Email\"]        # what the monitors of the legacy scripts notify",
        "# not running now, left out: /opt/services/old-wiki",
        "repository = \"secret:restic_repository\"        # RESTIC_REPOSITORY in /root/.config/restic/r2.env",
    ] {
        assert!(text.contains(&format!("{line}\n")), "missing {line:?} in:\n{text}");
    }
}

#[test]
fn the_adopted_configuration_is_the_hand_written_one() {
    let s = fresh("init-adopt-equivalent");
    let (_, text, _) = dry_run(&s);
    let generated = load_with_fixture_secrets(&s, &text);
    let hand = hand_written();

    // the same checks, item for item
    assert_eq!(generated.checks.resources, hand.checks.resources);
    assert_eq!(generated.checks.storage, hand.checks.storage);
    assert_eq!(generated.checks.services, hand.checks.services);
    assert_eq!(generated.checks.backup, hand.checks.backup);
    // the edge: the URLs come from Traefik (#81), and they are the hand-written list
    let (mut g, h) = (generated.checks.edge.clone(), hand.checks.edge.clone());
    assert!(g.public_urls.is_traefik());
    let derived = {
        let docker = cestmoi::docker::Docker::new(s.host.clone());
        let mut urls = cestmoi::traefik::derive(&s.host, &docker, &g).urls;
        urls.sort();
        urls
    };
    let mut listed = h.public_urls.list().to_vec();
    listed.sort();
    assert_eq!(derived, listed);
    // status is served outside Traefik (by the tunnel): kept as `also`, as the script probed it
    assert_eq!(g.also, ["https://status.example.com/"]);
    (g.public_urls, g.paths, g.exclude, g.also) =
        (h.public_urls.clone(), h.paths.clone(), h.exclude.clone(), h.also.clone());
    assert_eq!(g, h);
    // the heal rules, named after the units they replace; the VPN rule had no unit
    let mut heal = generated.heal.clone();
    for rule in &mut heal {
        if rule.name == "gluetun-stack" {
            rule.name = "vpn-stack".to_string();
        }
    }
    heal.sort_by(|a, b| a.name.cmp(&b.name));
    let mut hand_heal = hand.heal.clone();
    hand_heal.sort_by(|a, b| a.name.cmp(&b.name));
    assert_eq!(heal, hand_heal);
    // boot: the stacks running now, each named, instead of the hand-written glob (which would also
    // start /opt/services/old-wiki, a stack that only exists on disk)
    assert_eq!(generated.boot.wait_for_mounts, hand.boot.wait_for_mounts);
    assert_eq!(generated.boot.verify_after, hand.boot.verify_after);
    assert_eq!(generated.boot.reach, hand.boot.reach);
    assert_eq!(generated.boot.compose_up.len(), 13);
    assert!(!generated.boot.compose_up.iter().any(|p| p.contains("old-wiki")));
    // in systemd's order: homelab-services.service runs `After=yams.service`
    assert_eq!(generated.boot.compose_up.first().map(String::as_str), Some("/opt/yams"));
    // the firewall: the same chains, rules from the live tables (so `moi firewall diff` is empty)
    assert_eq!(
        (
            generated.firewall.manage,
            &generated.firewall.chains,
            &generated.firewall.rules_v4,
            &generated.firewall.rules_v6
        ),
        (hand.firewall.manage, &hand.firewall.chains, &hand.firewall.rules_v4, &hand.firewall.rules_v6)
    );
    // the backup: everything but the paths, which add /etc/cron.d (the legacy off-site copy had it)
    let (mut g, h) = (generated.backup.clone(), hand.backup.clone());
    let mut paths = g.paths.clone();
    paths.sort();
    let mut expected = h.paths.clone();
    expected.push("/etc/cron.d".to_string());
    expected.sort();
    assert_eq!(paths, expected);
    g.paths = h.paths.clone();
    let mut ge = g.exclude.clone();
    ge.sort();
    let mut he = h.exclude.clone();
    he.sort();
    assert_eq!(ge, he);
    g.exclude = h.exclude.clone();
    assert_eq!(g, h);
    // Kuma: the same address and notifications; the login is asked for (and not in a dry run)
    assert_eq!(generated.monitors.kuma.url, hand.monitors.kuma.url);
    assert_eq!(generated.monitors.kuma.notifications, hand.monitors.kuma.notifications);
    assert!(generated.monitors.kuma.username.is_none() && hand.monitors.kuma.username.is_some());
    // what is the owner's own and cannot be read off the machine: the share bucket, the copies of
    // the context, what is excluded from /etc, the VM declared fungible, `migrate.remove` (a
    // `decide:` line), the healthchecks.io watchdog, the extra /etc paths to restore
    assert!(generated.context.share.endpoint.is_none() && hand.context.share.endpoint.is_some());
    assert!(generated.migrate.remove.is_empty() && !hand.migrate.remove.is_empty());
}

#[test]
fn migrate_plan_on_the_adopted_configuration_finds_every_legacy_piece() {
    let s = fresh("init-adopt-plan");
    s.restic_env();
    let (code, out) = s.moi_out(&["init", "--non-interactive"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("secrets") || out.contains("wrote /etc/moi/moi.toml"), "{out}");
    let (code, plan) = s.moi_out(&["migrate", "plan"]);
    assert_eq!(code, 0, "{plan}");
    // the hand-written configuration's plan, but for the one script only the owner can name
    let golden = std::fs::read_to_string(
        common::fixture_dir("cestmoi").parent().unwrap().parent().unwrap().join("expected/cestmoi/migrate-plan.txt"),
    )
    .unwrap()
    .replace("  file   /opt/scripts/disk-audit.sh\n", "");
    assert_eq!(plan, golden);
    // the secrets came from the legacy files; the hook and the live rules are in place
    let secrets = s.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    for name in ["sonarr_key", "restic_repository", "restic_password", "r2_access_key_id", "cf_api_token"] {
        assert!(secrets.contains(&format!("{name} = ")), "{name} not imported");
    }
    assert_eq!(s.host.metadata(Path::new("/etc/moi/hooks/traefik-config-guard.py")).unwrap().mode & 0o777, 0o700);
    assert_eq!(
        s.host.read_to_string(Path::new("/etc/moi/firewall/rules4.txt")).unwrap(),
        "-A INPUT -i lo -j ACCEPT\n-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n-A DOCKER-USER -m comment --comment \"Intra-network container traffic\" -j RETURN\n-A DOCKER-USER -m comment --comment \"Swarm outbound Internet\" -j RETURN\n-A DOCKER-USER -i br-c9bdfd92fd91 -o br-c9bdfd92fd91 -j ACCEPT\n-A DOCKER-USER -s 192.168.1.0/24 -o br-c9bdfd92fd91 -j ACCEPT\n-A DOCKER-USER -i br-+ -o eno1 -m comment --comment \"Docker outbound Internet (all bridges)\" -j ACCEPT\n-A DOCKER-USER -i docker0 -o eno1 -m comment --comment \"Docker default bridge outbound Internet\" -j ACCEPT\n-A DOCKER-USER -j DROP\n"
    );
    // nobody was there to say yes: the shadow is not started
    assert!(out.contains("`moi migrate shadow` starts it"), "{out}");
}

#[test]
fn the_kuma_login_is_asked_for_tried_and_stored() {
    let s = fresh("init-adopt-login");
    s.restic_env();
    let kuma = FakeKuma::new("2.0.2", "admin", "FAKE-kuma-pw");
    kuma.serve(&s.fixture);
    s.fixture.answer("admin");
    s.fixture.answer("FAKE-kuma-pw");
    s.fixture.answer("n");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.fixture.asked_secret(), ["Uptime Kuma password (not shown as you type): "]);
    let config = s.config();
    assert!(config.monitors.kuma.username.as_deref() == Some("admin") && config.monitors.kuma.password.is_some());
    // the username is a setting, the password a secret
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(text.contains("\nusername = \"admin\"\npassword = \"secret:kuma_password\"\n"), "{text}");
    let secrets = s.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert!(secrets.contains("kuma_password = ") && !secrets.contains("kuma_username"));
    assert!(s.fixture.asked().iter().any(|q| q == "start the shadow now? [y/N] "));

    // not answered: no login written, the rest goes on
    let s = fresh("init-adopt-no-login");
    s.restic_env();
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.config().monitors.kuma.username.is_none());
    // a wrong one: said, and not written
    let s = fresh("init-adopt-bad-login");
    s.restic_env();
    let kuma = FakeKuma::new("2.0.2", "admin", "FAKE-kuma-pw");
    kuma.serve(&s.fixture);
    s.fixture.answer("admin");
    s.fixture.answer("FAKE-wrong");
    let (_, out) = s.moi_out(&["init"]);
    assert!(out.contains("monitors.kuma: the login was refused"), "{out}");
    assert!(s.config().monitors.kuma.username.is_none());
}

#[test]
fn yes_starts_the_shadow() {
    let s = fresh("init-adopt-yes");
    s.restic_env();
    let (code, out) = s.moi_out(&["init", "--non-interactive", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("shadow: the legacy setup keeps doing these, moi runs alongside and only watches"), "{out}");
}

#[test]
fn a_secret_nobody_has_is_named_and_the_service_waits_for_it() {
    let s = fresh("init-adopt-missing");
    let (code, out) = s.moi_out(&["init", "--non-interactive"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("secrets taken from the legacy scripts: "), "{out}");
    assert!(out.contains("secrets still missing: "), "{out}");
    assert!(out.contains("restic_repository"), "{out}");
    assert!(
        s.host.exists(Path::new("/etc/moi/moi.toml")) && !s.host.exists(Path::new("/etc/systemd/system/moi.service"))
    );
    // entered: `moi init` again finishes the job
    s.restic_env();
    cestmoi::migrate::shadow::import_secrets(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.ends_with("moi.service installed and started (/usr/local/bin/moi daemon)\n"), "{out}");
}

#[test]
fn a_server_without_a_legacy_setup_has_nothing_to_adopt() {
    let overlay = common::scratch("init-adopt-minimal");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("minimal")).unwrap().with_overlay(&overlay).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    let found = init::discover(&host);
    let adoption = init::adopt::adopt(&host, &found);
    assert!(adoption.decide.is_empty() && !adoption.legacy && adoption.files.is_empty());
    assert_eq!(
        init::config_text(&found, &adoption, false),
        init::config_text(&found, &init::adopt::Adoption::default(), false)
    );
    // nor does cestmoi without its scripts, units and cron jobs
    let s = plain("init-adopt-plain");
    let (code, _, decide) = dry_run(&s);
    assert_eq!((code, decide), (0, Vec::<String>::new()));
}

#[test]
fn fresh_puts_an_earlier_install_aside_after_rolling_its_migration_back() {
    // cestmoi as it is: moi set up by hand, its shadow running
    let overlay = common::scratch("init-fresh-over");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("cestmoi")).unwrap().with_overlay(&overlay).unwrap());
    let s = Server { host: fixture.clone(), fixture };
    s.host.create_dir_all(Path::new("/usr/local/bin"), 0o755).unwrap();
    s.host.write(Path::new("/usr/local/bin/moi"), b"#!moi\n", 0o755).unwrap();
    for c in ["systemctl daemon-reload", "systemctl enable --now moi.service", "systemctl disable --now moi.service"] {
        s.fixture.add_command(c, 0, "");
    }
    s.host.write(Path::new("/etc/systemd/system/moi.service"), b"[Service]\n", 0o644).unwrap();
    assert_eq!(s.moi_out(&["snapshot"]).0, 0);
    let (code, out) = s.moi_out(&["migrate", "shadow"]);
    assert_eq!(code, 0, "{out}");
    let old = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    // the fixture's own files are read-only: copies in the overlay can be moved aside
    for (file, mode) in [("/etc/moi/moi.toml", 0o644), ("/etc/moi/secrets.toml", 0o600)] {
        let bytes = s.host.read(Path::new(file)).unwrap();
        s.host.write(Path::new(file), &bytes, mode).unwrap();
    }

    s.restic_env();
    let (code, out) = s.moi_out(&["init", "--fresh", "--non-interactive"]);
    assert_eq!(code, 0, "{out}");
    let archive = s
        .host
        .read_dir(Path::new("/var/lib/moi/archive"))
        .unwrap()
        .into_iter()
        .find(|n| n.starts_with("pre-fresh-"))
        .unwrap_or_else(|| panic!("no archive: {out}"));
    let archive = Path::new("/var/lib/moi/archive").join(archive);
    assert_eq!(s.host.read_to_string(&archive.join("moi.toml")).unwrap(), old);
    assert_eq!(s.host.metadata(&archive.join("secrets.toml")).unwrap().mode & 0o777, 0o600);
    assert!(s.host.exists(&archive.join("state/moi.db")), "{out}");
    assert!(out.contains("stopped and removed /etc/systemd/system/moi.service"), "{out}");
    // the shadow ended with the rollback; the new configuration is adopted from the machine
    assert!(!s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap().contains("[context.share]"));
    assert!(s.host.exists(Path::new("/etc/moi/moi.toml")));
}

/// What the server's units really look like (issue: the first real dry run on cestmoi): scripts behind
/// `flock` and `python3`, an inline `bash -c 'find … compose up'`, a firewall script that applies
/// rules through a variable, serverstate's units whose rebuild code mentions `iptables-restore` and
/// `compose … up`, Kuma also on an overlay network, and Docker's own `raw` and `nat` rules.
#[test]
fn the_server_s_own_units_are_read_as_they_are() {
    let s = fresh("init-real-units");
    let (code, text) = s.moi_out(&["init", "--dry-run"]);
    assert_eq!(code, 1, "{text}");
    for line in [
        // the backup, behind flock
        "[backup]\nenabled = true        # /opt/scripts/backup.sh runs today",
        "schedule = \"03:30\"        # OnCalendar of server-backup.timer",
        // the guard, behind python3
        "action = { run = \"/etc/moi/hooks/traefik-config-guard.py\" }        # a copy of /opt/scripts/traefik-config-guard.py",
        // the stacks: an inline loop over /opt/services after yams.service, as systemd orders them
        "# running now, in the order yams.service and homelab-services.service start them",
        "verify_after = \"4m\"        # OnBootSec of homelab-selfcheck.timer, which runs /usr/local/sbin/homelab-selfcheck once after boot",
        "  { name = \"supabase containers reach db\", network = \"supabase_default\", host = \"db\", port = 5432 },",
        // the firewall: the unit that runs at boot, not serverstate's
        "manage = true        # host-firewall.service loads rules at boot",
        "url = \"http://uptime.home\"        # the address the legacy scripts push to",
    ] {
        assert!(text.contains(line), "missing {line:?} in:\n{text}");
    }
    assert!(!text.contains("serverstate-"), "serverstate's units are the serverstate item only:\n{text}");
    assert!(!text.contains("not managed by moi"), "Docker's raw and nat rules are Docker's:\n{text}");
}

#[test]
fn a_chain_that_holds_dockers_rules_is_left_to_docker_and_the_owners_rules_are_kept_whole() {
    let s = fresh("init-adopt-forward");
    s.restic_env();
    // the live rules, with a rule of the owner's in FORWARD next to Docker's
    let save = std::fs::read_to_string(common::fixture_dir("cestmoi").join("commands/b5bc9739cc304ad9.out"))
        .unwrap()
        .replace("-A FORWARD -j DOCKER-USER\n", "-A FORWARD -j DOCKER-USER\n-A FORWARD -s 10.9.0.0/24 -j ACCEPT\n");
    s.fixture.add_command("iptables-save", 0, &save);
    let (code, out) = s.moi_out(&["init", "--dry-run"]);
    assert_eq!(code, 1, "decisions are left: {out}");
    // FORWARD is not moi's: flushing it would take Docker's rules with it
    assert!(out.contains("chains = [\"INPUT\", \"DOCKER-USER\"]"), "{out}");
    assert!(out.contains("  - firewall: FORWARD holds Docker's rules (iptables-save: `-A FORWARD -j DOCKER-USER`) and 1 of yours, which moi leaves where they are: move them to DOCKER-USER to have moi keep them\n"), "{out}");
}

#[test]
fn init_puts_this_boot_on_record_so_the_services_first_start_is_not_taken_for_a_boot() {
    // a fresh install's daemon has no boot of its own on record; without this it would load the
    // firewall and start stacks at once, before the owner has decided about the legacy units
    let s = fresh("init-boot-record");
    s.restic_env();
    let (code, out) = s.moi_out(&["init", "--non-interactive"]);
    assert_eq!(code, 0, "{out}");
    let this_boot = s.host.read_to_string(Path::new("/proc/sys/kernel/random/boot_id")).unwrap();
    let db = cestmoi::state::StateDir::new("/var/lib/moi").open_db(s.host.as_ref()).unwrap();
    let recorded: String =
        db.conn().query_row("SELECT value FROM settings WHERE key = 'daemon.boot_id'", [], |r| r.get(0)).unwrap();
    assert_eq!(recorded, this_boot.trim());
}
