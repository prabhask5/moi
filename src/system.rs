//! The system moi is on: the distribution and its family, whether moi is tested on it, and the kind of
//! machine where that changes what moi may do (ARCHITECTURE.md § The system).
//!
//! Everything is read from the machine, never from a setting. Whatever depends on the distribution asks
//! here: the package manager ([`packages`]), what a tool's package is called ([`names`]), and which
//! parts of moi work on this machine ([`parts`]). No other module looks for `apt-get`, `rpm` or
//! `/var/lib/dpkg`.

pub mod names;
pub mod packages;
pub mod parts;

mod apt;
mod dnf;
mod pacman;
mod rpm;
mod zypper;

use std::collections::BTreeMap;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;

use crate::host::{Cmd, FileKind, Host};
use packages::PackageManager;

/// Distributions that share a package manager and its conventions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    Debian,
    #[serde(rename = "rhel")]
    RedHat,
    Arch,
    Suse,
}

impl Family {
    /// The word in a snapshot's `packages/family`. `rhel` is what moi wrote before it knew more than
    /// two families, and a snapshot by an older moi must still restore.
    pub fn word(self) -> &'static str {
        match self {
            Family::Debian => "debian",
            Family::RedHat => "rhel",
            Family::Arch => "arch",
            Family::Suse => "suse",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        [Family::Debian, Family::RedHat, Family::Arch, Family::Suse].into_iter().find(|f| f.word() == word)
    }

    /// The family as people call it.
    pub fn title(self) -> &'static str {
        match self {
            Family::Debian => "Debian",
            Family::RedHat => "Red Hat",
            Family::Arch => "Arch",
            Family::Suse => "SUSE",
        }
    }

    /// The package manager's program.
    pub fn manager(self) -> &'static str {
        match self {
            Family::Debian => "apt",
            Family::RedHat => "dnf",
            Family::Arch => "pacman",
            Family::Suse => "zypper",
        }
    }

    /// How the owner installs, removes and upgrades on this family: what CONTEXT.md tells an assistant.
    pub fn commands(self) -> [&'static str; 3] {
        match self {
            Family::Debian => ["apt-get install <name>", "apt-get remove <name>", "apt-get update && apt-get upgrade"],
            Family::RedHat => ["dnf install <name>", "dnf remove <name>", "dnf upgrade"],
            Family::Arch => ["pacman -S <name>", "pacman -Rs <name>", "pacman -Syu (never `pacman -Sy <name>`)"],
            Family::Suse => ["zypper install <name>", "zypper remove <name>", "zypper update"],
        }
    }
}

/// How far moi's tests reach this system.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Support {
    /// One of the systems moi's tests run on.
    Tested,
    /// Another version of a tested system, or one built on a tested one (`ID_LIKE`): treated the same.
    Derived,
    /// Nothing in `/etc/os-release` that moi knows.
    Unknown,
}

/// The kind of machine, where that changes what moi may do.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase", tag = "kind", content = "what")]
pub enum Kind {
    Ordinary,
    /// Read-only or generated: the system undoes or blocks changes made from outside it, so moi installs
    /// no packages and `moi restore` does not run. The text says what the system is.
    Generated(String),
    /// Proxmox VE: moi works, on the hypervisor itself; a VM is the better place.
    Proxmox,
}

/// The systems moi's tests run on: `ID`, the versions (none: whichever is current), the family.
const TESTED: [(&str, &[&str], Family); 6] = [
    ("debian", &["13"], Family::Debian),
    ("ubuntu", &["24.04", "26.04"], Family::Debian),
    ("fedora", &[], Family::RedHat),
    ("rocky", &["10"], Family::RedHat),
    ("arch", &[], Family::Arch),
    ("opensuse-leap", &[], Family::Suse),
];

/// What an `ID_LIKE` word (or an `ID` moi has no row for) says about the family.
const LIKE: [(&str, Family); 9] = [
    ("debian", Family::Debian),
    ("ubuntu", Family::Debian),
    ("rhel", Family::RedHat),
    ("fedora", Family::RedHat),
    ("centos", Family::RedHat),
    ("arch", Family::Arch),
    ("suse", Family::Suse),
    ("opensuse", Family::Suse),
    ("sles", Family::Suse),
];

