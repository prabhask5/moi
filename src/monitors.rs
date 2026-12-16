//! Uptime Kuma: the monitors moi makes, keeps in sync and cleans up, and the questions it asks about
//! the ones it did not make (ARCHITECTURE.md § Monitors).

pub mod absent;
pub mod alerts;
pub mod apply;
pub mod install;
pub mod inventory;
pub mod kuma;
pub mod names;
pub mod page;
pub mod sender;
pub mod socket;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use absent::Absence;
pub use inventory::{Inventory, KumaMonitor, Whose};

use crate::config::Config;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{self, Host};
use crate::state::StateDir;
use crate::state::db::Db;

/// The tag on every monitor of moi's. With the description it is what makes a monitor moi's.
pub const TAG: &str = "moi";
/// The tag on a monitor the owner keeps: moi never changes it and makes none for what it checks.
pub const MANUAL_TAG: &str = "manual";

/// The owner of the push monitor `devbox update` reports to.
pub const DEVBOX_UPDATES: &str = "devbox:updates";
/// The owner of the push monitor the daemon's `devbox:dns` job reports to.
pub const DEVBOX_DNS: &str = "devbox:dns";
const ADGUARD: &str = "adguard:dns";
/// The owner of the monitor that pings healthchecks.io: the watchdog moi makes (ARCHITECTURE.md § Alerts).
pub const WATCHDOG: &str = "watchdog";
/// The swarm services whose monitor follows the running task (ARCHITECTURE.md § Monitors, "Dokploy").
const SERVICES: [&str; 2] = ["dokploy", "dokploy-postgres"];

/// The services check's word on the swarm services moi watches ([`SERVICES`]), to their push
/// monitors: up while every task it wants runs.
pub fn push_services(cx: &crate::checks::Cx, services: &[(String, Option<(u64, u64)>)]) {
    let Ok(db) = cx.state.open_db(cx.host.as_ref()) else { return };
    for name in SERVICES {
        let Some((_, counts)) = services.iter().find(|(service, _)| service == name) else { continue };
        let (status, message) = match counts {
            Some((running, wanted)) if running == wanted && *wanted > 0 => {
                ("up", format!("swarm {running}/{wanted} running"))
            }
            Some((running, wanted)) => ("down", format!("swarm {running}/{wanted} running")),
            None => ("up", "running (Docker does not count its tasks)".to_string()),
        };
        let _ = push(&cx.host, &cx.config, &db, &format!("service:{name}"), status, &message);
    }
}

/// The description of a monitor of moi's: the owner key in it is how moi finds the monitor again.
pub fn description(owner: &str) -> String {
    format!("Managed by moi ({owner})")
}

/// The owner key in a monitor's description, whoever the monitor belongs to.
pub fn owner_key(description: &str) -> Option<&str> {
    let key = description.trim().strip_prefix("Managed by moi (")?.strip_suffix(')')?;
    (!key.is_empty()).then_some(key)
}

/// The monitors the configured checks report to, as `(check, monitor)`: the built-in ones to moi's
/// fixed names, a custom one to the name its owner gave it (`None`: to none).
pub fn check_monitors(config: &Config) -> Vec<(String, Option<String>)> {
    let mut out: Vec<(String, Option<String>)> =
        crate::checks::enabled(config).iter().map(|c| (c.name(), c.monitor(config))).collect();
    if config.backup.enabled {
        out.push(("backup".to_string(), check_monitor(config, "backup")));
    }
    out
}

/// The names moi gives: fixed, and not the owner's to set.
const NAMES: [(&str, &str); 14] = [
    ("check:resources", "Server Resources"),
    ("check:storage", "Server Storage"),
    ("check:services", "Server Internal Services"),
    ("check:backup", "Server Backup"),
    ("backup:drill", "Server Backup Drill"),
    ("freshness:snapshot", "Server Snapshot"),
    ("check:ssh", "SSH Tunnel"),
    ("devbox", "Devbox"),
    (DEVBOX_UPDATES, "Devbox Updates"),
    (DEVBOX_DNS, "Devbox DNS Record"),
    (ADGUARD, "AdGuard DNS"),
    (WATCHDOG, "Server Watchdog: Healthchecks.io"),
    ("service:dokploy", "Docker: Dokploy"),
    ("service:dokploy-postgres", "Docker: Dokploy Postgres"),
];

/// The owner key of a monitor as the snapshot describes it (`monitoring/kuma-monitors.json`), when it
/// is moi's: the tag, the description, and no `manual`.
pub fn owner_in_snapshot(monitor: &serde_json::Value) -> Option<&str> {
    let tagged = |tag: &str| monitor["tags"].as_array().is_some_and(|tags| tags.iter().any(|t| t == tag));
    monitor["description"].as_str().and_then(owner_key).filter(|_| tagged(TAG) && !tagged(MANUAL_TAG))
}

/// The name of the monitor of this owner key, when it is one moi names.
pub fn fixed_name(owner: &str) -> Option<&'static str> {
    NAMES.iter().find(|(key, _)| *key == owner).map(|(_, name)| *name)
}

/// Whether a name is one of moi's own: the owner cannot give it to a monitor of theirs.
pub fn is_fixed_name(name: &str) -> bool {
    NAMES.iter().any(|(_, fixed)| *fixed == name)
}

/// The monitor a built-in check reports to: there is one whenever Uptime Kuma is configured.
pub fn check_monitor(config: &Config, check: &str) -> Option<String> {
    fixed_name(&format!("check:{check}")).filter(|_| config.monitors.kuma.enabled).map(str::to_string)
}

/// Words written in capitals, whatever case a container's name has them in.
const WORDS: [&str; 6] = ["DB", "DNS", "DDNS", "API", "UI", "VPN"];

/// `uptime-kuma` → `Uptime Kuma`, `supabase-db` → `Supabase DB`, `bookorbit-db` → `BookOrbit DB`: each
/// word with a capital, except the words written in capitals ([`WORDS`]) and the names of known apps
/// of one word, which are written as the app writes them.
pub fn capital_case(name: &str) -> String {
    name.split(['-', '_', '.', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            if let Some(known) = WORDS.iter().find(|w| w.eq_ignore_ascii_case(word)) {
                return (*known).to_string();
            }
            let app =
                crate::apps::APPS.iter().find(|a| !a.name.contains([' ', '-']) && a.name.eq_ignore_ascii_case(word));
            if let Some(app) = app {
                return app.name.to_string();
            }
            let mut letters = word.chars();
            letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
}

/// Whether two names of monitors would be taken for one: equal when capitals and spaces are ignored
/// ("Cloudflare Ddns" and "Cloudflare DDNS").
pub fn same_name(a: &str, b: &str) -> bool {
    let squeeze =
        |name: &str| name.chars().filter(|c| !c.is_whitespace()).flat_map(char::to_lowercase).collect::<String>();
    squeeze(a) == squeeze(b)
}

fn taken(name: &str, out: &[Desired]) -> bool {
    out.iter().any(|d| same_name(&d.name, name))
}

/// The name of a container's monitor: `Docker: <App>`; where that would be taken for another of moi's,
/// after the container (`Docker: Cloudflare DDNS container`), and last its name as Docker has it.
fn container_title(app: &str, container: &str, out: &[Desired]) -> String {
    [format!("Docker: {app}"), format!("Docker: {} container", capital_case(container)), format!("Docker: {container}")]
        .into_iter()
        .find(|title| !taken(title, out))
        .unwrap_or_else(|| format!("Docker: {container}"))
}

/// The name of a public name's monitor: its first part in capital case (`media-requests.example.com`
/// → "Media Requests"); where that would be taken for another of moi's, the next part is added, and
/// last the whole name.
pub fn public_title(name: &str, out: &[Desired]) -> String {
    let parts: Vec<&str> = name.split('.').collect();
    (1..parts.len())
        .map(|n| capital_case(&parts[..n].join(" ")))
        .find(|title| !taken(title, out))
        .unwrap_or_else(|| name.to_string())
}

/// Letters and digits of `name`, in small letters: `AdGuard Home` and `adguardhome` are the same.
fn plain(name: &str) -> String {
    name.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_lowercase()).collect()
}

/// Whether a container is called after the app it runs: its name is the app's, its short name on the
/// LAN, or the last part of its image.
fn called_after(container: &str, app: &crate::apps::App, image: &str) -> bool {
    let name = plain(container);
    let last = crate::apps::repository(image).rsplit('/').next().unwrap_or_default();
    name == plain(app.name) || app.lan.is_some_and(|lan| name == plain(lan)) || name == plain(last)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Push,
    Docker,
    /// Kuma asks a URL itself (devbox's health endpoint).
    Http,
    /// Kuma asks a DNS server for a name.
    Dns,
    /// Kuma asks a URL and looks for a word in the answer.
    Keyword,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Push => "push",
            Kind::Docker => "docker",
            Kind::Http => "http",
            Kind::Dns => "dns",
            Kind::Keyword => "keyword",
        }
    }
}

/// A monitor moi wants to exist, with every setting moi keeps right on it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Desired {
    /// What it is for: `check:resources`, `container:jellyfin`. It stands in the monitor's description.
    pub owner: String,
    pub name: String,
    /// moi's own name for it, where the owner gave it another (`name`).
    #[serde(skip)]
    pub default: Option<String>,
    pub kind: Kind,
    /// Seconds between checks, or between expected pushes.
    pub interval: u64,
    pub retries: u64,
    /// For docker monitors. `None` for a service without a running task: nothing to follow now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub container: Option<String>,
    /// For http monitors: what Kuma asks.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// For dns monitors: the name asked for, and the server asked (port 53, an A record).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub hostname: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dns_server: Option<String>,
    /// For the monitor of a public name: how it is asked.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub web: Option<Web>,
}

/// How Kuma asks a public name of moi's: again after `retry` seconds when it failed, `timeout`
/// seconds for an answer, success is 200–299, the certificate's expiry is watched, and where the
/// app's answer is known it must hold `keyword`.
#[derive(Clone, PartialEq, Eq, Serialize)]
pub struct Web {
    pub retry: u64,
    pub timeout: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
    /// The headers it sends, as Kuma keeps them (JSON): the key the app publishes, read from the app at
    /// this sync (ARCHITECTURE.md § Routes, Keys an app publishes). Never serialized nor printed.
    #[serde(skip)]
    pub headers: Option<String>,
    /// The names of those headers, which may be said.
    #[serde(skip)]
    pub header_names: Vec<String>,
}

// what the headers hold is never shown, not even in a debug line: only their names
impl std::fmt::Debug for Web {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Web {{ retry: {}, timeout: {}, keyword: {:?}", self.retry, self.timeout, self.keyword)?;
        if !self.header_names.is_empty() {
            write!(f, ", sends: {:?}", self.header_names)?;
        }
        write!(f, " }}")
    }
}

impl Desired {
    fn new(owner: impl Into<String>, name: impl Into<String>, kind: Kind, interval: u64, retries: u64) -> Self {
        Self {
            owner: owner.into(),
            name: name.into(),
            default: None,
            kind,
            interval,
            retries,
            container: None,
            url: None,
            hostname: None,
            dns_server: None,
            web: None,
        }
    }

    fn push(owner: &str, name: &str, interval: u64) -> Self {
        Self::new(owner, name, Kind::Push, interval, 1)
    }
}

/// The containers that get no monitor of their own, each with why: what `moi monitors list` says
/// below the monitors, as `moi route list` does for names.
pub fn left_out(config: &Config, docker: &Docker) -> Vec<(String, String)> {
    let Ok(containers) = docker.containers_inspect() else { return Vec::new() };
    let mut out: Vec<(String, String)> = containers
        .iter()
        // Dokploy's apps are Dokploy's: nothing is said of them (L and S of QA pass 3)
        .filter(|c| !crate::dokploy::deployed(c))
        .filter_map(|c| {
            let name = c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
            let service = c["Config"]["Labels"]["com.docker.swarm.service.name"].as_str().unwrap_or_default();
            // a swarm service is said once, by its own name, not once for each of its tasks
            let name = if service.is_empty() { name } else { format!("service {service}") };
            let restart = c["HostConfig"]["RestartPolicy"]["Name"].as_str().unwrap_or_default();
            let why = if !config.monitors.kuma.containers {
                "containers get no monitors: [monitors.kuma] containers is off".to_string()
            } else if !service.is_empty() {
                if SERVICES.contains(&service) {
                    return None;
                }
                "a swarm service: its tasks are replaced on every update, so moi watches none (the public name of its app has a monitor where it has one)".to_string()
            } else if matches!(restart, "" | "no") {
                "it is not set to restart when it stops, so it is not meant to run all the time (a one-off task, or one started by hand): `restart: unless-stopped` in its compose file gives it a monitor".to_string()
            } else {
                return None;
            };
            (!name.is_empty()).then_some((name, why))
        })
        .collect();
    out.sort();
    out.dedup();
    out
}

/// What moi wants monitored, and what this look could not find out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    /// In plan order.
    pub rows: Vec<Desired>,
    /// Prefixes of owner keys that could not be judged, because Docker or the machine did not answer.
    /// Monitors of such keys are left exactly as they are in this run: an error is not "gone".
    pub unjudged: Vec<&'static str>,
    /// The owner keys of the containers and services that are on this server, running or not: one that
    /// is not wanted but there is stopped, not removed.
    pub there: BTreeSet<String>,
    /// The public names whose container is there and stopped: their monitors are paused with it, never
    /// deleted, and watch again when it runs (4AL of QA pass 4: a stop of the owner's alerted for its
    /// public name).
    pub stopped: BTreeSet<String>,
}

