//! State dir layout and `moi.db` schema versioning (ARCHITECTURE.md § Files on a server, ARCHITECTURE.md § Snapshot (moi.db)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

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
            "app_devices",
            "app_metrics",
            "app_phones",
            "app_sessions",
            "app_tokens",
            "backup_drills",
            "backup_runs",
            "changes",
            "check_results",
            "check_values",
            "context_shares",
            "heal_cooldowns",
            "mcp_approvals",
            "mcp_boards",
            "mcp_calls",
            "mcp_challenges",
            "mcp_clients",
            "mcp_codes",
            "mcp_entries",
            "mcp_grants",
            "mcp_jobs",
            "mcp_plans",
            "mcp_secrets",
            "mcp_tokens",
            "mcp_windows",
            "metrics",
            "monitor_absences",
            "monitor_bindings",
            "monitor_sent",
            "mutes",
            "passkeys",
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
        .query_row("SELECT name, applied_at FROM schema_history WHERE version = ?1", [MIGRATIONS[0].version], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .unwrap();
    assert_eq!(name, MIGRATIONS[0].name);
    assert_eq!(at, 1_772_366_400, "2026-03-01T12:00:00Z from the fixture clock");
}

#[test]
fn shipped_migrations_are_numbered_without_gaps() {
    for pair in MIGRATIONS.windows(2) {
        assert_eq!(pair[1].version, pair[0].version + 1, "{}", pair[1].name);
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

/// The daemon's look at the names and a `moi route edit` of the user's each load the book, work on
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
    let err = Db::open_with(host.as_ref(), Path::new("/moi.db"), &[V1, V3_BROKEN]).unwrap_err();
    assert!(err.to_string().contains("without gaps (found version 3 after 1)"), "{err}");
}

#[test]
fn a_grant_goes_on_when_its_server_is_no_longer_written_down() {
    let host = common::minimal_rw("db-one-server");
    let path = Path::new("/moi.db");
    let before = MIGRATIONS.iter().position(|m| m.name == "one server").unwrap();
    let db = Db::open_with(host.as_ref(), path, &MIGRATIONS[..before]).unwrap();
    db.conn()
        .execute_batch(
            "INSERT INTO mcp_clients (id, name, redirect_uris, made) VALUES ('c', 'Claude', '[]', 1);
             INSERT INTO mcp_grants (id, client, name, level, server, made, until) VALUES ('g', 'c', 'laptop', 'write', 'real', 1, 9);
             INSERT INTO mcp_tokens (hash, grant_id, kind, until) VALUES ('FAKE', 'g', 'access', 9);",
        )
        .unwrap();
    drop(db);
    let db = Db::open(host.as_ref(), path).unwrap();
    let kept: (String, String, i64) = db
        .conn()
        .query_row(
            "SELECT g.name, g.level, g.until FROM mcp_tokens t JOIN mcp_grants g ON g.id = t.grant_id",
            [],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
        )
        .unwrap();
    assert_eq!(kept, ("laptop".to_string(), "write".to_string(), 9));
}

/// The daemon and a command open a new database at the same moment: each change of its schema is made once.
#[test]
fn a_database_opened_twice_at_once_gets_each_change_once() {
    let host = common::minimal_rw("db-at-once");
    let s = StateDir::new("/var/lib/moi");
    s.ensure(host.as_ref()).unwrap();
    std::thread::scope(|scope| {
        let all: Vec<_> =
            (0..8).map(|_| scope.spawn(|| s.open_db(host.as_ref()).map(|db| db.schema_version()))).collect();
        for one in all {
            assert_eq!(one.join().unwrap().unwrap().unwrap(), MIGRATIONS.last().unwrap().version);
        }
    });
}

/// A database that is written to all the time is copied as it was at one moment, and the copy comes to an end:
/// with a write-ahead log, whoever writes goes on meanwhile.
#[test]
fn a_database_that_is_never_quiet_is_copied_whole() {
    for mode in ["wal", "delete"] {
        let dir = std::env::temp_dir().join(format!("moi-busy-{mode}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let (live, copy) = (dir.join("live.db"), dir.join("copy.db"));
        let busy = rusqlite::Connection::open(&live).unwrap();
        busy.busy_timeout(std::time::Duration::from_secs(20)).unwrap();
        let is: String = busy.query_row(&format!("PRAGMA journal_mode={mode}"), [], |r| r.get(0)).unwrap();
        assert_eq!(is, mode);
        // two tables that always hold the same: a copy of two moments would not
        busy.execute_batch(
            "PRAGMA synchronous=OFF;
             CREATE TABLE a (n INTEGER, filler BLOB); CREATE TABLE b (n INTEGER);
             WITH RECURSIVE x(n) AS (SELECT 1 UNION ALL SELECT n + 1 FROM x WHERE n < 6000)
             INSERT INTO a SELECT n, randomblob(8000) FROM x;
             INSERT INTO b SELECT n FROM a;",
        )
        .unwrap();
        let done = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let over = std::sync::Arc::clone(&done);
        let writes = std::thread::spawn(move || {
            let mut n = 6000;
            while !over.load(std::sync::atomic::Ordering::Relaxed) {
                n += 1;
                busy.execute_batch(&format!(
                    "BEGIN IMMEDIATE; INSERT INTO a VALUES ({n}, randomblob(8000)); INSERT INTO b VALUES ({n}); COMMIT;"
                ))
                .unwrap();
                std::thread::sleep(std::time::Duration::from_millis(1));
            }
            n
        });
        std::thread::sleep(std::time::Duration::from_millis(50));
        let from = rusqlite::Connection::open_with_flags(&live, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY).unwrap();
        let mut to = rusqlite::Connection::open(&copy).unwrap();
        let began = std::time::Instant::now();
        let copied = cestmoi::state::db::copied(&from, &mut to);
        let took = began.elapsed();
        done.store(true, std::sync::atomic::Ordering::Relaxed);
        let last = writes.join().unwrap();
        copied.unwrap();
        assert!(took < std::time::Duration::from_secs(30), "{mode}: {took:?}");
        let (a, b, well): (i64, i64, String) = to
            .query_row(
                "SELECT (SELECT MAX(n) FROM a), (SELECT MAX(n) FROM b), (SELECT * FROM pragma_integrity_check)",
                [],
                |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
            )
            .unwrap();
        assert_eq!((a, well.as_str()), (b, "ok"), "{mode}");
        assert!((6000..=last).contains(&a), "{mode}: {a} of {last}");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
