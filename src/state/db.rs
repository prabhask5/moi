//! `moi.db`: SQLite with a versioned schema and forward-only migrations.
//!
//! The schema version is SQLite's `user_version`. Opening applies every migration newer than it, each
//! in its own transaction; a database written by a newer moi is refused untouched, so a downgrade can
//! never corrupt state. A shipped migration is never edited: a schema change is a new migration.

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

/// Every schema step, oldest first. Append only: the numbers need not start at 1, only their order
/// matters.
pub const MIGRATIONS: &[Migration] = &[
    Migration {
        version: 13,
        name: "the schema",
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

        -- which Kuma monitor belongs to which check, name or job: Kuma says whose a monitor is, and a
        -- binding remembers its id and push token, and whether moi paused it (§ Monitors)
        CREATE TABLE monitor_bindings (
            owner         TEXT    PRIMARY KEY,            -- e.g. check:resources, route:photos.example.com
            kuma_id       INTEGER,
            push_token    TEXT,
            updated_at    INTEGER NOT NULL,
            paused_by_moi INTEGER NOT NULL DEFAULT 0      -- only these are resumed
        ) WITHOUT ROWID;

        -- when each heal rule last acted (§ Daemon)
        CREATE TABLE heal_cooldowns (
            rule     TEXT    PRIMARY KEY,
            last_run INTEGER NOT NULL
        ) WITHOUT ROWID;

        -- last run of each scheduled job, so missed calendar jobs are caught up after boot (§ Daemon)
        CREATE TABLE schedule_runs (
            job              TEXT    PRIMARY KEY,
            last_run         INTEGER NOT NULL,
            last_status      TEXT,
            last_message     TEXT,                        -- what the run said, for `moi status`
            last_duration_ms INTEGER
        ) WITHOUT ROWID;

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

        -- one row per backup run: what `moi status`, the audit and the context file say about backups
        CREATE TABLE backup_runs (
            id         INTEGER PRIMARY KEY,
            at         INTEGER NOT NULL,
            status     TEXT    NOT NULL,              -- ok | failed
            bytes      INTEGER NOT NULL DEFAULT 0,    -- size of the local run directory
            duration_s INTEGER NOT NULL DEFAULT 0,
            message    TEXT    NOT NULL DEFAULT ''    -- the last error, or the directory
        );

        -- how long what a monitor is for has been seen missing (§ Monitors, What is gone)
        CREATE TABLE monitor_absences (
            owner      TEXT    PRIMARY KEY,
            seen       INTEGER NOT NULL,              -- the last look that found it missing
            total      INTEGER NOT NULL DEFAULT 0,    -- seconds seen missing, over every boot
            boot       TEXT    NOT NULL,              -- the boot of the last look
            boot_total INTEGER NOT NULL DEFAULT 0     -- seconds seen missing since that boot
        ) WITHOUT ROWID;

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

        -- what `moi undo <code>` does, for the changes whose undo names it (§ How moi talks)
        CREATE TABLE undos (
            code   TEXT    PRIMARY KEY,           -- the action's digest, as the undo text names it
            action TEXT    NOT NULL,              -- JSON: what it does
            time   INTEGER NOT NULL,              -- unix seconds: when the change was made
            done   INTEGER                        -- unix seconds: when `moi undo` did it
        ) WITHOUT ROWID;

        -- after each boot, a file in /etc below a folder a container mounts, changed just after that
        -- container started in the boot; two boots make it one the audit names, not a gap (src/remade.rs)
        CREATE TABLE remade_files (
            path      TEXT NOT NULL,
            container TEXT NOT NULL,
            boot_id   TEXT NOT NULL,
            PRIMARY KEY (path, boot_id)
        ) WITHOUT ROWID;

        -- a captured file that changed in several snapshots in a row, with nothing else and no command
        -- in between: from `since` on its copy is in the volatile tree (src/snapshot/files.rs)
        CREATE TABLE self_changing (
            path   TEXT    PRIMARY KEY,           -- the file on the server
            streak INTEGER NOT NULL,              -- snapshots in a row it changed in
            last   INTEGER NOT NULL,              -- unix seconds: the last of them
            since  INTEGER,                       -- unix seconds: from when it counts as changing by itself
            -- unix seconds, comma separated: when the file changed alone with no command in the hour
            -- before, within the days the rule counts
            times  TEXT    NOT NULL DEFAULT ''
        ) WITHOUT ROWID;

        -- every report moi pushes is written down before it is sent, so that one moi did not send is
        -- told apart (src/monitors.rs). A row for each: threads and processes that report at once
        -- each insert their own, and none writes over another's.
        CREATE TABLE monitor_sent (
            id      INTEGER PRIMARY KEY,
            owner   TEXT    NOT NULL,              -- e.g. check:resources
            message TEXT    NOT NULL,
            at      INTEGER NOT NULL               -- unix seconds
        );
        CREATE INDEX monitor_sent_by_owner ON monitor_sent (owner, id);
    ",
    },
    Migration {
        version: 14,
        name: "the connector",
        sql: "
        -- ARCHITECTURE.md § The connector (Where it keeps things). Secrets (tokens, codes) are kept
        -- only as their SHA-256; the PIN as its Argon2id hash.
        CREATE TABLE mcp_clients (
            id            TEXT PRIMARY KEY,            -- the client_id moi gave it
            name          TEXT NOT NULL,               -- what the app calls itself
            redirect_uris TEXT NOT NULL,               -- JSON array
            made          INTEGER NOT NULL
        );
        CREATE TABLE mcp_grants (
            id      TEXT PRIMARY KEY,
            client  TEXT NOT NULL REFERENCES mcp_clients(id),
            name    TEXT NOT NULL,                     -- e.g. Claude, laptop
            level   TEXT NOT NULL,                     -- read, plan, write, exec
            server  TEXT NOT NULL,                     -- real, or a test server's name
            made    INTEGER NOT NULL,
            until   INTEGER NOT NULL,
            ended   INTEGER                            -- when the user or a session ended it
        );
        CREATE TABLE mcp_tokens (
            hash    TEXT PRIMARY KEY,                  -- SHA-256 of the token, hex
            grant_id TEXT NOT NULL REFERENCES mcp_grants(id),
            kind    TEXT NOT NULL,                     -- access, refresh
            until   INTEGER NOT NULL,
            used    INTEGER                            -- a refresh token is used once
        );
        CREATE TABLE mcp_codes (
            hash      TEXT PRIMARY KEY,                -- SHA-256 of the authorization code
            client    TEXT NOT NULL,
            redirect  TEXT NOT NULL,
            challenge TEXT NOT NULL,                   -- PKCE S256
            grant_id  TEXT NOT NULL,
            until     INTEGER NOT NULL
        );
        CREATE TABLE mcp_plans (
            id       TEXT PRIMARY KEY,
            grant_id TEXT NOT NULL,
            words    TEXT NOT NULL,                    -- JSON array: the command line
            answers  TEXT NOT NULL,                    -- JSON object: question id -> answer
            plan     TEXT NOT NULL,                    -- JSON: what the dry run showed
            digest   TEXT NOT NULL,                    -- of what the plan read
            tier     TEXT NOT NULL,
            made     INTEGER NOT NULL,
            until    INTEGER NOT NULL
        );
        CREATE TABLE mcp_approvals (
            id       TEXT PRIMARY KEY,
            plan     TEXT NOT NULL,
            grant_id TEXT NOT NULL,
            why      TEXT NOT NULL,
            sent     TEXT NOT NULL,                    -- JSON array of the channels it went by
            made     INTEGER NOT NULL,
            until    INTEGER NOT NULL,
            answer   TEXT,                             -- approved, denied, expired
            reason   TEXT,
            answered INTEGER,
            window   INTEGER                           -- seconds of a write window opened with it
        );
        CREATE TABLE mcp_windows (
            id       TEXT PRIMARY KEY,
            grant_id TEXT NOT NULL,
            kind     TEXT NOT NULL,                    -- writes, root
            opened   INTEGER NOT NULL,
            until    INTEGER NOT NULL,
            closed   INTEGER,
            why_closed TEXT
        );
        CREATE TABLE mcp_calls (
            id       INTEGER PRIMARY KEY,
            at       INTEGER NOT NULL,
            grant_id TEXT NOT NULL,
            tool     TEXT NOT NULL,
            words    TEXT,
            outcome  TEXT NOT NULL,
            job      TEXT                              -- the job of a long run
        );
        CREATE INDEX mcp_calls_by_time ON mcp_calls (at);
        CREATE TABLE mcp_jobs (
            id       TEXT PRIMARY KEY,
            grant_id TEXT NOT NULL,
            kind     TEXT NOT NULL,                    -- apply, exec
            words    TEXT NOT NULL,
            state    TEXT NOT NULL,                    -- running, done, failed, stopped
            output   TEXT NOT NULL DEFAULT '',
            changes  TEXT NOT NULL DEFAULT '[]',
            exit     INTEGER,
            started  INTEGER NOT NULL,
            ended    INTEGER,
            window   TEXT
        );
        CREATE TABLE passkeys (
            id         TEXT PRIMARY KEY,               -- credential id, base64url
            name       TEXT NOT NULL,                  -- the device, e.g. iPhone
            public_key BLOB NOT NULL,                  -- COSE key
            alg        INTEGER NOT NULL,
            sign_count INTEGER NOT NULL,
            made       INTEGER NOT NULL,
            used       INTEGER
        );
        CREATE TABLE mcp_secrets (
            name  TEXT PRIMARY KEY,                    -- pin, setup
            value TEXT NOT NULL,                       -- a hash, never the thing itself
            until INTEGER,
            tries INTEGER NOT NULL DEFAULT 0,
            locked_until INTEGER
        );
        CREATE TABLE mcp_sessions (
            hash  TEXT PRIMARY KEY,                    -- SHA-256 of the browser's cookie
            made  INTEGER NOT NULL,
            until INTEGER NOT NULL
        );
        CREATE TABLE mcp_challenges (
            hash  TEXT PRIMARY KEY,                    -- SHA-256 of a WebAuthn challenge
            purpose TEXT NOT NULL,
            until INTEGER NOT NULL
        );
    ",
    },
    Migration {
        version: 15,
        name: "the pushes of a window",
        sql: "
        -- when the push 10 minutes before a window ends went, so that it goes once
        ALTER TABLE mcp_windows ADD COLUMN warned INTEGER;
    ",
    },
    Migration {
        version: 16,
        name: "the app",
        sql: "
        -- a signed-in browser or Home Screen app: how it signed in and when it was used last
        DROP TABLE mcp_sessions;
        CREATE TABLE app_sessions (
            hash    TEXT PRIMARY KEY,                  -- SHA-256 of its cookie
            device  TEXT NOT NULL,                     -- the device's kind: iPhone, Mac
            passkey TEXT,                              -- the passkey it signed in with; none for the PIN
            made    INTEGER NOT NULL,
            used    INTEGER NOT NULL
        );
        -- a device that gets pushes: its address at Apple's or Google's push service, and its keys
        CREATE TABLE app_devices (
            id       TEXT PRIMARY KEY,
            name     TEXT NOT NULL,
            endpoint TEXT NOT NULL UNIQUE,
            p256dh   TEXT NOT NULL,
            auth     TEXT NOT NULL,
            session  TEXT NOT NULL,                    -- the hash of the session that asked for them
            down     INTEGER NOT NULL DEFAULT 1,       -- whether it wants to hear that something is down
            made     INTEGER NOT NULL,
            pushed   INTEGER,                          -- the last push it took
            failed   INTEGER                           -- since when it takes none
        );
        -- an app the user let in by comparing six signs, and its token
        CREATE TABLE app_tokens (
            id   TEXT PRIMARY KEY,
            name TEXT NOT NULL,
            hash TEXT NOT NULL UNIQUE,
            made INTEGER NOT NULL,
            used INTEGER
        );
        -- an app that asks to be let in
        CREATE TABLE app_pairs (
            challenge TEXT PRIMARY KEY,                -- SHA-256 of what the app keeps to itself
            name      TEXT NOT NULL,
            until     INTEGER NOT NULL,
            answer    TEXT                             -- yes, no
        );
        -- what doesn't ring, until when (0: until it is up again)
        CREATE TABLE mutes (
            app   TEXT PRIMARY KEY,
            until INTEGER NOT NULL
        );
        -- the last 24 hours, a reading each minute
        CREATE TABLE metrics (
            at   INTEGER PRIMARY KEY,
            mem  REAL,                                 -- bytes in use
            cpu  REAL,                                 -- percent of all cores
            heat REAL                                  -- degrees Celsius
        );
    ",
    },
    Migration {
        version: 17,
        name: "one server",
        sql: "
        -- a grant is one of this server, and there is no other
        ALTER TABLE mcp_grants DROP COLUMN server;
    ",
    },
    Migration {
        version: 18,
        name: "one list in the chat",
        sql: "
        -- what each call of a chat asked and got, for the list the chat shows
        CREATE TABLE mcp_entries (
            id       INTEGER PRIMARY KEY,
            grant_id TEXT NOT NULL,
            chat     TEXT NOT NULL,                    -- the chat, where its app says which; else empty
            at       INTEGER NOT NULL,
            rev      INTEGER NOT NULL,                 -- rises with every change of any entry
            ref      TEXT,                             -- the approval, job or look it waits for
            state    TEXT NOT NULL,                    -- running, waiting, done, failed, denied, expired
            data     TEXT NOT NULL
        );
        CREATE INDEX mcp_entries_by_rev ON mcp_entries (grant_id, rev);
        -- a list in a chat: its entries are those from its first on, until the next list of the same chat
        CREATE TABLE mcp_boards (
            id       TEXT PRIMARY KEY,
            grant_id TEXT NOT NULL,
            chat     TEXT NOT NULL,
            at       INTEGER NOT NULL,
            first    INTEGER NOT NULL
        );
        ",
    },
    Migration {
        version: 19,
        name: "what each app uses",
        sql: "
        ALTER TABLE metrics ADD COLUMN disk REAL;      -- MB a second, read and written, all disks
        -- every five minutes for a day, an hour's average for a month
        CREATE TABLE app_metrics (
            app TEXT NOT NULL,                         -- the app's id
            at  INTEGER NOT NULL,
            mem REAL,                                  -- gigabytes
            cpu REAL,                                  -- percent of all cores
            up  REAL,                                  -- 1 up, 0 down; NULL while it is stopped on purpose
            PRIMARY KEY (app, at)
        ) WITHOUT ROWID;
    ",
    },
    Migration {
        version: 20,
        name: "what a backup did",
        sql: "
        ALTER TABLE metrics ADD COLUMN swap REAL;      -- gigabytes in use
        ALTER TABLE backup_runs ADD COLUMN offsite TEXT;     -- ok, failed, off, not reached; NULL: not written down
        ALTER TABLE backup_runs ADD COLUMN files INTEGER;
        ALTER TABLE backup_runs ADD COLUMN dumps TEXT;       -- JSON: the databases it holds
        -- each time a backup was restored to see whether it can be
        CREATE TABLE backup_drills (
            at    INTEGER NOT NULL,
            ok    INTEGER NOT NULL,
            dir   TEXT NOT NULL,                       -- the backup that was restored
            lines TEXT NOT NULL                        -- JSON: a line for each thing it restored
        );
    ",
    },
    Migration {
        version: 21,
        name: "the passcode and tokens",
        sql: "
        -- how many digits the passcode has: the last one sends it
        ALTER TABLE mcp_secrets ADD COLUMN digits INTEGER;
        UPDATE mcp_secrets SET name = 'passcode', digits = 6 WHERE name = 'pin';
        ALTER TABLE app_sessions ADD COLUMN browser TEXT NOT NULL DEFAULT '';
        -- how a token begins, which is what is shown of it
        ALTER TABLE app_tokens ADD COLUMN starts TEXT NOT NULL DEFAULT '';
        DROP TABLE app_pairs;
    ",
    },
    Migration {
        version: 22,
        name: "a list is shown again",
        sql: "
        -- the first entry made after it was shown, and where it stops: it was shown again further down
        ALTER TABLE mcp_boards ADD COLUMN shown INTEGER NOT NULL DEFAULT 0;
        ALTER TABLE mcp_boards ADD COLUMN stops INTEGER;
    ",
    },
    Migration {
        version: 23,
        name: "iPhone apps that ring",
        sql: "
        -- where an iPhone app is reached while it is closed: an address of the dashboard it came from
        CREATE TABLE app_phones (
            endpoint TEXT PRIMARY KEY,                 -- a phone, or an activity on its lock screen
            kind     TEXT NOT NULL,                    -- device, activity, activity_start
            p256dh   TEXT NOT NULL,                    -- what a push to a device is sealed with
            auth     TEXT NOT NULL,
            wants    TEXT,                             -- JSON: the kinds it wants; null: all
            about    TEXT NOT NULL,                    -- which activity it is
            app      TEXT NOT NULL,                    -- the API token it came with, and goes with
            made     INTEGER NOT NULL
        );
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

/// The whole database at `from`, copied to `to` as it is now, what its write-ahead log holds included.
///
/// # Errors
/// When either cannot be opened or written.
pub fn copy(host: &dyn Host, from: &Path, to: &Path) -> Result<(), Error> {
    // the file is there first, so that nobody else can read it while it is written
    host.write(to, b"", 0o600).map_err(|e| Error::host(format!("cannot write {}", to.display()), e))?;
    let real = |path: &Path| {
        host.real_path(path).map_err(|e| Error::host(format!("cannot open state database {}", path.display()), e))
    };
    let source = Connection::open(real(from)?).map_err(db_err)?;
    source.busy_timeout(Duration::from_secs(5)).map_err(db_err)?;
    let mut target = Connection::open(real(to)?).map_err(db_err)?;
    copied(&source, &mut target).map_err(db_err)
}

/// All of `from` into `to`, as it is at one moment, also while others write to it all the time. SQLite begins
/// such a copy again whenever somebody wrote in between, so one that is written to every second would never
/// be done. With a write-ahead log a reader holds its moment and nobody waits for it: it is held for the whole
/// copy. Without one whoever writes waits for a reader: the copy goes in pieces, and where they come to twice
/// the database, the rest of it in one go.
///
/// # Errors
/// When either cannot be read or written.
pub fn copied(from: &Connection, to: &mut Connection) -> rusqlite::Result<()> {
    use rusqlite::backup::{Backup, StepResult};
    const PIECE: i32 = 2048;
    from.busy_timeout(Duration::from_secs(5))?;
    let log = from.query_row("PRAGMA journal_mode", [], |r| r.get::<_, String>(0))?.eq_ignore_ascii_case("wal");
    let held = log.then(|| from.unchecked_transaction()).transpose()?;
    if held.is_some() {
        // a transaction has its moment from its first look on
        from.query_row("SELECT COUNT(*) FROM sqlite_master", [], |r| r.get::<_, i64>(0))?;
    }
    let copy = Backup::new(from, to)?;
    let (mut done, mut waited) = (0, 0);
    loop {
        let whole = held.is_none() && done > 2 * i64::from(copy.progress().pagecount.max(PIECE));
        match copy.step(if whole { -1 } else { PIECE })? {
            StepResult::Done => return Ok(()),
            StepResult::More => done += i64::from(PIECE),
            // somebody writes right now: a moment later nobody does
            _ if waited < 600 => {
                waited += 1;
                std::thread::sleep(Duration::from_millis(100));
            }
            _ => {
                return Err(rusqlite::Error::SqliteFailure(
                    rusqlite::ffi::Error::new(5),
                    Some("it was written to all the time".into()),
                ));
            }
        }
        if held.is_none() {
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

impl Db {
    /// Open (creating or migrating) the database at a host path with the shipped [`MIGRATIONS`].
    pub fn open(host: &dyn Host, path: &Path) -> Result<Self, Error> {
        Self::open_with(host, path, MIGRATIONS)
    }

    /// Like [`Db::open`] with an explicit migration list (tests exercise the migrator with their own).
    pub fn open_with(host: &dyn Host, path: &Path, migrations: &[Migration]) -> Result<Self, Error> {
        if let Some(bad) = migrations.windows(2).find(|pair| pair[1].version != pair[0].version + 1) {
            return Err(Error::Db(format!(
                "migrations must be numbered one after the other, without gaps (found version {} after {})",
                bad[1].version, bad[0].version
            )));
        }
        let real = host.real_path(path);
        let created = !host.exists(path);
        let mut conn = if host.planning() {
            // a plan works on a copy in memory: what it would store is not stored
            let mut copy = Connection::open_in_memory().map_err(db_err)?;
            if let (false, Ok(real)) = (created, &real) {
                let source = Connection::open_with_flags(real, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)
                    .map_err(|e| Error::Db(format!("cannot open {}: {e}", path.display())))?;
                copied(&source, &mut copy).map_err(db_err)?;
            }
            copy
        } else {
            let real = real.map_err(|e| Error::host(format!("cannot open state database {}", path.display()), e))?;
            Connection::open(&real).map_err(|e| Error::Db(format!("cannot open {}: {e}", path.display())))?
        };
        if created && !host.planning() {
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
            let tx = conn.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate).map_err(failed)?;
            // the daemon and a command can open it at the same moment: the other one may have applied it
            // while this one waited for its turn
            let there: u32 = tx.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(failed)?;
            if there >= m.version {
                continue;
            }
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
    /// entry is lost: a list read, changed and written back with two statements loses one, as the
    /// record of what moi sent to its monitors would.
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