impl Wanted {
    pub fn judged(&self, owner: &str) -> bool {
        // `container:` stands for every container; `devbox` for that key only, not `devbox:updates`
        !self.unjudged.iter().any(|key| if key.ends_with(':') { owner.starts_with(key) } else { owner == *key })
    }

    fn has(&self, owner: &str) -> bool {
        self.rows.iter().any(|d| d.owner == owner)
    }
}

/// Whether what a monitor of this owner key is for can end by itself (a container is removed), as
/// opposed to being turned off by a command or the configuration.
fn ends_by_itself(owner: &str) -> bool {
    owner.starts_with("container:") || owner.starts_with("service:") || owner == ADGUARD
}

/// What an owner key (what a monitor of moi's is for, kept in its description) stands for, in words.
pub fn what(owner: &str) -> String {
    match owner.split_once(':') {
        Some(("container", name)) => format!("the container {name}"),
        Some(("service", name)) => format!("the service {name}"),
        Some(("check", "backup")) => "the backup".to_string(),
        Some(("check", name)) => format!("the check {name}"),
        Some(("route", name)) => format!("the public name {name}"),
        _ if owner == ADGUARD => "AdGuard Home".to_string(),
        _ if owner == DEVBOX_UPDATES => "devbox's updates".to_string(),
        _ if owner == DEVBOX_DNS => "the devbox's DNS record".to_string(),
        _ if owner == WATCHDOG => "the watchdog".to_string(),
        _ if owner == "backup:drill" => "the backup drill".to_string(),
        _ if owner == "freshness:snapshot" => "the snapshot".to_string(),
        _ if owner == "boot:verify" => "the check after each boot".to_string(),
        _ if owner == "devbox" => "the devbox".to_string(),
        _ => owner.to_string(),
    }
}

/// Why moi wants a monitor of this kind, in the owner's words: the reason a new one is made.
fn wanted_for(want: &Desired) -> String {
    let owner = want.owner.as_str();
    match owner.split_once(':') {
        Some(("container", name)) => {
            format!("the container {name} is set to restart when it stops, so it should always run: this tells you when it does not")
        }
        Some(("service", name)) => format!("Dokploy's service {name} runs here: this monitor tells you when it is not running"),
        Some(("check", "backup")) => {
            "every backup reports here: without this monitor nobody hears when backups fail or stop".to_string()
        }
        Some(("check", name)) => {
            format!("the check {name} reports here: without this monitor nobody hears when it finds a problem or stops")
        }
        _ if owner == ADGUARD => {
            "AdGuard Home runs here: this monitor asks it for a name every minute and tells you when it does not answer".to_string()
        }
        _ if owner == DEVBOX_UPDATES => "every `devbox update` reports here, once a day".to_string(),
        _ if owner == DEVBOX_DNS => {
            "the daemon's job that keeps the devbox's DNS record right reports here every few minutes".to_string()
        }
        _ if owner == WATCHDOG => "you gave moi a healthchecks.io ping address: Uptime Kuma pings it every minute, and healthchecks.io tells you when the pings stop (this server or Uptime Kuma is down)".to_string(),
        _ if owner == "backup:drill" => "the weekly backup drill (a test restore) reports here".to_string(),
        _ if owner == "freshness:snapshot" => {
            "every snapshot reports here, so a server whose snapshots stopped is noticed".to_string()
        }
        _ if owner == "boot:verify" => "`moi verify` reports here after each boot".to_string(),
        _ if owner == "devbox" => "the devbox runs on this server: this monitor asks its health address".to_string(),
        _ => match &want.url {
            Some(url) => format!("{} is a public name of moi's: this monitor asks {url} from outside, as a visitor would", want.name),
            None if owner.starts_with("route:") => format!(
                "{} is a public name of moi's behind the sign-in, with no health path: the daemon asks it through the proxy every few minutes and reports here",
                what(owner)
            ),
            None => format!("moi watches {}", what(owner)),
        },
    }
}

/// What moi wants monitored (ARCHITECTURE.md § Monitors, "What moi wants").
pub fn desired(host: &dyn Host, config: &Config, docker: &Docker, db: &Db) -> Wanted {
    let kuma = &config.monitors.kuma;
    let mut wanted = Wanted::default();
    if !kuma.enabled {
        return wanted;
    }
    let out = &mut wanted.rows;
    // a check may be late by a fifth of its interval before Kuma calls it down (5 min → 360 s)
    for check in crate::checks::enabled(config) {
        if let Some(monitor) = check.monitor(config) {
            let late = check.interval(config).as_secs() * 6 / 5;
            out.push(Desired::push(&format!("check:{}", check.name()), &monitor, late));
        }
    }
    if config.backup.enabled {
        out.push(Desired::push("check:backup", "Server Backup", 25 * 3600));
        if config.backup.drill.is_some() {
            // weekly: a day's grace on top
            out.push(Desired::push("backup:drill", "Server Backup Drill", 8 * 86_400));
        }
    }
    if kuma.freshness {
        out.push(Desired::push("freshness:snapshot", "Server Snapshot", 26 * 3600));
    }
    if let Some(monitor) = &config.boot.verify_monitor {
        // pushed once per boot: no heartbeat is expected in between
        out.push(Desired::push("boot:verify", monitor, 30 * 86_400));
    }
    if crate::devbox::enabled(host, config) {
        // devbox's health endpoint: asleep is healthy there, so a sleeping VM never alerts
        match crate::devbox::health_url(host, config) {
            Some(url) => out.push(Desired { url: Some(url), ..Desired::new("devbox", "Devbox", Kind::Http, 60, 2) }),
            // devbox.toml is there and cannot be read or understood: that is no decision of the owner's,
            // so the monitor stays as it is (`moi devbox down` removes the file, and then it goes)
            None if host.exists(std::path::Path::new(crate::devbox::CONFIG)) => {
                wanted.unjudged.push("devbox");
            }
            None => {}
        }
        // every `devbox update` pushes its result here, once a day
        out.push(Desired::push(DEVBOX_UPDATES, "Devbox Updates", 26 * 3600));
        // the daemon's job runs every five minutes and may miss one run
        if config.devbox.dns != crate::config::DevboxDns::Off {
            match crate::devbox::dns::kept(db) {
                Some(_) => out.push(Desired::push(DEVBOX_DNS, "Devbox DNS Record", 600)),
                // written down, and not understood: the record may well still be moi's
                None if crate::devbox::dns::recorded(db) => wanted.unjudged.push(DEVBOX_DNS),
                None => {}
            }
        }
    }
    if let Some(ping) = &config.monitors.healthchecks.ping_url {
        // Kuma pings every minute; when the pings stop, healthchecks.io tells the owner
        out.push(Desired {
            url: Some(ping.expose().to_string()),
            ..Desired::new(WATCHDOG, "Server Watchdog: Healthchecks.io", Kind::Http, 60, 2)
        });
    }
    // every public name of moi's, asked from outside as a visitor asks it (ARCHITECTURE.md § Routes)
    // (not the address devbox's own monitor above asks already)
    let asked: Vec<String> = out.iter().filter_map(|d| d.url.clone()).collect();
    for entry in crate::routes::Book::load(db).names.iter().filter(|e| e.public) {
        // behind the sign-in without a health path, a visitor's look would see only the sign-in page:
        // the daemon's routes job, which asks the name through the proxy, reports here instead (M)
        if entry.health.is_empty() && entry.who == crate::routes::Who::Me {
            let title = public_title(&entry.name, out);
            let every = crate::routes::EVERY.as_secs() * 2;
            out.push(Desired::push(&entry.monitor(), &title, every));
            continue;
        }
        let path = if entry.health.is_empty() { "/" } else { entry.health.as_str() };
        if asked.contains(&format!("https://{}{path}", entry.name)) {
            continue;
        }
        let kind = if entry.keyword.is_some() { Kind::Keyword } else { Kind::Http };
        let title = public_title(&entry.name, out);
        // the key the app publishes, read from it now; without it the monitor asks as it is, and the
        // routes look says why
        let key = entry.key.then(|| crate::routes::Behind::of(docker, &entry.container).key().ok().flatten()).flatten();
        let (headers, header_names) = match &key {
            Some((header, key)) => (Some(serde_json::json!({ *header: key }).to_string()), vec![(*header).to_string()]),
            None => (None, Vec::new()),
        };
        out.push(Desired {
            url: Some(format!("https://{}{path}", entry.name)),
            web: Some(Web { retry: 20, timeout: 48, keyword: entry.keyword.clone(), headers, header_names }),
            ..Desired::new(entry.monitor(), title, kind, 60, 2)
        });
    }
    let containers = match docker.containers_inspect() {
        Ok(containers) => containers,
        Err(_) => {
            wanted.unjudged.extend(["container:", "service:", ADGUARD]);
            return wanted;
        }
    };
    let name_of = |c: &serde_json::Value| c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
    let label = |c: &serde_json::Value, key: &str| c["Config"]["Labels"][key].as_str().unwrap_or_default().to_string();
    wanted.there.extend(containers.iter().map(|c| format!("container:{}", name_of(c))));
    // a public name whose container the owner stopped: its monitor is paused with the container's
    for entry in crate::routes::Book::load(db).names.iter().filter(|e| e.public) {
        let behind: Vec<&serde_json::Value> =
            containers.iter().filter(|c| crate::routes::lan::is_container(&entry.container, c)).collect();
        if !behind.is_empty() && !behind.iter().any(|c| c["State"]["Running"].as_bool() == Some(true)) {
            let owner = entry.monitor();
            out.retain(|d| d.owner != owner);
            wanted.stopped.insert(owner);
        }
    }
    if containers.iter().any(|c| c["Config"]["Image"].as_str().is_some_and(|image| image.contains("adguardhome"))) {
        match crate::lan::look(host).map(|lan| lan.address.to_string()) {
            Some(address) => out.push(Desired {
                hostname: Some("google.com".to_string()),
                dns_server: Some(address),
                ..Desired::new(ADGUARD, "AdGuard DNS", Kind::Dns, 60, 0)
            }),
            None => wanted.unjudged.push(ADGUARD),
        }
    }
    if !kuma.containers {
        return wanted;
    }
    match docker.swarm_active().and_then(|active| if active { docker.services() } else { Ok(Vec::new()) }) {
        Ok(services) => {
            wanted.there.extend(
                services.iter().filter_map(|s| s["Spec"]["Name"].as_str()).map(|name| format!("service:{name}")),
            );
            // a swarm service is never a docker monitor: Kuma would ask Docker for a task, whose name
            // changes with every boot and update (4AK of QA pass 4). The services check counts its
            // tasks and reports to a push monitor ([`push_services`])
            for name in SERVICES {
                if !services.iter().any(|s| s["Spec"]["Name"] == name) {
                    continue;
                }
                let owner = format!("service:{name}");
                let title = fixed_name(&owner).unwrap_or(name);
                out.push(Desired::new(owner, title, Kind::Push, 60, 1));
            }
        }
        Err(_) => wanted.unjudged.push("service:"),
    }
    let watched = |c: &serde_json::Value| {
        label(c, "com.docker.swarm.task.id").is_empty()
            && !crate::dokploy::deployed(c)
            && !matches!(c["HostConfig"]["RestartPolicy"]["Name"].as_str().unwrap_or_default(), "" | "no")
            && !name_of(c).is_empty()
    };
    let image_of = |c: &serde_json::Value| c["Config"]["Image"].as_str().unwrap_or_default().to_string();
    for container in &containers {
        if !watched(container) {
            continue;
        }
        let name = name_of(container);
        let image = image_of(container);
        // the part of an app it is, else the app it runs (when it is called after the app, or the only
        // container of it), else its own name in capital case
        let app = crate::apps::lookup(&image).filter(|app| {
            called_after(&name, app, &image)
                || containers.iter().filter(|c| watched(c) && crate::apps::lookup(&image_of(c)) == Some(*app)).count()
                    == 1
        });
        let named = crate::apps::part(&image, &name, &label(container, "com.docker.compose.project"))
            .or_else(|| app.map(|app| app.name.to_string()))
            .unwrap_or_else(|| capital_case(&name));
        let title = container_title(&named, &name, out);
        out.push(Desired {
            container: Some(name.clone()),
            ..Desired::new(format!("container:{name}"), title, Kind::Docker, 60, 1)
        });
    }
    wanted
}

