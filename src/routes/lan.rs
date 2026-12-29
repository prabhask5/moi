//! Names on the LAN: every container with a web page answers at `<name>.<ending>`, over plain HTTP,
//! through the proxy. [`look`] says which container gets which name and why another gets none;
//! [`keep`] writes the routes, takes away those whose container is gone, and looks after the public
//! ones as well (ARCHITECTURE.md § Routes, Names on the LAN).

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::{Book, Cx, Entry, Missing, Opened, Who, label, unix};
use crate::apps::{self, App};
use crate::docker::Docker;
use crate::host::Host;
use crate::net::Client;
use crate::proxy::{self, Kind, Owner, To};
use crate::talk;

/// How long a container must have been seen missing before its name goes.
pub const GONE: i64 = 600;
/// The most one look adds to that time: the time between two looks of the daemon, and a minute.
const CREDIT: i64 = 360;
/// How long a port gets to answer when moi looks for a page on it.
const ANSWER: Duration = Duration::from_secs(2);

/// One container, as `moi route list` shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seen {
    pub container: String,
    /// The name it has or would have.
    pub name: Option<String>,
    pub to: Option<To>,
    pub app: Option<&'static App>,
    /// Why it gets no name.
    pub why_not: Option<String>,
    /// Nothing the user would look for in a list: a database, a stopped container, the proxy.
    pub quiet: bool,
    /// The network to connect it to first: the user switched a hidden container on.
    pub connect: Option<String>,
    /// The path that says whether what answers is well, where the table knows one.
    pub health: Option<&'static str>,
    /// A swarm service's task: its name changes with every update.
    pub task: bool,
    /// The swarm service it is a task of; empty when it is none.
    pub service: String,
    /// What the user does first, where only they can make the name work (an app that answers only
    /// to the names it lists).
    pub steps: Option<crate::talk::Steps>,
    /// It gets no new name for a reason that is not the user's (the name it would get is answered by
    /// another, or refused by the app): a name of moi's it has stays (ARCHITECTURE.md § Routes, "A name
    /// that works is never given up").
    pub stands: bool,
    /// The route of somebody else's that answers the name it would get, where moi may take it over
    /// after the user's yes (`moi route edit <name>` at a terminal): its file or label.
    pub over: Option<String>,
}

pub(crate) fn name_of(container: &Value) -> String {
    container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string()
}

/// The swarm service a task belongs to (`com.docker.swarm.service.name`); empty for a container that
/// is no task.
pub(crate) fn service_of(container: &Value) -> String {
    crate::docker::service_of(container).to_string()
}

/// Who a container is to a person and to a route: its swarm service for a task (whose own name
/// changes with every boot and update), else its own name. The one answer, used for every `lan:` key
/// of moi's, the book's entries, `moi route list` and every line a person reads: a key built from the
/// task's name would have moi's own route `lan:<service>` taken for somebody else's.
pub fn owner_name<'a>(name: &'a str, service: &'a str) -> &'a str {
    if service.is_empty() { name } else { service }
}

/// [`owner_name`] for a container as Docker describes it.
pub fn owner_of(container: &Value) -> String {
    owner_name(&name_of(container), &service_of(container)).to_string()
}

/// moi's owner key of the name at home of the container `owner` ([`owner_name`]).
pub fn route_key(owner: &str) -> String {
    format!("lan:{owner}")
}

impl Seen {
    /// [`owner_name`] of what was seen.
    pub fn owner(&self) -> &str {
        owner_name(&self.container, &self.service)
    }
}

/// Whether a route's container is this one: its own name, or for a swarm task its service's, which a
/// route of a service is keyed by: looked for among the tasks' names alone, a route keyed
/// `lan:<service>` would be taken for gone and removed. The one test of it, wherever a route's
/// container is compared with Docker's.
pub fn container_matches(route: &str, name: &str, service: &str) -> bool {
    !route.is_empty() && (route == name || route == service)
}

/// [`container_matches`] for a container as Docker describes it.
pub fn is_container(route: &str, container: &Value) -> bool {
    container_matches(route, &name_of(container), &service_of(container))
}

fn text<'a>(container: &'a Value, path: &[&str]) -> &'a str {
    path.iter().fold(container, |v, key| &v[*key]).as_str().unwrap_or_default()
}

fn on_host_network(container: &Value) -> bool {
    text(container, &["HostConfig", "NetworkMode"]) == "host"
}

/// Where a port of a container is published on the host, on every address of it.
fn published(container: &Value, port: u16) -> Option<u16> {
    let key = format!("{port}/tcp");
    [&container["NetworkSettings"]["Ports"][&key], &container["HostConfig"]["PortBindings"][&key]]
        .iter()
        .flat_map(|b| b.as_array().into_iter().flatten())
        .filter(|b| matches!(b["HostIp"].as_str().unwrap_or_default(), "" | "0.0.0.0" | "::"))
        .find_map(|b| b["HostPort"].as_str()?.parse().ok())
}

fn publishes_anything(container: &Value) -> bool {
    let bound = |ports: &Value| {
        ports.as_object().is_some_and(|p| p.values().any(|b| b.as_array().is_some_and(|b| !b.is_empty())))
    };
    on_host_network(container)
        || bound(&container["NetworkSettings"]["Ports"])
        || bound(&container["HostConfig"]["PortBindings"])
}

/// The ports a container says it listens on, in order.
pub(crate) fn exposed(container: &Value) -> Vec<u16> {
    let mut ports: Vec<u16> = [&container["Config"]["ExposedPorts"], &container["NetworkSettings"]["Ports"]]
        .iter()
        .flat_map(|p| p.as_object().into_iter().flatten())
        .filter_map(|(key, _)| key.strip_suffix("/tcp")?.parse().ok())
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}

