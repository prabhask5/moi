//! `moi restore`: the phases, the dry run, and the questions that are never answered for the user
//! (ARCHITECTURE.md § Restore and verify (Restore)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::host::{FileKind, FixtureHost, Host};
use cestmoi::restore::{self, Options};
use cestmoi::talk::Terminal as _;

const BUNDLE: &str = "/root/moi-bundle";

/// Copy a tree from one host to a path on another, through the hosts.
fn copy_tree(from: &dyn Host, source: &Path, to: &dyn Host, target: &Path) {
    match from.symlink_metadata(source).unwrap().kind {
        FileKind::Dir => {
            to.create_dir_all(target, 0o755).unwrap();
            for name in from.read_dir(source).unwrap() {
                copy_tree(from, &source.join(&name), to, &target.join(&name));
            }
        }
        FileKind::Symlink => to.symlink(&from.read_link(source).unwrap(), target).unwrap(),
        _ => to.write(target, &from.read(source).unwrap(), 0o600).unwrap(),
    }
}

/// Put the bundle of the atlas server (its state after a snapshot, and its `/etc/moi`) on `machine`.
fn put_bundle(test: &str, machine: &dyn Host) {
    let old: Arc<dyn Host> = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_overlay(&common::scratch(&format!("{test}-old")))
            .unwrap(),
    );
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["snapshot", "--quiet"]).unwrap(), old.clone(), &mut out).unwrap();
    let bundle = Path::new(BUNDLE);
    copy_tree(old.as_ref(), Path::new("/var/lib/moi/state"), machine, &bundle.join("var/lib/moi/state"));
    copy_tree(old.as_ref(), Path::new("/etc/moi"), machine, &bundle.join("etc/moi"));
}

/// A freshly installed machine (the `minimal` fixture, plus what an installer leaves) with the bundle on it.
fn new_machine(test: &str) -> Arc<FixtureHost> {
    // the system the old server ran: the same release of the same distribution
    machine_running(
        test,
        "PRETTY_NAME=\"Ubuntu 26.04.1 LTS\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"26.04\"\nVERSION_CODENAME=resolute\n",
        "sudo:x:27:ubuntu",
        &["apt-get", "snap", "systemctl"],
    )
}

const FEDORA: &str = "PRETTY_NAME=\"Fedora Linux 45 (Server Edition)\"\nID=fedora\nVERSION_ID=45\n";

/// The same, running another system than the old server did (ARCHITECTURE.md § Rebuilding on another system).
fn machine_running(test: &str, os_release: &str, admins: &str, tools: &[&str]) -> Arc<FixtureHost> {
    let fixture = common::minimal_rw(test);
    let write = |path: &str, text: &str| {
        fixture.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        fixture.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    };
    write("/etc/os-release", os_release);
    write("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\nubuntu:x:1001:1001:Ubuntu:/home/ubuntu:/bin/bash\n");
    write("/etc/group", &format!("root:x:0:\n{admins}\nubuntu:x:1001:\n"));
    write("/etc/fstab", "/dev/vda2 / ext4 defaults 0 1\n");
    for tool in tools {
        write(&format!("/usr/bin/{tool}"), "");
    }
    fixture.add_command("uname -m", 0, "x86_64\n");
    fixture.add_command(
        "lsblk -o NAME,SIZE,TYPE,FSTYPE,LABEL,MODEL,MOUNTPOINT -e7",
        0,
        "NAME   SIZE TYPE FSTYPE LABEL MODEL       MOUNTPOINT\nvda    100G disk              QEMU HARDDISK\n└─vda2 100G part ext4               /\nsdb    3.6T disk              WDC WD40\n",
    );
    put_bundle(test, fixture.as_ref());
    fixture
}

fn run(host: &Arc<FixtureHost>, options: &Options) -> (usize, String) {
    let host: Arc<dyn Host> = host.clone();
    let mut out = Vec::new();
    let warnings = restore::restore(&host, Path::new(BUNDLE), options, &mut out).unwrap();
    (warnings, String::from_utf8(out).unwrap())
}

fn only(phases: &[&str]) -> Options {
    Options { only: phases.iter().map(|p| (*p).to_string()).collect(), yes: true, ..Options::default() }
}

fn fstab(host: &FixtureHost) -> String {
    host.read_to_string(Path::new("/etc/fstab")).unwrap()
}

#[test]
fn list_shows_every_phase_in_order() {
    let host: Arc<dyn Host> = Arc::new(common::minimal());
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["restore", "--list"]).unwrap(), host, &mut out).unwrap();
    let names: Vec<String> =
        String::from_utf8(out).unwrap().lines().map(|l| l.split_whitespace().next().unwrap().to_string()).collect();
    assert_eq!(
        names,
        [
            "preflight",
            "packages",
            "users",
            "home",
            "storage",
            "dirs",
            "docker-engine",
            "data",
            "config",
            "ssh",
            "scripts",
            "incus",
            "docker",
            "moi",
            "systemd",
            "cron",
            "devbox",
            "metrics",
            "firewall",
            "monitors",
            "verify"
        ]
    );
}

#[test]
fn only_from_and_skip_select_phases() {
    let phases = |only: &[&str], from: Option<&str>, skip: &[&str]| {
        restore::selected(&Options {
            only: only.iter().map(|s| (*s).to_string()).collect(),
            from: from.map(str::to_string),
            skip: skip.iter().map(|s| (*s).to_string()).collect(),
            ..Options::default()
        })
    };
    assert_eq!(phases(&[], None, &[]).unwrap().len(), 21);
    assert_eq!(phases(&["cron", "users"], None, &[]).unwrap(), ["users", "cron"]);
    assert_eq!(phases(&[], Some("firewall"), &["monitors"]).unwrap(), ["firewall", "verify"]);
    let unknown = phases(&[], Some("disks"), &[]).unwrap_err().to_string();
    assert!(unknown.contains("there is no phase disks: `moi restore --list` shows the phases"), "{unknown}");
}

#[test]
fn a_directory_that_is_not_a_bundle_is_refused() {
    let host: Arc<dyn Host> = common::minimal_rw("restore-not-a-bundle");
    let error =
        restore::restore(&host, Path::new("/etc"), &Options::default(), &mut Vec::new()).unwrap_err().to_string();
    assert!(error.contains("is not a copy of moi's state from the old server"), "{error}");
}

#[test]
fn a_bundle_whose_configuration_this_moi_cannot_read_stops_the_restore_before_anything_is_changed() {
    let host = new_machine("restore-old-config");
    // the bundle of a server whose moi had a key this moi does not have
    let settings = Path::new(BUNDLE).join("etc/moi/moi.toml");
    let text = host.read_to_string(&settings).unwrap();
    let line = text.lines().count() + 2;
    host.write(&settings, format!("{text}\n[migrate]\nremove = [\"/opt/scripts/disk-audit.sh\"]\n").as_bytes(), 0o644)
        .unwrap();
    let before = (host.commands_run().len(), fstab(&host));
    let h: Arc<dyn Host> = host.clone();
    for options in [Options { yes: true, ..Options::default() }, Options { dry_run: true, ..Options::default() }] {
        let mut out = Vec::new();
        let error = restore::restore(&h, Path::new(BUNDLE), &options, &mut out).unwrap_err().to_string();
        assert_eq!(error, format!("{BUNDLE}/etc/moi/moi.toml:{line}:2: migrate: unknown key"));
        assert!(out.is_empty(), "{}", String::from_utf8_lossy(&out));
    }
    assert_eq!((host.commands_run().len(), fstab(&host)), before);
    assert!(!host.exists(Path::new(restore::LOG)), "not even a log");
}

