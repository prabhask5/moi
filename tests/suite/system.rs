//! The system module: what moi knows about the system it is on, who owns a file, what a tool's package
//! is called, and which parts of moi work here (ARCHITECTURE.md § The system).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::system::names::{self, Tool};
use cestmoi::system::packages::{Aliases, Read, nobodys};
use cestmoi::system::{self, Family, Kind, Support, parts};

const DEBIAN: &str =
    "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nID=debian\nVERSION_ID=\"13\"\nVERSION_CODENAME=trixie\n";
const FEDORA: &str = "PRETTY_NAME=\"Fedora Linux 45 (Server Edition)\"\nID=fedora\nVERSION_ID=45\n";
const ROCKY: &str = "PRETTY_NAME=\"Rocky Linux 10.3 (Red Quartz)\"\nID=\"rocky\"\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10.3\"\n";
const ARCH: &str = "PRETTY_NAME=\"Arch Linux\"\nID=arch\n";
const LEAP: &str =
    "PRETTY_NAME=\"openSUSE Leap 16.1\"\nID=\"opensuse-leap\"\nID_LIKE=\"suse opensuse\"\nVERSION_ID=\"16.1\"\n";

fn write(host: &FixtureHost, path: &str, text: &str) {
    host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
    host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
}

/// An empty machine that says it is this system.
fn machine(test: &str, os_release: &str) -> Arc<FixtureHost> {
    let host = common::minimal_rw(test);
    if !os_release.is_empty() {
        write(&host, "/etc/os-release", os_release);
    }
    host
}

/// The atlas server without some of its files.
fn atlas(test: &str, absent: &[&str]) -> Arc<FixtureHost> {
    let case = common::scratch(&format!("{test}-case"));
    std::fs::write(case.join("absent"), format!("{}\n", absent.join("\n"))).unwrap();
    Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&common::scratch(test))
            .unwrap(),
    )
}

/// Run a command: its exit code and what it printed (or, failing, its error).
fn moi(host: &Arc<FixtureHost>, args: &[&str]) -> (u8, String) {
    let mut out = Vec::new();
    let host: Arc<dyn Host> = host.clone();
    let code = match cli::execute(&cli::parse(args).unwrap(), host, &mut out) {
        Ok(()) => 0,
        Err(e) if e.exit_code() == 1 => 1,
        Err(e) => return (e.exit_code(), e.to_string()),
    };
    (code, String::from_utf8(out).unwrap())
}

// ------------------------------------------------------------------ who owns a file

#[test]
fn a_file_whose_ownership_is_unknown_or_in_doubt_counts_as_the_systems() {
    let host = machine("system-doubt", DEBIAN);
    write(
        &host,
        "/var/lib/dpkg/status",
        "Package: tools\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1\n",
    );
    // the package names one file through /bin and one through /usr/bin; /usr is merged on this machine
    write(&host, "/var/lib/dpkg/info/tools.list", "/bin/x\n/usr/bin/z\n/etc/tools.conf\n/opt/app\n/opt/app/run\n");
    for file in ["/usr/bin/x", "/usr/bin/z", "/usr/bin/mine", "/opt/app/run", "/opt/app/mine", "/etc/mine.conf"] {
        write(&host, file, "");
    }
    host.symlink(Path::new("usr/bin"), Path::new("/bin")).unwrap();
    // a directory that is a link moi can follow, and one it cannot
    host.create_dir_all(Path::new("/srv"), 0o755).unwrap();
    host.symlink(Path::new("/opt/app"), Path::new("/srv/app")).unwrap();
    host.symlink(Path::new("/srv/loop"), Path::new("/srv/loop")).unwrap();

    let h: &dyn Host = host.as_ref();
    let read = Read { host: h, scratch: None };
    let manager = system::detect(h).manager().unwrap();
    let owned = manager.owned(&read, Aliases::read(h), &|_| true).unwrap();
    // owned, whichever way the file is named
    for path in ["/bin/x", "/usr/bin/x", "/bin/z", "/usr/bin/z", "/etc/tools.conf", "/opt/app/run", "/srv/app/run"] {
        assert!(owned.owns(h, path), "{path} is the package's");
        assert!(!nobodys(Some(&owned), h, path), "{path} is not nobody's");
    }
    // nobody's only where that is certain
    for path in ["/usr/bin/mine", "/bin/mine", "/opt/app/mine", "/srv/app/mine", "/etc/mine.conf"] {
        assert!(nobodys(Some(&owned), h, path), "{path} is nobody's");
    }
    // in doubt: a directory on the way cannot be followed
    assert!(!nobodys(Some(&owned), h, "/srv/loop/mine"), "in doubt, it is the system's");
    // unknown: no package manager moi can read
    assert!(!nobodys(None, h, "/etc/mine.conf") && !nobodys(None, h, "/usr/bin/mine"), "unknown, it is the system's");
    let unknown = machine("system-doubt-unknown", "");
    assert!(system::detect(unknown.as_ref()).manager().is_none());
}