pub(crate) fn address(container: &Value) -> Option<String> {
    if on_host_network(container) {
        return Some("127.0.0.1".to_string());
    }
    container["NetworkSettings"]["Networks"]
        .as_object()?
        .values()
        .find_map(|n| n["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(str::to_string))
}

/// Why a name on the LAN does not answer, asked as `moi route test` asks it; `None` when it does.
fn proven(cx: &Cx<'_>, docker: &Docker, opened: &Opened, entry: &Entry) -> Option<String> {
    let way = super::test::follow(cx, docker, Ok(opened), entry);
    let stage = way.stages.into_iter().find(|s| s.ok == Some(false))?;
    Some(format!("it does not answer ({}: {})", stage.name, stage.said))
}

/// Where an app on the host's network may have its page, best first, and whether that was read
/// rather than guessed.
struct Ports {
    ports: Vec<u16>,
    read: bool,
}

/// The ports of a container on the host's network (ARCHITECTURE.md § Routes, Names on the LAN):
/// those its own processes listen on (`crate::sockets`), the one the app's settings give first
/// (AdGuard Home's `http.address`), then the table's where its processes hold it. Where `ss` shows
/// none of its processes, the settings' port counts as read, and the table's is only a guess, tried
/// before it is used: on the host's network the table's port is often another program's.
fn host_ports(host: &dyn Host, sockets: &[crate::sockets::Socket], c: &Value, app: Option<&App>) -> Ports {
    let held = crate::sockets::of_container(host, sockets, text(c, &["Id"]));
    let written = app.and_then(|app| app.port_written(host, c));
    let table = app.map(|app| app.port_in(&c["Config"]["Env"]));
    if held.is_empty() {
        let read = written.is_some();
        let mut ports: Vec<u16> = written.into_iter().chain(table).collect();
        ports.extend(app.into_iter().flat_map(|app| app.ports.iter().copied()));
        ports.extend(exposed(c));
        let mut seen = Vec::new();
        ports.retain(|p| {
            !seen.contains(p) && {
                seen.push(*p);
                true
            }
        });
        return Ports { ports, read };
    }
    let first = [written, table].into_iter().flatten().find(|p| held.contains(p));
    let mut ports: Vec<u16> = first.into_iter().collect();
    ports.extend(held.iter().copied().filter(|p| Some(*p) != first));
    Ports { ports, read: first.is_some() }
}

/// Whether a port answers a browser under the name it would get: a page, a redirect to one, or a
/// sign-in prompt.
pub(crate) fn page(host: &Arc<dyn Host>, address: &str, port: u16, name: &str) -> bool {
    let client = Client::new(Arc::clone(host)).with_timeout(ANSWER);
    let Ok(answer) = client.send_as("GET", &format!("http://{address}:{port}/"), Some(name), &[], None) else {
        return false;
    };
    let html = answer.header("content-type").is_some_and(|t| t.starts_with("text/html")) || {
        let start = String::from_utf8_lossy(&answer.body[..answer.body.len().min(64)]).trim_start().to_lowercase();
        start.starts_with("<!doctype html") || start.starts_with("<html")
    };
    match answer.status {
        200..=299 => html,
        300..=399 => answer.header("location").is_some(),
        401 => answer.header("www-authenticate").is_some(),
        _ => false,
    }
}

/// What the user does so that an app that answers only to the names it lists answers to `name`:
/// the line to change in its compose file, and the command that makes the container again. moi never
/// edits that file itself.
fn allow_steps(c: &Value, app: &str, key: &str, listed: &[String], name: &str) -> crate::talk::Steps {
    let labels = &c["Config"]["Labels"];
    let files = labels["com.docker.compose.project.config_files"].as_str().unwrap_or_default();
    let file = files.split(',').next().unwrap_or_default().trim().to_string();
    let service = labels["com.docker.compose.service"].as_str().unwrap_or_default();
    let value = listed.iter().map(String::as_str).chain([name]).collect::<Vec<_>>().join(",");
    let steps = crate::talk::Steps::new(
        format!("Let {app} answer to {name}"),
        format!(
            "moi asks {app} under {name} at its next look (within five minutes) and makes the name once it answers"
        ),
        format!(
            "`moi route list` still shows {name} without a name: the container was not made again with the new line"
        ),
    )
    .why(format!("{app} refuses every name that is not in {key} (HTTP 400), and its list does not hold {name}"));
    if file.is_empty() {
        steps
            .at(format!("In the settings {app}'s container is made from, set {key} to:"), format!("{key}={value}"))
            .step("Make the container again with that setting (docker compose up -d, or the way you made it)")
    } else {
        let dir = std::path::Path::new(&file).parent().map(|d| d.display().to_string()).unwrap_or_default();
        let up = if service.is_empty() {
            format!("docker compose --project-directory {dir} up -d")
        } else {
            format!("docker compose --project-directory {dir} up -d {service}")
        };
        steps
            .at(format!("In {file}, under environment, set {key} to:"), format!("{key}: {value}"))
            .at("Make the container again with it, on this server:", format!("sudo {up}"))
    }
}

/// Why a name of moi's is answered with HTTP 400, where the app behind it keeps a list of the names
/// it answers to (Homepage's `HOMEPAGE_ALLOWED_HOSTS`) and the name is not on it: for the services
/// check, which then says so instead of a bare status.
pub fn refused(db: &crate::state::db::Db, docker: &Docker, site: &str) -> Option<String> {
    let book = Book::load(db);
    let entry = book.names.iter().find(|e| e.name.eq_ignore_ascii_case(site))?;
    let c = docker.container(&entry.container).ok()?;
    let app = app_of(&c)?;
    let key = app.hosts_env?;
    let listed = app.hosts_listed(&c["Config"]["Env"])?;
    let on = listed.iter().any(|n| n.split(':').next().unwrap_or_default().eq_ignore_ascii_case(site));
    (!on).then(|| format!("{} answers only to the names in {key}, and {site} is not among them", app.name))
}

/// The port a route of the proxy that moi did not make leads to on this container, by its name or
/// its swarm service's (`url: http://side-projects-app-x1y2z3:80` in a deploying tool's routing file).
fn routed_port(taken: &[crate::proxy::Name], c: &Value) -> Option<u16> {
    let names = [name_of(c), service_of(c)];
    taken.iter().filter(|route| !matches!(route.owner, Owner::Moi(_))).find_map(|route| {
        // `photos`, `container photos`, `service photos`
        let target = route.to.rsplit(' ').next().unwrap_or_default();
        names.iter().any(|n| !n.is_empty() && n == target).then_some(route.port).flatten()
    })
}

/// What a route of moi's is for, in words, from its key: `for the container notes`, `for the public
/// name notes.example.com`.
pub(crate) fn for_what(key: &str) -> String {
    match key.split_once(':') {
        Some(("lan", container)) => format!("for the container {container}"),
        Some(("public", name)) => format!("for the public name {name}"),
        _ => key.to_string(),
    }
}

/// Whose a route in the proxy is, in words.
fn whose(owner: &Owner, source: &str) -> String {
    match owner {
        Owner::Moi(key) => format!("moi's route {} ({source})", for_what(key)),
        Owner::Tool(by) => format!("a route of {by} ({source})"),
        Owner::Other => format!("a route moi did not make ({source})"),
    }
}

fn key_of(app: &App) -> &'static str {
    app.hosts_env.unwrap_or_default()
}

/// The app a container is: by its image, and moi's own Traefik by its name.
pub(crate) fn app_of(c: &Value) -> Option<&'static App> {
    if name_of(c) == proxy::own::CONTAINER {
        return Some(&proxy::own::PAGE);
    }
    apps::lookup(text(c, &["Config", "Image"]))
}

/// The container whose network one lives in: itself, or the one its `container:<id>` names.
fn home_of<'a>(containers: &'a [Value], c: &'a Value) -> Option<&'a Value> {
    let Some(id) = text(c, &["HostConfig", "NetworkMode"]).strip_prefix("container:") else { return Some(c) };
    containers.iter().find(|o| text(o, &["Id"]).starts_with(id) || name_of(o) == id)
}

/// What a look at the containers found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Looked {
    pub seen: Vec<Seen>,
    /// Every container Docker has: its name, its swarm service's (empty for none), and whether it runs.
    pub containers: Vec<(String, String, bool)>,
}

/// Which container gets which name on the LAN, and why another gets none. `Err`: Docker did not
/// answer, and nothing can be said. Nothing is changed but what the book remembers of the ports asked.
pub fn look(cx: &Cx<'_>, docker: &Docker, book: &mut Book, opened: Option<&Opened>) -> Result<Vec<Seen>, String> {
    looked(cx, docker, book, opened).map(|l| l.seen)
}