#[test]
fn full_dry_run_on_a_new_machine_changes_nothing() {
    let host = new_machine("restore-dry-run");
    let before = host.commands_run().len();
    let (_, out) = run(&host, &Options { dry_run: true, ..Options::default() });
    common::assert_golden(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/atlas/restore-dry-run.txt"),
        &out,
    );
    // every phase is announced, in order
    let announced: Vec<&str> =
        out.lines().filter_map(|l| l.strip_prefix("==> phase: ")).map(|l| l.split(' ').next().unwrap()).collect();
    assert_eq!(announced.len(), 21);
    // every phase ends with one line of what it would change (before → after, why and its undo), or
    // says that it would change nothing
    let mut phases: Vec<(&str, Vec<&str>)> = Vec::new();
    for line in out.lines() {
        if let Some(phase) = line.strip_prefix("==> phase: ") {
            phases.push((phase.split(' ').next().unwrap(), Vec::new()));
        } else if let Some((_, lines)) = phases.last_mut()
            && (line.starts_with("  would change restore phase ") || line.starts_with("  restore phase "))
        {
            lines.push(line);
        }
    }
    for (phase, lines) in &phases {
        assert_eq!(lines.len(), 1, "{phase}: {lines:?}");
        let line = lines[0];
        if line == format!("  restore phase {phase}: nothing to change") {
            continue;
        }
        assert!(line.starts_with(&format!("  would change restore phase {phase}: ")), "{line}");
        assert!(line.contains(" → ") && line.contains("; because ") && line.contains("; undo: "), "{line}");
        let undo = line.split("; undo: ").last().unwrap();
        assert!(undo.starts_with("`moi ") || undo.starts_with("none"), "{phase}: {undo}");
    }
    let line_of = |phase: &str| phases.iter().find(|(name, _)| *name == phase).unwrap().1[0];
    for phase in ["dirs", "firewall", "moi"] {
        assert!(line_of(phase).starts_with("  would change"), "{}", line_of(phase));
    }
    let data = line_of("data");
    assert!(data.contains("restic restore") && data.contains("no .pre-moi copy of it is kept"), "{data}");
    assert!(data.contains("; undo: none: restic writes over the files that are here"), "{data}");
    assert!(data.contains("on this machine and written over: /etc/moi; "), "{data}");
    // Beszel is not in use on atlas, and the monitors phase only looks
    for phase in ["metrics", "monitors"] {
        assert_eq!(line_of(phase), format!("  restore phase {phase}: nothing to change"));
    }
    // only questions were asked of the machine
    let ran = host.commands_run()[before..].to_vec();
    for line in &ran {
        // `systemctl show`: whether moi's daemon runs, which the parts of moi are judged by
        let reads = ["uname ", "apt-cache ", "lsblk ", "blkid ", "restic snapshots ", "systemctl show "];
        assert!(reads.iter().any(|r| line.starts_with(r)), "a dry run ran `{line}`");
    }
    assert!(host.asked().is_empty(), "a dry run asked: {:?}", host.asked());
    assert_eq!(fstab(&host), "/dev/vda2 / ext4 defaults 0 1\n");
    assert!(!host.exists(Path::new("/var/lib/moi/restore/restore.log")));
    assert!(!host.exists(Path::new("/etc/ssh/sshd_config.d")));
}

#[test]
fn a_disk_that_was_moved_over_is_recognized_by_its_uuid() {
    let host = new_machine("restore-moved-disk");
    host.add_command("blkid -U aaaaaaaa-0000-4000-8000-000000000001", 0, "/dev/sdc1\n");
    for command in ["mkdir -p /mnt/storage", "systemctl daemon-reload", "mount -a"] {
        host.add_command(command, 0, "");
    }
    let (warnings, out) = run(&host, &only(&["storage"]));
    assert_eq!(warnings, 0, "{out}");
    assert!(out.contains("the SAME filesystem is present here (/dev/sdc1)"), "{out}");
    // mounted where it was, by the name the old fstab used; nobody was asked for a device
    assert_eq!(fstab(&host), "/dev/vda2 / ext4 defaults 0 1\nLABEL=storage /mnt/storage ext4 defaults,nofail 0 2\n");
    assert!(host.asked().is_empty(), "{:?}", host.asked());
    assert!(!host.commands_run().iter().any(|c| c.starts_with("mkfs")));
    // the fstab that was there is kept
    let kept: Vec<String> =
        host.read_dir(Path::new("/etc")).unwrap().into_iter().filter(|n| n.starts_with("fstab.pre-moi.")).collect();
    assert_eq!(kept.len(), 1);
    assert!(host.read_to_string(Path::new("/var/lib/moi/restore/restore.log")).unwrap().contains("==> phase: storage"));
}

fn empty_disk(test: &str) -> Arc<FixtureHost> {
    let host = new_machine(test);
    host.create_dir_all(Path::new("/dev"), 0o755).unwrap();
    host.write(Path::new("/dev/sdb1"), b"", 0o600).unwrap();
    host.add_command("blkid -U aaaaaaaa-0000-4000-8000-000000000001", 2, "");
    host.add_command_then("blkid -o value -s TYPE /dev/sdb1", 0, "");
    host.add_command("blkid -o value -s UUID /dev/sdb1", 0, "bbbbbbbb-0000-4000-8000-000000000002\n");
    for command in ["mkfs -t ext4 -L storage /dev/sdb1", "mkdir -p /mnt/storage", "systemctl daemon-reload", "mount -a"]
    {
        host.add_command(command, 0, "");
    }
    host
}

#[test]
fn a_disk_is_formatted_only_for_someone_who_types_format_and_its_name() {
    // `--yes` is on in both runs: it answers neither question
    let host = empty_disk("restore-format-refused");
    host.answer("/dev/sdb1");
    host.answer("yes");
    let (_, out) = run(&host, &only(&["storage"]));
    assert!(
        host.asked().iter().any(|q| q.starts_with("\nFormat /dev/sdb1 for /mnt/storage\n")
            && q.ends_with("Type \"FORMAT /dev/sdb1\" to format it: ")),
        "{:?}",
        host.asked()
    );
    assert!(!host.commands_run().iter().any(|c| c.starts_with("mkfs")), "{:?}", host.commands_run());
    assert!(out.contains("skipped /mnt/storage"), "{out}");
    assert_eq!(fstab(&host), "/dev/vda2 / ext4 defaults 0 1\n");

    let host = empty_disk("restore-format-typed");
    host.answer("/dev/sdb1");
    host.answer("FORMAT /dev/sdb1");
    let (warnings, out) = run(&host, &only(&["storage"]));
    assert_eq!(warnings, 0, "{out}");
    assert!(host.commands_run().iter().any(|c| c == "mkfs -t ext4 -L storage /dev/sdb1"), "{:?}", host.commands_run());
    assert_eq!(
        fstab(&host),
        "/dev/vda2 / ext4 defaults 0 1\nUUID=bbbbbbbb-0000-4000-8000-000000000002 /mnt/storage ext4 defaults,nofail 0 2\n"
    );
}

#[test]
fn nobody_at_the_terminal_means_no_device_and_no_format() {
    let host = empty_disk("restore-format-nobody");
    let (_, out) = run(&host, &only(&["storage"]));
    assert!(out.contains("skipped /mnt/storage"), "{out}");
    assert!(!host.commands_run().iter().any(|c| c.starts_with("mkfs")));
}

