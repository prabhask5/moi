//! The names the owner gives moi's monitors (ARCHITECTURE.md § Monitors, "The owner's names"): kept
//! in `moi.db` against each monitor's owner key, never in a file the owner edits. A name changed in
//! Uptime Kuma is the owner's choice, not drift: moi asks at a terminal whether to keep it (Enter
//! keeps it) and otherwise notes it once and keeps it. moi tells the two apart by the name it gave the
//! monitor last: a monitor whose name is still that one is renamed when moi's own name for it changes.

use std::collections::BTreeMap;

use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{Change, Place, Question};

use super::Wanted;

/// The owner's names, by owner key.
const OWN: &str = "monitors.names";
/// The name moi gave each monitor last, by owner key: a name in Uptime Kuma that is neither this nor
/// the owner's was changed there by hand.
const GIVEN: &str = "monitors.given";

fn read(db: &Db, key: &str) -> BTreeMap<String, String> {
    db.setting(key).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Change the names under `key`, from what is kept now: the daemon's sync and a `moi monitors
/// rename` at a prompt are two processes, and neither writes over the other's name
/// (`Db::change_setting`).
fn change(db: &Db, key: &str, change: impl FnOnce(&mut BTreeMap<String, String>)) {
    db.change_setting(key, |text| {
        let mut names: BTreeMap<String, String> =
            text.and_then(|text| serde_json::from_str(text).ok()).unwrap_or_default();
        change(&mut names);
        (!names.is_empty()).then(|| serde_json::to_string(&names).unwrap_or_default())
    });
}

/// Keep what a look changed in the names under `key`, and only that: each name that is new or
/// another now, and each that went, on top of what is kept at that moment.
fn write_changes(db: &Db, key: &str, before: &BTreeMap<String, String>, after: &BTreeMap<String, String>) {
    if before == after {
        return;
    }
    change(db, key, |names| {
        names.retain(|owner, _| after.contains_key(owner) || !before.contains_key(owner));
        for (owner, name) in after.iter().filter(|(owner, name)| before.get(*owner) != Some(*name)) {
            names.insert(owner.clone(), name.clone());
        }
    });
}

/// The owner's names, by owner key.
pub fn own(db: &Db) -> BTreeMap<String, String> {
    read(db, OWN)
}

/// Keep `name` as the owner's for the monitor of `owner`, or forget it (`None`: moi's name again).
pub fn set(db: &Db, owner: &str, name: Option<&str>) {
    change(db, OWN, |names| {
        match name {
            Some(name) => names.insert(owner.to_string(), name.to_string()),
            None => names.remove(owner),
        };
    });
}

/// Two names are the same to whoever reads them when only capitals and spaces differ.
pub fn same(a: &str, b: &str) -> bool {
    let plain = |s: &str| s.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
    plain(a) == plain(b)
}

/// The monitor of moi's whose name is `name` already, other than `owner`'s.
pub fn clash<'a>(wanted: &'a Wanted, owner: &str, name: &str) -> Option<&'a super::Desired> {
    wanted.rows.iter().find(|row| row.owner != owner && same(&row.name, name))
}