fn looked(cx: &Cx<'_>, docker: &Docker, book: &mut Book, opened: Option<&Opened>) -> Result<Looked, String> {
    let host = cx.host;
    let ending = super::ending(&cx.loaded.config);
    let mut containers = docker.containers_inspect().map_err(|e| format!("Docker does not answer: {e}"))?;
    containers.sort_by_key(name_of);
    let proxies: Vec<String> = proxy::find(host, docker).into_iter().map(|f| f.container).collect();
    let proxy = opened.and_then(|o| containers.iter().find(|c| name_of(c) == o.found.container));
    let taken = opened.and_then(|o| o.proxy.list().ok()).unwrap_or_default();
    let deployers = crate::deployers::Deployers::on(host.as_ref(), &containers);
    // a name the user asked for himself (`moi route add`, `moi route edit`) is his choice and stays
    let chosen = |container: &str| {
        book.on.iter().any(|c| c == container)
            || book.labels.contains_key(container)
            || book.ports.contains_key(container)
            || book.names.iter().any(|e| !e.public && e.container == container && e.over)
    };
    let chosen_of = |c: &Value| {
        let (name, service) = (name_of(c), service_of(c));
        chosen(&name) || (!service.is_empty() && chosen(&service))
    };
    let project = |c: &Value| text(c, &["Config", "Labels", "com.docker.compose.project"]).to_string();
    let image = |c: &Value| text(c, &["Config", "Image"]).to_string();
    let running = |c: &Value| c["State"]["Running"] == true || text(c, &["State", "Status"]) == "running";
    let images_of = |name: &str| -> Vec<String> {
        if name.is_empty() {
            return Vec::new();
        }
        containers.iter().filter(|c| project(c) == name && running(c)).map(&image).collect()
    };
    // whose network a container lives in: itself, or the one named by `container:<id>`
    let lives_in = |c| home_of(&containers, c);
    let found = |c: &Value| {
        let others = images_of(&project(c));
        let front = apps::fronted(&image(c), others.iter().map(String::as_str));
        (front, app_of(c))
    };
    // an app on the host's network: where its processes listen, and where its own settings say
    let sockets = if containers.iter().any(|c| running(c) && on_host_network(c)) {
        crate::sockets::listening(host.as_ref())
    } else {
        Vec::new()
    };
    let on_host: BTreeMap<String, Ports> = containers
        .iter()
        .filter(|c| running(c) && on_host_network(c))
        .map(|c| {
            let app = found(c).1;
            (name_of(c), host_ports(host.as_ref(), &sockets, c, app))
        })
        .collect();
    // the ports each container says are its own: by the user's word, the table, or its image
    let claims = |c: &Value| -> Vec<u16> {
        if let Some(port) = book.ports.get(&owner_of(c)) {
            return vec![*port];
        }
        // what routes to it already says its port (a deploying tool's file for a swarm service it serves)
        if let Some(port) = routed_port(&taken, c) {
            return vec![port];
        }
        if let Some(ports) = on_host.get(&name_of(c)) {
            return ports.ports.clone();
        }
        match found(c) {
            (Some((_, front)), _) => vec![front.port],
            (None, Some(app)) => vec![app.port_in(&c["Config"]["Env"])],
            (None, None) => exposed(c),
        }
    };
    let services = docker.services().unwrap_or_default();
    let mut seen: Vec<Seen> = Vec::new();
    let mut asked: BTreeMap<String, Option<u16>> = BTreeMap::new();
    for c in &containers {
        let container = name_of(c);
        // what the user said of it is kept by its service, for a swarm task
        let owner = owner_of(c);
        let mut one = Seen {
            container: container.clone(),
            name: None,
            to: None,
            app: None,
            why_not: None,
            quiet: false,
            connect: None,
            health: None,
            task: crate::docker::is_task(c),
            service: service_of(c),
            steps: None,
            stands: false,
            over: None,
        };
        let no = |mut one: Seen, quiet: bool, why: String| {
            one.quiet = quiet;
            one.why_not = Some(why);
            one
        };
        if !running(c) {
            seen.push(no(one, true, "it is not running".to_string()));
            continue;
        }
        // moi's own shows its page at home, for looking only
        if proxies.contains(&container) && container != proxy::own::CONTAINER {
            seen.push(no(one, true, "it is the reverse proxy".to_string()));
            continue;
        }
        // what another tool deploys is that tool's to route: moi gives it no name, no card, no rewrite
        // by itself
        let service = service_of(c);
        if let Some(by) = deployers.by(c).filter(|_| !chosen_of(c)) {
            seen.push(no(one, false, by.reason()));
            continue;
        }
        let (front, app) = found(c);
        // a store of data (a database, a pooler, a cache) has no page, even where a port of it answers
        if (front, app) == (None, None)
            && let Some(store) = apps::store(&image(c), &c["Config"]["Env"])
        {
            seen.push(no(one, true, format!("it is {}, {}: it has no web page", store.name, store.what)));
            continue;
        }
        one.app = front.map(|(app, _)| app).or(app);
        // a health path of the table only where the part of the app that answers it runs here
        let together = images_of(&project(c));
        let served = |path: &&str| {
            one.app.is_none_or(|app| together.is_empty() || app.served(path, together.iter().map(String::as_str)))
        };
        one.health = front.map(|(_, front)| front.health).or(app.map(|app| app.health)).filter(served);
        // the page of an app with a gateway of its own is reached through the gateway
        if let (None, Some(app)) = (front, app)
            && let Some(gate) = app.front
            && let Some(gateway) = containers.iter().find(|o| {
                project(o) == project(c) && !project(c).is_empty() && gate.images.contains(&apps::repository(&image(o)))
            })
        {
            seen.push(no(one, true, format!("{} is reached through its gateway {}", app.name, name_of(gateway))));
            continue;
        }
        let short = book
            .labels
            .get(&container)
            .cloned()
            .or_else(|| one.app.and_then(|app| app.lan).map(str::to_string))
            .unwrap_or_else(|| {
                // a task's name changes with every update; its service's does not
                let service = crate::docker::service_of(c);
                label(if one.task && !service.is_empty() { service } else { &container })
            });
        if short.is_empty() {
            seen.push(no(one, true, "its name has no letter a host name could hold".to_string()));
            continue;
        }
        let mut name = format!("{short}.{ending}");
        // an app that answers only to the names it lists (Homepage) gets one of those, or none: a name
        // it is not given could only be refused. moi's own Homepage has its list kept by moi
        let own = container == crate::homepage::first::CONTAINER && crate::homepage::install::installed(host.as_ref());
        if !own
            && !book.labels.contains_key(&owner)
            && let Some(app) = one.app
            && app.hosts_env.is_some()
            && let Some(listed) = app.hosts_listed(&c["Config"]["Env"])
        {
            let bare: Vec<String> =
                listed.iter().map(|n| n.split(':').next().unwrap_or_default().to_lowercase()).collect();
            let ours = |n: &str| n.ends_with(&format!(".{ending}")) || n == ending;
            // answered by a route that is not this container's own
            let key = route_key(owner_name(&container, &service));
            let others =
                |n: &str| taken.iter().find(|t| t.host.eq_ignore_ascii_case(n) && t.owner != Owner::Moi(key.clone()));
            // the name moi gave it already, while the app still lists it; then <app>.<ending>; then
            // any name it lists that moi can take
            let had = book
                .names
                .iter()
                .find(|e| !e.public && container_matches(&e.container, &container, &service))
                .map(|e| e.name.to_lowercase());
            let fits = had
                .filter(|n| bare.contains(n) && others(n).is_none())
                .or_else(|| bare.iter().find(|n| **n == name.to_lowercase() && others(n).is_none()).cloned())
                .or_else(|| bare.iter().find(|n| ours(n) && others(n).is_none()).cloned());
            match fits {
                Some(fit) => name = fit,
                None => {
                    let clashes: Vec<String> = bare
                        .iter()
                        .filter(|n| ours(n))
                        .filter_map(|n| others(n).map(|t| format!("{n} is answered by {}", whose(&t.owner, &t.source))))
                        .collect();
                    one.name = Some(name.clone());
                    // a name the app no longer lists does not work either: only one taken by another stands
                    one.stands = !clashes.is_empty();
                    let why = if clashes.is_empty() {
                        one.steps = Some(allow_steps(c, app.name, key_of(app), &listed, &name));
                        format!(
                            "{} answers only to the names in {} ({}), and {name} is not among them: moi makes no name it would refuse (`moi route list` shows the line to add)",
                            app.name,
                            key_of(app),
                            if listed.is_empty() { "none set".to_string() } else { listed.join(", ") }
                        )
                    } else {
                        format!(
                            "{} answers only to the names in {}, and moi can take none of them: {} (`moi route edit {} --name NAME` names one of them, once it is free)",
                            app.name,
                            key_of(app),
                            clashes.join("; "),
                            name
                        )
                    };
                    seen.push(no(one, false, why));
                    continue;
                }
            }
        }
        one.name = Some(name.clone());
        if book.off.contains(&owner) {
            seen.push(no(one, false, format!("switched off (`moi route edit {name} --on`)")));
            continue;
        }
        let Some(home) = lives_in(c) else {
            seen.push(no(one, false, "the container whose network it lives in is gone".to_string()));
            continue;
        };
        // several containers in one network: a port belongs to the one that says it is its own, and
        // to nobody when two say so
        let together: Vec<&Value> =
            containers.iter().filter(|o| running(o) && lives_in(o).is_some_and(|h| h["Id"] == home["Id"])).collect();
        let mine = claims(c);
        let contested: Vec<(u16, String)> = mine
            .iter()
            .filter_map(|port| {
                // the container that lends its network lists its guests' ports as its own without
                // saying so: only what it is known to serve itself counts against a guest
                let says = |o: &Value| {
                    o["Id"] != home["Id"] || found(o) != (None, None) || book.ports.contains_key(&name_of(o))
                };
                let other = together.iter().find(|o| o["Id"] != c["Id"] && says(o) && claims(o).contains(port))?;
                Some((*port, name_of(other)))
            })
            .collect();
        let free: Vec<u16> = mine.iter().copied().filter(|p| !contested.iter().any(|(c, _)| c == p)).collect();
        if let (true, Some((port, other))) = (free.is_empty(), contested.first()) {
            seen.push(no(
                one,
                false,
                format!(
                    "it shares the network of {} with {other}, and both say port {port} is theirs: if it is its own, on this server: moi route edit {name} --port {port} (else the port its own settings give its page)",
                    name_of(home)
                ),
            ));
            continue;
        }
        // nothing published and on a network of its own only: its author hid it
        let shared = proxy.and_then(|p| docker.shared_network(p, home).ok().flatten());
        let swarm = one.task;
        let hidden = proxy.is_some() && shared.is_none() && !publishes_anything(home) && !swarm;
        if hidden && !book.on.contains(&owner) {
            let known = one.app.is_some();
            seen.push(no(
                one,
                !known,
                format!(
                    "it publishes no port and is on a network of its own only, so its author keeps it to itself (`moi route edit {name} --on` gives it the name and connects it to the proxy's network)"
                ),
            ));
            continue;
        }
        // the port of its page: said, known, or found by asking; on the host's network a port that
        // was neither read from the app's settings nor seen held by its processes is tried first
        let guessed = !book.ports.contains_key(&owner) && on_host.get(&container).is_some_and(|p| !p.read);
        let known = book.ports.contains_key(&owner) || one.app.is_some() || routed_port(&taken, c).is_some();
        let port = if known && !guessed {
            free.first().copied()
        } else if guessed {
            // asked at the address itself: under the name, the proxy on this server could answer
            // for it on a port that is another app's
            free.iter().copied().find(|port| page(host, "127.0.0.1", *port, &format!("127.0.0.1:{port}")))
        } else {
            let key = format!("{}@{}", text(c, &["Id"]), text(c, &["State", "StartedAt"]));
            let found = match book.pages.get(&key) {
                Some(found) => *found,
                None => address(home).and_then(|at| free.iter().copied().find(|port| page(host, &at, *port, &name))),
            };
            asked.insert(key, found);
            found
        };
        let Some(port) = port else {
            // one look that finds no page does not take away a name of moi's that answered
            one.stands = book
                .names
                .iter()
                .any(|e| !e.public && container_matches(&e.container, &container, &service) && e.problem.is_none());
            let why = match (guessed, one.app) {
                (true, Some(app)) => format!(
                    "{}'s page answers on none of the ports moi tried ({}): it is on the server's own network, its own settings do not say where its page is, and none of its processes is seen listening. If it is on another port, `moi route edit {name} --port` with that port, on this server, leads the name there",
                    app.name,
                    free.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")
                ),
                _ => "no web page was found on its ports".to_string(),
            };
            seen.push(no(one, !guessed, why));
            continue;
        };
        // how the proxy reaches it
        let target = name_of(home);
        let Some(proxy) = proxy else {
            // no proxy to write into: the list still says what the name would be
            one.to = Some(To::Container { name: target, port });
            seen.push(one);
            continue;
        };
        let proxy_name = name_of(proxy);
        if on_host_network(home) {
            one.to = Some(To::Host { port });
        } else if swarm || on_host_network(proxy) {
            // a swarm service says in its own description where its port is on the server
            let service = crate::docker::service_of(c);
            let by_service = || {
                services.iter().filter(|s| s["Spec"]["Name"] == service && !service.is_empty()).find_map(|s| {
                    [&s["Endpoint"]["Ports"], &s["Spec"]["EndpointSpec"]["Ports"]]
                        .iter()
                        .flat_map(|ports| ports.as_array().into_iter().flatten())
                        .find(|p| p["TargetPort"] == port && p["Protocol"].as_str().unwrap_or("tcp") == "tcp")
                        .and_then(|p| u16::try_from(p["PublishedPort"].as_u64()?).ok())
                })
            };
            match published(home, port).or_else(by_service) {
                Some(port) => one.to = Some(To::Host { port }),
                // a service keeps its name through every update, and Docker's DNS answers it on each
                // overlay network the service is on: the proxy that shares one reaches it by that name
                None if swarm && !service.is_empty() && shared.is_some() && !on_host_network(proxy) => {
                    one.container = service.to_string();
                    one.to = Some(To::Container { name: service.to_string(), port });
                }
                None if swarm => {
                    seen.push(no(one, false, "it is a swarm service's container, whose name changes with every update, its port is not published on the server, and the proxy shares no network with the service".to_string()));
                    continue;
                }
                None => {
                    seen.push(no(one, false, format!("{proxy_name} runs on the server's own network, where a container's name means nothing, and port {port} of {target} is not published on the server")));
                    continue;
                }
            }
        } else if shared.is_some() {
            one.to = Some(To::Container { name: target, port });
        } else if hidden {
            // switched on by the user: the shared network where one is chosen and the proxy is on it
            // (§ The shared network), else the proxy's first network by name that has names
            let networks = docker.networks().unwrap_or_default();
            let shared = cx.loaded.config.network.shared.clone();
            let mut names: Vec<String> = proxy["NetworkSettings"]["Networks"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(n, _)| n.clone())
                .filter(|n| !matches!(n.as_str(), "bridge" | "docker_gwbridge"))
                .filter(|n| networks.iter().any(|net| net["Name"] == n.as_str() && net["Driver"] == "bridge"))
                .collect();
            names.sort();
            let network = shared.filter(|s| names.contains(s)).or_else(|| names.into_iter().next());
            match network {
                Some(network) => {
                    one.connect = Some(network);
                    one.to = Some(To::Container { name: target, port });
                }
                None => {
                    seen.push(no(
                        one,
                        false,
                        format!("{proxy_name} is on no bridge network of its own that {target} could be connected to"),
                    ));
                    continue;
                }
            }
        } else {
            seen.push(no(
                one,
                false,
                format!("{proxy_name} and {target} share no network, so the proxy cannot reach it"),
            ));
            continue;
        }
        // somebody else's route answers for the name already
        let key = route_key(owner_name(&container, &service));
        // (moi's own route that answers in its place, after the user's yes, settles it)
        let ours = taken.iter().any(|n| n.host == name && n.owner == Owner::Moi(key.clone()));
        // a route of somebody else's that moi's took the place of after a yes is replaced, and never in
        // the way again, whichever task answers the name now
        let replaced = book.names.iter().any(|e| !e.public && e.over && e.name.eq_ignore_ascii_case(&name));
        if !ours
            && let Some(other) = taken.iter().find(|n| {
                n.host == name && n.owner != Owner::Moi(key.clone()) && !(replaced && n.owner == Owner::Other)
            })
        {
            one.stands = true;
            let by = whose(&other.owner, &other.source);
            // a label is the container's own say about its name: not offered
            let why = if other.owner == Owner::Other && !other.source.starts_with("label of") {
                one.over = Some(other.source.clone());
                format!(
                    "{name} is answered already by {by}: `moi route edit {name}` at a terminal asks whether moi's route takes its place"
                )
            } else {
                format!("{name} is answered already by {by}")
            };
            seen.push(no(one, false, why));
            continue;
        }
        if let Some(first) = seen.iter().find(|s| s.name.as_deref() == Some(&name) && s.why_not.is_none()) {
            let why = format!(
                "{name} is the name of {} already: `moi route edit` gives one of them another",
                first.container
            );
            one.stands = true;
            seen.push(no(one, false, why));
            continue;
        }
        seen.push(one);
    }
    // what was asked stays asked while the container is the same one
    book.pages = asked;
    Ok(Looked { seen, containers: containers.iter().map(|c| (name_of(c), service_of(c), running(c))).collect() })
}

