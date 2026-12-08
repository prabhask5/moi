//! The firewall `moi init` sets up (ARCHITECTURE.md § Init, Firewall): the rules that are live
//! become moi's rules files, rule for rule; a server with none gets a small baseline. Ports are
//! opened and closed in those files by answering, and everything is applied by the guarded apply.

use std::collections::BTreeMap;

use crate::host::Host;
use crate::snapshot::run_tool;

/// Something listening for the world: not on loopback only.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Listener {
    pub proto: String,
    pub port: u16,
    /// The program that holds the socket, as `ss` names it.
    pub process: String,
}

/// What the machine says about its network, read once.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// `iptables-save` and `ip6tables-save`; `None` where the tool is not there.
    pub v4: Option<String>,
    pub v6: Option<String>,
    pub listening: Vec<Listener>,
    /// The port sshd really listens on (`sshd -T`), 22 when it does not say.
    pub ssh_port: u16,
    /// The networks this machine is on that are private (`192.168.1.0/24`).
    pub lan: Vec<String>,
    /// Bridges of Docker and Incus: containers and VMs reach the host through them.
    pub bridges: Vec<String>,
}

/// The network of an address with its prefix (`192.168.1.10/24` → `192.168.1.0/24`).
fn network(cidr: &str) -> Option<String> {
    let (address, prefix) = cidr.split_once('/')?;
    let prefix: u32 = prefix.parse().ok().filter(|p| *p <= 32)?;
    let address: std::net::Ipv4Addr = address.parse().ok()?;
    let mask = if prefix == 0 { 0 } else { u32::MAX << (32 - prefix) };
    Some(format!("{}/{prefix}", std::net::Ipv4Addr::from(u32::from(address) & mask)))
}

/// Look at the network: rules, listeners, sshd's port, the LAN, the bridges. Changes nothing.
pub fn look(host: &dyn Host) -> Seen {
    let mut seen =
        Seen { v4: run_tool(host, "iptables-save", &[]), v6: run_tool(host, "ip6tables-save", &[]), ..Seen::default() };
    for line in run_tool(host, "ss", &["-tulpnH"]).unwrap_or_default().lines() {
        let words: Vec<&str> = line.split_whitespace().collect();
        let (Some(proto), Some(local)) = (words.first(), words.get(4)) else { continue };
        let Some((address, port)) = local.rsplit_once(':') else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        let address = address.trim_matches(['[', ']']);
        if address.starts_with("127.") || address == "::1" || address.contains('%') && address.starts_with("127.") {
            continue;
        }
        let process = line.split("((\"").nth(1).and_then(|rest| rest.split('"').next()).unwrap_or("?").to_string();
        let listener = Listener { proto: (*proto).to_string(), port, process };
        if !seen.listening.iter().any(|l| l.proto == listener.proto && l.port == listener.port) {
            seen.listening.push(listener);
        }
    }
    seen.listening.sort_by(|a, b| (a.port, &a.proto).cmp(&(b.port, &b.proto)));
    seen.ssh_port = run_tool(host, "sshd", &["-T"])
        .and_then(|text| text.lines().find_map(|l| l.strip_prefix("port ")?.trim().parse().ok()))
        .unwrap_or(22);
    for line in run_tool(host, "ip", &["-br", "addr"]).unwrap_or_default().lines() {
        let mut words = line.split_whitespace();
        let Some(name) = words.next() else { continue };
        let name = name.split('@').next().unwrap_or(name);
        if name == "docker0" || name.starts_with("br-") || name == "docker_gwbridge" || name.starts_with("incusbr") {
            seen.bridges.push(name.to_string());
        } else if name != "lo" && !name.starts_with("veth") {
            let private = |n: &String| n.starts_with("10.") || n.starts_with("192.168.") || n.starts_with("172.");
            seen.lan.extend(words.skip(1).filter_map(network).filter(private));
        }
    }
    seen.lan.sort();
    seen.lan.dedup();
    seen
}

/// The rules files moi proposes, and what it leaves as it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proposal {
    pub chains: Vec<String>,
    pub v4: String,
    pub v6: String,
    /// The live rules were taken as they are; else this is moi's baseline.
    pub kept: bool,
    /// Rules moi does not manage and leaves where they are, each with why.
    pub left: Vec<String>,
}

const TAKEN: [&str; 2] = ["INPUT", "DOCKER-USER"];