/// Where programs are looked for, in order.
const PROGRAM_DIRS: [&str; 7] =
    ["/usr/bin", "/usr/sbin", "/bin", "/sbin", "/usr/local/bin", "/usr/local/sbin", "/snap/bin"];

/// Whether a program is installed. Nothing is run.
pub fn has(host: &dyn Host, program: &str) -> bool {
    PROGRAM_DIRS.iter().any(|dir| host.exists(&Path::new(dir).join(program)))
}

/// What moi knows about the system it is on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct System {
    /// `ID` of `/etc/os-release`; empty when there is none.
    pub id: String,
    /// `ID_LIKE`, as words.
    pub like: Vec<String>,
    /// `PRETTY_NAME`, or `NAME` with `VERSION_ID`; `Linux` when the file says nothing.
    pub name: String,
    /// `VERSION_ID`.
    pub version: String,
    /// The CPU architecture as the kernel names it (`x86_64`); empty when it cannot be read.
    pub arch: String,
    pub family: Option<Family>,
    pub support: Support,
    #[serde(flatten)]
    pub kind: Kind,
    /// systemd runs this machine.
    pub systemd: bool,
}

/// `KEY=value` lines of an os-release file, quotes removed.
pub fn os_release(text: &str) -> BTreeMap<String, String> {
    text.lines()
        .filter_map(|line| line.split_once('='))
        .map(|(key, value)| (key.trim().to_string(), value.trim().trim_matches(['"', '\'']).to_string()))
        .collect()
}

/// Whether `version` is `tested` or a point release of it (`10.3` of `10`).
fn version_is(version: &str, tested: &str) -> bool {
    version.strip_prefix(tested).is_some_and(|rest| rest.is_empty() || rest.starts_with('.'))
}

/// Look at the machine.
pub fn detect(host: &dyn Host) -> System {
    let text = ["/etc/os-release", "/usr/lib/os-release"]
        .iter()
        .find_map(|path| host.read_to_string(Path::new(path)).ok())
        .unwrap_or_default();
    let os = os_release(&text);
    let field = |key: &str| os.get(key).cloned().unwrap_or_default();
    let (id, version) = (field("ID").to_lowercase(), field("VERSION_ID"));
    let like: Vec<String> = field("ID_LIKE").split_whitespace().map(str::to_lowercase).collect();
    let name = match (field("PRETTY_NAME"), field("NAME")) {
        (pretty, _) if !pretty.is_empty() => pretty,
        (_, name) if !name.is_empty() => format!("{name} {version}").trim().to_string(),
        _ => "Linux".to_string(),
    };

    let row = TESTED.iter().find(|(tested, _, _)| *tested == id);
    let by_word =
        |word: &str| LIKE.iter().find(|(like, _)| *like == word || word.starts_with(&format!("{like}-"))).map(|l| l.1);
    let (family, support) = match row {
        Some((_, versions, family)) if versions.is_empty() || versions.iter().any(|v| version_is(&version, v)) => {
            (Some(*family), Support::Tested)
        }
        Some((_, _, family)) => (Some(*family), Support::Derived),
        None => match by_word(&id).or_else(|| like.iter().find_map(|word| by_word(word))) {
            Some(family) => (Some(family), Support::Derived),
            // nothing in os-release: the package manager that is there says the family
            None => (
                [
                    ("apt-get", Family::Debian),
                    ("dnf", Family::RedHat),
                    ("pacman", Family::Arch),
                    ("zypper", Family::Suse),
                ]
                .into_iter()
                .find(|(program, _)| has(host, program))
                .map(|(_, family)| family),
                Support::Unknown,
            ),
        },
    };

    let exists = |path: &str| host.exists(Path::new(path));
    let named = |word: &str| id.contains(word) || name.to_lowercase().contains(word);
    let kind = if exists("/run/ostree-booted") {
        Kind::Generated("an image-based system (OSTree)".to_string())
    } else if exists("/etc/NIXOS") || id == "nixos" {
        Kind::Generated("generated from its own configuration (NixOS)".to_string())
    } else if named("truenas") || exists("/usr/bin/midclt") {
        Kind::Generated("an appliance that replaces its system with every update (TrueNAS)".to_string())
    } else if exists("/etc/unraid-version") {
        Kind::Generated("rebuilt in memory at every boot (Unraid)".to_string())
    } else if exists("/etc/pve") || has(host, "pveversion") {
        Kind::Proxmox
    } else {
        Kind::Ordinary
    };

    let arch = host
        .read_to_string(Path::new("/proc/sys/kernel/arch"))
        .ok()
        .or_else(|| {
            let out = host.run(&Cmd::new("uname").arg("-m").timeout(Duration::from_secs(5))).ok()?;
            out.success().then(|| out.stdout_str().into_owned())
        })
        .unwrap_or_default()
        .trim()
        .to_string();
    // what sd_booted(3) asks
    let systemd = host.metadata(Path::new("/run/systemd/system")).is_ok_and(|m| m.kind == FileKind::Dir);
    System { id, like, name, version, arch, family, support, kind, systemd }
}

