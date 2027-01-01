//! The apps: everything that has a name, with its containers, its monitor and its last day.
//!
//! Spec: ARCHITECTURE.md § The app (Which apps there are). An app is what one owner of names runs: a
//! container or a Swarm service with a name of moi's, or with a name another tool gave it. What nothing
//! here can find out is `None`, never a guess: a page shows a dash.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::Loaded;
use crate::docker::{Docker, service_of};
use crate::host::Host;
use crate::monitors::inventory::{Inventory, KumaMonitor};
use crate::proxy::Owner;
use crate::routes::{self, Book, Who};
use crate::state::db::Db;
use crate::talk::{Change, Place};

/// The apps the user stopped, with the restart policy each container had (`moi.db`).
const STOPPED: &str = "apps.stopped";
/// The inks of the apps' prints, in the order apps get them: an app keeps its own.
const INKS: [&str; 7] = ["a", "c", "h", "d", "e", "b", "f"];
/// Which app got which (`moi.db`).
const INKED: &str = "apps.inks";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Up,
    Down,
    Starting,
    Updating,
    Stopped,
    /// It runs, and its monitor is paused.
    Unwatched,
}

/// Something being done to an app now, for its card.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Work {
    pub step: String,
    /// How far, from 0 to 1.
    pub done: f32,
    #[serde(skip)]
    pub state: State,
    /// Since when it is over: what was done stays readable for a moment.
    #[serde(skip)]
    over: Option<std::time::Instant>,
}

/// How long what was done to an app stays on its card once it is up.
const LINGERS: std::time::Duration = std::time::Duration::from_millis(1400);

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct App {
    /// What it is called in an address and on a command line.
    pub id: String,
    pub name: String,
    pub order: usize,
    pub inks: &'static str,
    pub address: String,
    pub home: Option<String>,
    /// `you`, `anyone`, `home`, or `public` for a name moi did not make.
    pub who: &'static str,
    pub state: State,
    /// Since when it is down.
    pub since: Option<i64>,
    pub why: Option<String>,
    /// What happened to its container, where that says more.
    pub down_note: Option<String>,
    pub version: String,
    pub next: Option<String>,
    /// Whether moi can update it.
    pub updates: bool,
    /// Whether moi keeps it up to date by itself.
    pub watched: bool,
    /// When its registry was last asked what is newer.
    pub looked: Option<i64>,
    /// Who gave it its name, where that was not moi.
    pub by: String,
    pub containers: usize,
    /// The last 24 hours: 1 up, 0 down at some moment of it, null where nobody looked.
    pub day: Vec<Option<u8>>,
    pub up24: Option<f64>,
    pub up30: Option<f64>,
    pub up_since: Option<i64>,
    /// Whether Uptime Kuma has a monitor for it.
    pub monitor: bool,
    /// 0: until it is up again.
    pub muted_until: i64,
    /// Gigabytes, and percent of all cores.
    pub memory: Option<f64>,
    pub cpu: Option<f64>,
    pub backed_up: Option<i64>,
    /// The graphs nothing can draw here (`ping`, `amem`, `acpu`).
    pub no: Vec<&'static str>,
    /// What a restart does to whoever uses it, where moi knows.
    pub busy_words: Option<&'static str>,
    /// Its containers, by name; the first is the one that answers.
    pub parts: Vec<String>,
    /// The units of systemd it is, where no container is.
    #[serde(skip)]
    pub units: Vec<&'static str>,
    /// The Swarm service it is, if one.
    pub service: String,
    /// Its monitor in Uptime Kuma.
    pub monitor_id: Option<i64>,
}

/// What a graph needs to know of an app: under which names its numbers are kept.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
pub struct Under {
    pub id: String,
    pub parts: Vec<String>,
    pub service: String,
    pub monitor_id: Option<i64>,
}

/// What is being done to apps by this process, by the app's id or its container.
static WORK: std::sync::Mutex<BTreeMap<String, Work>> = std::sync::Mutex::new(BTreeMap::new());

fn working() -> std::sync::MutexGuard<'static, BTreeMap<String, Work>> {
    WORK.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// Say what is being done to an app; the pages show it as it goes.
pub fn work(id: &str, state: State, step: &str, done: f32) {
    working().insert(id.to_string(), Work { step: step.to_string(), done, state, over: None });
    super::live::stir_all();
}

/// It is over: well, and its card says so for a moment, or not, and its card says how it is.
pub fn worked(id: &str, well: bool) {
    {
        let mut all = working();
        match all.get_mut(id) {
            Some(w) if well => {
                w.done = 1.0;
                w.state = State::Up;
                w.over = Some(std::time::Instant::now());
            }
            _ => {
                all.remove(id);
            }
        }
    }
    super::live::stir_all();
}

/// The apps that are being updated now, each with how far it is. Docker is asked only while there is one.
/// `None`: nobody can say now which they are, since Docker does not answer, or has no container of one of
/// them for the moment in which it is made anew.
#[must_use]
pub fn being_updated(
    host: &std::sync::Arc<dyn crate::host::Host>,
    loaded: &crate::config::Loaded,
    db: &crate::state::db::Db,
) -> Option<Vec<(App, Work)>> {
    let all: Vec<(String, Work)> =
        working().iter().filter(|(_, w)| w.over.is_none()).map(|(k, w)| (k.clone(), w.clone())).collect();
    if all.is_empty() {
        return Some(Vec::new());
    }
    let list = list(host, loaded, db).ok()?;
    all.into_iter()
        .map(|(key, work)| {
            let mine = |a: &&App| a.id == key || a.service == key || a.parts.contains(&key);
            Some((list.iter().find(mine)?.clone(), work))
        })
        .collect()
}

