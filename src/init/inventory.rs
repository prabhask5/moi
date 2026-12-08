//! What is on this server that is not moi's, the system's or a workload's, and that the owner has
//! not chosen to keep (ARCHITECTURE.md § Init, Ownership). [`inventory`] is the one authority:
//! `moi init` offers its list for removal and `moi audit` prints it as the `foreign` section.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use crate::config::Config;
use crate::docker::Docker;
use crate::host::{FileKind, Host};
use crate::snapshot::run_tool;
use crate::state::StateDir;

/// The groups, in the order they are offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Group {
    Cron,
    Units,
    Scripts,
    FirewallTools,
    Monitors,
    Docker,
    Services,
    Containers,
    Volumes,
    Instances,
    Directories,
}

impl Group {
    pub const ALL: [Group; 11] = [
        Group::Cron,
        Group::Units,
        Group::Scripts,
        Group::FirewallTools,
        Group::Monitors,
        Group::Docker,
        Group::Services,
        Group::Containers,
        Group::Volumes,
        Group::Instances,
        Group::Directories,
    ];

    /// The group's name: what is shown, and what is typed to remove data.
    pub fn name(self) -> &'static str {
        match self {
            Group::Cron => "cron jobs",
            Group::Units => "timers and one-off units",
            Group::Scripts => "scripts",
            Group::FirewallTools => "other firewall tools",
            Group::Monitors => "orphaned monitors",
            Group::Docker => "unused Docker images and networks",
            Group::Services => "services",
            Group::Containers => "stopped containers",
            Group::Volumes => "unused volumes",
            Group::Instances => "Incus instances",
            Group::Directories => "directories",
        }
    }

    /// What it is, in a sentence, for someone who sees the group for the first time.
    pub fn about(self) -> &'static str {
        match self {
            Group::Cron => "Jobs cron runs on a schedule. moi's daemon runs the checks, backups and snapshots now.",
            Group::Units => {
                "systemd timers, path units and one-off services somebody wrote. moi starts the stacks, applies the firewall and repairs what its heal rules name."
            }
            Group::Scripts => "Scripts no package owns, with the files only they use.",
            Group::FirewallTools => "moi's rules are in force, so these would only load a second set of rules at boot.",
            Group::Monitors => "Monitors in Uptime Kuma that moi did not make and whose target is gone.",
            Group::Docker => "Images no container or service uses, networks nothing is on, and the build cache.",
            Group::Services => {
                "Long-running services somebody wrote. They may be doing something you need: kept unless you say otherwise."
            }
            Group::Containers => {
                "Containers that are not running and belong to no compose project or swarm service. Their data goes with them."
            }
            Group::Volumes => "Volumes no container or service uses. Deleting one deletes what is in it.",
            Group::Instances => "Incus instances that are not the devbox VM. Deleting one deletes its disk.",
            Group::Directories => {
                "Directories in /opt, /srv and /var/lib that no package, workload or tool of moi's owns."
            }
        }
    }

    /// Selected for removal unless the owner says otherwise.
    pub fn remove_by_default(self) -> bool {
        matches!(
            self,
            Group::Cron | Group::Units | Group::Scripts | Group::FirewallTools | Group::Monitors | Group::Docker
        )
    }

    /// Data: nothing is kept of it, so removing needs the group's name typed and a backup that works.
    pub fn data(self) -> bool {
        matches!(self, Group::Containers | Group::Volumes | Group::Instances | Group::Directories)
    }
}

/// How an item is taken away.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Removal {
    /// Stop and disable `units`, then delete `paths` (copied into the archive first).
    Files {
        units: Vec<String>,
        paths: Vec<String>,
    },
    /// One line of a user's crontab.
    CronLine {
        file: String,
        line: String,
    },
    /// Stop and disable the units of a tool a package owns; delete the `paths` no package owns.
    Disable {
        units: Vec<String>,
        paths: Vec<String>,
    },
    Monitor {
        name: String,
    },
    Image {
        id: String,
    },
    Network {
        id: String,
    },
    BuildCache,
    Container {
        id: String,
    },
    Volume {
        name: String,
    },
    Instance {
        name: String,
    },
    /// A directory and everything in it. Nothing of it is kept.
    Tree {
        path: String,
    },
}

