//! The names the server's apps answer to: `<name>.home` on the LAN for every container with a web
//! page, kept by the daemon ([`lan`]), and public names behind the tunnel and Cloudflare Access, made
//! one at a time by `moi route add` ([`public`]). Both are routes in the reverse proxy that already
//! runs here ([`crate::proxy`]); a public one also has its pieces at Cloudflare
//! ([`crate::cloudflare::pieces`]) and a monitor ([`crate::monitors`]).
//!
//! Spec: ARCHITECTURE.md § Routes.

pub mod doubles;
pub mod lan;
pub mod others;
pub mod public;
pub mod recheck;
pub mod test;
pub mod wildcard;

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::Paths;
use crate::docker::Docker;
use crate::host::Host;
use crate::proxy::{self, Found, Kind, Login, Paths as RoutePaths, Proxy, Route, Scheme, To, Write};
use crate::state::db::Db;
use crate::talk::{Change, Place, Question, Steps};

/// What work on the names needs of moi.
#[derive(Debug)]
pub struct Cx<'a> {
    pub host: &'a std::sync::Arc<dyn Host>,
    pub loaded: &'a crate::config::Loaded,
    pub state: &'a crate::state::StateDir,
    pub db: &'a Db,
}

/// The setting of `moi.db` that holds the [`Book`].
pub const KEY: &str = "routes";
/// The secret the password of Nginx Proxy Manager is kept under, unless `[routes]` names another.
pub const NPM_SECRET: &str = "nginx_proxy_manager_password";
/// How often the daemon looks at the names.
pub const EVERY: Duration = Duration::from_secs(300);
/// How many names that came and went are remembered for the screen.
const LATELY: usize = 20;

/// Who may open a public name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, clap::ValueEnum)]
#[serde(rename_all = "lowercase")]
pub enum Who {
    /// Only you, after the sign-in of Cloudflare Access.
    Me,
    /// Everybody: nothing stands in front of the app but itself.
    Anyone,
}

impl Who {
    pub fn words(self) -> &'static str {
        match self {
            Who::Me => "only me",
            Who::Anyone => "anyone",
        }
    }
}

/// One name of moi's, as `moi.db` remembers it. The proxy's own record of the route and the marks at
/// Cloudflare say what exists; this says what the user asked for.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// The whole host name.
    pub name: String,
    pub public: bool,
    /// The container it is the name of; empty for what runs on the server itself.
    #[serde(default)]
    pub container: String,
    pub to: To,
    /// The app's name for people, for the names of what belongs to the route.
    pub app: String,
    pub who: Who,
    /// The path that says whether the app is well; empty: none.
    #[serde(default)]
    pub health: String,
    /// Paths everybody reaches without the sign-in.
    #[serde(default)]
    pub open: Vec<String>,
    /// Paths nobody reaches through this name.
    #[serde(default)]
    pub blocked: Vec<String>,
    /// When not empty: the only paths reached through this name.
    #[serde(default)]
    pub only: Vec<String>,
    /// What the answer at `health` holds.
    #[serde(default)]
    pub keyword: Option<String>,
    /// It answers in place of somebody else's route in the proxy, after the user said so.
    #[serde(default)]
    pub over: bool,
    /// Why it does not work, as the last look found it.
    #[serde(default)]
    pub problem: Option<String>,
    /// Its container is a swarm service's task, whose name changes with every update: nothing may
    /// be told apart by that name (a card in Homepage is known by its address instead).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub task: bool,
    /// Whether AdGuard Home answers the name with this server's own address, so that at home nothing
    /// goes through Cloudflare (ARCHITECTURE.md § The house). `None`: never asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub home: Option<bool>,
    /// The monitor and the health check send the key the app publishes to every browser (an app's
    /// publishable key), read from the app each time and never kept by moi (ARCHITECTURE.md § Routes, Keys an
    /// app publishes). Never a secret key.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub key: bool,
    /// The tunnel leads it straight to a service of moi's own on this server, which listens on this machine
    /// only: the reverse proxy, perhaps a container that cannot reach it, has no route for it
    /// (ARCHITECTURE.md § Routes, moi's own app).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub direct: bool,
}

impl Entry {
    /// The one `moi route add` that makes this public name again as it is: its container, the whole
    /// name, and every setting a flag says (the port, who may open it, the health path, the paths open,
    /// refused or alone let through, the keyword, how it is reached at home, the key the monitor sends,
    /// video), so that it comes back with the same sign-in, record and monitor. `route remove`, its DNS
    /// record's change and `moi uninstall` name it.
    #[must_use]
    pub fn add_command(&self) -> String {
        if self.direct {
            return "`moi init app`".to_string();
        }
        let mut words = vec!["moi route add".to_string()];
        if !self.container.is_empty() {
            words.push(self.container.clone());
        }
        words.push(format!("--name {}", self.name));
        if let To::Container { port, .. } | To::Host { port } = &self.to {
            words.push(format!("--port {port}"));
        }
        words.push(format!("--who {}", if self.who == Who::Anyone { "anyone" } else { "me" }));
        words.push(format!(
            "--health {}",
            if self.health.is_empty() { "none".to_string() } else { crate::snapshot::sh_quote(&self.health) }
        ));
        let paths = |list: &[String]| if list.is_empty() { "none".to_string() } else { list.join(",") };
        if self.who == Who::Me {
            words.push(format!("--public {}", paths(&self.open)));
        }
        if !self.blocked.is_empty() {
            words.push(format!("--block {}", paths(&self.blocked)));
        }
        if !self.only.is_empty() {
            words.push(format!("--only {}", paths(&self.only)));
        }
        if let Some(keyword) = &self.keyword {
            words.push(format!("--keyword {}", crate::snapshot::sh_quote(keyword)));
        }
        if let Some(home) = self.home {
            words.push(format!("--at-home {}", if home { "direct" } else { "cloudflare" }));
        }
        if self.key {
            words.push("--health-key publishable".to_string());
        }
        if crate::apps::named(&self.app).is_some_and(|app| app.large) {
            words.push("--video public".to_string());
        }
        words.push("--yes".to_string());
        format!("`{}`", words.join(" "))
    }