/// Put what is being done now over how the apps were found. What only moi needs to know of an app, its
/// containers by name, does not go to the page.
pub fn overlay(list: &mut Value) {
    let mut all = working();
    all.retain(|_, w| w.over.is_none_or(|at| at.elapsed() < LINGERS));
    for app in list.as_array_mut().into_iter().flatten() {
        let mine = |key: &str| {
            app["id"] == key
                || app["parts"].as_array().is_some_and(|p| p.iter().any(|n| n == key))
                || app["service"] == key
        };
        let work = all.iter().find(|(key, _)| mine(key)).map(|(_, w)| w);
        let Some(fields) = app.as_object_mut() else { continue };
        fields.remove("parts");
        fields.remove("service");
        fields.remove("monitor_id");
        // for the terminal and the chats: a page shows what is ready, and asks no more
        fields.remove("watched");
        fields.remove("looked");
        if let Some(w) = work {
            fields.insert("state".into(), json!(w.state));
            fields.insert("work".into(), json!(w));
        }
    }
}

/// Whether something is being done to an app now, for its events to be read as that.
#[must_use]
pub fn is_working() -> bool {
    !working().is_empty()
}

/// What an app is called in an address: `Uptime Kuma` → `uptime-kuma`.
#[must_use]
pub fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c.to_ascii_lowercase());
        } else if !out.is_empty() && !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_end_matches('-').to_string()
}

/// moi itself: the daemon, and the two services that answer its app.
pub const OWN_UNITS: [&str; 3] = ["moi.service", "moi-app.service", "moi-terminal.service"];

fn name_of(c: &Value) -> String {
    c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string()
}

/// A name the app has, before it is one card.
struct Named {
    host: String,
    public: bool,
    who: &'static str,
    by: String,
}

/// The names of every app: moi's from its book, the others' from the proxy. By whose they are: the
/// container or the service, or the name itself for what runs on the server without a container.
fn names(
    host: &Arc<dyn Host>,
    docker: &Docker,
    db: &Db,
    containers: &[Value],
) -> BTreeMap<String, (String, Vec<Named>)> {
    let mut all: BTreeMap<String, (String, Vec<Named>)> = BTreeMap::new();
    let book = Book::load(db);
    for e in &book.names {
        let key = if e.container.is_empty() { format!("name:{}", e.name) } else { e.container.clone() };
        let who = match (e.public, e.who) {
            (false, _) => "home",
            (true, Who::Me) => "you",
            (true, Who::Anyone) => "anyone",
        };
        let named = Named { host: e.name.clone(), public: e.public, who, by: "moi".into() };
        all.entry(key).or_insert_with(|| (e.app.clone(), Vec::new())).1.push(named);
    }
    let mine: BTreeSet<&str> = book.names.iter().map(|e| e.name.as_str()).collect();
    let deployers = crate::deployers::Deployers::on(host.as_ref(), containers);
    let mut deployed: Vec<String> = Vec::new();
    // what other tools route: known by the container their label is on, or the one their route leads to
    let found = crate::proxy::find(host, docker);
    let listed = found
        .iter()
        .find(|f| matches!(f.write, crate::proxy::Write::Ready))
        .and_then(|f| crate::proxy::open(host, docker, f.kind, None).ok())
        .and_then(|p| p.list().ok())
        .unwrap_or_default();
    for n in listed.iter().filter(|n| !mine.contains(n.host.as_str())) {
        let by = match &n.owner {
            Owner::Moi(_) => continue,
            Owner::Tool(tool) => tool.clone(),
            Owner::Other => String::new(),
        };
        let to = n.to.split(['/', ':', ' ']).find(|p| !p.is_empty() && !p.starts_with("http")).unwrap_or_default();
        let Some(c) = containers.iter().find(|c| {
            let (name, service) = (name_of(c), service_of(c));
            routes::lan::container_matches(to, &name, service) || n.source.contains(&format!("container {name}"))
        }) else {
            continue;
        };
        let public = !n.host.ends_with(".home") && !n.host.ends_with(".lan") && !n.host.ends_with(".local");
        // whether a sign-in stands in front of a name moi did not make is not known here
        let named = Named { host: n.host.clone(), public, who: if public { "public" } else { "home" }, by };
        let owner = routes::lan::owner_of(c);
        let image = c["Config"]["Image"].as_str().unwrap_or_default();
        let called = crate::apps::called(image, &owner);
        if called == owner && deployers.by(c).is_some() && !deployed.contains(&owner) {
            deployed.push(owner.clone());
        }
        let called = crate::monitors::capital_case(called);
        all.entry(owner).or_insert_with(|| (called, Vec::new())).1.push(named);
    }
    for owner in &deployed {
        let Some((called, names)) = all.get_mut(owner) else { continue };
        let own = own_name(owner, &deployed);
        let own = own.or_else(|| names.first()?.host.split('.').find(|l| *l != "www").map(str::to_string));
        *called = own.map_or_else(|| called.clone(), |own| crate::monitors::capital_case(&own));
    }
    all
}

