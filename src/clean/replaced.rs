//! What moi's own replaced (ARCHITECTURE.md § Cleanup (What moi replaced)): each container of an
//! app of the user's that went when moi installed its own ([`crate::fit::retire`]), with where its
//! data was. The cleanup says of such a directory or volume what it was, and the backup does not
//! take it as the user's: it reaches a backup only when the cleanup asks for it ([`super::held`]).

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::backup::{HOST_SYSTEM_PATHS, under};
use crate::state::db::Db;

/// The containers moi took the job of, by name (the `settings` table).
pub const REPLACED: &str = "clean.replaced";

/// One container that went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Replaced {
    /// The app it was, as the question named it: `Beszel's hub`.
    pub app: String,
    /// When it went.
    pub at: i64,
    /// The directories that held its data: what it mounted from the server, and the directory of
    /// its Compose project where nothing of the project is left.
    pub paths: Vec<String>,
    /// The volumes it mounted, by name.
    pub volumes: Vec<String>,
}

/// Everything recorded, by the container's name.
pub fn all(db: &Db) -> BTreeMap<String, Replaced> {
    db.setting(REPLACED).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// What a container mounts, read while it is still there: the directories of the server (never
/// one of the system's own, such as Docker's socket) and the volumes.
pub fn data_of(container: &Value) -> (Vec<String>, Vec<String>) {
    let (mut paths, mut volumes) = (Vec::new(), Vec::new());
    for mount in container["Mounts"].as_array().into_iter().flatten() {
        let source = mount["Source"].as_str().unwrap_or_default();
        match mount["Type"].as_str().unwrap_or_default() {
            "bind"
                if source.starts_with('/')
                    && source.len() > 1
                    && !HOST_SYSTEM_PATHS.iter().any(|system| under(source, system)) =>
            {
                paths.push(source.to_string());
            }
            "volume" => volumes.extend(mount["Name"].as_str().filter(|n| !n.is_empty()).map(str::to_string)),
            _ => {}
        }
    }
    (paths, volumes)
}

/// A container went because moi's own replaced its app.
pub fn record(db: &Db, container: &str, replaced: Replaced) {
    db.change_json(REPLACED, |all: &mut BTreeMap<String, Replaced>| {
        all.insert(container.to_string(), replaced);
    });
}

/// Drop what is in use again or gone: a path and a volume stay only while `path` and `volume` say
/// so, and a container of which nothing is left is forgotten.
pub fn settle(db: &Db, path: &dyn Fn(&str) -> bool, volume: &dyn Fn(&str) -> bool) {
    let stays = |one: &Replaced| one.paths.iter().all(|p| path(p)) && one.volumes.iter().all(|v| volume(v));
    if all(db).values().all(|one| stays(one) && !(one.paths.is_empty() && one.volumes.is_empty())) {
        return;
    }
    db.change_json(REPLACED, |all: &mut BTreeMap<String, Replaced>| {
        for one in all.values_mut() {
            one.paths.retain(|p| path(p));
            one.volumes.retain(|v| volume(v));
        }
        all.retain(|_, one| !(one.paths.is_empty() && one.volumes.is_empty()));
    });
}

/// What a directory was, where it is, holds or is inside what a replaced container kept its data
/// in: the words for the cleanup's line, without the date.
pub fn of_path<'a>(all: &'a BTreeMap<String, Replaced>, path: &str) -> Option<(&'a str, &'a Replaced)> {
    all.iter()
        .find(|(_, one)| one.paths.iter().any(|kept| under(path, kept) || under(kept, path)))
        .map(|(name, one)| (name.as_str(), one))
}

/// What a volume was.
pub fn of_volume<'a>(all: &'a BTreeMap<String, Replaced>, volume: &str) -> Option<(&'a str, &'a Replaced)> {
    all.iter().find(|(_, one)| one.volumes.iter().any(|v| v == volume)).map(|(name, one)| (name.as_str(), one))
}
