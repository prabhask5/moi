//! AdGuard Home: finding one that runs, the compose file and first-time setup of moi's own, signing
//! in, rewrites, asking its DNS server, DHCP. Spec: ARCHITECTURE.md § AdGuard Home.
//!
//! A building block: no command, configuration key or daemon job lives here. Whoever calls it keeps
//! the list of moi's rewrites, writes the compose file, starts the container and asks the user.
//! Nothing here restarts a running AdGuard Home or touches its configuration file, and no login is
//! ever tried twice.

mod dns;

/// A query to a DNS server ([`query_at`]) and its answer, not a question to the user.
pub use dns::{Answer, query_at};

use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use serde_json::{Value, json};
use thiserror::Error;

use crate::docker::{Docker, DockerError};
use crate::host::Host;
use crate::net;

/// The image moi installs, and the release it pins.
pub const IMAGE: &str = "adguard/adguardhome";
pub const VERSION: &str = "v1.0.2";
/// The oldest release moi talks to: the oldest one the integration tests run against.
pub const OLDEST: &str = "v0.107.43";
/// Where the web page of moi's own listens, from the first second on.
pub const WEB_PORT: u16 = 8085;
/// The container of moi's own.
pub const CONTAINER: &str = "moi-adguard";
/// The label that says a container is moi's own.
pub const MARK: &str = "moi.adguard";

const CONFIG_FILE: &str = "/opt/adguardhome/conf/AdGuardHome.yaml";
const FILTER_NAME: &str = "AdGuard DNS filter";
const FILTER_URL: &str = "https://adguardteam.github.io/HostlistsRegistry/assets/filter_1.txt";
const DAY_MS: u64 = 24 * 60 * 60 * 1000;

#[derive(Debug, Error)]
pub enum Error {
    #[error("AdGuard Home at {url} does not answer: {reason}")]
    NotAnswering { url: String, reason: String },
    #[error("AdGuard Home at {url} is not set up yet: it still shows its first-time setup page")]
    NotSetUp { url: String },
    #[error("AdGuard Home at {url} is set up already")]
    AlreadySetUp { url: String },
    #[error("AdGuard Home at {url} wants a login")]
    NeedsLogin { url: String },
    #[error(
        "AdGuard Home refused the login of {username}; it was tried once and is not tried again, because too many wrong logins lock this address out"
    )]
    WrongLogin { username: String },
    #[error("AdGuard Home has locked this address out after too many wrong logins{}; nothing was tried", wait(*.seconds))]
    LockedOut { seconds: Option<u64> },
    #[error("AdGuard Home no longer accepts the session; sign in again")]
    SignedOut,
    #[error("AdGuard Home {version} is too old for moi, which needs {OLDEST} or newer: update AdGuard Home")]
    TooOld { version: String },
    #[error("the container {container} is not one moi made, so moi does not set it up")]
    NotMine { container: String },
    #[error("port {port} is taken{}: AdGuard Home said \"{said}\"", by(.holders))]
    PortTaken { port: u16, said: String, holders: Vec<Holder> },
    #[error("AdGuard Home did not {what}: it answered {status}{}", saying(.said))]
    Refused { what: &'static str, status: u16, said: String },
    #[error("the DNS server at {server} does not answer: {reason}")]
    DnsNotAnswering { server: String, reason: String },
    #[error(
        "DHCP only works when AdGuard Home runs on this server's own network (Docker's network mode `host`); the container {container} has its own network"
    )]
    DhcpNeedsHostNetwork { container: String },
    #[error(
        "another DHCP server answers on {interface}: two of them break a network slowly and at random, so DHCP was not switched on. Switch the other one off (it is usually the router's) first"
    )]
    OtherDhcpServer { interface: String },
    #[error(
        "whether another DHCP server answers on {interface} could not be found out ({reason}), so DHCP was not switched on"
    )]
    OtherDhcpUnknown { interface: String, reason: String },
    #[error(transparent)]
    Docker(#[from] DockerError),
}

fn wait(seconds: Option<u64>) -> String {
    seconds.map(|s| format!(" (for another {} minutes)", s.div_ceil(60))).unwrap_or_default()
}

fn by(holders: &[Holder]) -> String {
    let names: Vec<String> = holders.iter().map(ToString::to_string).collect();
    if names.is_empty() { String::new() } else { format!(" by {}", names.join(", ")) }
}

fn saying(said: &str) -> String {
    if said.is_empty() { String::new() } else { format!(" \"{said}\"") }
}

pub type Result<T> = std::result::Result<T, Error>;

/// How a web page that may be AdGuard Home's answered a question asked without a login.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum State {
    /// It answers anybody: no login is set.
    Open,
    NeedsLogin,
    /// It shows its first-time setup page.
    NotSetUp,
    /// It does not answer, or where it listens could not be read; the reason.
    NotAnswering(String),
}

/// An AdGuard Home that runs on this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub container: String,
    /// What its image says it is (its label, else its tag); the web page's own word after a sign-in.
    pub version: Option<String>,
    /// It carries moi's label: moi made it.
    pub mine: bool,
    /// It runs on the host's network; else behind published ports or on a network of Docker's.
    pub host_network: bool,
    /// Its web page as this machine reaches it.
    pub web: Option<String>,
    /// Its DNS server as this machine reaches it, where Docker says so (a published port, the
    /// container's address). On the host's network AdGuard Home itself says where it listens.
    pub dns: Option<(String, u16)>,
    pub state: State,
}

