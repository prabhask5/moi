//! `moi init` and `moi uninstall`: discover what the server has and write a first configuration from
//! it; install the one unit moi has; and take both away again (ARCHITECTURE.md § Config (Discovery)).
//!
//! Discovery proposes, it never invents: disks, mounts and paths come from what is there, and so do
//! the sections of [`observed`]; checks that need judgement (which URL means an app is healthy) are
//! written as commented examples.

pub mod adguard;
pub mod app;
pub mod beszel;
pub mod credentials;
pub mod edit;
pub mod groups;
pub mod homepage;
pub mod keys;
pub mod monitors;
pub mod observed;

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;

use crate::checks::storage::Support;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{self, Cmd, FileKind, Host};

pub const UNIT_PATH: &str = "/etc/systemd/system/moi.service";
/// Where the .deb and .rpm packages put the unit (disabled until `moi init`).
pub const PACKAGED_UNIT: &str = "/usr/lib/systemd/system/moi.service";
pub(crate) const BINARIES: [&str; 2] = ["/usr/bin/moi", "/usr/local/bin/moi"];
/// Names that mean a directory holds replaceable bulk data.
const FUNGIBLE: [&str; 9] =
    ["media", "movies", "tv", "music", "downloads", "download", "torrents", "usenet", "transcodes"];
/// Bind-mount sources that are the system's, not the server's identity.
const SYSTEM_SOURCES: [&str; 9] =
    ["/proc", "/sys", "/dev", "/run", "/var/run", "/var/lib/docker", "/etc", "/lib", "/usr"];

/// A probe of an app moi knows, as discovery proposes it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Known {
    /// The app's name for people.
    pub app: &'static str,
    pub target: String,
    pub port: u16,
    /// The health path.
    pub path: &'static str,
    /// The `Host` to ask under, where the app refuses the address.
    pub host: Option<String>,
    /// The user chooses this app's port and nothing on the machine says which: `port` is a guess.
    pub port_guessed: bool,
}

impl Known {
    /// The probe as a line of `checks.services.http`, on `port`.
    pub fn line(&self, name: &str, port: u16) -> String {
        let host = self.host.as_ref().map(|h| format!(", host = {h:?}")).unwrap_or_default();
        format!("{{ name = \"{name}\", target = \"{}\", path = \"{port}{}\"{host} }}", self.target, self.path)
    }
}

