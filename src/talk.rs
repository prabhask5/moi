//! How moi talks to the owner: devbox's `talk` (`devbox_core::talk`), which was moi's and moved into
//! devbox-core so that both programs talk alike, re-exported whole. One shape for every question
//! ([`Question`]), one for every step the owner takes outside the server ([`Steps`]), and one record
//! of every change ([`Change`], kept by the [`Record`] of the `Host`, which is a [`Terminal`]).
//!
//! Spec: ARCHITECTURE.md § How moi talks. Whoever reads this text runs their own server and knows what
//! it is for, but not moi's words for its parts; often they are on a phone. So every question says what
//! is there now, what a yes changes and what a no keeps, in the names of the owner's own things, and how
//! to undo it; every change is shown as it happens, before → after and why, again at the end of the run,
//! and later in `moi log`.
//!
//! What is moi's own is where the changes are kept: `moi.db` ([`store`], [`stored`]). Nothing else
//! belongs here (`tests/talk.rs` holds it): a change to how moi talks is a change to devbox's `talk`.

pub use devbox_core::talk::*;

/// Store `changes`, made at `time`, in `moi.db`.
///
/// The changes of the run `by`, taken from `host` for showing and keeping: what devbox's library
/// changed names devbox's commands as typed by itself (`` `devbox down` ``), which under moi are
/// `` `moi devbox down` `` (devbox's own `commands::typed` does this for what it prints, not for the
/// changes it records).
pub fn taken(host: &dyn crate::host::Host, by: &str) -> Vec<Change> {
    let mut changes = host.changes().take_by(by);
    for change in &mut changes {
        if let Some(undo) = &mut change.undo {
            *undo = undo.replace("`devbox ", "`moi devbox ");
        }
    }
    changes
}

/// # Errors
/// When the database cannot be written.
pub fn store(
    db: &crate::state::db::Db,
    time: std::time::SystemTime,
    changes: &[Change],
) -> Result<(), crate::error::Error> {
    let seconds = crate::host::unix_seconds(time);
    for c in changes {
        // every undo is a moi command, or says there is none (ARCHITECTURE.md § How moi talks)
        if cfg!(debug_assertions)
            && let Some(undo) = &c.undo
            && let Err(why) = crate::undo::is_a_moi_command(undo)
        {
            panic!("the change of {} has an undo that is not a moi command: {why}", c.what);
        }
        db.conn()
            .execute(
                "INSERT INTO changes (time, by, place, what, before, after, why, copy, undo)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![seconds, c.by, c.place.key(), c.what, c.before, c.after, c.why, c.copy, c.undo],
            )
            .map_err(|e| crate::error::Error::Db(e.to_string()))?;
    }
    crate::undo::keep(db, seconds, changes)
}

/// The latest `count` changes stored that mention `what` (in what changed, before, after, why, who or
/// the undo; case ignored), newest first; all of them for `None`.
///
/// # Errors
/// When the database cannot be read.
pub fn stored(db: &crate::state::db::Db, what: Option<&str>, count: usize) -> Result<Vec<Kept>, crate::error::Error> {
    let err = |e: rusqlite::Error| crate::error::Error::Db(e.to_string());
    let mut statement = db
        .conn()
        .prepare(
            "SELECT time, by, place, what, before, after, why, copy, undo FROM changes
             WHERE ?2 = '' OR instr(lower(what || ' ' || ifnull(before, '') || ' ' || ifnull(after, '') || ' '
                 || why || ' ' || by || ' ' || ifnull(undo, '')), lower(?2)) > 0
             ORDER BY time DESC, id DESC LIMIT ?1",
        )
        .map_err(err)?;
    let rows = statement
        .query_map(rusqlite::params![i64::try_from(count).unwrap_or(i64::MAX), what.unwrap_or_default()], |r| {
            let seconds: i64 = r.get(0)?;
            let place: String = r.get(2)?;
            Ok(Kept {
                time: crate::host::format_rfc3339(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(seconds).unwrap_or(0)),
                ),
                change: Change {
                    run: String::new(),
                    by: r.get(1)?,
                    place: Place::from_key(&place),
                    what: r.get(3)?,
                    before: r.get(4)?,
                    after: r.get(5)?,
                    why: r.get(6)?,
                    copy: r.get(7)?,
                    undo: r.get(8)?,
                },
            })
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}