// ------------------------------------------------------------------ what the system is

#[test]
fn the_system_is_read_from_os_release_and_called_tested_derived_or_unknown() {
    let cases: [(&str, Option<Family>, Support); 14] = [
        (DEBIAN, Some(Family::Debian), Support::Tested),
        ("ID=debian\nVERSION_ID=\"12\"\n", Some(Family::Debian), Support::Derived),
        ("ID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"26.04\"\n", Some(Family::Debian), Support::Tested),
        ("ID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"25.10\"\n", Some(Family::Debian), Support::Derived),
        ("ID=linuxmint\nID_LIKE=\"ubuntu debian\"\nVERSION_ID=\"22\"\n", Some(Family::Debian), Support::Derived),
        (FEDORA, Some(Family::RedHat), Support::Tested),
        (ROCKY, Some(Family::RedHat), Support::Tested),
        ("ID=rocky\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"9.6\"\n", Some(Family::RedHat), Support::Derived),
        ("ID=almalinux\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10.1\"\n", Some(Family::RedHat), Support::Derived),
        (ARCH, Some(Family::Arch), Support::Tested),
        ("ID=manjaro\nID_LIKE=arch\n", Some(Family::Arch), Support::Derived),
        (LEAP, Some(Family::Suse), Support::Tested),
        ("ID=opensuse-tumbleweed\nID_LIKE=\"opensuse suse\"\n", Some(Family::Suse), Support::Derived),
        ("ID=void\n", None, Support::Unknown),
    ];
    for (index, (os_release, family, support)) in cases.into_iter().enumerate() {
        let host = machine(&format!("system-detect-{index}"), os_release);
        let system = system::detect(host.as_ref());
        assert_eq!((system.family, system.support), (family, support), "{os_release}");
        assert_eq!(system.untested().is_none(), support == Support::Tested, "{os_release}");
        assert!(system.systemd && system.kind == Kind::Ordinary);
    }
    // nothing in os-release: the package manager that is there says the family, and that is all moi knows
    let host = machine("system-detect-by-program", "ID=void\n");
    write(&host, "/usr/bin/pacman", "");
    let system = system::detect(host.as_ref());
    assert_eq!((system.family, system.support), (Some(Family::Arch), Support::Unknown));
    assert_eq!(
        system.untested().unwrap(),
        "moi does not know this system and is not tested with it: it uses the pacman it found."
    );
}

#[test]
fn a_generated_system_installs_nothing_and_refuses_a_restore_and_proxmox_gets_advice() {
    for (index, marker) in
        ["/run/ostree-booted", "/etc/NIXOS", "/etc/unraid-version", "/usr/bin/midclt"].iter().enumerate()
    {
        let host = machine(&format!("system-generated-{index}"), FEDORA);
        write(&host, marker, "");
        write(&host, "/usr/bin/dnf", "");
        let system = system::detect(host.as_ref());
        assert!(matches!(system.kind, Kind::Generated(_)), "{marker}");
        let refused = system.installer(host.as_ref()).unwrap_err();
        assert!(refused.ends_with("packages are not installed from outside it"), "{refused}");
        // every part that needs a package says so instead of offering it, and nothing is run
        let (_, out) = moi(&host, &["--config", "/etc/none.toml", "doctor"]);
        assert!(out.contains("it undoes or blocks changes made from outside"), "{out}");
        assert!(out.contains("\n  not here  Rebuild on new hardware"), "{out}");
        assert!(!out.contains("moi would run") && !out.contains("To install"), "{out}");
        assert!(!host.commands_run().iter().any(|c| c.starts_with("dnf")), "{:?}", host.commands_run());
        // restore refuses before it looks at anything
        host.create_dir_all(Path::new("/root/bundle/var/lib/moi/state/snapshot"), 0o755).unwrap();
        for args in [
            &["restore", "--bundle", "/root/bundle", "--dry-run"][..],
            &["restore", "--bundle", "/root/bundle", "--yes"],
        ] {
            let (code, error) = moi(&host, args);
            assert_eq!(code, 2);
            assert!(
                error.starts_with("moi restore does not run here: Fedora Linux 45 (Server Edition) is "),
                "{error}"
            );
        }
    }
    let host = machine("system-proxmox", DEBIAN);
    host.create_dir_all(Path::new("/etc/pve"), 0o755).unwrap();
    write(&host, "/usr/bin/apt-get", "");
    let system = system::detect(host.as_ref());
    assert_eq!(system.kind, Kind::Proxmox);
    assert!(system.installer(host.as_ref()).is_ok(), "moi works on Proxmox");
    assert!(system.advice().unwrap().contains("a VM is the better place"));
}

