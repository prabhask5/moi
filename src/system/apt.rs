//! apt and dpkg (Debian, Ubuntu and what is built on them). Everything is read from dpkg's status file,
//! its file lists and apt's `extended_states`.

use std::collections::BTreeSet;
use std::path::Path;

use super::Family;
use super::packages::{Algo, Aliases, Conffile, Owned, Package, PackageManager, Read, Repositories, field, query};
use crate::host::{Cmd, Host};

#[derive(Debug)]
pub(super) struct Apt;

const STATUS: &str = "/var/lib/dpkg/status";

/// Kernel, boot loader, microcode, cloud images' own tools.
const OF_THE_MACHINE: [&str; 14] = [
    "linux-image",
    "linux-headers",
    "linux-modules",
    "linux-generic",
    "linux-virtual",
    "linux-firmware",
    "linux-signed",
    "linux-hwe",
    "grub",
    "shim",
    "efibootmgr",
    "intel-microcode",
    "amd64-microcode",
    "cloud-",
];

/// The packages Debian's and Ubuntu's installers put on the machine, as they recorded them (Ubuntu's
/// and the Debian installer's; a cloud image has none).
const INITIAL: &str = "/var/log/installer/initial-status.gz";

/// A package of the system's base install: Essential, or of priority required or important (the set
/// debootstrap installs), or one the installer recorded.
fn of_the_base(stanza: &str, initial: &BTreeSet<String>) -> bool {
    let name = field(stanza, "Package");
    field(stanza, "Essential") == "yes"
        || matches!(field(stanza, "Priority"), "required" | "important")
        || initial.contains(name)
        // the distribution's own sets, which its installer picks (`ubuntu-server`, `ubuntu-standard`,
        // Debian's tasks): Ubuntu's server installer keeps no record of what it installed (4T of QA
        // pass 4: restore listed them as packages the owner chose)
        || (field(stanza, "Section") == "metapackages" && (name.starts_with("ubuntu-") || name.starts_with("task-")))
}

/// The names in the installer's record of what it installed.
fn initial(host: &dyn Host) -> BTreeSet<String> {
    use std::io::Read as _;
    let Ok(bytes) = host.read(Path::new(INITIAL)) else { return BTreeSet::new() };
    let mut text = String::new();
    if flate2::read::GzDecoder::new(bytes.as_slice()).read_to_string(&mut text).is_err() {
        return BTreeSet::new();
    }
    text.split("\n\n").map(|stanza| field(stanza, "Package").to_string()).filter(|n| !n.is_empty()).collect()
}

/// The "want flag status" words of an installed stanza: `install ok installed`, `hold ok installed`.
fn state(stanza: &str) -> Vec<&str> {
    field(stanza, "Status").split_whitespace().collect()
}

impl PackageManager for Apt {
    fn family(&self) -> Family {
        Family::Debian
    }