    /// moi's owner key for the route in the proxy.
    pub fn key(&self) -> String {
        if self.public { format!("public:{}", self.name) } else { format!("lan:{}", self.container) }
    }

    /// The route in the proxy. A public name is behind the tunnel, which speaks HTTPS to the proxy.
    pub fn route(&self) -> Route {
        let paths = if !self.only.is_empty() {
            RoutePaths::Only(self.only.clone())
        } else if !self.blocked.is_empty() {
            RoutePaths::Refuse(self.blocked.clone())
        } else {
            RoutePaths::All
        };
        Route {
            host: self.name.clone(),
            to: self.to.clone(),
            scheme: if self.public { Scheme::Https } else { Scheme::Http },
            paths,
            key: self.key(),
        }
    }

    pub fn port(&self) -> u16 {
        match &self.to {
            To::Container { port, .. } | To::Host { port } => *port,
            To::Redirect(_) => 0,
        }
    }

    /// The owner key of its monitor.
    pub fn monitor(&self) -> String {
        format!("route:{}", self.name)
    }

    /// The paths that are open to everybody although the name is behind the sign-in: the health path
    /// first, where no other open path covers it.
    pub fn bypassed(&self) -> Vec<String> {
        if self.who != Who::Me {
            return Vec::new();
        }
        let mut paths = Vec::new();
        if !self.health.is_empty() && !self.open.iter().any(|open| below(&self.health, open)) {
            paths.push(self.health.clone());
        }
        paths.extend(self.open.iter().cloned());
        paths
    }
}

/// What the user's settings of a public name were and are, as one change: a setting a command saves
/// is a change of its own (ARCHITECTURE.md § How moi talks). `None` when they are the same.
pub fn settings_changed(old: &Entry, new: &Entry, why: &str) -> Option<Change> {
    let paths = |p: &[String]| if p.is_empty() { "none".to_string() } else { p.join(" ") };
    let or_none = |s: &str| if s.is_empty() { "none".to_string() } else { s.to_string() };
    let home = |h: Option<bool>| match h {
        Some(true) => "direct",
        _ => "cloudflare",
    };
    let fields: [(&str, &str, String, String); 8] = [
        ("port", "--port", old.port().to_string(), new.port().to_string()),
        ("who", "--who", format!("{:?}", old.who).to_lowercase(), format!("{:?}", new.who).to_lowercase()),
        ("health path", "--health", or_none(&old.health), or_none(&new.health)),
        ("open to all", "--public", paths(&old.open), paths(&new.open)),
        ("refused", "--block", paths(&old.blocked), paths(&new.blocked)),
        ("only", "--only", paths(&old.only), paths(&new.only)),
        (
            "keyword",
            "--keyword",
            old.keyword.clone().unwrap_or_else(|| "none".into()),
            new.keyword.clone().unwrap_or_else(|| "none".into()),
        ),
        ("at home", "--at-home", home(old.home).to_string(), home(new.home).to_string()),
    ];
    let mut fields: Vec<(&str, &str, String, String)> = fields.into_iter().filter(|(_, _, a, b)| a != b).collect();
    if old.key != new.key {
        let said = |k: bool| if k { "publishable" } else { "none" }.to_string();
        fields.push(("key of the monitor", "--health-key", said(old.key), said(new.key)));
    }
    if fields.is_empty() {
        return None;
    }
    let before = fields.iter().map(|f| format!("{} {}", f.0, f.2)).collect::<Vec<_>>().join(", ");
    let after = fields.iter().map(|f| format!("{} {}", f.0, f.3)).collect::<Vec<_>>().join(", ");
    // as a shell takes it: paths go in one word, and what holds a space in quotes
    let word = |flag: &str, value: &str| match flag {
        "--public" | "--block" | "--only" => value.replace(' ', ","),
        _ => crate::snapshot::sh_quote(value),
    };
    let undo = fields.iter().map(|f| format!("{} {}", f.1, word(f.1, &f.2))).collect::<Vec<_>>().join(" ");
    Some(
        Change::new(Place::Server, format!("the settings of the public name {}", new.name), why)
            .before(before)
            .after(after)
            .undo(format!("`moi route edit {} {undo}`", new.name)),
    )
}

/// Whether `path` is `under` or below it.
pub fn below(path: &str, under: &str) -> bool {
    let under = under.trim_end_matches('/');
    path == under || path.starts_with(&format!("{under}/"))
}

/// A name that came or went.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: i64,
    pub name: String,
    pub came: bool,
}

/// How long a container has been seen missing, counted as the monitors count it (ARCHITECTURE.md
/// § Monitors, What is gone): only the time moi looked and Docker answered, since this boot.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Missing {
    pub boot: String,
    pub seconds: i64,
    pub last: i64,
}

/// What `moi.db` remembers of the names.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Book {
    pub names: Vec<Entry>,
    /// Containers whose name on the LAN the user switched off.
    #[serde(default)]
    pub off: Vec<String>,
    /// Containers that publish nothing, which the user gave a name all the same.
    #[serde(default)]
    pub on: Vec<String>,
    /// The first part of a container's LAN name, where the user chose it.
    #[serde(default)]
    pub labels: BTreeMap<String, String>,
    /// The port of a container's page, where the user said it.
    #[serde(default)]
    pub ports: BTreeMap<String, u16>,
    /// What a look found on a container's ports, by the container's id and start: asked once.
    #[serde(default)]
    pub pages: BTreeMap<String, Option<u16>>,
    #[serde(default)]
    pub missing: BTreeMap<String, Missing>,
    #[serde(default)]
    pub lately: Vec<Event>,
    /// The containers (and `DevRex` and `devbox`, for the devbox's app and its editor) the user wants no card in Homepage for
    /// (ARCHITECTURE.md § Homepage cards).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub no_card: Vec<String>,
    /// Why no name can be written at all (no proxy, a proxy moi cannot write to), as last seen.
    #[serde(default)]
    pub stopped: Option<String>,
    /// When the names were last looked at.
    #[serde(default)]
    pub looked: i64,
    /// What `moi.db` held when this was loaded (`state::record`): no part of the record.
    #[serde(skip)]
    pub base: crate::state::record::Base,
}