/// The rules of the chains moi takes, from one family's `iptables-save`: the policy of a built-in
/// chain that is not ACCEPT, then every rule with a plain target, in order. Jumps into another
/// tool's chain stay live (the apply keeps them) and are named in `left`.
fn plain_rules(tool: &str, saved: &str, left: &mut Vec<String>) -> BTreeMap<String, Vec<String>> {
    let mut chains: BTreeMap<String, Vec<String>> = BTreeMap::new();
    let mut table = String::new();
    for line in saved.lines() {
        if let Some(name) = line.strip_prefix('*') {
            table = name.to_string();
            continue;
        }
        if table != "filter" {
            let words: Vec<&str> = line.split_whitespace().collect();
            if matches!(words.first(), Some(&"-A" | &"-I"))
                && !words.get(1).is_some_and(|chain| chain.starts_with("DOCKER"))
                && !crate::snapshot::firewall::docker_owned(&table, line)
            {
                left.push(format!("{tool}: `{line}` (table {table})"));
            }
            continue;
        }
        if let Some(rest) = line.strip_prefix(':') {
            let mut words = rest.split_whitespace();
            if let (Some(chain), Some(policy)) = (words.next(), words.next())
                && TAKEN.contains(&chain)
                && crate::firewall::builtin(chain)
                && policy != "ACCEPT"
                && policy != "-"
            {
                chains.entry(chain.to_string()).or_default().push(format!("-P {chain} {policy}"));
            }
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let (Some(&action), Some(&chain)) = (words.first(), words.get(1)) else { continue };
        if !matches!(action, "-A" | "-I") || !TAKEN.contains(&chain) {
            continue;
        }
        let jump = words.iter().position(|w| *w == "-j").and_then(|i| words.get(i + 1)).copied().unwrap_or_default();
        if crate::firewall::standard_target(jump) {
            chains.entry(chain.to_string()).or_default().push(line.to_string());
        } else {
            left.push(format!("{tool}: `{line}` jumps into {jump}, which stays as it is"));
        }
    }
    chains
}

/// Whether a chain's rules are rules of the owner's: at least one `-A`.
fn holds_rules(chains: &BTreeMap<String, Vec<String>>) -> bool {
    chains.values().flatten().any(|rule| rule.starts_with("-A") || rule.starts_with("-I"))
}

fn text(chains: &[String], by_chain: &BTreeMap<String, Vec<String>>) -> String {
    let mut out = String::new();
    for rule in chains.iter().filter_map(|chain| by_chain.get(chain)).flatten() {
        out.push_str(rule);
        out.push('\n');
    }
    out
}

/// moi's baseline for a server without rules of its own: everything this server is known to need,
/// then nothing else. `also`: more ports to open to anywhere, as `(proto, port)`.
pub fn baseline(seen: &Seen, also: &[(String, u16)]) -> (String, String) {
    let mut v4 = vec![
        "# moi's baseline: what this server needs, and nothing else gets in.".to_string(),
        "-A INPUT -i lo -j ACCEPT".to_string(),
        "-A INPUT -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT".to_string(),
        "-A INPUT -p icmp -j ACCEPT".to_string(),
        format!("-A INPUT -p tcp -m tcp --dport {} -j ACCEPT", seen.ssh_port),
    ];
    let mut v6 = vec![
        "# moi's baseline: what this server needs, and nothing else gets in.".to_string(),
        "-A INPUT -i lo -j ACCEPT".to_string(),
        "-A INPUT -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT".to_string(),
        "-A INPUT -p ipv6-icmp -j ACCEPT".to_string(),
        format!("-A INPUT -p tcp -m tcp --dport {} -j ACCEPT", seen.ssh_port),
    ];
    for lan in &seen.lan {
        v4.push(format!("-A INPUT -s {lan} -j ACCEPT"));
    }
    for bridge in &seen.bridges {
        v4.push(format!("-A INPUT -i {bridge} -j ACCEPT"));
        v6.push(format!("-A INPUT -i {bridge} -j ACCEPT"));
    }
    let mut ports: Vec<(String, u16)> = [80u16, 443]
        .iter()
        .filter(|port| seen.listening.iter().any(|l| l.proto == "tcp" && l.port == **port))
        .map(|port| ("tcp".to_string(), *port))
        .collect();
    ports.extend(also.iter().cloned());
    for (proto, port) in ports {
        if port != seen.ssh_port || proto != "tcp" {
            let rule = format!("-A INPUT -p {proto} -m {proto} --dport {port} -j ACCEPT");
            v4.push(rule.clone());
            v6.push(rule);
        }
    }
    v4.push("-A INPUT -j DROP".to_string());
    v6.push("-A INPUT -j DROP".to_string());
    (v4.join("\n") + "\n", v6.join("\n") + "\n")
}

/// The ports that listen for the world and that the baseline does not open by itself: each is a
/// question.
pub fn unsettled(seen: &Seen) -> Vec<&Listener> {
    seen.listening
        .iter()
        .filter(|l| !(l.proto == "tcp" && (l.port == seen.ssh_port || l.port == 80 || l.port == 443)))
        .collect()
}

/// What moi proposes for this server: its own live rules kept, or the baseline with `also` open.
/// `None` when the machine has no iptables to ask.
pub fn propose(seen: &Seen, also: &[(String, u16)]) -> Option<Proposal> {
    let v4 = seen.v4.as_deref()?;
    let mut left = Vec::new();
    let four = plain_rules("iptables-save", v4, &mut left);
    let six = plain_rules("ip6tables-save", seen.v6.as_deref().unwrap_or_default(), &mut left);
    if holds_rules(&four) || holds_rules(&six) {
        let chains: Vec<String> = TAKEN
            .iter()
            .filter(|chain| four.contains_key(**chain) || six.contains_key(**chain))
            .map(ToString::to_string)
            .collect();
        return Some(Proposal { v4: text(&chains, &four), v6: text(&chains, &six), chains, kept: true, left });
    }
    let (v4, v6) = baseline(seen, also);
    Some(Proposal { chains: vec!["INPUT".to_string()], v4, v6, kept: false, left })
}

/// One thing a rules file lets in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Open {
    pub proto: String,
    pub port: u16,
    /// `anywhere`, or the source the rule names.
    pub from: String,
    /// What listens there now, if anything.
    pub uses: Option<String>,
}

