//! The fixture servers of the systems moi is tested on besides Debian and Ubuntu (`fedora`, `rocky`,
//! `arch`, `opensuse`: recorded from their container images by `tests/fixtures/record.sh`): doctor,
//! init, snapshot, audit and a dry run of restore on each (ARCHITECTURE.md § The system).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::host::{FileKind, FixtureHost, Host};
use cestmoi::restore::{self, Options};

/// The fixture, and its package manager.
const SYSTEMS: [(&str, &str); 4] = [("fedora", "dnf"), ("rocky", "dnf"), ("arch", "pacman"), ("opensuse", "zypper")];

fn server(name: &str, test: &str, absent: &[&str]) -> Arc<FixtureHost> {
    let case = common::scratch(&format!("{test}-{name}-case"));
    std::fs::write(case.join("absent"), format!("{}\n", absent.join("\n"))).unwrap();
    Arc::new(
        FixtureHost::open(&common::fixture_dir(name))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&common::scratch(&format!("{test}-{name}")))
            .unwrap(),
    )
}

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

fn golden(name: &str, file: &str, actual: &str) {
    common::assert_golden(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected").join(name).join(file),
        actual,
    );
}

fn snapshot_file(host: &FixtureHost, relative: &str) -> String {
    host.read_to_string(&Path::new("/var/lib/moi/state/snapshot").join(relative)).unwrap_or_default()
}

/// Every file below a directory, with its size.
fn listing(host: &dyn Host, dir: &Path, out: &mut Vec<String>) {
    for name in host.read_dir(dir).unwrap_or_default() {
        let path = dir.join(&name);
        match host.symlink_metadata(&path).unwrap() {
            meta if meta.kind == FileKind::Dir => listing(host, &path, out),
            meta => out.push(format!("{} {}", path.display(), meta.size)),
        }
    }
}

#[test]
fn doctor_says_what_each_system_is_before_moi_is_set_up() {
    for (name, _) in SYSTEMS {
        let host = server(name, "systems-doctor", &["/etc/moi"]);
        let (code, out) = moi(&host, &["doctor"]);
        assert_eq!(code, 0, "nothing is in use yet: {out}");
        assert!(out.lines().next().unwrap().ends_with("Tested with moi."), "{out}");
        golden(name, "doctor.txt", &out);
        // what it runs only reads: how moi.service stands, for the parts table
        let run = host.commands_run();
        assert!(run.iter().all(|c| c.starts_with("systemctl show ")), "it only looked: {run:?}");
    }
}

#[test]
fn init_starts_with_the_overview_and_proposes_a_configuration() {
    for (name, _) in SYSTEMS {
        let host = server(name, "systems-init", &["/etc/moi"]);
        let (code, out) = moi(&host, &["init", "--dry-run"]);
        assert_eq!(code, 0, "{out}");
        assert!(out.starts_with(&format!("{name}: ")) && out.contains("\n  missing   Disk health"), "{out}");
        assert!(out.contains("\n/etc/moi/moi.toml would be:\n\n# moi.toml"), "{out}");
        assert!(
            !out.contains("moi would run") && !out.contains("To install") && host.asked().is_empty(),
            "a dry run offers nothing: {out}"
        );
    }
}