// ------------------------------------------------------------------ package names and installing

#[test]
fn a_tool_has_the_name_its_package_has_on_this_system() {
    let on = |test: &str, os_release: &str| system::detect(machine(test, os_release).as_ref());
    let (debian, fedora, rocky, arch, leap) = (
        on("system-names-debian", DEBIAN),
        on("system-names-fedora", FEDORA),
        on("system-names-rocky", ROCKY),
        on("system-names-arch", ARCH),
        on("system-names-leap", LEAP),
    );
    let ubuntu = on("system-names-ubuntu", "ID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n");
    let packages = |system: &system::System, tool| names::cell(system, tool).map(|cell| cell.packages.join(" "));
    assert_eq!(packages(&debian, Tool::Docker).unwrap(), "docker.io docker-compose");
    assert_eq!(packages(&ubuntu, Tool::Docker).unwrap(), "docker.io docker-compose-v2");
    assert_eq!(packages(&fedora, Tool::Docker).unwrap(), "moby-engine docker-compose");
    assert_eq!(packages(&fedora, Tool::Iptables).unwrap(), "iptables-nft");
    assert_eq!(packages(&arch, Tool::Pipx).unwrap(), "python-pipx");
    assert_eq!(packages(&leap, Tool::Pipx).unwrap(), "python313-pipx");
    assert_eq!(packages(&ubuntu, Tool::Zfs).unwrap(), "zfsutils-linux");
    // an empty cell: this system's repositories do not have it
    for (system, tool) in
        [(&rocky, Tool::Incus), (&debian, Tool::Zfs), (&fedora, Tool::Zfs), (&arch, Tool::Zfs), (&leap, Tool::Incus)]
    {
        assert!(names::cell(system, tool).is_none(), "{} has no {tool:?}", system.name);
    }
    // Docker is the distribution's package where it has one, else Docker's own repository
    let docker = names::cell(&rocky, Tool::Docker).unwrap();
    assert_eq!(docker.packages.join(" "), "docker-ce docker-ce-cli containerd.io docker-compose-plugin");
    assert_eq!(docker.repo.unwrap().url, "https://download.docker.com/linux/rhel/docker-ce.repo");
    assert!(names::cell(&fedora, Tool::Docker).unwrap().repo.is_none());
    assert_eq!(
        names::not_installed(&rocky, Tool::Docker),
        "docker is not installed (package docker-ce and docker-ce-cli and containerd.io and docker-compose-plugin, from https://download.docker.com/linux/rhel/docker-ce.repo)"
    );
    // cron is `cron` or `cronie`, and Arch has none until it is installed
    assert_eq!(packages(&debian, Tool::Cron).unwrap(), "cron");
    assert_eq!(packages(&arch, Tool::Cron).unwrap(), "cronie");
    assert_eq!(packages(&fedora, Tool::Cron).unwrap(), "cronie");
    // ZFS on Debian: the package is there, in a section that is off, and moi does not turn it on
    let zfs = names::not_installed(&debian, Tool::Zfs);
    assert!(zfs.contains("zfsutils-linux is in Debian's `contrib` section, which is off"), "{zfs}");
    assert!(zfs.contains("Enable contrib in the apt sources, then install zfsutils-linux"), "{zfs}");
    assert!(!names::not_installed(&fedora, Tool::Zfs).contains("contrib"));
    // restic on Rocky is in EPEL, which comes first
    assert_eq!(names::cell(&rocky, Tool::Restic).unwrap().first, ["epel-release"]);
    assert_eq!(
        names::not_installed(&rocky, Tool::Restic),
        "restic is not installed (package restic, after epel-release)"
    );
    assert_eq!(names::not_installed(&arch, Tool::Smartctl), "smartctl is not installed (package smartmontools)");
    assert_eq!(
        names::not_installed(&rocky, Tool::Incus),
        "incus is not installed, and the repositories of Rocky Linux 10.3 (Red Quartz) have no package for it"
    );
    // a system built on a tested one is treated the same
    let alma = on("system-names-alma", "ID=almalinux\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10.1\"\n");
    assert_eq!(names::cell(&alma, Tool::Restic), names::cell(&rocky, Tool::Restic));
    for system in [&debian, &ubuntu, &fedora, &rocky, &arch, &leap] {
        for tool in [Tool::Restic, Tool::Smartctl, Tool::Iptables, Tool::Git, Tool::Curl, Tool::Pipx, Tool::Mdadm] {
            assert!(names::cell(system, tool).is_some(), "{} has {tool:?}", system.name);
        }
    }
}

