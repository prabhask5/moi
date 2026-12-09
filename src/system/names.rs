//! What the programs moi needs are called on each system: one table (ARCHITECTURE.md § The system,
//! Package names). The names were read off the real repositories, and the test that runs in
//! containers of every tested system installs each of them.

use serde::Serialize;

use super::{Family, System};

/// A program moi runs, or installs for the owner.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Tool {
    Restic,
    Smartctl,
    Iptables,
    Git,
    Curl,
    Pipx,
    Mdadm,
    Zfs,
    Incus,
    Docker,
}

impl Tool {
    pub const ALL: [Tool; 10] = [
        Tool::Restic,
        Tool::Smartctl,
        Tool::Iptables,
        Tool::Git,
        Tool::Curl,
        Tool::Pipx,
        Tool::Mdadm,
        Tool::Zfs,
        Tool::Incus,
        Tool::Docker,
    ];

    /// The program whose presence says the tool is installed.
    pub fn program(self) -> &'static str {
        match self {
            Tool::Restic => "restic",
            Tool::Smartctl => "smartctl",
            Tool::Iptables => "iptables",
            Tool::Git => "git",
            Tool::Curl => "curl",
            Tool::Pipx => "pipx",
            Tool::Mdadm => "mdadm",
            Tool::Zfs => "zpool",
            Tool::Incus => "incus",
            Tool::Docker => "docker",
        }
    }

    /// The word in `moi doctor --json`.
    pub fn key(self) -> &'static str {
        match self {
            Tool::Zfs => "zfs",
            tool => tool.program(),
        }
    }
}

/// A cell of the table: the packages, and what must be installed first for the repositories to have
/// them.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Cell {
    pub packages: &'static [&'static str],
    pub first: &'static [&'static str],
}

const fn just(packages: &'static [&'static str]) -> Option<Cell> {
    Some(Cell { packages, first: &[] })
}

/// From EPEL (Extra Packages for Enterprise Linux), which `epel-release` adds.
const fn epel(packages: &'static [&'static str]) -> Option<Cell> {
    Some(Cell { packages, first: &["epel-release"] })
}

/// The systems whose names differ.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Column {
    Debian,
    Ubuntu,
    Fedora,
    /// RHEL and its rebuilds.
    Rocky,
    Arch,
    Suse,
}

fn column(system: &System) -> Option<Column> {
    let is = |word: &str| system.id == word || system.like.iter().any(|like| like == word);
    Some(match system.family? {
        Family::Debian if is("ubuntu") => Column::Ubuntu,
        Family::Debian => Column::Debian,
        Family::RedHat if system.id == "fedora" || !(is("rhel") || is("centos")) => Column::Fedora,
        Family::RedHat => Column::Rocky,
        Family::Arch => Column::Arch,
        Family::Suse => Column::Suse,
    })
}

/// What a tool's package is called on this system. `None`: its repositories have none (Rocky has no
/// Incus and no Docker; ZFS is only in Ubuntu's).
pub fn cell(system: &System, tool: Tool) -> Option<Cell> {
    use Column::{Arch, Debian, Fedora, Rocky, Suse, Ubuntu};
    let column = column(system)?;
    match (tool, column) {
        (Tool::Restic, Rocky) => epel(&["restic"]),
        (Tool::Restic, _) => just(&["restic"]),
        (Tool::Smartctl, _) => just(&["smartmontools"]),
        (Tool::Iptables, Fedora | Rocky) => just(&["iptables-nft"]),
        (Tool::Iptables, _) => just(&["iptables"]),
        (Tool::Git, _) => just(&["git"]),
        (Tool::Curl, _) => just(&["curl"]),
        (Tool::Pipx, Rocky) => epel(&["pipx"]),
        (Tool::Pipx, Arch) => just(&["python-pipx"]),
        (Tool::Pipx, Suse) => just(&["python313-pipx"]),
        (Tool::Pipx, _) => just(&["pipx"]),
        (Tool::Mdadm, _) => just(&["mdadm"]),
        // Debian has it in `contrib`, which a Debian system leaves off unless its owner turned it on
        (Tool::Zfs, Ubuntu) => just(&["zfsutils-linux"]),
        (Tool::Zfs, _) => None,
        (Tool::Incus, Rocky | Suse) => None,
        (Tool::Incus, _) => just(&["incus"]),
        (Tool::Docker, Debian) => just(&["docker.io", "docker-compose"]),
        (Tool::Docker, Ubuntu) => just(&["docker.io", "docker-compose-v2"]),
        (Tool::Docker, Fedora) => just(&["moby-engine", "docker-compose"]),
        (Tool::Docker, Rocky) => None,
        (Tool::Docker, Arch | Suse) => just(&["docker", "docker-compose"]),
    }
}

/// The sentence for a program that is not there, with the package's name on this system. Every part of
/// moi that cannot work for want of a program says this one.
pub fn not_installed(system: &System, tool: Tool) -> String {
    let program = tool.program();
    match cell(system, tool) {
        Some(Cell { packages, first: [] }) => {
            format!("{program} is not installed (package {})", packages.join(" and "))
        }
        Some(Cell { packages, first }) => {
            format!("{program} is not installed (package {}, after {})", packages.join(" and "), first.join(" and "))
        }
        None if system.family.is_some() => {
            format!("{program} is not installed, and the repositories of {} have no package for it", system.name)
        }
        None => format!("{program} is not installed"),
    }
}
