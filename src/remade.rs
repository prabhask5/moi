//! Files a container writes again each time it starts: seen, not named in code (the owner's decision,
//! 2026-12-17). ARCHITECTURE.md § Backup (Written again when a container starts).
//!
//! After each boot the daemon notes, for every container that started in it, the files in `/etc`
//! below a folder it mounts whose change time follows its start by at most [`AFTER`]. A file noted
//! for the same container after two boots or more is "written again when <container> starts": a
//! restore needs none of it, and the audit names it instead of reporting a gap. Until two boots are
//! noted, it is reported as usual.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::Value;

use crate::host::{FileKind, Host, parse_rfc3339, unix_seconds};
use crate::snapshot::{Walk, walk_files};
use crate::state::db::Db;

/// How long after its container's start a file may be written to count.
pub const AFTER: i64 = 600;

/// Boots a file must have been seen written again after.
pub const BOOTS: i64 = 2;

/// The most files looked at below one container's folders.
const MOST: usize = 5000;

fn text<'a>(v: &'a Value, pointer: &str) -> &'a str {
    v.pointer(pointer).and_then(Value::as_str).unwrap_or_default()
}

/// Note what the containers that started in this boot wrote in `/etc` as they started.
pub fn record(host: &dyn Host, containers: &[Value], db: &Db) {
    let Some(boot) = crate::daemon::boot_id(host) else { return };
    let Some(up) = crate::clean::files::uptime(host) else { return };
    let booted = unix_seconds(host.now()) - up;
    for c in containers {
        if c.pointer("/State/Running") != Some(&Value::Bool(true)) {
            continue;
        }
        let Some(started) = parse_rfc3339(text(c, "/State/StartedAt")).map(unix_seconds) else { continue };
        if started < booted {
            continue;
        }
        let service = text(c, "/Config/Labels/com.docker.swarm.service.name");
        let name = if service.is_empty() { crate::deployers::name_of(c) } else { service.to_string() };
        let folders = c["Mounts"].as_array().into_iter().flatten().filter_map(|m| {
            let source = m["Source"].as_str()?;
            (m["Type"] == "bind" && source.starts_with("/etc/")).then(|| source.trim_end_matches('/').to_string())
        });
        for folder in folders {
            let kind = host.symlink_metadata(Path::new(&folder)).map(|m| m.kind);
            let files = match kind {
                Ok(FileKind::Dir) => walk_files(host, Path::new(&folder), &Walk::default()),
                Ok(FileKind::File) => vec![folder.clone().into()],
                _ => continue,
            };
            for file in files.into_iter().take(MOST) {
                let Ok(md) = host.symlink_metadata(&file) else { continue };
                let changed = unix_seconds(md.mtime);
                if md.kind == FileKind::File && changed >= started && changed <= started + AFTER {
                    let _ = db.conn().execute(
                        "INSERT INTO remade_files (path, container, boot_id) VALUES (?1, ?2, ?3)
                         ON CONFLICT(path, boot_id) DO UPDATE SET container = excluded.container",
                        [file.display().to_string(), name.clone(), boot.clone()],
                    );
                }
            }
        }
    }
}

/// The files seen written again by one container after [`BOOTS`] boots or more, with that container.
pub fn known(db: &Db) -> BTreeMap<String, String> {
    let Ok(mut statement) = db.conn().prepare(
        "SELECT path, container FROM remade_files GROUP BY path, container HAVING COUNT(DISTINCT boot_id) >= ?1",
    ) else {
        return BTreeMap::new();
    };
    statement
        .query_map([BOOTS], |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?)))
        .map(|rows| rows.flatten().collect())
        .unwrap_or_default()
}
