//! `moi.db`: SQLite with a versioned schema and forward-only migrations.
//!
//! The schema version is SQLite's `user_version`. Opening applies every migration newer than it, each
//! in its own transaction; a database written by a newer moi is refused untouched, so a downgrade can
//! never corrupt state. Shipped migrations are never edited — a schema change is a new migration.

use std::path::Path;
use std::time::Duration;

use rusqlite::Connection;

use crate::error::Error;
use crate::host::{self, Host};

/// One schema step. `sql` may contain several statements.
#[derive(Debug, Clone, Copy)]
pub struct Migration {
    pub version: u32,
    pub name: &'static str,
    pub sql: &'static str,
}

/// Every schema step moi has shipped, oldest first. Append only.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 1,
        name: "checks, monitors, heal and schedule state",
        sql: "
        -- last N results per check (§ Checks)
        CREATE TABLE check_results (
            id          INTEGER PRIMARY KEY,
            check_name  TEXT    NOT NULL,
            at          INTEGER NOT NULL,                 -- unix seconds
            status      TEXT    NOT NULL CHECK (status IN ('up', 'down')),
            message     TEXT    NOT NULL,
            duration_ms INTEGER NOT NULL DEFAULT 0,
            pushed      INTEGER NOT NULL DEFAULT 0
        );
        CREATE INDEX check_results_by_check ON check_results (check_name, at);

        -- conditions that must hold for N consecutive runs before they are reported (§ Checks)
        CREATE TABLE sustained (
            check_name TEXT    NOT NULL,
            condition  TEXT    NOT NULL,
            runs       INTEGER NOT NULL,
            since      INTEGER NOT NULL,
            PRIMARY KEY (check_name, condition)
        ) WITHOUT ROWID;

        -- values of the previous run, for deltas: CPU counters, restart counts (§ Checks)
        CREATE TABLE check_values (
            check_name TEXT    NOT NULL,
            key        TEXT    NOT NULL,
            value      TEXT    NOT NULL,
            at         INTEGER NOT NULL,
            PRIMARY KEY (check_name, key)
        ) WITHOUT ROWID;

        -- which Kuma monitor belongs to which check/container/job, and its push token (§ Monitors)
        CREATE TABLE monitor_bindings (
            owner          TEXT    PRIMARY KEY,           -- e.g. check:resources, container:jellyfin
            monitor_name   TEXT    NOT NULL,
            kuma_id        INTEGER,
            push_token     TEXT,
            created_by_moi INTEGER NOT NULL DEFAULT 0,    -- only these may ever be pruned
            updated_at     INTEGER NOT NULL
        ) WITHOUT ROWID;

        -- when each heal rule last acted (§ Daemon)
        CREATE TABLE heal_cooldowns (
            rule     TEXT    PRIMARY KEY,
            last_run INTEGER NOT NULL
        ) WITHOUT ROWID;

        -- last run of each scheduled job, so missed calendar jobs are caught up after boot (§ Daemon)
        CREATE TABLE schedule_runs (
            job         TEXT    PRIMARY KEY,
            last_run    INTEGER NOT NULL,
            last_status TEXT
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 2,
        name: "snapshot file table and capture cache",
        sql: "
        -- every file in state/snapshot and state/volatile: which collector owns it, and for copies of
        -- host files the (size, mtime, inode) -> sha256 cache that lets unchanged files be skipped (§ Snapshot)
        CREATE TABLE snapshot_files (
            path      TEXT    PRIMARY KEY,                -- relative to state/, e.g. snapshot/files/etc/hosts
            collector TEXT    NOT NULL,
            kind      TEXT    NOT NULL CHECK (kind IN ('gen', 'file', 'link', 'skipped')),
            source    TEXT    NOT NULL DEFAULT '',        -- host path of a copied file
            size      INTEGER NOT NULL DEFAULT 0,
            mtime_ns  INTEGER NOT NULL DEFAULT 0,
            inode     INTEGER NOT NULL DEFAULT 0,
            mode      INTEGER NOT NULL DEFAULT 0,
            uid       INTEGER NOT NULL DEFAULT 0,
            gid       INTEGER NOT NULL DEFAULT 0,
            sha256    TEXT    NOT NULL DEFAULT ''         -- '-> target' for symlinks, '-' if not hashed
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 3,
        name: "context shares and settings",
        sql: "
        -- copies of CONTEXT.md uploaded for sharing, so expired ones can be deleted and listed (§ Context)
        CREATE TABLE context_shares (
            key        TEXT    PRIMARY KEY,               -- object key in the share bucket: ctx/<random>.md
            created_at INTEGER NOT NULL,
            expires_at INTEGER NOT NULL
        ) WITHOUT ROWID;

        -- small facts moi remembers about what it already did
        CREATE TABLE settings (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 4,
        name: "backup runs",
        sql: "
        -- one row per backup run: what `moi status`, the audit and the context file say about backups
        CREATE TABLE backup_runs (
            id         INTEGER PRIMARY KEY,
            at         INTEGER NOT NULL,
            status     TEXT    NOT NULL,              -- ok | failed
            bytes      INTEGER NOT NULL DEFAULT 0,    -- size of the local run directory
            duration_s INTEGER NOT NULL DEFAULT 0,
            message    TEXT    NOT NULL DEFAULT ''    -- the last error, or the directory
        );
    ",
    },
    Migration {
        version: 5,
        name: "no settings of the removed migrate command",
        sql: "
        DELETE FROM settings WHERE key LIKE 'migrate.%';
    ",
    },
    Migration {
        version: 6,
        name: "monitors are found by their owner key in Kuma",
        sql: "
        -- Kuma says whose a monitor is; a binding remembers its id and push token, and whether moi
        -- paused it (only those are resumed)
        ALTER TABLE monitor_bindings DROP COLUMN created_by_moi;
        ALTER TABLE monitor_bindings DROP COLUMN monitor_name;
        ALTER TABLE monitor_bindings ADD COLUMN paused_by_moi INTEGER NOT NULL DEFAULT 0;

        -- how long what a monitor is for has been seen missing (§ Monitors, What is gone)
        CREATE TABLE monitor_absences (
            owner      TEXT    PRIMARY KEY,
            seen       INTEGER NOT NULL,              -- the last look that found it missing
            total      INTEGER NOT NULL DEFAULT 0,    -- seconds seen missing, over every boot
            boot       TEXT    NOT NULL,              -- the boot of the last look
            boot_total INTEGER NOT NULL DEFAULT 0     -- seconds seen missing since that boot
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 7,
        name: "every change moi makes is kept",
        sql: "
        -- what moi changed, before → after and why, by which command or job (§ How moi talks)
        CREATE TABLE changes (
            id      INTEGER PRIMARY KEY,
            time    INTEGER NOT NULL,              -- unix seconds
            by      TEXT    NOT NULL,              -- `moi init`, the daemon's job
            place   TEXT    NOT NULL,              -- server, cloudflare, kuma, proxy, …
            what    TEXT    NOT NULL,
            before  TEXT,
            after   TEXT,
            why     TEXT    NOT NULL,
            copy    TEXT,
            undo    TEXT
        );
        CREATE INDEX changes_time ON changes (time);
    ",
    },
    Migration {
        version: 8,
        name: "every undo is a moi command",
        sql: "
        -- what `moi undo <code>` does, for the changes whose undo names it (§ How moi talks)
        CREATE TABLE undos (
            code   TEXT    PRIMARY KEY,           -- the action's digest, as the undo text names it
            action TEXT    NOT NULL,              -- JSON: what it does
            time   INTEGER NOT NULL,              -- unix seconds: when the change was made
            done   INTEGER                        -- unix seconds: when `moi undo` did it
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 9,
        name: "a job's last run keeps what it said and how long it took",
        sql: "
        -- `moi status` shows each job's last run across restarts: its message and duration (4D of QA pass 4)
        ALTER TABLE schedule_runs ADD COLUMN last_message TEXT;
        ALTER TABLE schedule_runs ADD COLUMN last_duration_ms INTEGER;
    ",
    },
    Migration {
        version: 10,
        name: "files a container writes again when it starts",
        sql: "
        -- after each boot, a file in /etc below a folder a container mounts, changed just after that
        -- container started in the boot; two boots make it one the audit names, not a gap (src/remade.rs)
        CREATE TABLE remade_files (
            path      TEXT NOT NULL,
            container TEXT NOT NULL,
            boot_id   TEXT NOT NULL,
            PRIMARY KEY (path, boot_id)
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 11,
        name: "files that change by themselves",
        sql: "
        -- a captured file that changed in several snapshots in a row, with nothing else and no command
        -- in between: from `since` on its copy is in the volatile tree (src/snapshot/files.rs)
        CREATE TABLE self_changing (
            path   TEXT    PRIMARY KEY,           -- the file on the server
            streak INTEGER NOT NULL,              -- snapshots in a row it changed in
            last   INTEGER NOT NULL,              -- unix seconds: the last of them
            since  INTEGER                        -- unix seconds: from when it counts as changing by itself
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 12,
        name: "files that change by themselves now and then",
        sql: "
        -- unix seconds, comma separated: when the file changed alone with no command in the hour
        -- before, within the days the rule counts (src/snapshot/files.rs)
        ALTER TABLE self_changing ADD COLUMN times TEXT NOT NULL DEFAULT '';
    ",
    },
    Migration {
        version: 13,
        name: "what moi sent to its push monitors, a row for each report",
        sql: "
        -- every report moi pushes is written down before it is sent, so that one moi did not send is
        -- told apart (src/monitors.rs). A row for each: threads and processes that report at once
        -- each insert their own, and none writes over another's. The record of before was one value
        -- for every monitor, in which reports were lost; it goes, with what was concluded from it.
        CREATE TABLE monitor_sent (
            id      INTEGER PRIMARY KEY,
            owner   TEXT    NOT NULL,              -- e.g. check:resources
            message TEXT    NOT NULL,
            at      INTEGER NOT NULL               -- unix seconds
        );
        CREATE INDEX monitor_sent_by_owner ON monitor_sent (owner, id);
        DELETE FROM settings WHERE key IN ('monitors.sent', 'monitors.foreign');
        -- an answer to a question moi no longer asks (the move to Uptime Kuma 2)
        DELETE FROM settings WHERE key = 'kuma.move.no';
    ",
    },
];

/// An open `moi.db` at the current schema.
#[derive(Debug)]
pub struct Db {
    conn: Connection,
}

fn db_err(e: rusqlite::Error) -> Error {
    Error::Db(e.to_string())
}

impl Db {
    /// Open (creating or migrating) the database at a host path with the shipped [`MIGRATIONS`].
    pub fn open(host: &dyn Host, path: &Path) -> Result<Self, Error> {
        Self::open_with(host, path, MIGRATIONS)
    }

    /// Like [`Db::open`] with an explicit migration list (tests exercise the migrator with their own).
    pub fn open_with(host: &dyn Host, path: &Path, migrations: &[Migration]) -> Result<Self, Error> {
        if let Some(bad) = migrations.iter().enumerate().find(|(i, m)| m.version as usize != i + 1) {
            return Err(Error::Db(format!(
                "migrations must be numbered 1, 2, 3, … without gaps (found version {} at position {})",
                bad.1.version,
                bad.0 + 1
            )));
        }
        let real = host
            .real_path(path)
            .map_err(|e| Error::host(format!("cannot open state database {}", path.display()), e))?;
        let created = !host.exists(path);
        let mut conn =
            Connection::open(&real).map_err(|e| Error::Db(format!("cannot open {}: {e}", path.display())))?;
        if created {
            // Before anything is stored: check results and push tokens are nobody else's business.
            host.set_mode(path, 0o600)
                .map_err(|e| Error::host(format!("cannot protect state database {}", path.display()), e))?;
        }
        conn.busy_timeout(Duration::from_secs(5)).map_err(db_err)?;
        conn.pragma_update(None, "foreign_keys", true).map_err(db_err)?;

        let current: u32 = conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(db_err)?;
        let known = migrations.last().map_or(0, |m| m.version);
        if current > known {
            return Err(Error::Db(format!(
                "{} has schema version {current} but this moi only knows version {known}: upgrade moi (never downgrade over existing state)",
                path.display()
            )));
        }
        let now = host::unix_seconds(host.now());
        for m in migrations.iter().filter(|m| m.version > current) {
            let failed = |e: rusqlite::Error| {
                Error::Db(format!("migration {} ({}) failed, nothing of it was applied: {e}", m.version, m.name))
            };
            let tx = conn.transaction().map_err(failed)?;
            tx.execute_batch(
                "CREATE TABLE IF NOT EXISTS schema_history (
                    version    INTEGER PRIMARY KEY,
                    name       TEXT    NOT NULL,
                    applied_at INTEGER NOT NULL
                ) WITHOUT ROWID;",
            )
            .map_err(failed)?;
            tx.execute_batch(m.sql).map_err(failed)?;
            tx.execute(
                "INSERT INTO schema_history (version, name, applied_at) VALUES (?1, ?2, ?3)",
                (m.version, m.name, now),
            )
            .map_err(failed)?;
            tx.pragma_update(None, "user_version", m.version).map_err(failed)?;
            tx.commit().map_err(failed)?;
        }
        Ok(Self { conn })
    }

    /// The schema version stored in the file.
    pub fn schema_version(&self) -> Result<u32, Error> {
        self.conn.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(db_err)
    }

    pub fn conn(&self) -> &Connection {
        &self.conn
    }

    /// A small fact moi remembers (the `settings` table).
    pub fn setting(&self, key: &str) -> Option<String> {
        self.conn.query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).ok()
    }

    pub fn set_setting(&self, key: &str, value: &str) {
        let _ = self.conn.execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            (key, value),
        );
    }

    /// Change a setting from what it holds now (`None`: not set) to what `change` gives (`None`:
    /// unset), read and written in one transaction that takes the write lock at its start: no other
    /// thread or process writes in between, so of two that add to the same list at once, neither's
    /// entry is lost. Seen on a real server with the record of what moi sent to its monitors, which
    /// was read, changed and written back with two statements.
    pub fn change_setting(&self, key: &str, change: impl FnOnce(Option<&str>) -> Option<String>) {
        // inside a transaction that is already open, this is part of it
        let tx = rusqlite::Transaction::new_unchecked(&self.conn, rusqlite::TransactionBehavior::Immediate).ok();
        match change(self.setting(key).as_deref()) {
            Some(value) => self.set_setting(key, &value),
            None => self.unset_setting(key),
        }
        if let Some(tx) = tx {
            let _ = tx.commit();
        }
    }

    /// [`Db::change_setting`] for a setting that holds JSON: `change` works on the value, which is the
    /// type's default where the setting is not set or not understood.
    pub fn change_json<T: serde::de::DeserializeOwned + serde::Serialize + Default>(
        &self,
        key: &str,
        change: impl FnOnce(&mut T),
    ) {
        self.change_setting(key, |text| {
            let mut value: T = text.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
            change(&mut value);
            Some(serde_json::to_string(&value).unwrap_or_default())
        });
    }

    pub fn unset_setting(&self, key: &str) {
        let _ = self.conn.execute("DELETE FROM settings WHERE key = ?1", [key]);
    }
}
