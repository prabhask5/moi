//! What holds data goes only once an off-site backup holds it (ARCHITECTURE.md § Cleanup (Data)).
//!
//! Data nobody uses is, by what makes it left over, outside the backup's own paths. So the cleanup
//! asks the next upload to take it along ([`want`]: its directory, or for a container and a virtual
//! machine an export made beside moi's state), the upload records what it sent and when
//! ([`record`]), and from then the item is held while nothing of it changed since ([`holds`]). Only
//! then is it removed, and its undo restores it from that backup.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::{Action, Item};
use crate::backup::under;
use crate::config::Config;
use crate::host::{self, Cmd, FileKind, Host};
use crate::state::StateDir;
use crate::state::db::Db;

/// What the cleanup asked the next upload to take along: an item's id, with where its data is.
const WANTED: &str = "clean.wanted";
/// What the last upload that succeeded sent, and when it started.
const HELD: &str = "offsite.held";
/// The size of the backup's repository after the last upload.
pub const REPOSITORY: &str = "offsite.repository_bytes";

/// The last upload that succeeded.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Held {
    /// When it started: what changed after that, it may not hold.
    pub at: i64,
    pub paths: Vec<String>,
    pub excludes: Vec<String>,
}

/// One thing the next upload takes along.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
struct Wanted {
    path: String,
    bytes: u64,
}

fn wanted(db: &Db) -> BTreeMap<String, Wanted> {
    db.setting(WANTED).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// The last upload that succeeded, if one did.
pub fn last(db: &Db) -> Option<Held> {
    serde_json::from_str(&db.setting(HELD)?).ok()
}

/// An upload succeeded: what it sent (the off-site step of a backup run).
pub fn record(db: &Db, started: i64, paths: &[String], excludes: &[String]) {
    let held = Held { at: started, paths: paths.to_vec(), excludes: excludes.to_vec() };
    db.set_setting(HELD, &serde_json::to_string(&held).unwrap_or_default());
}

/// What the next upload takes along for the cleanup: each wanted path that is there, as long as
/// the repository stays under nine tenths of its ceiling with it. What does not fit stays on the
/// server.
pub fn extras(host: &dyn Host, config: &Config, db: &Db) -> Vec<String> {
    let mut room = room(config, db);
    let mut paths = Vec::new();
    for want in wanted(db).into_values() {
        if host.exists(Path::new(&want.path)) && want.bytes <= room {
            room -= want.bytes;
            paths.push(want.path);
        }
    }
    paths
}

/// How much the repository may still take.
fn room(config: &Config, db: &Db) -> u64 {
    let used = db.setting(REPOSITORY).and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
    (config.backup.offsite.max_repo.bytes() / 10 * 9).saturating_sub(used)
}

/// Where the data of an item is, for the backup: its directory, or the export moi makes of it.
pub fn place(state: &StateDir, item: &Item) -> Option<PathBuf> {
    let export = |kind: &str, name: &str| {
        let safe: String =
            name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '.' { c } else { '_' }).collect();
        state.root().join("held").join(format!("{kind}-{safe}"))
    };
    match &item.action {
        Action::Tree(path) => Some(PathBuf::from(path)),
        Action::Volume(_) => item.data.as_ref().map(PathBuf::from),
        Action::Container(_) => Some(export("container", &item.what)),
        Action::Vm(name) => Some(export("vm", name)),
        _ => None,
    }
}

/// The newest change of anything in a tree.
fn newest(host: &dyn Host, root: &Path) -> i64 {
    let mut newest = 0;
    let mut stack = vec![root.to_path_buf()];
    while let Some(path) = stack.pop() {
        let Ok(meta) = host.symlink_metadata(&path) else { continue };
        newest = newest.max(host::unix_seconds(meta.mtime));
        if meta.kind == FileKind::Dir {
            stack.extend(host.read_dir(&path).unwrap_or_default().into_iter().map(|n| path.join(n)));
        }
    }
    newest
}

/// Whether the last upload holds an item as it is now. `Err` says why not, in words that go after
/// "stays: ".
pub fn holds(host: &dyn Host, config: &Config, state: &StateDir, db: &Db, item: &Item) -> Result<Held, String> {
    if !config.backup.enabled || !config.backup.offsite.enabled {
        return Err("no off-site backup is set up to hold it (`moi init backup`)".to_string());
    }
    let Some(place) = place(state, item) else {
        return Err("moi cannot tell where its data is".to_string());
    };
    let path = place.to_string_lossy().into_owned();
    let not_yet = || {
        if item.bytes() > room(config, db) {
            format!(
                "it does not fit into the backup, which may take {} more (`backup.offsite.max_repo`)",
                crate::audit::human(room(config, db))
            )
        } else {
            "no backup holds it yet: the next one takes it along, and the cleanup after that removes it".to_string()
        }
    };
    let Some(held) = last(db) else { return Err(not_yet()) };
    let sent = held.paths.iter().any(|p| under(&path, p))
        && !held
            .excludes
            .iter()
            .any(|x| if x.contains('*') { crate::snapshot::wildcard(x, &path) } else { under(&path, x) });
    if !sent {
        return Err(not_yet());
    }
    let exported = matches!(item.action, Action::Container(_) | Action::Vm(_));
    if exported {
        // the export is what the backup holds: it must be older than the upload, and the thing must
        // not have run since it was made
        let Ok(meta) = host.symlink_metadata(&place) else { return Err(not_yet()) };
        if item.last_ran.is_some_and(|ran| ran > newest(host, &place)) || meta.kind != FileKind::Dir {
            return Err("it ran after moi's copy of it was made: the next backup takes a new one along".to_string());
        }
    }
    if newest(host, &place) > held.at {
        return Err("something in it changed after the last backup: the next one takes it along".to_string());
    }
    Ok(held)
}

