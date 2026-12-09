//! The fixture servers of the systems moi is tested on besides Debian and Ubuntu (`fedora`, `rocky`,
//! `arch`, `opensuse`: recorded from their container images by `tests/fixtures/record.sh`): doctor,
//! init, snapshot, audit and a dry run of restore on each (ARCHITECTURE.md § The system).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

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
        assert!(host.commands_run().is_empty(), "it only looked: {:?}", host.commands_run());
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