#[test]
fn restored_files_keep_what_they_replace() {
    let host = new_machine("restore-pre-moi");
    host.create_dir_all(Path::new("/etc/ssh/sshd_config.d"), 0o755).unwrap();
    let existing =
        host.read_dir(&Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files/etc/ssh/sshd_config.d")).unwrap();
    let name = existing.first().expect("the atlas snapshot keeps an sshd drop-in");
    let target = Path::new("/etc/ssh/sshd_config.d").join(name);
    host.write(&target, b"PasswordAuthentication yes\n", 0o600).unwrap();
    // the way back is on disk while the phase runs, so a restore killed halfway is undone up to where
    // it stopped. Read when the phase sets the hostname, after its files
    let midway = Arc::new(std::sync::Mutex::new(None::<String>));
    {
        let (host, midway) = (host.clone(), Arc::clone(&midway));
        host.clone().on_command(
            "hostnamectl set-hostname atlas",
            Arc::new(move || {
                *midway.lock().unwrap() = host.read_to_string(Path::new("/var/lib/moi/restore/undo/config.json")).ok();
            }),
        );
    }
    let (_, out) = run(&host, &only(&["config"]));
    let seen = midway.lock().unwrap().clone().expect("the way back was there while the phase ran");
    assert!(seen.contains(&target.display().to_string()), "{seen}");
    assert!(out.contains("files under /etc put back"), "{out}");
    let kept = host.read_to_string(Path::new(&format!("{}.pre-moi", target.display()))).unwrap();
    assert_eq!(kept, "PasswordAuthentication yes\n");
    assert_ne!(host.read_to_string(&target).unwrap(), kept);
    // never copied between machines
    assert_eq!(host.read_to_string(Path::new("/etc/fstab")).unwrap(), "/dev/vda2 / ext4 defaults 0 1\n");
    assert!(
        out.contains("the network configuration is NOT applied")
            || !host.exists(&Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files/etc/netplan"))
    );
    assert!(!host.commands_run().iter().any(|c| c.starts_with("netplan")));
}

/// The atlas machine itself as the target (Docker, firewall tools and Kuma answer there), with its
/// own bundle on it.
fn same_machine(test: &str, case: Option<&Path>) -> Arc<FixtureHost> {
    let mut fixture = FixtureHost::open(&common::fixture_dir("atlas")).unwrap();
    if let Some(case) = case {
        fixture = fixture.with_case(case).unwrap();
    }
    let fixture = Arc::new(fixture.with_overlay(&common::scratch(test)).unwrap());
    put_bundle(test, fixture.as_ref());
    fixture
}

#[test]
fn the_data_comes_back_from_the_latest_snapshot_of_the_old_servers_repository() {
    let host = new_machine("restore-data");
    host.add_command(
        "restic snapshots --tag nightly --json",
        0,
        r#"[{"time":"2026-11-24T03:31:00Z","id":"1111aaaa","short_id":"1111"},{"time":"2026-11-24T22:31:00.123456789-05:00","id":"2222bbbb","short_id":"2222"}]"#,
    );
    host.add_command("restic restore 2222bbbb --target /", 0, "");
    host.add_command("mkdir -p /mnt/storage/media", 0, "");
    host.add_command("mkdir -p /var/lib/incus", 0, "");
    let (warnings, out) = run(&host, &only(&["data"]));
    assert_eq!(warnings, 0, "{out}");
    // restic's time as this server's clock reads it, with the zone
    assert!(out.contains("latest `nightly` snapshot: 2222 from 2026-11-25 03:31 UTC"), "{out}");
    assert!(
        out.contains("not in the backup: /mnt/storage/media — media library — temporary, re-downloadable"),
        "{out}"
    );
    let ran = host.commands_run();
    assert!(ran.iter().any(|c| c == "restic restore 2222bbbb --target /"), "{ran:?}");
    // what is never backed up gets its place back, empty
    assert!(ran.iter().any(|c| c == "mkdir -p /mnt/storage/media"), "{ran:?}");
    // the repository and its password come from the bundle's secrets, in the environment only
    let env = host.environment_of("restic restore");
    assert!(env.iter().any(|(k, v)| k == "RESTIC_REPOSITORY" && v == "FAKE-restic_repository-value"), "{env:?}");
    assert!(env.iter().any(|(k, _)| k == "RESTIC_PASSWORD"), "{env:?}");
    assert!(!ran.iter().any(|c| c.contains("FAKE")), "a secret on a command line: {ran:?}");

    // a named snapshot instead
    let host = new_machine("restore-data-named");
    host.add_command("restic restore 1111aaaa --target /", 0, "");
    let options = Options { snapshot: Some("1111aaaa".to_string()), ..only(&["data"]) };
    run(&host, &options);
    assert!(host.commands_run().iter().any(|c| c == "restic restore 1111aaaa --target /"));
    assert!(!host.commands_run().iter().any(|c| c.starts_with("restic snapshots")));
}

const OUTLINE_DUMP: &str = "CREATE ROLE outline;\nCREATE DATABASE outline;\n";

/// A machine where outline's database is empty and has a dump, whose load may fail.
fn outline_to_load(test: &str, load_fails: Option<(&str, &str)>) -> Arc<FixtureHost> {
    // outline's database has an empty data directory (a new disk); the others kept theirs
    let case = common::scratch(&format!("{test}-case"));
    std::fs::write(case.join("absent"), "/opt/services/outline/pgdata\n").unwrap();
    let exec = case.join("docker/exec/outline-postgres");
    std::fs::create_dir_all(&exec).unwrap();
    for line in ["sh -c pg_isready -q -h 127.0.0.1 -U outline", "psql -q -h 127.0.0.1 -U outline -d postgres -f -"] {
        std::fs::write(exec.join(format!("{}.out", FixtureHost::command_key(line))), "").unwrap();
    }
    if let Some((exit, said)) = load_fails {
        let key = FixtureHost::command_key("psql -q -h 127.0.0.1 -U outline -d postgres -f -");
        std::fs::write(exec.join(format!("{key}.exit")), exit).unwrap();
        std::fs::write(exec.join(format!("{key}.err")), said).unwrap();
    }
    let host = same_machine(test, Some(&case));
    host.create_dir_all(Path::new("/opt/services/outline/pgdata"), 0o700).unwrap();
    let mut gz = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(&mut gz, OUTLINE_DUMP.as_bytes()).unwrap();
    host.create_dir_all(Path::new("/mnt/storage/backups/2026-11-26_0330/db"), 0o700).unwrap();
    host.write(
        Path::new("/mnt/storage/backups/2026-11-26_0330/db/outline-postgres.sql.gz"),
        &gz.finish().unwrap(),
        0o600,
    )
    .unwrap();
    for kept in ["/mnt/storage/database/db-data", "/opt/yams/config/bookorbit-db"] {
        host.create_dir_all(Path::new(kept), 0o700).unwrap();
        host.write(&Path::new(kept).join("PG_VERSION"), b"18\n", 0o600).unwrap();
    }
    host.add_command_then("docker compose ...", 0, "");
    host
}

#[test]
fn a_dump_that_is_not_loaded_to_its_end_is_a_warning() {
    let host = outline_to_load("restore-db-cut-off", Some(("2", "connection to server was lost\n")));
    let (_, out) = run(&host, &only(&["docker"]));
    assert!(
        out.contains("outline-postgres: could not load all of /mnt/storage/backups/2026-11-26_0330/db/outline-postgres.sql.gz: exit 2: connection to server was lost"),
        "{out}"
    );
    assert!(!out.contains("outline-postgres: dump loaded"), "{out}");
}

/// How often outline as a whole was started, and what restore said of it, when its first `fails` starts
/// fail and its image is on this machine or not.
fn outline_started(test: &str, fails: usize, image_here: bool) -> (usize, String) {
    let host = outline_to_load(test, None);
    let (_, _) = run(&host, &only(&["docker"]));
    let up = host
        .commands_run()
        .into_iter()
        .find(|c| c.starts_with("docker compose -p outline ") && c.ends_with(" up -d"))
        .unwrap();
    let images = format!("{}config --images", up.strip_suffix("up -d").unwrap());

    let host = outline_to_load(&format!("{test}-again"), None);
    host.add_command_then(&images, 0, "registry.example.com/outline:1\n");
    host.add_command(
        "docker image inspect --format {{.Id}} registry.example.com/outline:1",
        i32::from(!image_here),
        "",
    );
    for _ in 0..fails {
        host.add_command_then(&up, 1, "");
    }
    host.add_command_then(&up, 0, "");
    let (_, out) = run(&host, &only(&["docker"]));
    (host.commands_run().iter().filter(|c| **c == up).count(), out)
}

#[test]
fn a_stack_whose_image_could_not_be_downloaded_is_started_again() {
    let (tries, out) = outline_started("restore-image-again", 2, false);
    assert_eq!(tries, 3);
    assert!(!out.contains("stack outline did not start"), "{out}");
}

#[test]
fn a_stack_whose_image_never_comes_is_said_with_the_command_that_tries_again() {
    let (tries, out) = outline_started("restore-image-away", 3, false);
    assert_eq!(tries, 3);
    assert!(
        out.contains("stack outline did not start: an image of it could not be downloaded. `moi restore --only docker` tries again"),
        "{out}"
    );
}

#[test]
fn a_stack_that_does_not_start_for_another_reason_is_said_at_once() {
    let (tries, out) = outline_started("restore-no-start", 1, true);
    assert_eq!(tries, 1);
    assert!(out.contains("stack outline did not start: docker compose -p outline "), "{out}");
}

#[test]
fn databases_come_up_first_and_an_empty_one_is_loaded_from_its_dump() {
    let host = outline_to_load("restore-db-first", None);
    let (_, out) = run(&host, &only(&["docker"]));
    let compose: Vec<String> =
        host.commands_run().into_iter().filter(|c| c.starts_with("docker compose -p outline ")).collect();
    let ends: Vec<&str> = compose.iter().map(|c| c.rsplit(".env ").next().unwrap()).collect();
    assert_eq!(ends, ["pull -q --ignore-pull-failures", "up -d postgres", "up -d"], "{compose:?}");
    // the dump went into the database's standard input, between the two `up`s
    assert!(
        out.contains("outline-postgres: dump loaded (/mnt/storage/backups/2026-11-26_0330/db/outline-postgres.sql.gz)"),
        "{out}"
    );
    let sent = host.docker_sent();
    let loaded: Vec<&(String, Vec<u8>)> = sent
        .iter()
        .filter(|(line, _)| line.starts_with("POST /exec/") && line.ends_with("-outline-postgres/start"))
        .collect();
    assert!(
        loaded.iter().any(|(_, input)| input == OUTLINE_DUMP.as_bytes()),
        "{:?}",
        sent.iter().map(|(l, _)| l).collect::<Vec<_>>()
    );
    let psql = sent
        .iter()
        .find(|(line, body)| {
            line == "POST /containers/outline-postgres/exec" && String::from_utf8_lossy(body).contains("psql")
        })
        .unwrap();
    let spec: serde_json::Value = serde_json::from_slice(&psql.1).unwrap();
    assert_eq!(spec["AttachStdin"], true);
    assert_eq!(spec["Env"], serde_json::json!(["PGPASSWORD=FAKEoutlinedbpass"]));
    // a database whose data is there is left alone
    assert!(out.contains("supabase-db: its data directory has data"), "{out}");
    assert!(!sent.iter().any(|(line, _)| line == "POST /containers/supabase-db/exec"));
    // what already exists on this machine is not created again
    let requests = host.docker_requests();
    assert!(
        !requests.iter().any(|r| r.starts_with("POST /networks/create")
            || r.starts_with("POST /services/create")
            || r.starts_with("POST /swarm/init")),
        "{requests:?}"
    );
    // a stack that was stopped on the old server stays stopped
    assert!(out.contains("stack old-wiki was not running on the old server"), "{out}");
    assert!(!host.commands_run().iter().any(|c| c.starts_with("docker compose -p old-wiki ")));
}

const SAVED_V4: &str = "/var/lib/moi/archive/firewall/2026-11-26T170000Z.v4.rules";
const SAVED_V6: &str = "/var/lib/moi/archive/firewall/2026-11-26T170000Z.v6.rules";

fn over_ssh(test: &str) -> Arc<FixtureHost> {
    let host = same_machine(test, None);
    host.set_env("SSH_CONNECTION", "203.0.113.5 50000 192.0.2.10 22");
    host.add_command(
        &format!("systemd-run --quiet --collect --unit=moi-firewall-rollback --on-active=90s /bin/sh -c iptables-restore '{SAVED_V4}'; ip6tables-restore '{SAVED_V6}'"),
        0,
        "",
    );
    host.add_command("systemctl stop moi-firewall-rollback.timer", 0, "");
    host.add_command(&format!("iptables-restore {SAVED_V4}"), 0, "");
    host.add_command(&format!("ip6tables-restore {SAVED_V6}"), 0, "");
    host
}

fn firewall_commands(host: &FixtureHost) -> Vec<String> {
    host.commands_run().into_iter().filter(|c| c.contains("tables-restore") || c.starts_with("systemd-run")).collect()
}

#[test]
fn the_firewall_is_never_applied_on_yes_alone() {
    // `--yes` is on; nobody types the confirmation
    let host = over_ssh("restore-firewall-unasked");
    let (_, out) = run(&host, &only(&["firewall"]));
    assert!(
        out.contains("the firewall was not changed: on this server, `moi firewall apply` when you are ready"),
        "{out}"
    );
    assert!(firewall_commands(&host).is_empty(), "{:?}", firewall_commands(&host));
    // asked also where stdin is no terminal (the word may come through a pipe); `--yes` does not answer it
    assert_eq!(host.asked().len(), 1, "{:?}", host.asked());
}

#[test]
fn a_firewall_that_is_not_confirmed_over_ssh_is_rolled_back() {
    let host = over_ssh("restore-firewall-rollback");
    host.answer("yes"); // apply it — and then the session is cut off: no second answer
    let (warnings, out) = run(&host, &only(&["firewall"]));
    assert_eq!(warnings, 1, "{out}");
    assert!(
        out.contains("WARN: the firewall was not applied: not confirmed within 60 seconds: the firewall rules there were before are back in place"),
        "{out}"
    );
    // the ending names the phase that warned, as the command that runs it again
    assert!(out.contains("`moi restore --only firewall` runs that phase again"), "{out}");
    let commands = firewall_commands(&host);
    let position = |needle: &str| {
        commands.iter().position(|c| c.starts_with(needle)).unwrap_or_else(|| panic!("{needle} not run: {commands:?}"))
    };
    assert!(
        position("systemd-run") < position("iptables-restore --noflush"),
        "the way back is arranged first: {commands:?}"
    );
    assert!(position("iptables-restore --noflush") < position(&format!("iptables-restore {SAVED_V4}")), "{commands:?}");
    assert!(commands.contains(&format!("ip6tables-restore {SAVED_V6}")), "{commands:?}");

    // confirmed: kept
    let host = over_ssh("restore-firewall-kept");
    host.answer("yes");
    host.answer("yes");
    let (warnings, out) = run(&host, &only(&["firewall"]));
    assert_eq!(warnings, 0, "{out}");
    assert!(out.contains("firewall applied: "), "{out}");
    assert!(!firewall_commands(&host).contains(&format!("iptables-restore {SAVED_V4}")));
}

#[test]
fn every_phase_asks_first_and_a_declined_one_is_skipped() {
    let host = new_machine("restore-declined");
    host.answer("n");
    let options = Options { only: vec!["users".to_string()], ..Options::default() };
    let (warnings, out) = run(&host, &options);
    assert_eq!(warnings, 0);
    let asked = host.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].starts_with("\nThe phase users: groups and users"), "{asked:#?}");
    assert!(asked[0].contains("  If no:    it is skipped and nothing in it changes"), "{asked:#?}");
    assert!(asked[0].ends_with("Run it? [Y/n] "), "{asked:#?}");
    assert!(out.contains("    skipped: nothing in it was changed"), "{out}");
    assert!(!host.commands_run().iter().any(|c| c.starts_with("useradd") || c.starts_with("groupadd")));
}