#[test]
fn installing_shows_the_commands_and_pacman_never_fetches_lists_by_themselves() {
    let lines = |test: &str, os_release: &str, program: &str| {
        let host = machine(test, os_release);
        write(&host, &format!("/usr/bin/{program}"), "");
        let system = system::detect(host.as_ref());
        let commands = parts::install_commands(host.as_ref(), &system, &[Tool::Smartctl, Tool::Restic]);
        commands.iter().map(cestmoi::host::Cmd::line).collect::<Vec<_>>()
    };
    assert_eq!(
        lines("system-install-debian", DEBIAN, "apt-get"),
        ["apt-get update -q", "apt-get install -y -q smartmontools restic"]
    );
    assert_eq!(lines("system-install-fedora", FEDORA, "dnf"), ["dnf install -y -q smartmontools restic"]);
    assert_eq!(
        lines("system-install-rocky", ROCKY, "dnf"),
        ["dnf install -y -q epel-release", "dnf install -y -q smartmontools restic"]
    );
    // -S, never -Sy: lists without an upgrade leave a system that may not boot
    assert_eq!(lines("system-install-arch", ARCH, "pacman"), ["pacman -S --noconfirm --needed smartmontools restic"]);
    assert_eq!(
        lines("system-install-leap", LEAP, "zypper"),
        ["zypper --non-interactive refresh", "zypper --non-interactive install smartmontools restic"]
    );
    // without the package manager's program nothing can be installed
    let host = machine("system-install-none", ARCH);
    assert!(parts::install_commands(host.as_ref(), &system::detect(host.as_ref()), &[Tool::Restic]).is_empty());
}

// ------------------------------------------------------------------ the RPM database and dnf's records

/// A package header as the RPM database stores it: name, version and release.
fn header(name: &str, version: &str, release: &str) -> Vec<u8> {
    let (mut entries, mut data) = (Vec::new(), Vec::new());
    for (tag, text) in [(1000_u32, name), (1001, version), (1002, release)] {
        for number in [tag, 6, u32::try_from(data.len()).unwrap(), 1] {
            entries.extend(number.to_be_bytes());
        }
        data.extend(text.as_bytes());
        data.push(0);
    }
    let mut blob = Vec::new();
    blob.extend(3_u32.to_be_bytes());
    blob.extend(u32::try_from(data.len()).unwrap().to_be_bytes());
    blob.extend(entries);
    blob.extend(data);
    blob
}