/// What discovery found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Found {
    pub server: String,
    pub data_roots: Vec<String>,
    pub fungible: Vec<String>,
    /// (device, smartctl type): the disks whose SMART can be read
    pub disks: Vec<(String, String)>,
    /// (device, why): the disks left out of the SMART check
    pub disks_left_out: Vec<(String, String)>,
    pub mounts: Vec<String>,
    pub writable: Vec<String>,
    pub docker: bool,
    /// Commented example lines for `checks.services.http` / `.exec`.
    pub http_examples: Vec<String>,
    pub exec_examples: Vec<String>,
    /// The probes in `http_examples` that come from the table of apps (`crate::apps`), by the probe's name.
    pub known: BTreeMap<String, Known>,
    pub kuma_url: Option<String>,
    /// Docker keeps that address (a published port, or one fixed on its network).
    pub kuma_url_stays: bool,
    /// The container Kuma runs in: where its address does not stay, moi asks Docker for it each time.
    pub kuma_container: Option<String>,
    pub backup_paths: Vec<String>,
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
    let on_usb = |name: &str| crate::checks::storage::on_usb(h, name);
    for name in &names {
        // USB bridges need to be told to pass SMART commands through
        let kind = if name.starts_with("nvme") {
            "nvme"
        } else if on_usb(name) {
            "sat"
        } else {
            "auto"
        };
        // the check is proposed only where SMART can be read: a virtual disk has none, and a disk
        // that cannot be read now would be a problem from the first run on
        let disk = crate::config::Disk { device: format!("/dev/{name}"), kind: kind.to_string(), temp_max: None };
        match crate::checks::storage::support(h, &disk) {
            Support::Readable => found.disks.push((disk.device, disk.kind)),
            Support::None(why) => found.disks_left_out.push((disk.device, format!("it has no SMART ({why})"))),
            Support::Unreadable(why) => {
                found.disks_left_out.push((disk.device, format!("its SMART cannot be read now ({why})")));
            }
        }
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
    let containers = docker.containers_inspect().unwrap_or_default();
    // a container in another's network names it by id
    let names: BTreeMap<String, String> = containers
        .iter()
        .filter_map(|c| Some((c["Id"].as_str()?.to_string(), c["Name"].as_str()?.trim_start_matches('/').to_string())))
        .collect();
    for container in containers {
        let labels = &container["Config"]["Labels"];
        if crate::docker::is_task(&container) {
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
        // a database answers its own client; anything with a port may answer HTTP
        match (crate::backup::database_engine(image, &container["Config"]["Env"]), base.as_str()) {
            (Some("postgres"), _) => found
                .exec_examples
                .push(format!("{{ name = \"{name}\", container = \"{name}\", cmd = \"pg_isready -q\" }}")),
            (Some(_), _) => found
                .exec_examples
                .push(format!("{{ name = \"{name}\", container = \"{name}\", cmd = \"mysqladmin ping --silent\" }}")),
            (None, "redis" | "valkey" | "keydb") => found.exec_examples.push(format!(
                "{{ name = \"{name}\", container = \"{name}\", cmd = \"redis-cli ping\", expect = \"PONG\" }}"
            )),
            _ => {
                // an app moi knows is asked at its own port and health address; any other at its first
                // exposed port
                let app = crate::apps::lookup(image);
                let mut ports: Vec<u32> = container["Config"]["ExposedPorts"]
                    .as_object()
                    .into_iter()
                    .flatten()
                    .filter(|(p, _)| p.ends_with("/tcp"))
                    .filter_map(|(p, _)| p.split('/').next()?.parse().ok())
                    .collect();
                ports.sort_unstable();
                // where it answers: at its own address; in another container's network, at that one's;
                // on the host's network, on the host
                let networks = container["NetworkSettings"]["Networks"].as_object();
                let reachable = networks
                    .is_some_and(|n| n.values().any(|net| net["IPAddress"].as_str().is_some_and(|ip| !ip.is_empty())));
                let mode = container["HostConfig"]["NetworkMode"].as_str().unwrap_or_default();
                let target = if reachable {
                    Some(name.clone())
                } else if mode == "host" {
                    Some("localhost".to_string())
                } else {
                    mode.strip_prefix("container:").and_then(|owner| names.get(owner).cloned())
                };
                let env = &container["Config"]["Env"];
                match (app, target) {
                    (Some(app), Some(target)) => {
                        // the port: the app's variable, its own configuration file, the table
                        let moved = Some(app.port_in(env)).filter(|port| *port != app.port);
                        let written = app.port_written(h, &container);
                        let port = moved.or(written).unwrap_or(app.port);
                        let known = Known {
                            app: app.name,
                            target,
                            port,
                            path: app.health,
                            host: app.host_in(env, port),
                            port_guessed: !app.ports.is_empty() && moved.or(written).is_none(),
                        };
                        found.http_examples.push(known.line(&name, port));
                        found.known.insert(name.clone(), known);
                    }
                    // a database, a pooler or a cache: its ports are for programs, never a page
                    (None, _) if crate::apps::store(image, env).is_some() => {}
                    (None, Some(target)) => {
                        if let Some(port) = ports.first() {
                            found
                                .http_examples
                                .push(format!("{{ name = \"{name}\", target = \"{target}\", path = \"{port}/\" }}"));
                        }
                    }
                    _ => {}
                }
            }
        }
        if base == "uptime-kuma" && found.kuma_url.is_none() {
            // published on the host; else an address Docker keeps, on the network that keeps it (an
            // overlay address of the same container is not reachable from the host); else the one it has now
            let networks = container["NetworkSettings"]["Networks"].as_object();
            let address = |key: &str, inner: Option<&str>| {
                networks?.values().find_map(|net| {
                    let value = inner.map_or(&net[key], |inner| &net[key][inner]);
                    value.as_str().filter(|ip| !ip.is_empty())
                })
            };
            let published =
                container["NetworkSettings"]["Ports"]["3001/tcp"][0]["HostPort"].as_str().filter(|p| !p.is_empty());
            let fixed = address("IPAMConfig", Some("IPv4Address"));
            found.kuma_url_stays = published.is_some() || fixed.is_some();
            found.kuma_container = Some(name.clone());
            found.kuma_url = published
                .map(|port| format!("http://127.0.0.1:{port}"))
                .or_else(|| fixed.or_else(|| address("IPAddress", None)).map(|ip| format!("http://{ip}:3001")));
        }
    }
    // ---- what to back up: stack directories, and data that containers keep outside them
    let stacks: Vec<String> = stacks.into_iter().filter(|dir| is_dir(h, dir)).collect();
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

fn list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|i| format!("{i:?}")).collect::<Vec<_>>().join(", "))
}