#[test]
fn a_snapshot_records_what_the_owner_chose_and_holds_and_leaves_no_trace() {
    for (name, manager) in SYSTEMS {
        let host = server(name, "systems-snapshot", &[]);
        let h: &dyn Host = host.as_ref();
        let mut before = Vec::new();
        for dir in ["/usr/lib/sysimage", "/var/lib/dnf", "/var/lib/pacman", "/var/lib/zypp", "/var/lib/rpm"] {
            listing(h, Path::new(dir), &mut before);
        }
        let (code, out) = moi(&host, &["snapshot", "--quiet"]);
        assert_eq!(code, 0, "{out}");
        let recorded = format!(
            "family: {}chosen by the owner:\n{}held:\n{}",
            snapshot_file(&host, "packages/family"),
            snapshot_file(&host, &format!("packages/{manager}-manual.txt")),
            snapshot_file(&host, &format!("packages/{manager}-hold.txt")),
        );
        golden(name, "packages.txt", &recorded);
        // the package the owner held, and the one they installed themselves (nothing is installed on
        // Arch without upgrading the system, so there the choice is the image's own)
        assert_eq!(snapshot_file(&host, &format!("packages/{manager}-hold.txt")), "bash\n");
        let chosen = snapshot_file(&host, &format!("packages/{manager}-manual.txt"));
        assert!(chosen.lines().any(|p| p == if manager == "pacman" { "base" } else { "tree" }), "{chosen}");
        // no cache, no log, no lock, no -shm next to a database: the package manager's files are as they were
        let mut after = Vec::new();
        for dir in ["/usr/lib/sysimage", "/var/lib/dnf", "/var/lib/pacman", "/var/lib/zypp", "/var/lib/rpm"] {
            listing(h, Path::new(dir), &mut after);
        }
        assert_eq!(before, after);
        assert!(!host.exists(Path::new("/var/lib/moi/tmp")));
        // only SUSE's database is asked through rpm; nothing else of the package manager is run
        let ran: Vec<String> = host
            .commands_run()
            .into_iter()
            .filter(|c| ["rpm", "dnf", "pacman", "zypper", "apt"].iter().any(|p| c.starts_with(p)))
            .collect();
        assert!(ran.iter().all(|c| name == "opensuse" && c.starts_with("rpm -qa --qf ")), "{ran:?}");
        // the context names this system's own commands
        moi(&host, &["context"]);
        let context = host.read_to_string(Path::new("/var/lib/moi/state/CONTEXT.md")).unwrap();
        assert!(context.contains(&format!("| Packages | {manager} — install `")), "{context}");
        assert!(
            context.contains(&format!("**{manager} (held back):** bash"))
                && !context.contains("apt-get")
                && !context.contains("**apt"),
            "{context}"
        );
    }
}

#[test]
fn the_audit_knows_which_files_no_package_owns_and_which_the_owner_changed() {
    for (name, _) in SYSTEMS {
        let host = server(name, "systems-audit", &[]);
        let (code, out) = moi(&host, &["audit"]);
        assert_eq!(code, 1, "the owner's file is a gap: {out}");
        let audit = host.read_to_string(Path::new("/var/lib/moi/state/audit.md")).unwrap();
        golden(name, "audit.md", &audit);
        assert!(!audit.contains("ownership is unknown"), "{audit}");
        // the one file the owner wrote, and nothing of the system's
        assert!(
            audit.contains("1 custom file(s) in /etc that no package owns") && audit.contains("\n/etc/myapp.conf\n"),
            "{audit}"
        );
        // the configuration file the owner changed, found by its checksum
        let changed = match name {
            "arch" => "/etc/makepkg.conf",
            "opensuse" => "/etc/zypp/needreboot",
            _ => "/etc/dnf/dnf.conf",
        };
        assert!(audit.contains(&format!("`{changed}` differs from the version its package ships")), "{audit}");
    }
}

/// Copy a tree from one path to another on the same host.
fn copy_tree(host: &dyn Host, source: &Path, target: &Path) {
    match host.symlink_metadata(source).unwrap().kind {
        FileKind::Dir => {
            host.create_dir_all(target, 0o755).unwrap();
            for name in host.read_dir(source).unwrap() {
                copy_tree(host, &source.join(&name), &target.join(&name));
            }
        }
        FileKind::Symlink => host.symlink(&host.read_link(source).unwrap(), target).unwrap(),
        _ => host.write(target, &host.read(source).unwrap(), 0o600).unwrap(),
    }
}

#[test]
fn a_dry_run_of_restore_uses_the_package_manager_of_the_system() {
    for (name, manager) in SYSTEMS {
        // the server's own bundle, restored onto a machine of the same system
        let host = server(name, "systems-restore", &[]);
        assert_eq!(moi(&host, &["snapshot", "--quiet"]).0, 0);
        let bundle = Path::new("/root/moi-bundle");
        copy_tree(host.as_ref(), Path::new("/var/lib/moi/state"), &bundle.join("var/lib/moi/state"));
        copy_tree(host.as_ref(), Path::new("/etc/moi"), &bundle.join("etc/moi"));
        let before = host.commands_run().len();
        let as_host: Arc<dyn Host> = host.clone();
        let mut out = Vec::new();
        restore::restore(&as_host, bundle, &Options { dry_run: true, ..Options::default() }, &mut out).unwrap();
        let out = String::from_utf8(out).unwrap();
        golden(name, "restore-dry-run.txt", &out);
        assert!(out.contains("    installing ") && out.contains(&format!(" {manager} packages\n")), "{out}");
        assert!(!out.contains("apt-get") && !out.contains(" apt "), "{out}");
        // a dry run asks only what leaves no trace: never dnf or zypper, whose answers fill their caches
        let asked: Vec<String> = host.commands_run().split_off(before);
        assert!(!asked.iter().any(|c| c.starts_with("dnf") || c.starts_with("zypper")), "{asked:?}");
    }
}