/// The setting with what the routes job last found waiting for the user ([`Kept::waiting`]): each
/// is logged once, and the screen counts them.
pub const WAITING: &str = "routes-waiting";

/// What a [`keep`] did and found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    pub added: Vec<String>,
    pub removed: Vec<String>,
    /// Files of Traefik's that stopped every reload and were put right.
    pub repaired: Vec<String>,
    pub problems: Vec<String>,
    /// What waits for the user's word, not for a repair: a question `moi doctor` or `moi route edit`
    /// asks at a terminal, or a line in an app's settings. Never a failure.
    pub waiting: Vec<String>,
    /// Containers the user's word put on a network of the proxy's in this look, and the network.
    pub connected: Vec<(String, String)>,
    /// Names in force, at home and public.
    pub names: usize,
    /// Why nothing could be done at all.
    pub stopped: Option<String>,
    /// The names moi's own Homepage answers to, when this look changed them (§ Homepage cards).
    pub homepage: Option<String>,
}

impl Kept {
    pub fn summary(&self) -> String {
        let mut parts = vec![format!("{} names", self.names)];
        for (what, list) in [("added", &self.added), ("removed", &self.removed), ("repaired", &self.repaired)] {
            if !list.is_empty() {
                parts.push(format!("{what} {}", list.join(", ")));
            }
        }
        if let Some(first) = self.problems.first() {
            parts
                .push(format!("{first}{}", if self.problems.len() > 1 { " (and more: `moi route list`)" } else { "" }));
        }
        if !self.waiting.is_empty() {
            parts.push(format!("{} waiting for you (`moi doctor` asks)", self.waiting.len()));
        }
        parts.join("; ")
    }
}