impl Book {
    pub fn load(db: &Db) -> Self {
        crate::state::record::load(db, KEY, |book: &Self| &book.base)
    }

    /// The daemon's look and the user's commands both save the book: what another saved since this
    /// one was loaded stays (`state::record::save`).
    pub fn save(&self, db: &Db) {
        crate::state::record::save(db, KEY, self, &self.base);
    }

    pub fn entry(&self, name: &str) -> Option<&Entry> {
        self.names.iter().find(|e| e.name == name)
    }

    /// Put an entry in the place of the one with its name, or at its place in name order.
    pub fn put(&mut self, entry: Entry) {
        self.names.retain(|e| e.name != entry.name);
        self.names.push(entry);
        self.names.sort_by(|a, b| a.name.cmp(&b.name));
    }

    pub fn take(&mut self, name: &str) -> Option<Entry> {
        let at = self.names.iter().position(|e| e.name == name)?;
        Some(self.names.remove(at))
    }

    pub fn note(&mut self, at: i64, name: &str, came: bool) {
        self.lately.push(Event { at, name: name.to_string(), came });
        let surplus = self.lately.len().saturating_sub(LATELY);
        self.lately.drain(..surplus);
    }
}

/// Where a route's container is reached from this server: its address on the shared network
/// (`[network] shared`), else on another network that is not an overlay network, which this server
/// cannot reach (Docker's overlay networks live between swarm nodes). For a swarm service (a route
/// by its name) the container is its running task. `Err` says why there is no address to ask.
pub fn address_of(docker: &Docker, name: &str, shared: Option<&str>) -> Result<String, String> {
    let container = docker.container(name).ok().filter(|c| !c.is_null()).or_else(|| {
        docker
            .containers_inspect()
            .ok()?
            .into_iter()
            .find(|c| lan::is_container(name, c) && c["State"]["Running"] == true)
    });
    let Some(container) = container else { return Err(format!("{name} has no address: is it running?")) };
    let overlay: Vec<String> = docker
        .networks()
        .unwrap_or_default()
        .iter()
        .filter(|n| n["Driver"] == "overlay")
        .filter_map(|n| n["Name"].as_str().map(str::to_string))
        .collect();
    let mut networks: Vec<(String, String)> = container["NetworkSettings"]["Networks"]
        .as_object()
        .into_iter()
        .flatten()
        .filter_map(|(network, n)| {
            n["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(|ip| (network.clone(), ip.to_string()))
        })
        .collect();
    if networks.is_empty() {
        return Err(format!("{name} has no address: is it running?"));
    }
    // the shared network first, then the others in a stable order
    networks.sort_by_key(|(network, _)| (Some(network.as_str()) != shared, network.clone()));
    networks.iter().find(|(network, _)| !overlay.contains(network)).map(|(_, ip)| ip.clone()).ok_or_else(|| {
        format!(
            "{name} is only on overlay networks ({}), which this server cannot reach",
            networks.iter().map(|(n, _)| n.as_str()).collect::<Vec<_>>().join(", ")
        )
    })
}

/// Why a health path did not pass: the app answered it wrongly, or this server could not ask it (the
/// app is down, or only on an overlay network), which says nothing about the path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Health {
    Wrong(String),
    Unreached(String),
}

/// Ask a name's health path the way moi's own route passes it on: the same path, unchanged, at the
/// container's port (or the server's), with the name as the `Host`. Moi's route rewrites nothing, so
/// what another proxy's router once did to a path (`/status` → `/api/health`) does not count. Success
/// is a 2xx, holding `keyword` where there is one. `Err` says what the app answered, or that this
/// server could not ask it.
#[allow(clippy::too_many_arguments)]
pub fn health_answers(
    host: &std::sync::Arc<dyn Host>,
    docker: &Docker,
    shared: Option<&str>,
    to: &To,
    name: &str,
    app: &str,
    health: &str,
    keyword: Option<&str>,
    header: Option<(&str, &str)>,
) -> Result<String, Health> {
    let (at, port, what) = match to {
        To::Container { name: container, port } => {
            (address_of(docker, container, shared).map_err(Health::Unreached)?, *port, container.clone())
        }
        To::Host { port } => ("127.0.0.1".to_string(), *port, "this server".to_string()),
        To::Redirect(_) => return Ok("a redirect: nothing behind it".to_string()),
    };
    let client = crate::net::Client::new(std::sync::Arc::clone(host)).with_timeout(Duration::from_secs(10));
    let headers: Vec<(String, String)> = header.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let answer = client
        .send_as("GET", &format!("http://{at}:{port}{health}"), Some(name), &headers, None)
        .map_err(|e| Health::Unreached(format!("{what} does not answer on port {port}: {e}")))?;
    let text = answer.text();
    let start: String = text.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(80).collect();
    let said = if start.is_empty() { String::new() } else { format!(": \"{start}\"") };
    // a path behind the app's key fails for a monitor that does not send it
    if matches!(answer.status, 401 | 403) {
        let why = crate::apps::asks_key(app, health).unwrap_or_else(|| "this path needs the app's key".to_string());
        let sent = if header.is_some() { ", though moi sent the key the app publishes" } else { "" };
        return Err(Health::Wrong(format!("{what} answers HTTP {} at {health}: {why}{sent}", answer.status)));
    }
    if !answer.is_success() {
        return Err(Health::Wrong(format!("{what} answers HTTP {} at {health}{said}", answer.status)));
    }
    match keyword {
        Some(word) if !text.contains(word) => {
            Err(Health::Wrong(format!("{what} answers HTTP {} at {health} without \"{word}\"{said}", answer.status)))
        }
        _ => Ok(format!("{what} answers HTTP {} at {health}", answer.status)),
    }
}