#[test]
fn users_come_back_with_their_ids_and_the_password_hash_stays_off_the_command_line() {
    let host = new_machine("restore-users");
    for command in [
        "groupadd -g 1000 alex",
        "useradd -u 1000 -g 1000 -d /home/alex -m -s /bin/bash -c Alex alex",
        "chpasswd -e",
        "usermod -aG sudo alex",
        "groupadd -r docker",
        "usermod -aG docker alex",
        "groupadd -r incus-admin",
        "usermod -aG incus-admin alex",
    ] {
        host.add_command(command, 0, "");
    }
    let (warnings, out) = run(&host, &only(&["users"]));
    assert_eq!(warnings, 0, "{out}");
    let ran: Vec<String> = host
        .commands_run()
        .into_iter()
        .filter(|c| c.contains("add") || c.contains("mod") || c.contains("passwd"))
        .collect();
    assert_eq!(ran[0], "groupadd -g 1000 alex");
    assert_eq!(ran[1], "useradd -u 1000 -g 1000 -d /home/alex -m -s /bin/bash -c Alex alex");
    assert!(
        ran.contains(&"groupadd -r docker".to_string()) && ran.contains(&"usermod -aG docker alex".to_string()),
        "{ran:?}"
    );
    // root is never recreated; the hash goes in on standard input
    assert!(!ran.iter().any(|c| c.contains(" root")), "{ran:?}");
    let inputs = host.inputs();
    let (_, input) = inputs.iter().find(|(command, _)| command == "chpasswd -e").expect("chpasswd got input");
    assert!(input.starts_with("alex:$"), "{input}");
    let log = host.read_to_string(Path::new("/var/lib/moi/restore/restore.log")).unwrap();
    assert!(!log.contains(input.trim().split(':').nth(1).unwrap()), "the hash is in the log");
}

