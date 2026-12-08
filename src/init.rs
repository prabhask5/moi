//! `moi init`: what the server has ([`discover`]), the one unit moi installs, and taking moi away
//! again (`moi uninstall`). The run itself is in [`run`]; ARCHITECTURE.md § Init.
//!
//! Discovery reads the machine and never a script: disks, mounts, containers, Traefik's routers and
//! Uptime Kuma are what is there now, and what moi proposes follows from them alone.

pub mod draft;
pub mod firewall;
pub mod inventory;
pub mod prove;
pub mod questions;
pub mod remove;
pub mod repair;
pub mod run;
pub mod sections;

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

use crate::docker::Docker;
use crate::error::Error;
use crate::host::{self, Cmd, FileKind, Host};

pub const UNIT_PATH: &str = "/etc/systemd/system/moi.service";
/// Where the .deb and .rpm packages put the unit (disabled until `moi init`).
pub const PACKAGED_UNIT: &str = "/usr/lib/systemd/system/moi.service";
const BINARIES: [&str; 2] = ["/usr/bin/moi", "/usr/local/bin/moi"];
/// Names that mean a directory holds replaceable bulk data.
pub(crate) const FUNGIBLE: [&str; 9] =
    ["media", "movies", "tv", "music", "downloads", "download", "torrents", "usenet", "transcodes"];
/// Bind-mount sources that are the system's, not the server's identity.
const SYSTEM_SOURCES: [&str; 9] =
    ["/proc", "/sys", "/dev", "/run", "/var/run", "/var/lib/docker", "/etc", "/lib", "/usr"];

/// A check moi proposes for one app, from what the container is.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct App {
    /// The container, which is also the check's name.
    pub name: String,
    /// `http`: the lowest exposed port answers. `exec`: the database's own client answers.
    pub kind: &'static str,
    /// For `http`, `<port>/`; for `exec`, the command.
    pub probe: String,
    /// For `exec`: what the command prints when all is well, where that is what tells.
    pub expect: Option<String>,
}

/// What discovery found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    pub server: String,
    pub data_roots: Vec<String>,
    pub fungible: Vec<String>,
    /// (device, smartctl type)
    pub disks: Vec<(String, String)>,
    pub mounts: Vec<String>,
    pub writable: Vec<String>,
    pub docker: bool,
    /// One proposed check per container that can be asked how it is.
    pub apps: Vec<App>,
    pub kuma_url: Option<String>,
    pub backup_paths: Vec<String>,
    /// The directories of the compose projects that run now.
    pub stacks: Vec<String>,
    /// Containers that live in another's network namespace: `(container, the one it lives in)`.
    pub in_netns: Vec<(String, String)>,
    /// Traefik's container, when it routes here.
    pub proxy: Option<String>,
    /// devbox is set up here (`/etc/devbox/devbox.toml`).
    pub devbox: bool,
}

fn is_dir(host: &dyn Host, path: &str) -> bool {
    host.metadata(Path::new(path)).is_ok_and(|m| m.kind == FileKind::Dir)
}

fn fungible_looking(path: &str) -> bool {
    path.split('/').any(|part| FUNGIBLE.contains(&part.to_lowercase().as_str()))
}

/// The whole-disk device a partition or volume is on, if it is directly on one (`/dev/sda1` → `sda`).
fn disk_of(source: &str, disks: &[String]) -> Option<String> {
    let name = source.strip_prefix("/dev/")?;
    disks.iter().filter(|disk| name.starts_with(disk.as_str())).max_by_key(|disk| disk.len()).cloned()
}