/// What `moi.db` remembers about a monitor of moi's. Kuma is the truth; this is the id and the push
/// token of what was found there, and whether moi paused it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Binding {
    pub owner: String,
    pub kuma_id: Option<i64>,
    #[serde(skip)]
    pub push_token: Option<String>,
    pub paused_by_moi: bool,
}

/// Every binding, by owner.
pub fn bindings(db: &Db) -> Result<Vec<Binding>, Error> {
    let err = |e: rusqlite::Error| Error::Db(e.to_string());
    let mut stmt = db
        .conn()
        .prepare("SELECT owner, kuma_id, push_token, paused_by_moi FROM monitor_bindings ORDER BY owner")
        .map_err(err)?;
    let rows = stmt
        .query_map([], |r| {
            Ok(Binding {
                owner: r.get(0)?,
                kuma_id: r.get(1)?,
                push_token: r.get(2)?,
                paused_by_moi: r.get::<_, i64>(3)? != 0,
            })
        })
        .map_err(err)?;
    rows.collect::<Result<_, _>>().map_err(err)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    Create,
    /// A setting of a monitor of moi's is put right, in place.
    Update,
    /// What a monitor of moi's is for is gone.
    Pause,
    /// It is back, and moi had paused the monitor.
    Resume,
    Delete,
    /// The owner said so: moi makes its own, and the monitor somebody made is copied to the archive
    /// and deleted.
    Replace,
    /// The owner said so: the monitor somebody made is tagged `manual` and stays.
    Manual,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Create => "create",
            Action::Update => "update",
            Action::Pause => "pause",
            Action::Resume => "resume",
            Action::Delete => "delete",
            Action::Replace => "replace",
            Action::Manual => "manual",
        }
    }
}

/// One line of the plan: something that changes Uptime Kuma.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub action: Action,
    pub monitor: String,
    /// Kuma's type name.
    pub kind: String,
    pub detail: String,
    /// What moi's monitor is for.
    pub owner: String,
    /// The monitor the step changes; none for one that is yet to be made.
    pub kuma_id: Option<i64>,
    /// What to create, or to put right.
    #[serde(skip)]
    pub desired: Option<Desired>,
    /// Why, in the owner's words.
    pub why: String,
    /// How the monitor is before the step (`None`: it is not there yet).
    #[serde(skip)]
    pub before: Option<String>,
    /// How it is after (`None`: gone).
    #[serde(skip)]
    pub after: Option<String>,
    /// How to undo it.
    #[serde(skip)]
    pub undo: Option<String>,
}

impl Step {
    /// The step with why it is taken, and the monitor before and after it.
    #[must_use]
    fn said(mut self, why: impl Into<String>, before: Option<String>, after: Option<String>) -> Self {
        self.why = why.into();
        self.before = before;
        self.after = after;
        self
    }

    #[must_use]
    fn undone(mut self, undo: impl Into<String>) -> Self {
        self.undo = Some(undo.into());
        self
    }

    /// The step as a change in Uptime Kuma (ARCHITECTURE.md § How moi talks): what it was made or done
    /// to, before → after, and why.
    pub fn change(&self) -> crate::talk::Change {
        // every step says how to undo it (ARCHITECTURE.md § How moi talks)
        debug_assert!(self.undo.is_some(), "the step {:?} of \"{}\" has no undo", self.action, self.monitor);
        let mut change = crate::talk::Change::new(
            crate::talk::Place::Kuma,
            format!("monitor \"{}\"", self.monitor),
            self.why.clone(),
        );
        change.before.clone_from(&self.before);
        change.after.clone_from(&self.after);
        change.undo.clone_from(&self.undo);
        change
    }
}

/// A monitor moi did not make stands where moi wants to make one: only the owner decides.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Question {
    /// The monitor somebody made.
    pub monitor: String,
    pub kuma_id: i64,
    pub kind: String,
    /// What moi's monitor would be for.
    pub owner: String,
    /// What the two have in common.
    pub why: String,
    #[serde(skip)]
    pub desired: Desired,
}

/// Put a [`Question`] to whoever is at the terminal: replace the monitor with moi's, or keep it as
/// the owner's (Enter); `None` when nobody is there, and then nothing happens to it.
pub fn put(host: &dyn Host, question: &Question) -> Option<Answer> {
    let options = ["Keep it as yours", "Replace it with moi's"];
    crate::talk::ask_choice(host, &question.question(), &options, 0)
        .map(|chosen| if chosen == 1 { Answer::Replace } else { Answer::Keep })
}

/// What the owner does when the Uptime Kuma login is not at hand: the password reset that Uptime
/// Kuma's own documentation gives, and a user without two-factor sign-in.
pub fn login_steps(url: &str, container: &str) -> crate::talk::Steps {
    crate::talk::Steps::new(
        "If you do not have Uptime Kuma's login at hand",
        "moi signs in with what you type, at once",
        "Uptime Kuma says why it refused (shown with the question); you have three tries, and Enter alone stops",
    )
    .why("moi signs in to Uptime Kuma by itself each time it changes a monitor, with the login you sign in to its page with")
    .at("Try the login first where you sign in to Uptime Kuma:", url)
    .step(format!("A forgotten password: on this server, `docker exec -it {container} bash`, then in it `npm run reset-password` (it asks for the new one), then `exit`."))
    .careful(
        "A user with two-factor sign-in cannot be used: moi signs in when nobody is there to type a code. Use a user without it, or turn it off for this user in Uptime Kuma's Settings, under Security.",
        "turning two-factor sign-in off makes that login a password alone: keep the password long",
    )
}

/// Ask for the Uptime Kuma login at the terminal and try it: the username and password Kuma
/// accepted, or `None` when nobody answered or three did not work. `refused` is why the one moi has
/// no longer works.
pub fn sign_in(
    host: &std::sync::Arc<dyn Host>,
    url: &str,
    container: &str,
    refused: Option<&str>,
) -> Option<(String, String)> {
    use crate::talk::Question;
    let note = crate::ui::current();
    note.note(crate::ui::Tone::Info, &login_steps(url, container).render(crate::talk::width()));
    let mut why = refused.map(|why| format!("Uptime Kuma refuses the login moi has: {why}"));
    for _ in 0..crate::secret::TRIES {
        let mut user = Question::text(
            format!("Uptime Kuma's login, at {url}"),
            "Uptime Kuma username (Enter to skip):",
            "moi makes and changes no monitors until it has a login; `moi monitors sync` asks again",
        )
        .yes("moi tries it at once, then keeps the username in moi.toml and the password in secrets.toml (readable by root only)")
        .undo("`moi secret unset kuma_password`");
        if let Some(why) = &why {
            user = user.now(why.clone());
        }
        let username = crate::talk::ask_line(host.as_ref(), &user).filter(|u| !u.is_empty())?;
        let password =
            Question::secret(format!("The password of {username}"), "Uptime Kuma password:", "nothing is kept");
        let password = crate::talk::ask_line(host.as_ref(), &password).filter(|p| !p.is_empty())?;
        let task = crate::ui::current()
            .task("signing in to Uptime Kuma")
            .explain("moi tries the login you typed")
            .expect(Duration::from_secs(5));
        let tried = kuma::Kuma::connect(host, url).and_then(|mut kuma| kuma.login(&username, &password));
        task.end(tried.is_ok(), tried.as_ref().err().map(String::as_str).unwrap_or_default());
        match tried {
            Ok(()) => return Some((username, password)),
            Err(e) => why = Some(format!("the last one does not work: {e}")),
        }
    }
    None
}

/// What the owner said to a [`Question`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Replace,
    Keep,
}

impl Question {
    /// A push monitor of moi's is made whatever the answer: only moi can feed it.
    fn beside(&self) -> bool {
        self.desired.kind == Kind::Push
    }

    /// The question as it is asked: a yes replaces the monitor somebody made with moi's.
    pub fn question(&self) -> crate::talk::Question {
        let it = what(&self.owner);
        let mine = format!("moi's monitor \"{}\" for {it}", self.desired.name);
        let no = if self.beside() {
            format!(
                "\"{}\" stays as it is and gets the tag `{MANUAL_TAG}`: it is yours, and moi never changes it or asks again. {mine} is made beside it all the same, because only moi sends it reports",
                self.monitor
            )
        } else {
            format!(
                "\"{}\" stays as it is and gets the tag `{MANUAL_TAG}`: it is yours, moi never changes it or asks again, and makes no monitor of its own for {it}",
                self.monitor
            )
        };
        crate::talk::Question::yes_no(
            format!("The monitor \"{}\" in Uptime Kuma", self.monitor),
            "Keep it, or replace it with moi's?",
            no,
        )
        .now(format!(
            "it is a {} monitor that moi did not make, and it {}. moi wants {mine}, because {}",
            self.kind,
            self.why,
            wanted_for(&self.desired)
        ))
        .yes(format!(
            "a copy of \"{}\" with all its settings goes to the archive (/var/lib/moi/archive/kuma), then it is deleted with its history, and {mine} takes its place; moi keeps that one right from then on",
            self.monitor
        ))
        .undo(format!(
            "`moi monitors managed {}` after a no: it takes the tag `{MANUAL_TAG}` off, and the next `moi monitors sync` asks again. After a yes, the history is gone with it; the copy in the archive keeps every setting it had",
            self.kuma_id
        ))
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub steps: Vec<Step>,
    /// What only the owner can decide; nothing happens to these monitors until they did.
    pub questions: Vec<Question>,
    /// What is left alone, and why.
    pub notes: Vec<String>,
    pub warnings: Vec<String>,
    /// The monitors among the notes and warnings that only the owner can put right, for the screen.
    #[serde(skip)]
    pub left: Vec<String>,
    /// The paused monitors of containers that are gone, which wait for their seven days: at a terminal
    /// the owner may say the container is gone for good ([`Plan::forget`]).
    #[serde(skip)]
    pub gone: Vec<Gone>,
}

/// A monitor moi paused and does not delete by itself, or not yet: only a yes at a terminal deletes it
/// before its day, or at all where it has none (M of QA pass 3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Gone {
    pub owner: String,
    pub monitor: String,
    pub kind: String,
    pub kuma_id: i64,
    /// Seconds moi has seen it missing.
    pub missing: i64,
    pub why: Held,
}

/// Why a monitor of moi's is paused.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Held {
    /// Its container is no longer on the server: deleted after seven days of moi looking, as one the
    /// owner removed.
    Gone,
    /// Its container is there, stopped and not set to start again: a stop of the owner's, which moi
    /// never takes for a removal.
    Stopped,
    /// What it watched is switched off (the words say how); only the owner's yes deletes it.
    Off(String),
}

impl Held {
    /// Paused while …, for `moi status` (none for [`Held::Gone`], which says its day instead).
    fn while_(&self, it: &str) -> String {
        match self {
            Held::Gone => format!("{it} is gone"),
            Held::Stopped => format!("{it} is stopped and not set to start again"),
            Held::Off(why) => why.clone(),
        }
    }
}

impl Gone {
    /// When it went, and when its monitor is deleted without a word, as unix seconds.
    pub fn since_and_until(&self, now: i64) -> (i64, i64) {
        (now - self.missing, now + (absent::DELETE_AFTER - self.missing).max(0))
    }

