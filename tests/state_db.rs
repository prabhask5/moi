//! State dir layout and `moi.db` schema versioning (ARCHITECTURE.md § Files on a server, ARCHITECTURE.md § Snapshot (moi.db)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::time::Duration;

use cestmoi::host::{FileKind, Host};
use cestmoi::state::StateDir;
use cestmoi::state::db::{Db, MIGRATIONS, Migration};

#[test]
fn layout_matches_the_documented_paths() {
    let s = StateDir::new("/var/lib/moi");
    assert_eq!(s.root(), Path::new("/var/lib/moi"));
    assert_eq!(s.state(), Path::new("/var/lib/moi/state"));
    assert_eq!(s.snapshot(), Path::new("/var/lib/moi/state/snapshot"));
    assert_eq!(s.volatile(), Path::new("/var/lib/moi/state/volatile"));
    assert_eq!(s.notes(), Path::new("/var/lib/moi/state/NOTES.md"));
    assert_eq!(s.context(), Path::new("/var/lib/moi/state/CONTEXT.md"));
    assert_eq!(s.audit(), Path::new("/var/lib/moi/state/audit.md"));
    assert_eq!(s.db(), Path::new("/var/lib/moi/moi.db"));
    assert_eq!(s.archive(), Path::new("/var/lib/moi/archive"));
}

#[test]
fn ensure_creates_private_directories_and_is_idempotent() {
    let host = common::minimal_rw("state-ensure");
    let s = StateDir::new("/var/lib/moi");
    s.ensure(host.as_ref()).unwrap();
    s.ensure(host.as_ref()).unwrap();
    for dir in [s.root().to_path_buf(), s.state(), s.archive()] {
        let md = host.metadata(&dir).unwrap();
        assert_eq!((md.kind, md.mode), (FileKind::Dir, 0o700), "{}", dir.display());
    }
}

#[test]
fn ensure_tightens_a_state_dir_that_is_too_open() {
    let host = common::minimal_rw("state-tighten");
    host.create_dir_all(Path::new("/var/lib/moi"), 0o755).unwrap();
    StateDir::new("/var/lib/moi").ensure(host.as_ref()).unwrap();
    assert_eq!(host.metadata(Path::new("/var/lib/moi")).unwrap().mode, 0o700);
}

fn tables(db: &Db) -> Vec<String> {
    let mut stmt = db.conn().prepare("SELECT name FROM sqlite_master WHERE type = 'table' ORDER BY name").unwrap();
    stmt.query_map([], |r| r.get::<_, String>(0)).unwrap().map(Result::unwrap).collect()
}