/// Look at the machine.
pub fn discover(host: &Arc<dyn Host>) -> Found {
    let h = host.as_ref();
    let mut found = Found { server: host::short_hostname(h), ..Found::default() };

    // ---- storage: physical disks, and which of them hang on USB
    let block = Path::new("/sys/block");
    let names: Vec<String> = h
        .read_dir(block)
        .unwrap_or_default()
        .into_iter()
        .filter(|n| !["loop", "ram", "zram", "dm-", "sr", "md", "fd", "nbd"].iter().any(|p| n.starts_with(p)))
        .collect();
    let on_usb = |name: &str| {
        h.read_link(&block.join(name)).is_ok_and(|target| target.to_string_lossy().contains("/usb"))
            || h.read_to_string(&block.join(name).join("removable")).is_ok_and(|r| r.trim() == "1")
    };
    for name in &names {
        // USB bridges need to be told to pass SMART commands through
        let kind = if name.starts_with("nvme") {
            "nvme"
        } else if on_usb(name) {
            "sat"
        } else {
            "auto"
        };
        found.disks.push((format!("/dev/{name}"), kind.to_string()));
    }
    // ---- real filesystems (not the kernel's, not container layers)
    let real = [
        "ext2", "ext3", "ext4", "xfs", "btrfs", "zfs", "f2fs", "ntfs", "ntfs3", "exfat", "vfat", "bcachefs", "nfs",
        "nfs4", "cifs",
    ];
    let mounted: Vec<_> =
        crate::snapshot::mounts(h).into_iter().filter(|m| real.contains(&m.fstype.as_str())).collect();
    let system = |target: &str| {
        target == "/"
            || target.starts_with("/boot")
            || target == "/var"
            || target.starts_with("/var/lib/")
            || target.starts_with("/snap")
    };
    found.mounts.push("/".to_string());
    for mount in mounted.iter().filter(|m| !system(&m.target)) {
        found.data_roots.push(mount.target.clone());
        found.mounts.push(mount.target.clone());
        if disk_of(&mount.source, &names).is_some_and(|disk| on_usb(&disk)) {
            found.writable.push(mount.target.clone());
        }
    }
    for dir in ["/opt", "/srv", "/home"] {
        if !h.read_dir(Path::new(dir)).unwrap_or_default().is_empty() {
            found.data_roots.push(dir.to_string());
        }
    }
    found.data_roots.sort();
    found.data_roots.dedup();

    // ---- containers: examples for checks, Kuma, what to back up
    let docker = Docker::new(Arc::clone(host));
    found.docker = docker.ping();
    let mut stacks: BTreeSet<String> = BTreeSet::new();
    let mut sources: BTreeSet<String> = BTreeSet::new();
    for container in docker.containers_inspect().unwrap_or_default() {
        let labels = &container["Config"]["Labels"];
        if labels["com.docker.swarm.task.id"].as_str().is_some_and(|id| !id.is_empty()) {
            continue;
        }
        let name = container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
        let image = container["Config"]["Image"].as_str().unwrap_or_default();
        let base = image
            .split('@')
            .next()
            .unwrap_or_default()
            .rsplit('/')
            .next()
            .unwrap_or_default()
            .split(':')
            .next()
            .unwrap_or_default()
            .to_string();
        if let Some(dir) = labels["com.docker.compose.project.working_dir"].as_str() {
            stacks.insert(dir.to_string());
        }
        for mount in container["Mounts"].as_array().into_iter().flatten() {
            if mount["Type"] == "bind"
                && let Some(source) = mount["Source"].as_str()
            {
                sources.insert(source.to_string());
            }
        }
        if let Some(parent) = container["HostConfig"]["NetworkMode"].as_str().and_then(|m| m.strip_prefix("container:"))
        {
            found.in_netns.push((name.clone(), parent.to_string()));
        }
        if base == "traefik" && found.proxy.is_none() {
            found.proxy = Some(name.clone());
        }
        let exec = |cmd: &str, expect: Option<&str>| App {
            name: name.clone(),
            kind: "exec",
            probe: cmd.to_string(),
            expect: expect.map(str::to_string),
        };
        // a database answers its own client; anything with a port may answer HTTP
        match (crate::backup::database_engine(image, &container["Config"]["Env"]), base.as_str()) {
            (Some("postgres"), _) => found.apps.push(exec("pg_isready -q", None)),
            (Some(_), _) => found.apps.push(exec("mysqladmin ping --silent", None)),
            (None, "redis" | "valkey" | "keydb") => found.apps.push(exec("redis-cli ping", Some("PONG"))),
            // the proxy is asked through every site it serves (`checks.edge`), not on a port of its own
            (None, "traefik") => {}
            _ => {
                let mut ports: Vec<u32> = container["Config"]["ExposedPorts"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(p, _)| p.ends_with("/tcp"))
                    .filter_map(|(p, _)| p.split('/').next()?.parse().ok())
                    .collect();
                ports.sort_unstable();
                let networks = container["NetworkSettings"]["Networks"].as_object();
                let reachable = networks
                    .is_some_and(|n| n.values().any(|net| net["IPAddress"].as_str().is_some_and(|ip| !ip.is_empty())));
                if let (Some(port), true) = (ports.first(), reachable) {
                    found.apps.push(App { name: name.clone(), kind: "http", probe: format!("{port}/"), expect: None });
                }
            }
        }
        if base == "uptime-kuma" && found.kuma_url.is_none() {
            // published on the host, or else reachable at the container's own address
            let published =
                container["NetworkSettings"]["Ports"]["3001/tcp"][0]["HostPort"].as_str().filter(|p| !p.is_empty());
            let address = container["NetworkSettings"]["Networks"]
                .as_object()
                .and_then(|n| n.values().find_map(|net| net["IPAddress"].as_str().filter(|ip| !ip.is_empty())));
            found.kuma_url = published
                .map(|port| format!("http://127.0.0.1:{port}"))
                .or_else(|| address.map(|ip| format!("http://{ip}:3001")));
        }
    }
    // ---- what to back up: stack directories, and data that containers keep outside them
    let stacks: Vec<String> = stacks.into_iter().filter(|dir| is_dir(h, dir)).collect();
    found.stacks.clone_from(&stacks);
    // the id of the container a namespace belongs to, as its name
    let names: Vec<(String, String)> = docker
        .containers(true)
        .unwrap_or_default()
        .iter()
        .filter_map(|c| {
            Some((c["Id"].as_str()?.to_string(), c["Names"][0].as_str()?.trim_start_matches('/').to_string()))
        })
        .collect();
    for (_, parent) in &mut found.in_netns {
        if let Some((_, name)) = names.iter().find(|(id, name)| id.starts_with(parent.as_str()) || name == parent) {
            parent.clone_from(name);
        }
    }
    found.in_netns.sort();
    found.apps.sort_by(|a, b| (a.kind, &a.name).cmp(&(b.kind, &b.name)));
    // a directory of stacks is one path, not many
    let mut parents: BTreeSet<String> = BTreeSet::new();
    for stack in &stacks {
        let parent = Path::new(stack).parent().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default();
        let siblings = stacks.iter().filter(|s| s.starts_with(&format!("{parent}/"))).count();
        parents.insert(if siblings > 1 && parent.matches('/').count() >= 2 { parent } else { stack.clone() });
    }
    let mut paths: Vec<String> = parents.into_iter().collect();
    for source in sources {
        let system = SYSTEM_SOURCES.iter().any(|s| crate::backup::under(&source, s)) || source == "/";
        if system || !is_dir(h, &source) {
            continue;
        }
        if fungible_looking(&source) {
            found.fungible.push(source);
        } else if !paths.iter().any(|p| crate::backup::under(&source, p)) {
            paths.push(source);
        }
    }
    // the outermost of nested paths is enough
    let all = paths.clone();
    paths.retain(|p| !all.iter().any(|other| other != p && crate::backup::under(p, other)));
    let fungible = found.fungible.clone();
    found.fungible.retain(|p| !fungible.iter().any(|other| other != p && crate::backup::under(p, other)));
    paths.sort();
    found.backup_paths = paths;

    found.devbox = h.exists(Path::new(crate::devbox::CONFIG));
    // the VM's disk and saved memory are rebuilt, never backed up
    if found.devbox && !found.fungible.iter().any(|p| crate::backup::under("/var/lib/incus", p)) {
        found.fungible.push("/var/lib/incus".to_string());
        found.fungible.sort();
    }
    found
}