    /// The question at a terminal: the default is to wait for the seven days, or to keep it paused.
    pub fn question(&self, host: &dyn Host) -> crate::talk::Question {
        let zone = crate::daemon::zone::load(host);
        let now = host::unix_seconds(host.now());
        let (since, until) = self.since_and_until(now);
        let it = what(&self.owner);
        let undo =
            format!("none: the history goes with it; moi makes a new monitor (without the history) when {it} is back");
        if self.why != Held::Gone {
            let back = if self.why == Held::Stopped { "runs again" } else { "is switched on again" };
            return crate::talk::Question::yes_no(
                format!("The monitor \"{}\" in Uptime Kuma", self.monitor),
                format!("{}. Delete its monitor now (its history goes)?", capitalised(&self.why.while_(&it))),
                format!("the monitor stays paused and keeps its history; it watches again when {it} {back}. moi never deletes it by itself"),
            )
            .now(format!("moi paused this monitor because {}, so that it does not alert", self.why.while_(&it)))
            .yes("the monitor is deleted now, with its history")
            .undo(undo);
        }
        crate::talk::Question::yes_no(
            format!("The monitor \"{}\" in Uptime Kuma", self.monitor),
            format!(
                "{} has been gone since {}. Delete its monitor now (its history goes), or wait until 7 days are up ({})?",
                capitalised(&it),
                clock(&zone, since),
                day(&zone, until)
            ),
            format!(
                "the monitor stays paused and keeps its history; it watches again when {it} is back, and moi deletes it on {} if it is not",
                day(&zone, until)
            ),
        )
        .now(format!(
            "moi paused this monitor because {it} is gone. A container that goes may come back (an update, a `docker compose down`), so moi waits 7 days before it deletes the monitor"
        ))
        .yes(format!("{it} is gone for good: the monitor is deleted now, with its history"))
        .undo(undo)
    }
}

fn capitalised(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// A moment as the local time of day, with the zone's name: `09:31 EST`.
pub fn clock(zone: &crate::daemon::zone::Zone, at: i64) -> String {
    zone.clock(at)
}

/// A moment as the local day: `Dec 18`.
pub fn day(zone: &crate::daemon::zone::Zone, at: i64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let (_, month, day) = host::civil_from_days(zone.to_local(at).div_euclid(86_400));
    format!("{} {day}", MONTHS[(month as usize).saturating_sub(1).min(11)])
}

/// Put a [`Gone`] to whoever is at the terminal: `true` deletes the monitor now. Enter waits.
pub fn put_gone(host: &dyn Host, gone: &Gone) -> bool {
    crate::talk::ask_yes_no(host, &gone.question(host), false).unwrap_or(false)
}

/// The monitors that are moi's, by owner key. A key that two monitors carry (Kuma's "Clone" copies
/// tags and description) belongs to the remembered one, else to the one with the lowest id; the others
/// come second.
fn mine<'a>(
    inventory: &'a Inventory,
    bindings: &[Binding],
) -> (BTreeMap<&'a str, &'a KumaMonitor>, Vec<(&'a KumaMonitor, &'a KumaMonitor)>) {
    let mut chosen: BTreeMap<&str, &KumaMonitor> = BTreeMap::new();
    let mut all: Vec<(&str, &KumaMonitor)> = inventory
        .monitors
        .iter()
        .filter_map(|m| if let Whose::Moi(key) = m.whose() { Some((key, m)) } else { None })
        .collect();
    all.sort_by_key(|(_, m)| m.id);
    for (key, m) in &all {
        let remembered = bindings.iter().any(|b| b.owner == *key && b.kuma_id == Some(m.id));
        if remembered || !chosen.contains_key(key) {
            chosen.insert(key, m);
        }
    }
    let copies = all.iter().filter(|(key, m)| chosen[key].id != m.id).map(|(key, m)| (*m, chosen[key])).collect();
    (chosen, copies)
}

/// The owner key of every monitor that is moi's and not a copy of another, by Kuma id.
pub fn owners(inventory: &Inventory, bindings: &[Binding]) -> BTreeMap<i64, String> {
    mine(inventory, bindings).0.into_iter().map(|(owner, m)| (m.id, owner.to_string())).collect()
}

/// The Kuma docker hosts that are this machine's Docker: a socket, a loopback address, or the host
/// `monitors.kuma.docker_host` names.
fn local_docker_hosts(config: &Config, inventory: &Inventory) -> BTreeSet<i64> {
    inventory
        .docker_hosts
        .iter()
        .filter(|h| {
            let daemon =
                h.daemon.trim_start_matches("unix://").trim_start_matches("tcp://").trim_start_matches("http://");
            h.name == config.monitors.kuma.docker_host
                || daemon.starts_with('/')
                || ["127.0.0.1", "localhost", "[::1]"].iter().any(|l| daemon.starts_with(l))
        })
        .map(|h| h.id)
        .collect()
}

/// What a monitor somebody made has in common with the one moi wants, if anything: it checks the same
/// thing, or it has the name.
fn in_the_way(m: &KumaMonitor, want: &Desired, local: &BTreeSet<i64>) -> Option<String> {
    let same = match want.kind {
        Kind::Docker => (m.kind == "docker"
            && want.container.is_some()
            && m.docker_container == want.container
            && m.docker_host.is_none_or(|id| local.contains(&id)))
        .then(|| format!("checks the container {}, as moi's would", want.container.as_deref().unwrap_or_default())),
        // whoever has a watchdog's address can keep it quiet: it is never printed
        Kind::Http if want.owner == WATCHDOG => (want.url.is_some() && m.url == want.url)
            .then(|| "pings the watchdog's address, as moi's would".to_string()),
        Kind::Http | Kind::Keyword => (want.url.is_some() && m.url == want.url)
            .then(|| format!("asks {}, as moi's would", want.url.as_deref().unwrap_or_default())),
        Kind::Dns => (m.kind == "dns" && want.dns_server.is_some() && m.dns_server == want.dns_server)
            .then(|| format!("asks the DNS server {}, as moi's would", want.dns_server.as_deref().unwrap_or_default())),
        Kind::Push => None,
    };
    same.or_else(|| (m.name == want.name).then(|| "has the name moi's would have".to_string()))
}

/// One setting of a monitor that is not what moi wants: the setting, how it is, how moi wants it, and
/// why, in the owner's words.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Differs {
    what: String,
    have: String,
    want: String,
    why: String,
}

/// What a monitor does differently from what moi wants (empty: it is right).
/// Headers as Kuma keeps them, `None` for none.
fn blank(headers: &Option<String>) -> Option<&str> {
    headers.as_deref().map(str::trim).filter(|h| !h.is_empty() && *h != "{}" && *h != "null")
}

/// The address a monitor without one has, as Kuma itself fills its empty field: Uptime Kuma 1.23 puts
/// a monitor's address into every alert it sends to ntfy (as the alert's "Open" button), and ntfy
/// refuses an alert whose button has none, so a docker, push or DNS monitor without it never reached
/// the phone. Kuma 2 leaves the button out for this one.
pub const NO_ADDRESS: &str = "https://";

fn differences(config: &Config, m: &KumaMonitor, want: &Desired, inventory: &Inventory) -> Vec<Differs> {
    let mut differs = Vec::new();
    let yours = format!(
        "a change made in Uptime Kuma to a monitor of moi's is put back (`moi monitors manual {}` makes it yours to change)",
        m.id
    );
    let mut add = |what: &str, have: String, wanted: String, why: String| {
        differs.push(Differs { what: what.to_string(), have, want: wanted, why });
    };
    let timing = format!(
        "moi's monitors {} and alert after {} failed {}; {yours}",
        if want.kind == Kind::Push {
            format!("expect a report every {} seconds", want.interval)
        } else {
            format!("look every {} seconds", want.interval)
        },
        want.retries + 1,
        if want.retries == 0 { "try" } else { "tries" }
    );
    let numbers = [("interval", m.interval, want.interval), ("retries", m.retries, want.retries)];
    for (what, have, wanted) in numbers {
        if have.and_then(|h| u64::try_from(h).ok()) != Some(wanted) {
            add(what, have.map_or_else(|| "none".to_string(), |h| h.to_string()), wanted.to_string(), timing.clone());
        }
    }
    let adguard =
        "AdGuard Home is asked the way moi asks it: at this server's address on the LAN, port 53, for an A record"
            .to_string();
    if want.kind == Kind::Dns && m.port != Some(53) {
        add("port", m.port.map_or_else(|| "none".to_string(), |p| p.to_string()), "53".to_string(), adguard.clone());
    }
    if let Some(web) = &want.web {
        // what the headers hold is never said: only which headers, and that the key changed
        if blank(&m.headers) != blank(&web.headers) {
            let have = if blank(&m.headers).is_some() { "other headers (not shown)" } else { "none" };
            let wanted = if web.header_names.is_empty() {
                "none".to_string()
            } else {
                format!("the header {} with the key the app publishes (not shown)", web.header_names.join(", "))
            };
            add(
                "headers",
                have.to_string(),
                wanted,
                format!(
                    "{} is asked with the key its app publishes, read from the app at each sync; {yours}",
                    want.name
                ),
            );
        }
    }
    let mut text = |what: &str, have: &Option<String>, wanted: &Option<String>, why: String| {
        if wanted.is_some() && have != wanted {
            add(what, have.clone().unwrap_or_else(|| "none".to_string()), wanted.clone().unwrap_or_default(), why);
        }
    };
    let server = config.server.name.to_lowercase();
    let named = if let Some(moi_s) = &want.default {
        format!("you named it \"{}\" with `moi monitors rename` (moi's own name: \"{moi_s}\")", want.name)
    } else if m.name.to_lowercase().starts_with(&format!("{server}: "))
        || m.name.to_lowercase().starts_with(&format!("{server} "))
    {
        "moi's names have no server name in them: every monitor moi makes is this server's".to_string()
    } else if want.owner.starts_with("container:") {
        format!("moi names a container's monitor after the app it runs, else after the container; {yours}")
    } else {
        format!("moi names its monitors itself; {yours}")
    };
    text("name", &Some(m.name.clone()), &Some(want.name.clone()), named);
    text(
        "container",
        &m.docker_container,
        &want.container,
        format!("{} runs as the container {} now", what(&want.owner), want.container.as_deref().unwrap_or_default()),
    );
    if want.owner == WATCHDOG {
        // whoever has a watchdog's address can keep it quiet: it is never printed
        let shown = |url: &Option<String>| url.as_ref().map(|_| "the address it pings (not shown)".to_string());
        if m.url != want.url {
            text(
                "url",
                &shown(&m.url),
                &shown(&want.url).map(|s| s.replace("it pings", "moi was given")),
                "the watchdog's ping address is the one you gave moi in `moi init`".to_string(),
            );
        }
    } else {
        let asked = format!("{} is asked at {}", want.name, want.url.as_deref().unwrap_or_default());
        text("url", &m.url, &want.url, asked);
    }
    if !matches!(want.kind, Kind::Http | Kind::Keyword) && m.url.as_deref().is_none_or(str::is_empty) {
        text(
            "url",
            &None,
            &Some(NO_ADDRESS.to_string()),
            "ntfy refuses Uptime Kuma 1.23's alerts of a monitor without an address, so they never reach your phone; Kuma's own empty address is enough".to_string(),
        );
    }
    text("asks for", &m.hostname, &want.hostname, adguard.clone());
    text("dns server", &m.dns_server, &want.dns_server, adguard.clone());
    if want.kind == Kind::Dns {
        text("record type", &m.dns_type, &Some("A".to_string()), adguard);
    }
    if want.kind == Kind::Docker
        && let Some(host) = inventory.docker_hosts.iter().find(|h| h.name == config.monitors.kuma.docker_host)
        && m.docker_host != Some(host.id)
    {
        let have = m
            .docker_host
            .and_then(|id| inventory.docker_hosts.iter().find(|h| h.id == id))
            .map_or_else(|| "none".to_string(), |h| h.name.clone());
        add(
            "docker host",
            have,
            host.name.clone(),
            format!("\"{}\" is how Uptime Kuma reaches this server's Docker", host.name),
        );
    }
    // an empty list means: leave the notifications as they are
    let configured = &config.monitors.kuma.notifications;
    if !configured.is_empty() {
        let known = |name: &&String| inventory.notifications.iter().any(|(_, have)| have == *name);
        let wanted: BTreeSet<&String> = configured.iter().filter(known).collect();
        let have: BTreeSet<&String> = m.notifications.iter().collect();
        if wanted != have {
            let list = |set: &BTreeSet<&String>| {
                if set.is_empty() {
                    "none".to_string()
                } else {
                    set.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ")
                }
            };
            add(
                "notifications",
                list(&have),
                list(&wanted),
                format!("moi's monitors alert where you chose in `moi init`: {}", list(&wanted)),
            );
        }
    }
    differs
}

