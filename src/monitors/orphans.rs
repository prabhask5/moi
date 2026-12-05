//! Orphans: monitors moi did not create whose target is gone (ARCHITECTURE.md § Monitors (Orphans)).
//!
//! What is gone is decided from what this machine says — containers, the sockets it listens on, its
//! addresses, the names it resolves, the files that push to Kuma — all read through `Host` and
//! `Docker`. Only targets on this server or its Docker networks are judged; an external URL never is.

use std::collections::{BTreeMap, BTreeSet};
use std::net::IpAddr;
use std::path::Path;
use std::time::Duration;

use serde_json::Value;

use super::inventory::{Inventory, KumaMonitor};
use crate::config::Config;
use crate::docker::Docker;
use crate::host::{self, Cmd, Host};
use crate::state::StateDir;

/// The tag that says "on purpose": a monitor carrying it is never an orphan.
pub const KEEP_TAG: &str = "keep";
const RESOLVE_TIMEOUT: Duration = Duration::from_secs(2);

/// What the rules look at, gathered once per plan.
#[derive(Debug, Clone, Default)]
pub struct Facts {
    /// Names a container answers to on its networks: its name and its compose service.
    pub containers: BTreeSet<String>,
    /// Addresses containers have on their networks.
    pub container_addresses: BTreeSet<IpAddr>,
    /// Networks (address, prefix length) of Docker.
    pub docker_networks: Vec<(IpAddr, u8)>,
    /// This server's own addresses.
    pub own_addresses: BTreeSet<IpAddr>,
    /// TCP ports something listens on, and ports containers publish.
    pub ports: BTreeSet<u16>,
    /// Push tokens that appear in a file or a container moi knows of.
    pub tokens: BTreeSet<String>,
    /// Kuma docker hosts that are this machine's Docker.
    pub local_docker_hosts: BTreeSet<i64>,
    /// Containers moi retired, and the monitor of moi's that replaces them.
    pub retired: BTreeMap<String, String>,
    pub now: i64,
    pub orphan_after: i64,
}

/// `(address, prefix)` of `a.b.c.d/n`.
fn network(text: &str) -> Option<(IpAddr, u8)> {
    let (addr, len) = text.split_once('/')?;
    Some((addr.parse().ok()?, len.parse().ok()?))
}

fn within(addr: IpAddr, (net, len): (IpAddr, u8)) -> bool {
    match (addr, net) {
        (IpAddr::V4(a), IpAddr::V4(n)) if len <= 32 => {
            let mask = if len == 0 { 0 } else { u32::MAX << (32 - u32::from(len)) };
            u32::from(a) & mask == u32::from(n) & mask
        }
        (IpAddr::V6(a), IpAddr::V6(n)) if len <= 128 => {
            let mask = if len == 0 { 0 } else { u128::MAX << (128 - u32::from(len)) };
            u128::from(a) & mask == u128::from(n) & mask
        }
        _ => false,
    }
}

/// The port of `addr:port`, `[::]:port`, `*:port`.
fn listen_port(local: &str) -> Option<u16> {
    local.rsplit_once(':')?.1.parse().ok()
}