// ------------------------------------------------------------------ the screen

/// What each package manager answers about updates from the lists it has, as it was seen in a
/// container of the system: the command, its exit code, its output, and how many updates that is.
fn updates(name: &str) -> (&'static str, i32, &'static str, usize) {
    match name {
        "fedora" => (
            "dnf -C -q check-update",
            100,
            "Upgrades\naudit-libs.x86_64                    4.2.2-2.fc45      updates\ncurl.x86_64                          8.21.0-12.fc45    updates\ndnf5.x86_64                          5.4.9.0-1.fc45    updates\n",
            3,
        ),
        "rocky" => (
            "dnf -C -q check-update",
            100,
            "\ncurl.x86_64                           8.12.1-9.el10_3                     baseos\nvim-data.noarch                       2:9.1.083-26.el10_3                 baseos\nObsoleting Packages\ngrub2-tools.x86_64                    1:2.12-30.el10                      baseos\n    grub2-tools.x86_64                1:2.12-29.el10                      @baseos\n",
            2,
        ),
        // the package the owner holds back is not waiting
        "arch" => (
            "pacman -Qu",
            0,
            "bash 5.3.20-1 -> 5.3.21-1 [ignored]\ndbus 1.16.4-1 -> 1.16.6-1\nglibc 2.44+r78+gfcfb867c58ab-1 -> 2.44+r95+ga19add984c22-1\n",
            2,
        ),
        _ => (
            "zypper --non-interactive --no-refresh --quiet list-updates",
            0,
            "S | Repository | Name | Current Version | Available Version | Arch\n--+------------+------+-----------------+-------------------+-------\nv | repo-oss   | curl | 8.14.1-160000.3 | 8.14.1-160000.4   | x86_64\n",
            1,
        ),
    }
}

#[test]
fn the_screen_says_how_many_updates_wait_from_the_lists_the_system_has() {
    use cestmoi::config::{self, Paths};
    for (name, _) in SYSTEMS {
        let host = server(name, "systems-screen", &[]);
        let (command, status, output, count) = updates(name);
        host.add_command(command, status, output);
        let dyn_host: Arc<dyn Host> = host.clone();
        let loaded = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        let mut daemon = cestmoi::daemon::Daemon::new(dyn_host, loaded).unwrap();
        assert!(daemon.trigger("daily"), "{name}");
        daemon.tick().unwrap();

        let facts = cestmoi::screen::read(host.as_ref()).expect("the daily job wrote the screen");
        // the count, then the command of this system that installs them
        let said = if count == 1 { "1 update, with".to_string() } else { format!("{count} updates, with") };
        let item =
            facts.waiting.iter().find(|w| w.what == said).unwrap_or_else(|| panic!("{name}: {:?}", facts.waiting));
        // and the command of this system that installs them
        let upgrade = match name {
            "arch" => "sudo pacman -Syu",
            "opensuse" => "sudo zypper update",
            _ => "sudo dnf upgrade",
        };
        assert_eq!(item.command, upgrade, "{name}");
        // asked once, by the daily job, and no list was fetched for it
        let run = host.commands_run();
        assert_eq!(run.iter().filter(|c| c.as_str() == command).count(), 1, "{name}: {run:?}");
        let fetches = ["makecache", " refresh", "-Sy", "apt-get update"];
        assert!(!run.iter().any(|c| fetches.iter().any(|fetch| c.contains(fetch))), "{name}: {run:?}");
        // looking at the screen asks nothing again
        let (code, screen) = moi(&host, &[]);
        assert_eq!(code, 0, "{name}: {screen}");
        assert_eq!(host.commands_run().iter().filter(|c| c.as_str() == command).count(), 1, "{name}");
        golden(name, "screen.txt", &screen);
    }
}

