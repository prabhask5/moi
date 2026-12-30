//! `moi exposure`: everything of this server that can be reached from outside it, in one view: the
//! public names (moi's and other tools'), the ports that listen on more than the server itself, and the
//! firewall's rules as the kernel has them.
//!
//! Spec: ARCHITECTURE.md § Firewalls and SELinux (What is open). It only reads, and says what it cannot see: whether the router
//! forwards a port.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use crate::docker::Docker;
use crate::host::{Cmd, Host};
use crate::routes::{Cx, Row};

/// A name that opens from the internet.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Name {
    pub name: String,
    /// `only me`, `anyone`, or `not known` for one moi did not make.
    pub who: String,
    pub to: String,
    pub by: String,
    /// Paths open to everybody although the name is behind the sign-in.
    pub open: Vec<String>,
    pub blocked: Vec<String>,
}

/// A port that answers on more than the server's own loopback.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Port {
    pub port: u16,
    pub proto: String,
    /// The addresses it listens on.
    pub on: Vec<String>,
    /// The program, or the container that publishes it.
    pub what: String,
    /// Docker publishes it: its packets are forwarded, so the rules for the server itself (INPUT) do not
    /// see them, and only DOCKER-USER can keep them out.
    pub docker: bool,
}

/// A chain of the firewall as the kernel has it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chain {
    pub family: &'static str,
    pub chain: String,
    pub rules: Vec<String>,
}

/// What is open.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Exposure {
    pub names: Vec<Name>,
    pub ports: Vec<Port>,
    /// Whose the firewall is: `moi`, `firewalld`, `ufw` or `nobody`.
    pub firewall: String,
    pub chains: Vec<Chain>,
    /// What moi cannot see from here, in words.
    pub not_seen: Vec<String>,
}

/// Look at everything now.
pub fn look(cx: &Cx<'_>, docker: &Docker) -> Exposure {
    let listing = crate::routes::list(cx, docker, false);
    let containers = docker.containers_inspect().unwrap_or_default();
    let mut not_seen = vec![
        "whether the router forwards any of these ports: the internet reaches a port only where it does, or where this server has a public address of its own".to_string(),
    ];
    if let Some(why) = &listing.stopped {
        not_seen.push(format!("the names in the reverse proxy: {why}"));
    }
    let charge = crate::firewall::ports::look(cx.host, &cx.loaded.config, cx.state).in_charge;
    let chains = chains(cx.host);
    if chains.is_empty() {
        not_seen.push("the firewall's rules: iptables says nothing here".to_string());
    }
    Exposure {
        names: listing.rows.iter().filter(|r| r.kind == "public").map(name).collect(),
        ports: ports(cx.host, &containers),
        firewall: charge.name().to_string(),
        chains,
        not_seen,
    }
}

fn name(row: &Row) -> Name {
    Name {
        name: row.name.clone(),
        who: row.who.to_string(),
        to: row.port.map_or_else(|| row.container.clone(), |port| format!("{}:{port}", row.container)),
        by: row.by.clone().unwrap_or_else(|| "moi".to_string()),
        open: row.open.clone(),
        blocked: row.blocked.clone(),
    }
}

/// Whether an address is only the server's own.
fn loopback(address: &str) -> bool {
    let bare = address.trim_start_matches('[').trim_end_matches(']');
    bare.starts_with("127.") || bare == "::1" || bare.split('%').nth(1) == Some("lo")
}