/// A path that answers as any made-up path under the same parent does, so that a monitor there could
/// not tell whether the app works (Uptime Kuma answers 200 with its page for anything under
/// `/assets`). `Some(the parent)` when it does.
#[allow(clippy::too_many_arguments)]
pub fn like_any_path(
    host: &std::sync::Arc<dyn Host>,
    docker: &Docker,
    shared: Option<&str>,
    to: &To,
    name: &str,
    health: &str,
    header: Option<(&str, &str)>,
) -> Option<String> {
    let (at, port) = match to {
        To::Container { name: container, port } => (address_of(docker, container, shared).ok()?, *port),
        To::Host { port } => ("127.0.0.1".to_string(), *port),
        To::Redirect(_) => return None,
    };
    let parent = match health.trim_end_matches('/').rsplit_once('/') {
        Some(("", _)) | None => "/".to_string(),
        Some((parent, _)) => format!("{parent}/"),
    };
    let made_up = format!("{parent}moi-made-up-{}", unix(host.as_ref()));
    let client = crate::net::Client::new(std::sync::Arc::clone(host)).with_timeout(Duration::from_secs(10));
    let headers: Vec<(String, String)> = header.into_iter().map(|(k, v)| (k.to_string(), v.to_string())).collect();
    let ask = |path: &str| client.send_as("GET", &format!("http://{at}:{port}{path}"), Some(name), &headers, None).ok();
    let (real, fake) = (ask(health)?, ask(&made_up)?);
    (real.status == fake.status && real.text() == fake.text()).then_some(parent)
}

/// What stands behind a route's container: the app (the page's, or the one whose gateway it is), the
/// images that run in its compose project, and their environments.
#[derive(Debug, Clone, Default)]
pub struct Behind {
    pub app: Option<&'static crate::apps::App>,
    /// The route leads to the app's gateway.
    pub gateway: bool,
    pub images: Vec<String>,
    pub envs: Vec<serde_json::Value>,
}

impl Behind {
    /// Look at `container` (or the running task of the service of that name) and its project.
    pub fn of(docker: &Docker, container: &str) -> Self {
        let Ok(all) = docker.containers_inspect() else { return Self::default() };
        let running = |c: &&serde_json::Value| c["State"]["Running"] == true;
        let named = |c: &&serde_json::Value| lan::is_container(container, c);
        let Some(c) = all.iter().filter(running).find(named).or_else(|| all.iter().find(named)) else {
            return Self::default();
        };
        let project = c["Config"]["Labels"]["com.docker.compose.project"].as_str().unwrap_or_default();
        let together: Vec<&serde_json::Value> = if project.is_empty() {
            vec![c]
        } else {
            all.iter()
                .filter(running)
                .filter(|o| o["Config"]["Labels"]["com.docker.compose.project"] == project)
                .collect()
        };
        let image = |c: &serde_json::Value| c["Config"]["Image"].as_str().unwrap_or_default().to_string();
        let images: Vec<String> = together.iter().map(|c| image(c)).collect();
        let fronted = crate::apps::fronted(&image(c), images.iter().map(String::as_str));
        Self {
            app: fronted.map(|(app, _)| app).or_else(|| crate::apps::lookup(&image(c))),
            gateway: fronted.is_some(),
            images,
            envs: together.iter().map(|c| c["Config"]["Env"].clone()).collect(),
        }
    }

    /// The table's keyless health paths for what the route leads to, of the services that run here.
    pub fn healths(&self) -> Vec<&'static str> {
        let Some(app) = self.app else { return Vec::new() };
        let path = match (self.gateway, app.front) {
            (true, Some(front)) => front.health,
            _ => app.health,
        };
        [path]
            .into_iter()
            .filter(|p| !p.is_empty() && *p != "/" && app.served(p, self.images.iter().map(String::as_str)))
            .collect()
    }

    /// Whether `path` leads to a service that runs here.
    pub fn serves(&self, path: &str) -> bool {
        self.app.is_none_or(|app| app.served(path, self.images.iter().map(String::as_str)))
    }

    /// The key the app publishes, with its header: `Ok(None)` where it has none.
    ///
    /// # Errors
    /// When the variable that should hold it holds something else (a secret key).
    pub fn key(&self) -> Result<Option<(&'static str, String)>, String> {
        let Some(app) = self.app else { return Ok(None) };
        let Some(keys) = app.keys else { return Ok(None) };
        Ok(app.publishable_key(&self.envs)?.map(|key| (keys.header, key)))
    }
}

/// What puts a name's health right, as moi saw it answer: the change of `moi route edit`, what it
/// makes the monitor check, and the entry's fields after it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// `--health` or `--health-key`.
    pub flag: &'static str,
    pub value: String,
    /// What the monitor checks after it, in words.
    pub says: String,
    pub health: String,
    pub key: bool,
    pub keyword: Option<String>,
}

/// What the monitor of a public name checks, in words: its address, the header it sends (by name
/// only) and what counts as up; or why it has none.
pub fn monitor_words(entry: &Entry, header: Option<&str>) -> String {
    // the monitor moi makes for it (`monitors::desired`): a push monitor the daemon's look at the name
    // reports to, which is a monitor and is said as one
    if entry.health.is_empty() && entry.who == Who::Me {
        return format!(
            "a push monitor in Uptime Kuma, which the daemon reports to after asking {} through the proxy here every {} minutes: behind Cloudflare's sign-in, a monitor from outside would see only the sign-in page, up whether {} works or not",
            entry.name,
            EVERY.as_secs() / 60,
            entry.app
        );
    }
    let path = if entry.health.is_empty() { "/" } else { entry.health.as_str() };
    let sends =
        header.map_or_else(String::new, |h| format!(", sending {}'s publishable key in the header {h}", entry.app));
    let up = match &entry.keyword {
        Some(word) => format!("up on an answer of 2xx that holds \"{word}\""),
        None => "up on an answer of 2xx".to_string(),
    };
    format!("a monitor in Uptime Kuma on https://{}{path}{sends}; {up}", entry.name)
}