fn commented_examples(key: &str, examples: &[String]) -> String {
    let mut out = format!("{key} = [\n");
    for example in examples {
        out.push_str(&format!("  # {example},\n"));
    }
    out.push_str("]\n");
    out
}

/// Where the nightly archive is proposed to go: a removable disk, else a data disk, else `/var/backups/moi`.
pub fn backup_dir(found: &Found) -> String {
    let local = found
        .writable
        .first()
        .or_else(|| found.data_roots.iter().find(|root| !["/opt", "/srv", "/home"].contains(&root.as_str())));
    local.map_or_else(|| "/var/backups/moi".to_string(), |root| format!("{root}/backups"))
}

pub(crate) fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// One thing the machine shows and `moi.toml` lacks, as a change to the file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A section that switches a feature on.
    Section(&'static str),
    /// One more entry in a list.
    Append(&'static str, &'static str, String),
}

impl Change {
    pub fn apply(&self, text: &str) -> String {
        match self {
            Change::Section(section) => edit::section(text, section),
            Change::Append(section, key, item) => edit::append(text, section, key, item),
        }
    }
}

/// What the existing configuration lacks of what the machine shows, where moi can add it without
/// deciding anything for the user: checks that are off, disks and mounts that are not checked.
/// Backups and Uptime Kuma have groups of their own.
pub fn additions(found: &Found, existing: &crate::config::Config) -> Vec<(String, Change)> {
    let mut out = Vec::new();
    let checks = &existing.checks;
    if !checks.resources.common.enabled {
        out.push((
            "the check of processor, memory and temperature is off ([checks.resources])".to_string(),
            Change::Section("checks.resources"),
        ));
    }
    if !checks.storage.common.enabled {
        out.push((
            "the check of disks and how full they are is off ([checks.storage])".to_string(),
            Change::Section("checks.storage"),
        ));
    } else {
        if let crate::config::AutoOr::List(disks) = &checks.storage.disks {
            for (device, kind) in found.disks.iter().filter(|(device, _)| !disks.iter().any(|d| d.device == *device)) {
                let item = format!("{{ device = {device:?}, type = {kind:?} }}");
                out.push((
                    format!("the disk {device} is not checked for health (SMART)"),
                    Change::Append("checks.storage", "disks", item),
                ));
            }
        }
        for mount in found.mounts.iter().filter(|m| !checks.storage.mounts.contains(m)) {
            out.push((
                format!("the mount {mount} is not watched for space"),
                Change::Append("checks.storage", "mounts", format!("{mount:?}")),
            ));
        }
    }
    if found.docker && !checks.services.common.enabled {
        out.push((
            "containers run here, and the check that they keep running is off ([checks.services])".to_string(),
            Change::Section("checks.services"),
        ));
    }
    out
}

/// Why a path `discover` found is data that can be had again.
pub fn fungible_why(found: &Found, path: &str) -> String {
    if found.devbox && path == "/var/lib/incus" {
        "the devbox's VM, rebuilt by `moi devbox up`".to_string()
    } else {
        let word = path.split('/').find(|part| FUNGIBLE.contains(&part.to_lowercase().as_str()));
        format!(
            "a container mounts it, and `{}` in its path says media or downloads, which can be had again",
            word.unwrap_or_default()
        )
    }
}