fn ports(host: &Arc<dyn Host>, containers: &[Value]) -> Vec<Port> {
    let mut all: BTreeMap<(u16, String), Port> = BTreeMap::new();
    let mut put = |port: u16, proto: &str, on: &str, what: &str, docker: bool| {
        let entry = all.entry((port, proto.to_string())).or_insert_with(|| Port {
            port,
            proto: proto.to_string(),
            on: Vec::new(),
            what: what.to_string(),
            docker,
        });
        if !entry.on.iter().any(|a| a == on) {
            entry.on.push(on.to_string());
        }
    };
    for c in containers.iter().filter(|c| c["State"]["Running"] == true) {
        let name = crate::routes::lan::owner_of(c);
        for (inside, bound) in c["NetworkSettings"]["Ports"].as_object().into_iter().flatten() {
            let proto = inside.rsplit('/').next().unwrap_or("tcp");
            for b in bound.as_array().into_iter().flatten() {
                let on = b["HostIp"].as_str().filter(|ip| !ip.is_empty()).unwrap_or("0.0.0.0");
                if let Some(port) = b["HostPort"].as_str().and_then(|p| p.parse().ok())
                    && !loopback(on)
                {
                    put(port, proto, on, &name, true);
                }
            }
        }
    }
    let listed = host
        .run(&Cmd::new("ss").args(["-tulpnH"]).timeout(Duration::from_secs(10)))
        .map(|out| out.stdout_str().into_owned())
        .unwrap_or_default();
    for line in listed.lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let (Some(proto), Some(local)) = (fields.first(), fields.get(4)) else { continue };
        let Some((on, port)) = local.rsplit_once(':') else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        let program = line.split('"').nth(1).unwrap_or("a program the kernel does not name");
        // Docker's own listener stands for the container that is listed already
        if loopback(on) || program == "docker-proxy" {
            continue;
        }
        put(port, proto, on.trim_start_matches('[').trim_end_matches(']'), program, false);
    }
    all.into_values().collect()
}

/// The chains a packet from outside meets: for the server itself, and for what Docker publishes; with the
/// chains they lead to that are neither Docker's nor a target.
fn chains(host: &Arc<dyn Host>) -> Vec<Chain> {
    let mut out: Vec<Chain> = Vec::new();
    for (family, tool) in [("ipv4", "iptables"), ("ipv6", "ip6tables")] {
        let mut wanted = vec!["INPUT".to_string(), "DOCKER-USER".to_string()];
        let mut at = 0;
        while let Some(chain) = wanted.get(at).cloned() {
            at += 1;
            let Ok(listed) = host.run(&Cmd::new(tool).args(["-S", chain.as_str()]).timeout(Duration::from_secs(10)))
            else {
                break;
            };
            let rules: Vec<String> = listed.stdout_str().lines().map(str::to_string).collect();
            if listed.status != 0 || rules.is_empty() {
                continue;
            }
            for rule in &rules {
                let words: Vec<&str> = rule.split_whitespace().collect();
                let jump = words.iter().position(|w| *w == "-j").and_then(|i| words.get(i + 1)).copied();
                if let Some(jump) = jump.filter(|j| !crate::firewall::standard_target(j) && !j.starts_with("DOCKER"))
                    && !wanted.iter().any(|w| w == jump)
                    && wanted.len() < 40
                {
                    wanted.push(jump.to_string());
                }
            }
            out.push(Chain { family, chain, rules });
        }
    }
    out
}

impl Exposure {
    pub fn render(&self) -> String {
        let mut out = String::new();
        let _ = writeln!(out, "names that open from the internet:");
        if self.names.is_empty() {
            let _ = writeln!(out, "  none");
        }
        for n in &self.names {
            let _ = writeln!(out, "  {}  to {}, made by {}, who may open it: {}", n.name, n.to, n.by, n.who);
            for path in &n.open {
                let _ = writeln!(out, "      {path} is open to everybody");
            }
        }
        let _ = writeln!(out, "\nports that answer on more than this server itself:");
        if self.ports.is_empty() {
            let _ = writeln!(out, "  none");
        }
        for p in &self.ports {
            let docker = if p.docker { ", published by Docker" } else { "" };
            let _ = writeln!(out, "  {}/{}  {}{docker}, on {}", p.port, p.proto, p.what, p.on.join(" "));
        }
        let whose = match self.firewall.as_str() {
            "none" | "nobody" => "no firewall is in charge; the rules as they are in force:".to_string(),
            who => format!("the firewall is {who}'s; its rules as they are in force:"),
        };
        let _ = writeln!(out, "\n{whose}");
        for c in &self.chains {
            let _ = writeln!(out, "  {} {}", c.family, c.chain);
            for rule in &c.rules {
                let _ = writeln!(out, "    {rule}");
            }
        }
        if self.ports.iter().any(|p| p.docker) {
            let _ = writeln!(out, "\nWhat Docker publishes passes INPUT by: only a rule in DOCKER-USER keeps it out.");
        }
        let _ = writeln!(out, "\nnot seen from here:");
        for line in &self.not_seen {
            let _ = writeln!(out, "  {line}");
        }
        out
    }
}