    fn program(&self) -> &'static str {
        "apt-get"
    }

    fn remove(&self, packages: &[&str]) -> Cmd {
        Cmd::new("apt-get")
            .args(["remove", "-y", "-q"])
            .env("DEBIAN_FRONTEND", "noninteractive")
            .args(packages.iter().copied())
    }

    fn install(&self, packages: &[&str]) -> Cmd {
        Cmd::new("apt-get")
            .args(["install", "-y", "-q"])
            .env("DEBIAN_FRONTEND", "noninteractive")
            .args(packages.iter().copied())
    }

    /// `-s` only says what it would do: a line `Remv name [version]` for each.
    fn unneeded(&self, host: &dyn Host) -> Option<Vec<String>> {
        let out = super::packages::answer(host, Cmd::new("apt-get").args(["-s", "-q", "autoremove"]))
            .filter(crate::host::CmdOutput::success)?;
        Some(
            out.stdout_str()
                .lines()
                .filter_map(|l| l.strip_prefix("Remv "))
                .filter_map(|l| l.split_whitespace().next())
                .map(str::to_string)
                .collect(),
        )
    }

    /// These packages alone: `remove` takes nothing with them, and `autoremove` would take every
    /// package nothing needs, those moi keeps among them.
    fn remove_unneeded(&self, packages: &[String]) -> Option<Cmd> {
        Some(
            Cmd::new("apt-get")
                .args(["remove", "-y", "-q"])
                .env("DEBIAN_FRONTEND", "noninteractive")
                .args(packages.iter().cloned()),
        )
    }

    fn refresh(&self) -> Option<Cmd> {
        Some(Cmd::new("apt-get").args(["update", "-q"]))
    }

    fn installed(&self, cx: &Read<'_>) -> Option<Vec<Package>> {
        let status = cx.host.read_to_string(Path::new(STATUS)).ok()?;
        // (package, architecture) pairs apt installed only as dependencies
        let extended = cx.host.read_to_string(Path::new("/var/lib/apt/extended_states")).unwrap_or_default();
        let auto: BTreeSet<(&str, &str)> = extended
            .split("\n\n")
            .filter(|stanza| field(stanza, "Auto-Installed") == "1")
            .map(|stanza| (field(stanza, "Package"), field(stanza, "Architecture")))
            .collect();
        let initial = initial(cx.host);
        let mut out: Vec<Package> = status
            .split("\n\n")
            .filter(|stanza| !field(stanza, "Package").is_empty() && state(stanza).get(2) == Some(&"installed"))
            .map(|stanza| {
                let name = field(stanza, "Package");
                Package {
                    name: name.to_string(),
                    version: field(stanza, "Version").to_string(),
                    // apt keys them by name and architecture: a package of another architecture is
                    // `name:arch` to apt-mark, one of this architecture its bare name
                    // the owner's: neither a dependency, as apt has it, nor of the system's base install
                    chosen: !of_the_base(stanza, &initial)
                        && match field(stanza, "Architecture") {
                            // one without an architecture of its own is on apt's record under the machine's
                            "all" => !auto.iter().any(|(auto_name, _)| *auto_name == name),
                            arch => !auto.contains(&(name, arch)),
                        },
                }
            })
            .collect();
        out.sort();
        Some(out)
    }

    fn held(&self, host: &dyn Host) -> Vec<String> {
        let status = host.read_to_string(Path::new(STATUS)).unwrap_or_default();
        let mut out: Vec<String> = status
            .split("\n\n")
            .filter(|stanza| state(stanza).first() == Some(&"hold") && state(stanza).get(2) == Some(&"installed"))
            .map(|stanza| field(stanza, "Package").to_string())
            .collect();
        out.sort();
        out
    }

    fn hold(&self, packages: &[&str]) -> Option<Cmd> {
        Some(Cmd::new("apt-mark").arg("hold").args(packages.iter().copied()))
    }

    fn available(&self, host: &dyn Host, _names: &BTreeSet<String>, _quiet: bool) -> Option<BTreeSet<String>> {
        // reads apt's lists, writes nothing
        Some(query(host, Cmd::new("apt-cache").arg("pkgnames"))?.lines().map(str::to_string).collect())
    }

    fn owned(&self, cx: &Read<'_>, aliases: Aliases, want: &dyn Fn(&str) -> bool) -> Option<Owned> {
        let host = cx.host;
        let info = Path::new("/var/lib/dpkg/info");
        let lists: Vec<String> = host.read_dir(info).ok()?.into_iter().filter(|n| n.ends_with(".list")).collect();
        if lists.is_empty() {
            return None;
        }
        let mut owned = Owned::new(aliases);
        for name in lists {
            for line in host.read_to_string(&info.join(name)).unwrap_or_default().lines() {
                owned.add(line, want);
            }
        }
        let status = host.read_to_string(Path::new(STATUS)).unwrap_or_default();
        let mut in_conffiles = false;
        for line in status.lines() {
            if line.starts_with("Conffiles:") {
                in_conffiles = true;
            } else if in_conffiles && line.starts_with(' ') {
                // a third word marks one the package no longer ships (`obsolete`, `remove-on-upgrade`)
                let words: Vec<&str> = line.split_whitespace().collect();
                if let [path, digest] = words.as_slice() {
                    owned.add(path, want);
                    owned.conffiles.push(Conffile {
                        path: (*path).to_string(),
                        digest: (*digest).to_string(),
                        algo: Algo::Md5,
                    });
                }
            } else {
                in_conffiles = false;
            }
        }
        Some(owned)
    }

    fn repositories(&self) -> Repositories {
        Repositories {
            replace: &[
                "/etc/apt/sources.list.d",
                "/etc/apt/keyrings",
                "/etc/apt/trusted.gpg.d",
                "/etc/apt/preferences.d",
            ],
            add: &["/usr/share/keyrings"],
            same_release: &["/etc/apt/sources.list"],
        }
    }

    /// What `update-notifier` counted (Ubuntu, and Debian where it is installed).
    fn updates_counted(&self, host: &dyn Host) -> Option<usize> {
        host.read_to_string(Path::new("/var/lib/update-notifier/updates-available"))
            .ok()?
            .lines()
            .find(|l| l.contains("can be applied immediately") || l.contains("can be installed immediately"))
            .and_then(|l| l.split_whitespace().next()?.parse().ok())
    }

    fn of_the_machine(&self, name: &str) -> bool {
        OF_THE_MACHINE.iter().any(|prefix| name.starts_with(prefix))
    }
}