#[test]
fn a_database_with_changes_still_in_its_log_is_read_from_a_copy_and_nothing_is_left() {
    let host = machine("system-dnf-wal", ROCKY);
    for dir in ["/usr/lib/sysimage/rpm", "/var/lib/dnf"] {
        host.create_dir_all(Path::new(dir), 0o755).unwrap();
    }
    let rpmdb =
        rusqlite::Connection::open(host.real_path(Path::new("/usr/lib/sysimage/rpm/rpmdb.sqlite")).unwrap()).unwrap();
    rpmdb.execute_batch("CREATE TABLE Packages (hnum INTEGER PRIMARY KEY AUTOINCREMENT, blob BLOB NOT NULL)").unwrap();
    for blob in [header("mine", "1.2", "3.el10"), header("came-along", "2.0", "1.el10"), header("gpg-pubkey", "a", "b")]
    {
        rpmdb.execute("INSERT INTO Packages (blob) VALUES (?1)", [blob]).unwrap();
    }
    drop(rpmdb);
    // dnf's history, held open by a writer whose changes are only in the write-ahead log so far
    let history =
        rusqlite::Connection::open(host.real_path(Path::new("/var/lib/dnf/history.sqlite")).unwrap()).unwrap();
    let mode: String = history.query_row("PRAGMA journal_mode=WAL", [], |row| row.get(0)).unwrap();
    assert_eq!(mode, "wal");
    history
        .execute_batch(
            "PRAGMA wal_autocheckpoint=0;
             CREATE TABLE rpm (item_id INTEGER, name TEXT);
             CREATE TABLE trans_item (id INTEGER PRIMARY KEY, trans_id INTEGER, item_id INTEGER, reason INTEGER);
             INSERT INTO rpm VALUES (1, 'mine'), (2, 'came-along');
             INSERT INTO trans_item (trans_id, item_id, reason) VALUES (1, 1, 2), (1, 2, 1);",
        )
        .unwrap();
    let before = host.read_dir(Path::new("/var/lib/dnf")).unwrap();
    assert!(before.contains(&"history.sqlite-wal".to_string()), "{before:?}");

    let h: &dyn Host = host.as_ref();
    let manager = system::detect(h).manager().unwrap();
    let scratch = Path::new("/var/lib/moi/tmp");
    let installed = manager.installed(&Read { host: h, scratch: Some(scratch) }).unwrap();
    let seen: Vec<(&str, &str, bool)> =
        installed.iter().map(|p| (p.name.as_str(), p.version.as_str(), p.chosen)).collect();
    // the key RPM keeps as a package is not one; what came along as a dependency was not chosen
    assert_eq!(seen, [("came-along", "2.0-1.el10", false), ("mine", "1.2-3.el10", true)]);
    assert_eq!(host.read_dir(Path::new("/var/lib/dnf")).unwrap(), before, "nothing appeared next to the database");
    assert_eq!(host.read_dir(Path::new("/usr/lib/sysimage/rpm")).unwrap(), ["rpmdb.sqlite"]);
    assert!(!host.exists(scratch), "the copy is gone");
    drop(history);
}

// ------------------------------------------------------------------ doctor, init, status, audit

#[test]
fn doctor_needs_no_configuration_and_says_the_same_for_scripts() {
    let host = atlas("system-doctor-json", &["/etc/moi"]);
    let (code, out) = moi(&host, &["--json", "doctor"]);
    assert_eq!(code, 0, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["system"]["id"], "ubuntu");
    assert_eq!(doc["system"]["family"], "debian");
    assert_eq!(doc["system"]["support"], "tested");
    assert_eq!(doc["system"]["kind"], "ordinary");
    assert_eq!(doc["manager"], "apt");
    let states: Vec<(&str, &str)> = doc["parts"]
        .as_array()
        .unwrap()
        .iter()
        .map(|p| (p["key"].as_str().unwrap(), p["state"].as_str().unwrap()))
        .collect();
    assert_eq!(
        states,
        [
            ("record", "works"),
            ("service", "works"),
            ("software", "works"),
            ("kuma", "works"),
            ("disk-health", "works"),
            ("backup", "works"),
            ("docker", "off"),
            ("names", "off"),
            ("adguard", "off"),
            ("terminal", "off"),
            ("homepage", "off"),
            ("beszel", "off"),
            ("firewall", "off"),
            ("tunnel", "off"),
            ("devbox", "not here"),
            ("restore", "works"),
        ]
    );
    // the whole names table as it reads on this system, with the exact commands
    assert_eq!(doc["packages"]["zfs"]["packages"], serde_json::json!(["zfsutils-linux"]));
    assert_eq!(
        doc["packages"]["restic"]["install"],
        serde_json::json!(["apt-get update -q", "apt-get install -y -q restic"])
    );
    assert!(!host.commands_run().iter().any(|c| c.starts_with("apt")) && host.asked().is_empty(), "it only looked");
}