/// The best way to put right a health path that `why` says is answered wrongly: a keyless path of the
/// table's that answers here, else (for a path behind the app's key) the key the app publishes, sent and
/// seen to answer, else no health path, said with what the monitor then checks. Only what moi saw answer
/// is ever offered.
pub fn offer(
    host: &std::sync::Arc<dyn Host>,
    docker: &Docker,
    shared: Option<&str>,
    entry: &Entry,
    why: &str,
) -> Offer {
    let behind = Behind::of(docker, &entry.container);
    let ask = |health: &str, keyword: Option<&str>, header: Option<(&str, &str)>| {
        health_answers(host, docker, shared, &entry.to, &entry.name, &entry.app, health, keyword, header).is_ok()
    };
    if let Some(path) = behind.healths().into_iter().find(|p| *p != entry.health && ask(p, None, None)) {
        let keyword = behind.app.filter(|app| app.health == path).and_then(|app| app.answer).map(str::to_string);
        let after = Entry { health: path.to_string(), key: false, keyword: keyword.clone(), ..entry.clone() };
        return Offer {
            flag: "--health",
            value: path.to_string(),
            says: format!(
                "{}, which {} answers through moi's route without a key",
                monitor_words(&after, None),
                entry.app
            ),
            health: path.to_string(),
            key: false,
            keyword,
        };
    }
    let keyed = why.contains("HTTP 401") || why.contains("HTTP 403");
    if let (Some(app), Ok(Some((header, key)))) = (behind.app, behind.key())
        && let Some(keys) = app.keys
        && ask(keys.health, keys.answer, Some((header, &key)))
    {
        let keyword = keys.answer.map(str::to_string);
        let after = Entry { health: keys.health.to_string(), key: true, keyword: keyword.clone(), ..entry.clone() };
        return Offer {
            flag: "--health-key",
            value: "publishable".to_string(),
            says: format!(
                "{}. That key is public by design: it is built into every app that talks to {}, and can do only what the app's own rules let anybody do ({}). moi reads it from {} each time and never keeps it; Uptime Kuma holds it in the monitor, behind its sign-in",
                monitor_words(&after, Some(header)),
                entry.app,
                keys.source,
                entry.app
            ),
            health: keys.health.to_string(),
            key: true,
            keyword,
        };
    }
    let after = Entry { health: String::new(), key: false, keyword: None, ..entry.clone() };
    let none = if keyed || behind.app.is_some_and(|app| app.keys.is_some()) {
        format!("no path of {} answers without its key, and it publishes no key moi can send: ", entry.app)
    } else {
        format!("moi found no other path of {} that answers through its route: ", entry.app)
    };
    Offer {
        flag: "--health",
        value: "none".to_string(),
        says: format!("{none}{}", monitor_words(&after, None)),
        health: String::new(),
        key: false,
        keyword: None,
    }
}

pub fn unix(host: &dyn Host) -> i64 {
    host.now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_secs()).unwrap_or(i64::MAX))
}

/// The ending of the names on the LAN, as `[routes] ending` has it.
pub fn ending(config: &crate::config::Config) -> &str {
    &config.routes.ending
}

/// A proxy moi writes its routes into.
#[derive(Debug)]
pub struct Opened {
    pub found: Found,
    pub proxy: Box<dyn Proxy>,
}

pub fn kind_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Traefik => "Traefik",
        Kind::NginxProxyManager => "Nginx Proxy Manager",
    }
}

/// The login of Nginx Proxy Manager that is stored: `[routes] npm_user` and its password.
fn stored_login(host: &dyn Host, loaded: &crate::config::Loaded) -> Option<Login> {
    let routes = &loaded.config.routes;
    let password =
        routes.npm_password.clone().or_else(|| crate::config::secret_named(host, &loaded.paths, NPM_SECRET))?;
    Some(Login { email: routes.npm_user.clone()?, password: password.expose().to_string() })
}

/// What the user does in Nginx Proxy Manager so that moi has a login of its own there.
fn npm_steps(api: &str) -> Steps {
    Steps::new(
        "In Nginx Proxy Manager: a user of its own for moi",
        "moi signs in with the address and the password you type below, and keeps them only when Nginx Proxy Manager lets it in.",
        "moi says what Nginx Proxy Manager answered and asks again: check the address and the password, and that the user's Proxy Hosts permission is Manage.",
    )
    .why(format!("moi writes the routes of your apps' names into Nginx Proxy Manager through its API ({api}), signed in as a user of it."))
    .step("Open Nginx Proxy Manager's page in a browser (its admin port, usually 81 on this server) and sign in as its administrator.")
    .step("Click Users at the top, then Add User. Full Name: moi. Email: any address, it is only the login's name (like moi@example.com). Leave Administrator off.")
    .careful(
        "In the user's Permissions choose: Proxy Hosts → Manage; Redirection Hosts → View; 404 Hosts → View (so that moi sees which names are taken). Save.",
        "no second factor (2FA) for this user: moi signs in without one, and would be refused.",
    )
    .step("Give it a password: ⋮ at the end of the user's row → Change Password.")
}

