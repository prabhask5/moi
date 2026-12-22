//! `moi archive` and `moi archive clean` (ARCHITECTURE.md § The archive): what moi kept, grouped, with
//! its date, size and the undo that needs it; a dry run; a removal limited by age; `delete` typed for the
//! whole of it; and an undo whose copy is gone saying why.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::talk::{self, Change, Place};
use cestmoi::undo::{self, Action};

fn run(host: &Arc<dyn Host>, args: &[&str]) -> (Result<(), String>, String) {
    let mut out = Vec::new();
    let done = cli::execute(&cli::parse(args).unwrap(), Arc::clone(host), &mut out).map_err(|e| e.to_string());
    (done, String::from_utf8(out).unwrap())
}

#[test]
fn the_archive_is_listed_and_emptied_once_delete_is_typed() {
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch("archive")).unwrap(),
    );
    let host: Arc<dyn Host> = fixture.clone();
    // a route file moi replaced on Nov 1, and a file a change rewrote on Nov 20, kept for its undo
    let route = Path::new("/var/lib/moi/archive/routes/2026-11-01T101500Z-dokploy");
    host.create_dir_all(route, 0o700).unwrap();
    host.write(&route.join("homelab.yml"), &[b'x'; 3000], 0o600).unwrap();
    let copy = Path::new("/var/lib/moi/archive/undo/2026-11-20T101500Z/etc/example.conf");
    host.create_dir_all(copy.parent().unwrap(), 0o700).unwrap();
    host.write(copy, b"before\n", 0o644).unwrap();
    let action = Action::File { path: "/etc/example.conf".into(), copy: Some(copy.display().to_string()) };
    let code = undo::code(&action);
    talk::changed(
        host.as_ref(),
        Change::new(Place::Server, "/etc/example.conf", "an example")
            .before("before")
            .after("after")
            .undo(undo::command(action)),
    );
    run(&host, &["config", "check"]).0.unwrap();

    // the list: grouped, local times with the zone, sizes, and the undo that needs each
    let (done, list) = run(&host, &["archive"]);
    done.unwrap();
    assert!(list.starts_with("moi's archive holds 3 KiB in 2 things:\n"), "{list}");
    assert!(list.contains("\nRoute files and proxy rules moi replaced:\n  /var/lib/moi/archive/routes/2026-11-01T101500Z-dokploy (3 KiB, 2026-11-01 05:15 EST)\n    needed by no undo of moi's\n"), "{list}");
    assert!(list.contains(&format!("\nFiles a change of moi's rewrote, kept for `moi undo`:\n  /var/lib/moi/archive/undo/2026-11-20T101500Z (1 KiB, 2026-11-20 05:15 EST)\n    needed by `moi undo {code}`\n")), "{list}");
    assert!(!list.contains("UTC"), "{list}");
    // moi status shows its size, with the commands that list and empty it
    let (_, status) = run(&host, &["status"]);
    assert!(
        status.contains("archive: 3 KiB in 2 things (`moi archive` lists them, `moi archive clean` empties it)\n"),
        "{status}"
    );
    let (_, json) = run(&host, &["--json", "archive"]);
    let doc: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(doc["entries"].as_array().unwrap().len(), 2, "{json}");
    assert_eq!(doc["entries"][1]["needed_by"][0], format!("`moi undo {code}`"), "{json}");

    // a dry run shows what would go and removes nothing
    let (_, dry) = run(&host, &["archive", "clean", "--dry-run"]);
    assert!(dry.contains("Would remove from moi's archive, 3 KiB:\n"), "{dry}");
    assert!(dry.contains(&format!("    stops working: `moi undo {code}`\n")), "{dry}");
    assert!(dry.ends_with("Nothing removed: a dry run.\n"), "{dry}");
    assert!(host.exists(route) && host.exists(copy));

    // older than two weeks: only the route file; a wrong word removes nothing, then delete does
    fixture.answer("yes");
    fixture.answer("delete");
    let (done, out) = run(&host, &["archive", "clean", "--older-than", "14d"]);
    done.unwrap();
    assert!(out.contains("To remove from moi's archive kept more than 2 weeks ago, 3 KiB:\n"), "{out}");
    assert!(out.contains("✓ removed 1 of 1 from moi's archive, freeing 3 KiB\n"), "{out}");
    assert!(!host.exists(route) && host.exists(copy));
    let asked = fixture.asked();
    // the word to type is quoted, and a wrong one is asked about once more, saying what was asked for
    assert!(asked.iter().all(|q| q.contains("Type \"delete\" to remove them")), "{asked:?}");
    let again = asked.last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        again.contains("you typed \"yes\", which is not what goes on: only \"delete\", typed as it stands, does"),
        "{again}"
    );

    // without delete typed, nothing goes
    let (_, out) = run(&host, &["archive", "clean"]);
    assert!(out.ends_with("Nothing removed.\n"), "{out}");
    assert!(host.exists(copy));

    // all of it; the removal is a change in `moi log` that cannot be undone
    fixture.answer("delete");
    let (done, out) = run(&host, &["archive", "clean"]);
    done.unwrap();
    assert!(out.contains("✓ removed 1 of 1 from moi's archive, freeing 1 KiB\n"), "{out}");
    assert!(!host.exists(copy));
    let (_, log) = run(&host, &["log", "archive"]);
    assert!(log.contains("removed for good"), "{log}");
    assert!(log.contains(&format!("none: removed for good; this no longer works: `moi undo {code}`")), "{log}");
    let (_, list) = run(&host, &["archive"]);
    assert_eq!(list, "moi's archive is empty.\n");

    // the undo whose copy went says why, instead of failing on a missing file
    let (done, _) = run(&host, &["undo", &code, "--yes"]);
    let why = done.unwrap_err();
    assert!(why.contains(&format!("{code} cannot be undone: its copy (/var/lib/moi/archive/undo/2026-11-20T101500Z) was removed for good by `moi archive clean`")), "{why}");
    assert!(why.contains("there is nothing to put back"), "{why}");
}