#[test]
fn a_part_in_use_that_does_not_work_is_said_by_doctor_status_and_audit_in_the_same_words() {
    let host = atlas("system-part-missing", &["/usr/sbin/smartctl"]);
    let sentence = "smartctl is not installed (package smartmontools)";
    let (code, out) = moi(&host, &["doctor"]);
    assert_eq!(code, 1, "a part in use does not work: {out}");
    assert!(out.contains(&format!("\n  missing   Disk health\n            {sentence}\n")), "{out}");
    // the exact commands are shown; nobody is at a terminal, so it only tells
    let told = "\nNothing was installed. To install what is missing, run this on this server: moi doctor --fix\n(it runs, as root:)\n  apt-get update -q\n  apt-get install -y -q smartmontools\n";
    assert!(out.ends_with(told), "{out}");
    assert!(!host.commands_run().iter().any(|c| c.starts_with("apt-get")) && host.asked().is_empty());
    let line = format!("Disk health does not work here: {sentence} (`moi doctor --fix` on this server installs it)");
    let (_, status) = moi(&host, &["status"]);
    assert!(status.contains(&format!("\n{line}\n")), "{status}");
    let (code, audit) = moi(&host, &["audit"]);
    assert_eq!(code, 1);
    assert!(audit.contains(&format!("This system\n  ✗ {line}\n")), "{audit}");
    // the screen has it among its problems, with the command that helps
    let dyn_host: Arc<dyn Host> = host.clone();
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let db = state.open_db(host.as_ref()).unwrap();
    let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
    let loaded = cestmoi::config::load(host.as_ref(), &paths).unwrap();
    let facts = cestmoi::screen::gather(&dyn_host, &loaded.config, &state, &db, &loaded.masker);
    let problem = facts.problems.iter().find(|p| p.command == "moi doctor --fix").expect("a problem on the screen");
    assert_eq!(problem.what, format!("Disk health: {sentence}"));
    // as the screen draws it
    cestmoi::screen::write(&dyn_host, &loaded.config, &paths.config, &state, &loaded.masker, false).unwrap();
    let (_, screen) = moi(&host, &[]);
    let expected = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/screen/part-missing.txt");
    common::assert_golden(&expected, &screen);
    // with everything there, neither has anything to say
    let whole = atlas("system-part-there", &[]);
    assert_eq!(moi(&whole, &["doctor"]).0, 0);
    assert!(!moi(&whole, &["status"]).1.contains("does not work here"));
}

#[test]
fn doctor_fix_installs_what_a_part_in_use_lacks_without_a_question() {
    let host = atlas("system-doctor-fix", &["/usr/sbin/smartctl"]);
    host.add_command("apt-get update -q", 0, "");
    host.add_command("apt-get install -y -q smartmontools", 0, "");
    // nobody at a terminal: what loses nothing and is decided by using the part is done all the same
    let (_, out) = moi(&host, &["doctor", "--fix"]);
    assert!(
        out.contains(
            "\nmoi runs, for the parts you use:\n  apt-get update -q\n  apt-get install -y -q smartmontools\n"
        ),
        "{out}"
    );
    assert!(host.asked().is_empty(), "{:?}", host.asked());
    let installs: Vec<String> = host.commands_run().into_iter().filter(|c| c.starts_with("apt-get")).collect();
    assert_eq!(installs, ["apt-get update -q", "apt-get install -y -q smartmontools"]);
    // without --fix it only says what would help, and where
    let host = atlas("system-doctor-no-fix", &["/usr/sbin/smartctl"]);
    let (_, out) = moi(&host, &["doctor"]);
    assert!(out.contains("run this on this server: moi doctor --fix"), "{out}");
    assert!(!host.commands_run().iter().any(|c| c.starts_with("apt-get")));
}

