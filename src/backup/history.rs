//! `moi backup --history`: the backups that were made, how large and how long each was, whether its copy
//! got off this server, and what each restore test brought back.
//!
//! Spec: ARCHITECTURE.md § Backup (What was made).

use serde::Serialize;

use crate::state::db::Db;

/// A run, as it was written down when it ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Run {
    /// When it ended, in unix seconds.
    pub at: i64,
    pub ok: bool,
    pub bytes: i64,
    pub seconds: i64,
    /// `ok`, `failed`, `off`, `not reached`; `None` for a run that did not write it down.
    pub offsite: Option<String>,
    pub files: Option<i64>,
    /// The databases it holds a dump of.
    pub dumps: Vec<String>,
    /// Its directory, or what went wrong.
    pub said: String,
}

/// A backup restored to see whether it can be.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Drill {
    pub at: i64,
    pub ok: bool,
    pub dir: String,
    /// A line for each thing it restored.
    pub lines: Vec<String>,
}

fn list(text: Option<String>) -> Vec<String> {
    text.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The latest `count` runs, newest first.
pub fn runs(db: &Db, count: usize) -> Vec<Run> {
    db.conn()
        .prepare(
            "SELECT at, status = 'ok', bytes, duration_s, offsite, files, dumps, message FROM backup_runs ORDER BY id DESC LIMIT ?1",
        )
        .and_then(|mut s| {
            let rows = s.query_map([i64::try_from(count).unwrap_or(i64::MAX)], |r| {
                Ok(Run {
                    at: r.get(0)?,
                    ok: r.get(1)?,
                    bytes: r.get(2)?,
                    seconds: r.get(3)?,
                    offsite: r.get(4)?,
                    files: r.get(5)?,
                    dumps: list(r.get(6)?),
                    said: r.get(7)?,
                })
            })?;
            rows.collect()
        })
        .unwrap_or_default()
}

/// The latest `count` restore tests, newest first.
pub fn drills(db: &Db, count: usize) -> Vec<Drill> {
    db.conn()
        .prepare("SELECT at, ok, dir, lines FROM backup_drills ORDER BY at DESC, rowid DESC LIMIT ?1")
        .and_then(|mut s| {
            let rows = s.query_map([i64::try_from(count).unwrap_or(i64::MAX)], |r| {
                Ok(Drill { at: r.get(0)?, ok: r.get(1)?, dir: r.get(2)?, lines: list(r.get(3)?) })
            })?;
            rows.collect()
        })
        .unwrap_or_default()
}