/// The configuration for what was found.
pub fn config_text(found: &Found, observed: &observed::Observed, kuma_login: Option<&str>) -> String {
    let mut out = String::from(
        "# moi.toml — written by `moi init` from what it found on this server.\n# Every section is optional: delete what you do not want, `moi config check` validates the rest.\n# All keys with their defaults: examples/moi.toml in the moi repository.\n\n",
    );
    out.push_str(&format!("[server]\nname = {:?}\n\n", found.server));
    if !found.data_roots.is_empty() {
        out.push_str(&format!("[capture]\ndata_roots = {}\n\n", list(&found.data_roots)));
    }
    if !found.fungible.is_empty() {
        out.push_str("# These look like media or downloads. Declared data that can be had again, they are never backed up,\n# never reported as unprotected and never cleaned up. `moi data forget <path>` takes one out,\n# `moi data` lists them.\n");
        out.push_str(&format!("[data]\nfungible = {}\n\n[data.fungible_reason]\n", list(&found.fungible)));
        for path in &found.fungible {
            let why = fungible_why(found, path);
            out.push_str(&format!("{path:?} = {why:?}\n"));
        }
        out.push('\n');
    }
    out.push_str("# ------------------------------------------------------------------ checks\n[checks.resources]\n\n[checks.storage]\n");
    out.push_str(&format!("mounts = {}\n", list(&found.mounts)));
    if !found.writable.is_empty() {
        out.push_str(&format!(
            "writable = {}        # removable disks: must be mounted and writable\n",
            list(&found.writable)
        ));
    }
    if !found.disks.is_empty() {
        out.push_str("disks = [\n");
        for (device, kind) in &found.disks {
            match kind.as_str() {
                "nvme" => out.push_str(&format!("  {{ device = {device:?}, type = {kind:?}, temp_max = 70 }},\n")),
                "sat" => out.push_str(&format!("  {{ device = {device:?}, type = {kind:?}, temp_max = 55 }},\n")),
                _ => out.push_str(&format!("  {{ device = {device:?}, type = {kind:?} }},\n")),
            }
        }
        out.push_str("]\n");
    } else if !found.disks_left_out.is_empty() {
        out.push_str("disks = []\n");
    }
    for (device, why) in &found.disks_left_out {
        out.push_str(&format!("# {device} is not in `disks`: {why}\n"));
    }
    let section = |out: &mut String, lines: &[String]| {
        for line in lines {
            out.push_str(&format!("{line}\n"));
        }
    };
    if found.docker {
        out.push_str("\n# Containers and swarm services are checked as they are. What \"healthy\" means for an app is yours to\n# say: the probes come from what runs here — adjust them, or uncomment the ones you want.\n[checks.services]\n");
        section(&mut out, &observed.services);
        match &observed.probes {
            Some(probes) => section(&mut out, probes),
            None => {
                out.push_str(&commented_examples("http", &found.http_examples));
                out.push_str(&commented_examples("exec", &found.exec_examples));
            }
        }
    }
    if let Some(edge) = &observed.edge {
        out.push_str("\n[checks.edge]\n");
        section(&mut out, edge);
    }
    for rule in &observed.heal {
        out.push('\n');
        section(&mut out, rule);
    }
    if let Some(boot) = &observed.boot {
        out.push_str("\n# ------------------------------------------------------------------ boot\n[boot]\n");
        section(&mut out, boot);
    }
    if let Some(firewall) = &observed.firewall {
        out.push_str("\n# ------------------------------------------------------------------ firewall\n[firewall]\n");
        section(&mut out, firewall);
    }
    if let Some(url) = &found.kuma_url {
        out.push_str("\n# ------------------------------------------------------------------ monitors\n# `moi monitors sync --dry-run` shows the monitors moi would make and the questions it would ask;\n# nothing changes until you sync.\n[monitors.kuma]\n");
        match found.kuma_container.as_ref().filter(|_| !found.kuma_url_stays) {
            // an address Docker may change is asked of Docker each time
            Some(container) => out.push_str(&format!("container = {container:?}        # at {url} now\n")),
            None => out.push_str(&format!("url = {url:?}\n")),
        }
        if let Some(username) = kuma_login {
            out.push_str(&format!(
                "username = {}\npassword = \"secret:kuma_password\"\n",
                crate::secret::quote(username)
            ));
        } else {
            out.push_str("# username = \"admin\"                    # a login is only needed to create monitors:\n# password = \"secret:kuma_password\"     # `moi monitors sync` asks for it and fills these in\n");
        }
    }
    if !found.backup_paths.is_empty() {
        // a proposal, not a decision: where archives go and what is worth keeping is the user's call
        let local_dir = backup_dir(found);
        out.push_str("\n# ------------------------------------------------------------------ backup\n# A proposal from the compose stacks and the directories containers keep their data in. Remove the\n# leading `# ` to switch backups on; `moi audit` shows what is and is not covered either way.\n");
        out.push_str(&format!(
            "# [backup]\n# local_dir = {local_dir:?}        # where the nightly archive is kept\n# paths = [\n"
        ));
        for path in &found.backup_paths {
            out.push_str(&format!("#   {path:?},\n"));
        }
        out.push_str("# ]\n");
    }
    if found.devbox {
        out.push_str("\n# ------------------------------------------------------------------ devbox\n# devbox is set up on this server: moi records it, watches its health and rebuilds its VM on a new\n# machine (`moi devbox status`, `moi devbox up`).\n[devbox]\nenabled = \"auto\"\n");
    }
    out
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
            "moi is not installed where a service can start it: put the binary at /usr/local/bin/moi (or install the package) and run `moi init` again"
                .to_string(),
        )
    })
}