/// The unit moi installs: the only one.
pub fn unit_text(binary: &str) -> String {
    format!(
        "# Installed by `moi init`; removed by `moi uninstall`.\n[Unit]\nDescription=moi — server state, health checks, backups, monitors\nAfter=network-online.target docker.service local-fs.target\nWants=network-online.target\n\n[Service]\nType=notify\nExecStart={binary} daemon\nRestart=always\nRestartSec=5\nWatchdogSec=60\n\n[Install]\nWantedBy=multi-user.target\n"
    )
}

fn systemctl(host: &dyn Host, args: &[&str]) -> Result<(), Error> {
    let out = host
        .run(&Cmd::new("systemctl").args(args.iter().copied()))
        .map_err(|e| Error::host("cannot run systemctl (moi needs systemd)", e))?;
    if out.status == 0 {
        Ok(())
    } else {
        Err(Error::Usage(format!("systemctl {} failed: {}", args.join(" "), out.stderr_str().trim())))
    }
}

/// Where the binary a service can start is, or what to do about it not being there.
pub fn binary(host: &dyn Host) -> Result<&'static str, Error> {
    BINARIES.iter().copied().find(|b| host.exists(Path::new(b))).ok_or_else(|| {
        Error::Usage(
            "moi is not installed where a service can start it: install it with install.sh or the package (the binary belongs at /usr/local/bin/moi or /usr/bin/moi), then run `moi init` again"
                .to_string(),
        )
    })
}