#[test]
fn a_package_manager_without_lists_says_nothing_about_updates() {
    for (name, _) in SYSTEMS {
        let host = server(name, "systems-no-lists", &[]);
        let (command, ..) = updates(name);
        // dnf and pacman end with 1 before the first lists were fetched; zypper is not there at all
        if name != "opensuse" {
            host.add_command(command, 1, "");
        }
        let manager = cestmoi::system::detect(host.as_ref()).manager().unwrap();
        let known = manager.updates_asked(host.as_ref());
        // pacman ends with 1 for "none" as well, and says which on stderr only: no output is none
        assert_eq!(known, if name == "arch" { Some(0) } else { None }, "{name}");
        assert_eq!(manager.updates_counted(host.as_ref()), None, "{name}: nothing here counts by itself");
    }
}

#[test]
fn the_welcome_texts_of_these_systems_go_at_login_and_uninstall_puts_them_back() {
    use cestmoi::screen::login;
    let put = |host: &FixtureHost, path: &str, text: &str| {
        host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    };
    // Fedora and Rocky Linux: Cockpit's line is a link of its package into /run
    for name in ["fedora", "rocky"] {
        let host = server(name, "systems-login", &[]);
        let (cockpit, target) = (Path::new("/etc/motd.d/cockpit"), Path::new("../../run/cockpit/motd"));
        host.create_dir_all(Path::new("/etc/motd.d"), 0o755).unwrap();
        host.symlink(target, cockpit).unwrap();
        let question = login::question(host.as_ref());
        let yes = question.yes.clone().unwrap_or_default();
        assert!(yes.contains("The system's own text at login is turned off (/etc/motd.d/cockpit)."), "{name}: {yes}");
        assert!(question.undo.as_deref().is_some_and(|u| u.contains("`moi uninstall`")), "{name}: {question:?}");
        login::install(host.as_ref(), "/usr/bin/moi").unwrap();
        assert!(host.symlink_metadata(cockpit).is_err(), "{name}: the link is gone");
        let script = host.read_to_string(Path::new(login::SCRIPT)).unwrap();
        assert!(script.contains("# link /etc/motd.d/cockpit ../../run/cockpit/motd\n"), "{name}: {script}");
        // put back although Cockpit is not running, so that what the link leads to is not there
        assert_eq!(
            login::remove(host.as_ref()),
            Ok(Some("removed moi's screen from the login; the system's own text is back".to_string()))
        );
        assert_eq!(host.read_link(cockpit).unwrap(), target, "{name}");
        assert!(!login::installed(host.as_ref()));
    }
    // openSUSE: the greeting is the release package's file in /usr, silenced by a link of moi's
    let host = server("opensuse", "systems-login", &[]);
    put(&host, "/usr/lib/motd.d/welcome", "Have a lot of fun...\n");
    let off = Path::new("/etc/motd.d/welcome");
    assert!(login::question(host.as_ref()).yes.unwrap_or_default().contains("(/usr/lib/motd.d/welcome)"));
    login::install(host.as_ref(), "/usr/bin/moi").unwrap();
    assert_eq!(host.read_link(off).unwrap(), Path::new("/dev/null"));
    assert_eq!(host.read_to_string(Path::new("/usr/lib/motd.d/welcome")).unwrap(), "Have a lot of fun...\n");
    // again: nothing more to do, and one record
    login::install(host.as_ref(), "/usr/bin/moi").unwrap();
    let script = host.read_to_string(Path::new(login::SCRIPT)).unwrap();
    assert_eq!(script.matches("# mask /etc/motd.d/welcome /dev/null\n").count(), 1, "{script}");
    login::remove(host.as_ref()).unwrap();
    assert!(host.symlink_metadata(off).is_err() && !login::installed(host.as_ref()));
    // a file the owner put there since is the owner's: it stays
    login::install(host.as_ref(), "/usr/bin/moi").unwrap();
    host.remove_file(off).unwrap();
    put(&host, "/etc/motd.d/welcome", "mine\n");
    login::remove(host.as_ref()).unwrap();
    assert_eq!(host.read_to_string(off).unwrap(), "mine\n");
    // Arch shows nothing of its own: the question names nothing to turn off
    let arch = server("arch", "systems-login", &[]);
    assert!(!login::question(arch.as_ref()).yes.unwrap_or_default().contains("turned off"));
}
