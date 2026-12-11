//! Uptime Kuma: the monitors moi makes, keeps in sync and cleans up, and the questions it asks about
//! the ones it did not make (ARCHITECTURE.md § Monitors).

pub mod absent;
pub mod alerts;
pub mod apply;
pub mod install;
pub mod inventory;
pub mod kuma;
pub mod page;
pub mod socket;

use std::collections::{BTreeMap, BTreeSet};
use std::time::Duration;

use serde::{Deserialize, Serialize};

pub use absent::Absence;
pub use inventory::{Inventory, KumaMonitor, Whose};

use crate::config::Config;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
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
    (DEVBOX_DNS, "Cloudflare DDNS"),
    (ADGUARD, "AdGuard DNS"),
    (WATCHDOG, "Server Watchdog: Healthchecks.io"),
    ("service:dokploy", "Dokploy"),
    ("service:dokploy-postgres", "Dokploy Postgres"),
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

/// `uptime-kuma` → `Uptime Kuma`.
pub fn capital_case(name: &str) -> String {
    name.split(['-', '_', '.', ' '])
        .filter(|word| !word.is_empty())
        .map(|word| {
            let mut letters = word.chars();
            letters.next().map(|first| first.to_uppercase().chain(letters).collect::<String>()).unwrap_or_default()
        })
        .collect::<Vec<_>>()
        .join(" ")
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
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Web {
    pub retry: u64,
    pub timeout: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub keyword: Option<String>,
}

impl Desired {
    fn new(owner: impl Into<String>, name: impl Into<String>, kind: Kind, interval: u64, retries: u64) -> Self {
        Self {
            owner: owner.into(),
            name: name.into(),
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

/// What moi wants monitored, and what this look could not find out.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wanted {
    /// In plan order.
    pub rows: Vec<Desired>,
    /// Prefixes of owner keys that could not be judged, because Docker or the machine did not answer.
    /// Monitors of such keys are left exactly as they are in this run: an error is not "gone".
    pub unjudged: Vec<&'static str>,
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

/// What an owner key stands for, in words.
fn what(owner: &str) -> String {
    match owner.split_once(':') {
        Some(("container", name)) => format!("the container {name}"),
        Some(("service", name)) => format!("the service {name}"),
        _ if owner == ADGUARD => "AdGuard Home".to_string(),
        _ => owner.to_string(),
    }
}

/// This server's address on its LAN: the source address of the interface the default route leaves by.
fn lan_address(host: &dyn Host) -> Option<String> {
    let out = host.run(&Cmd::new("ip").args(["route"]).timeout(Duration::from_secs(10))).ok()?;
    let routes = out.stdout_str().into_owned();
    let field = |line: &str, key: &str| {
        let mut words = line.split_whitespace();
        words.find(|w| *w == key).and_then(|_| words.next()).map(str::to_string)
    };
    let device = routes.lines().find(|l| l.starts_with("default ")).and_then(|l| field(l, "dev"))?;
    routes
        .lines()
        .filter(|l| !l.starts_with("default ") && field(l, "dev").as_deref() == Some(device.as_str()))
        .find_map(|l| field(l, "src"))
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
                Some(_) => out.push(Desired::push(DEVBOX_DNS, "Cloudflare DDNS", 600)),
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
        let path = if entry.health.is_empty() { "/" } else { entry.health.as_str() };
        if asked.contains(&format!("https://{}{path}", entry.name)) {
            continue;
        }
        let kind = if entry.keyword.is_some() { Kind::Keyword } else { Kind::Http };
        out.push(Desired {
            url: Some(format!("https://{}{path}", entry.name)),
            web: Some(Web { retry: 20, timeout: 48, keyword: entry.keyword.clone() }),
            ..Desired::new(entry.monitor(), entry.name.clone(), kind, 60, 2)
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
    if containers.iter().any(|c| c["Config"]["Image"].as_str().is_some_and(|image| image.contains("adguardhome"))) {
        match lan_address(host) {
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
            for name in SERVICES {
                let Some(service) = services.iter().find(|s| s["Spec"]["Name"] == name) else { continue };
                let updating = service["UpdateStatus"]["State"].as_str().is_some_and(|state| state != "completed");
                let mut running = containers
                    .iter()
                    .filter(|c| label(c, "com.docker.swarm.service.name") == name && c["State"]["Running"] == true);
                // one running task and no update under way: that container is the service
                let container = match (running.next(), running.next()) {
                    (Some(task), None) if !updating => Some(name_of(task)),
                    _ => None,
                };
                let owner = format!("service:{name}");
                let title = fixed_name(&owner).unwrap_or(name);
                out.push(Desired { container, ..Desired::new(owner, title, Kind::Docker, 60, 1) });
            }
        }
        Err(_) => wanted.unjudged.push("service:"),
    }
    for container in &containers {
        let swarm_task = !label(container, "com.docker.swarm.task.id").is_empty();
        let restarts =
            !matches!(container["HostConfig"]["RestartPolicy"]["Name"].as_str().unwrap_or_default(), "" | "no");
        let name = name_of(container);
        if swarm_task || !restarts || name.is_empty() {
            continue;
        }
        // `my-app` and `my_app` read the same in capital case: the second keeps its plain name
        let title = Some(capital_case(&name)).filter(|title| !out.iter().any(|d| d.name == *title));
        out.push(Desired {
            container: Some(name.clone()),
            ..Desired::new(format!("container:{name}"), title.unwrap_or_else(|| name.clone()), Kind::Docker, 60, 1)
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

    /// The question as it is asked.
    pub fn text(&self) -> String {
        if self.beside() {
            format!(
                "Uptime Kuma already has \"{}\", which moi did not make. It {}. moi makes its own in any case, because only moi can feed it.\nReplace it (its history goes), or keep it as yours beside moi's? [r/K] ",
                self.monitor, self.why
            )
        } else {
            format!(
                "Uptime Kuma already has \"{}\", which moi did not make. It {}.\nReplace it (its history goes), or keep it as yours? [r/K] ",
                self.monitor, self.why
            )
        }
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

/// What a monitor does differently from what moi wants, as `what: have → want` (empty: it is right).
fn differences(config: &Config, m: &KumaMonitor, want: &Desired, inventory: &Inventory) -> Vec<String> {
    let mut differs = Vec::new();
    let mut number = |what: &str, have: Option<i64>, want: u64| {
        if have.and_then(|h| u64::try_from(h).ok()) != Some(want) {
            differs.push(format!("{what} {} → {want}", have.map_or_else(|| "none".to_string(), |h| h.to_string())));
        }
    };
    number("interval", m.interval, want.interval);
    number("retries", m.retries, want.retries);
    if want.kind == Kind::Dns {
        number("port", m.port, 53);
    }
    let mut text = |what: &str, have: &Option<String>, want: &Option<String>| {
        if want.is_some() && have != want {
            differs.push(format!(
                "{what} {} → {}",
                have.as_deref().unwrap_or("none"),
                want.as_deref().unwrap_or_default()
            ));
        }
    };
    text("name", &Some(m.name.clone()), &Some(want.name.clone()));
    text("container", &m.docker_container, &want.container);
    if want.owner == WATCHDOG {
        // whoever has a watchdog's address can keep it quiet: it is never printed
        let shown = |url: &Option<String>| url.as_ref().map(|_| "the address it pings (not shown)".to_string());
        if m.url != want.url {
            text("url", &shown(&m.url), &shown(&want.url).map(|s| s.replace("it pings", "moi was given")));
        }
    } else {
        text("url", &m.url, &want.url);
    }
    text("asks for", &m.hostname, &want.hostname);
    text("dns server", &m.dns_server, &want.dns_server);
    if want.kind == Kind::Dns {
        text("record type", &m.dns_type, &Some("A".to_string()));
    }
    if want.kind == Kind::Docker
        && let Some(host) = inventory.docker_hosts.iter().find(|h| h.name == config.monitors.kuma.docker_host)
        && m.docker_host != Some(host.id)
    {
        differs.push(format!("docker host → {}", host.name));
    }
    // an empty list means: leave the notifications as they are
    let configured = &config.monitors.kuma.notifications;
    if !configured.is_empty() {
        let known = |name: &&String| inventory.notifications.iter().any(|(_, have)| have == *name);
        let want: BTreeSet<&String> = configured.iter().filter(known).collect();
        let have: BTreeSet<&String> = m.notifications.iter().collect();
        if want != have {
            let list = |set: &BTreeSet<&String>| {
                if set.is_empty() {
                    "none".to_string()
                } else {
                    set.iter().map(|n| n.as_str()).collect::<Vec<_>>().join(", ")
                }
            };
            differs.push(format!("notifications {} → {}", list(&have), list(&want)));
        }
    }
    differs
}

/// What creating a monitor would make, in a few words.
fn creation(config: &Config, want: &Desired) -> String {
    match want.kind {
        Kind::Push => format!("expects a push every {}s", want.interval),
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
    };
    for want in &wanted.rows {
        if let Some(m) = chosen.get(want.owner.as_str()) {
            // a type cannot be changed in place without losing what the monitor is
            if m.kind != want.kind.as_str() {
                plan.left.push(format!("monitor \"{}\" of another type than moi wants in", m.name));
                plan.warnings.push(format!(
                    "\"{}\" is moi's ({}) and a {} monitor, where moi wants a {} monitor: the type of a monitor cannot be changed in place, so nothing is changed. Delete it in Uptime Kuma and moi makes it again",
                    m.name, want.owner, m.kind, want.kind.as_str()
                ));
                continue;
            }
            let differs = differences(config, m, want, inventory);
            if !differs.is_empty() {
                plan.steps.push(step(Action::Update, m, &want.owner, differs.join(", "), Some(want)));
            }
            // paused by the owner stays paused: moi resumes only what it paused itself
            if !m.active && bindings.iter().any(|b| b.owner == want.owner && b.paused_by_moi) {
                plan.steps.push(step(Action::Resume, m, &want.owner, format!("{} is back", what(&want.owner)), None));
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
        };
        // made before, and Kuma's answer was lost before it got its tag: finished, not made twice
        let half_made = inventory.monitors.iter().find(|m| {
            pending.contains(&want.owner)
                && m.owner_key() == Some(want.owner.as_str())
                && m.kind == want.kind.as_str()
                && m.tags.is_empty()
        });
        if let Some(m) = half_made {
            plan.steps.push(create(
                "made in an earlier run that lost Uptime Kuma's answer: finished now".to_string(),
                Some(m.id),
            ));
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
    // moi's monitors for what moi no longer wants
    for (owner, m) in chosen.iter().filter(|(owner, _)| !wanted.has(owner) && wanted.judged(owner)) {
        let switched_off = !ends_by_itself(owner) || (!config.monitors.kuma.containers && *owner != ADGUARD);
        if switched_off {
            plan.steps.push(step(Action::Delete, m, owner, format!("{} is switched off", what(owner)), None));
            continue;
        }
        let absence = absences.get(*owner).copied().unwrap_or_default();
        if absence.delete() {
            let detail = format!("{} has been gone for {} days", what(owner), absent::DELETE_AFTER / 86_400);
            plan.steps.push(step(Action::Delete, m, owner, detail, None));
        } else if absence.pause() && m.active {
            plan.steps.push(step(Action::Pause, m, owner, format!("{} is gone", what(owner)), None));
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
    /// The plan as the table `moi monitors sync` prints: one line for each change.
    pub fn render(&self) -> String {
        if self.steps.is_empty() {
            return String::new();
        }
        let rows: Vec<[String; 4]> = self
            .steps
            .iter()
            .map(|s| [s.action.as_str().to_string(), s.monitor.clone(), s.kind.clone(), s.detail.clone()])
            .collect();
        table(["ACTION", "MONITOR", "TYPE", "DETAIL"], &rows)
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
                    desired: Some(want),
                });
            }
        }
        self.questions = open;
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
            "monitors are not configured: on this server, sudo moi init monitors sets up Uptime Kuma (it uses the one that runs, or installs one)"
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

/// Log in to Kuma's socket API with the configured user.
pub fn connect(host: &std::sync::Arc<dyn Host>, config: &Config) -> Result<kuma::Kuma, Error> {
    let settings = &config.monitors.kuma;
    if !settings.enabled {
        return Err(Error::Usage(
            "monitors are not configured: `moi init` sets Uptime Kuma up (its group is `monitors`)".to_string(),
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
            "changing monitors needs an Uptime Kuma login: on this server, at a terminal, sudo moi init monitors asks for it and tries it (`moi monitors sync --dry-run` works without)".to_string(),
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
    let wanted = desired(host, config, docker, db);
    let boot = boot(host);
    if !record {
        return Ok(Look { wanted, absences: absent::read(db, &boot)? });
    }
    let (chosen, _) = mine(inventory, &bindings(db)?);
    let missing: Vec<String> = chosen
        .keys()
        .filter(|owner| ends_by_itself(owner) && !wanted.has(owner))
        .map(|owner| (*owner).to_string())
        .collect();
    let now = host::unix_seconds(host.now());
    let absences =
        absent::observe(db, now, &boot, &missing, &|owner| wanted.judged(owner), credit(!inventory.db.is_empty()))?;
    Ok(Look { wanted, absences })
}

/// The plan for what a look found and what Kuma has.
pub fn plan_for(config: &Config, db: &Db, look: &Look, inventory: &Inventory) -> Result<Plan, Error> {
    Ok(plan(config, &look.wanted, inventory, &bindings(db)?, &look.absences, &pending(db)))
}

/// Write down which monitor in Kuma is whose: the id and push token of every monitor of moi's. Kuma is
/// the truth, so an empty `moi.db` is filled again from it, and nothing is created for that.
pub fn remember(db: &Db, inventory: &Inventory, wanted: &Wanted, now: i64) -> Result<(), Error> {
    let known = bindings(db)?;
    let (chosen, _) = mine(inventory, &known);
    for (owner, m) in &chosen {
        let same = known.iter().any(|b| b.owner == *owner && b.kuma_id == Some(m.id) && b.push_token == m.push_token);
        if !same {
            apply::bind(db, owner, m.id, m.push_token.as_deref(), now)?;
        }
    }
    // what is neither in Kuma nor wanted is over; a wanted one keeps its token for when it is made again
    for binding in known.iter().filter(|b| !chosen.contains_key(b.owner.as_str()) && !wanted.has(&b.owner)) {
        if wanted.judged(&binding.owner) {
            apply::unbind(db, &binding.owner)?;
        }
    }
    Ok(())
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
pub fn sync(
    host: &std::sync::Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    kuma: &mut kuma::Kuma,
    keep: &dyn Fn(&str) -> bool,
    ask: &mut dyn FnMut(&Question) -> Option<Answer>,
) -> Result<Synced, Error> {
    let docker = Docker::new(std::sync::Arc::clone(host));
    let mut inventory = kuma.inventory().map_err(Error::Monitors)?;
    // heartbeats and the time between looks come from Kuma's own database, where there is one
    inventory.db = inventory::locate(host.as_ref(), &docker).unwrap_or_default();
    let look = look(host.as_ref(), config, &docker, db, &inventory, true)?;
    let now = host::unix_seconds(host.now());
    remember(db, &inventory, &look.wanted, now)?;
    let mut plan = plan_for(config, db, &look, &inventory)?;
    plan.steps.retain(|s| keep(&s.owner));
    // a sync of a part leaves the questions about the rest as open as they were
    let mut undecided: Vec<String> = plan.questions.iter().filter(|q| !keep(&q.owner)).map(asks).collect();
    plan.questions.retain(|q| keep(&q.owner));
    plan.answer(ask);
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
            let look = look(host.as_ref(), config, &docker, db, &local, true)?;
            remember(db, &local, &look.wanted, now)?;
            let plan = plan_for(config, db, &look, &local)?;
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
    let synced = match sync(host, config, state, db, &mut kuma, &|_| true, &mut |_| None) {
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
