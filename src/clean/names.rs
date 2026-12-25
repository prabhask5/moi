//! Names of containers in `moi.toml` whose container is gone (ARCHITECTURE.md § Cleanup (Names of
//! containers that are gone)): moi wrote each after a yes or a command, so moi takes it out again.

use std::collections::BTreeMap;
use std::sync::Arc;

use crate::config::{Config, Paths};
use crate::docker::Docker;
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{self, Change, Place};
use crate::undo::{self, Action};

/// Since when each name has no container (the `settings` table): `section.key name` → unix seconds.
const GONE: &str = "clean.names";

/// How long a container is away before its name goes: a stack that is down for some days, or a server
/// that was just rebuilt, keeps its names.
const AWAY: i64 = 14 * 86_400;

/// Look at the names, and take out those whose container has been gone for two weeks. Returns what
/// went. Where Docker does not answer nothing is known, and nothing changes.
pub fn tidy(host: &Arc<dyn Host>, config: &Config, paths: &Paths, db: &Db) -> Vec<String> {
    let Ok(all) = Docker::new(Arc::clone(host)).containers_inspect() else { return Vec::new() };
    let mut there: Vec<String> = Vec::new();
    for c in &all {
        there.push(crate::deployers::name_of(c));
        there.push(crate::updates::key_of(c));
        there.push(crate::docker::service_of(c).to_string());
    }
    let lists = [
        ("network", "connect", &config.network.connect, "put back on the shared network whenever it is made again"),
        ("updates", "watch", &config.updates.watch, "kept up to date by moi"),
    ];
    let now = crate::host::unix_seconds(host.now());
    let before: BTreeMap<String, i64> =
        db.setting(GONE).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let mut since = BTreeMap::new();
    let mut went = Vec::new();
    for (section, key, names, was) in lists {
        for name in names.iter().filter(|name| !there.contains(name)) {
            let id = format!("{section}.{key} {name}");
            let first = before.get(&id).copied().unwrap_or(now);
            if now - first < AWAY {
                since.insert(id, first);
                continue;
            }
            let item = crate::secret::quote(name);
            let written = crate::init::edit::apply(host.as_ref(), paths, |text| {
                crate::init::edit::remove(text, section, key, &item)
            });
            if written.is_err() {
                since.insert(id, first);
                continue;
            }
            talk::changed(
                host.as_ref(),
                Change::new(
                    Place::Server,
                    format!("the container {name} in moi.toml ({section}.{key})"),
                    "no container of that name has been on this server for two weeks",
                )
                .before(was)
                .after("not named any more")
                .undo(undo::command(Action::ConfigAdd {
                    section: section.to_string(),
                    key: key.to_string(),
                    item,
                })),
            );
            went.push(name.clone());
        }
    }
    db.set_setting(GONE, &serde_json::to_string(&since).unwrap_or_default());
    went
}