/// Ask for the login of Nginx Proxy Manager until it lets moi in, and keep it: the password among the
/// secrets, the user and the reference to the password under `[routes]`.
fn npm_login(cx: &Cx<'_>, docker: &Docker, api: &str, why: &str) -> Result<Option<Login>, crate::error::Error> {
    let host = cx.host;
    let name = crate::secret::name_for(host.as_ref(), &cx.loaded.paths, "routes.npm_password", NPM_SECRET);
    let steps = npm_steps(api).render(crate::talk::width());
    let question = Question::text(
        "The user moi signs in to Nginx Proxy Manager as",
        format!("{steps}That user's e-mail address:"),
        "nothing is written into Nginx Proxy Manager, and the command stops here.",
    )
    .now(why.to_string())
    .yes(format!(
        "moi asks for its password next, signs in with both, and keeps them: the address as npm_user under [routes] in {}, the password as the secret {name}.",
        cx.loaded.paths.config.display()
    ));
    let Some(email) = crate::talk::ask_line(host.as_ref(), &question).filter(|a| !a.is_empty()) else {
        return Ok(None);
    };
    let mut said = None;
    for _ in 0..crate::secret::TRIES {
        let mut question = Question::secret(
            format!("The password of {email} in Nginx Proxy Manager"),
            "Password:",
            "nothing is kept, and the command stops here.",
        )
        .yes(format!("moi signs in with it, and keeps it as the secret {name} only when it is let in."))
        .undo(format!("`moi secret unset {name}` forgets it."));
        if let Some(said) = &said {
            question = question.now(format!("That one does not work: {said}."));
        }
        let Some(typed) = crate::talk::ask_line(host.as_ref(), &question).filter(|a| !a.is_empty()) else {
            return Ok(None);
        };
        let login = Login { email: email.clone(), password: typed };
        match proxy::open(host, docker, Kind::NginxProxyManager, Some(&login)) {
            Err(e) => said = Some(e.to_string()),
            Ok(_) => {
                crate::secret::set(
                    host.as_ref(),
                    &cx.loaded.paths,
                    &name,
                    &login.password,
                    &format!("Nginx Proxy Manager let moi in as {email}"),
                )?;
                write_section(
                    host.as_ref(),
                    &cx.loaded.paths,
                    &[("npm_user", email.clone()), ("npm_password", format!("secret:{name}"))],
                )
                .map_err(crate::error::Error::Usage)?;
                return Ok(Some(login));
            }
        }
    }
    Ok(None)
}

/// The proxy moi writes into: the first one found that it can write to. `ask`: a login that is
/// missing or refused is asked for at the terminal. The error says what is missing.
pub fn open(cx: &Cx<'_>, docker: &Docker, ask: bool) -> Result<Opened, String> {
    let host = cx.host;
    let found = proxy::find(host, docker);
    let Some(first) = found.iter().find(|f| !matches!(f.write, Write::No(_))).or(found.first()).cloned() else {
        // a proxy that nobody can see now is no reason to install another
        if let Err(e) = docker.containers(false) {
            return Err(format!(
                "Docker does not answer, so moi cannot see the reverse proxy it writes names into ({e}): `systemctl start docker` starts it"
            ));
        }
        return Err(
            "no reverse proxy runs on this server, so no app can get a name: moi writes the names of apps into Traefik or Nginx Proxy Manager, and neither was found among the containers. `moi route proxy install` installs Traefik".to_string()
        );
    };
    match &first.write {
        Write::No(why) => Err(format!("{} ({}): {why}", kind_name(first.kind), first.container)),
        Write::Ready => match proxy::open(host, docker, first.kind, None) {
            Ok(proxy) => Ok(Opened { found: first, proxy }),
            Err(e) => Err(e.to_string()),
        },
        Write::WithLogin { api } => {
            let mut why = "Nginx Proxy Manager runs here, and moi has no login for it.".to_string();
            if let Some(login) = stored_login(host.as_ref(), cx.loaded) {
                match proxy::open(host, docker, first.kind, Some(&login)) {
                    Ok(proxy) => return Ok(Opened { found: first, proxy }),
                    Err(proxy::Error::Login(said)) => {
                        why = format!("Nginx Proxy Manager refuses the login moi has ({said}).");
                    }
                    Err(e) => return Err(e.to_string()),
                }
            }
            let asked = if ask && host.at_terminal() {
                npm_login(cx, docker, api, &why).map_err(|e| e.to_string())?
            } else {
                None
            };
            let Some(login) = asked else {
                return Err(format!(
                    "{why} Nothing was changed: `moi route list` at a terminal on this server asks for a login and shows how to make one"
                ));
            };
            match proxy::open(host, docker, first.kind, Some(&login)) {
                Ok(proxy) => Ok(Opened { found: first, proxy }),
                Err(e) => Err(e.to_string()),
            }
        }
    }
}

/// `[routes]` in `moi.toml` with these keys: the section is added when there is none, and a key
/// that is there keeps its value (it is the user's).
pub fn write_section(host: &dyn Host, paths: &Paths, keys: &[(&str, String)]) -> Result<(), String> {
    let path = &paths.config;
    let before = host.read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let quote = |s: &str| toml::Value::String(s.to_string()).to_string();
    let mode = host.metadata(path).map_or(0o644, |m| m.mode & 0o777);
    let lines: Vec<&str> = before.lines().collect();
    let had_routes = if lines.iter().any(|l| l.trim() == "[routes]") {
        format!("[routes] without {}", keys.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", "))
    } else {
        "none: no [routes]".to_string()
    };
    let text = match lines.iter().position(|l| l.trim() == "[routes]") {
        Some(at) => {
            let end = lines[at + 1..]
                .iter()
                .position(|l| l.trim_start().starts_with('['))
                .map_or(lines.len(), |n| at + 1 + n);
            let has =
                |key: &str| lines[at + 1..end].iter().any(|l| l.split('=').next().is_some_and(|k| k.trim() == key));
            let new: Vec<String> =
                keys.iter().filter(|(k, _)| !has(k)).map(|(k, v)| format!("{k} = {}", quote(v))).collect();
            if new.is_empty() {
                return Ok(());
            }
            let mut out: Vec<String> = lines[..=at].iter().map(ToString::to_string).collect();
            out.extend(new);
            out.extend(lines[at + 1..].iter().map(ToString::to_string));
            out.join("\n") + "\n"
        }
        None => {
            let gap = if before.is_empty() || before.ends_with("\n\n") {
                ""
            } else if before.ends_with('\n') {
                "\n"
            } else {
                "\n\n"
            };
            let mut text = format!(
                "{before}{gap}# Written by moi: the names of this server's apps (`moi route list`).\n[routes]\n"
            );
            for (key, value) in keys {
                let _ = writeln!(text, "{key} = {}", quote(value));
            }
            text
        }
    };
    host.write(path, text.as_bytes(), mode).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    let back = crate::undo::keep_text(host, &crate::undo::archive(host, paths), path, &before);
    let set: Vec<String> = keys.iter().map(|(k, v)| format!("{k} = {}", quote(v))).collect();
    crate::talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("[routes] in {}", path.display()),
            "where moi keeps how it reaches the reverse proxy",
        )
        .before(had_routes)
        .after(set.join(", "))
        .undo(back),
    );
    Ok(())
}