/// `--dport 22` or `--dports 80,443` of an ACCEPT rule for INPUT, with its protocol and source.
fn accepted(rule: &str) -> Option<(String, Vec<u16>, String)> {
    let words: Vec<&str> = rule.split_whitespace().collect();
    if words.first() != Some(&"-A") || words.get(1) != Some(&"INPUT") {
        return None;
    }
    let after = |flag: &str| words.iter().position(|w| *w == flag).and_then(|i| words.get(i + 1)).copied();
    if after("-j") != Some("ACCEPT") {
        return None;
    }
    let ports = after("--dport").or_else(|| after("--dports"))?;
    let ports: Vec<u16> = ports.split(',').filter_map(|p| p.parse().ok()).collect();
    let known = ["-A", "INPUT", "-p", "-m", "--dport", "--dports", "-s", "-j", "ACCEPT", "--comment"];
    // a rule with more conditions than these is not a plain open port
    let mut skip = false;
    for word in &words {
        if skip {
            skip = false;
        } else if matches!(*word, "-p" | "-m" | "--dport" | "--dports" | "-s" | "--comment") {
            skip = true;
        } else if !known.contains(word) {
            return None;
        }
    }
    (!ports.is_empty())
        .then(|| (after("-p").unwrap_or("tcp").to_string(), ports, after("-s").unwrap_or("anywhere").to_string()))
}

/// The ports a rules file opens, with what uses each.
pub fn open_ports(rules: &str, seen: &Seen) -> Vec<Open> {
    let mut out = Vec::new();
    for (proto, ports, from) in rules.lines().filter_map(accepted) {
        for port in ports {
            let uses = seen.listening.iter().find(|l| l.proto == proto && l.port == port).map(|l| l.process.clone());
            out.push(Open { proto: proto.clone(), port, from: from.clone(), uses });
        }
    }
    out
}

/// The rules that are not plain open ports, comments or policies: shown, and kept as they are.
pub fn other_rules(rules: &str) -> Vec<&str> {
    rules
        .lines()
        .filter(|line| !line.trim().is_empty() && !line.starts_with('#') && !line.starts_with("-P"))
        .filter(|line| accepted(line).is_none())
        .collect()
}

/// Open a port: a rule before the first rule that refuses everything, or at the end.
pub fn open(rules: &mut String, proto: &str, port: u16, from: Option<&str>) {
    let source = from.map(|from| format!(" -s {from}")).unwrap_or_default();
    let rule = format!("-A INPUT{source} -p {proto} -m {proto} --dport {port} -j ACCEPT");
    let mut lines: Vec<String> = rules.lines().map(str::to_string).collect();
    if lines.contains(&rule) {
        return;
    }
    let closes = |line: &String| matches!(line.as_str(), "-A INPUT -j DROP" | "-A INPUT -j REJECT");
    let at = lines.iter().position(closes).unwrap_or(lines.len());
    lines.insert(at, rule);
    *rules = lines.join("\n") + "\n";
}

/// Close a port: every plain rule that opens only it is taken out. Returns how many.
pub fn close(rules: &mut String, proto: &str, port: u16) -> usize {
    let before = rules.lines().count();
    let kept: Vec<&str> = rules
        .lines()
        .filter(|line| !accepted(line).is_some_and(|(p, ports, _)| p == proto && ports == [port]))
        .collect();
    let removed = before - kept.len();
    *rules = if kept.is_empty() { String::new() } else { kept.join("\n") + "\n" };
    removed
}