/// Whether moi's daemon runs, as systemd says (`systemctl show moi.service`): the one source for
/// init's end, `moi status`, the overview and `moi doctor` (docs/sources.md).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Daemon {
    Runs,
    /// Installed and not running; since when, as the local time systemd gives.
    Stopped(Option<String>),
    /// The user masked it: nothing starts it.
    Masked,
    /// No unit, or systemd could not be asked.
    Unknown,
}

pub fn daemon(host: &dyn Host) -> Daemon {
    let asked = host.run(
        &Cmd::new("systemctl")
            .args(["show", "moi.service", "--property=LoadState,ActiveState,InactiveEnterTimestamp"])
            .timeout(std::time::Duration::from_secs(10)),
    );
    let Some(done) = asked.ok().filter(|done| done.status == 0) else { return Daemon::Unknown };
    let text = done.stdout_str().to_string();
    let prop = |key: &str| {
        text.lines().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')).map(str::trim).unwrap_or_default()
    };
    match (prop("LoadState"), prop("ActiveState")) {
        ("masked", _) => Daemon::Masked,
        ("loaded", "active" | "activating" | "reloading") => Daemon::Runs,
        ("loaded", _) => {
            // `Thu 2026-12-10 23:37:01 UTC`: the time of day with its zone, and the day when it is not
            // today's
            let stamp: Vec<&str> = prop("InactiveEnterTimestamp").split_whitespace().collect();
            let since = match stamp.as_slice() {
                [_, day, time, zone @ ..] => {
                    let mut clock: String = time.chars().take(5).collect();
                    if let Some(zone) = zone.first() {
                        clock = format!("{clock} {zone}");
                    }
                    let today = crate::daemon::zone::load(host);
                    let now = crate::host::unix_seconds(host.now());
                    let (y, m, d) = crate::host::civil_from_days(today.to_local(now).div_euclid(86_400));
                    Some(if *day == format!("{y:04}-{m:02}-{d:02}") { clock } else { format!("{day} {clock}") })
                }
                _ => None,
            };
            Daemon::Stopped(since)
        }
        _ => Daemon::Unknown,
    }
}

/// What a stopped daemon means, in the user's words.
pub const STOPPED_MEANS: &str = "nothing reports to Uptime Kuma, and no backups run";

