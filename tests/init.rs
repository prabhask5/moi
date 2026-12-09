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
    without(test, &[])
}

/// The same machine without `absent` as well.
fn without(test: &str, absent: &[&str]) -> Server {
    let case = common::scratch(&format!("{test}-case"));
    std::fs::write(case.join("absent"), format!("/etc/moi\n{}\n", absent.join("\n"))).unwrap();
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

/// The scripts, cron jobs and units cestmoi looked after itself with: things moi did not make.
const NOT_MOIS: &[&str] = &[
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

fn expected(file: &str) -> std::path::PathBuf {
    common::fixture_dir("cestmoi").parent().unwrap().parent().unwrap().join("expected").join(file)
}

impl Server {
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

/// The configuration `moi init --dry-run --json` would write, and the files that go with it.
fn dry_run(s: &Server) -> (String, Vec<String>) {
    let (code, out) = s.moi_out(&["--json", "init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
    let files = doc["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap().to_string()).collect();
    (doc["config"].as_str().unwrap().to_string(), files)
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
    // databases get the check their own client offers; apps an HTTP example on their first port, or on the
    // port and health address of the table of apps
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
}

#[test]
fn init_writes_a_configuration_takes_a_snapshot_and_starts_the_service() {
    let s = fresh("init-fresh");
    let (code, out) = s.moi(&["init", "--yes"]);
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
    common::assert_golden(&expected("cestmoi/init.toml"), &text);
    assert!(s.fixture.asked().is_empty() && s.fixture.asked_secret().is_empty(), "--yes asks nothing");
    let config = s.config();
    assert!(
        config.checks.resources.common.enabled
            && config.checks.storage.common.enabled
            && config.checks.services.common.enabled
    );
    assert!(config.monitors.kuma.enabled && config.monitors.kuma.username.is_none(), "no login is assumed");
    assert!(!config.backup.enabled, "backups are a proposal");
    assert!(text.contains("# [backup]\n# local_dir = \"/mnt/storage/backups\""), "backups are a proposal to uncomment");
    // the firewall is the live one, rule for rule: the chains that let containers out and the LAN in
    // are the owner's, bridge names and all, so the first apply changes nothing
    assert!(config.firewall.manage);
    assert_eq!(config.firewall.chains, ["INPUT", "DOCKER-USER"]);
    assert_eq!(
        s.host.read_to_string(Path::new("/etc/moi/firewall/rules4.txt")).unwrap(),
        "-A INPUT -i lo -j ACCEPT\n-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n-A DOCKER-USER -m comment --comment \"Intra-network container traffic\" -j RETURN\n-A DOCKER-USER -m comment --comment \"Swarm outbound Internet\" -j RETURN\n-A DOCKER-USER -i br-c9bdfd92fd91 -o br-c9bdfd92fd91 -j ACCEPT\n-A DOCKER-USER -s 192.168.1.0/24 -o br-c9bdfd92fd91 -j ACCEPT\n-A DOCKER-USER -i br-+ -o eno1 -m comment --comment \"Docker outbound Internet (all bridges)\" -j ACCEPT\n-A DOCKER-USER -i docker0 -o eno1 -m comment --comment \"Docker default bridge outbound Internet\" -j ACCEPT\n-A DOCKER-USER -j DROP\n"
    );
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
            "monitors",
            "snapshot",
            "firewall",
            "boot",
            "verify"
        ]
    );
}

#[test]
fn what_init_writes_agrees_with_the_hand_written_cestmoi_configuration() {
    let s = fresh("init-equivalent");
    assert_eq!(s.moi(&["init", "--yes"]).0, 0);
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
            "{path} is proposed by init and neither backed up nor declared fungible in the fixture's moi.toml"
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
    // where the binary is not in a place a service can start, none is installed
    let other = fresh("init-rerun-no-binary");
    other.host.remove_file(Path::new("/usr/local/bin/moi")).unwrap();
    other.host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    other.host.write(Path::new("/etc/moi/moi.toml"), mine.as_bytes(), 0o644).unwrap();
    assert_eq!(other.moi(&["init"]).0, 0);
    assert!(!other.host.exists(Path::new("/etc/systemd/system/moi.service")));
    assert_eq!(other.systemctl(), Vec::<String>::new());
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
    let s = Server { host: fixture.clone(), fixture };
    let (text, files) = dry_run(&s);
    common::assert_golden(&expected("minimal/init.toml"), &text);
    assert!(files.is_empty(), "{files:?}");
    for absent in ["[checks.services]", "[monitors.kuma]", "[backup]", "[data]", "[boot]", "[firewall]", "[[heal]]"] {
        assert!(!text.contains(absent), "{absent} in:\n{text}");
    }
    // and it loads
    common::write_config(&s.fixture, &text, None);
    s.config();
}

#[test]
fn a_server_with_docker_gets_what_its_containers_show() {
    let overlay = common::scratch("init-docker");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("docker")).unwrap().with_overlay(&overlay).unwrap());
    let s = Server { host: fixture.clone(), fixture };
    let (text, _) = dry_run(&s);
    common::assert_golden(&expected("docker/init.toml"), &text);
    common::write_config(&s.fixture, &text, None);
    s.config();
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

    // nobody answers (no terminal): the history and the archive are kept
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        s.fixture.asked(),
        [
            "Also delete moi's history and archive in /var/lib/moi? Type the server's name (cestmoi), or Enter to keep them: "
        ]
    );
    assert!(
        out.starts_with(
            "stopped and removed /etc/systemd/system/moi.service\nremoved /home/prabhas/SERVER_CONTEXT.md\n"
        ),
        "{out}"
    );
    assert!(
        out.contains("kept: /etc/moi (your configuration and secrets)\nkept: /var/lib/moi (history and archive)\n"),
        "{out}"
    );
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

    // they are deleted only for someone who names the server
    for answer in ["", "yes", "CESTMOI"] {
        s.fixture.answer(answer);
        let (code, out) = s.moi(&["uninstall"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("kept: /var/lib/moi (history and archive)\n"), "{out}");
        assert!(s.host.exists(Path::new("/var/lib/moi/moi.db")));
    }
    s.fixture.answer("cestmoi");
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("deleted /var/lib/moi\n") && !out.contains("kept: /var/lib/moi"), "{out}");
    assert!(!s.host.exists(Path::new("/var/lib/moi")));
    assert!(s.host.exists(Path::new("/etc/moi/moi.toml")), "the configuration is the owner's either way");
    // and with nothing left there is nothing to ask
    let asked = s.fixture.asked().len();
    assert_eq!(s.moi(&["uninstall"]).0, 0);
    assert_eq!(s.fixture.asked().len(), asked);
}

// ------------------------------------------------------------------------- what the machine shows

#[test]
fn the_dry_run_writes_nothing_and_asks_nothing() {
    let s = fresh("init-dry-run");
    let (code, out) = s.moi_out(&["init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("/etc/moi/moi.toml would be:\n\n# moi.toml"), "{out}");
    assert!(out.contains("\nand /etc/moi/firewall/rules4.txt would be written\n"), "{out}");
    assert!(!s.host.exists(Path::new("/etc/moi")) && !s.host.exists(Path::new("/var/lib/moi/state")));
    assert!(s.systemctl().is_empty() && s.fixture.asked().is_empty(), "nothing asked, nothing started");
    let (text, files) = dry_run(&s);
    assert_eq!(files, ["/etc/moi/firewall/rules4.txt", "/etc/moi/firewall/rules6.txt"]);
    // it is the configuration `moi init` then writes
    common::assert_golden(&expected("cestmoi/init.toml"), &text);
}

#[test]
fn nothing_init_writes_comes_from_a_script_a_unit_or_a_cron_job() {
    // the same machine with and without what it looked after itself with: the same configuration
    let (with, files_with) = dry_run(&fresh("init-with-scripts"));
    let (without, files_without) = dry_run(&without("init-without-scripts", NOT_MOIS));
    assert_eq!(with, without);
    assert_eq!(files_with, files_without);
    for word in ["/opt/scripts", ".sh", "homelab-", "host-firewall", "server-backup", ".timer", "cron"] {
        assert!(!with.contains(word), "{word} in:\n{with}");
    }
}

#[test]
fn the_sections_read_off_the_machine_are_what_runs_there() {
    let s = fresh("init-observed");
    let (text, _) = dry_run(&s);
    s.host.create_dir_all(Path::new("/etc/moi/firewall"), 0o755).unwrap();
    for file in ["rules4.txt", "rules6.txt"] {
        s.host.write(&Path::new("/etc/moi/firewall").join(file), b"", 0o644).unwrap();
    }
    s.host.write(Path::new("/etc/moi/moi.toml"), text.as_bytes(), 0o644).unwrap();
    let config = s.config();
    // the apps moi knows are asked at the table's port and health address, each where it answers; a
    // container that only has a port (gluetun, Traefik itself) gets no probe
    let http: Vec<(&str, &str, &str)> =
        config.checks.services.http.iter().map(|h| (h.name.as_str(), h.target.as_str(), h.path.as_str())).collect();
    assert_eq!(http.len(), 17, "{http:?}");
    for probe in [
        ("jellyfin", "jellyfin", "8096/health"),
        ("sonarr", "sonarr", "8989/ping"),
        ("outline", "outline", "3000/_health"),
        // the page of an app with several containers
        ("supabase-studio", "supabase-studio", "3000/api/platform/profile"),
        // in gluetun's network: asked at gluetun's address
        ("sabnzbd", "gluetun", "8080/api?mode=version"),
        // on the host's network: asked on the host
        ("adguard", "localhost", "80/login.html"),
    ] {
        assert!(http.contains(&probe), "{probe:?} not in {http:?}");
    }
    assert!(!http.iter().any(|(name, ..)| ["gluetun", "dokploy-traefik", "supabase-db", "glances"].contains(name)));
    assert_eq!(config.checks.services.exec.len(), 4);
    let docker = cestmoi::docker::Docker::new(s.host.clone());
    // the public names are Traefik's routers, read on every run
    assert!(config.checks.edge.public_urls.is_traefik());
    assert!(!cestmoi::traefik::derive(&s.host, &docker, &config.checks.edge).urls.is_empty());
    // the containers in gluetun's network namespace are restarted after it
    let [rule] = &config.heal[..] else { panic!("{:?}", config.heal) };
    assert_eq!(rule.name, "gluetun-stack");
    // boot: the compose projects running now, each named (not the stack that only exists on disk),
    // after the mount they keep data on
    assert_eq!(config.boot.compose_up.len(), 13);
    assert!(!config.boot.compose_up.iter().any(|p| p.contains("old-wiki")));
    assert_eq!(config.boot.wait_for_mounts, ["/mnt/storage"]);
}

#[test]
fn the_wired_card_behind_the_default_route_gets_a_rule_for_when_it_hangs() {
    let s = fresh("init-network-card");
    let write = |path: &str, text: &str| {
        s.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        s.host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    };
    // eno1 and Wi-Fi lead to the router, as does a VPN; eno2 only to its own network
    write(
        "/proc/net/route",
        "Iface\tDestination\tGateway \tFlags\tRefCnt\tUse\tMetric\tMask\n\
         eno1\t00000000\t0101A8C0\t0003\t0\t0\t100\t00000000\n\
         wlp2s0\t00000000\t0101A8C0\t0003\t0\t0\t600\t00000000\n\
         wg0\t00000000\t00000000\t0001\t0\t0\t700\t00000000\n\
         eno2\t0002A8C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\n",
    );
    for file in ["eno1/device/vendor", "eno2/device/vendor", "wlp2s0/device/vendor", "wlp2s0/wireless/x", "wg0/mtu"] {
        write(&format!("/sys/class/net/{file}"), "");
    }
    let (text, _) = dry_run(&s);
    for file in ["rules4.txt", "rules6.txt"] {
        write(&format!("/etc/moi/firewall/{file}"), "");
    }
    write("/etc/moi/moi.toml", &text);
    let config = s.config();
    let [_, rule] = &config.heal[..] else { panic!("{:?}", config.heal) };
    assert_eq!(rule.name, "eno1-hang");
    assert_eq!(rule.when, config::When::NetworkHang("eno1".into()));
    assert_eq!(rule.action, config::Action::ResetNetwork { reset_network: "eno1".into() });
}

#[test]
fn a_container_traefik_routes_to_gets_a_probe_and_every_database_one() {
    let overlay = common::scratch("init-routed");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("docker")).unwrap().with_overlay(&overlay).unwrap());
    let s = Server { host: fixture.clone(), fixture };
    // the `web` container carries a router of Traefik's
    let file = common::fixture_dir("docker").join("docker/containers/json.json");
    let mut list: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    for c in list.as_array_mut().unwrap() {
        if c["Names"][0] == "/web" {
            c["Labels"]["traefik.http.routers.shop.rule"] = "Host(`shop.example.com`)".into();
        }
    }
    s.fixture.set_docker("/containers/json", &list.to_string());
    let (text, _) = dry_run(&s);
    assert!(
        text.contains(
            "http = [        # an app moi knows, at its own port and health address; another container Traefik routes to, at its first exposed port\n  { name = \"web\", target = \"web\", path = \"8080/\" },\n]\nexec = [\n  { name = \"db\", container = \"db\", cmd = \"pg_isready -q\" },        # a database container\n]\n"
        ),
        "{text}"
    );
    common::write_config(&s.fixture, &text, None);
    let config = s.config();
    assert_eq!((config.checks.services.http.len(), config.checks.services.exec.len()), (1, 1));
}

#[test]
fn a_port_the_owner_moved_is_asked_and_an_app_moi_does_not_know_keeps_its_first_exposed_port() {
    let s = fresh("init-apps");
    // qBittorrent's page moved through its image's own variable, as on a server where SABnzbd has 8080
    let id = "931a0c58211ad0dbacdf272b2d1708e4a391684039c53cb3188300f9f69f8ae8";
    let file = common::fixture_dir("cestmoi").join(format!("docker/containers/{id}/json.json"));
    let mut qbittorrent: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(qbittorrent["Name"], "/qbittorrent");
    qbittorrent["Config"]["Env"].as_array_mut().unwrap().push("WEBUI_PORT=8081".into());
    s.fixture.set_docker(&format!("/containers/{id}/json"), &qbittorrent.to_string());
    let found = init::discover(&s.host);
    let has = |line: &str| found.http_examples.iter().any(|e| e == line);
    assert!(has(r#"{ name = "qbittorrent", target = "gluetun", path = "8081/" }"#), "{:?}", found.http_examples);
    assert!(has(r#"{ name = "sabnzbd", target = "gluetun", path = "8080/api?mode=version" }"#));
    assert_eq!(found.known.get("qbittorrent"), Some(&"qBittorrent"));
    // not in the table: the first exposed port and `/`, and no app's name beside it
    assert!(has(r#"{ name = "gluetun", target = "gluetun", path = "8080/" }"#));
    assert!(!found.known.contains_key("gluetun") && !found.known.contains_key("dokploy-traefik"));
    // recognised by the image, never by the name: `supabase-db` is no page, and no container of the
    // name `jellyfin` would be Jellyfin with another image
    assert!(!found.http_examples.iter().any(|e| e.contains("supabase-db") || e.contains("supabase-auth")));
    let (text, _) = dry_run(&s);
    assert!(
        text.contains("  { name = \"qbittorrent\", target = \"gluetun\", path = \"8081/\" },        # qBittorrent\n"),
        "{text}"
    );
    // the rule that restarts what lives in gluetun's network names the same probes as before
    assert!(text.contains("when = { failing = [\"gluetun\", \"qbittorrent\", \"sabnzbd\"] }"), "{text}");
}

#[test]
fn the_kuma_login_is_asked_for_tried_and_stored() {
    let s = fresh("init-login");
    let kuma = FakeKuma::new("2.0.2", "admin", "FAKE-kuma-pw");
    kuma.serve(&s.fixture);
    s.fixture.answer("admin");
    s.fixture.answer("FAKE-kuma-pw");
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

    // not answered: no login written, the rest goes on
    let s = fresh("init-no-login");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.config().monitors.kuma.username.is_none());
    // a wrong one: asked again saying why, and not written
    let s = fresh("init-bad-login");
    let kuma = FakeKuma::new("2.0.2", "admin", "FAKE-kuma-pw");
    kuma.serve(&s.fixture);
    s.fixture.answer("admin");
    s.fixture.answer("FAKE-wrong");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked().iter().any(|q| q.starts_with("That one does not work: ")), "{:?}", s.fixture.asked());
    assert!(s.config().monitors.kuma.username.is_none());
}

#[test]
fn a_chain_that_holds_dockers_rules_is_left_to_docker_and_the_owners_rules_are_kept_whole() {
    let s = fresh("init-forward");
    // the live rules, with a rule of the owner's in FORWARD next to Docker's
    let save = std::fs::read_to_string(common::fixture_dir("cestmoi").join("commands/b5bc9739cc304ad9.out"))
        .unwrap()
        .replace("-A FORWARD -j DOCKER-USER\n", "-A FORWARD -j DOCKER-USER\n-A FORWARD -s 10.9.0.0/24 -j ACCEPT\n");
    s.fixture.add_command("iptables-save", 0, &save);
    let (code, out) = s.moi_out(&["init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    // FORWARD is not moi's: flushing it would take Docker's rules with it
    assert!(out.contains("chains = [\"INPUT\", \"DOCKER-USER\"]"), "{out}");
    assert!(out.contains("# not managed: FORWARD holds Docker's rules (iptables-save: `-A FORWARD -j DOCKER-USER`) and 1 of yours, which stay where they are\n"), "{out}");
    // Docker's own raw and nat rules are Docker's, and no word is lost on them
    assert_eq!(out.matches("# not managed: ").count(), 1, "{out}");
}

#[test]
fn the_flags_of_the_removed_ways_in_are_refused() {
    for args in [
        &["init", "--fresh"][..],
        &["init", "--observe"],
        &["init", "--non-interactive"],
        &["uninstall", "--purge"],
        &["migrate", "plan"],
    ] {
        assert!(cli::parse(args).is_err(), "{args:?}");
    }
}

#[test]
fn init_puts_this_boot_on_record_so_the_services_first_start_is_not_taken_for_a_boot() {
    // a fresh install's daemon has no boot of its own on record; without this it would load the
    // firewall and start stacks at once, on a machine that is up and running
    let s = fresh("init-boot-record");
    let (code, out) = s.moi_out(&["init", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let this_boot = s.host.read_to_string(Path::new("/proc/sys/kernel/random/boot_id")).unwrap();
    let db = cestmoi::state::StateDir::new("/var/lib/moi").open_db(s.host.as_ref()).unwrap();
    let recorded: String =
        db.conn().query_row("SELECT value FROM settings WHERE key = 'daemon.boot_id'", [], |r| r.get(0)).unwrap();
    assert_eq!(recorded, this_boot.trim());
}