#[test]
fn at_a_terminal_doctor_installs_what_is_missing_only_after_a_yes() {
    let fedora = |test: &str| {
        let case = common::scratch(&format!("{test}-case"));
        std::fs::write(case.join("absent"), "/etc/moi\n").unwrap();
        let host = FixtureHost::open(&common::fixture_dir("fedora")).unwrap().with_case(&case).unwrap();
        Arc::new(host.with_overlay(&common::scratch(test)).unwrap())
    };
    let install = "dnf install -y -q smartmontools restic";
    let host = fedora("system-offer-yes");
    host.add_command(install, 0, "");
    host.answer("y");
    let (_, out) = moi(&host, &["doctor"]);
    // one question, which shows the exact commands before anything runs
    let asked = host.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].starts_with("\nInstall smartmontools and restic\n"), "{asked:#?}");
    assert!(asked[0].contains(&format!("moi runs, as root: {install}")), "{asked:#?}");
    assert!(asked[0].ends_with("Install them now? [Y/n] "), "{asked:#?}");
    // and the installation is a change, kept for `moi log`
    assert!(out.contains("    - the packages smartmontools, restic: not installed → installed by dnf;"), "{out}");
    // besides what only reads (how moi.service stands, for the parts table), the installation alone
    let changing = |host: &FixtureHost| -> Vec<String> {
        host.commands_run().into_iter().filter(|c| !c.starts_with("systemctl show ")).collect()
    };
    assert_eq!(changing(&host), [install]);
    // the answer no, and nothing is run
    let host = fedora("system-offer-no");
    host.answer("n");
    moi(&host, &["doctor"]);
    assert!(changing(&host).is_empty());
}

#[test]
fn init_stops_with_one_sentence_where_systemd_does_not_run() {
    let host = atlas("system-no-systemd", &["/etc/moi", "/run/systemd/system"]);
    for args in [&["init", "--yes"][..], &["init", "--dry-run"]] {
        let (code, error) = moi(&host, args);
        assert_eq!(code, 2);
        assert_eq!(
            error,
            "moi runs as a systemd service, and this system does not run systemd: it cannot be set up here (`moi doctor` says what moi sees)"
        );
    }
    let started = host.commands_run().iter().any(|c| c.starts_with("systemctl"));
    assert!(!host.exists(Path::new("/etc/moi")) && !started, "nothing was started or written");
    let (_, out) = moi(&host, &["doctor"]);
    assert!(out.contains("\n  not here  The service\n            this system does not run systemd"), "{out}");
}

/// apt writes a package that has no architecture of its own (`Architecture: all`) into its record of
/// what came along under the machine's architecture: such a dependency is not the user's choice.
#[test]
fn a_dependency_without_an_architecture_of_its_own_was_not_chosen_by_the_owner() {
    let host = machine("system-apt-all", DEBIAN);
    let stanza = |name: &str, arch: &str| {
        format!("Package: {name}\nStatus: install ok installed\nArchitecture: {arch}\nVersion: 1.0-1\n\n")
    };
    let status =
        [stanza("git", "amd64"), stanza("git-man", "all"), stanza("liberror-perl", "all"), stanza("tree", "amd64")];
    write(&host, "/var/lib/dpkg/status", &status.concat());
    let auto = |name: &str| format!("Package: {name}\nArchitecture: amd64\nAuto-Installed: 1\n\n");
    write(&host, "/var/lib/apt/extended_states", &[auto("git-man"), auto("liberror-perl")].concat());

    let h: &dyn Host = host.as_ref();
    let manager = system::detect(h).manager().expect("apt");
    let installed = manager.installed(&Read { host: h, scratch: None }).expect("dpkg's status is there");
    let chosen: Vec<&str> = installed.iter().filter(|p| p.chosen).map(|p| p.name.as_str()).collect();
    assert_eq!(chosen, ["git", "tree"]);
}

/// Ubuntu's server installer keeps no record of what it installed: its own sets (`ubuntu-server`,
/// `ubuntu-standard`, …) are the system's, never packages the user chose.
#[test]
fn the_distributions_own_package_sets_are_the_systems_not_the_owners() {
    let host = machine("system-apt-metapackages", DEBIAN);
    let stanza = |name: &str, section: &str| {
        format!(
            "Package: {name}\nStatus: install ok installed\nSection: {section}\nArchitecture: amd64\nVersion: 1.0\n\n"
        )
    };
    let status = [
        stanza("ubuntu-server", "metapackages"),
        stanza("ubuntu-server-minimal", "metapackages"),
        stanza("ubuntu-standard", "metapackages"),
        stanza("task-ssh-server", "metapackages"),
        stanza("htop", "utils"),
        // a set of somebody else's the user chose stays the user's
        stanza("texlive-full", "metapackages"),
    ];
    write(&host, "/var/lib/dpkg/status", &status.concat());
    let h: &dyn Host = host.as_ref();
    let manager = system::detect(h).manager().expect("apt");
    let installed = manager.installed(&Read { host: h, scratch: None }).expect("dpkg's status is there");
    let chosen: Vec<&str> = installed.iter().filter(|p| p.chosen).map(|p| p.name.as_str()).collect();
    assert_eq!(chosen, ["htop", "texlive-full"]);
}