#[test]
fn a_service_with_docker_secrets_is_named_not_recreated() {
    // Docker never gives a secret's value back: such a service cannot be rebuilt from what was captured
    let host = new_machine("restore-swarm-secrets");
    let file = Path::new(BUNDLE).join("var/lib/moi/state/snapshot/docker/services.json");
    let mut services: serde_json::Value = serde_json::from_slice(&host.read(&file).unwrap()).unwrap();
    for service in services.as_array_mut().unwrap() {
        if service["name"] == "dokploy-postgres" {
            service["secrets"] = serde_json::json!(["dokploy_postgres_password"]);
        }
    }
    host.write(&file, services.to_string().as_bytes(), 0o600).unwrap();
    let (_, out) = run(&host, &Options { dry_run: true, only: vec!["docker".to_string()], ..Options::default() });
    assert!(
        out.contains("WARN: service dokploy-postgres uses Docker secrets or configs (dokploy_postgres_password) whose values Docker does not give back"),
        "{out}"
    );
    assert!(!out.contains("create service dokploy-postgres"), "{out}");
    assert!(out.contains("create service dokploy (dokploy/dokploy:v0.31.0)"), "{out}");
}

#[test]
fn the_directory_tree_stops_at_a_database_data_directory() {
    // a database initializes only an empty directory: its subdirectories are its own to create
    let host = new_machine("restore-dirs-db");
    let trees = Path::new(BUNDLE).join("var/lib/moi/state/volatile/trees");
    let file = host.read_dir(&trees).unwrap().into_iter().find(|n| n.contains("opt")).expect("a tree of /opt");
    let mut tree = host.read_to_string(&trees.join(&file)).unwrap();
    tree.push_str(
        "0700\troot\troot\t/opt/services/outline/pgdata\n0700\troot\troot\t/opt/services/outline/pgdata/base\n",
    );
    host.write(&trees.join(&file), tree.as_bytes(), 0o600).unwrap();
    host.create_dir_all(Path::new("/opt"), 0o755).unwrap();
    let (_, out) = run(&host, &only(&["dirs"]));
    assert!(host.exists(Path::new("/opt/services/outline/pgdata")), "{out}");
    assert!(!host.exists(Path::new("/opt/services/outline/pgdata/base")), "{out}");
}

#[test]
fn a_rebuild_on_another_family_says_what_that_means_first_and_asks() {
    let host = machine_running("restore-other-family", FEDORA, "wheel:x:10:ubuntu", &["dnf", "rpm", "systemctl"]);
    let before = fstab(&host);
    let (_, out) = run(&host, &Options { dry_run: true, ..Options::default() });
    common::assert_golden(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/atlas/restore-dry-run-fedora.txt"),
        &out,
    );
    // a no: nothing is changed
    host.answer("n");
    let (_, out) = run(&host, &Options::default());
    assert!(out.contains("another family of systems (dnf here, apt there)"), "{out}");
    assert!(out.ends_with("stopped: nothing was changed on this machine\n"), "{out}");
    assert!(!out.contains("==> phase"), "{out}");
    assert_eq!(fstab(&host), before);
    assert!(!host.exists(Path::new(restore::LOG).parent().unwrap().join("network-old").as_path()));
    let asked = host.asked();
    assert!(
        asked.last().is_some_and(|q| q.ends_with("Rebuild the old server on this other system? [Y/n] ")),
        "{asked:#?}"
    );
}

#[test]
fn on_another_family_packages_are_listed_the_systems_own_files_stay_and_the_network_is_kept_for_reading() {
    let host =
        machine_running("restore-other-family-phases", FEDORA, "wheel:x:10:ubuntu", &["dnf", "rpm", "systemctl"]);
    for line in
        ["groupadd...", "useradd...", "usermod...", "chpasswd...", "hostnamectl...", "timedatectl...", "sysctl..."]
    {
        host.add_command(line, 0, "");
    }
    host.write(Path::new("/etc/nsswitch.conf"), b"passwd: files sss systemd\n", 0o644).unwrap();
    let bundle_etc = Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files/etc");
    let old = |path: &str, text: &str| {
        let file = bundle_etc.join(path);
        host.create_dir_all(file.parent().unwrap(), 0o755).unwrap();
        host.write(&file, text.as_bytes(), 0o644).unwrap();
    };
    old("nsswitch.conf", "passwd: files systemd\n");
    old("alternatives/editor", "/usr/bin/vim.basic\n");
    old("NetworkManager/system-connections/home.nmconnection", "[wifi-security]\npsk=<masked by moi>\n");
    old("netplan/50-cloud-init.yaml", "network:\n  version: 2\n");

    let (_, out) = run(&host, &only(&["packages", "users", "config"]));
    let ran = host.commands_run();
    // listed, not installed: no package of the old list, no repository of the old system
    assert!(out.contains("none is installed from the old list"), "{out}");
    assert!(!ran.iter().any(|c| c.starts_with("dnf install") && c.contains("smartmontools")), "{ran:?}");
    assert!(!host.exists(Path::new("/etc/apt")));
    // the group that may become root is `wheel` here
    assert!(out.contains("members of sudo (may become root there) go into wheel, its name here"), "{out}");
    assert!(ran.contains(&"usermod -aG wheel alex".to_string()), "{ran:?}");
    assert!(!ran.iter().any(|c| c.contains("-aG sudo")), "{ran:?}");
    // the user's own files are back; what is this system's machinery stays as it is here
    assert!(host.exists(Path::new("/etc/host-firewall")));
    assert_eq!(host.read_to_string(Path::new("/etc/nsswitch.conf")).unwrap(), "passwd: files sss systemd\n");
    assert!(!host.exists(Path::new("/etc/alternatives/editor")));
    assert!(
        out.contains(" of /etc stay as Fedora Linux 45 (Server Edition) has them")
            || out.contains(" of /etc stays as Fedora Linux 45 (Server Edition) has them"),
        "{out}"
    );
    // no network configuration of the old machine is in force here: all of it is kept for reading
    assert!(!host.exists(Path::new("/etc/NetworkManager/system-connections/home.nmconnection")));
    assert!(!host.exists(Path::new("/etc/netplan")));
    let kept = Path::new("/var/lib/moi/restore/network-old");
    assert!(host.exists(&kept.join("NetworkManager/system-connections/home.nmconnection")));
    assert!(host.exists(&kept.join("netplan/50-cloud-init.yaml")));
    assert!(out.contains("the network configuration is NOT applied"), "{out}");
    assert!(out.contains("the old NetworkManager files are in /var/lib/moi/restore/network-old"), "{out}");
}

#[test]
fn another_release_of_the_same_distribution_is_another_system_and_the_same_one_is_not() {
    let noble = "PRETTY_NAME=\"Ubuntu 24.04.3 LTS\"\nID=ubuntu\nID_LIKE=debian\nVERSION_ID=\"24.04\"\n";
    let host = machine_running("restore-other-version", noble, "sudo:x:27:ubuntu", &["apt-get", "systemctl"]);
    let (_, out) = run(&host, &Options { dry_run: true, only: vec!["packages".into()], ..Options::default() });
    assert!(out.contains("This machine runs Ubuntu 24.04.3 LTS; the old server ran Ubuntu 26.04.1 LTS: another version of the system."), "{out}");
    assert!(out.contains("none is installed from the old list"), "{out}");
    assert!(!out.contains("apt-get install -y -q smartmontools") && !out.contains("/etc/apt"), "{out}");
    // the same release: as before, with repositories, packages and held versions
    let host = new_machine("restore-same-version");
    let (_, out) = run(&host, &Options { dry_run: true, only: vec!["packages".into()], ..Options::default() });
    assert!(!out.contains("the old server ran"), "{out}");
    assert!(
        // bash is Essential: the system's own, never the user's choice
        out.contains("apt-get install -y -q chrony docker-compose-v2 docker.io incus restic smartmontools"),
        "{out}"
    );
}