/// Write the unit and start the service.
pub fn install_service(host: &dyn Host) -> Result<String, Error> {
    let binary = binary(host)?;
    // a package brought the unit with it: it is the package's file, only switched on here
    if !(host.exists(Path::new(PACKAGED_UNIT)) && binary == "/usr/bin/moi") {
        if let Some(dir) = Path::new(UNIT_PATH).parent() {
            host.create_dir_all(dir, 0o755).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
        }
        host.write(Path::new(UNIT_PATH), unit_text(binary).as_bytes(), 0o644)
            .map_err(|e| Error::host(format!("cannot write {UNIT_PATH}"), e))?;
    }
    systemctl(host, &["daemon-reload"])?;
    systemctl(host, &["enable", "--now", "moi.service"])?;
    Ok(binary.to_string())
}

/// Remove a directory and everything in it.
pub fn remove_tree(host: &dyn Host, dir: &Path) -> std::io::Result<()> {
    for name in host.read_dir(dir)? {
        let child: PathBuf = dir.join(name);
        match host.symlink_metadata(&child)?.kind {
            FileKind::Dir => remove_tree(host, &child)?,
            _ => host.remove_file(&child)?,
        }
    }
    host.remove_dir(dir)
}

pub fn uninstall(host: &dyn Host, config: Option<&crate::config::Config>) -> Vec<String> {
    let mut done = Vec::new();
    if host.exists(Path::new(UNIT_PATH)) {
        // a service that is not running or not enabled is fine
        let _ = host.run(&Cmd::new("systemctl").args(["disable", "--now", "moi.service"]));
        if host.remove_file(Path::new(UNIT_PATH)).is_ok() {
            done.push(format!("stopped and removed {UNIT_PATH}"));
        }
        let _ = host.run(&Cmd::new("systemctl").args(["daemon-reload"]));
    } else if host.exists(Path::new(PACKAGED_UNIT)) {
        // the unit is the package's: switched off, removed with the package
        let _ = host.run(&Cmd::new("systemctl").args(["disable", "--now", "moi.service"]));
        done.push(format!("stopped and disabled moi.service ({PACKAGED_UNIT} belongs to the package: remove that with your package manager)"));
    }
    let mut owners: BTreeSet<u32> = BTreeSet::from([0]);
    for copy in config.map(|c| c.context.copies.clone()).unwrap_or_default() {
        if let Some(owner) = Path::new(&copy).parent().and_then(|dir| host.metadata(dir).ok()) {
            owners.insert(owner.uid);
        }
        if host.remove_file(Path::new(&copy)).is_ok() {
            done.push(format!("removed {copy}"));
        }
    }
    for uid in owners {
        if crate::context::remove_pointer(host, uid).unwrap_or(false) {
            done.push(format!("removed moi's block from the Claude Code instructions of uid {uid}"));
        }
    }
    done
}