/// One thing that is offered for removal.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Foreign {
    pub group: Group,
    /// What `[server] keep` holds when the owner keeps it: a path, or `kind:name`.
    pub key: String,
    /// What starts it, or what it is, in a few words.
    pub starts: String,
    pub size: u64,
    /// When it last ran, where the machine knows.
    pub last_run: Option<String>,
    pub removal: Removal,
}

impl Foreign {
    /// The files whose contents can be looked at.
    pub fn files(&self) -> Vec<&str> {
        match &self.removal {
            Removal::Files { paths, .. } | Removal::Disable { paths, .. } => paths.iter().map(String::as_str).collect(),
            Removal::CronLine { file, .. } => vec![file.as_str()],
            _ => Vec::new(),
        }
    }
}

const UNIT_DIR: &str = "/etc/systemd/system";
const SCRIPT_DIRS: [&str; 3] = ["/opt/scripts", "/usr/local/bin", "/usr/local/sbin"];
/// Directories under `/var/lib` and `/opt` that the system or its tools make, whatever a package
/// list says about them.
const SYSTEM_DIRS: [&str; 40] = [
    "/opt/containerd",
    "/opt/scripts",
    "/var/lib/apt",
    "/var/lib/aptitude",
    "/var/lib/dpkg",
    "/var/lib/rpm",
    "/var/lib/dnf",
    "/var/lib/systemd",
    "/var/lib/docker",
    "/var/lib/containerd",
    "/var/lib/incus",
    "/var/lib/lxcfs",
    "/var/lib/snapd",
    "/var/lib/cloud",
    "/var/lib/private",
    "/var/lib/misc",
    "/var/lib/dbus",
    "/var/lib/polkit-1",
    "/var/lib/PackageKit",
    "/var/lib/logrotate",
    "/var/lib/sudo",
    "/var/lib/ubuntu-release-upgrader",
    "/var/lib/update-notifier",
    "/var/lib/update-manager",
    "/var/lib/ucf",
    "/var/lib/pam",
    "/var/lib/python",
    "/var/lib/man-db",
    "/var/lib/command-not-found",
    "/var/lib/grub",
    "/var/lib/initramfs-tools",
    "/var/lib/os-prober",
    "/var/lib/plymouth",
    "/var/lib/usbutils",
    "/var/lib/vim",
    "/var/lib/xfsprogs",
    "/var/lib/shim-signed",
    "/var/lib/fwupd",
    "/var/lib/tpm",
    "/var/lib/git",
];

/// What packages own, as far as it can be read: every path in dpkg's lists; with rpm, asked per path.
struct Packages<'h> {
    host: &'h dyn Host,
    dpkg: BTreeSet<String>,
    names: BTreeSet<String>,
    rpm: bool,
}

impl<'h> Packages<'h> {
    fn read(host: &'h dyn Host) -> Self {
        let info = Path::new("/var/lib/dpkg/info");
        let mut dpkg = BTreeSet::new();
        let mut names = BTreeSet::new();
        for file in host.read_dir(info).unwrap_or_default() {
            let Some(name) = file.strip_suffix(".list") else { continue };
            names.insert(name.split(':').next().unwrap_or(name).to_string());
            dpkg.extend(host.read_to_string(&info.join(&file)).unwrap_or_default().lines().map(str::to_string));
        }
        let rpm = dpkg.is_empty() && host.exists(Path::new("/var/lib/rpm"));
        Self { host, dpkg, names, rpm }
    }

    fn owns(&self, path: &str) -> bool {
        self.dpkg.contains(path) || (self.rpm && run_tool(self.host, "rpm", &["-qf", path]).is_some())
    }

    /// A directory under `/var/lib` named after an installed package is that package's state.
    fn state_of_a_package(&self, dir: &str) -> bool {
        let name = dir.rsplit('/').next().unwrap_or_default().to_lowercase();
        self.names.iter().any(|package| *package == name || package.starts_with(&format!("{name}-")))
    }
}

/// moi's, devbox's and the connector's: never listed.
fn mine(path: &str, config: &Config) -> bool {
    let dirs =
        ["/etc/moi", "/etc/devbox", "/var/lib/devbox", "/usr/local/lib/devbox", "/var/lib/moi", &config.state.dir];
    let files = ["/usr/bin/moi", "/usr/local/bin/moi", "/usr/bin/devbox", "/usr/local/bin/devbox"];
    let name = path.rsplit('/').next().unwrap_or_default();
    dirs.iter().any(|dir| crate::backup::under(path, dir))
        || files.contains(&path)
        || (path.starts_with(UNIT_DIR)
            && ["moi.", "moi-", "devbox-", "cloudflared"].iter().any(|prefix| name.starts_with(prefix)))
}

