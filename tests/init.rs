//! `moi init` and `moi uninstall` (ARCHITECTURE.md § Config (Discovery)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fakes/cloudflare.rs"]
mod cloudflare;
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

/// The atlas machine before moi was ever set up on it: no `/etc/moi`, the binary just installed.
fn fresh(test: &str) -> Server {
    without(test, &[])
}

/// The same machine without `absent` as well.
fn without(test: &str, absent: &[&str]) -> Server {
    on_network(test, absent, "")
}

/// … and with these lines about its network (tests/fixtures/README.md § net) over the fixture's.
fn on_network(test: &str, absent: &[&str], net: &str) -> Server {
    let case = common::scratch(&format!("{test}-case"));
    std::fs::write(case.join("absent"), format!("/etc/moi\n{}\n", absent.join("\n"))).unwrap();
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
    let s = Server { host: fixture.clone(), fixture };
    s.host.create_dir_all(Path::new("/usr/local/bin"), 0o755).unwrap();
    s.host.write(Path::new("/usr/local/bin/moi"), b"#!moi\n", 0o755).unwrap();
    s.fixture.add_command("systemctl daemon-reload", 0, "");
    s.fixture.add_command("systemctl enable --now moi.service", 0, "");
    s.fixture.add_command("systemctl disable --now moi.service", 0, "");
    s
}

/// The scripts, cron jobs and units atlas looked after itself with: things moi did not make.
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

/// What `moi init` prints after its overview of the system: the system's name, an empty line, the
/// table of parts, an empty line.
fn after_overview(out: &str) -> &str {
    out.splitn(3, "\n\n").nth(2).unwrap_or_else(|| panic!("no overview before: {out}"))
}

fn expected(file: &str) -> std::path::PathBuf {
    common::fixture_dir("atlas").parent().unwrap().parent().unwrap().join("expected").join(file)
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
    assert_eq!(found.server, "atlas");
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

/// The SMART check is proposed only for the disks where SMART can be read: a virtual disk and a USB
/// disk whose bridge passes nothing through have none, and one whose SMART fails now would be a
/// problem from the first run on. Each is left out, and init says why.
#[test]
fn init_proposes_smart_only_where_it_can_be_read_and_says_what_it_left_out() {
    let mut build = common::server::Build::debian();
    // a hypervisor's disk, a USB disk, a disk whose SMART fails, and one that reads
    build.file("/sys/block/sda/device/vendor", "QEMU    \n").file("/sys/block/sda/device/model", "QEMU HARDDISK   \n");
    build.file("/sys/block/sdb/removable", "1\n");
    build.file("/sys/block/sdc/removable", "0\n");
    build.file("/sys/block/nvme0n1/removable", "0\n");
    let server = build.open("init-smart");
    let said = |text: &str, code: i32| {
        serde_json::json!({ "smartctl": { "messages": [{ "string": text, "severity": "error" }], "exit_status": code } })
            .to_string()
    };
    let ask = "smartctl --json -H -A -i -l selftest -n standby,3 -d";
    server.fixture.add_command(
        &format!("{ask} auto /dev/sda"),
        4,
        &serde_json::json!({ "device": { "type": "scsi" }, "smart_support": { "available": false } }).to_string(),
    );
    server.fixture.add_command(
        &format!("{ask} sat /dev/sdb"),
        2,
        &said("Read Device Identity failed: scsi error unsupported field in scsi command", 2),
    );
    server.fixture.add_command(
        &format!("{ask} auto /dev/sdc"),
        2,
        &said("Read Device Identity failed: Input/output error", 2),
    );
    server.fixture.add_command(
        &format!("{ask} nvme /dev/nvme0n1"),
        0,
        &serde_json::json!({ "smart_status": { "passed": true }, "nvme_smart_health_information_log": { "percentage_used": 3 } })
            .to_string(),
    );
    let found = init::discover(&server.host);
    assert_eq!(found.disks, [("/dev/nvme0n1".to_string(), "nvme".to_string())]);
    let left_out: Vec<(&str, &str)> = found.disks_left_out.iter().map(|(d, w)| (d.as_str(), w.as_str())).collect();
    assert_eq!(
        left_out,
        [
            ("/dev/sda", "it has no SMART (virtual disk)"),
            ("/dev/sdb", "it has no SMART (USB bridge without pass-through)"),
            ("/dev/sdc", "its SMART cannot be read now (smartctl cannot read it)"),
        ]
    );
    // the configuration holds the one disk, and says of each other one why it is not there
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["init", "--dry-run"]).unwrap(), server.host.clone(), &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("disks = [\n  { device = \"/dev/nvme0n1\", type = \"nvme\", temp_max = 70 },\n]\n# /dev/sda is not in `disks`: it has no SMART (virtual disk)\n# /dev/sdb is not in `disks`: it has no SMART (USB bridge without pass-through)\n# /dev/sdc is not in `disks`: its SMART cannot be read now (smartctl cannot read it)\n"),
        "{text}"
    );
    // and so does init itself
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["init", "--yes"]).unwrap(), server.host.clone(), &mut out).unwrap();
    let text = String::from_utf8(out).unwrap();
    assert!(text.contains("moi found on this server: 1 disk, "), "{text}");
    for (device, why) in left_out {
        assert!(flat(&text).contains(&format!("{device} is not checked for disk health (SMART): {why}.")), "{text}");
    }
}