/// The end of `moi init`: the daemon runs, or init says why not and what stays undone.
pub fn start_daemon(s: &mut groups::Session<'_>, no_start: bool) {
    let host = s.host.as_ref();
    match daemon(host) {
        Daemon::Runs | Daemon::Unknown => {}
        // masking is the user's decision: asked at a terminal, never answered by --yes, and init does
        // the unmasking and the starting itself after a yes
        Daemon::Masked if no_start => s.leave_open(format!(
            "moi's daemon is masked and stays stopped, as --no-start said: {STOPPED_MEANS}. `moi init` without --no-start asks whether to start it"
        )),
        Daemon::Masked => {
            let question = crate::talk::Question::yes_no(
                "moi's daemon (moi.service)",
                "Unmask it and start it?",
                format!("it stays masked and stopped: {STOPPED_MEANS}; `moi init` asks again."),
            )
            .now(format!("moi.service is masked: systemd starts it neither now nor at boot, so {STOPPED_MEANS}."))
            .yes("moi unmasks it and starts it, and it starts at every boot again.")
            .undo("`moi uninstall` removes the service; nothing in moi masks it again.");
            if s.remove(&question, true) != Some(true) {
                s.leave_open(format!("moi's daemon is masked, so it stays stopped: {STOPPED_MEANS}. `moi init` at a terminal asks whether to start it"));
                return;
            }
            match systemctl(host, &["unmask", "moi.service"]).and_then(|()| systemctl(host, &["enable", "--now", "moi.service"])) {
                Ok(()) => {
                    crate::talk::changed(
                        host,
                        crate::talk::Change::new(crate::talk::Place::Server, "moi's daemon (moi.service)", "your yes in `moi init`")
                            .before("masked, stopped")
                            .after("running, and started at every boot")
                            .undo(crate::undo::command(crate::undo::Action::Unit {
                                unit: "moi.service".into(),
                                active: Some(false),
                                enabled: Some(false),
                            })),
                    );
                    s.tell("moi's daemon runs: checks report to Uptime Kuma from now on.");
                }
                Err(why) => s.leave_open(format!(
                    "moi's daemon is masked and could not be started ({why}): {STOPPED_MEANS}. `moi doctor --fix` tries again"
                )),
            }
        }
        Daemon::Stopped(_) if no_start => s.leave_open(format!(
            "moi's daemon stays stopped, as --no-start said: {STOPPED_MEANS}. `moi init` without --no-start starts it"
        )),
        Daemon::Stopped(since) => {
            let since = since.map(|at| format!(" since {at}")).unwrap_or_default();
            match systemctl(host, &["start", "moi.service"]) {
                Ok(()) => {
                    crate::talk::changed(
                        host,
                        crate::talk::Change::new(
                            crate::talk::Place::Server,
                            "moi's daemon (moi.service)",
                            "`moi init` ends with the daemon running: without it the checks, the monitors and the backups stop",
                        )
                        .before(format!("stopped{since}"))
                        .after("running")
                        .undo(crate::undo::command(crate::undo::Action::Unit {
                            unit: "moi.service".into(),
                            active: Some(false),
                            enabled: None,
                        })),
                    );
                    s.tell(&format!(
                        "moi's daemon was stopped{since}; it runs again: checks report to Uptime Kuma from now on."
                    ));
                }
                Err(why) => s.leave_open(format!(
                    "moi's daemon is stopped{since} and could not be started ({why}): {STOPPED_MEANS}. `journalctl -u moi.service` says why"
                )),
            }
        }
    }
}

/// Whether systemd says moi's service is neither switched on nor running: there is nothing to switch
/// off. A systemd that cannot be asked does not say so.
fn off(host: &dyn Host) -> bool {
    let no = |what: &str| {
        host.run(&Cmd::new("systemctl").args([what, "--quiet", "moi.service"])).is_ok_and(|done| !done.success())
    };
    no("is-enabled") && no("is-active")
}