/// The app's own part of the name a tool made for its service, `project-website-k3v9qa`: without the
/// letters at its end, and without the project, which is how the names of other services begin too.
/// `None` where nothing tells the two apart.
#[must_use]
pub fn own_name(owner: &str, deployed: &[String]) -> Option<String> {
    let words = |name: &str| super::metrics::untailed(name).split('-').map(str::to_string).collect::<Vec<_>>();
    let mine = words(owner);
    // how many words of mine each other one begins with, but for the last, which is always its own
    let same: Vec<usize> = deployed
        .iter()
        .filter(|other| *other != owner)
        .map(|other| words(other).iter().zip(&mine).take_while(|(a, b)| a == b).count().min(mine.len() - 1))
        .collect();
    // a project is what several share: the name of one other may only happen to begin with mine
    let by = |least: usize| (1..mine.len()).rev().find(|n| same.iter().filter(|s| *s >= n).count() >= least);
    let project = by(2).or_else(|| by(1))?;
    Some(mine[project..].join("-"))
}

/// Every app, as it stands now.
///
/// # Errors
/// When Docker does not answer.
pub fn list(host: &Arc<dyn Host>, loaded: &Loaded, db: &Db) -> Result<Vec<App>, String> {
    let docker = Docker::new(Arc::clone(host)).with_timeout(std::time::Duration::from_secs(10));
    let containers = docker.containers_inspect().map_err(|e| format!("Docker does not answer: {e}"))?;
    let kuma = loaded
        .config
        .monitors
        .kuma
        .enabled
        .then(|| crate::monitors::local_inventory(host.as_ref(), &loaded.config, &docker).ok())
        .flatten();
    let now = crate::host::unix_seconds(host.now());
    let paused: BTreeSet<String> = crate::monitors::bindings(db)
        .unwrap_or_default()
        .into_iter()
        .filter(|b| b.paused_by_moi)
        .map(|b| b.owner)
        .collect();
    let updates = crate::updates::Kept::load(db);
    let stopped = still_stopped(db, &containers);
    let mutes = mutes(db);
    let backed_up = last_backup(db);
    let lan = kuma.is_some().then(|| crate::lan::look(host.as_ref())).flatten().map(|l| l.address);
    let own = loaded.config.app.hostname.as_deref();
    let devbox = crate::devbox::hosts(host.as_ref(), &loaded.config);
    let mut out = Vec::new();
    for (owner, (called, mut names)) in names(host, &docker, db, &containers) {
        // the public name first, the shortest of several
        names.sort_by_key(|n| (!n.public, n.host.len(), n.host.clone()));
        let mut behind: Vec<&Value> = containers.iter().filter(|c| routes::lan::is_container(&owner, c)).collect();
        // Docker keeps the tasks a Swarm service replaced: they are not the app any more
        if behind.iter().any(|c| c["State"]["Running"] == true) {
            behind.retain(|c| service_of(c).is_empty() || c["State"]["Running"] == true);
        }
        let Some(first) = names.first() else { continue };
        if behind.is_empty() && !owner.starts_with("name:") && !stopped.contains_key(&owner) {
            // its container is gone, and the name goes with it at the next look
            continue;
        }
        let parts = belong(&behind, &containers);
        let monitor = kuma.as_ref().and_then(|k| {
            monitor_of(k, &names, &behind, lan).or_else(|| {
                // devbox answers its names itself, and has one monitor for all of them
                let its = names.iter().any(|n| devbox.contains(&n.host));
                k.monitors.iter().find(|m| its && m.owner_key() == Some("devbox"))
            })
        });
        let id = slug(&called);
        let id = if out.iter().any(|a: &App| a.id == id) { slug(&format!("{called} {owner}")) } else { id };
        let muted_until = mutes.get(&id).copied().unwrap_or(1);
        let mut app = App {
            id,
            name: called.clone(),
            order: 0,
            inks: "a",
            address: first.host.clone(),
            home: names.iter().find(|n| !n.public).map(|n| n.host.clone()),
            who: first.who,
            state: State::Up,
            since: None,
            why: None,
            down_note: None,
            version: String::new(),
            next: None,
            updates: false,
            watched: false,
            looked: None,
            by: first.by.clone(),
            containers: parts.len(),
            day: vec![None; 24],
            up24: None,
            up30: None,
            up_since: None,
            monitor: monitor.is_some(),
            muted_until,
            memory: None,
            cpu: None,
            backed_up,
            no: Vec::new(),
            busy_words: None,
            parts: behind.iter().chain(&parts).map(|c| name_of(c)).fold(Vec::new(), |mut all, n| {
                if !all.contains(&n) {
                    all.push(n);
                }
                all
            }),
            units: if own.is_some_and(|own| names.iter().any(|n| n.host == own)) {
                OWN_UNITS.to_vec()
            } else {
                Vec::new()
            },
            service: behind.first().map(|c| service_of(c).to_string()).unwrap_or_default(),
            monitor_id: monitor.map(|m| m.id),
        };
        stand(&mut app, &behind, monitor, &paused, stopped.contains_key(&owner), now);
        version(&mut app, &behind, &updates);
        app.watched = behind.iter().any(|c| loaded.config.updates.watch.contains(&crate::updates::key_of(c)));
        // the devbox is a virtual machine whose disk no backup holds: what of it is kept is moi's own
        if names.iter().any(|n| devbox.contains(&n.host)) {
            app.backed_up = None;
        }
        if monitor.is_none() {
            app.no.push("ping");
        }
        out.push(app);
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    ink(&mut out, db);
    if let Some(k) = &kuma {
        history(host.as_ref(), &k.db, &mut out, now);
    }
    for app in out.iter_mut().filter(|a| a.monitor_id.is_none()) {
        super::metrics::own_history(db, app, now);
    }
    Ok(out)
}

/// The containers of an app: the ones that answer, and what only they need, as their compose file says
/// (`depends_on`): the app's own database is part of it, one that others use too is not.
fn belong<'a>(behind: &[&'a Value], containers: &'a [Value]) -> Vec<&'a Value> {
    let label = |c: &'a Value, key: &str| -> &'a str {
        crate::docker::labels(c)[&format!("com.docker.compose.{key}")].as_str().unwrap_or_default()
    };
    let needs = |c: &'a Value| -> Vec<&'a str> {
        label(c, "depends_on").split(',').filter_map(|d| d.split(':').next()).filter(|d| !d.is_empty()).collect()
    };
    let mut parts: Vec<&Value> = behind.to_vec();
    let Some(project) = behind.first().map(|c| label(c, "project")).filter(|p| !p.is_empty()) else { return parts };
    let mine: Vec<&Value> = containers.iter().filter(|c| label(c, "project") == project).collect();
    let is = |a: &Value, b: &Value| a["Id"] == b["Id"];
    let mut at = 0;
    while let Some(part) = parts.get(at).copied() {
        for name in needs(part) {
            for c in mine.iter().filter(|c| label(c, "service") == name) {
                if !parts.iter().any(|p| is(p, c)) {
                    parts.push(c);
                }
            }
        }
        at += 1;
    }
    // what somebody else in the project needs too stays out, and with it what only that needs
    loop {
        let shared = |c: &Value| {
            !behind.iter().any(|b| is(b, c))
                && mine.iter().any(|m| !parts.iter().any(|p| is(p, m)) && needs(m).contains(&label_of(c)))
        };
        let Some(i) = parts.iter().position(|c| shared(c)) else { return parts };
        parts.remove(i);
    }
}

