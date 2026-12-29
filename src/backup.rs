//! Backups: the *identity set* — what a backup covers and why — here; the plan for a run, the local
//! archive and the run itself in the submodules.
//!
//! Spec: ARCHITECTURE.md § Backup (What is backed up).

pub mod archive;
pub mod drill;
pub mod history;
pub mod offsite;
pub mod plan;
pub mod progress;
pub mod run;

use std::collections::BTreeSet;

use serde_json::Value;

use crate::config::{AutoOr, Config};
use crate::snapshot::View;

/// Host paths a container sees but that are the machine's own, never application data.
pub const HOST_SYSTEM_PATHS: [&str; 18] = [
    "/var/run/docker.sock",
    "/run/docker.sock",
    "/etc/localtime",
    "/etc/timezone",
    "/dev",
    "/proc",
    "/sys",
    "/run",
    "/var/run",
    "/tmp",
    "/etc/hostname",
    "/etc/hosts",
    "/etc/resolv.conf",
    "/lib/modules",
    "/usr",
    "/etc/machine-id",
    "/var/log",
    "/etc/ssl",
];

/// Whether `path` is in the backup by the user's own setting: under `backup.paths`, and not left out
/// by `backup.exclude` (a pattern with `*` as the backup reads it). The restore's `data` phase puts
/// exactly that back, so the audit counts it as restored.
#[must_use]
pub fn in_paths(backup: &crate::config::Backup, path: &str) -> bool {
    backup.paths.iter().any(|p| under(path, p))
        && !backup.exclude.iter().any(
            |x| {
                if x.contains('*') { crate::snapshot::wildcard(x, path) } else { under(path, x) }
            },
        )
}

/// True if `path` is `base` or inside it.
pub fn under(path: &str, base: &str) -> bool {
    let base = base.trim_end_matches('/');
    base.is_empty() || path == base || path.strip_prefix(base).is_some_and(|rest| rest.starts_with('/'))
}

/// A database moi can dump.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Database {
    /// Container or swarm service name.
    pub name: String,
    pub engine: &'static str,
    /// Host paths holding its raw data: useless as a file copy while it runs, so dumps replace them.
    pub data_dirs: Vec<String>,
    /// False when `backup.databases` is a list that leaves it out.
    pub dumped: bool,
}

/// How the backup treats a path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Coverage {
    /// In the backup, and why.
    Covered(String),
    /// Declared fungible (with the user's reason, if given): never backed up, never a gap.
    Fungible(String),
    /// Raw data of a database that is dumped instead.
    Dumped(String),
    /// Raw data of a database nothing dumps.
    UndumpedDatabase(String),
    NotCovered,
}

/// What `moi backup` covers on this server.
#[derive(Debug, Clone)]
pub struct Identity {
    pub enabled: bool,
    /// (path, why it is in the set), sorted, without duplicates.
    pub paths: Vec<(String, String)>,
    pub databases: Vec<Database>,
    fungible: Vec<(String, String)>,
    /// The Compose projects nobody runs, which are left over and no stacks of the user's.
    nobodys: BTreeSet<String>,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// Postgres or MySQL/MariaDB, recognised by the environment their images define or by the image's own
/// name (`postgres`, `pgvector`, `supabase/postgres` — but not `postgrest` or `postgres-meta`).
/// `POSTGRES_PASSWORD`, `POSTGRES_USER` and `POSTGRES_DB` alone do not make a database: apps carry
/// them to connect to one (a database's admin page and its pooler, most web apps). Postgres images set `PGDATA`.
pub(crate) fn database_engine(image: &str, env: &Value) -> Option<&'static str> {
    let has = |key: &str| env.as_array().into_iter().flatten().filter_map(|e| e.as_str()).any(|e| e.starts_with(key));
    let lower = image.to_lowercase();
    let name = lower
        .split('@')
        .next()
        .unwrap_or_default()
        .rsplit('/')
        .next()
        .unwrap_or_default()
        .split(':')
        .next()
        .unwrap_or_default();
    if has("PGDATA=")
        || ["postgres", "postgresql", "pgvector", "postgis", "timescaledb", "timescaledb-ha"].contains(&name)
    {
        Some("postgres")
    } else if has("MARIADB_ROOT_PASSWORD") || has("MYSQL_ROOT_PASSWORD") || ["mariadb", "mysql"].contains(&name) {
        Some("mysql")
    } else {
        None
    }
}

