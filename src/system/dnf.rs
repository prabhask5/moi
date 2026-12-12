//! dnf (Fedora, RHEL, Rocky and what is built on them): the RPM database for what is installed, dnf's
//! own records for why. dnf 5 keeps the reasons in `packages.toml`, dnf 4 in `history.sqlite`; both
//! are read as files, because dnf writes caches and logs even when it is only asked something.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use super::packages::{Aliases, Owned, Package, PackageManager, Read, Repositories, answer, query, with_sqlite};
use super::{Family, rpm};
use crate::host::{Cmd, Host};

#[derive(Debug)]
pub(super) struct Dnf;

const DNF5_REASONS: &str = "/usr/lib/sysimage/libdnf5/packages.toml";
const DNF4_HISTORY: &str = "/var/lib/dnf/history.sqlite";

/// Package names that came along as dependencies, as dnf has them on record. A package dnf has no
/// record of was installed around it (with `rpm`, by the installer), and dnf itself counts it as chosen.
fn dependencies(cx: &Read<'_>) -> BTreeSet<String> {
    if let Ok(text) = cx.host.read_to_string(Path::new(DNF5_REASONS)) {
        let parsed: toml::Table = text.parse().unwrap_or_default();
        return parsed
            .get("packages")
            .and_then(toml::Value::as_table)
            .into_iter()
            .flatten()
            .filter(|(_, entry)| {
                matches!(entry.get("reason").and_then(toml::Value::as_str), Some("Dependency" | "Weak Dependency"))
            })
            // the key is name.arch
            .map(|(key, _)| key.rsplit_once('.').map_or(key.as_str(), |(name, _)| name).to_string())
            .collect();
    }
    // dnf 4: the reason of a package's latest transaction; 1 is a dependency, 4 a weak one
    let latest: Option<BTreeMap<String, i64>> = with_sqlite(cx, Path::new(DNF4_HISTORY), |conn| {
        let mut statement = conn
            .prepare("SELECT r.name, ti.reason FROM trans_item ti JOIN rpm r ON r.item_id = ti.item_id ORDER BY ti.trans_id, ti.id")
            .ok()?;
        let rows = statement.query_map([], |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?))).ok()?;
        Some(rows.flatten().collect())
    });
    latest.unwrap_or_default().into_iter().filter(|(_, reason)| matches!(reason, 1 | 4)).map(|(name, _)| name).collect()
}

impl PackageManager for Dnf {
    fn family(&self) -> Family {
        Family::RedHat
    }

    fn program(&self) -> &'static str {
        "dnf"
    }

    fn install(&self, packages: &[&str]) -> Cmd {
        Cmd::new("dnf").args(["install", "-y", "-q"]).args(packages.iter().copied())
    }

    fn installed(&self, cx: &Read<'_>) -> Option<Vec<Package>> {
        let all = rpm::packages(cx)?;
        let dependencies = dependencies(cx);
        Some(
            all.into_iter()
                .map(|p| Package { chosen: !dependencies.contains(&p.name), name: p.name, version: p.version })
                .collect(),
        )
    }

    /// The versionlock plugin's list: `versionlock.toml` (dnf 5), `plugins/versionlock.list` (dnf 4).
    fn held(&self, host: &dyn Host) -> Vec<String> {
        let mut out = BTreeSet::new();
        if let Ok(text) = host.read_to_string(Path::new("/etc/dnf/versionlock.toml")) {
            let parsed: toml::Table = text.parse().unwrap_or_default();
            for entry in parsed.get("packages").and_then(toml::Value::as_array).into_iter().flatten() {
                out.extend(entry.get("name").and_then(toml::Value::as_str).map(str::to_string));
            }
        }
        let list = host.read_to_string(Path::new("/etc/dnf/plugins/versionlock.list")).unwrap_or_default();
        for line in list.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#')) {
            // `[!][epoch:]name-version-release.arch`: the name is what is left of the last two dashes
            let spec = line.trim_start_matches('!');
            let spec = spec
                .split_once(':')
                .filter(|(epoch, _)| epoch.bytes().all(|b| b.is_ascii_digit()))
                .map_or(spec, |s| s.1);
            let mut parts = spec.rsplitn(3, '-');
            if let (Some(_), Some(_), Some(name)) = (parts.next(), parts.next(), parts.next()) {
                out.insert(name.to_string());
            }
        }
        out.into_iter().collect()
    }

    fn hold(&self, packages: &[&str]) -> Option<Cmd> {
        Some(Cmd::new("dnf").args(["versionlock", "add"]).args(packages.iter().copied()))
    }

    /// Asking dnf fetches the repositories' lists into its cache, so a dry run does not ask.
    fn available(&self, host: &dyn Host, names: &BTreeSet<String>, quiet: bool) -> Option<BTreeSet<String>> {
        if quiet || names.is_empty() {
            return None;
        }
        let cmd = Cmd::new("dnf").args(["-q", "repoquery", "--qf", "%{name}\\n"]).args(names.iter().cloned());
        Some(query(host, cmd)?.lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect())
    }

    fn owned(&self, cx: &Read<'_>, aliases: Aliases, want: &dyn Fn(&str) -> bool) -> Option<Owned> {
        rpm::owned(cx, aliases, want)
    }

    /// The system's own repository files stay; the owner's are added, with their keys.
    fn repositories(&self) -> Repositories {
        Repositories { replace: &[], add: &["/etc/yum.repos.d", "/etc/pki/rpm-gpg"], same_release: &[] }
    }

    /// `-C`: from what dnf has, never fetching. One name on each line (dnf 4 ends a line by itself, so
    /// the lines in between are empty there).
    fn unneeded(&self, host: &dyn Host) -> Option<Vec<String>> {
        let ask = Cmd::new("dnf").args(["-C", "-q", "repoquery", "--unneeded", "--qf", "%{name}\n"]);
        let out = answer(host, ask).filter(crate::host::CmdOutput::success)?;
        let mut names: Vec<String> =
            out.stdout_str().lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect();
        names.sort();
        names.dedup();
        Some(names)
    }

    fn remove_unneeded(&self, _packages: &[String]) -> Option<Cmd> {
        Some(Cmd::new("dnf").args(["-y", "autoremove"]))
    }

    /// `-C`: from the lists dnf has, never fetching. It ends with 100 when there are updates and prints
    /// one line `name.arch  version  repository` for each, then the packages that replace others.
    fn updates_asked(&self, host: &dyn Host) -> Option<usize> {
        let out = answer(host, Cmd::new("dnf").args(["-C", "-q", "check-update"]))?;
        match out.status {
            0 => Some(0),
            100 => Some(
                out.stdout_str()
                    .lines()
                    .take_while(|l| !l.starts_with("Obsoleting"))
                    .filter(|l| {
                        let mut words = l.split_whitespace();
                        words.next().is_some_and(|name| name.contains('.')) && words.count() == 2
                    })
                    .count(),
            ),
            _ => None,
        }
    }

    fn of_the_machine(&self, name: &str) -> bool {
        ["kernel", "grub2", "shim", "efibootmgr", "microcode_ctl", "linux-firmware", "cloud-"]
            .iter()
            .any(|prefix| name.starts_with(prefix))
    }
}