#[test]
fn the_screen_at_login_comes_back_set_up_for_this_machine() {
    let host = new_machine("restore-login");
    let files = Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files");
    let put = |path: &Path, text: &str, mode: u32| {
        host.create_dir_all(path.parent().unwrap(), 0o755).unwrap();
        host.write(path, text.as_bytes(), mode).unwrap();
    };
    // the old server showed it, and wrote down a file of its own system that this one does not have
    put(
        &files.join("etc/profile.d/moi.sh"),
        "# Written by `moi init`, removed by `moi uninstall`: moi's screen at login.\n# off /etc/update-motd.d/10-help-text 755\n",
        0o644,
    );
    put(Path::new("/usr/local/bin/moi"), "#!moi\n", 0o755);
    put(Path::new("/etc/update-motd.d/00-header"), "#!/bin/sh\n", 0o755);
    for command in ["systemctl daemon-reload", "systemctl enable --now moi.service"] {
        host.add_command(command, 0, "");
    }
    run(&host, &only(&["config", "moi"]));
    let changes = host.changes().since(0);
    assert!(
        changes
            .iter()
            .any(|c| c.what == "/etc/profile.d/moi.sh" && c.why == "the old server showed moi's screen at login"),
        "{changes:#?}"
    );
    let script = host.read_to_string(Path::new("/etc/profile.d/moi.sh")).unwrap();
    assert!(script.contains("# off /etc/update-motd.d/00-header 755\n"), "{script}");
    assert!(!script.contains("10-help-text"), "the old server's record is not this machine's: {script}");
    assert_eq!(host.metadata(Path::new("/etc/update-motd.d/00-header")).unwrap().mode, 0o644);
    // the phase again: the screen is shown at login already, and that is no change
    let made = host.changes().since(0).len();
    run(&host, &only(&["moi"]));
    let again = host.changes().since(0)[made..].to_vec();
    assert!(!again.iter().any(|c| c.what == "/etc/profile.d/moi.sh"), "{again:#?}");

    // a server that did not show it: nothing at login changes
    let host = new_machine("restore-no-login");
    host.add_command("systemctl daemon-reload", 0, "");
    host.add_command("systemctl enable --now moi.service", 0, "");
    let (_, out) = run(&host, &only(&["config", "moi"]));
    assert!(!out.contains("at login"), "{out}");
    assert!(!host.exists(Path::new("/etc/profile.d/moi.sh")));
}

/// Without `--bundle`, restore takes the newest bundle `moi pull` brought, and says which; with none
/// it says the one command that brings one.
#[test]
fn without_a_bundle_named_restore_takes_the_newest_one_pulled() {
    let host = new_machine("restore-newest-bundle");
    let dynamic: Arc<dyn Host> = host.clone();
    let error = cli::execute(&cli::parse(&["restore", "--dry-run"]).unwrap(), dynamic.clone(), &mut Vec::new())
        .unwrap_err()
        .to_string();
    assert!(error.contains("`moi pull` downloads the newest"), "{error}");
    for time in ["20261201T080000Z", "20261202T080000Z"] {
        host.create_dir_all(&Path::new("/var/lib/moi/restore").join(time), 0o700).unwrap();
    }
    let mut out = Vec::new();
    let _ = cli::execute(&cli::parse(&["restore", "--dry-run", "--only", "preflight"]).unwrap(), dynamic, &mut out);
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.starts_with(
            "rebuilding from the newest copy of the old server's moi state on this machine: /var/lib/moi/restore/20261202T080000Z\n"
        ),
        "{out}"
    );
}

/// Where firewalld is in charge on the new machine, the ports the old server's rules let in are
/// opened in it after a typed yes (never on `--yes` alone), and moi.toml says moi manages no rules.
#[test]
fn the_old_servers_ports_are_opened_in_the_firewall_in_charge_after_a_yes() {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cases/firewalld");
    let added = |host: &FixtureHost| {
        host.commands_run().into_iter().filter(|c| c.starts_with("firewall-cmd") && c.contains("--add-port")).count()
    };
    // nobody types yes: nothing opened, each command written out
    let host = same_machine("restore-firewall-theirs-unasked", Some(&case));
    let (_, out) = run(&host, &only(&["firewall"]));
    assert!(
        out.contains("the ports stay closed. To open them later, on this server: moi firewall open 22/tcp"),
        "{out}"
    );
    assert_eq!(added(&host), 0);

    let host = same_machine("restore-firewall-theirs", Some(&case));
    for change in ["--permanent --zone=public --add-", "--zone=public --add-"] {
        host.add_command(&format!("firewall-cmd {change}..."), 0, "success\n");
    }
    // not let in yet, for good or at once
    host.add_command("firewall-cmd --permanent --zone=public --query-port=22/tcp", 1, "");
    host.add_command("firewall-cmd --zone=public --query-port=22/tcp", 1, "");
    host.answer("yes");
    let (_, out) = run(&host, &only(&["firewall"]));
    let asked = host.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].starts_with("\nThe ports the old server let in: 22/tcp\n"), "{asked:#?}");
    assert!(asked[0].contains("firewalld is the firewall in charge on this machine"), "{asked:#?}");
    assert!(asked[0].ends_with("Type \"yes\" to open them: "), "{asked:#?}");
    assert!(added(&host) == 2, "for good and at once: {:?}", host.commands_run());
    assert!(out.contains("✓ firewalld: "), "{out}");
    assert!(out.contains("firewall.manage = false in /etc/moi/moi.toml"), "{out}");
    let toml = host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(toml.contains("manage = false") && !toml.contains("manage = true"), "{toml}");
}