/// A number of seconds as people say it: `26 hours`, `8 days`, `90 seconds`.
fn every(seconds: u64) -> String {
    let unit = |n: u64, one: &str| if n == 1 { format!("1 {one}") } else { format!("{n} {one}s") };
    match seconds {
        s if s >= 86_400 && s % 86_400 == 0 => unit(s / 86_400, "day"),
        s if s >= 3_600 && s % 3_600 == 0 => unit(s / 3_600, "hour"),
        s if s >= 60 && s % 60 == 0 => unit(s / 60, "minute"),
        s => unit(s, "second"),
    }
}

/// What creating a monitor would make, in a few words.
fn creation(config: &Config, want: &Desired) -> String {
    match want.kind {
        Kind::Push => format!("expects word from moi every {}", every(want.interval)),
        Kind::Docker => format!(
            "container {} on docker host {}",
            want.container.as_deref().unwrap_or_default(),
            config.monitors.kuma.docker_host
        ),
        Kind::Http if want.owner == WATCHDOG => format!("pings healthchecks.io every {}s", want.interval),
        Kind::Http | Kind::Keyword => {
            format!("{} every {}s", want.url.as_deref().unwrap_or_default(), want.interval)
        }
        Kind::Dns => format!(
            "{} asked of {}:53 every {}s",
            want.hostname.as_deref().unwrap_or_default(),
            want.dns_server.as_deref().unwrap_or_default(),
            want.interval
        ),
    }
}

/// Reconcile what moi wants with what Kuma has. Pure: nothing is read or changed here.
///
/// `pending` are the owner keys moi was creating a monitor for when it last lost Kuma's answer.
pub fn plan(
    config: &Config,
    wanted: &Wanted,
    inventory: &Inventory,
    bindings: &[Binding],
    absences: &BTreeMap<String, Absence>,
    pending: &[String],
) -> Plan {
    let mut plan = Plan::default();
    let (chosen, copies) = mine(inventory, bindings);
    let local = local_docker_hosts(config, inventory);
    let step = |action: Action, m: &KumaMonitor, owner: &str, detail: String, desired: Option<&Desired>| Step {
        action,
        monitor: m.name.clone(),
        kind: m.kind.clone(),
        detail,
        owner: owner.to_string(),
        kuma_id: Some(m.id),
        desired: desired.cloned(),
        why: String::new(),
        before: None,
        after: None,
        undo: None,
    };
    for want in &wanted.rows {
        if let Some(m) = chosen.get(want.owner.as_str()) {
            // another type: changed in place, so that its name, its history and its alerts stay (4AK of
            // QA pass 4: a swarm service's docker monitor becomes a push monitor)
            if m.kind != want.kind.as_str() {
                let why = if want.owner.starts_with("service:") {
                    "a swarm service's task is renamed at every boot and update, so a docker monitor asks Docker for a container that is gone; the services check counts its tasks and reports here instead".to_string()
                } else {
                    format!("moi watches {} with a {} monitor now", what(&want.owner), want.kind.as_str())
                };
                let made = step(
                    Action::Update,
                    m,
                    &want.owner,
                    format!("type {} → {}", m.kind, want.kind.as_str()),
                    Some(want),
                )
                .said(
                    why,
                    Some(format!("a {} monitor", m.kind)),
                    Some(format!("a {} monitor, with its name and history", want.kind.as_str())),
                )
                .undone(format!(
                    "`moi monitors manual \"{}\"` hands it to you: moi then keeps it as you set it",
                    m.name
                ));
                plan.steps.push(made);
                continue;
            }
            let differs = differences(config, m, want, inventory);
            if !differs.is_empty() {
                let join = |part: &dyn Fn(&Differs) -> String| differs.iter().map(part).collect::<Vec<_>>().join(", ");
                // reasons share clauses (what happens to a change made in Kuma): each is said once
                let mut why: Vec<&str> = Vec::new();
                for part in differs.iter().flat_map(|d| d.why.split("; ")) {
                    if !why.contains(&part) {
                        why.push(part);
                    }
                }
                let detail = join(&|d| format!("{} {} → {}", d.what, d.have, d.want));
                let made = step(Action::Update, m, &want.owner, detail, Some(want)).said(
                    why.join("; "),
                    Some(join(&|d| format!("{} {}", d.what, d.have))),
                    Some(join(&|d| format!("{} {}", d.what, d.want))),
                );
                // the undo is a command of moi's, never an edit by hand in Uptime Kuma (Q of QA pass 3)
                let undo = match differs.iter().find(|d| d.what == "name") {
                    Some(_) if want.default.is_some() => format!("`moi monitors rename \"{}\" --default`", want.name),
                    Some(d) if differs.len() == 1 => format!("`moi monitors rename \"{}\" \"{}\"`", want.name, d.have),
                    _ if differs.iter().all(|d| d.what == "notifications") => {
                        "`moi init monitors` chooses again where alerts go".to_string()
                    }
                    _ => format!(
                        "`moi monitors manual \"{}\"` hands it to you: moi then keeps it as you set it",
                        want.name
                    ),
                };
                plan.steps.push(made.undone(&undo));
            }
            // paused by the owner stays paused: moi resumes only what it paused itself
            if !m.active && bindings.iter().any(|b| b.owner == want.owner && b.paused_by_moi) {
                let it = what(&want.owner);
                plan.steps.push(
                    step(Action::Resume, m, &want.owner, format!("{it} is back"), None)
                        .said(
                            format!("{it} is back; moi had paused this monitor while it was gone"),
                            Some("paused by moi".to_string()),
                            Some("watching".to_string()),
                        )
                        .undone(format!("none needed: moi pauses it again by itself if {it} goes")),
                );
            }
            continue;
        }
        // a service without a running task has nothing to point a new monitor at
        if want.kind == Kind::Docker && want.container.is_none() {
            continue;
        }
        let create = |detail: String, kuma_id: Option<i64>| Step {
            action: Action::Create,
            monitor: want.name.clone(),
            kind: want.kind.as_str().to_string(),
            detail,
            owner: want.owner.clone(),
            kuma_id,
            desired: Some(want.clone()),
            why: wanted_for(want),
            before: Some("no monitor".to_string()),
            after: Some(format!("{} monitor: {}", want.kind.as_str(), creation(config, want))),
            undo: Some(format!(
                "`moi monitors manual \"{}\"` hands it to you, and moi makes no other in its place",
                want.name
            )),
        };
        // made before, and Kuma's answer was lost before it got its tag: finished, not made twice
        let half_made = inventory.monitors.iter().find(|m| {
            pending.contains(&want.owner)
                && m.owner_key() == Some(want.owner.as_str())
                && m.kind == want.kind.as_str()
                && m.tags.is_empty()
        });
        if let Some(m) = half_made {
            plan.steps.push(
                create("made in an earlier run that lost Uptime Kuma's answer: finished now".to_string(), Some(m.id))
                    .said(
                        "an earlier run made it and lost Uptime Kuma's answer before it could mark it as moi's",
                        Some("without moi's tag".to_string()),
                        Some("tagged `moi`: moi's".to_string()),
                    ),
            );
            continue;
        }
        let others: Vec<(&KumaMonitor, String)> = inventory
            .monitors
            .iter()
            .filter(|m| !matches!(m.whose(), Whose::Moi(_)))
            .filter_map(|m| in_the_way(m, want, &local).map(|why| (m, why)))
            .collect();
        let kept = others.iter().any(|(m, _)| m.whose() == Whose::Manual);
        let mut asked = others.iter().filter(|(m, _)| m.whose() == Whose::Other).peekable();
        // only moi can feed a push monitor: one the owner keeps does not stand in for it
        if asked.peek().is_none() && (!kept || want.kind == Kind::Push) {
            plan.steps.push(create(creation(config, want), None));
        }
        for (m, why) in asked.filter(|_| !kept || want.kind == Kind::Push) {
            plan.questions.push(Question {
                monitor: m.name.clone(),
                kuma_id: m.id,
                kind: m.kind.clone(),
                owner: want.owner.clone(),
                why: why.clone(),
                desired: want.clone(),
            });
        }
    }
    // moi's monitors for what moi no longer wants. Deleted (with their history) only where the owner
    // removed what they watched; anything else is paused, and `moi monitors sync` or `moi doctor` at a
    // terminal asks (M of QA pass 3).
    for (owner, m) in chosen.iter().filter(|(owner, _)| !wanted.has(owner) && wanted.judged(owner)) {
        let off = !ends_by_itself(owner) || (!config.monitors.kuma.containers && *owner != ADGUARD);
        let it = what(owner);
        let state = Some(if m.active { "watching" } else { "paused" }.to_string());
        let again =
            format!("none: the history goes with it; moi makes a new monitor (without the history) when {it} is back");
        let mut hold = |held: Held, missing: i64, why: String| {
            let detail = held.while_(&it);
            plan.gone.push(Gone {
                owner: (*owner).to_string(),
                monitor: m.name.clone(),
                kind: m.kind.clone(),
                kuma_id: m.id,
                missing,
                why: held,
            });
            if m.active {
                plan.steps.push(
                    step(Action::Pause, m, owner, detail, None)
                        .said(why, state.clone(), Some("paused".to_string()))
                        .undone(format!("none needed: it watches again by itself when {it} is back")),
                );
            }
        };
        if wanted.stopped.contains(*owner) {
            let why = format!(
                "the container behind {it} is stopped and not set to start again: the monitor is paused, not deleted, so it keeps its history and does not alert; it watches again when the container runs"
            );
            hold(Held::Stopped, 0, why);
            continue;
        }
        if owner.starts_with("route:") {
            // a public name has its monitor while it is there: only `moi route remove` takes it away
            let why = format!("you removed {it} with `moi route remove`, so its monitor goes with it");
            plan.steps.push(
                step(Action::Delete, m, owner, format!("you removed {it}"), None).said(why, state, None).undone(again),
            );
            continue;
        }
        if off {
            let why = if owner.starts_with("container:") || owner.starts_with("service:") {
                "container monitors are switched off (monitors.kuma.containers)".to_string()
            } else {
                format!("{it} is switched off")
            };
            let said = format!(
                "{why}: the monitor is paused, not deleted, so it keeps its history and does not alert; `moi monitors sync` or `moi doctor` at a terminal asks whether to delete it"
            );
            hold(Held::Off(why.clone()), 0, said);
            continue;
        }
        let absence = absences.get(*owner).copied().unwrap_or_default();
        let there = wanted.there.contains(*owner);
        if absence.delete() && !there {
            let days = absent::DELETE_AFTER / 86_400;
            let why = format!(
                "you removed {it}: it has not been on this server for {days} days of moi looking, so it is not coming back"
            );
            plan.steps.push(
                step(Action::Delete, m, owner, format!("you removed {it}"), None).said(why, state, None).undone(again),
            );
        } else if absence.pause() {
            let why = if there {
                format!(
                    "{it} is stopped and not set to start again: the monitor is paused, not deleted, so it keeps its history and does not alert; it watches again when {it} runs, and moi deletes it only after your yes"
                )
            } else {
                format!(
                    "{it} is gone: the monitor is paused, not deleted, so it keeps its history and does not alert; it watches again when {it} is back, and is deleted after {} days",
                    absent::DELETE_AFTER / 86_400
                )
            };
            hold(if there { Held::Stopped } else { Held::Gone }, absence.total, why);
        }
    }
    for (copy, original) in copies {
        plan.left.push(format!("a copy of moi's monitor \"{}\" in", original.name));
        plan.notes.push(format!(
            "\"{}\" (id {}) carries the same owner key as \"{}\" (id {}), as a clone made in Uptime Kuma does: it is left alone. Delete it there, or `moi monitors manual {}` makes it yours",
            copy.name, copy.id, original.name, original.id, copy.id
        ));
    }
    let watchdog = inventory.monitors.iter().any(|m| m.is_watchdog() && m.active);
    if config.monitors.healthchecks.expect_watchdog && !watchdog {
        plan.warnings.push(
            "no active healthchecks.io watchdog monitor: nothing will notice if Uptime Kuma or this server stops"
                .to_string(),
        );
    }
    for name in &config.monitors.kuma.notifications {
        if !inventory.notifications.iter().any(|(_, have)| have == name) {
            plan.warnings.push(format!(
                "notification \"{name}\" does not exist in Uptime Kuma: moi's monitors would alert nobody through it"
            ));
        }
    }
    plan
}