fn regular(host: &dyn Host, path: &Path) -> bool {
    host.symlink_metadata(path).is_ok_and(|m| m.kind == FileKind::File)
}

fn size(host: &dyn Host, path: &str) -> u64 {
    host.symlink_metadata(Path::new(path)).map_or(0, |m| m.size)
}

/// The value of `Key=` in a unit, the last one set.
fn unit_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().filter_map(|l| l.trim().strip_prefix(key)?.strip_prefix('=')).map(str::trim).next_back()
}

/// The files in the script directories that `text` names.
fn scripts_named(host: &dyn Host, text: &str) -> Vec<String> {
    let mut found = Vec::new();
    for word in text.split(|c: char| c.is_whitespace() || matches!(c, '"' | '\'' | ';' | '=' | '(' | ')')) {
        let word = word.trim_start_matches(['-', '@', '+', '!']);
        if SCRIPT_DIRS.iter().any(|dir| word.starts_with(&format!("{dir}/")))
            && regular(host, Path::new(word))
            && !found.iter().any(|f| f == word)
        {
            found.push(word.to_string());
        }
    }
    found
}

/// When timers last ran, by unit name (`systemctl list-timers --all`).
fn last_runs(host: &dyn Host) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in run_tool(host, "systemctl", &["list-timers", "--all", "--no-pager"]).unwrap_or_default().lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(at) = words.iter().position(|w| w.ends_with(".timer")) else { continue };
        // NEXT is four words and LEFT two, or `n/a` each; LAST follows
        let last: Vec<&str> = words[..at].iter().rev().skip(2).take(4).rev().copied().collect();
        if last.len() == 4 && last[1].contains('-') {
            out.insert(words[at].to_string(), last[..3].join(" "));
        }
    }
    out
}

