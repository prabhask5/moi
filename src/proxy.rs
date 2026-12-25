//! Routes in the reverse proxy that already runs on the server: which proxy there is, every name it
//! answers for and whose each is, and moi's own routes, made, changed and removed. Two proxies are
//! written to, each in its own way: Traefik through one file of moi's in the directory its file provider
//! watches ([`traefik`]), Nginx Proxy Manager through its API ([`npm`]).
//!
//! Spec: ARCHITECTURE.md § Proxy routes. A building block: no command uses it yet.

pub mod npm;
pub mod own;
pub mod traefik;

use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::docker::Docker;
use crate::host::Host;
use crate::net::Client;

/// What a proxy answers on a route's probe path while that version of the route is in force. No
/// application answers with it, and neither proxy does by itself.
pub const PROBE_STATUS: u16 = 418;

/// The precedence of a route of moi's that answers in place of somebody else's: above a rule's
/// length, which is what Traefik gives a router that names none, and below the parts of a route.
const OVER: u32 = 50_000;

/// The start of the line that records one of moi's routes, in Traefik's file and in an entry of Nginx
/// Proxy Manager: the mark by which moi knows its own.
const RECORD: &str = "# moi route ";

/// How long a proxy gets to take a change up (Traefik waits two seconds before it reloads).
const SETTLE: Duration = Duration::from_secs(12);

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The route cannot be written as asked.
    #[error("{0}")]
    Invalid(String),
    /// The name is answered by a route moi did not make.
    #[error("{host} is already answered by {by}")]
    Taken { host: String, by: String },
    /// Something of somebody else's is where moi's own thing would be.
    #[error("{0} is not moi's: it is left as it is")]
    NotOurs(String),
    /// The proxy lacks what moi needs to write to it.
    #[error("{0}")]
    Missing(String),
    /// The proxy could not send requests to the target.
    #[error("{0}")]
    Unreachable(String),
    /// The proxy refused the change; what was there before is back.
    #[error("the proxy refused the change, and the route is as it was: {0}")]
    Refused(String),
    /// Nginx Proxy Manager answered and did not accept the login.
    #[error("Nginx Proxy Manager refused the login: {0}")]
    Login(String),
    /// Nginx Proxy Manager did not answer, or not as itself.
    #[error("Nginx Proxy Manager does not answer at {0}")]
    NoAnswer(String),
    /// Nginx Proxy Manager answered a request with an error.
    #[error("Nginx Proxy Manager: {0}")]
    Api(String),
    #[error(transparent)]
    Docker(#[from] crate::docker::DockerError),
    #[error(transparent)]
    Io(#[from] std::io::Error),
}

pub type Result<T> = std::result::Result<T, Error>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Traefik,
    NginxProxyManager,
}

/// Whether moi can write routes into a proxy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Write {
    Ready,
    /// With a login for the API at this address.
    WithLogin {
        api: String,
    },
    /// Not as the proxy is set up, and why.
    No(String),
}

/// A proxy that runs on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub kind: Kind,
    pub container: String,
    pub write: Write,
}

/// A user of Nginx Proxy Manager.
#[derive(Clone)]
pub struct Login {
    pub email: String,
    pub password: String,
}

impl std::fmt::Debug for Login {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Login({})", self.email)
    }
}

/// Where a route's requests go.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum To {
    /// A container, by its name, on a network it shares with the proxy.
    Container { name: String, port: u16 },
    /// A port on the host itself.
    Host { port: u16 },
    /// Nowhere: every request is answered with a redirect to this address.
    Redirect(String),
}

/// What a route answers.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Scheme {
    /// Plain HTTP only: a name on the LAN.
    Http,
    /// HTTPS only. Plain HTTP is not redirected, it is not answered.
    Https,
    Both,
}

impl Scheme {
    fn plain(self) -> bool {
        self != Scheme::Https
    }

    fn tls(self) -> bool {
        self != Scheme::Http
    }
}