/// The script that succeeds once a database that was started for the first time takes connections for
/// good. It asks over TCP: the images set themselves up with a temporary server that listens on its
/// socket only, and is stopped when that is done, with whatever was being loaded into it.
pub(crate) fn ready_script(engine: &str, user: &str) -> String {
    if engine == "postgres" {
        format!("pg_isready -q -h 127.0.0.1 -U {user}")
    } else {
        // MariaDB's images no longer carry the `mysql*` names: whichever client the image has. A ping is
        // answered without a login too.
        "$(command -v mariadb-admin || command -v mysqladmin) ping --silent --protocol=tcp -h 127.0.0.1 -uroot"
            .to_string()
    }
}

/// How long a database may take to set itself up (an image may run all its migrations first).
pub(crate) const DATABASE_STARTUP: u64 = 300;

pub(crate) fn database_dir(destination: &str) -> bool {
    ["/var/lib/postgresql", "/var/lib/mysql", "/var/lib/mariadb"].iter().any(|d| under(destination, d))
}

fn volume_path(name: &str) -> String {
    format!("/var/lib/docker/volumes/{name}/_data")
}

impl Identity {
    pub fn compute(config: &Config, view: &View<'_>) -> Self {
        let backup = &config.backup;
        let fungible: Vec<(String, String)> = config
            .data
            .fungible
            .iter()
            .map(|p| (p.clone(), config.data.fungible_reason.get(p).cloned().unwrap_or_default()))
            .collect();
        // what a deployer writes again on a redeploy, and every app's logs (`deployers::remade`)
        let mut fungible = fungible;
        let items: Vec<Value> = view.containers().into_iter().chain(view.services()).collect();
        // (not what the user left out already: said once, by the user's own setting)
        let excluded = |path: &str| backup.exclude.iter().any(|x| !x.contains('*') && under(path, x));
        for (path, why) in crate::deployers::remade(view.host(), &items) {
            if !fungible.iter().any(|(f, _)| under(&path, f)) && !excluded(&path) {
                fungible.push((path, why));
            }
        }
        let is_fungible = |path: &str| fungible.iter().any(|(f, _)| under(path, f));

        // databases, from containers and swarm services
        let mut databases = Vec::new();
        let wanted = |name: &str| match &backup.databases {
            AutoOr::Auto => true,
            AutoOr::List(names) => names.iter().any(|n| n == name),
        };
        for c in view.containers() {
            if let Some(engine) = database_engine(text(&c["image"]), &c["env"]) {
                let data_dirs = c["mounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|m| database_dir(text(&m["destination"])))
                    .map(|m| match text(&m["type"]) {
                        "volume" if !text(&m["name"]).is_empty() => volume_path(text(&m["name"])),
                        _ => text(&m["source"]).to_string(),
                    })
                    .filter(|p| !p.is_empty())
                    .collect();
                let name = text(&c["name"]).to_string();
                databases.push(Database { dumped: backup.enabled && wanted(&name), name, engine, data_dirs });
            }
        }
        for s in view.services() {
            if let Some(engine) = database_engine(text(&s["image"]), &s["env"]) {
                let data_dirs = s["mounts"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter(|m| database_dir(text(&m["destination"])))
                    .map(|m| {
                        if text(&m["type"]) == "volume" {
                            volume_path(text(&m["source"]))
                        } else {
                            text(&m["source"]).to_string()
                        }
                    })
                    .collect();
                let name = text(&s["name"]).to_string();
                databases.push(Database { dumped: backup.enabled && wanted(&name), name, engine, data_dirs });
            }
        }
        let is_database_dir = |path: &str| databases.iter().any(|d| d.data_dirs.iter().any(|dir| under(path, dir)));

        let mut paths: BTreeSet<(String, String)> = BTreeSet::new();
        let mut nobodys: BTreeSet<String> = BTreeSet::new();
        if backup.enabled {
            let mut add = |path: &str, why: String| {
                if !path.is_empty() && !is_fungible(path) && !is_database_dir(path) {
                    paths.insert((path.to_string(), why));
                }
            };
            for p in &backup.paths {
                add(p, "backup.paths".to_string());
            }
            // a Compose file left by an app moi's own replaced is no stack of the user's: what it
            // holds reaches a backup only when the cleanup asks for it (`clean::held`)
            let db = view.state().open_db(view.host());
            let replaced = db.as_ref().map(crate::clean::replaced::all).unwrap_or_default();
            // … and one that has been left over for a week, which the cleanup asks about, neither
            let now = crate::host::unix_seconds(view.host().now());
            nobodys = db.as_ref().map(|db| crate::clean::stacks::left(db, now)).unwrap_or_default();
            for project in view.compose_projects() {
                let workdir = text(&project["workdir"]);
                let left = project["containers"].as_array().is_none_or(Vec::is_empty)
                    && (nobodys.iter().any(|dir| under(workdir, dir))
                        || replaced.values().any(|one| one.paths.iter().any(|kept| under(workdir, kept))));
                if !left {
                    add(workdir, format!("compose stack {}", text(&project["project"])));
                }
            }
            let volume_wanted = |name: &str| match &backup.volumes {
                AutoOr::Auto => true,
                AutoOr::List(names) => names.iter().any(|n| n == name),
            };
            for (owner, mounts, source_key) in view
                .containers()
                .iter()
                .map(|c| {
                    (crate::apps::called(text(&c["image"]), text(&c["name"])).to_string(), c["mounts"].clone(), "name")
                })
                .chain(
                    view.services()
                        .iter()
                        .map(|s| (format!("service {}", text(&s["name"])), s["mounts"].clone(), "source")),
                )
            {
                for m in mounts.as_array().into_iter().flatten() {
                    let source = text(&m["source"]);
                    match text(&m["type"]) {
                        "bind" if m["ro"] != true && !HOST_SYSTEM_PATHS.iter().any(|p| under(source, p)) => {
                            add(source, format!("data of {owner}"));
                        }
                        "volume" if !text(&m[source_key]).is_empty() && volume_wanted(text(&m[source_key])) => {
                            add(
                                &volume_path(text(&m[source_key])),
                                format!("volume {} of {owner}", text(&m[source_key])),
                            );
                        }
                        _ => {}
                    }
                }
            }
            add("/etc/moi", "moi's own configuration".to_string());
            add(&config.state.dir, "moi's state".to_string());
        }
        // one reason per path is enough to explain it
        let mut unique: Vec<(String, String)> = Vec::new();
        for (path, why) in paths {
            if unique.last().is_none_or(|(last, _)| *last != path) {
                unique.push((path, why));
            }
        }
        Self { enabled: backup.enabled, paths: unique, databases, fungible, nobodys }
    }

    /// Whether the directory of a Compose project is one nobody runs, which the cleanup asks about.
    pub fn left_over(&self, dir: &str) -> bool {
        self.nobodys.iter().any(|left| under(dir, left))
    }

    /// How the backup treats `path`.
    pub fn coverage(&self, path: &str) -> Coverage {
        if let Some((_, reason)) = self.fungible.iter().find(|(f, _)| under(path, f)) {
            return Coverage::Fungible(reason.clone());
        }
        if let Some(db) =
            self.databases.iter().find(|d| d.data_dirs.iter().any(|dir| under(path, dir) || under(dir, path)))
        {
            let own = db.data_dirs.iter().any(|dir| under(path, dir));
            if own {
                return if db.dumped {
                    Coverage::Dumped(db.name.clone())
                } else {
                    Coverage::UndumpedDatabase(db.name.clone())
                };
            }
        }
        match self.paths.iter().find(|(covered, _)| under(path, covered)) {
            Some((_, why)) => Coverage::Covered(why.clone()),
            None => Coverage::NotCovered,
        }
    }

    /// The fungible root a path is under, with its reason.
    pub fn fungible_root(&self, path: &str) -> Option<&(String, String)> {
        self.fungible.iter().find(|(f, _)| under(path, f))
    }

    /// Declared fungible paths with their reasons.
    pub fn fungible(&self) -> &[(String, String)] {
        &self.fungible
    }
}

#[cfg(test)]
mod tests {
    use super::database_engine;
    use serde_json::json;

    #[test]
    fn a_database_by_its_image_not_by_the_settings_an_app_connects_with() {
        let app = json!(["POSTGRES_PASSWORD=x", "POSTGRES_USER=app", "POSTGRES_DB=app"]);
        assert_eq!(database_engine("supabase/studio:2026.11", &app), None);
        assert_eq!(database_engine("ghcr.io/example/bookorbit:latest", &app), None);
        assert_eq!(database_engine("supabase/postgres:15.8", &json!([])), Some("postgres"));
        assert_eq!(database_engine("postgres:16", &app), Some("postgres"));
        assert_eq!(
            database_engine("example/custom-pg:1", &json!(["PGDATA=/var/lib/postgresql/data"])),
            Some("postgres")
        );
        assert_eq!(database_engine("mariadb:11", &json!([])), Some("mysql"));
    }
}