/// Write the unit and start the service, and record it.
pub fn install_service(host: &dyn Host) -> Result<String, Error> {
    let binary = binary(host)?;
    // a package brought the unit with it: it is the package's file, only switched on here
    let packaged = host.exists(Path::new(PACKAGED_UNIT)) && binary == "/usr/bin/moi";
    let unit = if packaged { PACKAGED_UNIT } else { UNIT_PATH };
    // the package's unit, switched on and running: there is nothing to do, and nothing changed
    let asks = |what: &str| {
        host.run(&Cmd::new("systemctl").args([what, "--quiet", "moi.service"])).is_ok_and(|done| done.success())
    };
    if packaged && asks("is-enabled") && asks("is-active") {
        return Ok(binary.to_string());
    }
    let before = host.exists(Path::new(unit)).then_some("there, not running");
    if !packaged {
        host.write(Path::new(UNIT_PATH), unit_text(binary).as_bytes(), 0o644)
            .map_err(|e| Error::host(format!("cannot write {UNIT_PATH}"), e))?;
    }
    systemctl(host, &["daemon-reload"])?;
    systemctl(host, &["enable", "--now", "moi.service"])?;
    let mut change = crate::talk::Change::new(
        crate::talk::Place::Server,
        format!("the service moi.service ({unit})"),
        "moi runs as a service: it checks the server every few minutes, takes the backups and keeps the monitors",
    )
    .after(format!("enabled at boot and running: {binary} daemon"))
    .undo("`moi uninstall` stops and removes it");
    if let Some(before) = before {
        change = change.before(before);
    }
    crate::talk::changed(host, change);
    Ok(binary.to_string())
}

