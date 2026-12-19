//! pacman (Arch Linux and what is built on it). Everything is in `/var/lib/pacman/local`: one directory
//! per installed package, with why it was installed, its files and its configuration files' checksums.

use std::collections::BTreeSet;
use std::path::Path;

use super::Family;
use super::packages::{Algo, Aliases, Conffile, Owned, Package, PackageManager, Read, Repositories, answer, query};
use crate::host::{Cmd, Host};

#[derive(Debug)]
pub(super) struct Pacman;

const LOCAL: &str = "/var/lib/pacman/local";

/// The lines under a `%HEADING%` of a pacman database file, up to the empty line.
fn section<'a>(text: &'a str, heading: &str) -> impl Iterator<Item = &'a str> {
    text.lines().skip_while(move |l| *l != heading).skip(1).take_while(|l| !l.is_empty())
}

impl PackageManager for Pacman {
    fn family(&self) -> Family {
        Family::Arch
    }

    fn program(&self) -> &'static str {
        "pacman"
    }

    /// `-S` and never `-Sy`: new package lists without a full upgrade leave a half-upgraded system that
    /// may not boot.
    fn remove(&self, packages: &[&str]) -> Cmd {
        Cmd::new("pacman").args(["-R", "--noconfirm"]).args(packages.iter().copied())
    }

    fn install(&self, packages: &[&str]) -> Cmd {
        Cmd::new("pacman").args(["-S", "--noconfirm", "--needed"]).args(packages.iter().copied())
    }

    fn when_install_fails(&self) -> Option<&'static str> {
        Some(
            "pacman's package lists may be missing or too old to install from. moi never upgrades a system: upgrade it yourself (`pacman -Syu`), then run this again",
        )
    }

    fn installed(&self, cx: &Read<'_>) -> Option<Vec<Package>> {
        let host = cx.host;
        let mut out = Vec::new();
        for dir in host.read_dir(Path::new(LOCAL)).ok()? {
            let Ok(desc) = host.read_to_string(&Path::new(LOCAL).join(&dir).join("desc")) else { continue };
            let one = |heading: &str| section(&desc, heading).next().unwrap_or_default().to_string();
            let name = one("%NAME%");
            if !name.is_empty() {
                // %REASON% is there only for a dependency (1)
                out.push(Package { name, version: one("%VERSION%"), chosen: one("%REASON%") != "1" });
            }
        }
        out.sort();
        Some(out)
    }

    /// `IgnorePkg` of `/etc/pacman.conf`.
    fn held(&self, host: &dyn Host) -> Vec<String> {
        let conf = host.read_to_string(Path::new("/etc/pacman.conf")).unwrap_or_default();
        let mut out: Vec<String> = conf
            .lines()
            .filter_map(|line| line.trim().strip_prefix("IgnorePkg"))
            .filter_map(|rest| rest.trim_start().strip_prefix('='))
            .flat_map(str::split_whitespace)
            .map(str::to_string)
            .collect();
        out.sort();
        out.dedup();
        out
    }

    fn hold(&self, _packages: &[&str]) -> Option<Cmd> {
        None
    }

    /// The names in the lists pacman has. What is not in them (a package from the AUR, or from a
    /// repository whose list was never fetched) is listed for the owner, not installed.
    fn available(&self, host: &dyn Host, _names: &BTreeSet<String>, _quiet: bool) -> Option<BTreeSet<String>> {
        Some(query(host, Cmd::new("pacman").arg("-Slq"))?.lines().map(str::to_string).collect())
    }

    fn owned(&self, cx: &Read<'_>, aliases: Aliases, want: &dyn Fn(&str) -> bool) -> Option<Owned> {
        let host = cx.host;
        let dirs = host.read_dir(Path::new(LOCAL)).ok()?;
        let mut owned = Owned::new(aliases);
        let mut any = false;
        for dir in dirs {
            let Ok(files) = host.read_to_string(&Path::new(LOCAL).join(&dir).join("files")) else { continue };
            any = true;
            for line in section(&files, "%FILES%") {
                owned.add(&format!("/{line}"), want);
            }
            for line in section(&files, "%BACKUP%") {
                // a file the package made at install time has `(null)` there: nothing to compare with
                if let Some((path, digest)) = line.split_once('\t').filter(|(_, digest)| *digest != "(null)") {
                    owned.conffiles.push(Conffile {
                        path: format!("/{path}"),
                        digest: digest.to_string(),
                        algo: Algo::Md5,
                    });
                }
            }
        }
        any.then_some(owned)
    }

    /// `pacman.conf` names the repositories. The mirror list and the keyring (`/etc/pacman.d`) are this
    /// machine's own: the keyring holds a key made here.
    fn repositories(&self) -> Repositories {
        Repositories { replace: &["/etc/pacman.conf"], add: &[], same_release: &[] }
    }

    /// `-Qdtq`: installed as a dependency and required by nothing. Exit code 1 says "none".
    fn unneeded(&self, host: &dyn Host) -> Option<Vec<String>> {
        let out = answer(host, Cmd::new("pacman").arg("-Qdtq"))?;
        match out.status {
            0 => Some(out.stdout_str().lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()),
            1 if out.stderr.is_empty() => Some(Vec::new()),
            _ => None,
        }
    }

    /// These packages alone: without `-s`, which would take the ones they alone needed, those moi keeps
    /// among them; what they leave unneeded is offered at the next look.
    fn remove_unneeded(&self, packages: &[String]) -> Option<Cmd> {
        (!packages.is_empty()).then(|| Cmd::new("pacman").args(["-Rn", "--noconfirm"]).args(packages.iter().cloned()))
    }

    /// `-Qu` compares with the lists as they are (never `-Sy`): a line `name old -> new` for each, and
    /// exit code 1 both for "none" and, with a warning, for lists that were never fetched.
    fn updates_asked(&self, host: &dyn Host) -> Option<usize> {
        let out = answer(host, Cmd::new("pacman").arg("-Qu"))?;
        match out.status {
            // a package the owner holds back (`IgnorePkg`) is not waiting
            0 => Some(out.stdout_str().lines().filter(|l| l.contains(" -> ") && !l.ends_with("[ignored]")).count()),
            1 if out.stderr.is_empty() => Some(0),
            _ => None,
        }
    }

    fn of_the_machine(&self, name: &str) -> bool {
        name == "linux"
            || ["linux-lts", "linux-zen", "linux-hardened", "linux-firmware", "linux-headers", "grub", "efibootmgr"]
                .iter()
                .any(|prefix| name.starts_with(prefix))
            || name.ends_with("-ucode")
    }
}