/// Many things of one kind are one line of the list, with their count, their size and the undos
/// they end, and one change, so that a long removal is read once and not three times. Asked for
/// everything by an age of nothing, the list says so without an age.
#[test]
fn many_of_one_kind_are_removed_as_one_group_with_one_change() {
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_overlay(&common::scratch("archive-groups"))
            .unwrap(),
    );
    let host: Arc<dyn Host> = fixture.clone();
    for name in ["2026-11-01T101500Z", "2026-11-02T101500Z", "2026-11-03T101500Z"] {
        let dir = Path::new("/var/lib/moi/archive/homepage").join(name);
        host.create_dir_all(&dir, 0o700).unwrap();
        host.write(&dir.join("services.yaml"), &[b'x'; 2048], 0o600).unwrap();
    }
    let route = Path::new("/var/lib/moi/archive/routes/2026-11-01T101500Z-wiki");
    host.create_dir_all(route, 0o700).unwrap();
    host.write(&route.join("wiki.yml"), &[b'x'; 3000], 0o600).unwrap();
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    state.open_db(host.as_ref()).unwrap();

    fixture.answer("delete");
    let (done, out) = run(&host, &["archive", "clean", "--older-than", "0d"]);
    done.unwrap();
    assert!(out.contains("To remove from moi's archive, 9 KiB:\n"), "{out}");
    assert!(
        out.contains(
            "  Homepage's cards and files moi replaced: 3, 6 KiB (`moi archive` lists each)\n    stops working: no undo of moi's\n"
        ),
        "{out}"
    );
    assert!(!out.contains("/var/lib/moi/archive/homepage/2026-11-02T101500Z"), "{out}");
    assert!(out.contains("  /var/lib/moi/archive/routes/2026-11-01T101500Z-wiki (3 KiB, "), "{out}");
    assert!(out.contains("✓ removed 4 of 4 from moi's archive, freeing 9 KiB\n"), "{out}");
    // one change for the three, one for the one
    let (_, log) = run(&host, &["log", "archive"]);
    assert_eq!(log.matches("moi's archive: ").count(), 2, "{log}");
    assert!(log.contains("moi's archive: Homepage's cards and files moi replaced"), "{log}");
    assert!(log.contains("kept: 3, 6 KiB"), "{log}");
    assert!(log.contains("moi's archive: /var/lib/moi/archive/routes/2026-11-01T101500Z-wiki"), "{log}");
}

/// Before moi kept anything there is no state directory: the archive is empty, said so, and never an
/// error about a database (seen running `moi archive` against the atlas fixture).
#[test]
fn a_server_without_moi_s_state_has_an_empty_archive() {
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_overlay(&common::scratch("archive-no-state"))
            .unwrap(),
    );
    let host: Arc<dyn Host> = fixture.clone();
    assert!(!host.exists(Path::new("/var/lib/moi/moi.db")));
    let (done, out) = run(&host, &["archive"]);
    assert!(done.is_ok(), "{done:?}");
    assert_eq!(out, "moi's archive is empty: moi has kept nothing on this server yet.\n");
    let (done, out) = run(&host, &["archive", "--json"]);
    assert!(done.is_ok() && out.contains("\"entries\""), "{done:?} {out}");
}

