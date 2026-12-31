//! How far the backup that runs now is, for whoever looks: the app's page, `moi status`.
//!
//! Spec: ARCHITECTURE.md § The app (Backups). The run writes down which of its four steps it is at; how
//! much is left is reckoned from how long the last one took. A run that ended badly leaves the step it
//! ended at.

use serde_json::{Value, json};

use crate::host::Host;
use crate::state::db::Db;

const RUNNING: &str = "backup.running";
const FAILED: &str = "backup.failed";
const DATABASES: &str = "backup.databases";
/// A run that said nothing for this long is over, however it ended: a first copy off the server can take a day.
const SILENT: i64 = 72 * 3600;
/// No run is late before this, and none that has no other before it before a day.
const EARLY: i64 = 3 * 3600;
const FIRST: i64 = 24 * 3600;

/// The steps of a run, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    Databases,
    Files,
    Away,
    Check,
}

fn name(step: Step, away: &str) -> String {
    match step {
        Step::Databases => "Databases".into(),
        Step::Files => "Files".into(),
        Step::Away => format!("To {away}"),
        Step::Check => "Check it".into(),
    }
}

const ORDER: [Step; 4] = [Step::Databases, Step::Files, Step::Away, Step::Check];

fn write(db: &Db, value: &Value) {
    db.set_setting(RUNNING, &value.to_string());
    crate::app::live::stir_all();
}

/// A run begins: `away` where its copy goes, where it goes anywhere. It is over when what is returned
/// is dropped.
pub fn begin<'a>(db: &'a Db, started: i64, away: Option<&str>) -> Running<'a> {
    let steps: Vec<Value> = ORDER
        .iter()
        .take(if away.is_some() { 4 } else { 2 })
        .map(|s| json!({ "name": name(*s, away.unwrap_or_default()), "note": "" }))
        .collect();
    write(db, &json!({ "started": started, "pid": std::process::id(), "steps": steps, "done": 0 }));
    Running(db)
}

/// A run that goes on: dropped, it is over, also where it ended on an error of moi's own.
#[allow(missing_debug_implementations)] // the database, which says nothing worth printing
pub struct Running<'a>(&'a Db);

impl Drop for Running<'_> {
    fn drop(&mut self) {
        self.0.unset_setting(RUNNING);
    }
}

/// The run is at `step` now; what the one before it did, in a few words.
pub fn at(db: &Db, step: Step, before: &str) {
    let Some(mut value) = stored(db, RUNNING) else { return };
    let i = ORDER.iter().position(|s| *s == step).unwrap_or(0);
    if let Some(note) = i.checked_sub(1).and_then(|i| value["steps"].get_mut(i)) {
        note["note"] = json!(before);
    }
    value["done"] = json!(i);
    write(db, &value);
}

/// The run is over. `why`: what went wrong, where something did.
pub fn end(db: &Db, databases: usize, why: Option<&str>) {
    let Some(mut value) = stored(db, RUNNING) else { return };
    db.unset_setting(RUNNING);
    match why {
        None => {
            db.unset_setting(FAILED);
            db.set_setting(DATABASES, &databases.to_string());
        }
        Some(why) => {
            let i = usize::try_from(value["done"].as_u64().unwrap_or(0)).unwrap_or(0);
            value["title"] = json!(match i {
                0 => "A database was not copied",
                1 => "The files were not copied",
                _ => "It didn't get away",
            });
            value["says"] = json!(format!("{} The one before it is still there.", sentence(why)));
            if let Some(step) = value["steps"].get_mut(i) {
                step["note"] = json!(why);
            }
            db.set_setting(FAILED, &value.to_string());
        }
    }
    crate::app::live::stir_all();
}

fn sentence(text: &str) -> String {
    let mut out: String = text.trim().to_string();
    if let Some(first) = out.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    if !out.ends_with('.') {
        out.push('.');
    }
    out
}

fn stored(db: &Db, key: &str) -> Option<Value> {
    serde_json::from_str(&db.setting(key)?).ok()
}

/// The run that goes on now, with how much of it is done and about how long it still takes.
#[must_use]
pub fn read(host: &dyn Host, db: &Db) -> Option<Value> {
    let mut value = stored(db, RUNNING)?;
    let took = crate::host::unix_seconds(host.now()) - value["started"].as_i64()?;
    // a run that was cut off (the power, a kill) never said that it is over
    let pid = value["pid"].as_u64().unwrap_or(0);
    let lives = pid == u64::from(std::process::id()) || host.exists(std::path::Path::new(&format!("/proc/{pid}")));
    if took > SILENT || !lives {
        return None;
    }
    let last = last_took(db);
    let steps = value["steps"].as_array().map_or(1, Vec::len).max(1);
    let done = value["done"].as_u64().unwrap_or(0);
    #[allow(clippy::cast_precision_loss)] // seconds and steps
    let share = match last {
        Some(last) => (took as f64 / last as f64).min(0.96),
        None => done as f64 / steps as f64,
    };
    value["share"] = json!((share * 100.0).round() / 100.0);
    // far past what the last one took, nobody knows how long it still is
    value["left"] = json!(last.filter(|last| took < 2 * last).map(|last| (last - took).max(5) / 5 * 5));
    Some(value)
}

/// How long the last good run took, in seconds.
fn last_took(db: &Db) -> Option<i64> {
    db.conn()
        .query_row("SELECT duration_s FROM backup_runs WHERE status = 'ok' ORDER BY id DESC LIMIT 1", [], |r| r.get(0))
        .ok()
        .filter(|s| *s > 0)
}

/// About when the run that goes on is over: it takes as long as the last one did. `None` where nobody
/// knows, or it takes far longer already.
#[must_use]
pub fn ends(host: &dyn Host, db: &Db) -> Option<i64> {
    let (started, last) = (read(host, db)?["started"].as_i64()?, last_took(db)?);
    (crate::host::unix_seconds(host.now()) - started < last).then_some(started + last)
}

/// The run that goes on, where it goes on for far too long: when it began, and how long the last one took.
/// Nothing ends it, since a copy off the server takes as long as it takes, but moi's own update and the
/// next night's backup wait for it, so somebody has to know.
#[must_use]
pub fn late(host: &dyn Host, db: &Db) -> Option<(i64, Option<i64>)> {
    let started = read(host, db)?["started"].as_i64()?;
    let last = last_took(db);
    let long = last.map_or(FIRST, |last| (4 * last).max(EARLY));
    (crate::host::unix_seconds(host.now()) - started > long).then_some((started, last))
}

/// How the last run that failed ended.
#[must_use]
pub fn failed(db: &Db) -> Option<Value> {
    stored(db, FAILED)
}

/// How many databases the last good run held.
#[must_use]
pub fn databases(db: &Db) -> Option<u64> {
    db.setting(DATABASES)?.parse().ok()
}
