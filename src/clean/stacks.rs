//! Compose projects nobody runs (ARCHITECTURE.md § Cleanup (Compose projects nobody runs)): a
//! directory with a Compose file of which no container is there, running or stopped, that nothing on
//! the server names. `docker compose up` would start it, so it still works, and is asked about once.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use serde_json::Value;

use crate::backup::under;
use crate::config::Config;
use crate::host::{self, FileKind, Host};
use crate::state::db::Db;

/// The group of these items in the cleanup's list.
pub(super) const GROUP: &str = "Compose projects nobody runs";
/// The most that goes into moi's archive for one of them; a larger one goes once a backup holds it.
pub(super) const ARCHIVE_MOST: u64 = 1 << 30;
/// Where the look finds them: where servers keep their apps, never a home, a disk's data or `/etc`.
const ROOTS: [&str; 2] = ["/opt", "/srv"];
/// A Compose file written in this time is somebody's who is still at work on it.
const FRESH: i64 = 86_400;
/// The projects found left over, each with when it was first seen so (the `settings` table).
const SEEN: &str = "clean.stacks";
/// How long a project has to be left over before the backup no longer takes it as one of the
/// user's: one that is down for a while is still in every backup.
const SETTLED: i64 = 7 * 86_400;

/// One Compose project on disk without a container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Project {
    pub dir: String,
    pub file: String,
    /// Why it is in use all the same, where it is.
    pub used: Option<&'static str>,
}

/// Whether the Swarm runs what this Compose file describes (`docker stack deploy`), at any number
/// of replicas: a service is called `<stack>_<its name in the file>`. Its containers name no
/// directory, so nothing else says so. A file that names no service cannot be told, and is in use.
fn deployed(text: &str, services: &BTreeSet<&str>) -> bool {
    let named = crate::snapshot::docker::compose_services(text);
    named.is_empty()
        || services.iter().any(|called| {
            named.iter().any(|name| called.strip_suffix(name.as_str()).is_some_and(|stack| stack.ends_with('_')))
        })
}

/// The Compose projects below [`ROOTS`] of which there is no container.
pub(super) fn without_containers(
    host: &dyn Host,
    config: &Config,
    containers: &[Value],
    services: &[Value],
) -> Vec<Project> {
    let label = |key: &str| -> BTreeSet<String> {
        containers
            .iter()
            .filter_map(|c| c["Config"]["Labels"][key].as_str())
            .flat_map(|value| value.split(','))
            .map(|value| value.trim_end_matches('/').to_string())
            .collect()
    };
    let (dirs, files) =
        (label("com.docker.compose.project.working_dir"), label("com.docker.compose.project.config_files"));
    // a node that is no manager lists no services, and its tasks name theirs
    let services: BTreeSet<&str> = services
        .iter()
        .filter_map(|service| service["Spec"]["Name"].as_str())
        .chain(containers.iter().map(crate::docker::service_of).filter(|name| !name.is_empty()))
        .collect();
    let now = host::unix_seconds(host.now());
    let mut found: BTreeMap<String, Project> = BTreeMap::new();
    for file in crate::snapshot::docker::compose_files(host, config) {
        let Some(dir) = file.parent().map(|d| d.to_string_lossy().into_owned()) else { continue };
        let file = file.to_string_lossy().into_owned();
        if !ROOTS.iter().any(|root| under(&dir, root) && dir != *root) || dirs.contains(&dir) || files.contains(&file) {
            continue;
        }
        let written = host.symlink_metadata(Path::new(&file)).map_or(now, |m| host::unix_seconds(m.mtime));
        let text = host.read_to_string(Path::new(&file)).unwrap_or_default();
        let used = if deployed(&text, &services) {
            Some("a workload's: a Swarm service runs what its Compose file describes, or the file cannot be read")
        } else if now - written < FRESH {
            Some("in use: its Compose file was written in the last day")
        } else {
            None
        };
        let one = found.entry(dir.clone()).or_insert(Project { dir, file, used });
        one.used = one.used.or(used);
    }
    found.into_values().collect()
}

/// What a claim is where it is only a path of the backup above `dir`: that says keep a copy, and
/// not that anything uses each directory below it.
pub(super) fn only_backed_up(config: &Config, dir: &str) -> bool {
    config.backup.paths.iter().map(|p| p.trim_end_matches('/')).any(|path| dir != path && under(dir, path))
}

/// Whether `dir` is a directory, and not a link to one.
pub(super) fn is_dir(host: &dyn Host, dir: &str) -> bool {
    host.symlink_metadata(Path::new(dir)).is_ok_and(|m| m.kind == FileKind::Dir)
}

fn seen(db: &Db) -> BTreeMap<String, i64> {
    db.setting(SEEN).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// What a look found left over is kept with when it was first found so; what is not any more is
/// forgotten.
pub(super) fn remember(db: &Db, now: i64, dirs: &[&str]) {
    let before = seen(db);
    let all: BTreeMap<&str, i64> =
        dirs.iter().map(|dir| (*dir, before.get(*dir).copied().unwrap_or(now).min(now))).collect();
    if all.is_empty() && before.is_empty() {
        return;
    }
    db.set_setting(SEEN, &serde_json::to_string(&all).unwrap_or_default());
}

/// The directories of the projects that have been left over for a week, by the looks so far: the
/// backup and the audit do not take them as stacks of the user's. One that was kept is not among them.
pub fn left(db: &Db, now: i64) -> BTreeSet<String> {
    seen(db).into_iter().filter(|(_, since)| now - since >= SETTLED).map(|(dir, _)| dir).collect()
}
