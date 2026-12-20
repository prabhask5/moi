//! Settings moi no longer reads (5C of QA pass 5). One table: the configuration warns of each where a
//! file still names it, and `moi doctor --fix` and the daemon's daily job take each out of
//! `moi.toml` themselves, with the secret only it named: moi's own settings, which do nothing. 1.0.0
//! then treats them as unknown keys.

use std::path::Path;

use crate::config::Paths;
use crate::error::Error;
use crate::host::Host;
use crate::talk::{Change, Place};

/// A setting moi no longer reads: its section, its key, and why it does nothing now.
#[derive(Debug)]
pub struct Retired {
    pub section: &'static str,
    pub key: &'static str,
    pub why: &'static str,
}

pub const RETIRED: [Retired; 6] = [
    Retired { section: "clean", key: "weekly", why: "the cleanup runs every day, with the daily job" },
    Retired { section: "clean", key: "schedule", why: "the cleanup runs every day, with the daily job" },
    Retired { section: "monitors.kuma", key: "containers", why: "Server Internal Services covers every container" },
    Retired {
        section: "monitors.kuma",
        key: "docker_host",
        why: "moi makes no docker monitors, which were its only use",
    },
    Retired { section: "routes", key: "dokploy_api_key", why: "moi takes no domain off another tool's apps" },
    Retired {
        section: "checks.resources",
        key: "container_restarts",
        why: "Server Internal Services counts every container's restarts, always",
    },
];

/// Whether `section.key` is a setting moi no longer reads.
#[must_use]
pub fn is_retired(section: &str, key: &str) -> bool {
    RETIRED.iter().any(|r| r.section == section && r.key == key)
}

/// The retired settings of `section`, with why each does nothing.
pub fn of(section: &str) -> impl Iterator<Item = &'static Retired> + use<'_> {
    RETIRED.iter().filter(move |r| r.section == section)
}

/// The value written for `section.key` in `text`, as written (`true`, `"secret:x"`, …).
fn written(text: &str, section: &str, key: &str) -> Option<String> {
    let table: toml::Table = toml::from_str(text).ok()?;
    let mut value = toml::Value::Table(table);
    for part in section.split('.') {
        value = value.get(part)?.clone();
    }
    value.get(key).map(ToString::to_string)
}

/// Take every retired setting out of `moi.toml`, each a change of its own whose undo puts the file
/// back as it was before it, and remove a secret that only it named (kept in the archive, 5N). `by`
/// is what does it (`moi doctor --fix`, the daily job). Returns how many settings it took out.
///
/// # Errors
/// When `moi.toml` cannot be read or written.
pub fn remove(host: &dyn Host, paths: &Paths, by: &str) -> Result<usize, Error> {
    let path: &Path = &paths.config;
    if !host.exists(path) {
        return Ok(0);
    }
    let archive = crate::undo::archive(host, paths);
    let mut removed = 0;
    for retired in &RETIRED {
        let text = host.read_to_string(path).map_err(|e| Error::host(format!("cannot read {}", path.display()), e))?;
        let Some(value) = written(&text, retired.section, retired.key) else { continue };
        let after = crate::init::edit::unset(&text, retired.section, retired.key);
        if after == text {
            continue;
        }
        crate::init::edit::write(host, paths, &text, &after)?;
        let undo = crate::undo::keep_text(host, &archive, path, &text);
        crate::talk::changed(
            host,
            Change::new(
                Place::Server,
                format!("the setting {}.{} in {}", retired.section, retired.key, path.display()),
                format!("{by}: moi no longer reads it ({})", retired.why),
            )
            .before(format!("{} = {value}", retired.key))
            .after("gone")
            .undo(undo),
        );
        removed += 1;
        // the secret it named, when nothing else names it
        if let Some(name) = value.trim_matches('"').strip_prefix("secret:")
            && !crate::secret::referenced(host, paths, name)
        {
            crate::secret::unset(
                host,
                paths,
                name,
                &format!("{by}: only {}.{}, which moi no longer reads, named it", retired.section, retired.key),
            )?;
        }
    }
    Ok(removed)
}