/// Something that listens on a port.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// `tcp` or `udp`.
    pub protocol: String,
    /// The address it listens on, as `ss` prints it (`127.0.0.53%lo`, `0.0.0.0`, `*`).
    pub address: String,
    /// The program, where the kernel tells (it tells root).
    pub process: Option<String>,
}

impl fmt::Display for Holder {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let process = self.process.as_deref().unwrap_or("a program moi may not see");
        write!(f, "{process} ({} {})", self.protocol, self.address)
    }
}

/// A username and its password.
#[derive(Clone, PartialEq, Eq)]
pub struct Login {
    pub username: String,
    pub password: String,
}

impl fmt::Debug for Login {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Login({}, ***)", self.username)
    }
}

/// A rewrite as AdGuard Home lists it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rewrite {
    /// A name, or `*.` and a name.
    pub name: String,
    /// An address; somebody else's may also be another name or a record type.
    pub answer: String,
    /// Not switched off (releases that cannot switch one off list every rewrite as on).
    pub on: bool,
}

/// What became of a rewrite moi wanted to add.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Added {
    Added,
    /// The same name already goes to the same address.
    Already,
    /// The same name goes to the same address, and somebody switched that off. Nothing was changed.
    SwitchedOff,
    /// The same name already goes somewhere else: where. Nothing was changed.
    Elsewhere(Vec<String>),
}

/// DHCP as AdGuard Home has it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dhcp {
    pub on: bool,
    pub interface: Option<String>,
    /// The first and the last address it hands out.
    pub range: Option<(Ipv4Addr, Ipv4Addr)>,
}

/// What DHCP is switched on with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DhcpRange {
    pub interface: String,
    pub gateway: Ipv4Addr,
    pub subnet_mask: Ipv4Addr,
    pub first: Ipv4Addr,
    pub last: Ipv4Addr,
    pub lease: Duration,
}

/// Whether another DHCP server answers on the network.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum OtherDhcp {
    None,
    Answers,
    /// The question could not be answered; why.
    Unknown(String),
}

/// What the first-time setup of moi's own is given.
#[derive(Debug, Clone)]
pub struct Setup {
    pub login: Login,
    /// The address its DNS server listens on; `0.0.0.0` for every address of the machine.
    pub dns_address: IpAddr,
}

// ---------------------------------------------------------------------------------------- finding

/// `adguard/adguardhome:v1.0.2` → (`adguardhome`, `v1.0.2`).
fn image_name(image: &str) -> (&str, Option<&str>) {
    let image = image.split('@').next().unwrap_or(image);
    let last = image.rsplit('/').next().unwrap_or(image);
    match last.split_once(':') {
        Some((name, tag)) => (name, Some(tag)),
        None => (last, None),
    }
}

/// `v0.107.43`, `v1.1.0-b.2` → its three numbers. A build without them (`edge`) has none.
fn numbers(version: &str) -> Option<(u32, u32, u32)> {
    let mut parts = version.trim_start_matches('v').splitn(3, '.');
    let major = parts.next()?.parse().ok()?;
    let minor = parts.next()?.parse().ok()?;
    let patch: String = parts.next()?.chars().take_while(char::is_ascii_digit).collect();
    Some((major, minor, patch.parse().ok()?))
}

/// A release moi knows to be older than what it talks to. One it cannot read is not held to be old.
fn too_old(version: &str) -> bool {
    matches!((numbers(version), numbers(OLDEST)), (Some(has), Some(needs)) if has < needs)
}

/// The value of a command line option, written `--name value` or `--name=value`.
fn option<'a>(args: &'a [String], names: &[&str]) -> Option<&'a str> {
    args.iter().enumerate().find_map(|(i, arg)| {
        names.iter().find_map(|name| {
            if arg == name {
                args.get(i + 1).map(String::as_str)
            } else {
                arg.strip_prefix(name).and_then(|rest| rest.strip_prefix('='))
            }
        })
    })
}

/// `0.0.0.0:8085`, `[::]:80` → the address and the port.
fn split_address(address: &str) -> Option<(String, u16)> {
    let (host, port) = address.rsplit_once(':')?;
    Some((host.trim_matches(['[', ']']).to_string(), port.parse().ok()?))
}

/// An address this machine can connect to: one that means "every address" is this machine itself.
fn reachable(address: &str) -> String {
    match address {
        "" | "0.0.0.0" | "::" | "*" => "127.0.0.1".to_string(),
        other => other.to_string(),
    }
}

fn url(address: &str, port: u16) -> String {
    if address.contains(':') { format!("http://[{address}]:{port}") } else { format!("http://{address}:{port}") }
}

/// Where a path inside the container is on the host, if a mount holds it.
fn on_host(container: &Value, inside: &str) -> Option<PathBuf> {
    let mounts = container["Mounts"].as_array()?;
    let mut best: Option<(&str, &str)> = None;
    for mount in mounts {
        let (Some(destination), Some(source)) = (mount["Destination"].as_str(), mount["Source"].as_str()) else {
            continue;
        };
        let holds = inside.strip_prefix(destination).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'));
        if holds && best.is_none_or(|(longest, _)| destination.len() > longest.len()) {
            best = Some((destination, source));
        }
    }
    let (destination, source) = best?;
    Some(Path::new(source).join(inside[destination.len()..].trim_start_matches('/')))
}