/// One line of `moi route list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Row {
    /// The name, or empty for a container that has none.
    pub name: String,
    /// `home`, `public`, or `none`.
    pub kind: &'static str,
    pub container: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub port: Option<u16>,
    /// `only me`, `anyone`, `lan` for a name at home, `not known` for a public name moi did not make, or
    /// empty for a container that has no name.
    pub who: &'static str,
    /// Who made the name, where moi did not (`dokploy`), or where it leads on to another (`moi`).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub by: Option<String>,
    pub health: String,
    /// Paths open to everybody although the name is behind the sign-in: not protected, not logged.
    pub open: Vec<String>,
    pub blocked: Vec<String>,
    pub only: Vec<String>,
    /// Why the container has no name, or why the name does not work.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
    /// Whether the name answers, as the daemon's last look found: `works`, `fails` or `not tried yet`
    /// (empty for a container without a name).
    #[serde(skip_serializing_if = "str::is_empty")]
    pub state: &'static str,
}

/// Every name, on the LAN and public, and every container that has none with the reason.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Listing {
    pub rows: Vec<Row>,
    /// Why no name can be written at all.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stopped: Option<String>,
    /// What only the user can do for a container to get its name.
    #[serde(skip)]
    pub steps: Vec<Steps>,
    /// When the daemon last looked at the names (unix seconds), 0 for never.
    pub looked: i64,
    /// Names moi routes that another route answers too.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub doubles: Vec<doubles::Double>,
    /// The same, as the user reads it: `Dec 12 21:38`.
    #[serde(skip)]
    pub looked_at: String,
}

/// What `moi route list` shows. `all`: also the containers on whose ports no page was found.
pub fn list(cx: &Cx<'_>, docker: &Docker, all: bool) -> Listing {
    let mut book = Book::load(cx.db);
    let opened = open(cx, docker, true);
    let seen = lan::look(cx, docker, &mut book, opened.as_ref().ok());
    book.save(cx.db);
    let zone = crate::daemon::zone::load(cx.host.as_ref());
    let looked_at = if book.looked > 0 {
        format!("{} {}", crate::monitors::day(&zone, book.looked), crate::monitors::clock(&zone, book.looked))
    } else {
        String::new()
    };
    let mut listing =
        Listing { stopped: opened.as_ref().err().cloned(), looked: book.looked, looked_at, ..Listing::default() };
    // what the last look found wrong with a saved name
    let wrong = recheck::kept(cx.db);
    let wrong_of = |name: &str| wrong.iter().find(|w| w.name == name).map(|w| w.why.clone());
    let state = |why: &Option<String>| match (why, book.looked) {
        (Some(_), _) => "fails",
        (None, 0) => "not tried yet",
        (None, _) => "works",
    };
    let port = |to: &To| match to {
        To::Container { port, .. } | To::Host { port } => Some(*port),
        To::Redirect(_) => None,
    };
    for entry in book.names.iter().filter(|e| e.public) {
        let container = if entry.container.is_empty() { "(this server)".to_string() } else { entry.container.clone() };
        listing.rows.push(Row {
            name: entry.name.clone(),
            kind: "public",
            container,
            port: port(&entry.to),
            who: entry.who.words(),
            by: None,
            health: entry.health.clone(),
            open: entry.bypassed(),
            blocked: entry.blocked.clone(),
            only: entry.only.clone(),
            why: entry.problem.clone().or_else(|| wrong_of(&entry.name)),
            state: state(&entry.problem.clone().or_else(|| wrong_of(&entry.name))),
        });
    }
    let seen = match seen {
        Ok(seen) => seen,
        Err(why) => {
            listing.stopped.get_or_insert(why);
            Vec::new()
        }
    };
    for one in seen {
        if one.quiet && !all {
            continue;
        }
        listing.steps.extend(one.steps.clone());
        let named = one.why_not.is_none() && one.name.is_some();
        let problem = book
            .entry(one.name.as_deref().unwrap_or_default())
            .and_then(|e| e.problem.clone())
            .or_else(|| one.name.as_deref().and_then(wrong_of));
        listing.rows.push(Row {
            name: one.name.clone().unwrap_or_default(),
            kind: if named { "home" } else { "none" },
            // a swarm task by its service, whose name outlives the task
            container: one.owner().to_string(),
            port: one.to.as_ref().and_then(port),
            who: if named { "lan" } else { "" },
            by: None,
            health: one.health.unwrap_or_default().to_string(),
            open: Vec::new(),
            blocked: Vec::new(),
            only: Vec::new(),
            state: if named { state(&problem) } else { "" },
            why: one.why_not.clone().or(problem),
        });
    }
    if let Ok(opened) = &opened {
        for other in others::list(cx, docker, opened, &book) {
            listing.rows.push(Row {
                name: other.name,
                kind: if other.public { "public" } else { "home" },
                container: other.container.unwrap_or(other.to),
                port: other.port,
                who: if other.public { "not known" } else { "lan" },
                by: Some(if other.by.is_empty() { "somebody else".to_string() } else { other.by }),
                health: String::new(),
                open: Vec::new(),
                blocked: Vec::new(),
                only: Vec::new(),
                why: None,
                state: "",
            });
        }
        listing.doubles = doubles::look(cx, opened);
    }
    listing
}