fn label_of(c: &Value) -> &str {
    crate::docker::labels(c)["com.docker.compose.service"].as_str().unwrap_or_default()
}

/// The monitor that watches an app: moi's for one of its names, else one that asks one of them, else
/// one that asks its container, by its name or at a port of this server.
fn monitor_of<'a>(
    kuma: &'a Inventory,
    names: &[Named],
    behind: &[&Value],
    lan: Option<std::net::Ipv4Addr>,
) -> Option<&'a KumaMonitor> {
    let owner = |n: &Named| format!("route:{}", n.host);
    let asks = |m: &KumaMonitor, n: &Named| {
        m.url.as_deref().and_then(|u| u.split("://").nth(1)).and_then(|u| u.split(['/', ':']).next())
            == Some(n.host.as_str())
    };
    names
        .iter()
        .find_map(|n| kuma.monitors.iter().find(|m| m.owner_key() == Some(owner(n).as_str())))
        .or_else(|| names.iter().find_map(|n| kuma.monitors.iter().find(|m| asks(m, n))))
        .or_else(|| kuma.monitors.iter().find(|m| behind.iter().any(|c| asks_container(m, c, lan))))
}

/// Whether a monitor asks a container itself: Docker about it, its name on their network, or a port of
/// it at an address of this server.
fn asks_container(m: &KumaMonitor, c: &Value, lan: Option<std::net::Ipv4Addr>) -> bool {
    let (name, service) = (name_of(c), service_of(c));
    let is = |n: &str| !n.is_empty() && (n == name || n == service || n == label_of(c));
    if m.kind == "docker" {
        return m.docker_container.as_deref().is_some_and(|n| is(n.trim_start_matches('/')));
    }
    let (host, port) = match m.url.as_deref().filter(|_| m.kind != "port").and_then(|u| u.split_once("://")) {
        Some((scheme, rest)) => {
            let place = rest.split('/').next().unwrap_or_default();
            let (host, port) = place.rsplit_once(':').unwrap_or((place, ""));
            (host.to_string(), port.parse().unwrap_or(if scheme == "https" { 443 } else { 80 }))
        }
        None => (m.hostname.clone().unwrap_or_default(), m.port.unwrap_or(0)),
    };
    if is(&host) {
        return true;
    }
    let here = matches!(host.as_str(), "localhost" | "127.0.0.1" | "host.docker.internal")
        || lan.is_some_and(|a| a.to_string() == host);
    here && c["NetworkSettings"]["Ports"]
        .as_object()
        .into_iter()
        .flat_map(|p| p.values().filter_map(Value::as_array).flatten())
        .any(|b| b["HostPort"].as_str().and_then(|p| p.parse::<i64>().ok()) == Some(port))
}