/// Where the web page listens inside the container: what its command line says, else its
/// configuration file, else (no file yet) the first-time setup's port.
fn web_inside(host: &dyn Host, container: &Value) -> std::result::Result<(String, u16), String> {
    let args: Vec<String> =
        container["Args"].as_array().into_iter().flatten().filter_map(|a| a.as_str().map(str::to_string)).collect();
    if let Some(address) = option(&args, &["--web-addr"]).and_then(split_address) {
        return Ok(address);
    }
    let (address, port) = (option(&args, &["-h", "--host"]), option(&args, &["-p", "--port"]));
    if let Some(port) = port.and_then(|p| p.parse().ok()) {
        return Ok((address.unwrap_or_default().to_string(), port));
    }
    let inside = option(&args, &["-c", "--config"]).unwrap_or(CONFIG_FILE);
    let Some(file) = on_host(container, inside) else {
        return Err(format!("its configuration file {inside} is in no directory of this server"));
    };
    match host.read_to_string(&file) {
        Ok(text) => {
            let doc = crate::yaml::parse(&text);
            let new = doc["http"]["address"].as_str().and_then(split_address);
            // moi's reader gives a number as it is written
            let old = &doc["bind_port"];
            let old = old.as_u64().map(|p| p.to_string()).or_else(|| old.as_str().map(str::to_string));
            let old = old.and_then(|p| p.parse::<u16>().ok());
            new.or_else(|| Some((doc["bind_host"].as_str().unwrap_or_default().to_string(), old?)))
                .ok_or_else(|| format!("{} does not say where the web page listens", file.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok((address.unwrap_or_default().to_string(), 3000)),
        Err(e) => Err(format!("{} cannot be read: {e}", file.display())),
    }
}

/// Where Docker publishes a TCP port of the container on this machine.
fn published(container: &Value, port: u16) -> Option<(String, u16)> {
    let binding = &container["NetworkSettings"]["Ports"][format!("{port}/tcp")][0];
    let host_port = binding["HostPort"].as_str()?.parse().ok()?;
    Some((reachable(binding["HostIp"].as_str().unwrap_or_default()), host_port))
}

/// What an AdGuard Home of the user's lacks for moi to use it where it is
/// (ARCHITECTURE.md § An app that was there): DNS on a port of this server the house can reach (the host's network, or
/// port 53 published on more than the server itself), and a version moi can talk to, where its
/// image or its page says which it is.
pub fn misfits(docker: &Docker, found: &Found) -> Vec<crate::fit::Misfit> {
    let mut misfits = Vec::new();
    let for_the_house = found.host_network
        || docker.container(&found.container).is_ok_and(|container| {
            let binding = &container["NetworkSettings"]["Ports"]["53/udp"][0];
            let binding = if binding.is_null() { &container["NetworkSettings"]["Ports"]["53/tcp"][0] } else { binding };
            binding["HostPort"].as_str().is_some_and(|port| port == "53")
                && !binding["HostIp"].as_str().unwrap_or_default().starts_with("127.")
        });
    if !for_the_house {
        misfits.push(crate::fit::Misfit::new(
            "does not answer DNS on port 53 of this server (it publishes no such port, or on the server itself only)",
            "no device at home can ask it, and the names moi gives your apps lead nowhere",
        ));
    }
    if let Some(version) = found.version.as_deref().filter(|version| too_old(version)) {
        misfits.push(crate::fit::Misfit::new(
            format!("is {version}, older than {OLDEST}"),
            "moi cannot sign in to it or keep your apps' names in it",
        ));
    }
    misfits
}

/// The container's own address on a network of Docker's.
fn own_address(container: &Value) -> Option<String> {
    let networks = container["NetworkSettings"]["Networks"].as_object()?;
    networks.values().find_map(|n| n["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(str::to_string))
}

/// Ask a web page, without a login, what it is. No wrong login can come of this.
fn look(http: &net::Client, web: &str) -> (State, Option<String>) {
    match http.send("GET", &format!("{web}/control/status"), &[], None) {
        Err(e) => (State::NotAnswering(e.to_string()), None),
        Ok(response) => match response.status {
            200 => {
                let status: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
                match status["version"].as_str() {
                    Some(version) => (State::Open, Some(version.to_string())),
                    None => (State::NotAnswering("what answers there is not AdGuard Home".to_string()), None),
                }
            }
            401 | 403 => (State::NeedsLogin, None),
            302 if response.header("location").is_some_and(|l| l.contains("install.html")) => (State::NotSetUp, None),
            other => (State::NotAnswering(format!("{web} answered {other}")), None),
        },
    }
}

/// Every running AdGuard Home on this machine: a container of AdGuard's image, or one with moi's
/// label. Each is asked one question without a login, to see how it stands.
///
/// # Errors
/// Docker did not answer.
pub fn find(host: &Arc<dyn Host>, docker: &Docker) -> Result<Vec<Found>> {
    let http = net::Client::new(host.clone()).with_timeout(Duration::from_secs(3));
    let mut found = Vec::new();
    for listed in docker.containers(false)? {
        let (name, tag) = image_name(listed["Image"].as_str().unwrap_or_default());
        let mine = listed["Labels"].get(MARK).is_some();
        if name != "adguardhome" && !mine {
            continue;
        }
        let Some(id) = listed["Id"].as_str() else { continue };
        let container = docker.container(id)?;
        let host_network = container["HostConfig"]["NetworkMode"] == "host";
        let inside = web_inside(host.as_ref(), &container);
        let (web, dns) = if host_network {
            (inside.clone().map(|(address, port)| url(&reachable(&address), port)), None)
        } else {
            let own = own_address(&container);
            let web = inside.clone().and_then(|(_, port)| {
                published(&container, port)
                    .or_else(|| Some((own.clone()?, port)))
                    .map(|(address, port)| url(&address, port))
                    .ok_or_else(|| "it publishes no port and has no address".to_string())
            });
            (web, published(&container, 53).or_else(|| Some((own?, 53))))
        };
        let (state, said) = match &web {
            Ok(web) => look(&http, web),
            Err(why) => (State::NotAnswering(why.clone()), None),
        };
        let label = container["Config"]["Labels"]["org.opencontainers.image.version"].as_str();
        found.push(Found {
            container: container["Name"].as_str().unwrap_or(id).trim_start_matches('/').to_string(),
            version: said.or_else(|| label.or(tag).map(str::to_string)),
            mine,
            host_network,
            web: web.ok(),
            dns,
            state,
        });
    }
    found.sort_by(|a, b| a.container.cmp(&b.container));
    Ok(found)
}

/// Who listens on a port of this machine (`ss`; without it, nobody is named). Port 53 often belongs
/// to `systemd-resolved`: whoever installs a DNS server says so, and frees it only after asking.
pub fn port_holders(host: &dyn Host, port: u16) -> Vec<Holder> {
    let mut holders: Vec<Holder> = crate::sockets::listening(host)
        .into_iter()
        .filter(|s| s.port == port)
        .map(|s| Holder { protocol: s.protocol, address: s.address, process: s.process })
        .collect();
    holders.dedup();
    holders
}

// ---------------------------------------------------------------------------------------- moi's own

/// The compose file of moi's own AdGuard Home, to be written into a directory of its own (its
/// `conf/` and `work/` come to lie next to it) and started by the caller.
///
/// On the host's network, because DHCP works nowhere else and clients show with their own
/// addresses. The web page is on [`WEB_PORT`] from the first second: the port the first-time setup
/// would use by itself, 3000, is some other program's on many servers.
pub fn compose() -> String {
    format!(
        r#"# AdGuard Home, made by moi. The release is pinned: moi moves it on, nothing else does.
name: {CONTAINER}
services:
  adguardhome:
    image: {IMAGE}:{VERSION}
    container_name: {CONTAINER}
    restart: unless-stopped
    network_mode: host
    command: ["--no-check-update", "-c", "{CONFIG_FILE}", "-w", "/opt/adguardhome/work", "--web-addr", "0.0.0.0:{WEB_PORT}"]
    volumes:
      - ./work:/opt/adguardhome/work
      - ./conf:/opt/adguardhome/conf
    labels:
      {MARK}: "true"
"#
    )
}

/// Whether `dir` holds moi's own AdGuard Home: its `compose.yaml` carries [`MARK`].
pub fn made_in(host: &dyn Host, dir: &Path) -> bool {
    host.read_to_string(&dir.join("compose.yaml")).is_ok_and(|compose| compose.contains(&format!("{MARK}: \"true\"")))
}

/// moi's own AdGuard Home in `dir` (its `compose.yaml` carries [`MARK`]) made to listen for DNS on
/// `address`, where its configuration names addresses that are not it: a rebuild on other hardware
/// brings the old server's address back with the file, and AdGuard Home does not start on an address
/// the machine does not have. Loopback and "every address" entries stay; the file is changed in
/// place, before the stack starts. Returns the addresses it named before; empty when nothing was to
/// change, also for a directory that is not moi's own (ARCHITECTURE.md § The house).
///
/// # Errors
/// The configuration could not be read or written.
pub fn listen_here(host: &dyn Host, dir: &Path, address: IpAddr, dry: bool) -> std::io::Result<Vec<String>> {
    if !made_in(host, dir) {
        return Ok(Vec::new());
    }
    let file = dir.join("conf/AdGuardHome.yaml");
    let text = match host.read_to_string(&file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(e),
    };
    let kept = |entry: &str| entry.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback() || ip.is_unspecified());
    let mut out = Vec::new();
    let mut old = Vec::new();
    let (mut in_dns, mut in_hosts, mut placed) = (false, false, false);
    for line in text.split_inclusive('\n') {
        let bare = line.trim_end();
        if !bare.starts_with(' ') && !bare.is_empty() {
            in_dns = bare == "dns:";
            in_hosts = false;
        } else if in_dns && bare.trim_start().starts_with("bind_hosts:") {
            in_hosts = true;
        } else if in_hosts && bare.trim_start().starts_with("- ") {
            let entry = bare.trim_start().trim_start_matches("- ").trim().trim_matches('"');
            if !kept(entry) && entry.parse::<IpAddr>().ok() != Some(address) {
                old.push(entry.to_string());
                if !placed {
                    placed = true;
                    let indent = &bare[..bare.len() - bare.trim_start().len()];
                    out.push(format!("{indent}- {address}\n"));
                }
                continue;
            }
            placed |= entry.parse::<IpAddr>().ok() == Some(address);
        } else if in_hosts {
            in_hosts = false;
        }
        out.push(line.to_string());
    }
    if !old.is_empty() && !dry {
        host.overwrite(&file, out.concat().as_bytes())?;
    }
    Ok(old)
}

/// Set moi's own AdGuard Home up for the first time: the login, where it listens, then moi's
/// defaults. The login is used once, here.
///
/// # Errors
/// [`Error::NotMine`] for a container moi did not make, [`Error::AlreadySetUp`] when there is nothing
/// to set up, [`Error::PortTaken`] when AdGuard Home cannot have port 53 (with who holds it: nothing
/// is freed here), and what [`Client::sign_in`] fails with.
pub fn setup(host: &Arc<dyn Host>, found: &Found, setup: &Setup) -> Result<Client> {
    if !found.mine {
        return Err(Error::NotMine { container: found.container.clone() });
    }
    let web = web_of(found)?;
    let http = net::Client::new(host.clone()).with_timeout(Duration::from_secs(30));
    match look(&http, &web).0 {
        State::NotSetUp => {}
        State::NotAnswering(reason) => return Err(Error::NotAnswering { url: web, reason }),
        State::Open | State::NeedsLogin => return Err(Error::AlreadySetUp { url: web }),
    }
    let post = |what: &'static str, path: &str, body: &Value| -> Result<net::Response> {
        let headers = [("Content-Type".to_string(), "application/json".to_string())];
        let response = http
            .send("POST", &format!("{web}{path}"), &headers, Some(body.to_string().as_bytes()))
            .map_err(|e| Error::NotAnswering { url: web.clone(), reason: e.to_string() })?;
        if response.is_success() { Ok(response) } else { Err(refused(what, &response)) }
    };
    let listen = json!({
        "web": { "ip": "0.0.0.0", "port": WEB_PORT, "autofix": false },
        "dns": { "ip": setup.dns_address.to_string(), "port": 53, "autofix": false },
        "set_static_ip": false,
    });
    // AdGuard Home tries the ports itself; its "autofix" would switch off the system's resolver, which
    // is not its decision nor this module's
    let checked = post("check its ports", "/control/install/check_config", &listen)?;
    let checked: Value = serde_json::from_slice(&checked.body).unwrap_or(Value::Null);
    for (part, port) in [("dns", 53), ("web", WEB_PORT)] {
        let said = checked[part]["status"].as_str().unwrap_or_default();
        if !said.is_empty() {
            let holders = port_holders(host.as_ref(), port);
            return Err(Error::PortTaken { port, said: said.to_string(), holders });
        }
    }
    let configure = json!({
        "web": listen["web"], "dns": listen["dns"],
        "username": setup.login.username, "password": setup.login.password,
    });
    post("take its first-time setup", "/control/install/configure", &configure)?;
    // it starts its web page again with the login; until that answers, nobody is signed in
    for _ in 0..30 {
        if matches!(look(&http, &web).0, State::NeedsLogin) {
            break;
        }
        host.sleep(Duration::from_secs(1));
    }
    let client = Client::sign_in(host, found, Some(&setup.login))?;
    client.defaults()?;
    Ok(client)
}

fn web_of(found: &Found) -> Result<String> {
    found.web.clone().ok_or_else(|| Error::NotAnswering {
        url: format!("container {}", found.container),
        reason: match &found.state {
            State::NotAnswering(reason) => reason.clone(),
            _ => "where its web page listens is not known".to_string(),
        },
    })
}

fn refused(what: &'static str, response: &net::Response) -> Error {
    let said: String = response.text().trim().chars().take(200).collect();
    Error::Refused { what, status: response.status, said }
}

// ---------------------------------------------------------------------------------------- signed in

/// A signed-in session with one AdGuard Home. Dropping it signs out.
pub struct Client {
    host: Arc<dyn Host>,
    http: net::Client,
    web: String,
    container: String,
    host_network: bool,
    /// The session cookie; none where no login is set.
    session: Option<String>,
    /// The session was refused once: nothing is asked after that.
    ended: AtomicBool,
    version: String,
    dns: (String, u16),
}

impl fmt::Debug for Client {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "adguard::Client({} {})", self.web, self.version)
    }
}

impl Drop for Client {
    fn drop(&mut self) {
        if self.session.is_some() && !self.ended.load(Ordering::Relaxed) {
            // a session left behind would stay in AdGuard Home's list for its whole lifetime
            let _ = self.http.clone().with_timeout(Duration::from_secs(3)).send(
                "GET",
                &format!("{}/control/logout", self.web),
                &self.cookie(),
                None,
            );
        }
    }
}

/// What AdGuard Home counted.
#[derive(Debug, Clone, PartialEq, serde::Serialize)]
pub struct Stats {
    pub questions: u64,
    pub blocked: u64,
    /// How long an answer took, in milliseconds.
    pub answers_ms: Option<f64>,
    /// How many devices asked.
    pub devices: usize,
    /// What it blocked most, with how often.
    pub most: Vec<(String, u64)>,
    /// The share it blocked in each hour, the latest last.
    pub hours: Vec<f64>,
}

impl Client {
    /// Sign in to an AdGuard Home that [`find`] found. The login is sent once, whatever happens;
    /// where none is set, none is sent.
    ///
    /// # Errors
    /// [`Error::NotAnswering`], [`Error::NotSetUp`], [`Error::NeedsLogin`] (no login was given),
    /// [`Error::WrongLogin`], [`Error::LockedOut`] (too many wrong logins before this one; AdGuard
    /// Home says for how long), [`Error::TooOld`].
    pub fn sign_in(host: &Arc<dyn Host>, found: &Found, login: Option<&Login>) -> Result<Self> {
        let web = web_of(found)?;
        let http = net::Client::new(host.clone()).with_timeout(Duration::from_secs(30));
        let not_answering = |e: std::io::Error| Error::NotAnswering { url: web.clone(), reason: e.to_string() };
        let session = match look(&http, &web).0 {
            State::NotAnswering(reason) => return Err(Error::NotAnswering { url: web, reason }),
            State::NotSetUp => return Err(Error::NotSetUp { url: web }),
            State::Open => None,
            State::NeedsLogin => {
                let Some(login) = login else { return Err(Error::NeedsLogin { url: web }) };
                let body = json!({ "name": login.username, "password": login.password }).to_string();
                let headers = [("Content-Type".to_string(), "application/json".to_string())];
                let response = http
                    .send("POST", &format!("{web}/control/login"), &headers, Some(body.as_bytes()))
                    .map_err(not_answering)?;
                match response.status {
                    200 => {
                        let cookie = response.headers.iter().find_map(|(name, value)| {
                            (name == "set-cookie" && value.starts_with("agh_session="))
                                .then(|| value.split(';').next())?
                        });
                        let Some(cookie) = cookie else {
                            return Err(Error::Refused { what: "open a session", status: 200, said: String::new() });
                        };
                        Some(cookie.to_string())
                    }
                    429 => {
                        let seconds = response.header("retry-after").and_then(|s| s.trim().parse().ok());
                        return Err(Error::LockedOut { seconds });
                    }
                    // 403; 400 on v0.107.43
                    400 | 401 | 403 => return Err(Error::WrongLogin { username: login.username.clone() }),
                    _ => return Err(refused("take the login", &response)),
                }
            }
        };
        let mut client = Self {
            host: host.clone(),
            http,
            web,
            container: found.container.clone(),
            host_network: found.host_network,
            session,
            ended: AtomicBool::new(false),
            version: String::new(),
            dns: (String::new(), 53),
        };
        let status = client.get("say how it is", "/control/status")?;
        client.version = status["version"].as_str().unwrap_or_default().to_string();
        if too_old(&client.version) {
            return Err(Error::TooOld { version: client.version.clone() });
        }
        // on the host's network its own word is right; behind Docker's, Docker's is
        client.dns = found.dns.clone().unwrap_or_else(|| {
            let port = status["dns_port"].as_u64().and_then(|p| u16::try_from(p).ok()).unwrap_or(53);
            let listens: Vec<&str> =
                status["dns_addresses"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            let address = if listens.contains(&"127.0.0.1") {
                "127.0.0.1"
            } else {
                listens.first().copied().unwrap_or("127.0.0.1")
            };
            (address.to_string(), port)
        });
        Ok(client)
    }

    /// The release, as AdGuard Home itself says.
    pub fn version(&self) -> &str {
        &self.version
    }

    fn cookie(&self) -> Vec<(String, String)> {
        self.session.iter().map(|session| ("Cookie".to_string(), session.clone())).collect()
    }

    fn call(&self, what: &'static str, method: &str, path: &str, body: Option<&Value>) -> Result<net::Response> {
        if self.ended.load(Ordering::Relaxed) {
            return Err(Error::SignedOut);
        }
        let mut headers = self.cookie();
        let body = body.map(|body| {
            headers.push(("Content-Type".to_string(), "application/json".to_string()));
            body.to_string()
        });
        let response = self
            .http
            .send(method, &format!("{}{path}", self.web), &headers, body.as_deref().map(str::as_bytes))
            .map_err(|e| Error::NotAnswering { url: self.web.clone(), reason: e.to_string() })?;
        match response.status {
            401 | 403 => {
                self.ended.store(true, Ordering::Relaxed);
                Err(Error::SignedOut)
            }
            _ if response.is_success() => Ok(response),
            _ => Err(refused(what, &response)),
        }
    }

    fn get(&self, what: &'static str, path: &str) -> Result<Value> {
        let response = self.call(what, "GET", path, None)?;
        serde_json::from_slice(&response.body).map_err(|_| refused(what, &response))
    }

    fn send(&self, what: &'static str, method: &str, path: &str, body: &Value) -> Result<()> {
        self.call(what, method, path, Some(body)).map(|_| ())
    }

    /// moi's defaults for a new one. Never called on one that already ran: that keeps every setting.
    fn defaults(&self) -> Result<()> {
        let dns = json!({
            "upstream_dns": ["https://dns.quad9.net/dns-query", "1.1.1.1"],
            "upstream_mode": "load_balance",
            "bootstrap_dns": ["9.9.9.9", "149.112.112.112"],
            "dnssec_enabled": true,
            "cache_optimistic": true,
            "ratelimit": 0,
        });
        self.send("take its DNS settings", "POST", "/control/dns_config", &dns)?;
        let lists = self.get("list its filters", "/control/filtering/status")?;
        let filter = lists["filters"].as_array().into_iter().flatten().find(|f| f["url"] == FILTER_URL);
        match filter {
            Some(filter) if filter["enabled"] == true => {}
            Some(_) => {
                let on = json!({
                    "url": FILTER_URL, "whitelist": false,
                    "data": { "name": FILTER_NAME, "url": FILTER_URL, "enabled": true },
                });
                self.send("switch its filter on", "POST", "/control/filtering/set_url", &on)?;
            }
            None => {
                let new = json!({ "name": FILTER_NAME, "url": FILTER_URL, "whitelist": false });
                self.send("add its filter", "POST", "/control/filtering/add_url", &new)?;
            }
        }
        let daily = json!({ "enabled": true, "interval": 24 });
        self.send("update its filters daily", "POST", "/control/filtering/config", &daily)?;
        let statistics = json!({ "enabled": true, "interval": DAY_MS, "ignored": [] });
        self.send("keep statistics for a day", "PUT", "/control/stats/config/update", &statistics)?;
        let log = json!({ "enabled": true, "anonymize_client_ip": false, "interval": 90 * DAY_MS, "ignored": [] });
        self.send("keep the query log for 90 days", "PUT", "/control/querylog/config/update", &log)
    }

    // ------------------------------------------------------------------------------------ rewrites

    /// Every rewrite, moi's and other people's.
    ///
    /// # Errors
    /// AdGuard Home did not answer, or no longer accepts the session.
    pub fn rewrites(&self) -> Result<Vec<Rewrite>> {
        let list = self.get("list its rewrites", "/control/rewrite/list")?;
        let rewrite = |entry: &Value| {
            Some(Rewrite {
                name: entry["domain"].as_str()?.to_string(),
                answer: entry["answer"].as_str()?.to_string(),
                on: entry["enabled"].as_bool().unwrap_or(true),
            })
        };
        Ok(list.as_array().into_iter().flatten().filter_map(rewrite).collect())
    }

    /// Add a rewrite, unless the name already goes somewhere: the same place is left as it is
    /// (also switched off), another place is reported and nothing is changed.
    ///
    /// # Errors
    /// AdGuard Home did not answer, no longer accepts the session, or refused the rewrite.
    pub fn add_rewrite(&self, name: &str, address: IpAddr) -> Result<Added> {
        let same_name: Vec<Rewrite> = self.rewrites()?.into_iter().filter(|r| same(&r.name, name)).collect();
        if let Some(there) = same_name.iter().find(|r| goes_to(r, address)) {
            // AdGuard Home would take the same rewrite a second time
            return Ok(if there.on { Added::Already } else { Added::SwitchedOff });
        }
        if !same_name.is_empty() {
            return Ok(Added::Elsewhere(same_name.into_iter().map(|r| r.answer).collect()));
        }
        // releases that cannot switch a rewrite off do not read `enabled`
        let new = json!({ "domain": name, "answer": address.to_string(), "enabled": true });
        self.send("add the rewrite", "POST", "/control/rewrite/add", &new)?;
        Ok(Added::Added)
    }

    /// Remove the rewrite of this name to this address; whether there was one. The caller knows
    /// that it is moi's: AdGuard Home keeps no mark on a rewrite.
    ///
    /// # Errors
    /// AdGuard Home did not answer, no longer accepts the session, or refused.
    pub fn remove_rewrite(&self, name: &str, address: IpAddr) -> Result<bool> {
        // AdGuard Home says "done" for one that is not there, and wants it spelled as it holds it
        let Some(there) = self.rewrites()?.into_iter().find(|r| same(&r.name, name) && goes_to(r, address)) else {
            return Ok(false);
        };
        let gone = json!({ "domain": there.name, "answer": there.answer });
        self.send("remove the rewrite", "POST", "/control/rewrite/delete", &gone)?;
        Ok(true)
    }

    /// Remove a rewrite by what it answers with, an address or another name: for one that is not
    /// moi's and is in the way, after the user's yes. Whether there was one.
    ///
    /// # Errors
    /// AdGuard Home did not answer, or no longer accepts the session.
    pub fn remove_rewrite_to(&self, name: &str, answer: &str) -> Result<bool> {
        let Some(there) = self.rewrites()?.into_iter().find(|r| same(&r.name, name) && same(&r.answer, answer)) else {
            return Ok(false);
        };
        let gone = json!({ "domain": there.name, "answer": there.answer });
        self.send("remove the rewrite", "POST", "/control/rewrite/delete", &gone)?;
        Ok(true)
    }

    /// The machines that asked this AdGuard Home something in the time its statistics cover, the
    /// busiest first: how moi sees whether the house's devices have come to use it.
    ///
    /// # Errors
    /// AdGuard Home did not answer, or no longer accepts the session.
    pub fn clients(&self) -> Result<Vec<String>> {
        let stats = self.get("give its statistics", "/control/stats")?;
        Ok(stats["top_clients"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|client| client.as_object()?.keys().next().cloned())
            .collect())
    }

    // ------------------------------------------------------------------------------------ DNS

    /// What it answered in the time it keeps statistics for (a day, as moi sets it up).
    ///
    /// # Errors
    /// AdGuard Home did not answer, or no longer accepts the session.
    pub fn stats(&self) -> Result<Stats> {
        let s = self.get("give its statistics", "/control/stats")?;
        let count = |key: &str| s[key].as_u64().unwrap_or(0);
        let list = |key: &str| -> Vec<u64> {
            s[key].as_array().into_iter().flatten().map(|n| n.as_u64().unwrap_or(0)).collect()
        };
        #[allow(clippy::cast_precision_loss)] // questions of a day
        let share = |blocked: u64, all: u64| if all == 0 { 0.0 } else { blocked as f64 / all as f64 };
        let by_hour = s["time_units"].as_str().is_none_or(|u| u == "hours");
        let (asked, blocked) = (list("dns_queries"), list("blocked_filtering"));
        Ok(Stats {
            questions: count("num_dns_queries"),
            blocked: count("num_blocked_filtering")
                + count("num_replaced_safebrowsing")
                + count("num_replaced_parental"),
            answers_ms: s["avg_processing_time"].as_f64().map(|t| t * 1000.0).filter(|t| *t > 0.0),
            devices: s["top_clients"].as_array().map_or(0, Vec::len),
            most: s["top_blocked_domains"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| {
                    let (name, n) = d.as_object()?.iter().next()?;
                    Some((name.clone(), n.as_u64()?))
                })
                .take(6)
                .collect(),
            hours: if by_hour { asked.iter().zip(blocked).map(|(a, b)| share(b, *a)).collect() } else { Vec::new() },
        })
    }

    /// Ask this AdGuard Home's DNS server for a name, and say what came back.
    ///
    /// # Errors
    /// [`Error::DnsNotAnswering`]: the web page answers and the DNS server does not.
    pub fn ask(&self, name: &str) -> Result<Answer> {
        let (server, port) = &self.dns;
        query_at(self.host.as_ref(), server, *port, name, Duration::from_secs(5))
            .map_err(|e| Error::DnsNotAnswering { server: format!("{server}:{port}"), reason: e.to_string() })
    }

    // ------------------------------------------------------------------------------------ DHCP

    /// Whether DHCP is on, and what it hands out.
    ///
    /// # Errors
    /// AdGuard Home did not answer, or no longer accepts the session.
    pub fn dhcp(&self) -> Result<Dhcp> {
        let status = self.get("say how DHCP is", "/control/dhcp/status")?;
        let address = |key: &str| status["v4"][key].as_str().and_then(|a| a.parse::<Ipv4Addr>().ok());
        Ok(Dhcp {
            on: status["enabled"] == true,
            interface: status["interface_name"].as_str().filter(|name| !name.is_empty()).map(str::to_string),
            range: address("range_start").zip(address("range_end")),
        })
    }

    /// Whether another DHCP server answers on `interface`: moi asks the network itself
    /// ([`crate::dhcp`]), then AdGuard Home does (it waits some seconds for one). Either finding one
    /// is [`OtherDhcp::Answers`]; a question of moi's that fails is [`OtherDhcp::Unknown`], and so is
    /// one of AdGuard Home's. *Why both:* AdGuard Home's misses a DHCP server on Linux (§ The house).
    pub fn other_dhcp(&self, interface: &str) -> OtherDhcp {
        match crate::dhcp::servers(self.host.as_ref(), interface) {
            Ok(found) if !found.is_empty() => OtherDhcp::Answers,
            Ok(_) => self.adguard_other_dhcp(interface),
            Err(reason) => OtherDhcp::Unknown(reason),
        }
    }

    fn adguard_other_dhcp(&self, interface: &str) -> OtherDhcp {
        let asked = self.call(
            "look for DHCP servers",
            "POST",
            "/control/dhcp/find_active_dhcp",
            Some(&json!({ "interface": interface })),
        );
        let found = match asked {
            Ok(response) => serde_json::from_slice::<Value>(&response.body).unwrap_or(Value::Null),
            Err(e) => return OtherDhcp::Unknown(e.to_string()),
        };
        let other = &found["v4"]["other_server"];
        match other["found"].as_str() {
            Some("no") => OtherDhcp::None,
            Some("yes") => OtherDhcp::Answers,
            _ => OtherDhcp::Unknown(other["error"].as_str().unwrap_or("AdGuard Home did not say").to_string()),
        }
    }

    /// Switch DHCP on. The network is asked first, here, every time.
    ///
    /// # Errors
    /// [`Error::DhcpNeedsHostNetwork`]; [`Error::OtherDhcpServer`] and [`Error::OtherDhcpUnknown`]
    /// (nothing was changed); or AdGuard Home refused the range.
    pub fn dhcp_on(&self, range: &DhcpRange) -> Result<()> {
        if !self.host_network {
            return Err(Error::DhcpNeedsHostNetwork { container: self.container.clone() });
        }
        let interface = range.interface.clone();
        match self.other_dhcp(&interface) {
            OtherDhcp::None => {}
            OtherDhcp::Answers => return Err(Error::OtherDhcpServer { interface }),
            OtherDhcp::Unknown(reason) => return Err(Error::OtherDhcpUnknown { interface, reason }),
        }
        let config = json!({
            "enabled": true,
            "interface_name": interface,
            "v4": {
                "gateway_ip": range.gateway.to_string(),
                "subnet_mask": range.subnet_mask.to_string(),
                "range_start": range.first.to_string(),
                "range_end": range.last.to_string(),
                "lease_duration": range.lease.as_secs(),
            },
        });
        self.send("switch DHCP on", "POST", "/control/dhcp/set_config", &config)
    }

    /// Switch DHCP off, keeping its range (`moi undo`).
    ///
    /// # Errors
    /// AdGuard Home refused it.
    pub fn dhcp_off(&self) -> Result<()> {
        self.send("switch DHCP off", "POST", "/control/dhcp/set_config", &json!({ "enabled": false }))
    }
}

/// The same name: capitals and a dot at the end do not make another one.
fn same(a: &str, b: &str) -> bool {
    a.trim_end_matches('.').eq_ignore_ascii_case(b.trim_end_matches('.'))
}

fn goes_to(rewrite: &Rewrite, address: IpAddr) -> bool {
    rewrite.answer.parse() == Ok(address)
}