/// What is on this server that is none of moi's, the system's or a workload's, and not kept.
pub fn inventory(host: &Arc<dyn Host>, config: &Config, state: &StateDir) -> Vec<Foreign> {
    let h = host.as_ref();
    let packages = Packages::read(h);
    let kept = |key: &str| config.server.keep.iter().any(|k| k == key);
    let skip = |path: &str| mine(path, config) || packages.owns(path);
    let mut out: Vec<Foreign> = Vec::new();
    // scripts that something listed (or kept) starts go with it, not on their own
    let mut claimed: BTreeSet<String> = BTreeSet::new();

    // ---- systemd units somebody wrote
    let mut units: BTreeMap<String, String> = BTreeMap::new();
    for name in h.read_dir(Path::new(UNIT_DIR)).unwrap_or_default() {
        let path = format!("{UNIT_DIR}/{name}");
        let kind = name.rsplit('.').next().unwrap_or_default();
        if !matches!(kind, "service" | "timer" | "path") || !regular(h, Path::new(&path)) || skip(&path) {
            continue;
        }
        units.insert(name, h.read_to_string(Path::new(&path)).unwrap_or_default());
    }
    let last = last_runs(h);
    let mut taken: BTreeSet<String> = BTreeSet::new();
    let mut unit_items: Vec<Foreign> = Vec::new();
    for (name, text) in units.iter().filter(|(name, _)| !name.ends_with(".service")) {
        let stem = name.rsplit_once('.').map_or(name.as_str(), |(stem, _)| stem);
        let service = unit_value(text, "Unit").map_or_else(|| format!("{stem}.service"), str::to_string);
        let mut paths = vec![format!("{UNIT_DIR}/{name}")];
        let mut names = vec![name.clone()];
        if let Some(body) = units.get(&service) {
            paths.push(format!("{UNIT_DIR}/{service}"));
            names.push(service.clone());
            paths.extend(scripts_named(h, body));
            taken.insert(service.clone());
        }
        let starts = if name.ends_with(".timer") {
            ["OnCalendar", "OnBootSec", "OnStartupSec", "OnUnitActiveSec"]
                .iter()
                .find_map(|key| unit_value(text, key).map(|value| format!("timer, {key}={value}")))
                .unwrap_or_else(|| "timer".to_string())
        } else {
            ["PathChanged", "PathModified", "PathExists"]
                .iter()
                .find_map(|key| unit_value(text, key).map(|value| format!("when {value} changes")))
                .unwrap_or_else(|| "path unit".to_string())
        };
        unit_items.push(Foreign {
            group: Group::Units,
            key: paths[0].clone(),
            starts,
            size: paths.iter().map(|p| size(h, p)).sum(),
            last_run: last.get(name).cloned(),
            removal: Removal::Files { units: names, paths },
        });
    }
    for (name, text) in units.iter().filter(|(name, _)| name.ends_with(".service") && !taken.contains(*name)) {
        let path = format!("{UNIT_DIR}/{name}");
        let once = unit_value(text, "Type") == Some("oneshot");
        let boots = unit_value(text, "WantedBy").is_some();
        let mut paths = vec![path.clone()];
        paths.extend(scripts_named(h, text));
        unit_items.push(Foreign {
            group: if once { Group::Units } else { Group::Services },
            key: path,
            starts: match (once, boots) {
                (true, true) => "once at boot".to_string(),
                (false, true) => "at boot, keeps running".to_string(),
                (_, false) => "by hand, or by another unit".to_string(),
            },
            size: paths.iter().map(|p| size(h, p)).sum(),
            last_run: None,
            removal: Removal::Files { units: vec![name.clone()], paths },
        });
    }
    for item in unit_items {
        if let Removal::Files { paths, .. } = &item.removal {
            claimed.extend(paths.iter().skip(1).cloned());
        }
        if !kept(&item.key) {
            out.push(item);
        }
    }

    // ---- cron
    for dir in ["/etc/cron.d", "/etc/cron.hourly", "/etc/cron.daily", "/etc/cron.weekly", "/etc/cron.monthly"] {
        for name in h.read_dir(Path::new(dir)).unwrap_or_default() {
            let path = format!("{dir}/{name}");
            if name.starts_with('.') || !regular(h, Path::new(&path)) || skip(&path) {
                continue;
            }
            let text = h.read_to_string(Path::new(&path)).unwrap_or_default();
            let schedule = text
                .lines()
                .map(str::trim)
                .find(|l| !l.is_empty() && !l.starts_with('#') && l.split_whitespace().count() > 5)
                .map(|l| l.split_whitespace().take(5).collect::<Vec<_>>().join(" "));
            let mut paths = vec![path.clone()];
            paths.extend(scripts_named(h, &text));
            claimed.extend(paths.iter().skip(1).cloned());
            if kept(&path) {
                continue;
            }
            out.push(Foreign {
                group: Group::Cron,
                key: path,
                starts: schedule.map_or_else(|| format!("cron, {}", &dir[10..]), |s| format!("cron, {s}")),
                size: paths.iter().map(|p| size(h, p)).sum(),
                last_run: None,
                removal: Removal::Files { units: Vec::new(), paths },
            });
        }
    }
    for dir in ["/var/spool/cron/crontabs", "/var/spool/cron"] {
        for user in h.read_dir(Path::new(dir)).unwrap_or_default() {
            let file = format!("{dir}/{user}");
            if !regular(h, Path::new(&file)) {
                continue;
            }
            for line in h.read_to_string(Path::new(&file)).unwrap_or_default().lines() {
                let trimmed = line.trim();
                let job = !trimmed.is_empty()
                    && !trimmed.starts_with('#')
                    && (trimmed.starts_with('@') || trimmed.split_whitespace().count() > 5);
                let key = format!("crontab:{user}:{trimmed}");
                if !job || kept(&key) {
                    continue;
                }
                let words = if trimmed.starts_with('@') { 1 } else { 5 };
                out.push(Foreign {
                    group: Group::Cron,
                    key,
                    starts: format!(
                        "{user}'s crontab, {}",
                        trimmed.split_whitespace().take(words).collect::<Vec<_>>().join(" ")
                    ),
                    size: line.len() as u64,
                    last_run: None,
                    removal: Removal::CronLine { file: file.clone(), line: line.to_string() },
                });
            }
        }
    }

    // ---- scripts nothing above starts
    for dir in SCRIPT_DIRS {
        for name in h.read_dir(Path::new(dir)).unwrap_or_default() {
            let path = format!("{dir}/{name}");
            if !regular(h, Path::new(&path)) || skip(&path) || claimed.contains(&path) || kept(&path) {
                continue;
            }
            // a program in /usr/local that is not a script is a tool somebody installed
            let script = dir == "/opt/scripts"
                || h.open(Path::new(&path)).is_ok_and(|mut file| {
                    let mut start = [0u8; 2];
                    std::io::Read::read_exact(&mut file, &mut start).is_ok() && &start == b"#!"
                });
            if script {
                out.push(Foreign {
                    group: Group::Scripts,
                    key: path.clone(),
                    starts: "nothing starts it".to_string(),
                    size: size(h, &path),
                    last_run: None,
                    removal: Removal::Files { units: Vec::new(), paths: vec![path] },
                });
            }
        }
    }

    // ---- another tool that loads firewall rules, once moi's are in force
    if config.firewall.manage && firewall_in_force(h, config, state) {
        let enabled = |unit: &str| {
            ["multi-user.target.wants", "sysinit.target.wants", "basic.target.wants"]
                .iter()
                .any(|wants| h.symlink_metadata(Path::new(&format!("{UNIT_DIR}/{wants}/{unit}"))).is_ok())
        };
        let saved: Vec<String> = ["/etc/iptables/rules.v4", "/etc/iptables/rules.v6"]
            .iter()
            .filter(|p| regular(h, Path::new(p)) && !packages.owns(p))
            .map(ToString::to_string)
            .collect();
        let tools: [(&str, &[&str], bool, Vec<String>); 3] = [
            (
                "ufw",
                &["ufw.service"],
                h.read_to_string(Path::new("/etc/ufw/ufw.conf")).is_ok_and(|t| t.contains("ENABLED=yes")),
                Vec::new(),
            ),
            ("firewalld", &["firewalld.service"], enabled("firewalld.service"), Vec::new()),
            (
                "iptables-persistent",
                &["netfilter-persistent.service"],
                enabled("netfilter-persistent.service") || !saved.is_empty(),
                saved.clone(),
            ),
        ];
        for (name, units, there, paths) in tools {
            let key = format!("firewall-tool:{name}");
            if there && !kept(&key) {
                out.push(Foreign {
                    group: Group::FirewallTools,
                    key,
                    starts: "at boot".to_string(),
                    size: paths.iter().map(|p| size(h, p)).sum(),
                    last_run: None,
                    removal: Removal::Disable { units: units.iter().map(ToString::to_string).collect(), paths },
                });
            }
        }
    }

    // ---- Kuma monitors whose target is gone
    if config.monitors.kuma.enabled
        && let Ok(db) = state.open_db(h)
    {
        let docker = Docker::new(Arc::clone(host));
        let options = crate::monitors::Options { orphans: crate::monitors::Orphans::Name, ..Default::default() };
        let plan = crate::monitors::local_inventory(h, config, &docker)
            .and_then(|inv| crate::monitors::plan_for(h, config, &docker, state, &db, &inv, options));
        for step in plan.iter().flat_map(crate::monitors::Plan::orphans) {
            let key = format!("monitor:{}", step.monitor);
            if !kept(&key) {
                out.push(Foreign {
                    group: Group::Monitors,
                    key,
                    starts: format!("{}: {}", step.kind, step.detail),
                    size: 0,
                    last_run: None,
                    removal: Removal::Monitor { name: step.monitor.clone() },
                });
            }
        }
    }

    docker_items(host, &kept, &mut out);

    // ---- Incus instances that are not devbox's
    let devbox = h
        .read_to_string(Path::new(crate::devbox::CONFIG))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .map(|config| config.get("instance").and_then(toml::Value::as_str).unwrap_or("devbox").to_string());
    for name in run_tool(h, "incus", &["list", "-c", "n", "-f", "csv"]).unwrap_or_default().lines() {
        let name = name.trim();
        let key = format!("instance:{name}");
        if name.is_empty() || devbox.as_deref() == Some(name) || kept(&key) {
            continue;
        }
        out.push(Foreign {
            group: Group::Instances,
            key,
            starts: "an Incus instance".to_string(),
            size: 0,
            last_run: None,
            removal: Removal::Instance { name: name.to_string() },
        });
    }

    // ---- directories nobody owns
    let workload = workload_paths(host);
    let backups: Vec<&str> = config.backup.local_dir.as_deref().into_iter().collect();
    for root in ["/opt", "/srv", "/var/lib"] {
        for name in h.read_dir(Path::new(root)).unwrap_or_default() {
            let path = format!("{root}/{name}");
            if !h.symlink_metadata(Path::new(&path)).is_ok_and(|m| m.kind == FileKind::Dir)
                || skip(&path)
                || kept(&path)
                || SYSTEM_DIRS.contains(&path.as_str())
                || (root == "/var/lib" && packages.state_of_a_package(&path))
                || workload.iter().any(|w| crate::backup::under(w, &path) || crate::backup::under(&path, w))
                || backups.iter().any(|b| crate::backup::under(b, &path) || crate::backup::under(&path, b))
            {
                continue;
            }
            out.push(Foreign {
                group: Group::Directories,
                key: path.clone(),
                starts: "a directory no package or workload owns".to_string(),
                size: crate::backup::run::tree_size(h, Path::new(&path)),
                last_run: None,
                removal: Removal::Tree { path },
            });
        }
    }

    out.sort_by(|a, b| (a.group, &a.key).cmp(&(b.group, &b.key)));
    out
}