/// Which paths of a route are let through. A path stands for itself and everything below it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Paths {
    All,
    /// These are refused, in every spelling.
    Refuse(Vec<String>),
    /// Only these are let through.
    Only(Vec<String>),
}

/// One of moi's routes.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub host: String,
    pub to: To,
    pub scheme: Scheme,
    pub paths: Paths,
    /// moi's owner key for it: what the route is for, in the caller's words.
    pub key: String,
}

/// Whose a name is.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Owner {
    /// moi's, with its owner key.
    Moi(String),
    /// Another tool's, which deploys the app behind it ([`crate::deployers`]): who it is, in words.
    Tool(String),
    Other,
}

/// A host name the proxy answers for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Name {
    pub host: String,
    /// Where it goes, for a person to read.
    pub to: String,
    pub owner: Owner,
    /// The file, label or entry it comes from.
    pub source: String,
    /// The port it leads to, where the proxy's configuration says it.
    pub port: Option<u16>,
}

/// What a `put` or a `remove` did.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Applied {
    pub changed: bool,
    /// The proxy was asked for the name afterwards and answered with this version of the route; after
    /// a `remove`, it no longer answered with the route.
    pub in_force: bool,
    /// When it is not in force: what the proxy answered instead, or what is in the way.
    pub why_not: Option<String>,
}

/// What the proxy has for `host` now, as a change's before: read, never assumed.
pub fn before(proxy: &dyn Proxy, host: &str) -> String {
    match proxy.list() {
        Ok(names) => match names.iter().find(|name| name.host.eq_ignore_ascii_case(host)) {
            Some(name) => format!("a route for {host} to {}, not as moi writes it", name.to),
            None => format!("none: the proxy had no route for {host}"),
        },
        Err(e) => format!("not known: the proxy did not list its routes ({e})"),
    }
}

/// A reverse proxy moi writes routes into.
pub trait Proxy: std::fmt::Debug {
    /// Every name the proxy answers for, in name order.
    fn list(&self) -> Result<Vec<Name>>;

    /// Make or change moi's route for a name. Running it again changes nothing.
    fn put(&self, route: &Route) -> Result<Applied>;

    /// Take moi's route for a name away. Nothing changes when there was none.
    fn remove(&self, host: &str) -> Result<Applied>;

    /// [`Proxy::put`] for a name somebody else's route answers, after the user said that moi's shall
    /// answer instead. Where the proxy holds one entry per name, the other entry is deleted and what it
    /// was is written into `keep` first; where two routes can stand on one name, moi's is given the
    /// precedence and the other is left where it is, unanswered. Never called without that yes.
    fn put_over(&self, route: &Route, keep: &std::path::Path) -> Result<Applied>;

    /// Give the proxy moi's certificate for the names answered inside the house. Returns where the
    /// proxy holds it: the same place as before where the proxy replaces in place, a new one where it
    /// cannot (the caller then puts its routes again and removes the old place).
    fn certificate_put(&self, certificate: &crate::certificate::Certificate) -> Result<String>;

    /// Take moi's certificate away from `place`, as [`Proxy::certificate_put`] returned it. What is
    /// there and is not moi's is never removed.
    fn certificate_remove(&self, place: &str) -> Result<()>;
}

/// Where this machine reaches a proxy's HTTPS port: what a tunnel's connector on the host is sent to.
pub fn https_door(docker: &Docker, found: &Found) -> Option<(String, u16)> {
    published(&docker.container(&found.container).ok()?, 443)
}

/// The proxies that run here, and whether moi can write to each.
pub fn find(host: &Arc<dyn Host>, docker: &Docker) -> Vec<Found> {
    traefik::found(host, docker).into_iter().chain(npm::found(docker)).collect()
}

/// A proxy to write to. Nginx Proxy Manager needs a login.
pub fn open(host: &Arc<dyn Host>, docker: &Docker, kind: Kind, login: Option<&Login>) -> Result<Box<dyn Proxy>> {
    match (kind, login) {
        (Kind::Traefik, _) => Ok(Box::new(traefik::Traefik::open(host, docker)?)),
        (Kind::NginxProxyManager, Some(login)) => Ok(Box::new(npm::Npm::open(host, docker, login)?)),
        (Kind::NginxProxyManager, None) => Err(Error::Login("no login was given".into())),
    }
}