/// Columns padded to their widest cell.
pub fn table(header: [&str; 4], rows: &[[String; 4]]) -> String {
    let mut widths = header.map(|h| h.chars().count());
    for row in rows {
        for (width, cell) in widths.iter_mut().zip(row) {
            *width = (*width).max(cell.chars().count());
        }
    }
    let line = |cells: [&str; 4]| {
        let mut out = String::new();
        for (i, cell) in cells.iter().enumerate() {
            if i == 3 {
                out.push_str(cell);
            } else {
                out.push_str(&format!("{cell:<width$}  ", width = widths[i]));
            }
        }
        format!("{}\n", out.trim_end())
    };
    let mut out = line(header);
    for row in rows {
        out.push_str(&line([&row[0], &row[1], &row[2], &row[3]]));
    }
    out
}

impl Plan {
    /// The plan as `moi monitors sync --dry-run` prints it: one line for each change it would make,
    /// before → after and why, as the changes of a real sync are shown.
    pub fn render(&self) -> String {
        self.steps.iter().map(|s| format!("{}\n", s.change().would())).collect()
    }

    /// How many things applying it would change in Uptime Kuma.
    pub fn changes(&self) -> usize {
        self.steps.len()
    }

    /// Put the questions to whoever `ask` reaches. An answered question becomes steps; one nobody
    /// answered stays a question, and nothing is made or changed for what it is about.
    pub fn answer(&mut self, ask: &mut dyn FnMut(&Question) -> Option<Answer>) {
        let mut open = Vec::new();
        let mut questions = std::mem::take(&mut self.questions).into_iter().peekable();
        while let Some(first) = questions.next() {
            // every monitor in the way of one of moi's, together
            let mut group = vec![first];
            while let Some(next) = questions.next_if(|q| q.owner == group[0].owner) {
                group.push(next);
            }
            let mut answers = Vec::new();
            for question in &group {
                match ask(question) {
                    Some(answer) => answers.push(answer),
                    None => break,
                }
            }
            // the ones the owner keeps are tagged at once, and never asked about again
            for (question, _) in group.iter().zip(&answers).filter(|(_, a)| **a == Answer::Keep) {
                self.steps.push(Step {
                    action: Action::Manual,
                    monitor: question.monitor.clone(),
                    kind: question.kind.clone(),
                    detail: format!("kept as yours: tagged `{MANUAL_TAG}`"),
                    owner: question.owner.clone(),
                    kuma_id: Some(question.kuma_id),
                    desired: None,
                    why: format!(
                        "you said keep it: with the tag `{MANUAL_TAG}` it is yours, moi never changes it and asks about it no more"
                    ),
                    before: Some("not moi's, never asked about".to_string()),
                    after: Some(format!("tagged `{MANUAL_TAG}`: yours")),
                    undo: Some(format!("`moi monitors managed {}` takes the tag off", question.kuma_id)),
                });
            }
            if answers.len() < group.len() {
                open.extend(group.into_iter().skip(answers.len()));
                continue;
            }
            let want = group[0].desired.clone();
            let mut made = false;
            for (question, _) in group.iter().zip(&answers).filter(|(_, a)| **a == Answer::Replace) {
                self.steps.push(Step {
                    action: Action::Replace,
                    monitor: question.monitor.clone(),
                    kind: question.kind.clone(),
                    detail: format!("moi's \"{}\" in its place; a copy of it goes to the archive", want.name),
                    owner: question.owner.clone(),
                    kuma_id: Some(question.kuma_id),
                    // moi's own is made once, with the first one replaced
                    desired: (!made).then(|| want.clone()),
                    why: format!(
                        "you said replace it: moi's \"{}\" takes its place, and {}",
                        want.name,
                        wanted_for(&want)
                    ),
                    before: Some(format!("a {} monitor somebody made", question.kind)),
                    after: Some(format!("deleted; moi's \"{}\" in its place", want.name)),
                    undo: Some(crate::undo::LISTED.to_string()),
                });
                made = true;
            }
            if !made && group[0].beside() {
                self.steps.push(Step {
                    action: Action::Create,
                    monitor: want.name.clone(),
                    kind: want.kind.as_str().to_string(),
                    detail: "beside the one of that name you keep".to_string(),
                    owner: want.owner.clone(),
                    kuma_id: None,
                    why: format!(
                        "only moi can send its reports to a monitor, so moi's is made beside the one you keep; {}",
                        wanted_for(&want)
                    ),
                    before: Some("no monitor".to_string()),
                    after: Some(format!("{} monitor: {}", want.kind.as_str(), "beside the one of that name you keep")),
                    undo: Some(format!(
                        "`moi monitors manual \"{}\"` hands it to you, and moi makes no other in its place",
                        want.name
                    )),
                    desired: Some(want),
                });
            }
        }
        self.questions = open;
    }

    /// Ask about each paused monitor of a container that is gone: a yes deletes it now, in place of a
    /// pause still to come; the rest wait for their seven days.
    pub fn forget(&mut self, ask: &mut dyn FnMut(&Gone) -> bool) {
        for gone in std::mem::take(&mut self.gone) {
            if !ask(&gone) {
                self.gone.push(gone);
                continue;
            }
            self.steps.retain(|s| s.owner != gone.owner);
            let it = what(&gone.owner);
            let (detail, why) = match &gone.why {
                Held::Gone => (
                    format!("{it} is gone for good"),
                    format!("you said {it} is gone for good, so there is nothing to wait for"),
                ),
                held => (
                    format!("you said to delete it ({})", held.while_(&it)),
                    format!("you said yes to deleting it at a terminal: {}", held.while_(&it)),
                ),
            };
            self.steps.push(Step {
                action: Action::Delete,
                monitor: gone.monitor.clone(),
                kind: gone.kind.clone(),
                detail,
                owner: gone.owner.clone(),
                kuma_id: Some(gone.kuma_id),
                desired: None,
                why,
                before: Some("paused".to_string()),
                after: None,
                undo: Some(format!(
                    "none: the history goes with it; moi makes a new monitor (without the history) when {it} is back"
                )),
            });
        }
    }

    /// The monitors that wait for an answer, in one line each, with the command that asks.
    pub fn waiting(&self) -> Vec<String> {
        self.questions
            .iter()
            .map(|q| {
                format!(
                    "\"{}\" is not moi's and {}: nothing is made for {} until `moi monitors sync` has asked you",
                    q.monitor,
                    q.why,
                    what(&q.owner)
                )
            })
            .collect()
    }
}

/// A question as the screen's list says it, reading on into `moi monitors sync`.
fn asks(question: &Question) -> String {
    format!("a question about monitor \"{}\" in", question.monitor)
}

/// How the monitors stood when moi last looked at them: what the screen shows without looking itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standing {
    pub at: i64,
    /// Whether Uptime Kuma could be looked at then.
    pub reached: bool,
    /// How many changes Kuma refused.
    pub failed: usize,
    /// What moi may not decide, one text each that reads on into `moi monitors sync`.
    pub undecided: Vec<String>,
    /// Where the alerts of moi's monitors go (`email`, `phone`, or a notification's name); empty:
    /// nobody is told. `None` in what a moi before this wrote: not looked at yet.
    pub alerts: Option<Vec<String>>,
    /// An active watchdog monitor is there.
    pub watchdog: bool,
}

/// Where alerts go, as Kuma has it: the configured notifications that exist there, by the kind of
/// place each is; with none configured, what moi's monitors carry (set by hand, as before this was
/// asked).
fn told(config: &Config, inventory: &Inventory, bindings: &[Binding]) -> Vec<String> {
    let configured = &config.monitors.kuma.notifications;
    let names: BTreeSet<&String> = if configured.is_empty() {
        mine(inventory, bindings).0.values().flat_map(|m| m.notifications.iter()).collect()
    } else {
        configured.iter().filter(|name| inventory.notifications.iter().any(|(_, have)| have == *name)).collect()
    };
    let mut places: Vec<String> = Vec::new();
    for name in names {
        let kind = inventory.kinds.get(name).map(String::as_str).unwrap_or_default();
        let place = alerts::place(kind, name);
        if !places.contains(&place) {
            places.push(place);
        }
    }
    // mail first, then the phone, then the rest by name
    places.sort_by_key(|place| (place != "email", place != "phone", place.clone()));
    places
}

/// The standing of a look that reached Kuma.
fn reached(
    config: &Config,
    db: &Db,
    inventory: &Inventory,
    now: i64,
    failed: usize,
    undecided: Vec<String>,
) -> Result<Standing, Error> {
    Ok(Standing {
        at: now,
        reached: true,
        failed,
        undecided,
        alerts: Some(told(config, inventory, &bindings(db)?)),
        watchdog: inventory.monitors.iter().any(|m| m.is_watchdog() && m.active),
    })
}

/// Who is told when something breaks, for `moi status`, `moi audit` and the screen: read from what the
/// last look stored, never asked of Kuma.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Told {
    /// `email`, `phone`, a notification's name. Empty: nobody.
    pub places: Vec<String>,
    pub watchdog: bool,
    /// Nothing is known yet: Kuma is set up and no look at it has stored where alerts go.
    pub unknown: bool,
}

impl Told {
    /// `email and phone, and a watchdog`; `nobody`.
    pub fn sentence(&self) -> String {
        let places = if self.places.is_empty() { "nobody".to_string() } else { alerts::sentence(&self.places) };
        if self.watchdog { format!("{places}, watchdog at healthchecks.io") } else { places }
    }

    /// The one sentence that says nobody is told, where that is so.
    pub fn nobody(&self) -> Option<&'static str> {
        (self.places.is_empty() && !self.unknown).then_some(NOBODY)
    }
}

/// Said by `moi init`, `moi status`, `moi audit` and the screen as long as it is true.
pub const NOBODY: &str = "nobody is told when something breaks";

pub fn who_is_told(config: &Config, db: &Db) -> Told {
    if !config.monitors.kuma.enabled {
        return Told::default();
    }
    match standing(db) {
        Some(Standing { alerts: Some(places), watchdog, .. }) => Told { places, watchdog, unknown: false },
        // monitors that are not made yet tell nobody
        _ if bindings(db).unwrap_or_default().is_empty() => Told::default(),
        _ => Told { unknown: true, ..Told::default() },
    }
}

const STANDING: &str = "monitors.standing";

/// The last look, where there was one.
pub fn standing(db: &Db) -> Option<Standing> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}

fn stands(db: &Db, standing: &Standing) {
    db.set_setting(STANDING, &serde_json::to_string(standing).unwrap_or_default());
}

/// Kuma did not answer: what was undecided before still is.
fn unreached(db: &Db, now: i64) {
    stands(db, &Standing { at: now, reached: false, ..standing(db).unwrap_or_default() });
}

/// The inventory without credentials: from Kuma's own database on this machine.
pub fn local_inventory(host: &dyn Host, config: &Config, docker: &Docker) -> Result<Inventory, Error> {
    if !config.monitors.kuma.enabled {
        return Err(Error::Usage(
            "monitors are not configured: `moi init monitors` on this server sets up Uptime Kuma (it uses the one that runs, or installs one)"
                .to_string(),
        ));
    }
    let located = inventory::locate(host, docker).ok_or_else(|| {
        Error::Usage(
            "cannot find Uptime Kuma's database: no container of an uptime-kuma image with a host directory mounted at /app/data (a Kuma on another machine cannot be planned for without it)"
                .to_string(),
        )
    })?;
    inventory::read(host, &located)
        .ok_or_else(|| Error::Usage(format!("cannot read {located} (read-only): is it Uptime Kuma's database?")))
}