impl Listing {
    pub fn render(&self) -> String {
        let mut out = String::new();
        if let Some(why) = &self.stopped {
            let _ = writeln!(out, "no name can be written into the reverse proxy: {why}\n");
        }
        let dash = |s: &str| if s.is_empty() { "-".to_string() } else { s.to_string() };
        let paths = |p: &[String]| if p.is_empty() { "-".to_string() } else { p.join(" ") };
        let header = ["NAME", "STATE", "CONTAINER", "PORT", "WHO", "HEALTH", "OPEN TO ALL", "BLOCKED", "ONLY"];
        let mut table: Vec<[String; 9]> = Vec::new();
        for row in self.rows.iter().filter(|r| r.kind != "none" && r.by.is_none()) {
            table.push([
                row.name.clone(),
                row.state.to_string(),
                dash(&row.container),
                row.port.map_or_else(|| "-".to_string(), |p| p.to_string()),
                row.who.to_string(),
                dash(&row.health),
                paths(&row.open),
                paths(&row.blocked),
                paths(&row.only),
            ]);
        }
        if table.is_empty() {
            out.push_str("no names yet: the daemon gives every container with a web page a name at home within five minutes, and `moi route add` at a terminal asks which of them gets a public name\n");
        } else {
            let widths: Vec<usize> = (0..9)
                .map(|i| table.iter().map(|r| r[i].chars().count()).chain([header[i].len()]).max().unwrap_or(0))
                .collect();
            let mut line = |cells: &[String]| {
                let cells: Vec<String> =
                    cells.iter().enumerate().map(|(i, c)| format!("{c:<width$}", width = widths[i])).collect();
                let _ = writeln!(out, "{}", cells.join("  ").trim_end());
            };
            line(&header.map(str::to_string));
            for row in &table {
                line(row);
            }
            if !self.looked_at.is_empty() {
                let _ = writeln!(out, "STATE is what the daemon's look found, {}.", self.looked_at);
            }
        }
        let broken: Vec<&Row> = self.rows.iter().filter(|r| r.kind != "none" && r.why.is_some()).collect();
        if !broken.is_empty() {
            out.push_str("\nnot working:\n");
            for row in broken {
                let _ = writeln!(
                    out,
                    "  {}: {} (`moi route test {}`)",
                    row.name,
                    row.why.as_deref().unwrap_or_default(),
                    row.name
                );
            }
        }
        if !self.doubles.is_empty() {
            out.push_str("\nanswered twice:\n");
            for double in &self.doubles {
                let _ = writeln!(out, "  {}", double.line());
            }
        }
        let open: Vec<&Row> = self.rows.iter().filter(|r| !r.open.is_empty()).collect();
        if !open.is_empty() {
            out.push_str("\nopen to everybody, with no sign-in in front (Cloudflare Access) and no line in its log:\n");
            for row in open {
                for path in &row.open {
                    let _ = writeln!(out, "  https://{}{path}", row.name);
                }
            }
        }
        let others: Vec<&Row> = self.rows.iter().filter(|r| r.by.is_some()).collect();
        if !others.is_empty() {
            out.push_str("\nnot in moi's book (`moi route test <name>` follows one):\n");
            for row in others {
                let to = if row.container.is_empty() { String::new() } else { format!(" to {},", row.container) };
                let _ = writeln!(out, "  {}:{to} by {}", row.name, row.by.as_deref().unwrap_or("-"));
            }
        }
        let without: Vec<&Row> = self.rows.iter().filter(|r| r.kind == "none").collect();
        if !without.is_empty() {
            out.push_str("\nwithout a name:\n");
            for row in without {
                let _ = writeln!(out, "  {}: {}", row.container, row.why.as_deref().unwrap_or("no reason found"));
            }
        }
        for steps in &self.steps {
            out.push_str(&steps.render(crate::talk::width()));
        }
        out
    }
}

/// Lists of paths as a flag gives them: commas or spaces between, `none` or `-` for none.
pub fn paths_of(text: &str) -> Result<Vec<String>, String> {
    list_of(text, false)
}

/// The same for the only paths a name lets through, where `/` alone is the first page and nothing
/// below it (a status page's name: the page, and not the application behind it).
pub fn only_paths_of(text: &str) -> Result<Vec<String>, String> {
    list_of(text, true)
}

fn list_of(text: &str, first_page: bool) -> Result<Vec<String>, String> {
    let text = text.trim();
    if text.is_empty() || text == "none" || text == "-" {
        return Ok(Vec::new());
    }
    let mut paths = Vec::new();
    for path in text.split([',', ' ']).map(str::trim).filter(|p| !p.is_empty()) {
        if !path.starts_with('/') || (path == "/" && !first_page) {
            return Err(format!("`{path}` is not a path below the name: write it like /api/"));
        }
        if !paths.iter().any(|p| p == path) {
            paths.push(path.to_string());
        }
    }
    Ok(paths)
}

/// What a container is called in host names: lower case letters, digits and hyphens.
pub fn label(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        match c {
            'a'..='z' | '0'..='9' => out.push(c),
            'A'..='Z' => out.push(c.to_ascii_lowercase()),
            _ if !out.is_empty() && !out.ends_with('-') => out.push('-'),
            _ => {}
        }
    }
    out.trim_end_matches('-').to_string()
}