/// Ask the next upload to take an item along. A container and a virtual machine are exported now,
/// beside moi's state, where the disk has twice the room; the export goes when the item does.
///
/// # Errors
/// Why it cannot be taken along; the item stays.
pub fn want(host: &Arc<dyn Host>, state: &StateDir, db: &Db, item: &Item) -> Result<(), String> {
    let Some(place) = place(state, item) else { return Ok(()) };
    let path = place.to_string_lossy().into_owned();
    let export = |cmd: Cmd, file: &Path| -> Result<(), String> {
        let h = host.as_ref();
        let stale =
            h.symlink_metadata(file).is_ok_and(|m| item.last_ran.is_some_and(|ran| ran > host::unix_seconds(m.mtime)));
        if h.exists(file) && !stale {
            return Ok(());
        }
        let free = h.statvfs(state.root()).map(|fs| fs.blocks_available * fs.block_size).unwrap_or(0);
        if free < item.bytes().saturating_mul(2) {
            return Err(format!(
                "the disk of {} has no room for a copy of it to back up ({} free)",
                state.root().display(),
                crate::audit::human(free)
            ));
        }
        h.create_dir_all(&place, 0o700).map_err(|e| format!("cannot create {}: {e}", place.display()))?;
        let shown = cmd.line();
        match h.run(&cmd.timeout(Duration::from_secs(3600))) {
            Ok(out) if out.success() => Ok(()),
            failed => {
                let _ = crate::init::remove_tree(h, &place);
                Err(match failed {
                    Ok(out) => format!("`{shown}` failed: {}", out.stderr_str().trim()),
                    Err(e) => format!("`{shown}` could not run: {e}"),
                })
            }
        }
    };
    match &item.action {
        Action::Container(id) => {
            let described = crate::docker::Docker::new(Arc::clone(host)).container(id).map_err(|e| e.to_string())?;
            let file = place.join("files.tar");
            export(Cmd::new("docker").args(["export", "-o", file.to_string_lossy().as_ref(), id.as_str()]), &file)?;
            let text = serde_json::to_string_pretty(&described).unwrap_or_default();
            host.write(&place.join("container.json"), text.as_bytes(), 0o600)
                .map_err(|e| format!("cannot write {}: {e}", place.display()))?;
        }
        Action::Vm(name) => {
            let file = place.join("instance.tar.gz");
            export(Cmd::new("incus").args(["export", name.as_str(), file.to_string_lossy().as_ref()]), &file)?;
        }
        _ => {}
    }
    let bytes = match &item.action {
        Action::Container(_) | Action::Vm(_) => crate::backup::run::tree_size(host.as_ref(), &place),
        _ => item.bytes(),
    };
    // the daily cleanup and `moi clean` at a prompt are two processes, and an export takes minutes
    db.change_json(WANTED, |all: &mut BTreeMap<String, Wanted>| {
        all.insert(item.id.clone(), Wanted { path, bytes });
    });
    Ok(())
}

/// Forget what is no longer wanted: an item that is gone, in use again or kept. Its export goes.
pub fn settle(host: &dyn Host, state: &StateDir, db: &Db, still: &[&Item]) {
    let stays = |id: &String| still.iter().any(|item| &item.id == id);
    if wanted(db).keys().all(stays) {
        return;
    }
    let exports = state.root().join("held");
    let mut over = Vec::new();
    db.change_json(WANTED, |all: &mut BTreeMap<String, Wanted>| {
        all.retain(|id, want| {
            if !stays(id) {
                over.push(want.path.clone());
            }
            stays(id)
        });
    });
    for path in over.iter().map(Path::new).filter(|path| path.starts_with(&exports)) {
        let _ = crate::init::remove_tree(host, path);
    }
}

/// An item is gone: nothing of it is wanted any more, and its export goes.
pub fn gone(host: &dyn Host, state: &StateDir, db: &Db, item: &Item) {
    if wanted(db).contains_key(&item.id) {
        db.change_json(WANTED, |all: &mut BTreeMap<String, Wanted>| {
            all.remove(&item.id);
        });
    }
    if let Some(place) = place(state, item).filter(|p| p.starts_with(state.root().join("held"))) {
        let _ = crate::init::remove_tree(host, &place);
    }
}

/// The way back of a removal the backup holds: restored from it, and made again where Docker or
/// Incus has to know of it.
pub fn way_back(state: &StateDir, item: &Item) -> Option<crate::undo::Action> {
    use crate::undo::Action as Undo;
    let path = place(state, item)?.to_string_lossy().into_owned();
    let kept = Undo::Kept { ids: vec![item.id.clone()], kept: true };
    Some(match &item.action {
        Action::Tree(_) => Undo::all(vec![Undo::Restored { path }, kept]),
        Action::Volume(name) => Undo::all(vec![Undo::VolumeBack { name: name.clone() }, Undo::Restored { path }, kept]),
        Action::Container(_) => Undo::all(vec![
            Undo::Restored { path: path.clone() },
            Undo::ContainerBack { name: item.what.clone(), export: path },
            kept,
        ]),
        Action::Vm(name) => Undo::all(vec![
            Undo::Restored { path: path.clone() },
            Undo::VmBack { name: name.clone(), export: path },
            kept,
        ]),
        _ => return None,
    })
}
