//! The system moi is on: the distribution and its family, whether moi is tested on it, and the kind of
//! machine where that changes what moi may do (ARCHITECTURE.md § The system).
//!
//! Everything is read from the machine, never from a setting. Whatever depends on the distribution asks
//! here: the package manager ([`packages`]), what a tool's package is called ([`names`]), and which
//! parts of moi work on this machine ([`parts`]). No other module looks for `apt-get`, `rpm` or
//! `/var/lib/dpkg`.

pub mod made;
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

impl Family {
    /// The one line that upgrades this family's system, as the owner types it on the server: what the
    /// screen shows beside the updates that wait. moi never runs it.
    pub fn upgrade(self) -> &'static str {
        match self {
            Family::Debian => "sudo apt upgrade",
            Family::RedHat => "sudo dnf upgrade",
            Family::Arch => "sudo pacman -Syu",
            Family::Suse => "sudo zypper update",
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

/// A system as an os-release file describes it: enough to tell whether two machines run the same.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Release {
    pub id: String,
    pub name: String,
    pub version: String,
    pub family: Option<Family>,
}

/// What an os-release file says (the old server's, kept in its snapshot).
pub fn release_of(text: &str) -> Release {
    let os = os_release(text);
    let field = |key: &str| os.get(key).cloned().unwrap_or_default();
    let id = field("ID").to_lowercase();
    let by_word =
        |word: &str| LIKE.iter().find(|(like, _)| *like == word || word.starts_with(&format!("{like}-"))).map(|l| l.1);
    let family = TESTED
        .iter()
        .find(|(tested, _, _)| *tested == id)
        .map(|(_, _, family)| *family)
        .or_else(|| by_word(&id))
        .or_else(|| field("ID_LIKE").split_whitespace().find_map(|word| by_word(&word.to_lowercase())));
    let name = match field("PRETTY_NAME") {
        pretty if pretty.is_empty() => format!("{} {}", field("NAME"), field("VERSION_ID")).trim().to_string(),
        pretty => pretty,
    };
    Release { id, name, version: field("VERSION_ID"), family }
}

impl Release {
    /// The part of the version that a rebuild must share for the old package list to fit: the major
    /// version, and for Ubuntu the whole of it (24.04 and 24.10 are two releases). A rolling system
    /// has none.
    pub fn major(&self) -> &str {
        if self.id == "ubuntu" { &self.version } else { self.version.split('.').next().unwrap_or_default() }
    }
}

/// How a rebuilt machine's system differs from the old server's.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Crossing {
    /// Another family: another package manager, other names, other places.
    Family,
    /// The same family, another distribution or another major version of it.
    Version,
}

/// A service whose unit is named differently between systems.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Ssh,
    Cron,
}

impl Service {
    /// Every name the service's unit has on the systems moi knows.
    pub fn units(self) -> &'static [&'static str] {
        match self {
            Service::Ssh => &["ssh.service", "sshd.service"],
            Service::Cron => &["cron.service", "crond.service", "cronie.service"],
        }
    }

    /// The service a unit name belongs to, if it is one of those that differ.
    pub fn of(unit: &str) -> Option<Self> {
        [Service::Ssh, Service::Cron].into_iter().find(|service| service.units().contains(&unit))
    }
}

/// The group whose members may become root: `sudo` on Debian and Ubuntu, `wheel` everywhere else.
pub const ADMIN_GROUPS: [&str; 2] = ["sudo", "wheel"];

/// Whether the `docker` program here is Podman's stand-in (the package `podman-docker` on Red Hat
/// systems: a script that runs `podman`). moi talks to Docker's engine and needs Docker itself.
/// Stop units and keep them from starting (`systemctl disable --now`), then clear what systemd
/// remembers of a failure of each, and of the service a timer starts: a unit moi switched off is
/// left as other tools read fine (Beszel's list of failed units, `systemctl --failed`). Whether the
/// units were switched off; one that was not loaded is fine.
pub fn switch_off(host: &dyn Host, units: &[&str]) -> bool {
    let done = host
        .run(&crate::host::Cmd::new("systemctl").args(["disable", "--now"]).args(units.iter().copied()))
        .is_ok_and(|out| out.success());
    let mut failed: Vec<String> = units.iter().map(|u| (*u).to_string()).collect();
    failed.extend(units.iter().filter_map(|u| u.strip_suffix(".timer")).map(|name| format!("{name}.service")));
    let _ = host.run(&crate::host::Cmd::new("systemctl").arg("reset-failed").args(failed));
    done
}

pub fn docker_is_podman(host: &dyn Host) -> bool {
    PROGRAM_DIRS.iter().map(|dir| Path::new(dir).join("docker")).find(|path| host.exists(path)).is_some_and(|path| {
        host.read_link(&path).is_ok_and(|target| target.to_string_lossy().contains("podman"))
            || host.metadata(&path).is_ok_and(|meta| meta.size < 4096)
                && host.read_to_string(&path).is_ok_and(|text| text.starts_with("#!") && text.contains("podman"))
    })
}

/// What to say where the `docker` that is there is Podman's.
pub const PODMAN_DOCKER: &str = "the `docker` program here is Podman's stand-in (package podman-docker), and moi needs Docker itself: its engine, its socket and its networks. Remove podman-docker, then install Docker";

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

    /// This system as a [`Release`].
    pub fn release(&self) -> Release {
        Release { id: self.id.clone(), name: self.name.clone(), version: self.version.clone(), family: self.family }
    }

    /// Whether rebuilding `old` here crosses into another system. `None`: the same family and major
    /// version, where the old server's repositories, packages and held versions fit.
    pub fn crossing(&self, old: &Release) -> Option<Crossing> {
        let here = self.release();
        if old.id.is_empty() || self.id.is_empty() {
            return None;
        }
        if old.family != here.family {
            Some(Crossing::Family)
        } else if old.id != here.id || old.major() != here.major() {
            Some(Crossing::Version)
        } else {
            None
        }
    }

    /// The unit a service has here: the first of its names that this machine's systemd knows.
    pub fn unit(&self, host: &dyn Host, service: Service) -> Option<&'static str> {
        const DIRS: [&str; 3] = ["/etc/systemd/system", "/usr/lib/systemd/system", "/lib/systemd/system"];
        service.units().iter().copied().find(|unit| DIRS.iter().any(|dir| host.exists(&Path::new(dir).join(unit))))
    }

    /// [`System::unit`], or the name the unit usually has on this kind of system when it is not
    /// installed yet (what a dry run shows before the package is there).
    pub fn unit_or_usual(&self, host: &dyn Host, service: Service) -> &'static str {
        self.unit(host, service).unwrap_or(match (service, self.family) {
            (Service::Ssh, Some(Family::Debian)) => "ssh.service",
            (Service::Ssh, _) => "sshd.service",
            (Service::Cron, Some(Family::Debian | Family::Suse)) => "cron.service",
            (Service::Cron, Some(Family::Arch)) => "cronie.service",
            (Service::Cron, _) => "crond.service",
        })
    }

    /// The group whose members may become root here.
    pub fn admin_group(&self) -> &'static str {
        if self.family == Some(Family::Debian) { "sudo" } else { "wheel" }
    }

    /// The first line of `moi doctor`: `Fedora Linux 45, x86_64. Tested with moi.`
    pub fn headline(&self) -> String {
        let arch = if self.arch.is_empty() { String::new() } else { format!(", {}", self.arch) };
        let tested = if self.support == Support::Tested { " Tested with moi." } else { "" };
        format!("{}{arch}.{tested}", self.name)
    }
}
