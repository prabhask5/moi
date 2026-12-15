//! How long a monitor's target has been gone (ARCHITECTURE.md § Monitors, "What is gone").
//!
//! A container that no longer exists has its monitor paused at the first look that finds it missing
//! (once the machine has been up ten minutes: Docker lists too little right after a boot) and deleted
//! after seven days. Paused at once, because a monitor of a container the owner removed or stopped
//! for good goes down and alerts within two minutes (P of QA pass 3). Both are counted in time moi *saw* the target missing, not in time on the clock: each look adds
//! what passed since the look before, and never more than one look's worth. A server that was off for
//! two weeks, a clock that jumps and a Docker that lists nothing right after a boot therefore cannot
//! add up to a deletion.

use std::collections::BTreeMap;

use crate::error::Error;
use crate::state::db::Db;

/// Seen missing for this long since the boot, or the machine up this long: the monitor is paused.
pub const PAUSE_AFTER: i64 = 600;
/// Seen missing for this long in all (and for [`PAUSE_AFTER`] since the boot): it is deleted.
pub const DELETE_AFTER: i64 = 7 * 86_400;

/// What `moi.db` holds about a target that is gone.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Absence {
    /// Seconds it was seen missing, over every boot.
    pub total: i64,
    /// Seconds it was seen missing since this boot.
    pub this_boot: i64,
    /// A look found it missing (it has a row).
    pub seen: bool,
    /// The machine has been up long enough that Docker's list is whole.
    pub settled: bool,
}

impl Absence {
    pub fn pause(self) -> bool {
        self.seen && (self.settled || self.this_boot >= PAUSE_AFTER)
    }

    pub fn delete(self) -> bool {
        self.total >= DELETE_AFTER && self.seen && self.this_boot >= PAUSE_AFTER
    }
}

fn err(e: rusqlite::Error) -> Error {
    Error::Db(e.to_string())
}

/// What is written down, by owner key, as of the last look in this boot. A row of another boot counts
/// nothing since the boot.
pub fn read(db: &Db, boot: &str) -> Result<BTreeMap<String, Absence>, Error> {
    let mut stmt = db.conn().prepare("SELECT owner, total, boot, boot_total FROM monitor_absences").map_err(err)?;
    let rows = stmt
        .query_map([], |r| {
            let seen_in: String = r.get(2)?;
            let this_boot = if seen_in == boot { r.get(3)? } else { 0 };
            Ok((r.get::<_, String>(0)?, Absence { total: r.get(1)?, this_boot, seen: true, settled: false }))
        })
        .map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

/// Whether a missing owner is judged at all, or is back: asked of each owner key.
pub type Judge<'a> = &'a dyn Fn(&str) -> bool;

/// One look: `missing` are gone now, `judged` says which owner keys this look could judge at all (what
/// it could not judge keeps its row untouched), `back` which are there again: only their rows go. A row
/// whose monitor this look did not see at all stays as it is: a read of Kuma's database that is behind
/// Kuma must not start a gone target's days again. `credit` is the most one look may add: the time
/// between two looks.
pub fn observe(
    db: &Db,
    now: i64,
    boot: &str,
    missing: &[String],
    (judged, back): (Judge<'_>, Judge<'_>),
    credit: i64,
) -> Result<BTreeMap<String, Absence>, Error> {
    let tx = db.conn().unchecked_transaction().map_err(err)?;
    let known: Vec<(String, i64, i64, String, i64)> = {
        let mut stmt = tx.prepare("SELECT owner, seen, total, boot, boot_total FROM monitor_absences").map_err(err)?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))).map_err(err)?;
        rows.collect::<Result<_, _>>().map_err(err)?
    };
    for (owner, ..) in known.iter().filter(|(owner, ..)| judged(owner) && back(owner) && !missing.contains(owner)) {
        tx.execute("DELETE FROM monitor_absences WHERE owner = ?1", [owner]).map_err(err)?;
    }
    for owner in missing.iter().filter(|owner| judged(owner)) {
        let (total, this_boot) = match known.iter().find(|(o, ..)| o == owner) {
            // the first look of a boot starts its ten minutes, and adds nothing for the time between
            // the boots: nobody saw what was there while the server was off
            Some((_, _, total, seen_in, _)) if seen_in != boot => (*total, 0),
            Some((_, seen, total, _, boot_total)) => {
                let passed = (now - seen).clamp(0, credit);
                (total.saturating_add(passed), boot_total.saturating_add(passed))
            }
            None => (0, 0),
        };
        tx.execute(
            "INSERT INTO monitor_absences (owner, seen, total, boot, boot_total) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(owner) DO UPDATE SET seen = excluded.seen, total = excluded.total, boot = excluded.boot, boot_total = excluded.boot_total",
            (owner, now, total, boot, this_boot),
        )
        .map_err(err)?;
    }
    tx.commit().map_err(err)?;
    read(db, boot)
}

/// Forget a target: its monitor is deleted, or it is back.
pub fn forget(db: &Db, owner: &str) {
    let _ = db.conn().execute("DELETE FROM monitor_absences WHERE owner = ?1", [owner]);
}

/// A target that is gone for good (moi removed it, or the owner said so): written down as gone for
/// seven days, so the next look deletes its monitor whatever happens in between.
pub fn for_good(db: &Db, owner: &str, now: i64, boot: &str) -> Result<(), Error> {
    db.conn()
        .execute(
            "INSERT INTO monitor_absences (owner, seen, total, boot, boot_total) VALUES (?1, ?2, ?3, ?4, ?5)
             ON CONFLICT(owner) DO UPDATE SET seen = excluded.seen, total = excluded.total, boot = excluded.boot, boot_total = excluded.boot_total",
            (owner, now, DELETE_AFTER, boot, PAUSE_AFTER),
        )
        .map(|_| ())
        .map_err(err)
}