/// Put every name right: the LAN names of the containers that are there, none for those that are
/// gone for ten minutes, and moi's public routes as the book has them. `ask`: a person is there to
/// give a missing login. What it found is in the book, for the list and the screen.
pub fn keep(cx: &Cx<'_>, docker: &Docker, ask: bool) -> Kept {
    let host = cx.host;
    let now = unix(host.as_ref());
    let mut book = Book::load(cx.db);
    let mut kept = Kept::default();
    let opened = match super::open(cx, docker, ask) {
        Ok(opened) => opened,
        Err(why) => {
            // nothing to write into: only said where somebody would miss it
            let wanted = !book.names.is_empty() || !proxy::find(host, docker).is_empty();
            book.stopped = wanted.then(|| why.clone());
            book.looked = now;
            book.save(cx.db);
            kept.stopped = Some(why);
            return kept;
        }
    };
    book.stopped = None;
    let looked = match looked(cx, docker, &mut book, Some(&opened)) {
        Ok(looked) => looked,
        Err(why) => {
            // an error is not "gone": nothing is counted and nothing removed
            kept.stopped = Some(why);
            return kept;
        }
    };
    // A deploying tool's empty sections (`routers: {}`) stop every reload of Traefik, and with it every route written below
    if opened.found.kind == Kind::Traefik {
        let keep = cx.state.archive().join("routes").join(format!("{}-traefik", crate::archive::stamp_at(now)));
        for broken in proxy::traefik::broken(host.as_ref(), docker) {
            let file = broken.file.display().to_string();
            let text = host.read_to_string(&broken.file).unwrap_or_default();
            match proxy::traefik::repair(host.as_ref(), &broken.file, &keep) {
                Ok(true) => {
                    crate::talk::changed(
                        host.as_ref(),
                        talk::Change::new(
                            talk::Place::Server,
                            format!("file {file}"),
                            format!(
                                "Traefik stopped reloading on it ({}), and with it every name's route",
                                broken.error
                            ),
                        )
                        .before("an empty section Traefik refuses")
                        .after("the same file without it, meaning the same")
                        .copy(keep.display().to_string())
                        .undo(crate::undo::keep_text(
                            host.as_ref(),
                            &cx.state.archive(),
                            &broken.file,
                            &text,
                        )),
                    );
                    kept.repaired.push(format!("{file} ({}; as it was: {})", broken.error, keep.display()));
                }
                Ok(false) => kept.problems.push(format!(
                    "{file} stops Traefik's reloads ({}) and cannot be put right without changing what it means",
                    broken.error
                )),
                Err(e) => kept.problems.push(format!("{file} stops Traefik's reloads ({}): {e}", broken.error)),
            }
        }
    }
    // a name of moi's that another route answers too: said at every look, asked in `moi doctor`
    kept.waiting.extend(super::doubles::look(cx, &opened).iter().map(super::doubles::Double::line));
    // an app that refuses the name it would get waits for the user's line in its settings
    for one in looked.seen.iter().filter(|s| s.steps.is_some()) {
        kept.waiting.extend(one.why_not.clone());
    }
    // a route moi did not make in the way: the daemon never asks, the command that asks is said
    for one in looked.seen.iter().filter(|s| s.over.is_some()) {
        kept.waiting.extend(one.why_not.clone());
    }
    let mut wanted: Vec<String> = Vec::new();
    // containers whose new name could not be made to work: the name they had stays
    let mut failed: Vec<String> = Vec::new();
    for one in looked.seen.iter().filter(|s| s.why_not.is_none()) {
        let (Some(name), Some(to)) = (&one.name, &one.to) else { continue };
        if let Some(network) = &one.connect {
            if let Err(e) = docker.network_connect(network, &one.container) {
                kept.problems.push(format!("{name}: {} cannot be connected to {network}: {e}", one.container));
                failed.push(one.container.clone());
                continue;
            }
            crate::talk::changed(
                host.as_ref(),
                talk::Change::new(
                    talk::Place::Server,
                    format!("container {}", one.container),
                    format!("{name} needs the reverse proxy to reach it, on the network they share"),
                )
                .before(format!("not on {network}"))
                .after(format!("on {network}"))
                .undo(crate::undo::command(crate::undo::Action::Joined {
                    network: network.clone(),
                    container: one.container.clone(),
                    joined: false,
                })),
            );
            kept.connected.push((one.container.clone(), network.clone()));
        }
        let entry = Entry {
            name: name.clone(),
            public: false,
            container: one.owner().to_string(),
            to: to.clone(),
            app: one.app.map_or_else(|| one.owner().to_string(), |app| app.name.to_string()),
            who: Who::Anyone,
            health: one.health.unwrap_or_default().to_string(),
            open: Vec::new(),
            blocked: Vec::new(),
            only: Vec::new(),
            keyword: None,
            // what took somebody else's place after a yes keeps that yes
            over: book.names.iter().any(|e| !e.public && e.over && e.name.eq_ignore_ascii_case(name)),
            problem: None,
            task: one.task,
            home: None,
            key: false,
            direct: false,
        };
        wanted.push(name.clone());
        let booked = book.entry(name).cloned();
        let new = booked.is_none();
        let mut written = false;
        // a route that took another's place after a yes is put over it again (the copy was kept then).
        // Traefik's precedence removes nothing; Nginx Proxy Manager's would delete a host the user
        // made since, which only a question may do
        let put = if entry.over && opened.found.kind == crate::proxy::Kind::Traefik {
            opened.proxy.put_over(&entry.route(), &cx.state.archive().join("routes"))
        } else {
            opened.proxy.put(&entry.route())
        };
        let problem = match put {
            Ok(applied) => {
                written = true;
                if new {
                    kept.added.push(name.clone());
                    book.note(now, name, true);
                }
                if applied.changed {
                    let mut change = talk::Change::new(
                        talk::Place::Proxy,
                        format!("route {name} in {}", opened.found.container),
                        if new {
                            format!("{} has a web page, and every app gets a name at home", one.container)
                        } else {
                            "it was not as moi wrote it".to_string()
                        },
                    )
                    .after(format!("{name} → {}", to_words(to)))
                    .undo(format!("`moi route edit {name} --off`"));
                    if !new {
                        change = change.before("another version of moi's route");
                    }
                    crate::talk::changed(host.as_ref(), change);
                }
                if applied.in_force {
                    // asked the way `moi route test` asks it, once after it is made or changed, and
                    // again while it did not answer: a name that leads nowhere is a problem, with why
                    let unproven = booked.as_ref().is_none_or(|b| b.to != entry.to || b.problem.is_some());
                    unproven.then(|| proven(cx, docker, &opened, &entry)).flatten()
                } else {
                    Some(applied.why_not.unwrap_or_else(|| "the proxy does not answer for it".into()))
                }
            }
            Err(e) => Some(e.to_string()),
        };
        if let Some(why) = &problem {
            kept.problems.push(format!("{name}: {why}"));
            failed.push(one.container.clone());
        } else {
            kept.names += 1;
        }
        // a route that is written is moi's name, also while the proxy does not answer for it yet
        if !new || written {
            book.put(Entry { problem, ..entry });
        }
    }
    // moi's LAN routes nobody wants any more: at once when the container is there (switched off,
    // renamed, hidden again), after ten minutes of seeing it missing when it is gone
    let boot = crate::daemon::boot_id(host.as_ref()).unwrap_or_default();
    let mine: Vec<(String, String)> = opened
        .proxy
        .list()
        .unwrap_or_default()
        .into_iter()
        .filter_map(|n| match n.owner {
            Owner::Moi(key) => key.strip_prefix("lan:").map(|c| (n.host, c.to_string())),
            _ => None,
        })
        .collect();
    let mut still_missing: BTreeMap<String, Missing> = BTreeMap::new();
    for (name, container) in mine.iter().filter(|(name, _)| !wanted.contains(name)) {
        // the container, or a service's tasks (running when one of them runs)
        let tasks: Vec<bool> = looked
            .containers
            .iter()
            .filter(|(name, service, _)| container_matches(container, name, service))
            .map(|(_, _, running)| *running)
            .collect();
        let there = (!tasks.is_empty()).then(|| ((), tasks.contains(&true)));
        let is = |s: &&Seen| container_matches(container, &s.container, &s.service);
        // a name that works is never given up for one moi cannot make: it stays, and why is said
        let stands = looked.seen.iter().filter(is).find(|s| s.stands);
        if let (Some(one), Some((_, true))) = (stands, there)
            && !looked.seen.iter().filter(is).any(|s| s.why_not.is_none())
        {
            kept.names += 1;
            // a note on the name, said once, never a failure of the job
            kept.waiting.push(format!(
                "{name} stays the name of {container}, though {}",
                one.why_not.clone().unwrap_or_default()
            ));
            continue;
        }
        if matches!(there, Some((_, true))) && failed.contains(container) {
            kept.names += 1;
            kept.problems.push(format!("{name} stays the name of {container} until its new name works"));
            continue;
        }
        // a container that is stopped is not gone: its name waits for it
        if matches!(there, Some((_, false))) {
            kept.names += 1;
            continue;
        }
        if there.is_none() {
            let before = book.missing.get(container).filter(|m| m.boot == boot);
            let seconds = before.map_or(0, |m| m.seconds + (now - m.last).clamp(0, CREDIT));
            if seconds < GONE {
                still_missing.insert(container.clone(), Missing { boot: boot.clone(), seconds, last: now });
                kept.names += 1;
                continue;
            }
        }
        match opened.proxy.remove(name) {
            Ok(_) => {
                book.take(name);
                book.note(now, name, false);
                kept.removed.push(name.clone());
                crate::talk::changed(
                    host.as_ref(),
                    talk::Change::new(
                        talk::Place::Proxy,
                        format!("route {name} in {}", opened.found.container),
                        if let Some(why) = looked.seen.iter().filter(is).find_map(|s| {
                            s.why_not.as_deref().filter(|why| {
                                why.starts_with("deployed by ") || why.starts_with("deployed in the Swarm by ")
                            })
                        }) {
                            format!("{container}: {why}")
                        } else if there.is_some() {
                            format!("{container} is to have no name at home (switched off, renamed or no page)")
                        } else {
                            format!("the container {container} has been gone for ten minutes")
                        },
                    )
                    .before(format!("{name} → {container}"))
                    .undo(if there.is_some() {
                        format!("`moi route edit {name} --on` gives {container} its name at home again")
                    } else {
                        "none needed: the daemon gives the container its name again when it is back".to_string()
                    }),
                );
            }
            Err(e) => kept.problems.push(format!("{name}: its route cannot be taken away: {e}")),
        }
    }
    book.missing = still_missing;
    // a name the book has and the proxy no longer does (its file was deleted, the proxy is another)
    let lost: Vec<String> = book
        .names
        .iter()
        .filter(|e| !e.public && !wanted.contains(&e.name) && !mine.iter().any(|(name, _)| *name == e.name))
        .map(|e| e.name.clone())
        .collect();
    for name in lost {
        book.take(&name);
    }
    // the public names: the route in the proxy only; what is at Cloudflare has its own daily look
    for mut entry in book.names.clone().into_iter().filter(|e| e.public) {
        if entry.direct {
            kept.names += 1;
            continue;
        }
        let was = crate::proxy::before(opened.proxy.as_ref(), &entry.name);
        let put = opened.proxy.put(&entry.route());
        if let Ok(applied) = &put
            && applied.changed
        {
            crate::talk::changed(
                host.as_ref(),
                talk::Change::new(
                    talk::Place::Proxy,
                    format!("route {} in {}", entry.name, opened.found.container),
                    "the public name's route was gone or not as moi wrote it",
                )
                .before(was)
                .after(format!("{} → {}, over HTTPS only", entry.name, to_words(&entry.to)))
                .undo(format!("`moi route remove {}` takes the public name away", entry.name)),
            );
        }
        entry.problem = match put {
            Ok(applied) if applied.in_force => None,
            Ok(applied) => Some(applied.why_not.unwrap_or_else(|| "the proxy does not answer for it".into())),
            Err(e) => Some(e.to_string()),
        };
        match &entry.problem {
            Some(why) => kept.problems.push(format!("{}: {why}", entry.name)),
            None => kept.names += 1,
        }
        book.put(entry);
    }
    let half = crate::cloudflare::half_made(cx.db);
    for name in super::public::unrecorded(opened.proxy.as_ref(), &book).iter().filter(|n| !half.contains(n)) {
        kept.problems.push(format!(
            "{name} leads to an app by a route of moi's that moi has no record of: `moi route remove {name}` takes it away"
        ));
    }
    book.looked = now;
    book.save(cx.db);
    // moi's own Homepage answers to the names it has now, and to no other
    match crate::homepage::install::allow(host.as_ref(), &crate::homepage::install::names(&book)) {
        Ok(said) => kept.homepage = said,
        Err(why) => kept.problems.push(format!("Homepage: {why}")),
    }
    kept
}