/// Kuma's monitors as Kuma says they are now, where moi can log in, with what only its database holds
/// (the last heartbeat): its file alone can be behind Kuma, and showed a monitor moi had just paused
/// as down. Without a login, the file.
///
/// # Errors
/// As [`local_inventory`].
pub fn live_inventory(host: &std::sync::Arc<dyn Host>, config: &Config, docker: &Docker) -> Result<Inventory, Error> {
    let mut local = local_inventory(host.as_ref(), config, docker)?;
    let has_login = config.monitors.kuma.username.is_some() && config.monitors.kuma.password.is_some();
    let Some(live) = has_login.then(|| connect(host, config).ok()?.inventory().ok()).flatten() else {
        return Ok(local);
    };
    local.monitors.retain(|m| live.by_id(m.id).is_some());
    for m in &mut local.monitors {
        if let Some(now) = live.by_id(m.id) {
            let (last_status, last_beat) = (m.last_status.take(), m.last_beat.take());
            *m = KumaMonitor { last_status, last_beat, ..now.clone() };
        }
    }
    let new: Vec<KumaMonitor> = live.monitors.iter().filter(|now| local.by_id(now.id).is_none()).cloned().collect();
    local.monitors.extend(new);
    local.monitors.sort_by_key(|m| m.id);
    Ok(local)
}

/// Log in to Kuma's socket API with the configured user.
pub fn connect(host: &std::sync::Arc<dyn Host>, config: &Config) -> Result<kuma::Kuma, Error> {
    let settings = &config.monitors.kuma;
    if !settings.enabled {
        return Err(Error::Usage(
            "monitors are not configured: `moi init monitors` on this server sets up Uptime Kuma".to_string(),
        ));
    }
    let url = url(host, config).ok_or_else(|| {
        Error::Monitors(format!(
            "cannot find where Uptime Kuma answers: its container {} has no address now",
            settings.container.as_deref().unwrap_or_default()
        ))
    })?;
    let (Some(username), Some(password)) = (&settings.username, &settings.password) else {
        return Err(Error::Usage(
            "changing monitors needs an Uptime Kuma login: `moi init monitors` on this server, at a terminal, asks for it and tries it (`moi monitors sync --dry-run` works without)".to_string(),
        ));
    };
    let mut kuma = kuma::Kuma::connect(host, &url).map_err(Error::Monitors)?;
    kuma.login(username, password.expose()).map_err(Error::Monitors)?;
    Ok(kuma)
}

/// Where Uptime Kuma answers now. With `monitors.kuma.container`, Docker is asked for that
/// container's address on the shared network each time: Docker may give it another one whenever the
/// container is made again, and the server does not resolve the names of its own apps. Otherwise, and
/// when Docker does not say, `monitors.kuma.url`.
pub fn url(host: &std::sync::Arc<dyn Host>, config: &Config) -> Option<String> {
    let settings = &config.monitors.kuma;
    settings
        .container
        .as_ref()
        .and_then(|container| {
            let docker = Docker::new(std::sync::Arc::clone(host));
            install::address(&docker, container, config.network.shared.as_deref())
        })
        .or_else(|| settings.url.clone())
}

/// A container moi itself removed (its cleanup): there is nothing to wait for, so its monitor is
/// deleted in the same step, and the change says so. Where Uptime Kuma cannot be reached now, the
/// monitor is written down as gone for good and the daemon's next look deletes it. `None`: the
/// container had no monitor of moi's.
pub fn container_removed(
    host: &std::sync::Arc<dyn Host>,
    config: &Config,
    db: &Db,
    container: &str,
) -> Option<crate::talk::Change> {
    let owner = format!("container:{container}");
    let id = bindings(db).ok()?.into_iter().find(|b| b.owner == owner)?.kuma_id?;
    let it = what(&owner);
    let now = host::unix_seconds(host.now());
    let _ = absent::for_good(db, &owner, now, &boot(host.as_ref()));
    let change = crate::talk::Change::new(
        crate::talk::Place::Kuma,
        format!("the monitor of {it} (id {id})"),
        format!("moi removed {it} in this cleanup, so it is not coming back: there is nothing to wait 7 days for"),
    )
    .before("watching")
    .undo(format!("none needed: moi makes a new monitor (without the history) if {it} is ever back"));
    let deleted = connect(host, config).map_err(|e| e.to_string()).and_then(|mut kuma| kuma.delete(id));
    Some(match deleted {
        Ok(()) => {
            let _ = apply::unbind(db, &owner);
            absent::forget(db, &owner);
            change
        }
        Err(e) => change.after(format!(
            "to be deleted: Uptime Kuma cannot be reached now ({e}), so the daemon's next look deletes it"
        )),
    })
}

/// The monitors moi paused and that wait for the owner (stopped or switched off), as the last look
/// found them: owner key → why, in words.
const HELD: &str = "monitors.held";

/// Write down which paused monitors wait for the owner's yes and why, for `moi status` and the screen.
fn note_held(db: &Db, plan: &Plan) {
    let held: BTreeMap<&str, String> = plan
        .gone
        .iter()
        .filter(|g| g.why != Held::Gone)
        .map(|g| (g.owner.as_str(), g.why.while_(&what(&g.owner))))
        .collect();
    if held.is_empty() {
        db.unset_setting(HELD);
    } else {
        db.set_setting(HELD, &serde_json::to_string(&held).unwrap_or_default());
    }
}

/// A monitor moi paused: what it watched, and the day moi deletes it, or why it waits for a yes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Paused {
    pub it: String,
    /// The local day moi deletes it, for one whose container is gone.
    pub on: Option<String>,
    /// Paused while …, for one that waits for the owner.
    pub while_: String,
}

/// The monitors moi paused because their target is gone, with when each is deleted, for `moi status`:
/// one line each.
pub fn paused_lines(host: &dyn Host, db: &Db) -> Vec<String> {
    paused(host, db)
        .into_iter()
        .map(|p| match &p.on {
            Some(day) => format!(
                "monitors: the monitor of {it} is paused while {it} is gone; moi deletes it on {day} unless {it} is back (`moi monitors sync` or `moi doctor` at a terminal asks whether to delete it now)",
                it = p.it
            ),
            None => format!(
                "monitors: the monitor of {} is paused while {}; moi deletes it only after your yes (`moi monitors sync` or `moi doctor` at a terminal asks)",
                p.it, p.while_
            ),
        })
        .collect()
}

/// The monitors moi paused: what each watched, and the day it is deleted or why it waits.
pub fn paused(host: &dyn Host, db: &Db) -> Vec<Paused> {
    let absences = absent::read(db, &boot(host)).unwrap_or_default();
    let held: BTreeMap<String, String> =
        db.setting(HELD).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    let zone = crate::daemon::zone::load(host);
    let now = host::unix_seconds(host.now());
    bindings(db)
        .unwrap_or_default()
        .iter()
        .filter(|b| b.paused_by_moi)
        .filter_map(|b| {
            let it = what(&b.owner);
            if let Some(why) = held.get(&b.owner) {
                return Some(Paused { it, on: None, while_: why.clone() });
            }
            let absence = absences.get(&b.owner)?;
            let until = now + (absent::DELETE_AFTER - absence.total).max(0);
            Some(Paused { while_: format!("{it} is gone"), it, on: Some(day(&zone, until)) })
        })
        .collect()
}

/// What moi sent to its push monitors lately, by owner: how a report that is not moi's is told apart.
const SENT: &str = "monitors.sent";
/// The push monitors of moi's that got reports moi did not send, as the daemon's last look found.
const FOREIGN: &str = "monitors.foreign";