fn invalid<T>(message: String) -> Result<T> {
    Err(Error::Invalid(message))
}

/// A host name as a proxy matches it: lower case letters, digits and hyphens in labels joined by dots.
fn host_name(name: &str) -> bool {
    name.len() <= 253
        && name.split('.').all(|label| {
            !label.is_empty()
                && label.len() <= 63
                && label.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
                && !label.starts_with('-')
                && !label.ends_with('-')
        })
}

impl Route {
    /// Whether the route can be written at all: every part of it ends up inside a rule, a regular
    /// expression or a line of nginx configuration, so each is held to the characters that mean
    /// nothing there.
    pub fn check(&self) -> Result<()> {
        if !host_name(&self.host) {
            return invalid(format!(
                "{:?} is not a host name (lower case letters, digits, hyphens and dots)",
                self.host
            ));
        }
        if self.key.is_empty() || !self.key.bytes().all(|b| b.is_ascii_alphanumeric() || b":._/-".contains(&b)) {
            return invalid(format!("{:?} is not an owner key (letters, digits and : . _ / -)", self.key));
        }
        match &self.to {
            To::Container { name, port } => {
                let plain = name.bytes().all(|b| b.is_ascii_alphanumeric() || b"_.-".contains(&b));
                if name.is_empty() || !plain || !name.as_bytes()[0].is_ascii_alphanumeric() {
                    return invalid(format!("{name:?} is not a container name"));
                }
                if *port == 0 {
                    return invalid(format!("port 0 of {name} is not a port"));
                }
            }
            To::Host { port } => {
                if *port == 0 {
                    return invalid("port 0 of the server is not a port".into());
                }
            }
            To::Redirect(address) => {
                let rest = address.strip_prefix("https://").or_else(|| address.strip_prefix("http://"));
                let plain = address.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._~:/?#[]@!&()*+,=%".contains(&b));
                if !rest.is_some_and(|r| !r.is_empty() && !r.starts_with('/')) || !plain {
                    return invalid(format!(
                        "{address:?} is not an address to redirect to (http:// or https://, without spaces, quotes, $ or ;)"
                    ));
                }
            }
        }
        let (Paths::Refuse(paths) | Paths::Only(paths)) = &self.paths else { return Ok(()) };
        if paths.is_empty() {
            return invalid(format!("{}: an empty list of paths", self.host));
        }
        for path in paths {
            // the first page alone, which only a list of the paths let through can name
            if path == "/" && matches!(self.paths, Paths::Only(_)) {
                continue;
            }
            let plain = path.bytes().all(|b| b.is_ascii_alphanumeric() || b"/-._~".contains(&b));
            let body = path.strip_prefix('/').map(|p| p.strip_suffix('/').unwrap_or(p));
            let whole =
                body.is_some_and(|b| !b.is_empty() && b.split('/').all(|s| !s.is_empty() && s != "." && s != ".."));
            if !plain || !whole {
                return invalid(format!(
                    "{path:?} is not a path moi can refuse or let through: it starts with /, names at least one segment and holds letters, digits and - . _ ~ only"
                ));
            }
        }
        Ok(())
    }

    /// The paths as alternatives of a regular expression, without their leading and trailing slash
    /// (`pg|auth/v1|admin\.php`): both proxies match `^/+(…)(/|$)`. `/` itself is the empty
    /// alternative, which that expression matches for the first page and nothing below it.
    fn alternatives(&self) -> String {
        let (Paths::Refuse(paths) | Paths::Only(paths)) = &self.paths else { return String::new() };
        paths.iter().map(|p| p.trim_matches('/').replace('.', "\\.")).collect::<Vec<_>>().join("|")
    }
}