/// Where a route leads, in words.
pub(crate) fn to_words(to: &To) -> String {
    match to {
        To::Container { name, port } => format!("the container {name}, port {port}"),
        To::Host { port } => format!("port {port} of this server"),
        To::Redirect(to) => format!("a redirect to {to}"),
    }
}

/// What the user changes about a name on the LAN.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    /// The first part of the name.
    pub label: Option<String>,
    pub port: Option<u16>,
    /// Switched on or off.
    pub on: Option<bool>,
    /// Someone is there to ask whether moi's route takes the place of a route moi did not make.
    pub ask: bool,
}

/// Write a change into the book: the next [`keep`] carries it out. `name` is the name, its first
/// part, or the container. Returns the container and what was noted.
pub fn change(cx: &Cx<'_>, docker: &Docker, name: &str, change: &Change) -> Result<(String, Vec<String>), String> {
    let mut book = Book::load(cx.db);
    let opened = super::open(cx, docker, true).ok();
    let seen = look(cx, docker, &mut book, opened.as_ref())?;
    let one = seen
        .iter()
        .find(|s| {
            s.container == name
                || s.name.as_deref() == Some(name)
                || s.name.as_deref().and_then(|n| n.split('.').next()) == Some(name)
                // a swarm task by its service's name, which outlives the task
                || (s.task && s.service == name)
        })
        .ok_or_else(|| {
            format!("no container has the name {name}, and nothing was changed: `moi route list --all` shows every container and its name")
        })?;
    // a swarm task is known by its service, whose name outlives it
    let container = one.owner().to_string();
    let ending = super::ending(&cx.loaded.config).to_string();
    // one moi gives no name by itself (another tool deploys it) has the one it would have
    let full = one.name.clone().unwrap_or_else(|| {
        let first = book
            .labels
            .get(&container)
            .cloned()
            .unwrap_or_else(|| label(if one.task && !one.service.is_empty() { &one.service } else { &container }));
        format!("{first}.{ending}")
    });
    let mut said = Vec::new();
    let mut changes: Vec<talk::Change> = Vec::new();
    // a route moi did not make answers the name: taken over only after a yes, a copy kept
    if let (Some(source), true, Some(opened), Some(to)) = (&one.over, change.ask, &opened, &one.to) {
        let now = unix(cx.host.as_ref());
        let kept = cx.state.archive().join("routes").join(format!("{}-{container}", crate::archive::stamp_at(now)));
        let question = talk::Question::yes_no(
            format!("{full} in the reverse proxy {}", opened.found.container),
            "Let moi's route answer in its place?",
            format!("nothing changes, and {container} has no name at home through moi; the screen keeps saying so."),
        )
        .now(format!("{full} is answered by a route moi did not make ({source})."))
        .yes(format!(
            "moi's route answers {full}, to {container}; the other stays where it is, unanswered, with a copy of {source} in {}.",
            kept.display()
        ))
        .undo(format!("`moi route edit {full} --off` takes moi's route away; the other answers again."));
        if talk::ask_yes_no(cx.host.as_ref(), &question, false) == Some(true) {
            let file = std::path::Path::new(source.as_str());
            if cx.host.metadata(file).is_ok() {
                cx.host.create_dir_all(&kept, 0o700).map_err(|e| e.to_string())?;
                let text = cx.host.read(file).map_err(|e| e.to_string())?;
                let copy = kept.join(file.file_name().unwrap_or_default());
                cx.host.write(&copy, &text, 0o600).map_err(|e| e.to_string())?;
            }
            let entry = Entry {
                name: full.clone(),
                public: false,
                container: container.clone(),
                to: to.clone(),
                app: one.app.map_or_else(|| container.clone(), |app| app.name.to_string()),
                who: Who::Anyone,
                health: one.health.unwrap_or_default().to_string(),
                open: Vec::new(),
                blocked: Vec::new(),
                only: Vec::new(),
                keyword: None,
                over: true,
                problem: None,
                task: one.task,
                home: None,
                key: false,
                direct: false,
            };
            opened.proxy.put_over(&entry.route(), &kept).map_err(|e| e.to_string())?;
            crate::talk::changed(
                cx.host.as_ref(),
                talk::Change::new(
                    talk::Place::Proxy,
                    format!("route {full} in {}", opened.found.container),
                    "you said yes to moi's route taking the place of the one that was there",
                )
                .before(format!("{full} answered by {source}"))
                .after(format!("{full} → {}", to_words(to)))
                .copy(kept.display().to_string())
                .undo(format!("`moi route edit {full} --off`")),
            );
            book.note(now, &full, true);
            book.put(entry);
            book.save(cx.db);
            said.push(format!("{full} is answered by moi's route now, to {container}"));
            return Ok((container, said));
        }
    }
    let setting = |what: String, before: String, after: String, undo: String| {
        talk::Change::new(talk::Place::Server, what, "you changed it with `moi route edit`")
            .before(before)
            .after(after)
            .undo(undo)
    };
    if let Some(new) = &change.label {
        let new = new.trim().to_lowercase();
        let new = new.strip_suffix(&format!(".{ending}")).unwrap_or(&new).to_string();
        if new.is_empty() || label(&new) != new {
            return Err(format!(
                "`{new}` cannot be the first part of a name, and nothing was changed: use lower-case letters, digits and hyphens"
            ));
        }
        let first = full.split('.').next().unwrap_or_default().to_string();
        if format!("{new}.{ending}") != full {
            said.push(format!(
                "{container} is to be {new}.{ending} at home: its route in the reverse proxy changes now"
            ));
            changes.push(setting(
                format!("the name of {container} at home"),
                full.clone(),
                format!("{new}.{ending}"),
                format!("`moi route edit {new}.{ending} --name {first}`"),
            ));
            book.labels.insert(container.clone(), new);
        }
    }
    if let Some(port) = change.port {
        let was = book.ports.get(&container).copied().or(match &one.to {
            Some(To::Container { port, .. } | To::Host { port }) => Some(*port),
            _ => None,
        });
        if was != Some(port) {
            said.push(format!("the reverse proxy is to send {container}'s visitors to its port {port}"));
            changes.push(setting(
                format!("the port of {full}"),
                was.map_or_else(|| "none".to_string(), |p| p.to_string()),
                port.to_string(),
                was.map_or_else(
                    || format!("`moi route edit {full} --off`"),
                    |p| format!("`moi route edit {full} --port {p}`"),
                ),
            ));
            book.ports.insert(container.clone(), port);
        }
    }
    let was_off = book.off.contains(&container);
    match change.on {
        Some(false) if !was_off => {
            book.on.retain(|c| *c != container);
            book.off.push(container.clone());
            said.push(format!(
                "{container} is to have no name at home: its route goes from the reverse proxy now (`moi route edit {name} --on` gives it back)"
            ));
            changes.push(setting(
                format!("the name {full} at home"),
                "on".to_string(),
                "off".to_string(),
                format!("`moi route edit {full} --on`"),
            ));
        }
        Some(true) if was_off || (!book.on.contains(&container) && one.why_not.is_some()) => {
            book.off.retain(|c| *c != container);
            // a container its author kept to itself, or another tool deploys: the user's word connects
            // it (a swarm task by its service, whose tasks are replaced at every update)
            let chosen = if one.task && !one.service.is_empty() { one.service.clone() } else { container.clone() };
            if !book.on.contains(&chosen) {
                book.on.push(chosen);
            }
            said.push(format!("{container} is to have its name at home again: its route is written now"));
            changes.push(setting(
                format!("the name {full} at home"),
                "off".to_string(),
                "on".to_string(),
                format!("`moi route edit {full} --off`"),
            ));
        }
        _ => {}
    }
    if changes.is_empty() {
        return Ok((container, vec![format!("{full} is already as you said: nothing to change")]));
    }
    for change in changes {
        crate::talk::changed(cx.host.as_ref(), change);
    }
    book.save(cx.db);
    Ok((container, said))
}

