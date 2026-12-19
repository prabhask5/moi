//! Directories the system made without a package's file list naming them: a package's install
//! script, a unit's `StateDirectory=`, a tmpfiles.d rule, systemd itself, or a program's own default
//! (5J of QA pass 5). They are the system's, and `moi clean` never offers them.

use std::collections::BTreeSet;
use std::path::Path;

use crate::host::{Cmd, Host};

/// Where units are installed.
const UNIT_DIRS: [&str; 4] =
    ["/etc/systemd/system", "/run/systemd/system", "/usr/lib/systemd/system", "/lib/systemd/system"];

/// Where tmpfiles.d rules are, for a system that cannot say them with `systemd-tmpfiles --cat-config`.
const TMPFILES_DIRS: [&str; 4] = ["/etc/tmpfiles.d", "/run/tmpfiles.d", "/usr/lib/tmpfiles.d", "/lib/tmpfiles.d"];

/// systemd's own: every `DynamicUser=` service keeps its directories in these.
const SYSTEMD_OWN: [&str; 3] = ["/var/lib/private", "/var/cache/private", "/var/log/private"];

/// The directories programs make for themselves where no file list, unit or rule names them: the
/// directory, and the program or package that makes it.
const DEFAULTS: [(&str, &str); 1] = [("/opt/containerd", "containerd")];

/// Unit settings that name a directory, and where a relative one is.
const UNIT_KEYS: [(&str, &str); 6] = [
    ("StateDirectory", "/var/lib"),
    ("CacheDirectory", "/var/cache"),
    ("LogsDirectory", "/var/log"),
    ("RuntimeDirectory", "/run"),
    ("ConfigurationDirectory", "/etc"),
    ("ReadWritePaths", ""),
];

/// What the system makes: read once, asked for each directory.
#[derive(Debug)]
pub struct Made {
    /// Directories named by a unit or a tmpfiles.d rule, with what names each.
    named: Vec<(String, String)>,
    installed: Option<BTreeSet<String>>,
}

impl Made {
    /// Read the units and tmpfiles.d rules. `installed` are the names of the packages installed, or
    /// `None` when they cannot be read here.
    pub fn read(host: &dyn Host, installed: Option<BTreeSet<String>>) -> Self {
        let mut named = Vec::new();
        for dir in UNIT_DIRS {
            let mut units = host.read_dir(Path::new(dir)).unwrap_or_default();
            units.sort();
            for unit in units {
                let Ok(text) = host.read_to_string(&Path::new(dir).join(&unit)) else { continue };
                for line in text.lines() {
                    let Some((key, value)) = line.trim().split_once('=') else { continue };
                    let Some((_, base)) = UNIT_KEYS.iter().find(|(k, _)| *k == key.trim()) else { continue };
                    for word in value.split_whitespace() {
                        let word = word.trim_start_matches(['-', '+']).split(':').next().unwrap_or_default();
                        let path = if word.starts_with('/') {
                            word.to_string()
                        } else if base.is_empty() || word.is_empty() {
                            continue;
                        } else {
                            format!("{base}/{word}")
                        };
                        named.push((path.trim_end_matches('/').to_string(), format!("the unit {unit}")));
                    }
                }
            }
        }
        let rules = host
            .run(&Cmd::new("systemd-tmpfiles").args(["--cat-config"]))
            .ok()
            .filter(|out| out.status == 0)
            .map(|out| out.stdout_str().into_owned())
            .unwrap_or_else(|| {
                TMPFILES_DIRS
                    .iter()
                    .flat_map(|dir| {
                        let mut files = host.read_dir(Path::new(dir)).unwrap_or_default();
                        files.sort();
                        files.into_iter().filter_map(move |f| host.read_to_string(&Path::new(dir).join(f)).ok())
                    })
                    .collect::<Vec<_>>()
                    .join("\n")
            });
        for line in rules.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            if let Some(path) = line.split_whitespace().nth(1).filter(|p| p.starts_with('/')) {
                named.push((path.trim_end_matches('/').to_string(), "a tmpfiles.d rule".to_string()));
            }
        }
        Self { named, installed }
    }

    /// Why `path`, a directory, is the system's though no package's file list names it; `None` when
    /// nothing says it is.
    #[must_use]
    pub fn why(&self, path: &str) -> Option<String> {
        if SYSTEMD_OWN.contains(&path) {
            return Some("the system's: systemd keeps the directories of its DynamicUser= services in it".to_string());
        }
        if let Some((_, by)) =
            self.named.iter().find(|(named, _)| named == path || named.starts_with(&format!("{path}/")))
        {
            return Some(format!("the system's: {by} makes it"));
        }
        let Some(installed) = &self.installed else {
            // CLAUDE.md: a file whose owner is unknown or in doubt counts as the system's
            return Some(
                "the system's: the packages installed cannot be read here, so whose it is cannot be told".to_string(),
            );
        };
        if let Some((_, program)) = DEFAULTS.iter().find(|(dir, _)| *dir == path)
            && installed
                .iter()
                .any(|p| p == program || p.starts_with(&format!("{program}.")) || p.starts_with(&format!("{program}-")))
        {
            return Some(format!("the system's: {program}, installed, makes it for itself"));
        }
        if let Some(name) = path.strip_prefix("/var/lib/").filter(|n| !n.contains('/'))
            && let Some(package) = installed.iter().find(|p| named_after(p, name))
        {
            return Some(format!("the system's: the package {package}, installed, is called like it"));
        }
        None
    }
}

/// Whether the package `package` is called like the directory `name`: the same, or the name followed
/// by a version or a part (`python` and python3, `libuuid` and libuuid1, `cloud` and cloud-init).
fn named_after(package: &str, name: &str) -> bool {
    package == name
        || package
            .strip_prefix(name)
            .and_then(|rest| rest.chars().next())
            .is_some_and(|c| c.is_ascii_digit() || c == '-' || c == '.')
}