/// A route as moi records it next to what it wrote: the route, and the address of its target as the
/// proxy reaches it, found when the route was put.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Entry {
    route: Route,
    /// A container's name or an address of the host; empty for a redirect.
    at: String,
    /// The user let it answer in place of somebody else's route for the name ([`Proxy::put_over`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    over: bool,
}

impl Entry {
    fn line(&self) -> String {
        format!("{RECORD}{}", serde_json::to_string(self).unwrap_or_default())
    }

    /// The entry a line records, when the line is such a record.
    fn of(line: &str) -> Option<std::result::Result<Self, String>> {
        let json = line.strip_prefix(RECORD)?;
        Some(serde_json::from_str(json).map_err(|e| e.to_string()))
    }

    /// The path that answers [`PROBE_STATUS`] while exactly this version of the route is in force: its
    /// last part is a hash of the record, so the route as it was before a change does not answer on it.
    fn probe(&self) -> String {
        let digest = Sha256::digest(self.line().as_bytes());
        let mut path = String::from("/.well-known/moi-");
        for byte in &digest[..8] {
            let _ = write!(path, "{byte:02x}");
        }
        path
    }

    fn to(&self) -> String {
        match &self.route.to {
            To::Container { port, .. } | To::Host { port } => format!("http://{}:{port}", self.at),
            To::Redirect(address) => format!("redirect to {address}"),
        }
    }
}

/// The networks a container is on, by name, with the gateway of each.
fn networks(container: &Value) -> Vec<(&str, &str)> {
    let networks = container["NetworkSettings"]["Networks"].as_object();
    networks.into_iter().flatten().map(|(name, n)| (name.as_str(), n["Gateway"].as_str().unwrap_or_default())).collect()
}

/// The network on which a proxy's container reaches the server itself, and the server's address
/// there: the first bridge network it is on. The gateway of a bridge network is the host; that of an
/// overlay network is not. `None` for a proxy on no bridge network (one on the host's own network
/// reaches `127.0.0.1`).
pub fn host_network(docker: &Docker, proxy: &Value) -> Result<Option<(String, String)>> {
    let bridges: Vec<String> = docker
        .networks()?
        .iter()
        .filter(|n| n["Driver"] == "bridge")
        .filter_map(|n| n["Name"].as_str().map(str::to_string))
        .collect();
    Ok(networks(proxy)
        .into_iter()
        .find(|(network, gateway)| !gateway.is_empty() && bridges.iter().any(|b| b == network))
        .map(|(network, gateway)| (network.to_string(), gateway.to_string())))
}

fn on_host_network(container: &Value) -> bool {
    container["HostConfig"]["NetworkMode"] == "host"
}

/// The name or address by which the proxy's container reaches a target, or why it cannot. A container
/// is reached by its name on a network both are on; the host by `127.0.0.1` from a proxy on the host's
/// network, else by the gateway of a bridge network the proxy is on (the first by name).
fn reach(docker: &Docker, proxy: &Value, to: &To) -> Result<String> {
    let proxy_name = proxy["Name"].as_str().unwrap_or_default().trim_start_matches('/');
    match to {
        To::Redirect(_) => Ok(String::new()),
        To::Host { .. } if on_host_network(proxy) => Ok("127.0.0.1".into()),
        To::Host { .. } => {
            host_network(docker, proxy)?
                .map(|(_, gateway)| gateway)
                .ok_or_else(|| {
                    Error::Unreachable(format!(
                        "{proxy_name} is on no bridge network, so it has no address for this server: connect it to one (docker network connect bridge {proxy_name})"
                    ))
                })
        }
        To::Container { name, .. } => {
            let target = match docker.container(name) {
                Ok(target) => target,
                // a swarm service is reached by its name: a task of it says which networks it is on
                Err(e) if e.is_not_found() => task_of(docker, name)
                    .ok_or_else(|| Error::Unreachable(format!("there is no container {name}")))?,
                Err(e) => return Err(e.into()),
            };
            if on_host_network(proxy) {
                return Err(Error::Unreachable(format!(
                    "{proxy_name} runs on the server's own network, where the name {name} means nothing: publish the port of {name} on the server and route to the server"
                )));
            }
            let theirs = networks(&target);
            if networks(proxy).iter().any(|(network, _)| theirs.iter().any(|(other, _)| other == network)) {
                return Ok(name.clone());
            }
            let ours: Vec<&str> = networks(proxy).into_iter().map(|(network, _)| network).collect();
            Err(Error::Unreachable(match ours.first() {
                Some(first) => format!(
                    "{name} shares no network with {proxy_name} (which is on {}): connect it to one (docker network connect {first} {name})",
                    ours.join(", ")
                ),
                None => format!("{name} shares no network with {proxy_name}, which is on none: connect both to one network of Docker's"),
            }))
        }
    }
}