/// What the existing configuration lacks of what discovery would write (shown, never applied).
pub fn suggestions(found: &Found, existing: &crate::config::Config) -> Vec<String> {
    let mut out = Vec::new();
    let missing = |have: &[String], want: &[String]| -> Vec<String> {
        want.iter().filter(|w| !have.iter().any(|h| crate::backup::under(w, h))).cloned().collect()
    };
    if !existing.checks.resources.common.enabled {
        out.push("[checks.resources] is not enabled".to_string());
    }
    if !existing.checks.storage.common.enabled {
        out.push("[checks.storage] is not enabled".to_string());
    } else if let crate::config::AutoOr::List(disks) = &existing.checks.storage.disks {
        for (device, kind) in found.disks.iter().filter(|(device, _)| !disks.iter().any(|d| d.device == *device)) {
            out.push(format!("checks.storage.disks: {{ device = {device:?}, type = {kind:?} }} is not checked"));
        }
    }
    for mount in found.mounts.iter().filter(|m| !existing.checks.storage.mounts.contains(m)) {
        out.push(format!("checks.storage.mounts: {mount:?} is not checked"));
    }
    if found.docker && !existing.checks.services.common.enabled {
        out.push("[checks.services] is not enabled (containers are running here)".to_string());
    }
    if found.kuma_url.is_some() && !existing.monitors.kuma.enabled {
        out.push(format!(
            "[monitors.kuma] is not set up (Uptime Kuma runs here: url = {:?})",
            found.kuma_url.clone().unwrap_or_default()
        ));
    }
    let covered: Vec<String> = existing.backup.paths.iter().chain(&existing.data.fungible).cloned().collect();
    for path in missing(&covered, &found.backup_paths) {
        out.push(format!("backup.paths: {path:?} is neither backed up nor declared data that can be had again"));
    }
    for path in missing(&covered, &found.fungible) {
        out.push(format!("data.fungible: {path:?} looks replaceable and is not declared"));
    }
    out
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

/// What taking moi's own things off the server did.
#[derive(Debug, Default)]
pub struct Uninstalled {
    /// What was removed (also a change recorded for each, which the summary shows).
    pub removed: Vec<String>,
    /// What went wrong and the user must hear, with what to do.
    pub said: Vec<String>,
}

/// The undo of what `moi uninstall` takes away of moi's own: `moi init` makes it all again.
const AGAIN: &str =
    "`moi init` makes it again, as it makes it on a new server (where moi itself is gone too, install it first)";

/// Take moi's own things off the server: the service, the screen at login, the screen's facts, the
/// context copies and moi's block in Claude Code's instructions. Each removal is recorded as a change.
pub fn uninstall(host: &dyn Host, config: Option<&crate::config::Config>) -> Uninstalled {
    use crate::talk::{Change, Place, changed};
    let why = "you asked for moi to be uninstalled";
    let mut done = Uninstalled::default();
    let removed = |done: &mut Uninstalled, what: String, before: &str, line: String| {
        changed(host, Change::new(Place::Server, what, why).before(before).undo(AGAIN));
        done.removed.push(line);
    };
    if host.exists(Path::new(UNIT_PATH)) {
        // a service that is not running or not enabled is fine
        let _ = host.run(&Cmd::new("systemctl").args(["disable", "--now", "moi.service"]));
        if host.remove_file(Path::new(UNIT_PATH)).is_ok() {
            removed(
                &mut done,
                format!("the service moi.service ({UNIT_PATH})"),
                "enabled at boot and running",
                format!("stopped and removed {UNIT_PATH}"),
            );
        }
        let _ = host.run(&Cmd::new("systemctl").args(["daemon-reload"]));
    } else if host.exists(Path::new(PACKAGED_UNIT)) && !off(host) {
        // the unit is the package's: switched off, removed with the package
        let _ = host.run(&Cmd::new("systemctl").args(["disable", "--now", "moi.service"]));
        changed(
            host,
            Change::new(Place::Server, "the service moi.service", why)
                .before("enabled at boot and running")
                .after(format!("stopped and disabled; {PACKAGED_UNIT} belongs to the package: your package manager removes it with moi"))
                .undo(AGAIN),
        );
        done.removed.push(format!("stopped and disabled moi.service ({PACKAGED_UNIT} belongs to the package: remove that with your package manager)"));
    }
    // the app's front door, its shell and its user
    let connector = Path::new(app::UNIT_FILE);
    if host.exists(connector) {
        let _ = host.run(&Cmd::new("systemctl").args(["disable", "--now", app::UNIT]));
        if host.remove_file(connector).is_ok() {
            removed(
                &mut done,
                format!("the service {} ({})", app::UNIT, app::UNIT_FILE),
                "enabled at boot and running",
                format!("stopped and removed {}", app::UNIT_FILE),
            );
        }
        let _ = host.run(&Cmd::new("systemctl").args(["daemon-reload"]));
    }
    for file in app::remove_shell(host) {
        removed(
            &mut done,
            format!("the shell of moi's app ({file})"),
            "started when Terminal is opened",
            format!("stopped and removed {file}"),
        );
    }
    if crate::update::remove(host, why) {
        done.removed.push(format!("stopped and removed {}", crate::update::TIMER_FILE));
    }
    let user = crate::mcp::serve::USER;
    if host.read_to_string(Path::new("/etc/passwd")).is_ok_and(|p| p.lines().any(|l| l.split(':').next() == Some(user)))
        && host.run(&Cmd::new("userdel").arg(user)).is_ok_and(|o| o.success())
    {
        removed(&mut done, format!("the user {user}"), "moi-app's own system user", format!("removed the user {user}"));
    }
    match crate::screen::login::remove(host) {
        Ok(Some(line)) => {
            changed(
                host,
                Change::new(Place::Server, "moi's screen at login", why)
                    .before("shown when you log in, in place of the system's own text")
                    .after("the system's own text at login is back, as it was before moi")
                    .undo(AGAIN),
            );
            done.removed.push(line);
        }
        Ok(None) => {}
        Err(problem) => done.said.push(problem),
    }
    let _ = host.remove_file(Path::new(crate::screen::FACTS));
    let _ = host.remove_dir(Path::new("/run/moi"));
    let mut owners: BTreeSet<u32> = BTreeSet::from([0]);
    for copy in config.map(|c| c.context.copies.clone()).unwrap_or_default() {
        if let Some(owner) = Path::new(&copy).parent().and_then(|dir| host.metadata(dir).ok()) {
            owners.insert(owner.uid);
        }
        if host.remove_file(Path::new(&copy)).is_ok() {
            removed(
                &mut done,
                format!("the copy of CONTEXT.md {copy}"),
                "kept current by moi",
                format!("removed {copy}"),
            );
        }
    }
    for uid in owners {
        if crate::context::remove_pointer(host, uid).unwrap_or(false) {
            removed(
                &mut done,
                format!("moi's block in the Claude Code instructions of uid {uid}"),
                "points Claude Code at this server's CONTEXT.md",
                format!("removed moi's block from the Claude Code instructions of uid {uid}"),
            );
        }
    }
    done
}