/// Whether it is up: its monitor's word, else whether its container runs.
fn stand(
    app: &mut App,
    behind: &[&Value],
    monitor: Option<&KumaMonitor>,
    paused: &BTreeSet<String>,
    stopped: bool,
    now: i64,
) {
    let time = |c: &Value, key: &str| {
        c["State"][key].as_str().and_then(crate::host::parse_rfc3339).map(crate::host::unix_seconds)
    };
    let running: Vec<&&Value> = behind.iter().filter(|c| c["State"]["Running"] == true).collect();
    app.up_since = running.iter().filter_map(|c| time(c, "StartedAt")).max();
    if stopped {
        app.state = State::Stopped;
        app.muted_until = 1;
        return;
    }
    if !behind.is_empty() && running.is_empty() {
        let c = behind[0];
        app.since = time(c, "FinishedAt").filter(|t| *t > 0);
        // paused with its container by moi: somebody stopped it by hand
        if monitor.is_some_and(|m| !m.active && m.owner_key().is_some_and(|k| paused.contains(k))) {
            app.state = State::Stopped;
            return;
        }
        app.state = State::Down;
        let code = c["State"]["ExitCode"].as_i64().unwrap_or(0);
        app.why = Some(if c["State"]["OOMKilled"] == true {
            "It ran out of memory.".into()
        } else {
            "Its container does not run.".into()
        });
        app.down_note = Some(match app.since {
            Some(_) if code != 0 => format!("Its container stopped by itself, with the code {code}."),
            _ => "Its container is stopped.".into(),
        });
        return;
    }
    let health = behind.iter().find_map(|c| c["State"]["Health"]["Status"].as_str());
    if health == Some("starting") || running.iter().any(|c| c["State"]["Restarting"] == true) {
        app.state = State::Starting;
    }
    match monitor {
        Some(m) if !m.active => app.state = State::Unwatched,
        // a report older than its container's last start says nothing of it
        Some(m)
            if m.last_status.as_deref() == Some("down")
                && app.up_since.is_none_or(|s| m.last_beat.unwrap_or(now) > s) =>
        {
            app.state = State::Down;
            app.since = m.last_beat;
        }
        _ if health == Some("unhealthy") => {
            app.state = State::Down;
            app.why = Some("Its own health check says that it is not well.".into());
        }
        _ => {}
    }
}

/// The version that runs, and the one that is ready.
fn version(app: &mut App, behind: &[&Value], updates: &crate::updates::Kept) {
    let Some(c) = behind.first() else { return };
    let labels = crate::docker::labels(c);
    let image = c["Config"]["Image"].as_str().unwrap_or_default();
    let bare = image.split('@').next().unwrap_or_default();
    let tag = bare.rsplit_once(':').map(|(_, t)| t).filter(|t| !t.contains('/')).unwrap_or("latest");
    let label = labels["org.opencontainers.image.version"].as_str().filter(|v| !v.is_empty() && v.len() < 24);
    let plays = |name: &str| bare.rsplit('/').next().is_some_and(|i| i.starts_with(name));
    app.busy_words = ["jellyfin", "plex", "pms-docker", "emby", "navidrome"].into_iter().any(plays).then_some(
        if plays("navidrome") { "Whoever is listening is cut off." } else { "Whoever is watching is cut off." },
    );
    // the label can be the one of the image it was built on (an Ubuntu), and says nothing of the app then:
    // a tag that is a version is the app's, and the label counts where it is the same one, said longer
    let base = labels["org.opencontainers.image.ref.name"]
        .as_str()
        .is_some_and(|name| ["ubuntu", "debian", "alpine", "fedora", "rocky"].contains(&name) && !plays(name));
    let bare_tag = tag.trim_start_matches('v');
    let numbered = bare_tag.starts_with(|c: char| c.is_ascii_digit()) && bare_tag.contains('.');
    let label = label.filter(|l| !base && (!numbered || l.trim_start_matches('v').starts_with(bare_tag)));
    app.version = label.unwrap_or(tag).trim_start_matches('v').to_string();
    let service = service_of(c);
    let key = if service.is_empty() { crate::updates::key_of(c) } else { service.to_string() };
    if let Some(kept) = updates.apps.get(&key) {
        app.updates = kept.problem.is_none();
        app.looked = (kept.looked > 0).then_some(kept.looked);
        let newer = kept.newer.as_ref().or(kept.release.as_ref());
        app.next = newer
            .map(|n| n.version.clone().unwrap_or_else(|| "a new build".into()).trim_start_matches('v').to_string());
        if app.next.as_deref() == Some(app.version.as_str()) {
            app.next = Some("a new build".into());
        }
    }
}

/// Every app keeps its inks: a new one gets the set the fewest have.
fn ink(apps: &mut [App], db: &Db) {
    let mut kept: BTreeMap<String, String> =
        db.setting(INKED).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let before = kept.len();
    for (order, app) in apps.iter_mut().enumerate() {
        app.order = order;
        if !kept.contains_key(&app.id) {
            let used = |i: &str| kept.values().filter(|v| v.as_str() == i).count();
            let next = INKS.iter().min_by_key(|i| used(i)).copied().unwrap_or("a");
            kept.insert(app.id.clone(), next.to_string());
        }
        app.inks = INKS.iter().copied().find(|i| kept[&app.id] == **i).unwrap_or("a");
    }
    if kept.len() != before {
        db.set_setting(INKED, &json!(kept).to_string());
    }
}