/// A running task of the swarm service `service`, as Docker describes the container.
fn task_of(docker: &Docker, service: &str) -> Option<Value> {
    docker
        .containers_inspect()
        .ok()?
        .into_iter()
        .find(|c| crate::docker::service_of(c) == service && c["State"]["Running"] == true)
}

/// Where on this machine a port of a container is reached: the port itself on the host's network, else
/// where it is published.
fn published(container: &Value, port: u16) -> Option<(String, u16)> {
    if on_host_network(container) {
        return Some(("127.0.0.1".into(), port));
    }
    let key = format!("{port}/tcp");
    let bindings = [&container["NetworkSettings"]["Ports"][&key], &container["HostConfig"]["PortBindings"][&key]];
    bindings.iter().find_map(|b| {
        let binding = b.as_array()?.first()?;
        let port = binding["HostPort"].as_str()?.parse().ok()?;
        let ip = match binding["HostIp"].as_str().unwrap_or_default() {
            "" | "0.0.0.0" | "::" => "127.0.0.1",
            ip => ip,
        };
        Some((ip.to_string(), port))
    })
}

/// Where to ask a proxy for a name: its plain and its TLS port as this machine reaches them.
#[derive(Debug, Clone, Default)]
struct Doors {
    plain: Option<(String, u16)>,
    tls: Option<(String, u16)>,
}

/// Ask the proxy for `path` of a name on every scheme the route answers, and say whether each answer
/// was `wanted`; the reason is what was answered instead.
fn probed(
    host: &Arc<dyn Host>,
    doors: &Doors,
    route: &Route,
    path: &str,
    wanted: impl Fn(u16) -> bool,
) -> std::result::Result<(), String> {
    let client = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(5)).unverified();
    let name = &route.host;
    for (on, door, scheme) in [(route.scheme.plain(), &doors.plain, "http"), (route.scheme.tls(), &doors.tls, "https")]
    {
        if !on {
            continue;
        }
        let Some((ip, port)) = door else {
            return Err(format!(
                "the proxy's port for {scheme} is not reachable from this server, so it could not be asked"
            ));
        };
        let url = format!("{scheme}://{ip}:{port}{path}");
        match client.send_as("GET", &url, Some(name), &[], None) {
            Ok(response) if wanted(response.status) => {}
            Ok(response) => {
                return Err(format!(
                    "asked for {scheme}://{name} at {ip}:{port}, the proxy answered HTTP {}",
                    response.status
                ));
            }
            Err(e) => return Err(format!("asked for {scheme}://{name} at {ip}:{port}: {e}")),
        }
    }
    Ok(())
}

/// Ask until the proxy has taken a change up, or [`SETTLE`] has passed. A plan changed nothing the proxy
/// could take up: there the change counts as taken.
fn settled(host: &Arc<dyn Host>, ask: impl Fn() -> std::result::Result<(), String>) -> std::result::Result<(), String> {
    if host.planning() {
        return Ok(());
    }
    let start = host.monotonic();
    loop {
        match ask() {
            Ok(()) => return Ok(()),
            Err(why) if host.monotonic().saturating_sub(start) >= SETTLE => return Err(why),
            Err(_) => host.sleep(Duration::from_millis(500)),
        }
    }
}