/// Look at the machine for what the rules need.
pub fn gather(host: &dyn Host, config: &Config, docker: &Docker, state: &StateDir, inventory: &Inventory) -> Facts {
    let mut facts = Facts {
        now: host::unix_seconds(host.now()),
        orphan_after: i64::try_from(config.monitors.orphan_after.as_secs()).unwrap_or(i64::MAX),
        ..Facts::default()
    };
    for c in docker.containers(true).unwrap_or_default() {
        for name in c["Names"].as_array().into_iter().flatten().filter_map(Value::as_str) {
            facts.containers.insert(name.trim_start_matches('/').to_string());
        }
        for label in ["com.docker.compose.service", "com.docker.swarm.service.name"] {
            if let Some(service) = c["Labels"][label].as_str() {
                facts.containers.insert(service.to_string());
            }
        }
        for net in c["NetworkSettings"]["Networks"].as_object().into_iter().flatten().map(|(_, n)| n) {
            if let Some(ip) = net["IPAddress"].as_str().and_then(|ip| ip.parse().ok()) {
                facts.container_addresses.insert(ip);
            }
            for alias in net["Aliases"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                facts.containers.insert(alias.to_string());
            }
        }
        for port in c["Ports"].as_array().into_iter().flatten() {
            if let Some(p) = port["PublicPort"].as_u64().and_then(|p| u16::try_from(p).ok()) {
                facts.ports.insert(p);
            }
        }
    }
    for service in docker.services().unwrap_or_default() {
        if let Some(name) = service["Spec"]["Name"].as_str() {
            facts.containers.insert(name.to_string());
        }
    }
    for net in docker.networks().unwrap_or_default() {
        for cfg in net["IPAM"]["Config"].as_array().into_iter().flatten() {
            if let Some(subnet) = cfg["Subnet"].as_str().and_then(network) {
                facts.docker_networks.push(subnet);
            }
        }
    }
    let run = |program: &str, args: &[&str]| {
        host.run(&Cmd::new(program).args(args.iter().copied()).timeout(Duration::from_secs(10)))
            .ok()
            .filter(crate::host::CmdOutput::success)
            .map(|o| o.stdout_str().into_owned())
            .unwrap_or_default()
    };
    for line in run("ss", &["-tulpnH"]).lines() {
        let fields: Vec<&str> = line.split_whitespace().collect();
        if fields.first() == Some(&"tcp") && fields.get(1) == Some(&"LISTEN") {
            facts.ports.extend(fields.get(4).and_then(|l| listen_port(l)));
        }
    }
    for line in run("ip", &["-br", "addr"]).lines() {
        for field in line.split_whitespace().skip(2) {
            if let Some((addr, _)) = network(field) {
                facts.own_addresses.insert(addr);
            }
        }
    }
    // tokens in files: every push integration the last snapshot found, stale copies included
    let integrations = state.snapshot().join("monitoring/integrations.json");
    if let Ok(text) = host.read_to_string(&integrations) {
        let list: Value = serde_json::from_str(&text).unwrap_or_default();
        for item in list.as_array().into_iter().flatten() {
            if let Some(token) = item["token"].as_str() {
                facts.tokens.insert(token.to_string());
            }
        }
    }
    for h in &inventory.docker_hosts {
        let daemon = h.daemon.trim_start_matches("unix://").trim_start_matches("tcp://").trim_start_matches("http://");
        let local = daemon.starts_with('/')
            || ["127.0.0.1", "localhost", "[::1]"].iter().any(|l| daemon.starts_with(l))
            || facts.own_addresses.iter().any(|a| daemon.starts_with(&a.to_string()));
        if local {
            facts.local_docker_hosts.insert(h.id);
        }
    }
    // the connector container `moi ssh up` stopped: what replaces it is the ssh check's monitor
    if let Some((_, record)) = crate::ssh::apply::latest(host, state) {
        let replacement = config.ssh.monitor.clone().unwrap_or_else(|| crate::config::SSH_MONITOR.to_string());
        for retired in &record.retired {
            facts.retired.insert(retired.name.clone(), replacement.clone());
        }
    }
    facts
}

/// The host and port a monitor probes, from its URL or its `hostname`/`port`.
fn target(m: &KumaMonitor) -> Option<(String, Option<u16>)> {
    if let Some(url) = &m.url {
        let (scheme, rest) = url.split_once("://")?;
        let authority = rest.split(['/', '?', '#']).next()?;
        let authority = authority.rsplit_once('@').map_or(authority, |(_, a)| a);
        let (name, port) = if let Some(v6) = authority.strip_prefix('[') {
            let (addr, rest) = v6.split_once(']')?;
            (addr.to_string(), rest.strip_prefix(':').and_then(|p| p.parse().ok()))
        } else {
            match authority.rsplit_once(':') {
                Some((h, p)) => (h.to_string(), p.parse().ok()),
                None => (authority.to_string(), None),
            }
        };
        let default = match scheme {
            "https" => Some(443),
            "http" => Some(80),
            _ => None,
        };
        return Some((name.to_ascii_lowercase(), port.or(default)));
    }
    let name = m.hostname.clone()?;
    Some((name.to_ascii_lowercase(), m.port.and_then(|p| u16::try_from(p).ok())))
}