/// The last day and month of each app, from what Uptime Kuma recorded.
fn history(host: &dyn Host, db: &str, apps: &mut [App], now: i64) {
    let Some(conn) = host.real_path(Path::new(db)).ok().and_then(|p| crate::monitors::inventory::open_read_only(&p))
    else {
        return;
    };
    let hour = |back: i64| (now / 3600 - back) * 3600;
    for app in apps {
        let Some(id) = app.monitor_id else { continue };
        let beats: Vec<(i64, i64, String)> = conn
            .prepare("SELECT CAST(strftime('%s', time) AS INTEGER), status, COALESCE(msg, '') FROM heartbeat WHERE monitor_id = ?1 AND time > datetime(?2, 'unixepoch') ORDER BY time")
            .and_then(|mut s| s.query_map((id, hour(23)), |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).map(|rows| rows.flatten().collect()))
            .unwrap_or_default();
        for (i, slot) in app.day.iter_mut().enumerate() {
            let from = hour(23 - i64::try_from(i).unwrap_or(0));
            let mut of =
                beats.iter().filter(|(at, status, _)| (from..from + 3600).contains(at) && *status != 3).peekable();
            *slot = of.peek().is_some().then(|| u8::from(of.all(|(_, status, _)| *status != 0)));
        }
        let watched = beats.iter().filter(|(_, s, _)| *s == 0 || *s == 1).count();
        if watched > 0 {
            let up = beats.iter().filter(|(_, s, _)| *s == 1).count();
            app.up24 = Some(up as f64 / watched as f64);
        }
        app.up30 = month(&conn, id, now).or(app.up24);
        if app.state == State::Down {
            // since when: the first of the downs that nothing interrupts
            let mut since = app.since;
            let mut why = String::new();
            for (at, status, message) in beats.iter().rev() {
                if *status == 1 {
                    break;
                }
                since = Some(*at);
                if !message.is_empty() {
                    why.clone_from(message);
                }
            }
            app.since = app.since.min(since).or(since);
            if app.why.is_none() && !why.is_empty() {
                app.why = Some(plain(&why));
            }
        }
    }
}

/// The share of the last 30 days a monitor was up: from the days Kuma 2 sums up, else from every beat.
fn month(conn: &rusqlite::Connection, id: i64, now: i64) -> Option<f64> {
    let from = now - 30 * 86_400;
    let daily: Option<(i64, i64)> = conn
        .query_row(
            "SELECT SUM(up), SUM(down) FROM stat_daily WHERE monitor_id = ?1 AND timestamp >= ?2",
            (id, from),
            |r| Ok((r.get::<_, Option<i64>>(0)?.unwrap_or(0), r.get::<_, Option<i64>>(1)?.unwrap_or(0))),
        )
        .ok()
        .filter(|(up, down)| up + down > 0);
    let (up, down) = daily.or_else(|| {
        conn.query_row(
            "SELECT SUM(status = 1), SUM(status = 0) FROM heartbeat WHERE monitor_id = ?1 AND time > datetime(?2, 'unixepoch')",
            (id, from),
            |r| Ok((r.get::<_, Option<i64>>(0)?.unwrap_or(0), r.get::<_, Option<i64>>(1)?.unwrap_or(0))),
        )
        .ok()
    })?;
    (up + down > 0).then(|| up as f64 / (up + down) as f64)
}

/// What Uptime Kuma says went wrong, for a person: `connect ECONNREFUSED 172.18.0.4:80` is a refused
/// connection.
#[must_use]
pub fn plain(message: &str) -> String {
    let m = message.trim();
    let known = [
        ("ECONNREFUSED", "Connection refused."),
        ("ECONNRESET", "It broke the connection off."),
        ("ETIMEDOUT", "It does not answer in time."),
        ("timeout", "It does not answer in time."),
        ("ENOTFOUND", "Its name is not found."),
        ("EHOSTUNREACH", "It can't be reached."),
        ("certificate", "Its certificate is not good."),
    ];
    if let Some((_, words)) = known.iter().find(|(k, _)| m.contains(k)) {
        return (*words).to_string();
    }
    if let Some(code) = m
        .strip_prefix("Request failed with status code ")
        .or_else(|| m.split(" - ").next().filter(|c| c.len() == 3 && c.parse::<u16>().is_ok()))
    {
        return format!("It answers {code}.");
    }
    let short: String = m.lines().next().unwrap_or_default().chars().take(90).collect();
    if short.ends_with('.') { short } else { format!("{short}.") }
}

fn last_backup(db: &Db) -> Option<i64> {
    db.conn()
        .query_row(
            "SELECT at - IFNULL(duration_s, 0) FROM backup_runs WHERE status = 'ok' ORDER BY id DESC LIMIT 1",
            [],
            |r| r.get(0),
        )
        .ok()
}

// ------------------------------------------------------------------------- restart, stop, start

/// What a container was before the user stopped its app.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
struct Was {
    /// Each container's restart policy; a service's replicas under `replicas`.
    policies: BTreeMap<String, String>,
    replicas: u64,
    /// When: a container that started since runs again, whoever started it.
    at: i64,
}