impl System {
    /// The package manager, for reading what is installed. `None` where moi knows none.
    pub fn manager(&self) -> Option<Box<dyn PackageManager>> {
        Some(match self.family? {
            Family::Debian => Box::new(apt::Apt),
            Family::RedHat => Box::new(dnf::Dnf),
            Family::Arch => Box::new(pacman::Pacman),
            Family::Suse => Box::new(zypper::Zypper),
        })
    }

    /// The package manager, for installing: only where its program is there and the system keeps what
    /// is installed. The error is the sentence to say instead.
    pub fn installer(&self, host: &dyn Host) -> Result<Box<dyn PackageManager>, String> {
        if let Kind::Generated(what) = &self.kind {
            return Err(format!("{} is {what}: packages are not installed from outside it", self.name));
        }
        let Some(manager) = self.manager() else {
            return Err("moi knows apt, dnf, pacman and zypper, and this system has none of them".to_string());
        };
        if !has(host, manager.program()) {
            return Err(format!("{} is not installed on this system", manager.program()));
        }
        Ok(manager)
    }

    /// One sentence about how far moi's tests reach this system. `None` for a tested one.
    pub fn untested(&self) -> Option<String> {
        match (self.support, self.family) {
            (Support::Tested, _) => None,
            (Support::Derived, Some(family)) => Some(format!(
                "{} is not tested with moi: it is treated as the {} family it belongs to ({}).",
                self.name,
                family.title(),
                family.manager()
            )),
            (_, Some(family)) => Some(format!(
                "moi does not know this system and is not tested with it: it uses the {} it found.",
                family.manager()
            )),
            (_, None) => Some(
                "moi does not know this system and is not tested with it: installed software is not recorded and nothing is installed."
                    .to_string(),
            ),
        }
    }

    /// One sentence about the kind of machine. `None` for an ordinary one.
    pub fn advice(&self) -> Option<String> {
        match &self.kind {
            Kind::Ordinary => None,
            Kind::Generated(what) => Some(format!(
                "{} is {what}: it undoes or blocks changes made from outside, so moi installs no packages here and `moi restore` does not run.",
                self.name
            )),
            Kind::Proxmox => Some(
                "This is a Proxmox VE host: moi works here, but a VM is the better place for it, so that the hypervisor stays as Proxmox ships it."
                    .to_string(),
            ),
        }
    }

    /// The first line of `moi doctor`: `Fedora Linux 45, x86_64. Tested with moi.`
    pub fn headline(&self) -> String {
        let arch = if self.arch.is_empty() { String::new() } else { format!(", {}", self.arch) };
        let tested = if self.support == Support::Tested { " Tested with moi." } else { "" };
        format!("{}{arch}.{tested}", self.name)
    }
}
