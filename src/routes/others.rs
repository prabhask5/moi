//! The names this server answers that are not in moi's book: what another tool or a person routes, and
//! the redirects moi keeps in the house (ARCHITECTURE.md § Routes, "Names of others"). moi changes none
//! of them; `moi route list` shows them and `moi route test` follows one.

use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::test::{Stage, Way};
use super::{Book, Cx, Opened, lan};
use crate::docker::{Docker, service_of};
use crate::net::Client;
use crate::proxy::Owner;

/// A name that is not in moi's book.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Other {
    pub name: String,
    pub public: bool,
    /// Who made it: `moi`, the tool, or empty where nothing says.
    pub by: String,
    /// Where it leads, for a person to read; empty where the proxy's configuration does not say.
    pub to: String,
    /// The container or Swarm service behind it, where one runs here.
    pub container: Option<String>,
    pub port: Option<u16>,
}

/// The container a route of the proxy leads to: by what its target names, or the label it comes from.
pub fn container_of<'a>(route: &crate::proxy::Name, containers: &'a [Value]) -> Option<&'a Value> {
    let to = route
        .to
        .split(['/', ':', ' '])
        .find(|p| !p.is_empty() && !p.starts_with("http") && !matches!(*p, "container" | "service" | "unknown"))?;
    let is = |c: &&Value| {
        let (name, service) = (lan::name_of(c), service_of(c));
        lan::container_matches(to, &name, service) || route.source == format!("label of {name}")
    };
    // of a Swarm service the task that runs now, not one it replaced
    let running = containers.iter().filter(|c| c["State"]["Running"] == true).find(is);
    running.or_else(|| containers.iter().find(is))
}

/// Whether a name is for the internet: not one of the endings of names in the house.
pub fn is_public(name: &str, ending: &str) -> bool {
    ![ending, "home", "lan", "local", "internal"].iter().any(|end| name.ends_with(&format!(".{end}")))
        && name.contains('.')
}

/// Every name the proxy answers that moi's book does not have.
pub fn list(cx: &Cx<'_>, docker: &Docker, opened: &Opened, book: &Book) -> Vec<Other> {
    let containers = docker.containers_inspect().unwrap_or_default();
    let ending = super::ending(&cx.loaded.config);
    let mut out: Vec<Other> = Vec::new();
    for route in opened.proxy.list().unwrap_or_default() {
        let known = book.names.iter().any(|e| e.name.eq_ignore_ascii_case(&route.host));
        if known || out.iter().any(|o| o.name == route.host) {
            continue;
        }
        let behind = container_of(&route, &containers);
        out.push(Other {
            public: is_public(&route.host, ending),
            by: match &route.owner {
                Owner::Moi(_) => "moi".to_string(),
                // "dokploy, which runs in the Swarm …", "the container dokploy (it mounts …)": its name
                Owner::Tool(tool) => {
                    let name = tool.trim_start_matches("the container ");
                    name.split([',', ' ']).next().unwrap_or(name).to_string()
                }
                Owner::Other => String::new(),
            },
            container: behind.map(lan::owner_of),
            port: route.port,
            to: if route.to == "unknown" { String::new() } else { route.to },
            name: route.host,
        });
    }
    out
}

/// Follow a name that is not in moi's book, as far as moi can see it: the address it has, what answers
/// there, and the container behind it.
pub fn follow(cx: &Cx<'_>, docker: &Docker, other: &Other) -> Way {
    let name = other.name.as_str();
    let client = Client::new(Arc::clone(cx.host)).with_timeout(Duration::from_secs(15));
    let says = |status: u16, to: Option<&str>| match to.filter(|_| (300..400).contains(&status)) {
        Some(to) if to.contains("cloudflareaccess.com") => "Access asks for the sign-in".to_string(),
        Some(to) => format!("it leads on to {}", to.split('?').next().unwrap_or(to)),
        None => format!("it answers HTTP {status}"),
    };
    let mut stages: Vec<Stage> = Vec::new();
    let mut put = |stage: &'static str, found: Result<String, String>| {
        let ok = found.is_ok();
        stages.push(Stage { name: stage, ok: Some(ok), said: found.unwrap_or_else(|why| why) });
        ok
    };
    let mut whole = true;
    if other.public {
        whole = put(
            "DNS",
            match cx.host.resolve(name, Duration::from_secs(5)) {
                Ok(found) if !found.is_empty() => {
                    Ok(format!("{name} is {}", found.iter().map(ToString::to_string).collect::<Vec<_>>().join(", ")))
                }
                Ok(_) => Err(format!("no address answers for {name}")),
                Err(e) => Err(format!("{name} cannot be looked up: {e}")),
            },
        );
    }
    if whole {
        let (asked, stage) = if other.public {
            (client.send("GET", &format!("https://{name}/"), &[], None), "answer")
        } else {
            (client.send_as("GET", "http://127.0.0.1:80/", Some(name), &[], None), "proxy")
        };
        whole = put(
            stage,
            match asked {
                Ok(answer) if answer.status < 500 => Ok(says(answer.status, answer.header("location"))),
                Ok(answer) => Err(format!("it answers HTTP {}", answer.status)),
                Err(e) => Err(format!("it does not answer: {e}")),
            },
        );
    }
    if let (Some(container), Some(port)) = (&other.container, other.port) {
        if whole {
            put("container", ask_container(cx, docker, container, port, name));
        } else {
            stages.push(Stage { name: "container", ok: None, said: "not asked".to_string() });
        }
    }
    Way { name: name.to_string(), stages }
}

fn ask_container(cx: &Cx<'_>, docker: &Docker, container: &str, port: u16, name: &str) -> Result<String, String> {
    let at = super::address_of(docker, container, cx.loaded.config.network.shared.as_deref())?;
    let client = Client::new(Arc::clone(cx.host)).with_timeout(Duration::from_secs(5));
    match client.send_as("GET", &format!("http://{at}:{port}/"), Some(name), &[], None) {
        Ok(answer) if answer.status < 500 => Ok(format!("{container} answers on port {port} (HTTP {})", answer.status)),
        Ok(answer) => Err(format!("{container} answers HTTP {} on port {port}", answer.status)),
        Err(e) => Err(format!("{container} does not answer on port {port}: {e}")),
    }
}