fn stopped(db: &Db) -> BTreeMap<String, Was> {
    db.setting(STOPPED).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// The apps the user stopped that are off: one that was started since, by whatever, is not.
fn still_stopped(db: &Db, containers: &[Value]) -> BTreeMap<String, Was> {
    let mut all = stopped(db);
    let runs = |name: &str, since: i64| {
        containers.iter().any(|c| {
            name_of(c) == name
                && c["State"]["Running"] == true
                && c["State"]["StartedAt"]
                    .as_str()
                    .and_then(crate::host::parse_rfc3339)
                    .map(crate::host::unix_seconds)
                    .is_some_and(|t| t > since)
        })
    };
    let back: Vec<String> =
        all.iter().filter(|(owner, was)| runs(owner, was.at)).map(|(owner, _)| owner.clone()).collect();
    if !back.is_empty() {
        db.change_json::<BTreeMap<String, Was>>(STOPPED, |kept| kept.retain(|owner, _| !back.contains(owner)));
        all.retain(|owner, _| !back.contains(owner));
    }
    all
}

/// Whether the user stopped the app this container is part of: nothing of moi's starts it again.
#[must_use]
pub fn is_stopped(db: &Db, container: &str) -> bool {
    stopped(db).iter().any(|(owner, was)| owner == container || was.policies.contains_key(container))
}

/// The containers and services of the apps the user stopped.
#[must_use]
pub fn stopped_containers(db: &Db) -> Vec<String> {
    stopped(db).into_iter().flat_map(|(owner, was)| was.policies.into_keys().chain([owner])).collect()
}

/// What to bring up of the Compose project in `dir`: everything (`Some` of nothing), or by name what the
/// user has not stopped, or nothing at all.
#[must_use]
pub fn to_bring_up(docker: &Docker, db: &Db, dir: &str) -> Option<Vec<String>> {
    let off = stopped_containers(db);
    if off.is_empty() {
        return Some(Vec::new());
    }
    let all = docker.containers_inspect().unwrap_or_default();
    let here = all.iter().filter(|c| crate::docker::labels(c)["com.docker.compose.project.working_dir"] == dir);
    let (stopped, others): (Vec<&Value>, Vec<&Value>) = here.partition(|c| off.contains(&name_of(c)));
    if stopped.is_empty() {
        return Some(Vec::new());
    }
    let names: BTreeSet<String> = others.iter().map(|c| label_of(c).to_string()).filter(|n| !n.is_empty()).collect();
    (!names.is_empty()).then(|| names.into_iter().collect())
}

/// The app a command line names: by its id, its name or its container.
///
/// # Errors
/// When there is none, with the names there are.
pub fn named(apps: &[App], name: &str) -> Result<App, String> {
    apps.iter()
        .find(|a| {
            a.id == slug(name)
                || a.name.eq_ignore_ascii_case(name)
                || a.address == name
                || a.parts.first().is_some_and(|p| p == name)
        })
        .cloned()
        .ok_or_else(|| format!("no app here is called {name}: `moi apps` lists them"))
}

fn owner(app: &App) -> String {
    if app.service.is_empty() { app.parts.first().cloned().unwrap_or_default() } else { app.service.clone() }
}

/// Wait until the app's first container runs, and its health check, where it has one, is well.
fn wait_well(host: &dyn Host, docker: &Docker, app: &App) -> Result<(), String> {
    let until = host.now() + std::time::Duration::from_secs(120);
    let container = app.parts.first().cloned().unwrap_or_default();
    loop {
        let all = docker.containers_inspect().unwrap_or_default();
        let c = all.iter().find(|c| {
            if app.service.is_empty() {
                name_of(c) == container
            } else {
                service_of(c) == app.service && c["State"]["Running"] == true
            }
        });
        if let Some(c) = c {
            let health = c["State"]["Health"]["Status"].as_str();
            if c["State"]["Running"] == true && health.is_none_or(|h| h == "healthy") {
                return Ok(());
            }
            if health == Some("unhealthy") {
                return Err(format!("{} runs, and its own health check says that it is not well", app.name));
            }
        }
        if host.now() > until {
            return Err(format!("{} did not come up within 2 minutes", app.name));
        }
        host.sleep(std::time::Duration::from_millis(500));
    }
}

fn service<'a>(services: &'a [Value], name: &str) -> Option<&'a Value> {
    services.iter().find(|s| s["Spec"]["Name"].as_str() == Some(name))
}

/// Stop the app's containers and start them again.
///
/// # Errors
/// When Docker refuses, or the app does not come up again.
pub fn restart(host: &Arc<dyn Host>, db: &Db, app: &App) -> Result<Change, String> {
    let docker = Docker::new(Arc::clone(host));
    if stopped(db).contains_key(&owner(app)) {
        return start(host, db, app);
    }
    work(&app.id, State::Starting, "Stopping it", 0.1);
    let done = (|| {
        if app.service.is_empty() {
            // what it needs first, then the app itself
            for (i, part) in app.parts.iter().rev().enumerate() {
                docker.restart(part).map_err(|e| format!("Docker did not restart {part}: {e}"))?;
                work(&app.id, State::Starting, "Starting it", 0.3 + 0.4 * (i + 1) as f32 / app.parts.len() as f32);
            }
        } else {
            let services = docker.services().map_err(|e| e.to_string())?;
            let s = service(&services, &app.service).ok_or("the service is gone")?;
            let mut spec = s["Spec"].clone();
            let force = spec["TaskTemplate"]["ForceUpdate"].as_u64().unwrap_or(0) + 1;
            spec["TaskTemplate"]["ForceUpdate"] = json!(force);
            docker.service_update(s, &spec).map_err(|e| e.to_string())?;
            work(&app.id, State::Starting, "Starting it", 0.5);
        }
        wait_well(host.as_ref(), &docker, app)
    })();
    worked(&app.id, done.is_ok());
    done?;
    Ok(Change::new(Place::Server, format!("app {}", app.name), "you asked for it")
        .before("running")
        .after("restarted")
        .undo("none: it runs as before"))
}