/// Why a monitor is an orphan, or `None`. Only monitors moi does not manage are asked about.
pub fn judge(host: &dyn Host, m: &KumaMonitor, facts: &Facts) -> Option<String> {
    if !m.active || m.is_watchdog() || m.tags.iter().any(|t| t == KEEP_TAG) {
        return None;
    }
    match m.kind.as_str() {
        "docker" => {
            let container = m.docker_container.as_deref()?;
            if !m.docker_host.is_some_and(|h| facts.local_docker_hosts.contains(&h)) {
                return None;
            }
            if let Some(by) = facts.retired.get(container) {
                return Some(format!("orphan (replaced by {by}): container {container} was retired by `moi ssh up`"));
            }
            (!facts.containers.contains(container)).then(|| format!("orphan: container {container} does not exist"))
        }
        "http" | "keyword" | "json-query" | "port" | "ping" => {
            let (name, port) = target(m)?;
            if let Some(by) = facts.retired.get(&name) {
                return Some(format!("orphan (replaced by {by}): container {name} was retired by `moi ssh up`"));
            }
            let addresses: Vec<IpAddr> = if let Ok(ip) = name.parse::<IpAddr>() {
                vec![ip]
            } else if name == "localhost" {
                vec![IpAddr::from([127, 0, 0, 1])]
            } else if !name.contains('.') {
                // a name without a dot is a container's on Kuma's network, or a LAN name its resolver
                // knows (`home`): only a name no container answers to *and* Kuma cannot reach
                let gone = !facts.containers.contains(&name) && m.last_status.as_deref() == Some("down");
                return gone.then(|| format!("orphan: container {name} does not exist"));
            } else {
                let found = host.resolve(&name, RESOLVE_TIMEOUT).unwrap_or_default();
                // a name nobody can resolve, which Kuma cannot reach either
                if found.is_empty() && m.last_status.as_deref() == Some("down") {
                    return Some(format!("orphan: {name} resolves to nothing"));
                }
                found
            };
            let local = |a: &IpAddr| a.is_loopback() || facts.own_addresses.contains(a);
            if let Some(ip) = addresses.iter().find(|a| facts.docker_networks.iter().any(|n| within(**a, *n))) {
                if !facts.container_addresses.contains(ip) && !facts.own_addresses.contains(ip) {
                    return Some(format!("orphan: no container has address {ip}"));
                }
                return None;
            }
            if addresses.iter().any(local) {
                let port = port?;
                return (!facts.ports.contains(&port))
                    .then(|| format!("orphan: nothing listens on {name}:{port} and no container publishes it"));
            }
            None
        }
        "push" => {
            let token = m.push_token.as_deref()?;
            if facts.tokens.contains(token) {
                return None;
            }
            let silent = facts.now - m.last_beat.unwrap_or(i64::MIN / 2);
            (silent > facts.orphan_after).then(|| {
                let since = m.last_beat.map_or_else(
                    || "no heartbeat ever".to_string(),
                    |_| format!("no heartbeat for {} days", silent / 86_400),
                );
                format!("orphan: {since} and nothing on this server pushes to it")
            })
        }
        _ => None,
    }
}

/// Every orphan among the monitors not claimed by moi: Kuma id → why.
pub fn find(host: &dyn Host, inventory: &Inventory, facts: &Facts, claimed: &BTreeSet<i64>) -> BTreeMap<i64, String> {
    inventory
        .monitors
        .iter()
        .filter(|m| !claimed.contains(&m.id))
        .filter_map(|m| judge(host, m, facts).map(|why| (m.id, why)))
        .collect()
}

/// Where a pruned monitor's copy goes: `archive/kuma/<time>-<id>-<name>.json`.
pub fn archive_path(state: &StateDir, now: i64, id: i64, name: &str) -> std::path::PathBuf {
    let safe: String =
        name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '_' }).collect();
    state.archive().join("kuma").join(format!("{now}-{id}-{safe}.json"))
}

/// Count, first and last heartbeat and how many were up, from Kuma's own database (read-only).
pub fn heartbeats(host: &dyn Host, db: &str, id: i64) -> Value {
    let Some(conn) = host.real_path(Path::new(db)).ok().and_then(|p| super::inventory::open_read_only(&p)) else {
        return Value::Null;
    };
    conn.query_row(
        "SELECT COUNT(*), MIN(time), MAX(time), SUM(CASE WHEN status = 1 THEN 1 ELSE 0 END) FROM heartbeat WHERE monitor_id = ?1",
        [id],
        |r| {
            Ok(serde_json::json!({
                "count": r.get::<_, i64>(0)?,
                "first": r.get::<_, Option<String>>(1)?,
                "last": r.get::<_, Option<String>>(2)?,
                "up": r.get::<_, Option<i64>>(3)?.unwrap_or(0),
            }))
        },
    )
    .unwrap_or(Value::Null)
}