/// The user's word about a name's card in Homepage (ARCHITECTURE.md § Homepage cards): `show`
/// false, the card goes at the next look at the cards and none comes back; true, moi keeps one
/// again. `name` is the name, its first part or the container; DevRex is `dev.<ending>`, devbox's
/// editor `code.<ending>`.
pub fn card(cx: &Cx<'_>, name: &str, show: bool) -> Result<String, String> {
    let mut book = Book::load(cx.db);
    let first = |full: &str| full == name || full.split('.').next() == Some(name);
    let (subject, name) = match book.names.iter().filter(|e| !e.public).find(|e| first(&e.name) || e.container == name)
    {
        Some(entry) => (entry.container.clone(), entry.name.clone()),
        None => match crate::house::Gateway::BOTH.into_iter().find_map(|which| {
            let app = crate::devbox::app(which);
            let full = crate::house::kept(cx.db).gateway(which).cloned()?;
            (first(&full) || name.eq_ignore_ascii_case(app)).then(|| (app.to_string(), full))
        }) {
            Some(found) => found,
            None => {
                return Err(format!(
                    "no app has the name {name} at home, and nothing was changed: `moi route list` shows the names"
                ));
            }
        },
    };
    let shown_before = !book.no_card.contains(&subject);
    if shown_before == show {
        return Ok(format!(
            "{name} {} on Homepage already: nothing to change",
            if show { "is shown" } else { "is not shown" }
        ));
    }
    book.no_card.retain(|s| *s != subject);
    if !show {
        book.no_card.push(subject);
        book.no_card.sort();
    }
    book.save(cx.db);
    let word = |shown: bool| if shown { "a card in Homepage" } else { "no card in Homepage" };
    crate::talk::changed(
        cx.host.as_ref(),
        talk::Change::new(
            talk::Place::Server,
            format!("whether {name} is on Homepage"),
            "you changed it with `moi route edit`",
        )
        .before(word(shown_before))
        .after(word(show))
        .undo(format!("`moi route edit {name} --homepage {}`", if shown_before { "yes" } else { "no" })),
    );
    Ok(if show {
        format!(
            "{name} is to be shown on Homepage: moi makes its card now and keeps it (`moi route edit {name} --homepage no` takes it away)"
        )
    } else {
        format!(
            "{name} is not to be shown on Homepage: moi takes its card away now and makes none again (`moi route edit {name} --homepage yes` brings it back)"
        )
    })
}