#[test]
fn names_that_differ_between_systems_are_asked_here() {
    use cestmoi::system::{Crossing, Service, release_of};
    let debian = machine("system-differ-debian", DEBIAN);
    let fedora = machine("system-differ-fedora", FEDORA);
    let (on_debian, on_fedora) = (system::detect(debian.as_ref()), system::detect(fedora.as_ref()));
    // ssh and sshd, cron and crond: the unit that is there, and one service whatever its name
    write(&debian, "/usr/lib/systemd/system/ssh.service", "");
    write(&fedora, "/usr/lib/systemd/system/sshd.service", "");
    write(&fedora, "/usr/lib/systemd/system/crond.service", "");
    assert_eq!(on_debian.unit(debian.as_ref(), Service::Ssh), Some("ssh.service"));
    assert_eq!(on_fedora.unit(fedora.as_ref(), Service::Ssh), Some("sshd.service"));
    assert_eq!(on_fedora.unit(fedora.as_ref(), Service::Cron), Some("crond.service"));
    assert_eq!(on_debian.unit(debian.as_ref(), Service::Cron), None, "not installed");
    assert_eq!(on_debian.unit_or_usual(debian.as_ref(), Service::Cron), "cron.service");
    assert_eq!(Service::of("cronie.service"), Some(Service::Cron));
    assert_eq!(Service::of("ssh.service"), Service::of("sshd.service"));
    assert_eq!(Service::of("nginx.service"), None);
    // the group that may become root
    assert_eq!((on_debian.admin_group(), on_fedora.admin_group()), ("sudo", "wheel"));
    // another family, another major version, and the same system
    let old = |text: &str| release_of(text);
    assert_eq!(on_fedora.crossing(&old(DEBIAN)), Some(Crossing::Family));
    assert_eq!(on_debian.crossing(&old("ID=debian\nVERSION_ID=\"12\"\n")), Some(Crossing::Version));
    assert_eq!(on_debian.crossing(&old(DEBIAN)), None);
    let rocky = system::detect(machine("system-differ-rocky", ROCKY).as_ref());
    assert_eq!(
        rocky.crossing(&old("ID=rocky\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10.1\"\n")),
        None,
        "a point release"
    );
    assert_eq!(rocky.crossing(&old("ID=rocky\nVERSION_ID=\"9.6\"\n")), Some(Crossing::Version));
    assert_eq!(
        rocky.crossing(&old("ID=almalinux\nID_LIKE=\"rhel centos fedora\"\nVERSION_ID=\"10.1\"\n")),
        Some(Crossing::Version),
        "another distribution"
    );
    // a bundle that does not say what it ran is not called another system
    assert_eq!(on_debian.crossing(&old("")), None);
}

#[test]
fn podman_answering_to_the_name_docker_is_recognised() {
    let host = machine("system-podman-docker", ROCKY);
    assert!(!system::docker_is_podman(host.as_ref()), "no docker at all");
    write(
        &host,
        "/usr/bin/docker",
        "#!/usr/bin/sh\n[ -e /etc/containers/nodocker ] || echo \"Emulate Docker CLI using podman.\" >&2\nexec /usr/bin/podman \"$@\"\n",
    );
    assert!(system::docker_is_podman(host.as_ref()));
    common::write_config(&host, "[server]\nname = \"box\"\n\n[checks.services]\n", None);
    let (_, doctor) = moi(&host, &["doctor"]);
    assert!(doctor.contains("podman") && doctor.contains("moi needs Docker itself"), "{doctor}");
    // Docker's own program is not taken for it
    let real = machine("system-real-docker", FEDORA);
    write(&real, "/usr/bin/docker", &"\u{7f}ELF".repeat(10_000));
    assert!(!system::docker_is_podman(real.as_ref()));
}