/// What moi had opened in the firewall in charge on the old server (its record, which came back in
/// moi.db) is opened again here for the same part of moi, without a question, before `verify` looks
/// for it: seen in CI, the daemon's first look came after verify's, which found it closed.
#[test]
fn what_moi_had_opened_in_the_firewall_in_charge_is_opened_again_without_a_question() {
    let case = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/cases/firewalld");
    let host = same_machine("restore-firewall-reopen", Some(&case));
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let dynamic: Arc<dyn Host> = host.clone();
    state.ensure(dynamic.as_ref()).unwrap();
    state
        .open_db(dynamic.as_ref())
        .unwrap()
        .set_setting("firewall.firewalld.opened", r#"[{"owner":"homepage","port":3000,"proto":"tcp"}]"#);
    for change in ["--permanent --zone=public --add-", "--zone=public --add-"] {
        host.add_command(&format!("firewall-cmd {change}..."), 0, "success\n");
    }
    for query in ["--permanent --zone=public --query-port", "--zone=public --query-port"] {
        host.add_command(&format!("firewall-cmd {query}=3000/tcp"), 1, "");
    }
    // nobody types yes to the old server's own ports: moi's are opened all the same
    let (_, out) = run(&host, &only(&["firewall"]));
    let added: Vec<String> = host
        .commands_run()
        .into_iter()
        .filter(|c| c.starts_with("firewall-cmd") && c.contains("--add-port=3000/tcp"))
        .collect();
    assert_eq!(added.len(), 2, "for good and at once: {:?}\n{out}", host.commands_run());
    assert!(!host.asked().iter().any(|q| q.contains("3000")), "moi's own is not asked: {:?}", host.asked());
}

/// The cron phase leaves cron running, not only enabled for the next boot, where its package was
/// installed already and came stopped: seen in CI, `verify` found crond enabled and not running.
#[test]
fn the_cron_phase_starts_cron_where_it_was_installed_already() {
    let host = same_machine("restore-cron-runs", None);
    host.create_dir_all(Path::new("/usr/bin"), 0o755).unwrap();
    host.write(Path::new("/usr/bin/crontab"), b"#!/bin/sh\n", 0o755).unwrap();
    host.add_command("systemctl enable --now cron.service", 0, "");
    let (_, out) = run(&host, &only(&["cron"]));
    assert!(
        host.commands_run().iter().any(|c| c == "systemctl enable --now cron.service"),
        "{:?}\n{out}",
        host.commands_run()
    );
}

/// A crontab is no file of moi's to copy next to itself (cron would run the copy): its way back is its text,
/// without the lines `crontab` writes above it, and one who had none has none again.
#[test]
fn the_cron_phase_gives_each_user_their_own_crontab_back() {
    for had in [Some("0 6 * * * /usr/local/bin/mine\n"), None] {
        let host = same_machine(if had.is_some() { "restore-crontab-back" } else { "restore-crontab-none" }, None);
        host.create_dir_all(Path::new("/usr/bin"), 0o755).unwrap();
        host.write(Path::new("/usr/bin/crontab"), b"#!/bin/sh\n", 0o755).unwrap();
        host.add_command("systemctl enable --now cron.service", 0, "");
        let bundled = Path::new(BUNDLE).join("var/lib/moi/state/snapshot/cron");
        host.create_dir_all(&bundled, 0o755).unwrap();
        let old = bundled.join("user-root.crontab");
        host.write(&old, b"0 5 * * * /usr/local/bin/theirs\n", 0o600).unwrap();
        host.create_dir_all(Path::new("/var/spool/cron/crontabs"), 0o755).unwrap();
        if let Some(text) = had {
            let kept = format!(
                "# DO NOT EDIT THIS FILE - edit the master and reinstall.\n# (- installed on Thu Nov 26 12:00:00 2026)\n# (Cron version -- $Id$)\n{text}"
            );
            host.write(Path::new("/var/spool/cron/crontabs/root"), kept.as_bytes(), 0o600).unwrap();
        }
        host.add_command(&format!("crontab -u root {}", old.display()), 0, "");
        let (_, out) = run(&host, &only(&["cron"]));
        assert!(out.contains("crontab of root"), "{out}");
        host.add_command("crontab -u root -", 0, "");
        host.add_command("crontab -u root -r", 0, "");
        let mut out = Vec::new();
        let undo = cli::parse(&["restore", "--undo", "cron", "--yes"]).unwrap();
        cli::execute(&undo, host.clone(), &mut out).unwrap();
        match had {
            Some(text) => {
                assert!(
                    host.inputs().contains(&("crontab -u root -".to_string(), text.to_string())),
                    "{:?}",
                    host.inputs()
                );
            }
            None => assert!(host.commands_run().contains(&"crontab -u root -r".to_string())),
        }
    }
}

/// A live SQLite database goes off-site as its consistent copy, staged with the original's owner and
/// mode under `/var/lib/moi/staging/sqlite/<its path>`. The restore puts each copy in its original's
/// place, where stale write-ahead files would spoil it: the apps' and moi's own `moi.db`, whose state
/// directory the backup takes without its being among the configured paths.
#[test]
fn sqlite_databases_come_back_to_their_place_from_their_consistent_copies() {
    let host = new_machine("restore-sqlite");
    host.add_command(
        "restic snapshots --tag nightly --json",
        0,
        r#"[{"time":"2026-11-25T03:31:00Z","id":"2222bbbb","short_id":"2222"}]"#,
    );
    host.add_command("restic restore 2222bbbb --target /", 0, "");
    host.add_command("mkdir -p /mnt/storage/media", 0, "");
    host.add_command("mkdir -p /var/lib/incus", 0, "");
    let staged = "/var/lib/moi/staging/sqlite";
    let restored = host.clone();
    host.on_command(
        "restic restore 2222bbbb --target /",
        Arc::new(move || {
            let h: &dyn Host = restored.as_ref();
            h.create_dir_all(Path::new(&format!("{staged}/opt/services/kuma/data")), 0o700).unwrap();
            h.write(
                Path::new(&format!("{staged}/opt/services/kuma/data/kuma.db")),
                b"SQLite format 3\0monitors",
                0o640,
            )
            .unwrap();
            h.create_dir_all(Path::new(&format!("{staged}/var/lib/moi")), 0o700).unwrap();
            h.write(Path::new(&format!("{staged}/var/lib/moi/moi.db")), b"SQLite format 3\0house", 0o600).unwrap();
        }),
    );
    // moi's daemon runs already: `moi doctor --fix` on the recovery card starts it
    host.add_command("systemctl is-active --quiet moi.service", 0, "");
    host.add_command("systemctl stop moi.service", 0, "");
    let h: &dyn Host = host.as_ref();
    h.create_dir_all(Path::new("/opt/services/kuma/data"), 0o755).unwrap();
    h.write(Path::new("/opt/services/kuma/data/kuma.db-wal"), b"stale", 0o644).unwrap();
    let (warnings, out) = run(&host, &only(&["data"]));
    assert_eq!(warnings, 0, "{out}");
    assert!(
        out.contains("✓ 2 SQLite databases put in place from the consistent copies the backup took\n      /opt/services/kuma/data/kuma.db\n      /var/lib/moi/moi.db\n"),
        "{out}"
    );
    assert_eq!(h.read(Path::new("/opt/services/kuma/data/kuma.db")).unwrap(), b"SQLite format 3\0monitors");
    assert_eq!(h.metadata(Path::new("/opt/services/kuma/data/kuma.db")).unwrap().mode, 0o640);
    assert!(!h.exists(Path::new("/opt/services/kuma/data/kuma.db-wal")), "a stale write-ahead file stays");
    // moi's own record of what it made, outside the configured paths, comes back too; the staging goes
    assert_eq!(h.read(Path::new("/var/lib/moi/moi.db")).unwrap(), b"SQLite format 3\0house");
    // … after the daemon that had the file open was stopped
    let ran = host.commands_run();
    assert!(ran.iter().any(|c| c == "systemctl stop moi.service"), "{ran:?}");
    assert!(!h.exists(Path::new(staged)));
}

/// moi's own second name for the user's account (Cloudflare Access's sign-in) is no user of its own:
/// restore does not make it, and the home phase lists the home it shares once.
#[test]
fn moi_s_access_name_is_not_restored_and_a_shared_home_is_put_back_once() {
    let host = new_machine("restore-access-alias");
    let passwd = Path::new(BUNDLE).join("var/lib/moi/state/snapshot/users/users.passwd");
    let mut text = host.read_to_string(&passwd).unwrap();
    text.push_str("alex.example:x:1000:1000:alex, signing in through Cloudflare Access (moi):/home/alex:/bin/bash\n");
    text.push_str("alexbuild:x:1002:1002:Builds:/home/alex:/bin/bash\n");
    host.write(&passwd, text.as_bytes(), 0o600).unwrap();
    let home = Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files/home/alex");
    host.create_dir_all(&home, 0o755).unwrap();
    host.write(&home.join(".profile"), b"# alex\n", 0o644).unwrap();
    let (_, out) =
        run(&host, &Options { dry_run: true, only: vec!["users".into(), "home".into()], ..Options::default() });
    assert!(out.contains("alex.example: moi's second name for the account whose home is /home/alex"), "{out}");
    assert!(!out.contains("useradd -u 1000 -g 1000 -d /home/alex -m -s /bin/bash -c alex, signing"), "{out}");
    assert!(out.contains("alex and alexbuild: /home/alex, which they share, put back once"), "{out}");
    assert!(!out.contains("alex.example: /home/alex"), "{out}");
}

/// `moi restore --undo config`: each file the phase replaced comes back from its `.pre-moi` copy, one
/// it added goes into moi's archive, the hostname is set back, and the way back is used once.
#[test]
fn a_phase_is_undone_in_one_command_from_its_pre_moi_copies() {
    let host = new_machine("restore-undo-phase");
    host.create_dir_all(Path::new("/etc/ssh/sshd_config.d"), 0o755).unwrap();
    let existing =
        host.read_dir(&Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files/etc/ssh/sshd_config.d")).unwrap();
    let target = Path::new("/etc/ssh/sshd_config.d").join(existing.first().unwrap());
    host.write(&target, b"PasswordAuthentication yes\n", 0o600).unwrap();
    // the way back is on disk while the phase runs, so a restore killed halfway is undone up to where
    // it stopped. Read when the phase sets the hostname, after its files
    let midway = Arc::new(std::sync::Mutex::new(None::<String>));
    {
        let (host, midway) = (host.clone(), Arc::clone(&midway));
        host.clone().on_command(
            "hostnamectl set-hostname atlas",
            Arc::new(move || {
                *midway.lock().unwrap() = host.read_to_string(Path::new("/var/lib/moi/restore/undo/config.json")).ok();
            }),
        );
    }
    let (_, out) = run(&host, &only(&["config"]));
    let seen = midway.lock().unwrap().clone().expect("the way back was there while the phase ran");
    assert!(seen.contains(&target.display().to_string()), "{seen}");
    assert!(host.exists(Path::new("/var/lib/moi/restore/undo/config.json")), "the phase keeps its way back: {out}");
    assert_ne!(host.read_to_string(&target).unwrap(), "PasswordAuthentication yes\n");
    let added: Vec<String> = host
        .read_dir(&Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files/etc/ssh/sshd_config.d"))
        .unwrap()
        .into_iter()
        .filter(|name| !host.exists(Path::new(&format!("/etc/ssh/sshd_config.d/{name}.pre-moi"))))
        .collect();
    // the hostname this machine had before the phase is set again
    host.add_command("hostnamectl set-hostname myserver", 0, "");
    host.add_command("timedatectl set-timezone Etc/UTC", 0, "");
    let dynamic: Arc<dyn Host> = host.clone();
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["restore", "--undo", "config", "--yes"]).unwrap(), Arc::clone(&dynamic), &mut out)
        .unwrap();
    let out = String::from_utf8(out).unwrap();
    assert_eq!(host.read_to_string(&target).unwrap(), "PasswordAuthentication yes\n", "{out}");
    assert!(!host.exists(Path::new(&format!("{}.pre-moi", target.display()))));
    for name in added {
        assert!(!host.exists(&Path::new("/etc/ssh/sshd_config.d").join(&name)), "{name} was added by the phase");
    }
    assert!(out.contains("the phase config is undone: 10 file(s) as they were before it"), "{out}");
    for back in ["hostnamectl set-hostname myserver", "timedatectl set-timezone Etc/UTC"] {
        assert!(host.commands_run().iter().any(|c| c == back), "{back}");
    }
    let mut again = Vec::new();
    let refused = cli::execute(&cli::parse(&["restore", "--undo", "config", "--yes"]).unwrap(), dynamic, &mut again);
    assert!(refused.unwrap_err().to_string().contains("nothing to undo"));
}

/// The services that ran images built on the old server are to be deployed again from the deployer
/// that deployed them there, found in the old server's snapshot by the rule (never by a tool's name):
/// atlas's dokploy, the same Swarm with other names, and, with no deployer in the Swarm, from where
/// they were built.
#[test]
fn images_built_on_the_old_server_name_the_deployer_its_snapshot_shows() {
    let services = format!("{BUNDLE}/var/lib/moi/state/snapshot/docker/services.json");
    for (test, edit, said) in [
        (
            "restore-built-dokploy",
            (|t: String| t) as fn(String) -> String,
            "deploy them again from the container dokploy, which deployed them: compass-ui-a5b6 dokploy-beacon-c7d8 shelfmark-app-p9q1 stencil-planner-x7k2",
        ),
        (
            "restore-built-shipyard",
            |t: String| t.replace("dokploy", "shipyard"),
            "deploy them again from the container shipyard, which deployed them: compass-ui-a5b6 shipyard-beacon-c7d8 shelfmark-app-p9q1 stencil-planner-x7k2",
        ),
        (
            "restore-built-nobody",
            |t: String| t.replace("/var/run/docker.sock", "/run/elsewhere.sock"),
            "deploy them again from where they were built: compass-ui-a5b6 dokploy-beacon-c7d8 shelfmark-app-p9q1 stencil-planner-x7k2",
        ),
    ] {
        let host = new_machine(test);
        let text = edit(host.read_to_string(Path::new(&services)).unwrap());
        host.write(Path::new(&services), text.as_bytes(), 0o644).unwrap();
        let (_, out) = run(&host, &Options { dry_run: true, ..only(&["docker"]) });
        let warning = out.lines().find(|l| l.contains("ran images that were built on the old server")).expect(&out);
        assert_eq!(
            warning,
            format!(
                "WARN: these services ran images that were built on the old server and exist nowhere else — {said}"
            ),
            "{test}"
        );
    }
}

/// Of /etc the rebuild puts back what is the user's: a file no package owns, and a package's
/// configuration file the user changed. A package's file as it shipped stays as this system's package
/// has it, and so do what package updates leave beside a file, the alternatives and what says which
/// release this is. The dry run counts what stays, by why.
#[test]
fn the_rebuild_puts_back_only_the_owners_files_of_etc() {
    use md5::Digest as _;
    let host = new_machine("restore-etc-owners");
    let md5 = |text: &str| md5::Md5::digest(text.as_bytes()).iter().map(|b| format!("{b:02x}")).collect::<String>();
    let shipped = "setting = 1\n";
    host.create_dir_all(Path::new("/var/lib/dpkg/info"), 0o755).unwrap();
    host.write(
        Path::new("/var/lib/dpkg/info/fakepkg.list"),
        b"/etc/fake\n/etc/fake/changed.conf\n/etc/fake/same.conf\n/etc/fake/plain\n",
        0o644,
    )
    .unwrap();
    let status = host.read_to_string(Path::new("/var/lib/dpkg/status")).unwrap_or_default();
    let stanza = format!(
        "Package: fakepkg\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.0-1\nConffiles:\n /etc/fake/changed.conf {0}\n /etc/fake/same.conf {0}\n\n",
        md5(shipped)
    );
    host.create_dir_all(Path::new("/var/lib/dpkg"), 0o755).unwrap();
    host.write(Path::new("/var/lib/dpkg/status"), format!("{status}\n{stanza}").as_bytes(), 0o644).unwrap();
    let bundle_etc = Path::new(BUNDLE).join("var/lib/moi/state/snapshot/files/etc");
    let old = |path: &str, text: &str| {
        let file = bundle_etc.join(path);
        host.create_dir_all(file.parent().unwrap(), 0o755).unwrap();
        host.write(&file, text.as_bytes(), 0o644).unwrap();
    };
    old("fake/changed.conf", "setting = 2\n");
    old("fake/same.conf", shipped);
    old("fake/plain", "as shipped\n");
    old("mine.conf", "the user's\n");
    old("alternatives/editor", "/usr/bin/vim.basic\n");
    old("debian_version", "trixie/sid\n");
    old("fake/changed.conf.dpkg-old", "setting = 0\n");
    let (_, out) = run(&host, &Options { dry_run: true, ..only(&["config"]) });
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    for why in [
        "package configuration nobody changed (the old server's is in the bundle under snapshot/files): /etc/fake/same.conf",
        "package files nobody changes (the old server's is in the bundle under snapshot/files): /etc/fake/plain",
        "copies package updates left beside a configuration file (the old server's is in the bundle under snapshot/files): /etc/fake/changed.conf.dpkg-old",
        "the system's alternatives, which its packages set (the old server's is in the bundle under snapshot/files): /etc/alternatives/editor",
        "what says which release this is (the old server's is in the bundle under snapshot/files): /etc/debian_version",
    ] {
        assert!(flat.contains(&format!("1 file of /etc stays as Ubuntu 26.04.1 LTS has it: {why}")), "{why}\n{out}");
    }
    // put back for real: the changed configuration file and the user's own, nothing else of these
    let (_, out) = run(&host, &only(&["config"]));
    let read = |path: &str| host.read_to_string(Path::new(path)).ok();
    assert_eq!(read("/etc/fake/changed.conf").as_deref(), Some("setting = 2\n"), "{out}");
    assert_eq!(read("/etc/mine.conf").as_deref(), Some("the user's\n"), "{out}");
    for (stays, old) in [
        ("/etc/fake/same.conf", shipped),
        ("/etc/fake/plain", "as shipped\n"),
        ("/etc/fake/changed.conf.dpkg-old", "setting = 0\n"),
        ("/etc/alternatives/editor", "/usr/bin/vim.basic\n"),
        ("/etc/debian_version", "trixie/sid\n"),
    ] {
        assert_ne!(read(stays).as_deref(), Some(old), "{stays} was put back: {out}");
    }
}