/// Since when moi writes down what it sends to a monitor, and the last twenty reports.
fn sent(db: &Db) -> BTreeMap<String, (i64, Vec<String>)> {
    db.setting(SENT).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Write down a report moi sends: the last twenty of each monitor are kept.
fn remember_sent(db: &Db, now: i64, owner: &str, message: &str) {
    let mut all = sent(db);
    let (_, mine) = all.entry(owner.to_string()).or_insert_with(|| (now, Vec::new()));
    if !mine.iter().any(|m| m == message) {
        mine.push(message.to_string());
    }
    let extra = mine.len().saturating_sub(20);
    mine.drain(..extra);
    db.set_setting(SENT, &serde_json::to_string(&all).unwrap_or_default());
}

/// What Uptime Kuma itself writes into a push monitor's heartbeats: not a report of anybody's.
fn kumas_own(message: &str) -> bool {
    message.is_empty() || message.starts_with("No heartbeat in the time window") || message == "OK"
}

/// Look at the latest reports of moi's push monitors in Kuma's own database: one moi did not send
/// (an "up" or "down" of another program that was given the same push address) is a problem, with
/// who probably sent it: a container whose settings hold the monitor's push token.
pub fn look_for_foreign(host: &std::sync::Arc<dyn Host>, db: &Db, kuma_db: &str) {
    let mine = sent(db);
    let docker = Docker::new(std::sync::Arc::clone(host));
    let mut found = Vec::new();
    for binding in bindings(db).unwrap_or_default() {
        let (Some(token), Some((since, said))) = (binding.push_token.as_deref(), mine.get(&binding.owner)) else {
            continue;
        };
        // only what came after moi began to write down its own: older reports cannot be told apart
        let beats = inventory::heartbeats(host.as_ref(), kuma_db, token, 10);
        let Some(beat) = beats.iter().find(|b| b.at > *since && !kumas_own(&b.message) && !said.contains(&b.message))
        else {
            continue;
        };
        let who = docker
            .containers_inspect()
            .unwrap_or_default()
            .iter()
            .find(|c| {
                c["Config"]["Env"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|e| e.as_str())
                    .any(|e| e.contains(token))
            })
            .and_then(|c| c["Name"].as_str().map(|n| format!("the container {}", n.trim_start_matches('/'))));
        let monitor = fixed_name(&binding.owner).map_or_else(|| what(&binding.owner), |name| format!("\"{name}\""));
        found.push(format!(
            "the push monitor {monitor} gets reports moi did not send (\"{}: {}\"){}",
            beat.status,
            beat.message,
            who.map(|who| format!(": probably {who}, which has its push address")).unwrap_or_default()
        ));
    }
    if found.is_empty() {
        db.unset_setting(FOREIGN);
    } else {
        db.set_setting(FOREIGN, &serde_json::to_string(&found).unwrap_or_default());
    }
}

/// What [`look_for_foreign`] found last.
pub fn foreign(db: &Db) -> Vec<String> {
    db.setting(FOREIGN).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// This boot's id, as the kernel gives it; empty where it cannot be read.
fn boot(host: &dyn Host) -> String {
    crate::daemon::boot_id(host).unwrap_or_default()
}

/// The most one look may add to the time a target was seen missing: the time between two looks of the
/// daemon, which is five minutes with Kuma's database on this machine and an hour without.
fn credit(local: bool) -> i64 {
    i64::try_from(if local { EVERY } else { EVERY_REMOTE }.as_secs()).unwrap_or(i64::MAX) + 60
}

/// How often the daemon looks, and how often it looks when it has to log in to do so.
pub const EVERY: Duration = Duration::from_secs(300);
pub const EVERY_REMOTE: Duration = Duration::from_secs(3600);

const CREATING: &str = "monitors.creating.";

/// The owner keys a monitor was being created for when Kuma's answer was lost.
fn pending(db: &Db) -> Vec<String> {
    let found = db.conn().prepare("SELECT key FROM settings WHERE key LIKE 'monitors.creating.%'").and_then(|mut s| {
        s.query_map([], |r| r.get::<_, String>(0)).map(|rows| rows.flatten().collect::<Vec<String>>())
    });
    found.unwrap_or_default().iter().filter_map(|key| key.strip_prefix(CREATING)).map(str::to_string).collect()
}

/// What a look at the machine found: what moi wants, and how long what it no longer finds has been gone.
#[derive(Debug, Clone)]
pub struct Look {
    pub wanted: Wanted,
    absences: BTreeMap<String, Absence>,
}

/// Look at the machine. With `record`, what is missing is written down with the time (a dry run only
/// reads what earlier looks wrote).
pub fn look(
    host: &dyn Host,
    config: &Config,
    docker: &Docker,
    db: &Db,
    inventory: &Inventory,
    record: bool,
) -> Result<Look, Error> {
    let mut wanted = desired(host, config, docker, db);
    let (chosen, _) = mine(inventory, &bindings(db)?);
    names::apply(host, db, &mut wanted, &chosen, record);
    let boot = boot(host);
    // Docker's list is whole once the machine has been up ten minutes: what it lacks then is gone
    let settled = crate::clean::files::uptime(host).is_some_and(|up| up >= absent::PAUSE_AFTER);
    let settle = |mut all: BTreeMap<String, Absence>| {
        for absence in all.values_mut() {
            absence.settled = settled;
        }
        all
    };
    if !record {
        return Ok(Look { wanted, absences: settle(absent::read(db, &boot)?) });
    }
    let missing: Vec<String> = chosen
        .keys()
        .filter(|owner| ends_by_itself(owner) && !wanted.has(owner))
        .map(|owner| (*owner).to_string())
        .collect();
    let now = host::unix_seconds(host.now());
    let absences = absent::observe(
        db,
        now,
        &boot,
        &missing,
        (&|owner| wanted.judged(owner), &|owner| wanted.has(owner)),
        credit(!inventory.db.is_empty()),
    )?;
    Ok(Look { wanted, absences: settle(absences) })
}

/// The plan for what a look found and what Kuma has.
pub fn plan_for(config: &Config, db: &Db, look: &Look, inventory: &Inventory) -> Result<Plan, Error> {
    Ok(plan(config, &look.wanted, inventory, &bindings(db)?, &look.absences, &pending(db)))
}

/// Write down which monitor in Kuma is whose: the id and push token of every monitor of moi's. Kuma is
/// the truth, so an empty `moi.db` is filled again from it, and nothing is created for that.
/// `from_kuma`: the inventory is Kuma's own answer. Only then is a monitor that is not in it over: a
/// read of Kuma's database file can be behind Kuma (its newest writes still in the WAL), and forgetting
/// a binding on that read forgot that moi had paused the monitor of a container that was gone.
/// Returns the bindings it forgot: monitors of moi's that are no longer in Kuma, though moi did not
/// delete them.
pub fn remember(
    db: &Db,
    inventory: &Inventory,
    wanted: &Wanted,
    now: i64,
    from_kuma: bool,
) -> Result<Vec<Binding>, Error> {
    let known = bindings(db)?;
    let (chosen, _) = mine(inventory, &known);
    for (owner, m) in &chosen {
        let same = known.iter().any(|b| b.owner == *owner && b.kuma_id == Some(m.id) && b.push_token == m.push_token);
        if !same {
            apply::bind(db, owner, m.id, m.push_token.as_deref(), now)?;
        }
    }
    // what is neither in Kuma nor wanted is over; a wanted one keeps its token for when it is made again
    let mut forgot = Vec::new();
    if !from_kuma {
        return Ok(forgot);
    }
    for binding in known.iter().filter(|b| !chosen.contains_key(b.owner.as_str()) && !wanted.has(&b.owner)) {
        if wanted.judged(&binding.owner) {
            apply::unbind(db, &binding.owner)?;
            absent::forget(db, &binding.owner);
            forgot.push(binding.clone());
        }
    }
    Ok(forgot)
}

/// What a sync did.
#[derive(Debug, Clone, Default)]
pub struct Synced {
    pub plan: Plan,
    pub report: apply::Report,
}

/// One sync with a login: look, plan from what Kuma says now, put the questions to `ask`, and carry
/// out the steps `keep` lets through. Before the first change on a server, Kuma's monitors are copied
/// to the archive.
#[allow(clippy::too_many_arguments)]
pub fn sync(
    host: &std::sync::Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    kuma: &mut kuma::Kuma,
    keep: &dyn Fn(&str) -> bool,
    ask: &mut dyn FnMut(&Question) -> Option<Answer>,
    forget: &mut dyn FnMut(&Gone) -> bool,
) -> Result<Synced, Error> {
    let docker = Docker::new(std::sync::Arc::clone(host));
    let mut inventory = kuma.inventory().map_err(Error::Monitors)?;
    // heartbeats and the time between looks come from Kuma's own database, where there is one
    inventory.db = inventory::locate(host.as_ref(), &docker).unwrap_or_default();
    let look = look(host.as_ref(), config, &docker, db, &inventory, true)?;
    let now = host::unix_seconds(host.now());
    // a monitor of moi's that went from Kuma by another hand: what moi kept about it goes, and is said
    for gone in remember(db, &inventory, &look.wanted, now, true)?.iter().filter(|b| b.kuma_id.is_some()) {
        let it = what(&gone.owner);
        let change = crate::talk::Change::new(
            crate::talk::Place::Kuma,
            format!("the monitor of {it} (id {})", gone.kuma_id.unwrap_or_default()),
            "it is no longer in Uptime Kuma, and moi did not delete it: it was deleted there, so moi forgets it",
        )
        .before(if gone.paused_by_moi { "paused by moi while it is gone" } else { "moi's" })
        .undo("none needed: moi makes a new monitor at its next sync if what it watched is still there");
        crate::talk::changed(host.as_ref(), change);
    }
    let mut plan = plan_for(config, db, &look, &inventory)?;
    note_held(db, &plan);
    plan.steps.retain(|s| keep(&s.owner));
    // a sync of a part leaves the questions about the rest as open as they were
    let mut undecided: Vec<String> = plan.questions.iter().filter(|q| !keep(&q.owner)).map(asks).collect();
    plan.questions.retain(|q| keep(&q.owner));
    plan.answer(ask);
    plan.gone.retain(|g| keep(&g.owner));
    plan.forget(forget);
    undecided.extend(plan.questions.iter().map(asks).chain(plan.left.iter().cloned()));
    if plan.changes() > 0 {
        apply::export_once(host.as_ref(), state, db, kuma).map_err(Error::Monitors)?;
    }
    let report = apply::apply(host, config, &docker, state, db, kuma, &plan, &inventory)?;
    db.set_setting(SYNCED, &now.to_string());
    // what Kuma has after the changes: a notification made in this run is on the monitors now
    let after = kuma.refresh().map(|mut after| {
        after.db = inventory.db.clone();
        after
    });
    stands(db, &reached(config, db, after.as_ref().unwrap_or(&inventory), now, report.failed.len(), undecided)?);
    Ok(Synced { plan, report })
}

/// When the last sync with a login was (unix seconds).
const SYNCED: &str = "monitors.synced";

/// Where pushes go: `monitors.kuma.push_base`, else the Kuma URL.
fn push_base(host: &std::sync::Arc<dyn Host>, config: &Config) -> Option<String> {
    let kuma = &config.monitors.kuma;
    let base = if kuma.push_base.is_empty() { url(host, config).unwrap_or_default() } else { kuma.push_base.clone() };
    (!base.is_empty()).then(|| base.trim_end_matches('/').to_string())
}

/// The push URL of a token, without a query.
pub fn push_url(host: &std::sync::Arc<dyn Host>, config: &Config, token: &str) -> Option<String> {
    Some(format!("{}/api/push/{}", push_base(host, config)?, crate::net::encode(token)))
}

/// The push URL of the monitor bound to `owner`, without a query.
pub fn bound_push_url(host: &std::sync::Arc<dyn Host>, config: &Config, db: &Db, owner: &str) -> Option<String> {
    let token: String = db
        .conn()
        .query_row(
            "SELECT push_token FROM monitor_bindings WHERE owner = ?1 AND push_token IS NOT NULL",
            [owner],
            |r| r.get(0),
        )
        .ok()?;
    push_url(host, config, &token)
}

/// Push one status and one message to the push monitor bound to `owner`. `Ok` when Kuma took it;
/// otherwise why nothing was pushed — never a reason to fail what was being reported.
pub fn push(
    host: &std::sync::Arc<dyn Host>,
    config: &Config,
    db: &Db,
    owner: &str,
    status: &str,
    message: &str,
) -> Result<(), String> {
    let kuma = &config.monitors.kuma;
    if !kuma.enabled || push_base(host, config).is_none() {
        return Err("not pushed: no [monitors.kuma] url".to_string());
    }
    let Some(base) = bound_push_url(host, config, db, owner) else {
        return Err(format!("not pushed: no monitor for {owner} yet (`moi monitors sync` makes it)"));
    };
    remember_sent(db, host::unix_seconds(host.now()), owner, message);
    let url = format!("{base}?status={status}&msg={}&ping=", crate::net::encode(message));
    let client = crate::net::Client::new(std::sync::Arc::clone(host)).with_timeout(std::time::Duration::from_secs(15));
    let mut last = String::new();
    // one try and two retries, as `curl --retry 2` did
    for _ in 0..3 {
        match client.send("GET", &url, &[], None) {
            Ok(response) if response.is_success() => return Ok(()),
            Ok(response) => last = format!("HTTP {}", response.status),
            Err(e) => last = e.to_string(),
        }
    }
    Err(format!("push failed: {last}"))
}

/// What the daemon's look at the monitors came to.
#[derive(Debug, Clone, Default)]
pub struct Kept {
    /// What was changed, when something was.
    pub report: Option<apply::Report>,
    /// What waits for the owner: questions nobody was there to answer, copies, warnings.
    pub waiting: Vec<String>,
    /// Why nothing was looked at, or done.
    pub idle: Option<String>,
}

impl Kept {
    /// One line for `moi status` and the journal.
    pub fn summary(&self) -> String {
        let mut said = match (&self.report, &self.idle) {
            (Some(report), _) => report.summary(),
            (None, Some(idle)) => idle.clone(),
            (None, None) => "every monitor is as moi wants it".to_string(),
        };
        if !self.waiting.is_empty() {
            said.push_str(&format!("; {}", self.waiting.join("; ")));
        }
        said
    }
}

/// What the daemon does on its own: keep every monitor of moi's as moi wants it. It never asks, so
/// nothing happens to a monitor that is not moi's. It looks at Kuma's database first and logs in only
/// when there is something to do; `changed` says that something on the server just changed, which is
/// when a Kuma on another machine (no database to look at) is asked without waiting for its hour.
pub fn keep_in_sync(
    host: &std::sync::Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    changed: bool,
) -> Result<Kept, Error> {
    let idle = |why: &str| Ok(Kept { idle: Some(why.to_string()), ..Kept::default() });
    let settings = &config.monitors.kuma;
    if !settings.enabled {
        return idle("no [monitors.kuma]");
    }
    if settings.username.is_none() || settings.password.is_none() {
        return idle("no Uptime Kuma login yet: `moi monitors sync` asks for it");
    }
    // Only once the owner has synced by hand: the daemon keeps a set of monitors current, it does not
    // introduce one.
    if bindings(db)?.is_empty() {
        return idle("waiting for the first `moi monitors sync`");
    }
    // the job every five minutes and the one after a change never work on Kuma at the same time
    static ONE_AT_A_TIME: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _one = ONE_AT_A_TIME.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
    let docker = Docker::new(std::sync::Arc::clone(host));
    let now = host::unix_seconds(host.now());
    match local_inventory(host.as_ref(), config, &docker) {
        // look first without logging in: most of the time there is nothing to do
        Ok(local) => {
            if !local.db.is_empty() {
                look_for_foreign(host, db, &local.db);
            }
            let look = look(host.as_ref(), config, &docker, db, &local, true)?;
            remember(db, &local, &look.wanted, now, false)?;
            let plan = plan_for(config, db, &look, &local)?;
            note_held(db, &plan);
            if plan.changes() == 0 {
                let undecided = plan.questions.iter().map(asks).chain(plan.left.iter().cloned()).collect();
                stands(db, &reached(config, db, &local, now, 0, undecided)?);
                let mut waiting = plan.waiting();
                waiting.extend(plan.notes);
                return Ok(Kept { waiting, ..Kept::default() });
            }
        }
        Err(_) => {
            let last = db.setting(SYNCED).and_then(|at| at.parse::<i64>().ok()).unwrap_or(0);
            let due = now < last || now - last >= i64::try_from(EVERY_REMOTE.as_secs()).unwrap_or(i64::MAX);
            if !changed && !due {
                return idle(
                    "Uptime Kuma's database is not on this machine: looked at once an hour and after a change",
                );
            }
        }
    }
    // Kuma down or restarting is nothing to report: the next run does what this one could not
    let mut kuma = match connect(host, config) {
        Ok(kuma) => kuma,
        Err(e) => {
            unreached(db, now);
            return idle(&format!("not now ({e}): the next run does it"));
        }
    };
    let synced = match sync(host, config, state, db, &mut kuma, &|_| true, &mut |_| None, &mut |_| false) {
        Ok(synced) => synced,
        Err(Error::Monitors(e)) => {
            unreached(db, now);
            return idle(&format!("not now ({e}): the next run does it"));
        }
        Err(e) => return Err(e),
    };
    let changed = synced.plan.changes() > 0;
    let mut waiting = synced.plan.waiting();
    waiting.extend(synced.plan.notes);
    Ok(Kept { report: changed.then_some(synced.report), waiting, idle: None })
}
