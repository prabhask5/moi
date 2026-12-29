//! Addresses, links, routes, DNS, VPN interfaces — without Docker's own interfaces (veth pairs, bridges),
//! which come and go with containers. Uses iproute2 (`ip`), `ss`, and optionally `resolvectl`,
//! `tailscale`, `wg`.

use std::path::Path;

use super::collect::lines;
use super::{Collector, Ctx, Output, run_tool};

pub(crate) struct Network;

fn docker_interface(name: &str) -> bool {
    name.starts_with("veth") || name.starts_with("docker0") || name.starts_with("br-")
}

/// The card of a virtual machine of Incus on the host: `tap` and eight hex digits, made when the
/// machine starts, under another name each time, and gone when it stops.
fn instance_interface(name: &str) -> bool {
    let name = name.split('@').next().unwrap_or(name);
    name.strip_prefix("tap").is_some_and(|rest| rest.len() == 8 && rest.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// What comes and goes with containers and virtual machines, not with the server.
fn passing(name: &str) -> bool {
    docker_interface(name) || instance_interface(name)
}

/// A bridge has a carrier while something is plugged into it, so the bridge of a virtual machine
/// that sleeps is "down" until it wakes. What is recorded of a bridge is how it is set: up or down
/// as its owner left it (the `UP` among its flags), never whether anything is plugged in.
fn as_set(host: &dyn crate::host::Host, links: &str) -> std::collections::BTreeMap<String, &'static str> {
    links
        .lines()
        .filter_map(|line| {
            let mut words = line.split_whitespace();
            let name = words.next()?.split('@').next()?.to_string();
            let flags = words.last()?.trim_start_matches('<').trim_end_matches('>');
            host.exists(&Path::new("/sys/class/net").join(&name).join("bridge"))
                .then(|| (name, if flags.split(',').any(|flag| flag == "UP") { "UP" } else { "DOWN" }))
        })
        .collect()
}

/// A line of `ip -br addr` or `ip -br link` with a bridge's state as it is set, and without the two
/// flags that say whether it has a carrier.
fn bridge_as_set(line: &str, bridges: &std::collections::BTreeMap<String, &'static str>) -> String {
    let mut words = line.split_whitespace();
    let (Some(name), Some(state)) = (words.next(), words.next()) else { return line.to_string() };
    let Some(set) = bridges.get(name.split('@').next().unwrap_or(name)) else { return line.to_string() };
    // the columns stay where `ip` put them
    let after_name = line.find(name).map_or(0, |at| at + name.len());
    let start = after_name + line[after_name..].find(state).unwrap_or(0);
    let rest = &line[start + state.len()..];
    let rest = match rest.rsplit_once('<') {
        Some((before, flags)) => {
            // `ip` leaves a blank behind the flags
            let kept: Vec<&str> = flags
                .trim_end()
                .trim_end_matches('>')
                .split(',')
                .filter(|flag| !matches!(*flag, "NO-CARRIER" | "LOWER_UP"))
                .collect();
            format!("{before}<{}>", kept.join(","))
        }
        None => rest.to_string(),
    };
    let width = state.len() + rest.len() - rest.trim_start().len();
    format!("{}{set:<width$}{}", &line[..start], rest.trim_start())
}

impl Collector for Network {
    fn name(&self) -> &'static str {
        "network"
    }

    fn collect(&self, cx: &Ctx) -> Result<Output, String> {
        let host = cx.host.as_ref();
        let mut out = Output::default();
        let link = run_tool(host, "ip", &["-br", "link"]);
        let bridges = as_set(host, link.as_deref().unwrap_or_default());
        let own = |text: String| {
            lines(
                text.lines()
                    .filter(|l| !passing(l.split_whitespace().next().unwrap_or(l)))
                    .map(|l| bridge_as_set(l, &bridges)),
            )
        };
        if let Some(addr) = run_tool(host, "ip", &["-br", "addr"]) {
            out.stable("network/addresses.txt", own(addr));
        }
        if let Some(link) = link {
            out.stable("network/links.txt", own(link));
        }
        if let Some(routes) = run_tool(host, "ip", &["route"]) {
            let keep = routes.lines().filter(|l| !l.split_whitespace().any(passing)).map(|l| {
                // `linkdown` on a bridge's route says the same as its missing carrier
                let bridge = l
                    .split_whitespace()
                    .skip_while(|w| *w != "dev")
                    .nth(1)
                    .is_some_and(|dev| bridges.contains_key(dev));
                if bridge { l.trim_end().trim_end_matches(" linkdown").to_string() } else { l.to_string() }
            });
            out.stable("network/routes.txt", lines(keep));
        }
        let dns = match run_tool(host, "resolvectl", &["dns"]) {
            // "Link 5 (veth1a2b3c):" lines of container interfaces and links without servers are noise
            Some(text) => lines(text.lines().filter(|l| {
                let interface = l.split_once('(').and_then(|(_, rest)| rest.split_once(')')).map(|(name, _)| name);
                !interface.is_some_and(passing) && !l.trim_end().ends_with(':')
            })),
            None => lines(
                host.read_to_string(Path::new("/etc/resolv.conf"))
                    .unwrap_or_default()
                    .lines()
                    .filter(|l| l.starts_with("nameserver")),
            ),
        };
        out.stable("network/dns.txt", dns);

        if let Some(sockets) = run_tool(host, "ss", &["-tulpnH"]) {
            // protocol, local address, process name — without pids and fds, which change on every restart
            let mut rows: Vec<String> = sockets
                .lines()
                .filter_map(|l| {
                    let f: Vec<&str> = l.split_whitespace().collect();
                    let process = f.get(6).map(|p| strip_ids(p)).unwrap_or_default();
                    Some(format!("{} {} {process}", f.first()?, f.get(4)?).trim_end().to_string())
                })
                .collect();
            rows.sort();
            rows.dedup();
            out.volatile("listening.txt", lines(rows));
        }
        if let Some(ip) = run_tool(host, "tailscale", &["ip", "-4"]) {
            out.stable("network/tailscale-ip.txt", ip);
            out.volatile("tailscale-status.txt", run_tool(host, "tailscale", &["status"]).unwrap_or_default());
        }
        if let Some(interfaces) = run_tool(host, "wg", &["show", "interfaces"]) {
            out.stable("network/wireguard-interfaces.txt", interfaces);
        }
        Ok(out)
    }
}

/// `users:(("sshd",pid=812,fd=3))` → `users:(("sshd"))`.
fn strip_ids(process: &str) -> String {
    let mut out = String::new();
    let mut rest = process;
    while let Some(i) = rest.find(",pid=").into_iter().chain(rest.find(",fd=")).min() {
        out.push_str(&rest[..i]);
        let after = &rest[i + 1..];
        let end = after.find([',', ')']).unwrap_or(after.len());
        rest = &after[end..];
    }
    out.push_str(rest);
    out
}