/// Whether both families are as moi applied them (or have no tool): only then is another tool's
/// rule loader redundant.
fn firewall_in_force(host: &dyn Host, config: &Config, state: &StateDir) -> bool {
    use crate::firewall::{Family, State};
    let Ok(db) = state.open_db(host) else { return false };
    [Family::V4, Family::V6].into_iter().all(|family| {
        matches!(crate::firewall::state(host, config, &db, family), Ok(State::InSync | State::Unavailable))
    }) && matches!(crate::firewall::state(host, config, &db, Family::V4), Ok(State::InSync))
}

/// Where the workloads keep their files: compose project directories and bind-mount sources.
fn workload_paths(host: &Arc<dyn Host>) -> Vec<String> {
    let docker = Docker::new(Arc::clone(host));
    let mut paths: BTreeSet<String> = BTreeSet::new();
    for container in docker.containers_inspect().unwrap_or_default() {
        if let Some(dir) = container["Config"]["Labels"]["com.docker.compose.project.working_dir"].as_str() {
            paths.insert(dir.to_string());
        }
        for mount in container["Mounts"].as_array().into_iter().flatten() {
            if mount["Type"] == "bind"
                && let Some(source) = mount["Source"].as_str().filter(|s| s.matches('/').count() >= 2)
            {
                paths.insert(source.to_string());
            }
        }
    }
    for service in docker.services().unwrap_or_default() {
        for mount in service["Spec"]["TaskTemplate"]["ContainerSpec"]["Mounts"].as_array().into_iter().flatten() {
            if mount["Type"] == "bind"
                && let Some(source) = mount["Source"].as_str().filter(|s| s.matches('/').count() >= 2)
            {
                paths.insert(source.to_string());
            }
        }
    }
    paths.into_iter().collect()
}