/// Stop an app: it stays off, also after a reboot, until it is started.
///
/// # Errors
/// When Docker refuses.
pub fn stop(host: &Arc<dyn Host>, db: &Db, app: &App) -> Result<Change, String> {
    let docker = Docker::new(Arc::clone(host));
    let mut was = Was { at: crate::host::unix_seconds(host.now()), ..Was::default() };
    if app.service.is_empty() {
        let all = docker.containers_inspect().map_err(|e| e.to_string())?;
        for part in &app.parts {
            let policy = all
                .iter()
                .find(|c| name_of(c) == *part)
                .and_then(|c| c["HostConfig"]["RestartPolicy"]["Name"].as_str().map(str::to_string));
            was.policies.insert(part.clone(), policy.filter(|p| !p.is_empty()).unwrap_or_else(|| "no".into()));
        }
    } else {
        let services = docker.services().map_err(|e| e.to_string())?;
        let s = service(&services, &app.service).ok_or("the service is gone")?;
        was.replicas = s["Spec"]["Mode"]["Replicated"]["Replicas"].as_u64().unwrap_or(1).max(1);
        was.policies.insert(app.service.clone(), String::new());
    }
    // written down first: whatever starts containers sees that this one is meant to be off
    db.change_json::<BTreeMap<String, Was>>(STOPPED, |all| {
        all.insert(owner(app), was.clone());
    });
    let done = (|| {
        if app.service.is_empty() {
            for part in &app.parts {
                docker.set_restart_policy(part, "no").map_err(|e| e.to_string())?;
            }
            for part in &app.parts {
                docker.stop(part).map_err(|e| format!("Docker did not stop {part}: {e}"))?;
            }
            Ok(())
        } else {
            replicas(&docker, &app.service, 0)
        }
    })();
    if let Err(e) = done {
        let _ = start(host, db, app);
        return Err(e);
    }
    mute(db, &app.id, None);
    Ok(Change::new(Place::Server, format!("app {}", app.name), "you asked for it")
        .before("running")
        .after("stopped: it stays off, also after a reboot")
        .undo(format!("`moi apps start {}`", app.id)))
}

fn replicas(docker: &Docker, name: &str, n: u64) -> Result<(), String> {
    let services = docker.services().map_err(|e| e.to_string())?;
    let s = service(&services, name).ok_or("the service is gone")?;
    let mut spec = s["Spec"].clone();
    spec["Mode"] = json!({ "Replicated": { "Replicas": n } });
    docker.service_update(s, &spec).map_err(|e| e.to_string())
}

/// Start an app that was stopped, as it was.
///
/// # Errors
/// When Docker refuses, or it does not come up.
pub fn start(host: &Arc<dyn Host>, db: &Db, app: &App) -> Result<Change, String> {
    let docker = Docker::new(Arc::clone(host));
    let was = stopped(db).remove(&owner(app)).unwrap_or_default();
    work(&app.id, State::Starting, "Starting it", 0.2);
    let done = (|| {
        if app.service.is_empty() {
            // what the others need first: a database is started before what asks it
            for (i, part) in app.parts.iter().rev().enumerate() {
                if let Some(policy) = was.policies.get(part) {
                    docker.set_restart_policy(part, policy).map_err(|e| e.to_string())?;
                }
                docker.start(part).map_err(|e| format!("Docker did not start {part}: {e}"))?;
                work(&app.id, State::Starting, "Starting it", 0.2 + 0.5 * (i + 1) as f32 / app.parts.len() as f32);
            }
        } else {
            replicas(&docker, &app.service, was.replicas.max(1))?;
        }
        db.change_json::<BTreeMap<String, Was>>(STOPPED, |all| {
            all.remove(&owner(app));
        });
        wait_well(host.as_ref(), &docker, app)
    })();
    worked(&app.id, done.is_ok());
    done?;
    Ok(Change::new(Place::Server, format!("app {}", app.name), "you asked for it")
        .before("stopped")
        .after("running")
        .undo(format!("`moi apps stop {}`", app.id)))
}

// ------------------------------------------------------------------------------------ mutes

/// What doesn't ring, until when (0: until it is up again).
#[must_use]
pub fn mutes(db: &Db) -> BTreeMap<String, i64> {
    db.conn()
        .prepare("SELECT app, until FROM mutes")
        .and_then(|mut s| s.query_map([], |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect()))
        .unwrap_or_default()
}

/// Mute an app until a time (0: until it is up again), or let it ring again.
pub fn mute(db: &Db, app: &str, until: Option<i64>) {
    let c = db.conn();
    let _ = match until {
        Some(until) => c.execute("INSERT OR REPLACE INTO mutes (app, until) VALUES (?1, ?2)", (app, until)),
        None => c.execute("DELETE FROM mutes WHERE app = ?1", [app]),
    };
}

/// Whether an app doesn't ring now.
#[must_use]
pub fn is_muted(db: &Db, app: &str, now: i64) -> bool {
    mutes(db).get(app).is_some_and(|until| *until == 0 || *until > now)
}
