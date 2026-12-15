//! zypper (openSUSE, SLES): the RPM database for what is installed, and libzypp's own files for the
//! rest: `/var/lib/zypp/AutoInstalled` names what came along as a dependency, `/etc/zypp/locks` what
//! is held.

use std::collections::BTreeSet;
use std::path::Path;

use super::packages::{Aliases, Owned, Package, PackageManager, Read, Repositories, answer, field, query};
use super::{Family, rpm};
use crate::host::{Cmd, Host};

#[derive(Debug)]
pub(super) struct Zypper;

fn zypper() -> Cmd {
    Cmd::new("zypper").arg("--non-interactive")
}

impl PackageManager for Zypper {
    fn family(&self) -> Family {
        Family::Suse
    }

    fn program(&self) -> &'static str {
        "zypper"
    }

    fn remove(&self, packages: &[&str]) -> Cmd {
        zypper().arg("remove").args(packages.iter().copied())
    }

    fn install(&self, packages: &[&str]) -> Cmd {
        zypper().arg("install").args(packages.iter().copied())
    }

    fn refresh(&self) -> Option<Cmd> {
        Some(zypper().arg("refresh"))
    }

    fn installed(&self, cx: &Read<'_>) -> Option<Vec<Package>> {
        let all = rpm::packages(cx)?;
        let auto = cx.host.read_to_string(Path::new("/var/lib/zypp/AutoInstalled")).unwrap_or_default();
        let auto: BTreeSet<&str> = auto.lines().map(str::trim).filter(|l| !l.starts_with('#')).collect();
        // the owner's: neither a dependency, as zypper has it, nor installed with the system
        let system = rpm::with_the_system(&all);
        Some(
            all.into_iter()
                .map(|p| Package {
                    chosen: !auto.contains(p.name.as_str()) && !system.contains(&p.name),
                    name: p.name,
                    version: p.version,
                })
                .collect(),
        )
    }

    fn held(&self, host: &dyn Host) -> Vec<String> {
        let locks = host.read_to_string(Path::new("/etc/zypp/locks")).unwrap_or_default();
        let mut out: Vec<String> = locks
            .split("\n\n")
            .map(|stanza| field(stanza, "solvable_name").trim().to_string())
            .filter(|name| !name.is_empty())
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn hold(&self, packages: &[&str]) -> Option<Cmd> {
        Some(zypper().arg("addlock").args(packages.iter().copied()))
    }

    /// Asking zypper may refresh its caches, so a dry run does not ask.
    fn available(&self, host: &dyn Host, names: &BTreeSet<String>, quiet: bool) -> Option<BTreeSet<String>> {
        if quiet || names.is_empty() {
            return None;
        }
        let cmd =
            zypper().args(["--quiet", "search", "--match-exact", "--type", "package"]).args(names.iter().cloned());
        // `S | Name | Summary | Type`: the name is the second cell
        Some(
            query(host, cmd)?
                .lines()
                .filter_map(|line| line.split('|').nth(1))
                .map(str::trim)
                .filter(|name| names.contains(*name))
                .map(str::to_string)
                .collect(),
        )
    }

    fn owned(&self, cx: &Read<'_>, aliases: Aliases, want: &dyn Fn(&str) -> bool) -> Option<Owned> {
        rpm::owned(cx, aliases, want)
    }

    /// The system's own repository files stay; the owner's are added. Their keys are in the RPM
    /// database, not in files: zypper asks about a key it does not know at the next refresh.
    fn repositories(&self) -> Repositories {
        Repositories { replace: &[], add: &["/etc/zypp/repos.d"], same_release: &[] }
    }

    /// A table row `i | repository | name | version | architecture` for each.
    fn unneeded(&self, host: &dyn Host) -> Option<Vec<String>> {
        let ask = Cmd::new("zypper").args(["--non-interactive", "--no-refresh", "--quiet", "packages", "--unneeded"]);
        let out = answer(host, ask).filter(crate::host::CmdOutput::success)?;
        Some(
            out.stdout_str()
                .lines()
                .filter(|l| l.starts_with('i'))
                .filter_map(|l| l.split('|').nth(2))
                .map(|name| name.trim().to_string())
                .filter(|name| !name.is_empty() && name != "Name")
                .collect(),
        )
    }

    fn remove_unneeded(&self, packages: &[String]) -> Option<Cmd> {
        (!packages.is_empty())
            .then(|| Cmd::new("zypper").args(["--non-interactive", "remove"]).args(packages.iter().cloned()))
    }

    /// `--no-refresh`: from the lists zypper has. A table row starting with `v` for each update.
    fn updates_asked(&self, host: &dyn Host) -> Option<usize> {
        let ask = Cmd::new("zypper").args(["--non-interactive", "--no-refresh", "--quiet", "list-updates"]);
        let out = answer(host, ask).filter(crate::host::CmdOutput::success)?;
        Some(out.stdout_str().lines().filter(|l| l.starts_with("v ")).count())
    }

    fn of_the_machine(&self, name: &str) -> bool {
        ["kernel-", "grub2", "shim", "efibootmgr", "ucode-"].iter().any(|prefix| name.starts_with(prefix))
    }
}