/// An image reference without its digest and with its tag (`nginx` is `nginx:latest`).
fn image_name(reference: &str) -> String {
    let name = reference.split('@').next().unwrap_or_default();
    if name.rsplit('/').next().unwrap_or_default().contains(':') { name.to_string() } else { format!("{name}:latest") }
}

/// Docker's part: images, networks and the build cache nothing uses; stopped containers and unused
/// volumes that belong to no compose project and no swarm service. A swarm service counts at any
/// replica count: scaled to zero is not unused, and its image may exist nowhere else.
fn docker_items(host: &Arc<dyn Host>, kept: &dyn Fn(&str) -> bool, out: &mut Vec<Foreign>) {
    let docker = Docker::new(Arc::clone(host));
    if !docker.ping() {
        return;
    }
    let containers = docker.containers_inspect().unwrap_or_default();
    let services = docker.services().unwrap_or_default();
    let label = |value: &Value, name: &str| value[name].as_str().is_some_and(|v| !v.is_empty());

    let mut used_images: BTreeSet<String> = BTreeSet::new();
    let mut used_names: BTreeSet<String> = BTreeSet::new();
    let mut used_networks: BTreeSet<String> = BTreeSet::new();
    let mut used_volumes: BTreeSet<String> = BTreeSet::new();
    for container in &containers {
        used_images.extend(container["Image"].as_str().map(str::to_string));
        used_names.extend(container["Config"]["Image"].as_str().map(image_name));
        for (name, network) in container["NetworkSettings"]["Networks"].as_object().into_iter().flatten() {
            used_networks.insert(name.clone());
            used_networks.extend(network["NetworkID"].as_str().map(str::to_string));
        }
        for mount in container["Mounts"].as_array().into_iter().flatten() {
            used_volumes.extend(mount["Name"].as_str().map(str::to_string));
        }
    }
    for service in &services {
        let task = &service["Spec"]["TaskTemplate"];
        if let Some(image) = task["ContainerSpec"]["Image"].as_str() {
            used_names.insert(image_name(image));
            used_images.extend(image.split_once('@').map(|(_, digest)| digest.to_string()));
        }
        for network in task["Networks"].as_array().into_iter().flatten() {
            used_networks.extend(network["Target"].as_str().map(str::to_string));
        }
        for mount in task["ContainerSpec"]["Mounts"].as_array().into_iter().flatten() {
            used_volumes.extend(mount["Source"].as_str().map(str::to_string));
        }
    }

    for image in docker.images().unwrap_or_default() {
        let id = image["Id"].as_str().unwrap_or_default().to_string();
        let tags: Vec<String> =
            image["RepoTags"].as_array().into_iter().flatten().filter_map(Value::as_str).map(image_name).collect();
        let digests = image["RepoDigests"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let used = used_images.contains(&id)
            || tags.iter().any(|tag| used_names.contains(tag))
            || digests.clone().any(|d| d.split_once('@').is_some_and(|(_, digest)| used_images.contains(digest)))
            || image["Containers"].as_i64().is_some_and(|n| n > 0);
        let title = tags.first().cloned().unwrap_or_else(|| id.chars().take(19).collect());
        let key = format!("image:{title}");
        if !used && !id.is_empty() && !kept(&key) {
            out.push(Foreign {
                group: Group::Docker,
                key,
                starts: "an image no container or service uses".to_string(),
                size: image["Size"].as_u64().unwrap_or(0),
                last_run: None,
                removal: Removal::Image { id },
            });
        }
    }
    for network in docker.networks().unwrap_or_default() {
        let name = network["Name"].as_str().unwrap_or_default().to_string();
        let id = network["Id"].as_str().unwrap_or_default().to_string();
        let labels = &network["Labels"];
        let builtin = ["bridge", "host", "none", "ingress", "docker_gwbridge"].contains(&name.as_str());
        let workload = label(labels, "com.docker.compose.project") || label(labels, "com.docker.stack.namespace");
        let key = format!("network:{name}");
        if builtin || workload || used_networks.contains(&name) || used_networks.contains(&id) || kept(&key) {
            continue;
        }
        out.push(Foreign {
            group: Group::Docker,
            key,
            starts: "a network nothing is on".to_string(),
            size: 0,
            last_run: None,
            removal: Removal::Network { id },
        });
    }
    let cache = docker.build_cache().unwrap_or(0);
    if cache > 0 && !kept("docker:build-cache") {
        out.push(Foreign {
            group: Group::Docker,
            key: "docker:build-cache".to_string(),
            starts: "what image builds left behind".to_string(),
            size: cache,
            last_run: None,
            removal: Removal::BuildCache,
        });
    }
    for container in &containers {
        let labels = &container["Config"]["Labels"];
        let name = container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
        let key = format!("container:{name}");
        if container["State"]["Running"] == true
            || container["State"]["Restarting"] == true
            || label(labels, "com.docker.compose.project")
            || label(labels, "com.docker.swarm.service.name")
            || kept(&key)
        {
            continue;
        }
        out.push(Foreign {
            group: Group::Containers,
            key,
            starts: format!(
                "stopped since {}, image {}",
                container["State"]["FinishedAt"].as_str().unwrap_or("?").chars().take(10).collect::<String>(),
                container["Config"]["Image"].as_str().unwrap_or("?")
            ),
            size: 0,
            last_run: None,
            removal: Removal::Container { id: container["Id"].as_str().unwrap_or_default().to_string() },
        });
    }
    for volume in docker.volumes().unwrap_or_default() {
        let name = volume["Name"].as_str().unwrap_or_default().to_string();
        let labels = &volume["Labels"];
        let key = format!("volume:{name}");
        if name.is_empty()
            || used_volumes.contains(&name)
            || label(labels, "com.docker.compose.project")
            || label(labels, "com.docker.stack.namespace")
            || kept(&key)
        {
            continue;
        }
        let dir = volume["Mountpoint"].as_str().map(PathBuf::from);
        out.push(Foreign {
            group: Group::Volumes,
            key,
            starts: "a volume no container or service uses".to_string(),
            size: dir.map_or(0, |dir| crate::backup::run::tree_size(host.as_ref(), &dir)),
            last_run: None,
            removal: Removal::Volume { name },
        });
    }
}