#[test]
fn a_new_database_gets_the_current_schema() {
    let host = common::minimal_rw("db-new");
    let s = StateDir::new("/var/lib/moi");
    s.ensure(host.as_ref()).unwrap();
    let db = s.open_db(host.as_ref()).unwrap();
    assert_eq!(db.schema_version().unwrap(), MIGRATIONS.last().unwrap().version);
    assert_eq!(
        tables(&db),
        [
            "backup_runs",
            "changes",
            "check_results",
            "check_values",
            "context_shares",
            "heal_cooldowns",
            "monitor_absences",
            "monitor_bindings",
            "monitor_sent",
            "remade_files",
            "schedule_runs",
            "schema_history",
            "self_changing",
            "settings",
            "snapshot_files",
            "sustained",
            "undos"
        ]
    );
    // the file is private
    assert_eq!(host.metadata(&s.db()).unwrap().mode, 0o600);
    // history records when each migration ran, on the host's clock
    let (name, at): (String, i64) = db
        .conn()
        .query_row("SELECT name, applied_at FROM schema_history WHERE version = 1", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .unwrap();
    assert_eq!(name, MIGRATIONS[0].name);
    assert_eq!(at, 1_772_366_400, "2026-03-01T12:00:00Z from the fixture clock");
}

#[test]
fn shipped_migrations_are_numbered_from_one_without_gaps() {
    for (i, m) in MIGRATIONS.iter().enumerate() {
        assert_eq!(m.version as usize, i + 1, "{}", m.name);
    }
}

const V1: Migration =
    Migration { version: 1, name: "one", sql: "CREATE TABLE a (x INTEGER); INSERT INTO a VALUES (1);" };
const V2: Migration =
    Migration { version: 2, name: "two", sql: "ALTER TABLE a ADD COLUMN y TEXT; UPDATE a SET y = 'kept';" };
const V3_BROKEN: Migration =
    Migration { version: 3, name: "broken", sql: "CREATE TABLE b (x INTEGER); INSERT INTO no_such_table VALUES (1);" };

#[test]
fn migrations_run_forward_once_and_keep_data() {
    let host = common::minimal_rw("db-forward");
    let path = Path::new("/moi.db");
    {
        let db = Db::open_with(host.as_ref(), path, &[V1]).unwrap();
        assert_eq!(db.schema_version().unwrap(), 1);
    }
    host.advance(Duration::from_secs(60));
    {
        let db = Db::open_with(host.as_ref(), path, &[V1, V2]).unwrap();
        assert_eq!(db.schema_version().unwrap(), 2);
        let (x, y): (i64, String) =
            db.conn().query_row("SELECT x, y FROM a", [], |r| Ok((r.get(0)?, r.get(1)?))).unwrap();
        assert_eq!((x, y.as_str()), (1, "kept"));
    }
    // reopening applies nothing again (V1's INSERT would add a second row)
    let db = Db::open_with(host.as_ref(), path, &[V1, V2]).unwrap();
    let rows: i64 = db.conn().query_row("SELECT count(*) FROM a", [], |r| r.get(0)).unwrap();
    assert_eq!(rows, 1);
    let applied: Vec<(u32, i64)> = {
        let mut st = db.conn().prepare("SELECT version, applied_at FROM schema_history ORDER BY version").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(applied, [(1, 1_772_366_400), (2, 1_772_366_460)]);
}

#[test]
fn the_monitors_a_server_has_bound_keep_their_id_and_push_token() {
    let host = common::minimal_rw("db-bindings-kept");
    let path = Path::new("/moi.db");
    {
        // a database as 0.3.10 left it
        let db = Db::open_with(host.as_ref(), path, &MIGRATIONS[..5]).unwrap();
        db.conn()
            .execute_batch(
                "INSERT INTO monitor_bindings (owner, monitor_name, kuma_id, push_token, created_by_moi, updated_at) VALUES
                 ('check:resources', 'Server Resources', 1, 'FAKEresourcesTok01', 0, 5),
                 ('devbox:updates', 'Devbox updates', 41, 'FAKEupdatesToken02', 1, 6),
                 ('container:jellyfin', 'atlas: jellyfin', 17, NULL, 1, 7);",
            )
            .unwrap();
    }
    let db = Db::open_with(host.as_ref(), path, MIGRATIONS).unwrap();
    let kept: Vec<(String, Option<i64>, Option<String>)> = {
        let mut st =
            db.conn().prepare("SELECT owner, kuma_id, push_token FROM monitor_bindings ORDER BY updated_at").unwrap();
        st.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(
        kept,
        [
            ("check:resources".to_string(), Some(1), Some("FAKEresourcesTok01".to_string())),
            ("devbox:updates".to_string(), Some(41), Some("FAKEupdatesToken02".to_string())),
            ("container:jellyfin".to_string(), Some(17), None),
        ]
    );
    // moi has paused none of them
    let paused: i64 =
        db.conn().query_row("SELECT COUNT(*) FROM monitor_bindings WHERE paused_by_moi", [], |r| r.get(0)).unwrap();
    assert_eq!(paused, 0);
}

#[test]
fn the_settings_of_the_removed_migrate_command_are_deleted_and_the_others_kept() {
    let host = common::minimal_rw("db-migrate-settings");
    let path = Path::new("/moi.db");
    // a database as 0.3.10 left it in the middle of a migration
    {
        let db = Db::open_with(host.as_ref(), path, &MIGRATIONS[..4]).unwrap();
        for (key, value) in [
            ("migrate.active", "1"),
            ("migrate.items", "resources\nbackup"),
            ("migrate.switched", "resources"),
            ("migrate.item.resources", "{}"),
            ("migrate.undo.resources", "[]"),
            ("migrate.bound.resources", "1"),
            ("migrate.switched_at.resources", "1772366400"),
            ("migrate.history_imported", "12"),
            ("offsite.last_upload", "1772366400"),
            ("daemon.boot_id", "FAKE-boot"),
        ] {
            db.conn().execute("INSERT INTO settings (key, value) VALUES (?1, ?2)", (key, value)).unwrap();
        }
    }
    let db = Db::open(host.as_ref(), path).unwrap();
    assert_eq!(db.schema_version().unwrap(), MIGRATIONS.last().unwrap().version);
    let left: Vec<String> = {
        let mut st = db.conn().prepare("SELECT key FROM settings ORDER BY key").unwrap();
        st.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect()
    };
    assert_eq!(left, ["daemon.boot_id", "offsite.last_upload"]);
}

/// The record of what moi sent to its monitors was one value in which reports were lost, and a
/// monitor was called one that "gets reports moi did not send" because of it: both go with the
/// upgrade, and the record starts again as rows.
#[test]
fn the_record_of_sent_reports_that_lost_some_goes_with_what_was_concluded_from_it() {
    let host = common::minimal_rw("db-migrate-sent");
    let path = Path::new("/moi.db");
    {
        let db = Db::open_with(host.as_ref(), path, &MIGRATIONS[..12]).unwrap();
        for (key, value) in [
            ("monitors.sent", r#"{"check:resources":[1795711200,["OK: RAM 38%, swap 2%, CPU 48C"]]}"#),
            ("monitors.foreign", r#"["the push monitor \"Server Resources\" gets reports moi did not send"]"#),
            ("monitors.synced", "1795711200"),
        ] {
            db.set_setting(key, value);
        }
    }
    let db = Db::open(host.as_ref(), path).unwrap();
    assert_eq!((db.setting("monitors.sent"), db.setting("monitors.foreign")), (None, None));
    assert_eq!(db.setting("monitors.synced").as_deref(), Some("1795711200"));
    assert_eq!(cestmoi::monitors::foreign(&db), Vec::<String>::new());
    assert_eq!(cestmoi::monitors::sent(&db, "check:resources"), None);
}

/// Eight threads, each with its own connection, add to one list at once: every entry is in it.
#[test]
fn a_list_changed_by_eight_threads_at_once_keeps_every_entry() {
    let host = common::minimal_rw("db-change-at-once");
    let path = Path::new("/moi.db");
    Db::open(host.as_ref(), path).unwrap();
    let start = std::sync::Arc::new(std::sync::Barrier::new(8));
    let threads: Vec<_> = (0..8)
        .map(|thread| {
            let (host, start) = (host.clone(), start.clone());
            std::thread::spawn(move || {
                let db = Db::open(host.as_ref(), path).unwrap();
                start.wait();
                for entry in 0..5 {
                    db.change_json("a.list", |list: &mut Vec<String>| list.push(format!("{thread}:{entry}")));
                }
            })
        })
        .collect();
    for thread in threads {
        thread.join().unwrap();
    }
    let db = Db::open(host.as_ref(), path).unwrap();
    let list: Vec<String> = serde_json::from_str(&db.setting("a.list").unwrap()).unwrap();
    assert_eq!(list.len(), 40, "{list:?}");
}

/// The daemon's look at the names and a `moi route edit` of the owner's each load the book, work on
/// it and save it: the one that saves last keeps what the other changed meanwhile.
#[test]
fn a_record_saved_by_two_writers_keeps_what_each_changed() {
    use cestmoi::routes::{Book, Entry};
    let host = common::minimal_rw("db-record-two-writers");
    let path = Path::new("/moi.db");
    let (daemon, command) = (Db::open(host.as_ref(), path).unwrap(), Db::open(host.as_ref(), path).unwrap());
    let entry = |name: &str, container: &str| -> Entry {
        serde_json::from_value(serde_json::json!({
            "name": name, "public": false, "container": container,
            "to": { "container": { "name": container, "port": 80 } }, "app": container, "who": "me",
        }))
        .unwrap()
    };
    let mut book = Book::load(&daemon);
    book.names = vec![entry("notes.home", "notes"), entry("media.home", "media")];
    book.save(&daemon);
    // both load; the daemon's look takes its time
    let mut looked = Book::load(&daemon);
    let mut edited = Book::load(&command);
    edited.off.push("media".into());
    edited.names.retain(|e| e.name != "media.home");
    edited.labels.insert("notes".into(), "wiki".into());
    edited.save(&command);
    looked.names.push(entry("photos.home", "photos"));
    looked.looked = 1_795_712_400;
    looked.pages.insert("photos".into(), Some(2342));
    looked.save(&daemon);
    let now = Book::load(&command);
    assert_eq!(now.names.iter().map(|e| e.name.as_str()).collect::<Vec<_>>(), ["notes.home", "photos.home"]);
    assert_eq!(
        (now.off.as_slice(), now.labels.get("notes").map(String::as_str)),
        (&["media".to_string()][..], Some("wiki"))
    );
    assert_eq!((now.looked, now.pages.get("photos")), (1_795_712_400, Some(&Some(2342))));
    // a writer alone saves exactly what it holds, in its order
    let mut alone = Book::load(&command);
    alone.names.reverse();
    alone.save(&command);
    assert_eq!(Book::load(&daemon).names, alone.names);
    // and an empty record unsets the key
    Book::default().save(&command);
    assert_eq!(command.setting("routes"), None);
}

#[test]
fn a_merge_keeps_what_each_side_changed_and_the_later_where_both_changed_the_same() {
    use cestmoi::state::record::merge;
    use serde_json::json;
    let base =
        json!({"names": [{"name": "a", "port": 1}, {"name": "b", "port": 2}], "off": ["x"], "looked": 1, "said": null});
    let mine = json!({"names": [{"name": "a", "port": 1}, {"name": "b", "port": 3}], "off": ["x", "y"], "looked": 5, "said": null});
    let theirs = json!({"names": [{"name": "a", "port": 1, "who": "me"}, {"name": "b", "port": 2}, {"name": "c", "port": 9}], "off": [], "looked": 4, "said": "stopped"});
    assert_eq!(
        merge(&base, &mine, &theirs),
        json!({"names": [{"name": "a", "port": 1, "who": "me"}, {"name": "b", "port": 3}, {"name": "c", "port": 9}], "off": ["y"], "looked": 5, "said": "stopped"})
    );
    // elements a name does not tell apart are told apart by all they hold
    let events = |at: &[i64]| json!(at.iter().map(|at| json!({"name": "a", "at": at})).collect::<Vec<_>>());
    assert_eq!(merge(&events(&[1, 2]), &events(&[2, 3]), &events(&[1, 2, 4])), events(&[2, 4, 3]));
    // pairs go by their first part
    assert_eq!(
        merge(&json!([["a", "1"], ["b", "2"]]), &json!([["a", "9"], ["b", "2"]]), &json!([["a", "1"]])),
        json!([["a", "9"]])
    );
    assert_eq!(
        merge(&json!([["a", "1"]]), &json!([["a", "9"]]), &json!([["a", "7"], ["c", "3"]])),
        json!([["a", "9"], ["c", "3"]])
    );
    // a reason with its time is one value
    assert_eq!(
        merge(&json!({"problem": null}), &json!({"problem": ["no", 5]}), &json!({"problem": ["none", 3]})),
        json!({"problem": ["no", 5]})
    );
}

#[test]
fn a_failing_migration_rolls_back_completely_and_reports_which_one() {
    let host = common::minimal_rw("db-rollback");
    let path = Path::new("/moi.db");
    let err = Db::open_with(host.as_ref(), path, &[V1, V2, V3_BROKEN]).unwrap_err();
    assert_eq!(err.exit_code(), 2);
    let msg = err.to_string();
    assert!(msg.contains("migration 3 (broken)"), "{msg}");
    // versions 1 and 2 stay applied, nothing of 3 remains
    let db = Db::open_with(host.as_ref(), path, &[V1, V2]).unwrap();
    assert_eq!(db.schema_version().unwrap(), 2);
    assert_eq!(tables(&db), ["a", "schema_history"]);
}

#[test]
fn a_database_from_a_newer_moi_is_refused_untouched() {
    let host = common::minimal_rw("db-newer");
    let path = Path::new("/moi.db");
    drop(Db::open_with(host.as_ref(), path, &[V1, V2]).unwrap());
    let err = Db::open_with(host.as_ref(), path, &[V1]).unwrap_err();
    assert_eq!(
        err.to_string(),
        "state database: /moi.db has schema version 2 but this moi only knows version 1: upgrade moi (never downgrade over existing state)"
    );
    assert_eq!(Db::open_with(host.as_ref(), path, &[V1, V2]).unwrap().schema_version().unwrap(), 2);
}

#[test]
fn a_misnumbered_migration_list_is_rejected() {
    let host = common::minimal_rw("db-misnumbered");
    let err = Db::open_with(host.as_ref(), Path::new("/moi.db"), &[V2]).unwrap_err();
    assert!(err.to_string().contains("migrations must be numbered 1, 2, 3"), "{err}");
}