/// A server with nothing but virtual disks, like the VM of the restore test: no disk is checked for
/// SMART, and the storage check that `init` switches on in an existing configuration says so
/// instead of reporting a problem.
#[test]
fn a_virtual_machine_without_smartctl_gets_no_smart_check_and_no_problem() {
    let mut build = common::server::Build::debian();
    build.file("/sys/block/sda/device/vendor", "QEMU    \n").file("/sys/block/sda/device/model", "QEMU HARDDISK   \n");
    build.file("/dev/sda", "");
    let server = build.open("init-virtual");
    let found = init::discover(&server.host);
    assert!(found.disks.is_empty(), "{:?}", found.disks);
    assert_eq!(found.disks_left_out, [("/dev/sda".to_string(), "it has no SMART (virtual disk)".to_string())]);
    let text = init::config_text(&found, &init::observed::Observed::default(), None);
    assert!(text.contains("disks = []\n# /dev/sda is not in `disks`: it has no SMART (virtual disk)\n"), "{text}");
    // a configuration written by hand, to which init adds the section: every disk there is, is looked at
    common::write_config(&server.fixture, "[server]\nname = \"vm\"\n\n[checks.storage]\nmounts = []\n", None);
    let mut out = Vec::new();
    let done = cli::execute(&cli::parse(&["check", "storage"]).unwrap(), server.host.clone(), &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(done.is_ok(), "{text}");
    assert!(text.contains("sda no SMART (virtual disk)"), "{text}");
}

#[test]
fn init_writes_a_configuration_takes_a_snapshot_and_starts_the_service() {
    let s = fresh("init-fresh");
    let (code, out) = s.moi(&["init", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.starts_with("atlas: Ubuntu 26.04.1 LTS, x86_64. Tested with moi.\n\n  works     Record, checks, context\n"),
        "{out}"
    );
    let lines: Vec<&str> = after_overview(&out).lines().collect();
    assert!(
        flat(after_overview(&out)).starts_with(
            "moi found on this server: 2 disks, 3 directories with data, Docker, Uptime Kuma at http://172.19.0.33:3001."
        ),
        "{out}"
    );
    let at = |start: &str| lines.iter().position(|l| l.starts_with(start)).unwrap_or_else(|| panic!("{start}\n{out}"));
    assert!(at("left open:") < at("next:") && at("next:") < at("What changed in this run"), "{out}");
    assert!(flat(&out).contains("moi monitors sync --dry-run what Uptime Kuma would be given"), "{out}");
    // at the end, every change of the run: the files written, the first snapshot, then the service
    let changes = &out[out.find("What changed in this run").unwrap()..];
    let flat = changes.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = |what: &str| flat.find(what).unwrap_or_else(|| panic!("{what}\n{changes}"));
    assert!(
        at("- /etc/moi/moi.toml: none: no such file → moi's configuration")
            < at("- /etc/moi/secrets.toml: none: no such file →"),
        "{changes}"
    );
    assert!(
        at(
            "- the history of this server in /var/lib/moi/state: none: no snapshot of this server yet → a first snapshot:"
        ) < at(
            "- the service moi.service (/etc/systemd/system/moi.service): none → enabled at boot and running: /usr/local/bin/moi daemon"
        ),
        "{changes}"
    );
    assert!(out.ends_with("`moi log` shows them again, with what made each.\n"), "{out}");

    // the configuration: exactly what discovery found, loadable, with nothing invented
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    // what discovery wrote, and after it what the groups added with their defaults: the shared network
    let (discovered, asked) = text.split_once("\n[network]\n").expect("the network group's section");
    assert_eq!(asked, "shared = \"homelab\"\n");
    common::assert_golden(&expected("atlas/init.toml"), discovered);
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
    // are the user's, bridge names and all, so the first apply changes nothing
    assert!(config.firewall.manage);
    assert_eq!(config.firewall.chains, ["INPUT", "DOCKER-USER"]);
    assert_eq!(
        s.host.read_to_string(Path::new("/etc/moi/firewall/rules4.txt")).unwrap(),
        "-A INPUT -i lo -j ACCEPT\n-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n-A DOCKER-USER -m comment --comment \"Intra-network container traffic\" -j RETURN\n-A DOCKER-USER -m comment --comment \"Swarm outbound Internet\" -j RETURN\n-A DOCKER-USER -i br-c9bdfd92fd91 -o br-c9bdfd92fd91 -j ACCEPT\n-A DOCKER-USER -s 192.168.7.0/24 -o br-c9bdfd92fd91 -j ACCEPT\n-A DOCKER-USER -i br-+ -o eno1 -m comment --comment \"Docker outbound Internet (all bridges)\" -j ACCEPT\n-A DOCKER-USER -i docker0 -o eno1 -m comment --comment \"Docker default bridge outbound Internet\" -j ACCEPT\n-A DOCKER-USER -j DROP\n"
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
            "network",
            "snapshot",
            "stacks",
            "firewall",
            "boot",
            "verify"
        ]
    );
}

#[test]
fn what_init_writes_agrees_with_the_hand_written_atlas_configuration() {
    let s = fresh("init-equivalent");
    assert_eq!(s.moi(&["init", "--yes"]).0, 0);
    let generated = s.config();
    // the real deployment's configuration, on the same machine
    let overlay = common::scratch("init-equivalent-example");
    let host: Arc<dyn Host> =
        Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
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
    // everything init proposes to protect or to declare replaceable, the user dealt with one way or the other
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
    let before = host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let (code, out) = {
        let mut out = Vec::new();
        let code = cli::execute(&cli::parse(&["init"]).unwrap(), host.clone(), &mut out).map_or(1, |()| 0);
        (code, String::from_utf8(out).unwrap())
    };
    assert_eq!(code, 0, "{out}");
    assert!(after_overview(&out).starts_with("/etc/moi/moi.toml is there. Each group of it"), "{out}");
    // nothing the machine shows is missing from the user's file, and the file is as it was
    assert!(out.contains("  ✓ The server [server]: "), "{out}");
    assert!(!out.contains("is not checked") && !out.contains(" is off (["), "{out}");
    assert_eq!(host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap(), before);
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
    assert!(after_overview(&out).starts_with("/etc/moi/moi.toml is there. Each group of it"), "{out}");
    for line in [
        // each group once in the overview, and in its step all it lacks
        "  • The server [server]: the disk",
        "  to do: the disk /dev/sda is not checked for health (SMART)\n  to do: the mount /mnt/storage is not watched for space\n  to do: containers run here, and the check that they keep running is off ([checks.services])",
        "  to do: nothing on this server is backed up",
        "  to do: whether you have a domain for names reached from outside your home (none is set)",
        // nobody is at a terminal: what was not asked is said, with how to go on
        "left open:",
        "  no Docker network is chosen for your proxy and apps to share, so no app gets a name at home: `moi init network` at a terminal asks which",
        "  whether you have a domain for names reached from outside: `moi init domain` at a terminal, or `--domain example.com` (`--domain none` for none)",
    ] {
        assert!(flat(&out).contains(&flat(line)), "missing {line:?} in:\n{out}");
    }
    assert_eq!(out.matches("[domain]:").count(), 1, "the group is listed once:\n{out}");
    // the configuration is the user's and stays; the service it never had is installed for it
    assert!(
        flat(&out).contains("- the service moi.service (/etc/systemd/system/moi.service): none → enabled at boot"),
        "{out}"
    );
    assert!(s.host.exists(Path::new("/etc/systemd/system/moi.service")));
    assert_eq!(s.systemctl(), ["systemctl daemon-reload", "systemctl enable --now moi.service"]);
    assert!(
        s.host.exists(Path::new("/var/lib/moi/state/snapshot/meta/hostname")),
        "with a first snapshot for the daemon to find"
    );
    // again: nothing more to do
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("the service moi.service"), "{out}");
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

/// A path declared as data that can be had again without a reason: `moi data` names the whole
/// command that gives it one, and `moi init` writes the reason it finds, as a first run does.
#[test]
fn a_declared_path_without_a_reason_is_given_the_one_init_finds() {
    let s = fresh("init-reason");
    s.host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    let mine = "[server]\nname = \"atlas\"\n\n[data]\nfungible = [\"/mnt/storage/media\"]\n";
    s.host.write(Path::new("/etc/moi/moi.toml"), mine.as_bytes(), 0o644).unwrap();
    let (_, list) = s.moi(&["data"]);
    assert!(
        list.contains("no reason given (`moi data fungible /mnt/storage/media --why \"…\"` gives it one)"),
        "{list}"
    );
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    let why = "a container mounts it, and `media` in its path says media or downloads, which can be had again";
    assert!(
        flat(&out).contains(&flat(&format!("why /mnt/storage/media is data that can be had again: no reason → {why}"))),
        "{out}"
    );
    let (_, list) = s.moi(&["data"]);
    assert!(list.contains(why) && !list.contains("no reason given"), "{list}");
}

/// `systemctl show` for moi's unit, as `init::daemon` asks it.
const SHOW_MOI: &str = "systemctl show moi.service --property=LoadState,ActiveState,InactiveEnterTimestamp";

/// A server init ran on before, whose service is installed: `moi init` again.
fn installed(test: &str) -> Server {
    let s = fresh(test);
    s.host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    s.host.write(Path::new("/etc/moi/moi.toml"), b"[checks.resources]\n", 0o644).unwrap();
    assert_eq!(s.moi(&["init"]).0, 0);
    s
}

#[test]
fn init_ends_with_the_daemon_running_unless_it_is_masked_or_told_not_to_start_it() {
    // stopped since an earlier day: init starts it and says what that changes
    let s = installed("init-daemon-stopped");
    s.fixture.add_command(
        SHOW_MOI,
        0,
        "LoadState=loaded\nActiveState=inactive\nInactiveEnterTimestamp=Tue 2026-12-08 23:37:01 UTC\n",
    );
    s.fixture.add_command("systemctl start moi.service", 0, "");
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.systemctl().contains(&"systemctl start moi.service".to_string()), "{:?}", s.systemctl());
    assert!(
        flat(&out).contains(
            "moi's daemon was stopped since 2026-12-08 23:37 UTC; it runs again: checks report to Uptime Kuma from now on."
        ),
        "{out}"
    );
    assert!(flat(&out).contains("moi's daemon (moi.service)"), "the change is shown: {out}");
    // the overview it starts with says so, and what it means
    assert!(
        flat(&out).contains(
            "moi's daemon is stopped since 2026-12-08 23:37 UTC: nothing reports to Uptime Kuma, and no backups run"
        ),
        "{out}"
    );

    // --no-start: stays stopped, and init says what stays undone
    let s = installed("init-daemon-no-start");
    s.fixture.add_command(SHOW_MOI, 0, "LoadState=loaded\nActiveState=failed\nInactiveEnterTimestamp=\n");
    let (code, out) = s.moi(&["init", "--no-start"]);
    assert_eq!(code, 0, "{out}");
    assert!(!s.systemctl().contains(&"systemctl start moi.service".to_string()), "{:?}", s.systemctl());
    assert!(
        flat(&out).contains("moi's daemon stays stopped, as --no-start said: nothing reports to Uptime Kuma, and no backups run. `moi init` without --no-start starts it"),
        "{out}"
    );

    // masked: the user's choice, never started
    let s = installed("init-daemon-masked");
    s.fixture.add_command(SHOW_MOI, 0, "LoadState=masked\nActiveState=inactive\n");
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(!s.systemctl().contains(&"systemctl start moi.service".to_string()), "{:?}", s.systemctl());
    // nobody at a terminal to ask: it stays masked, and the way to the question is named
    assert!(
        flat(&out).contains("moi's daemon is masked, so it stays stopped: nothing reports to Uptime Kuma, and no backups run. `moi init` at a terminal asks whether to start it"),
        "{out}"
    );
    assert!(!out.contains("sudo"), "{out}");

    // running: nothing to say
    let s = installed("init-daemon-runs");
    s.fixture.add_command(SHOW_MOI, 0, "LoadState=loaded\nActiveState=active\n");
    let (_, out) = s.moi(&["init"]);
    assert!(!out.contains("moi's daemon"), "{out}");
}