/// A saving of the firewall's rules is needed by the one command that puts it back, built from its own
/// file, both families' files naming their saving; never a stored text with another tool in it. A file a
/// change names without an undo of moi's is needed by no undo of moi's.
#[test]
fn a_firewall_saving_names_its_restore_and_a_file_without_an_undo_names_none() {
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_overlay(&common::scratch("archive-firewall"))
            .unwrap(),
    );
    let host: Arc<dyn Host> = fixture.clone();
    let dir = Path::new("/var/lib/moi/archive/firewall");
    host.create_dir_all(dir, 0o700).unwrap();
    for family in ["v4", "v6"] {
        host.write(&dir.join(format!("2026-12-14T221322Z.{family}.rules")), b"*filter\nCOMMIT\n", 0o600).unwrap();
    }
    let kept = Path::new("/var/lib/moi/archive/clean/2026-11-01T101500Z-notes");
    host.create_dir_all(kept, 0o700).unwrap();
    host.write(&kept.join("x"), b"x", 0o600).unwrap();
    // a change that names the kept folder without a command of moi's
    talk::changed(
        host.as_ref(),
        Change::new(Place::Server, "notes", "moi clean")
            .before("there")
            .after("gone")
            .undo(format!("none: kept in {}", kept.display())),
    );
    run(&host, &["config", "check"]).0.unwrap();
    let (done, list) = run(&host, &["archive"]);
    done.unwrap();
    let back =
        "needed by `moi firewall restore 2026-12-14T221322Z` (the firewall's rules as they were before that apply)";
    for family in ["v4", "v6"] {
        let at = list.find(&format!("2026-12-14T221322Z.{family}.rules")).unwrap_or_else(|| panic!("{list}"));
        assert!(list[at..].lines().nth(1).is_some_and(|l| l.trim() == back), "{family}: {list}");
    }
    assert!(!list.contains("sudo") && !list.contains("iptables-restore"), "{list}");
    let at = list.find("2026-11-01T101500Z-notes").unwrap();
    assert_eq!(list[at..].lines().nth(1).map(str::trim), Some("needed by no undo of moi's"), "{list}");
}

/// The archive cleans itself at the daily job (ARCHITECTURE.md § The archive): what was kept longer
/// ago than `archive.keep` goes, then the oldest first while it holds more than `archive.max_size`;
/// nothing is typed, each removal is a change that says which undo stops working, and `moi undo`
/// says why its copy is gone.
#[test]
fn the_archive_drops_what_is_older_than_it_keeps_and_stays_under_its_size() {
    use cestmoi::config::{Dur, Size};
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_overlay(&common::scratch("archive-prune"))
            .unwrap(),
    );
    let host: Arc<dyn Host> = fixture.clone();
    // kept on Nov 1, Nov 20 and Nov 25; the clock says Nov 26
    let old = Path::new("/var/lib/moi/archive/routes/2026-11-01T101500Z-dokploy");
    host.create_dir_all(old, 0o700).unwrap();
    host.write(&old.join("homelab.yml"), &[b'x'; 3000], 0o600).unwrap();
    let copy = Path::new("/var/lib/moi/archive/undo/2026-11-20T101500Z/etc/example.conf");
    host.create_dir_all(copy.parent().unwrap(), 0o700).unwrap();
    host.write(copy, &[b'y'; 5000], 0o644).unwrap();
    let new = Path::new("/var/lib/moi/archive/undo/2026-11-25T101500Z/etc/other.conf");
    host.create_dir_all(new.parent().unwrap(), 0o700).unwrap();
    host.write(new, &[b'z'; 2000], 0o644).unwrap();
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();

    // 14 days: the one of Nov 1 goes, the others stay
    let keep = cestmoi::config::Archive { keep: Dur::from_secs(14 * 86_400), max_size: Size::from_bytes(1 << 30) };
    let pruned = cestmoi::archive::prune(host.as_ref(), &db, &state, &keep);
    assert_eq!((pruned.removed, pruned.failed.len()), (1, 0), "{pruned:?}");
    assert!(!host.exists(old) && host.exists(copy) && host.exists(new));
    assert!(fixture.asked().is_empty(), "nothing is asked, nothing is typed: {:?}", fixture.asked());
    let changes = host.changes().since(0);
    let change = changes.iter().find(|c| c.what.ends_with("routes/2026-11-01T101500Z-dokploy")).expect("a change");
    assert!(change.why.contains("more than 2 weeks ago (`archive.keep`)"), "{change:#?}");
    assert!(change.undo.as_deref().is_some_and(|u| u.starts_with("none: removed for good")), "{change:#?}");

    // a size limit the two that are left are over: the oldest goes first, and only as many as needed
    let small = cestmoi::config::Archive { keep: Dur::from_secs(14 * 86_400), max_size: Size::from_bytes(4096) };
    let pruned = cestmoi::archive::prune(host.as_ref(), &db, &state, &small);
    assert_eq!(pruned.removed, 1, "{pruned:?}");
    assert!(!host.exists(copy) && host.exists(new));
    // under both limits: nothing more goes
    assert_eq!(cestmoi::archive::prune(host.as_ref(), &db, &state, &small).removed, 0);
}