/// Put the owner's names on what moi wants (moi's own stays as `default`), and take up a name the
/// owner changed in Uptime Kuma. `record`: a look that writes down (a dry run takes it up for itself
/// only, and asks nothing).
pub fn apply(
    host: &dyn Host,
    db: &Db,
    wanted: &mut Wanted,
    chosen: &BTreeMap<&str, &super::KumaMonitor>,
    record: bool,
) {
    let mut own = own(db);
    let mut given = read(db, GIVEN);
    let before = (own.clone(), given.clone());
    for i in 0..wanted.rows.len() {
        let owner = wanted.rows[i].owner.clone();
        let moi_s = wanted.rows[i].name.clone();
        // the monitor that had the owner's name was deleted in Uptime Kuma: the one moi makes in its
        // place is a new monitor, with moi's name (4Q of QA pass 4: a new one took a name from before)
        if record
            && !chosen.contains_key(owner.as_str())
            && given.contains_key(&owner)
            && let Some(name) = own.remove(&owner)
        {
            given.remove(&owner);
            crate::talk::changed(
                host,
                Change::new(
                    Place::Kuma,
                    format!("the name of the monitor of {}", super::what(&owner)),
                    "the monitor you named was deleted in Uptime Kuma: the one moi makes in its place has moi's name",
                )
                .before(format!("\"{name}\", yours"))
                .after(format!("\"{moi_s}\", moi's"))
                .undo(format!("`moi monitors rename \"{moi_s}\" \"{name}\"`")),
            );
        }
        if let Some(name) = own.get(&owner) {
            wanted.rows[i].default = Some(moi_s.clone());
            wanted.rows[i].name.clone_from(name);
        }
        let Some(m) = chosen.get(owner.as_str()) else { continue };
        let name = wanted.rows[i].name.clone();
        if m.name == name {
            given.insert(owner.clone(), name);
            continue;
        }
        // moi's own name changed, or a name moi gave was never written down: moi's to put right
        let by_hand = given.get(&owner).is_some_and(|last| *last != m.name);
        if !by_hand || clash(wanted, &owner, &m.name).is_some() {
            continue;
        }
        if !record {
            wanted.rows[i].default = Some(moi_s);
            wanted.rows[i].name.clone_from(&m.name);
            continue;
        }
        let it = super::what(&owner);
        let keep = if host.at_terminal() {
            let question = Question::yes_no(
                format!("The monitor \"{}\" in Uptime Kuma", m.name),
                format!("Keep \"{}\" as its name?", m.name),
                format!("moi gives it its own name again, \"{moi_s}\", at this sync."),
            )
            .now(format!("you renamed the monitor of {it} in Uptime Kuma: moi named it \"{name}\"."))
            .yes(format!(
                "\"{}\" is its name from now on: moi keeps it, and the daemon never puts \"{moi_s}\" back.",
                m.name
            ))
            .undo(format!("`moi monitors rename \"{}\" --default` gives it moi's name again.", m.name));
            crate::talk::ask_yes_no(host, &question, true) == Some(true)
        } else {
            true
        };
        if !keep {
            continue;
        }
        crate::talk::changed(
            host,
            Change::new(
                Place::Kuma,
                format!("the name of the monitor of {it}"),
                "you renamed it in Uptime Kuma: moi keeps your name",
            )
            .before(format!("\"{name}\""))
            .after(format!("\"{}\", yours", m.name))
            .undo(format!("`moi monitors rename \"{}\" --default`", m.name)),
        );
        own.insert(owner.clone(), m.name.clone());
        given.insert(owner.clone(), m.name.clone());
        wanted.rows[i].default = Some(moi_s);
        wanted.rows[i].name.clone_from(&m.name);
    }
    if record {
        write_changes(db, OWN, &before.0, &own);
        write_changes(db, GIVEN, &before.1, &given);
    }
}

/// Write down the name moi has just given the monitor of `owner`.
pub fn given(db: &Db, owner: &str, name: &str) {
    change(db, GIVEN, |given| {
        given.insert(owner.to_string(), name.to_string());
    });
}

/// Forget the names of the monitor of `owner`, which moi has just deleted: a monitor made for it later
/// is a new one, with moi's name.
pub fn forget(db: &Db, owner: &str) {
    for key in [OWN, GIVEN] {
        if read(db, key).contains_key(owner) {
            change(db, key, |names| {
                names.remove(owner);
            });
        }
    }
}

/// Why the next sync changes a monitor's name, where a command of the owner's asked for it: the
/// reason comes from what made the change, not from the sync's own (5Q of QA pass 5). Taken by the
/// sync that does it.
static BECAUSE: std::sync::Mutex<Vec<(String, String)>> = std::sync::Mutex::new(Vec::new());

/// Say why the monitor of `owner` is renamed by the next sync.
pub fn because(owner: &str, why: &str) {
    if let Ok(mut said) = BECAUSE.lock() {
        said.retain(|(o, _)| o != owner);
        said.push((owner.to_string(), why.to_string()));
    }
}

/// Why the monitor of `owner` is renamed now, when a command said it; taken once.
pub fn take_because(owner: &str) -> Option<String> {
    let mut said = BECAUSE.lock().ok()?;
    let at = said.iter().position(|(o, _)| o == owner)?;
    Some(said.remove(at).1)
}