#[test]
fn a_cleanup_that_did_not_run_is_said_in_one_sentence_with_the_command_that_runs_it_later() {
    // nobody at a terminal: what still works is not asked about, and the run leaves it open with who asks
    let s = installed("init-cleanup-said");
    let (code, out) = s.moi(&["init", "cleanup"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        flat(&out).contains("7 things are left over on this server, nobody's, and still work: `moi doctor` at a terminal asks whether each stays"),
        "{out}"
    );
    // without the binary where a service can start it, the cleanup does not run, and that is why
    let other = fresh("init-cleanup-no-binary");
    other.host.remove_file(Path::new("/usr/local/bin/moi")).unwrap();
    other.host.create_dir_all(Path::new("/etc/moi"), 0o755).unwrap();
    other.host.write(Path::new("/etc/moi/moi.toml"), b"[checks.resources]\n", 0o644).unwrap();
    let (code, out) = other.moi(&["init", "cleanup"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        flat(&out).contains("The cleanup: moi is not installed where a service can start it, so the cleanup did not run: `moi clean` once it is."),
        "{out}"
    );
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
    // the fixture keeps a moi.toml for the configuration's tests: this is init on a server without one
    let config = Path::new("/etc/moi/moi.toml");
    s.host.write(config, b"", 0o600).unwrap();
    s.host.remove_file(config).unwrap();
    assert!(!s.host.exists(config));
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
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let s = Server { host: fixture.clone(), fixture };
    s.fixture.add_command("systemctl daemon-reload", 0, "");
    s.fixture.add_command("systemctl disable --now moi.service", 0, "");
    // moi as it is after a while: unit, state, the context copy and the pointer it maintains
    s.host.write(Path::new(init::UNIT_PATH), init::unit_text("/usr/bin/moi").as_bytes(), 0o644).unwrap();
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert!(s.host.exists(Path::new("/home/alex/SERVER_CONTEXT.md")));
    let pointer = s.host.read_to_string(Path::new("/home/alex/.claude/CLAUDE.md")).unwrap();
    assert!(pointer.contains("moi:begin"));

    // nobody answers (no terminal): nothing is asked, and the history and the archive are kept
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked().is_empty(), "{:#?}", s.fixture.asked());
    // what moi removed of its own is in the summary, each with what it was
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains(
            "- the service moi.service (/etc/systemd/system/moi.service): enabled at boot and running → gone;"
        ),
        "{out}"
    );
    assert!(
        flat.contains("- the copy of CONTEXT.md /home/alex/SERVER_CONTEXT.md: kept current by moi → gone;"),
        "{out}"
    );
    assert!(
        out.contains("kept: /etc/moi (your configuration and secrets)\nkept: /var/lib/moi (history and archive)\n"),
        "{out}"
    );
    assert!(out.contains("Nothing moi did not make was touched.\n\nWhat changed in this run"), "{out}");
    assert_eq!(s.systemctl(), ["systemctl disable --now moi.service", "systemctl daemon-reload"]);
    assert!(!s.host.exists(Path::new(init::UNIT_PATH)) && !s.host.exists(Path::new("/home/alex/SERVER_CONTEXT.md")));
    assert!(
        !s.host.read_to_string(Path::new("/home/alex/.claude/CLAUDE.md")).is_ok_and(|text| text.contains("moi:begin")),
        "the pointer block is gone"
    );
    assert!(s.host.exists(Path::new("/var/lib/moi/moi.db")) && s.host.exists(Path::new("/etc/moi/moi.toml")));
    assert!(s.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")), "nothing was touched in Docker");
    // a second time there is nothing left to remove
    assert!(s.moi(&["uninstall"]).1.starts_with("moi was not installed here: nothing was removed.\n"));

    // they are deleted only for someone who names the server
    for answer in ["", "yes", "ATLAS"] {
        s.fixture.answer(answer);
        let (code, out) = s.moi(&["uninstall"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.contains("kept: /var/lib/moi (history and archive)\n"), "{out}");
        assert!(s.host.exists(Path::new("/var/lib/moi/moi.db")));
    }
    s.fixture.answer("atlas");
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("deleted /var/lib/moi (moi's history and archive)\n") && !out.contains("kept: /var/lib/moi"),
        "{out}"
    );
    assert!(!s.host.exists(Path::new("/var/lib/moi")));
    assert!(s.host.exists(Path::new("/etc/moi/moi.toml")), "the configuration is the user's either way");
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
    assert!(after_overview(&out).starts_with("/etc/moi/moi.toml would be:\n\n# moi.toml"), "{out}");
    assert!(
        out.contains(
            "\nwould change /etc/moi/firewall/rules4.txt: none: no such file → the firewall's rules as they are now"
        ),
        "{out}"
    );
    assert!(
        out.contains("\nwould change /etc/systemd/system/moi.service: none: no such file → enabled and running;"),
        "{out}"
    );
    assert!(!s.host.exists(Path::new("/etc/moi")) && !s.host.exists(Path::new("/var/lib/moi/state")));
    assert!(s.systemctl().is_empty() && s.fixture.asked().is_empty(), "nothing asked, nothing started");
    let (text, files) = dry_run(&s);
    assert_eq!(files, ["/etc/moi/firewall/rules4.txt", "/etc/moi/firewall/rules6.txt"]);
    // it is the configuration `moi init` then writes
    common::assert_golden(&expected("atlas/init.toml"), &text);
}

/// With moi.toml there and every group set up, the dry run shows the groups and what a run would ask:
/// a whole new file would read as if the user's were replaced.
#[test]
fn a_dry_run_on_a_set_up_server_shows_the_groups_and_what_a_run_would_ask_never_a_new_file() {
    let s = fresh("init-dry-run-again");
    assert_eq!(s.moi(&["init", "--yes", "--backup-dir", "/mnt/storage/backups"]).0, 0);
    let before = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let asked = s.fixture.asked().len();
    let (code, out) = s.moi_out(&["init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("would be:") && !out.contains("[capture]"), "{out}");
    assert!(out.contains("/etc/moi/moi.toml is there, and `moi init` never writes over it. Each group of it"), "{out}");
    assert!(
        out.contains("a run would ask about") || out.contains("Nothing to do: a run would change nothing."),
        "{out}"
    );
    // the groups it would ask about are the ones the real run names as missing
    let (_, json) = s.moi_out(&["--json", "init", "--dry-run"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let would: Vec<String> =
        v["would_ask"].as_array().unwrap().iter().map(|k| k.as_str().unwrap().to_string()).collect();
    for key in &would {
        assert!(!v["groups"][key]["missing"].as_array().unwrap().is_empty(), "{key}: {json}");
        assert!(out.contains(&format!("(moi init {key})")), "{key}: {out}");
    }
    assert_eq!(s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap(), before, "nothing written");
    assert_eq!(s.fixture.asked().len(), asked, "nothing asked");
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
    assert_eq!(http.len(), 16, "{http:?}");
    for probe in [
        ("jellyfin", "jellyfin", "8096/health"),
        ("sonarr", "sonarr", "8989/ping"),
        ("outline", "outline", "3000/_health"),
        // the page of an app with several containers
        ("supabase-studio", "supabase-studio", "3000/api/platform/profile"),
        // in gluetun's network: asked at gluetun's address
        ("sabnzbd", "gluetun", "8080/api?mode=version"),
    ] {
        assert!(http.contains(&probe), "{probe:?} not in {http:?}");
    }
    // Homepage is asked under the name it answers to
    let homepage = config.checks.services.http.iter().find(|h| h.name == "homepage").unwrap();
    assert_eq!(homepage.host.as_deref(), Some("home"));
    assert!(config.checks.services.http.iter().all(|h| h.host.is_none() || h.name == "homepage"));
    // AdGuard Home, on the host's network, was not found on the ports it is usually on: a comment
    assert!(!http.iter().any(|(name, ..)| *name == "adguard"));
    assert!(text.contains(ADGUARD_NOT_FOUND), "{text}");
    assert!(!http.iter().any(|(name, ..)| ["gluetun", "dokploy-traefik", "supabase-db", "glances"].contains(name)));
    assert_eq!(config.checks.services.exec.len(), 4);
    let docker = cestmoi::docker::Docker::new(s.host.clone());
    // the public names are Traefik's routers, read on every run
    assert!(config.checks.edge.public_urls.is_traefik());
    assert!(!cestmoi::traefik::derive(&s.host, &docker, &config.checks.edge, &config.routes.ending).urls.is_empty());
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
            "http = [        # an app moi knows, at its own port and health address, if it answered there just now; another container Traefik routes to, at its first exposed port\n  { name = \"web\", target = \"web\", path = \"8080/\" },\n]\nexec = [\n  { name = \"db\", container = \"db\", cmd = \"pg_isready -q\" },        # a database container\n]\n"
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
    let file = common::fixture_dir("atlas").join(format!("docker/containers/{id}/json.json"));
    let mut qbittorrent: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    assert_eq!(qbittorrent["Name"], "/qbittorrent");
    qbittorrent["Config"]["Env"].as_array_mut().unwrap().push("WEBUI_PORT=8081".into());
    s.fixture.set_docker(&format!("/containers/{id}/json"), &qbittorrent.to_string());
    let found = init::discover(&s.host);
    let has = |line: &str| found.http_examples.iter().any(|e| e == line);
    assert!(has(r#"{ name = "qbittorrent", target = "gluetun", path = "8081/" }"#), "{:?}", found.http_examples);
    assert!(has(r#"{ name = "sabnzbd", target = "gluetun", path = "8080/api?mode=version" }"#));
    assert_eq!(found.known.get("qbittorrent").map(|k| (k.app, k.port)), Some(("qBittorrent", 8081)));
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

/// An HTTP answer.
fn says(status: &str, body: &str) -> cestmoi::host::HttpHandler {
    let answer = format!("HTTP/1.1 {status}\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
    Arc::new(move |_, _| answer.clone())
}

/// AdGuard Home's login page, as far as moi looks at it.
const LOGIN: &str = "<!doctype html><html lang=\"en\"><head><title>Login</title></head><body></body></html>";
const ADGUARD_NOT_FOUND: &str = "  # { name = \"adguard\", target = \"localhost\", path = \"80/login.html\" },        # AdGuard Home: its page was not found on port 80, 3000 or 8080; put its port in and uncomment\n";
const PORT_QUESTION: &str = "The port of AdGuard Home's web page";
/// What `init` says about the apps that did not answer, before their list.
const UNANSWERED: &str = "These apps did not answer when moi asked them just now, so moi does not ask them whether they are well yet (their lines in [checks.services] of /etc/moi/moi.toml start with #; remove the # once they answer):\n";

/// A question as it reads, however it is wrapped.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// A container of the atlas fixture, as Docker shows it: its id and what `inspect` says.
fn container(name: &str) -> (String, serde_json::Value) {
    let dir = common::fixture_dir("atlas").join("docker/containers");
    for entry in std::fs::read_dir(dir).unwrap() {
        let entry = entry.unwrap();
        let Ok(raw) = std::fs::read(entry.path().join("json.json")) else { continue };
        let inspect: serde_json::Value = serde_json::from_slice(&raw).unwrap();
        if inspect["Name"] == format!("/{name}") {
            return (entry.file_name().to_string_lossy().into_owned(), inspect);
        }
    }
    panic!("no container {name} in the fixture");
}

#[test]
fn adguards_port_is_read_from_its_own_configuration() {
    let s = fresh("init-adguard-file");
    // as AdGuard Home 1.0 writes it, in the directory the container mounts at /opt/adguardhome/conf
    let conf = Path::new("/opt/services/adguard/conf");
    s.host.create_dir_all(conf, 0o755).unwrap();
    let yaml = "http:\n  doh:\n    routes:\n      - GET /dns-query\n    insecure_enabled: false\n  pprof:\n    port: 6060\n    enabled: false\n  address: 0.0.0.0:8085\n  session_ttl: 30d\nusers:\n  - name: admin\n    password: FAKEhash\ndns:\n  port: 53\nschema_version: 35\n";
    s.host.write(&conf.join("AdGuardHome.yaml"), yaml.as_bytes(), 0o600).unwrap();
    let found = init::discover(&s.host);
    let adguard = &found.known["adguard"];
    assert_eq!((adguard.port, adguard.port_guessed, adguard.target.as_str()), (8085, false, "localhost"));
    // the port is known, but the probe runs only if the page answers there: the fixture's 8085 has `/`, no login page
    let (text, _) = dry_run(&s);
    assert!(
        text.contains("  # { name = \"adguard\", target = \"localhost\", path = \"8085/login.html\" },        # AdGuard Home: HTTP 404 on port 8085 during init; uncomment when it answers\n"),
        "{text}"
    );
    s.fixture.set_http_at("127.0.0.1:8085", says("200 OK", LOGIN));
    let (text, _) = dry_run(&s);
    assert!(
        text.contains(
            "  { name = \"adguard\", target = \"localhost\", path = \"8085/login.html\" },        # AdGuard Home\n"
        ),
        "{text}"
    );
    // a file that does not say: the port is a guess again
    s.host.write(&conf.join("AdGuardHome.yaml"), b"http:\n  session_ttl: 30d\n", 0o600).unwrap();
    assert!(init::discover(&s.host).known["adguard"].port_guessed);
}

#[test]
fn without_its_configuration_adguard_is_looked_for_on_the_ports_it_is_usually_on() {
    let s = fresh("init-adguard-ports");
    // 80 is the reverse proxy here (404), 8080 another program's page, 3000 AdGuard Home's login page
    s.fixture.set_http_at("127.0.0.1:8080", says("200 OK", "<html><head><title>Something else</title></head></html>"));
    let (text, _) = dry_run(&s);
    assert!(text.contains(ADGUARD_NOT_FOUND), "a page that is not AdGuard's is not taken:\n{text}");
    s.fixture.set_http_at("127.0.0.1:3000", says("200 OK", LOGIN));
    let (text, _) = dry_run(&s);
    assert!(
        text.contains(
            "  { name = \"adguard\", target = \"localhost\", path = \"3000/login.html\" },        # AdGuard Home\n"
        ),
        "{text}"
    );
    assert!(s.fixture.asked().is_empty());
}

#[test]
fn init_asks_for_adguards_port_checks_the_answer_and_asks_again_with_the_reason() {
    let s = fresh("init-adguard-ask");
    s.fixture.set_http_at("127.0.0.1:8085", says("200 OK", LOGIN));
    s.fixture.set_http_at("127.0.0.1:9000", says("200 OK", "<html><head><title>Something else</title></head></html>"));
    for line in ["nine", "9000", "9999", "8085"] {
        s.fixture.answer(line);
    }
    // three tries, like every question that is checked: the fourth answer is never asked for
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    let asked: Vec<String> =
        s.fixture.asked().into_iter().filter(|q| q.contains(PORT_QUESTION)).map(|q| flat(&q)).collect();
    assert_eq!(asked.len(), 3, "{asked:#?}");
    assert!(asked[0].contains("Now: AdGuard Home runs in the container localhost. Whoever sets it up chooses the port of its page, nothing on this server says which, and it was not on port 80, 3000 or 8080."), "{asked:#?}");
    assert!(asked[1].contains("Now: that is not it: nine is not a port."), "{asked:#?}");
    assert!(asked[2].contains("Now: that is not it: port 9000 does not show AdGuard Home's page."), "{asked:#?}");
    assert!(asked.iter().all(|q| q.ends_with("Port:")), "{asked:#?}");
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(text.contains(ADGUARD_NOT_FOUND), "{text}");
    assert!(
        flat(&out).contains(&flat(&format!(
            "{UNANSWERED}  adguard (AdGuard Home): its page was not found on port 80, 3000 or 8080\n"
        ))),
        "{out}"
    );

    // a right answer after a wrong one is taken
    let s = fresh("init-adguard-ask-right");
    s.fixture.set_http_at("127.0.0.1:8085", says("200 OK", LOGIN));
    s.fixture.answer("9999");
    s.fixture.answer("8085");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    let asked: Vec<String> =
        s.fixture.asked().into_iter().filter(|q| q.contains(PORT_QUESTION)).map(|q| flat(&q)).collect();
    assert_eq!(asked.len(), 2, "{asked:#?}");
    assert!(asked[1].contains("Now: that is not it: no answer on port 9999."), "{asked:#?}");
    let adguard = s.config().checks.services.http.into_iter().find(|h| h.name == "adguard").unwrap();
    assert_eq!((adguard.target.as_str(), adguard.path.as_str()), ("localhost", "8085/login.html"));
    assert!(!flat(&out).contains(&flat(UNANSWERED)), "{out}");
}

#[test]
fn with_yes_a_dry_run_or_nobody_at_the_terminal_the_port_is_not_asked_for_and_the_probe_is_a_comment() {
    // --yes
    let s = fresh("init-adguard-yes");
    let (code, out) = s.moi(&["init", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked().is_empty());
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(text.contains(ADGUARD_NOT_FOUND), "{text}");
    assert!(
        flat(&out).contains(&flat(&format!(
            "{UNANSWERED}  adguard (AdGuard Home): its page was not found on port 80, 3000 or 8080"
        ))),
        "{out}"
    );
    // a dry run, which says it in `--json` too
    let s = fresh("init-adguard-dry");
    let (code, out) = s.moi_out(&["--json", "init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert!(doc["config"].as_str().unwrap().contains(ADGUARD_NOT_FOUND));
    assert_eq!(
        doc["unanswered"],
        serde_json::json!(["adguard (AdGuard Home): its page was not found on port 80, 3000 or 8080"])
    );
    assert!(s.fixture.asked().is_empty());
    // nobody at the terminal: not asked, and the comment
    let s = fresh("init-adguard-nobody");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.fixture.asked().iter().filter(|q| q.contains(PORT_QUESTION)).count(), 0);
    assert!(s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap().contains(ADGUARD_NOT_FOUND));
}

#[test]
fn homepage_is_asked_under_a_host_it_allows_by_init_and_by_the_check() {
    // Homepage as the real one behaves (v2.9.1): `localhost:<port>` and what its variable lists, `*` for all
    let homepage = |test: &str, allowed: Option<&str>| {
        let s = fresh(test);
        let (id, mut inspect) = container("homepage");
        let env = inspect["Config"]["Env"].as_array_mut().unwrap();
        env.retain(|e| !e.as_str().unwrap().starts_with("HOMEPAGE_ALLOWED_HOSTS="));
        if let Some(allowed) = allowed {
            env.push(format!("HOMEPAGE_ALLOWED_HOSTS={allowed}").into());
        }
        s.fixture.set_docker(&format!("/containers/{id}/json"), &inspect.to_string());
        let hosts: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
        let (seen, allowed) = (hosts.clone(), allowed.unwrap_or_default().to_string());
        s.fixture.set_http_at(
            "172.19.0.14:3000",
            Arc::new(move |_, raw| {
                let request = String::from_utf8_lossy(raw);
                let host = request.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap_or_default().to_string();
                let ok = host == "localhost:3000" || allowed.split(',').any(|a| a.trim() == host || a.trim() == "*");
                seen.lock().unwrap().push(host);
                if ok {
                    b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nup".to_vec()
                } else {
                    b"HTTP/1.1 400 Bad Request\r\nContent-Length: 2\r\n\r\n{}".to_vec()
                }
            }),
        );
        (s, hosts)
    };
    let line = |text: &str| text.lines().find(|l| l.contains("name = \"homepage\"")).unwrap().to_string();
    // unset: only `localhost:<port>`
    let (s, hosts) = homepage("init-homepage-unset", None);
    let (text, _) = dry_run(&s);
    assert_eq!(
        line(&text),
        "  { name = \"homepage\", target = \"homepage\", path = \"3000/api/healthcheck\", host = \"localhost:3000\" },        # Homepage"
    );
    assert_eq!(*hosts.lock().unwrap(), ["localhost:3000"]);
    // … and the check sends what the probe says: the messages are the ones of any app
    hosts.lock().unwrap().clear();
    common::write_config(
        &s.fixture,
        "[checks.services]\nhttp = [\n  { name = \"homepage\", target = \"homepage\", path = \"3000/api/healthcheck\", host = \"localhost:3000\" },\n  { name = \"homepage-bare\", target = \"homepage\", path = \"3000/api/healthcheck\" },\n]\n",
        None,
    );
    let config = s.config();
    assert_eq!(config.checks.services.http[0].host.as_deref(), Some("localhost:3000"));
    assert_eq!(config.checks.services.http[1].host, None);
    let (_, out) = s.moi(&["check", "services"]);
    hosts.lock().unwrap().sort();
    assert_eq!(*hosts.lock().unwrap(), ["172.19.0.14:3000", "localhost:3000"], "{out}");
    assert!(!out.contains("homepage"), "a refusal below 500 is an answer to the check, as before: {out}");

    // set: the first name it lists
    let (s, hosts) = homepage("init-homepage-set", Some("books.example.com, home.example.com:8443"));
    let (text, _) = dry_run(&s);
    assert_eq!(
        line(&text),
        "  { name = \"homepage\", target = \"homepage\", path = \"3000/api/healthcheck\", host = \"books.example.com\" },        # Homepage"
    );
    assert_eq!(*hosts.lock().unwrap(), ["books.example.com"]);
    // `*`: every name, so the address will do
    let (s, hosts) = homepage("init-homepage-star", Some("*"));
    let (text, _) = dry_run(&s);
    assert_eq!(
        line(&text),
        "  { name = \"homepage\", target = \"homepage\", path = \"3000/api/healthcheck\" },        # Homepage"
    );
    assert_eq!(*hosts.lock().unwrap(), ["172.19.0.14:3000"]);
}

#[test]
fn a_probe_of_the_table_runs_only_if_the_app_answered_it_during_init() {
    // Jellyfin answers 503, Sonarr's port is closed, what lives in gluetun's network does not answer
    let s = on_network("init-unanswered", &[], "tcp 172.19.0.37:8989 refused\ntcp 172.19.0.34:8080 timeout\n");
    s.fixture.set_http_at("172.19.0.36:8096", says("503 Service Unavailable", "Unhealthy"));
    let (code, out) = s.moi(&["init", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let text = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    for comment in [
        "  # { name = \"jellyfin\", target = \"jellyfin\", path = \"8096/health\" },        # Jellyfin: HTTP 503 on port 8096 during init; uncomment when it answers\n",
        "  # { name = \"sonarr\", target = \"sonarr\", path = \"8989/ping\" },        # Sonarr: no answer on port 8989 during init; uncomment when it answers\n",
        "  # { name = \"qbittorrent\", target = \"gluetun\", path = \"8080/\" },        # qBittorrent: no answer on port 8080 during init; uncomment when it answers\n",
        "  # { name = \"sabnzbd\", target = \"gluetun\", path = \"8080/api?mode=version\" },        # SABnzbd: no answer on port 8080 during init; uncomment when it answers\n",
    ] {
        assert!(text.contains(comment), "{comment} not in:\n{text}");
    }
    // the others run, the database probes too, and what was written is a configuration
    assert!(text.contains("  { name = \"radarr\", target = \"radarr\", path = \"7878/ping\" },        # Radarr\n"));
    let config = s.config();
    let names: Vec<&str> = config.checks.services.http.iter().map(|h| h.name.as_str()).collect();
    assert_eq!(names.len(), 12, "{names:?}");
    assert!(!names.iter().any(|n| ["jellyfin", "sonarr", "qbittorrent", "sabnzbd", "adguard"].contains(n)));
    assert_eq!(config.checks.services.exec.len(), 4);
    // init says which, and why
    assert!(
        flat(&out).contains(&flat(&format!(
            "{UNANSWERED}  adguard (AdGuard Home): its page was not found on port 80, 3000 or 8080\n  qbittorrent (qBittorrent): no answer on port 8080\n  sabnzbd (SABnzbd): no answer on port 8080\n  jellyfin (Jellyfin): HTTP 503 on port 8096\n  sonarr (Sonarr): no answer on port 8989"
        ))),
        "{out}"
    );
    // the rule for gluetun's network names its containers, not probes that do not run
    assert!(text.contains("when = { failing = [\"gluetun\", \"qbittorrent\", \"sabnzbd\"] }"), "{text}");
}

#[test]
fn the_kuma_login_is_asked_for_tried_and_stored() {
    let s = fresh("init-login");
    let kuma = FakeKuma::new("2.0.2", "admin", "FAKE-kuma-pw");
    kuma.serve(&s.fixture);
    // the first question is AdGuard Home's port, which nothing on this network shows: Enter; then the
    // groups before Uptime Kuma's: how the user hears of gluetun-stack's repairs (Enter: only when one
    // does not fix it), the shared network (yes), the ending of names and the public domain (Enter,
    // Enter) and where backups go (none for now); the Uptime Kuma that runs publishes no port, so
    // whether moi's own replaces it comes first (no)
    s.fixture.answer("");
    s.fixture.answer("");
    s.fixture.answer("y");
    s.fixture.answer("");
    s.fixture.answer("");
    s.fixture.answer("no");
    s.fixture.answer("n");
    s.fixture.answer("admin");
    s.fixture.answer("FAKE-kuma-pw");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    let secret = s.fixture.asked_secret();
    assert!(
        secret.len() == 1 && secret[0].trim_end().ends_with("Uptime Kuma password: (not shown as you type)"),
        "{:#?}\n{out}",
        s.fixture.asked()
    );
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
    // as above: AdGuard Home's port, gluetun-stack's repairs, the shared network, the ending, the
    // public domain and where backups go, and a no to moi's own Uptime Kuma in the place of this one
    s.fixture.answer("");
    s.fixture.answer("");
    s.fixture.answer("y");
    s.fixture.answer("");
    s.fixture.answer("");
    s.fixture.answer("no");
    s.fixture.answer("n");
    s.fixture.answer("admin");
    s.fixture.answer("FAKE-wrong");
    s.fixture.answer("");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        s.fixture.asked().iter().any(|q| flat(q).contains("Now: the last one does not work: ")),
        "{:?}",
        s.fixture.asked()
    );
    assert!(s.config().monitors.kuma.username.is_none());
}

#[test]
fn a_chain_that_holds_dockers_rules_is_left_to_docker_and_the_owners_rules_are_kept_whole() {
    let s = fresh("init-forward");
    // the live rules, with a rule of the user's in FORWARD next to Docker's
    let save = std::fs::read_to_string(common::fixture_dir("atlas").join("commands/b5bc9739cc304ad9.out"))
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

#[test]
fn a_firewall_that_already_runs_is_left_in_charge_and_no_rules_files_are_written() {
    // the same server, with firewalld running: the live chains are firewalld's, not the user's
    let s = fresh("init-firewalld");
    s.host.create_dir_all(Path::new("/usr/bin"), 0o755).unwrap();
    s.host.write(Path::new("/usr/bin/firewall-cmd"), b"", 0o755).unwrap();
    s.fixture.add_command("firewall-cmd --state", 0, "running\n");
    let (text, files) = dry_run(&s);
    assert!(
        text.contains("[firewall]\n# firewalld runs here and is in charge of the firewall: moi leaves its rules alone\n# and opens what it needs in it (`moi firewall status`; `moi firewall open` with the port).\nmanage = false\n"),
        "{text}"
    );
    assert!(!text.contains("rules_v4") && !text.contains("chains ="), "{text}");
    assert_eq!(files, Vec::<String>::new(), "no rules files");
    // and it is a configuration this moi reads
    let (code, out) = s.moi_out(&["init", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("rules4.txt"), "{out}");
}

/// A group named on the command line is asked again, as if typed at the prompt; the commands moi
/// gives out (`moi init beszel`, `moi init domain`, …) are what the user types.
#[test]
fn a_group_named_on_the_command_line_is_asked_and_an_unknown_one_is_refused() {
    let s = fresh("init-named-group");
    assert_eq!(s.moi(&["init", "--yes"]).0, 0);
    let (code, out) = s.moi(&["init", "--yes", "beszel", "domain"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = s.moi(&["init", "dns"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("`dns` is not a group of moi init, so nothing was asked. The groups:\n  server: "), "{out}");
    assert!(out.contains("\n  domain: what names at home end in"), "{out}");
}

/// How `moi init` looks (spec § 3.6): each group a step with its header and its closing line, the
/// short overview of a later run, at 40 and at 100 columns, without colour and with it (escapes
/// written as markers, so that the golden can be read).
#[test]
fn init_looks_like_its_goldens_at_40_and_100_columns_with_and_without_colour() {
    use cestmoi::talk::{self, Look};
    for width in [40, 100] {
        for color in [false, true] {
            let _look = talk::look_as(Look { width, color });
            let s = fresh(&format!("init-look-{width}-{color}"));
            let (code, first) = s.moi(&["init", "--yes"]);
            assert_eq!(code, 0, "{first}");
            let (code, again) = s.moi(&["init", "--yes"]);
            assert_eq!(code, 0, "{again}");
            let text = talk::markers(&format!("$ moi init --yes\n{first}\n$ moi init --yes\n{again}"));
            let name = format!("init-look/{width}-{}.txt", if color { "color" } else { "no-color" });
            common::assert_golden(&expected(&name), &text);
        }
    }
}

/// atlas as it is set up (its own moi.toml, backups going to R2 behind the guard), with public names in
/// example.com and moi's Cloudflare token stored, at a fake Cloudflare where the token lacks one
/// permission the names need (Access: Organizations) and one the buckets need (R2 Storage).
fn lacking_two(test: &str) -> Server {
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch(test)).unwrap(),
    );
    let s = Server { host: fixture.clone(), fixture };
    let api = cloudflare::FakeCloudflare::new();
    api.serve(&s.fixture);
    api.state().lacks = vec!["access_org", "r2"];
    let append = |path: &str, text: &str| {
        let before = s.host.read_to_string(Path::new(path)).unwrap();
        s.host.write(Path::new(path), format!("{before}{text}").as_bytes(), 0o600).unwrap();
    };
    append(
        "/etc/moi/moi.toml",
        "\n[cloudflare]\ndomain = \"example.com\"\napi_token = \"secret:cloudflare_api_token\"\n",
    );
    append("/etc/moi/secrets.toml", &format!("cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN));
    for command in ["systemctl daemon-reload", "systemctl enable --now moi.service"] {
        s.fixture.add_command(command, 0, "");
    }
    s
}

/// The questions for the token a run asked, each flattened.
fn token_questions(s: &Server) -> Vec<String> {
    s.fixture.asked_secret().iter().filter(|q| q.contains("Cloudflare API token")).map(|q| flat(q)).collect()
}

const ACCESS_ROW: &str = "- Account · Access: Organizations, Identity Providers, and Groups · Edit";
const R2_ROW: &str = "- Account · Workers R2 Storage · Edit";

/// Fix 4: the token is tested first, for what the run needs; a full run asks once, for both
/// permissions; `init domain` only for the domain's, `init r2` only for R2's.
#[test]
fn the_token_is_asked_for_once_with_exactly_what_the_run_needs() {
    let s = lacking_two("init-token-full");
    s.fixture.answer("");
    s.fixture.answer("skip");
    let (code, out) = s.moi_out(&["init"]);
    assert_eq!(code, 0, "{out}");
    let asked = token_questions(&s);
    assert_eq!(asked.len(), 1, "{asked:#?}");
    let q = &asked[0];
    assert!(q.contains(&flat(ACCESS_ROW)) && q.contains(&flat(R2_ROW)), "{q}");
    assert!(q.contains("(for domain)") && q.contains("(for r2)"), "{q}");
    // the token to edit is named, Roll is warned about, Enter tests it again; a new one is the other way
    assert!(q.contains("not Roll: Roll makes a new value"), "{q}");
    assert!(q.contains("Enter: test the one moi has again; skip: leave it for now"), "{q}");
    // a full run of init needs domain and r2, not devbox's Workers: the name says which
    assert!(q.contains("&name=moi%20%28atlas%29%3A%20domain%2C%20r2 "), "{q}");
    // the section lists every secret with its uses, and what was left out names what stays open
    let flat_out = flat(&out);
    assert!(flat_out.contains("1 of"), "{out}");
    for title in ["The Cloudflare API token", "The R2 access keys", "The Uptime Kuma login", "The mail service's key"] {
        assert!(out.contains(title), "{title}: {out}");
    }
    assert!(
        flat_out.contains("Left out, and what stays open because of it: the Cloudflare API token: domain, r2."),
        "{out}"
    );

    let s = lacking_two("init-token-domain");
    s.fixture.answer("skip");
    let (code, out) = s.moi_out(&["init", "domain"]);
    assert_eq!(code, 0, "{out}");
    let asked = token_questions(&s);
    assert_eq!(asked.len(), 1, "{asked:#?}");
    let q = &asked[0];
    assert!(q.contains(&flat(ACCESS_ROW)) && !q.contains(&flat(R2_ROW)), "{q}");
    // what it lacks for something else is said, not asked for
    assert!(q.contains("Workers R2 Storage → Edit (for r2), which this run does not need"), "{q}");
    assert!(q.contains("&name=moi%20%28atlas%29%3A%20domain "), "{q}");

    let s = lacking_two("init-token-r2");
    s.fixture.answer("skip");
    let (code, out) = s.moi_out(&["init", "r2"]);
    assert_eq!(code, 0, "{out}");
    let asked = token_questions(&s);
    assert_eq!(asked.len(), 1, "{asked:#?}");
    let q = &asked[0];
    assert!(q.contains(&flat(R2_ROW)) && !q.contains(&flat(ACCESS_ROW)), "{q}");
    assert!(q.contains("moi (atlas): r2"), "{q}");
}

/// Fix 4: Enter tests the stored token again (after an edit at Cloudflare its value is the same),
/// as often as the user likes, until it is good enough or the user leaves it.
#[test]
fn enter_tests_the_stored_token_again_until_the_owner_leaves_it() {
    let s = lacking_two("init-token-again-2");
    s.fixture.answer("");
    s.fixture.answer("skip");
    let (code, out) = s.moi_out(&["init", "r2"]);
    assert_eq!(code, 0, "{out}");
    let asked = token_questions(&s);
    assert_eq!(asked.len(), 2, "Enter tested it again, and it still lacked R2: {asked:#?}");
    assert!(asked[1].contains("Tested again just now"), "{asked:#?}");
}

/// Fix 5: `moi init <group>` asks that group's questions and nothing else, and names what is still
/// missing with the command that sets it up.
#[test]
fn init_with_a_group_asks_only_that_group_and_names_what_is_still_missing() {
    let s = fresh("init-only-domain");
    assert_eq!(s.moi(&["init", "--yes", "--backup-dir", "/mnt/storage/backups"]).0, 0);
    // the ending, and no public domain
    s.fixture.answer("");
    s.fixture.answer("none");
    let (code, out) = s.moi_out(&["init", "domain"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    let subjects: Vec<&str> = asked.iter().filter_map(|q| q.trim_start().lines().next()).collect();
    assert_eq!(
        subjects,
        ["What the names of your apps at home end in", "A domain for names reached from outside your home"],
        "{asked:#?}"
    );
    // each group by its name and the command that asks it, one to a line, with what it misses
    let at = out.find("still missing:").unwrap_or_else(|| panic!("{out}"));
    let block = &out[at..];
    for group in ["r2", "monitors"] {
        assert!(block.lines().any(|l| l.starts_with("  ") && l.contains(&format!(" (moi init {group}): "))), "{block}");
    }
    assert!(!block.contains("moi init domain"), "{block}");
    assert!(!block.contains(": moi init\n"), "{block}");
}

#[test]
fn what_is_still_missing_reads_as_a_sentence_for_one_two_and_three_groups() {
    use cestmoi::init::groups::{GROUPS, still_missing_text};
    let group = |key: &str| GROUPS.iter().find(|g| g.key == key).unwrap();
    let adguard =
        (group("adguard"), vec!["AdGuard Home does not send names that end in .home to this server".to_string()]);
    let backup = (group("backup"), vec!["where backups go".to_string()]);
    let r2 = (group("r2"), vec!["the bucket for backups".to_string(), "the bucket for shared context".to_string()]);
    assert_eq!(
        still_missing_text(std::slice::from_ref(&adguard)),
        format!(
            "still missing: {} (moi init adguard): AdGuard Home does not send names that end in .home to this server",
            cestmoi::init::groups::heading(adguard.0)
        )
    );
    let two = still_missing_text(&[adguard.clone(), backup.clone()]);
    assert_eq!(two.lines().count(), 3, "{two}");
    assert!(two.lines().nth(2).unwrap().ends_with("(moi init backup): where backups go"), "{two}");
    let three = still_missing_text(&[adguard, backup, r2]);
    assert!(three.ends_with("(moi init r2): the bucket for backups; the bucket for shared context"), "{three}");
}

#[test]
fn backups_named_again_with_the_same_directory_change_nothing() {
    let s = fresh("init-backup-again");
    assert_eq!(s.moi(&["init", "--yes", "--backup-dir", "/mnt/storage/backups"]).0, 0);
    s.fixture.answer("");
    let (code, out) = s.moi_out(&["init", "backup"]);
    assert_eq!(code, 0, "{out}");
    let asked = flat(s.fixture.asked().last().unwrap());
    assert!(asked.contains("Now: backups run every night to /mnt/storage/backups."), "{asked}");
    assert!(flat(&out).contains("Backups stay as they are: every night at"), "{out}");
    assert!(!out.contains("backups ([backup]"), "{out}");
}
