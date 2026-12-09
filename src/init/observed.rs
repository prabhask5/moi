//! What `moi init` writes beyond the lists of [`Found`]: sections of `moi.toml` read off what the
//! machine itself shows — running containers and their compose projects, Traefik's routers, the network
//! card behind the default route, the live firewall chains (ARCHITECTURE.md § Config (Discovery)).
//! Nothing here reads a script, a unit or a cron job, and nothing here changes the machine.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::Found;
use crate::docker::Docker;
use crate::host::Host;

/// Sections of `moi.toml` (the lines under each header, comments included) and the files that go
/// with them.
#[derive(Debug, Clone, Default)]
pub struct Observed {
    /// `[checks.services]` settings written before its probes.
    pub services: Vec<String>,
    /// The `http` and `exec` lists, replacing the commented examples.
    pub probes: Option<Vec<String>>,
    pub edge: Option<Vec<String>>,
    pub heal: Vec<Vec<String>>,
    pub boot: Option<Vec<String>>,
    pub firewall: Option<Vec<String>>,
    /// Files written with the configuration: (path, content, mode).
    pub files: Vec<(PathBuf, Vec<u8>, u32)>,
}

fn quote(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

fn list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|i| quote(i)).collect::<Vec<_>>().join(", "))
}

fn name_of(container: &Value) -> String {
    container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string()
}

/// The HTTP probes that are written to run: one for every app moi knows (`crate::apps`), at the table's
/// port and health address, and one for every other container Traefik routes to, at its first exposed
/// port; with them a probe for every database container. A container that only has a port stays a
/// commented example: that it answers HTTP is a guess.
fn probes(found: &Found, routers: &[crate::traefik::Router], observed: &mut Observed) {
    let routed: BTreeSet<&String> = routers
        .iter()
        .filter_map(|r| match &r.backend {
            crate::traefik::Backend::Container(c) | crate::traefik::Backend::Named(c) => Some(c),
            _ => None,
        })
        .collect();
    let name = |example: &str| example.split('"').nth(1).unwrap_or_default().to_string();
    let http: Vec<(&String, Option<&str>)> = found
        .http_examples
        .iter()
        .map(|e| (e, found.known.get(&name(e)).copied()))
        .filter(|(e, app)| app.is_some() || routed.contains(&name(e)))
        .collect();
    if http.is_empty() {
        return;
    }
    let mut lines = vec![
        "http = [        # an app moi knows, at its own port and health address; another container Traefik routes to, at its first exposed port"
            .to_string(),
    ];
    lines.extend(http.iter().map(|(probe, app)| match app {
        Some(app) => format!("  {probe},        # {app}"),
        None => format!("  {probe},"),
    }));
    lines.push("]".to_string());
    lines.push("exec = [".to_string());
    lines.extend(found.exec_examples.iter().map(|p| format!("  {p},        # a database container")));
    lines.push("]".to_string());
    observed.probes = Some(lines);
}

/// `[checks.edge]`: the public names are Traefik's routers, read on every run.
fn edge(routers: &[crate::traefik::Router], docker: &Docker, containers: &[Value], observed: &mut Observed) {
    let Some(proxy) = containers.iter().find(|c| {
        let image = c["Config"]["Image"].as_str().unwrap_or_default();
        image.split('@').next().unwrap_or_default().split(':').next().unwrap_or_default().rsplit('/').next()
            == Some("traefik")
    }) else {
        return;
    };
    let entrypoints = vec!["web".to_string(), "websecure".to_string()];
    let how = crate::traefik::Derive { entrypoints: &entrypoints, paths: &BTreeMap::new(), exclude: &[] };
    let derived = crate::traefik::public(
        routers,
        &docker.containers(true).unwrap_or_default(),
        &docker.services().unwrap_or_default(),
        &how,
    );
    if derived.urls.is_empty() && derived.paused.is_empty() {
        return;
    }
    observed.edge = Some(vec![
        format!("proxy_container = {}        # the running Traefik", quote(&name_of(proxy))),
        "public_urls = \"traefik\"        # derived from Traefik's routers on every run".to_string(),
    ]);
}

/// Containers that live in another's network namespace lose their network when it restarts: one rule
/// per such group restarts it, waits for it and restarts them, when any of them fails.
fn heal(containers: &[Value], observed: &mut Observed) {
    let by_id: BTreeMap<&str, String> =
        containers.iter().filter_map(|c| Some((c["Id"].as_str()?, name_of(c)))).collect();
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for c in containers {
        let Some(target) = c["HostConfig"]["NetworkMode"].as_str().and_then(|m| m.strip_prefix("container:")) else {
            continue;
        };
        let owner = by_id.get(target).cloned().unwrap_or_else(|| target.to_string());
        groups.entry(owner).or_default().insert(name_of(c));
    }
    // the probes that go to the owner's address fail with it
    let probes: Vec<(String, String)> = observed
        .probes
        .iter()
        .flatten()
        .filter_map(|l| {
            let name = l.split("name = \"").nth(1)?.split('"').next()?;
            let target = l.split("target = \"").nth(1)?.split('"').next()?;
            Some((name.to_string(), target.to_string()))
        })
        .collect();
    for (owner, deps) in groups {
        let mut failing: BTreeSet<String> = deps.clone();
        failing.insert(owner.clone());
        failing.extend(probes.iter().filter(|(_, t)| *t == owner).map(|(n, _)| n.clone()));
        let deps: Vec<String> = deps.into_iter().collect();
        let failing: Vec<String> = failing.into_iter().collect();
        observed.heal.push(vec![
            format!(
                "[[heal]]        # {} {} {owner}'s network: restarted after it",
                deps.join(" and "),
                if deps.len() == 1 { "shares" } else { "share" }
            ),
            format!("name = {}", quote(&format!("{owner}-stack"))),
            format!("when = {{ failing = {} }}", list(&failing)),
            format!(
                "action = {{ restart = {}, wait_healthy = {{ container = {}, timeout = \"2m\" }}, then_restart = {} }}",
                list(std::slice::from_ref(&owner)),
                quote(&owner),
                list(&deps)
            ),
            "cooldown = \"30m\"".to_string(),
        ]);
        // the services check waits for the restart
        if observed.services.is_empty() {
            observed
                .services
                .push("timeout = \"4m\"        # a heal rule waits up to 2m for a container to be healthy".to_string());
        }
    }
}

/// The wired network card the server reaches its router through: a rule resets it when it hangs.
fn network_card(host: &dyn Host, observed: &mut Observed) {
    let routes = host.read_to_string(Path::new("/proc/net/route")).unwrap_or_default();
    // Iface Destination Gateway …: the default route goes to 0.0.0.0
    let interfaces: BTreeSet<&str> = routes
        .lines()
        .skip(1)
        .filter_map(|l| {
            let mut fields = l.split_whitespace();
            let interface = fields.next()?;
            (fields.next()? == "00000000").then_some(interface)
        })
        .collect();
    for interface in interfaces {
        let has = |what: &str| host.exists(Path::new(&format!("/sys/class/net/{interface}/{what}")));
        // a bridge, a VPN or a VLAN has no device of its own; Wi-Fi has no link that could be renegotiated
        if !has("device") || has("wireless") || has("phy80211") {
            continue;
        }
        observed.heal.push(vec![
            format!("[[heal]]        # {interface} is this server's way to the network: reset when its card hangs"),
            format!("name = {}", quote(&format!("{interface}-hang"))),
            format!("when = {{ network_hang = {} }}", quote(interface)),
            format!("action = {{ reset_network = {} }}", quote(interface)),
            format!("report = {}", quote(&format!("[the network card {interface} hung: reset, it sends again]"))),
        ]);
    }
}

/// `[boot]`: the compose projects running now, and the mounts they keep data on.
fn boot(found: &Found, containers: &[Value], observed: &mut Observed) {
    fn project(c: &Value) -> Option<&str> {
        c["Config"]["Labels"]["com.docker.compose.project.working_dir"].as_str()
    }
    let running: BTreeSet<String> = containers
        .iter()
        .filter(|c| c["State"]["Running"] == true)
        .filter_map(|c| project(c).map(str::to_string))
        .collect();
    if running.is_empty() {
        return;
    }
    let mut lines = vec!["compose_up = [        # the compose projects running now".to_string()];
    lines.extend(running.iter().map(|p| format!("  {},", quote(p))));
    lines.push("]".to_string());
    let sources: Vec<&str> = containers
        .iter()
        .filter(|c| project(c).is_some_and(|p| running.contains(p)))
        .flat_map(|c| c["Mounts"].as_array().into_iter().flatten())
        .filter(|m| m["Type"] == "bind")
        .filter_map(|m| m["Source"].as_str())
        .collect();
    let wait: Vec<String> = found
        .mounts
        .iter()
        .filter(|m| *m != "/" && sources.iter().any(|s| crate::backup::under(s, m)))
        .cloned()
        .collect();
    if !wait.is_empty() {
        lines.push(format!("wait_for_mounts = {}        # the stacks keep data there", list(&wait)));
    }
    observed.boot = Some(lines);
}

/// `[firewall]`: the chains that hold rules of the owner's, managed, with the live rules as moi's
/// rules files, rule for rule, so that the first apply changes nothing.
fn firewall(host: &dyn Host, observed: &mut Observed) {
    const OWNED: [&str; 4] = ["INPUT", "OUTPUT", "FORWARD", "DOCKER-USER"];
    // per family and chain: the rules moi takes, and those it cannot (Docker's, in FORWARD)
    let mut taken: Vec<(&str, BTreeMap<String, Vec<String>>)> = Vec::new();
    let mut foreign: BTreeMap<String, String> = BTreeMap::new();
    let mut left_out: Vec<String> = Vec::new();
    for (tool, file) in [("iptables-save", "rules4.txt"), ("ip6tables-save", "rules6.txt")] {
        let raw = crate::snapshot::run_tool(host, tool, &[]).unwrap_or_default();
        let mut table = String::new();
        let mut chains: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for line in raw.lines() {
            if let Some(t) = line.strip_prefix('*') {
                table = t.to_string();
                continue;
            }
            let words: Vec<&str> = line.split_whitespace().collect();
            let (Some(&action), Some(&chain)) = (words.first(), words.get(1)) else { continue };
            if !matches!(action, "-A" | "-I") {
                continue;
            }
            let jump =
                words.iter().position(|w| *w == "-j").and_then(|i| words.get(i + 1)).copied().unwrap_or_default();
            if table == "filter" && OWNED.contains(&chain) {
                // Docker writes into FORWARD only; INPUT, OUTPUT and DOCKER-USER are the owner's, bridge
                // names and all (a DOCKER-USER rule for `br-…` or `docker0` is how containers get out)
                let docker = chain == "FORWARD"
                    && (jump.starts_with("DOCKER") || line.contains("docker0") || line.contains(" br-"));
                if docker {
                    foreign.entry(chain.to_string()).or_insert_with(|| format!("{tool}: `{line}`"));
                    continue;
                }
                // a jump into another tool's chain stays where it is: `moi firewall apply` keeps it
                if !crate::firewall::standard_target(jump) {
                    if !jump.starts_with("f2b-") {
                        left_out.push(format!("{tool}: `{line}` jumps to chain {jump}, which stays as it is"));
                    }
                    continue;
                }
                chains.entry(chain.to_string()).or_default().push(line.to_string());
            } else if !(chain.starts_with("DOCKER")
                || chain.starts_with("f2b-")
                || crate::snapshot::firewall::docker_owned(&table, line))
            {
                left_out.push(format!("{tool}: `{line}` (table {table}, chain {chain})"));
            }
        }
        taken.push((file, chains));
    }
    let chains: Vec<String> = OWNED
        .iter()
        .filter(|c| !foreign.contains_key(**c) && taken.iter().any(|(_, t)| t.contains_key(**c)))
        .map(ToString::to_string)
        .collect();
    if chains.is_empty() {
        return;
    }
    for (file, by_chain) in &taken {
        let rules: Vec<&str> = chains.iter().filter_map(|c| by_chain.get(c)).flatten().map(String::as_str).collect();
        let mut text = rules.join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        observed.files.push((PathBuf::from(format!("/etc/moi/firewall/{file}")), text.into_bytes(), 0o644));
    }
    let mut lines = vec![
        format!("manage = true        # {} hold rules now", chains.join(" and ")),
        format!("chains = {}", list(&chains)),
        "rules_v4 = \"/etc/moi/firewall/rules4.txt\"        # the live rules (iptables-save), so `moi firewall diff` is empty".to_string(),
        "rules_v6 = \"/etc/moi/firewall/rules6.txt\"".to_string(),
    ];
    // a chain Docker writes into is not moi's: flushing it would take Docker's rules with it
    for (chain, example) in &foreign {
        let mine: usize = taken.iter().filter_map(|(_, c)| c.get(chain)).map(Vec::len).sum();
        if mine > 0 {
            lines.push(format!(
                "# not managed: {chain} holds Docker's rules ({example}) and {mine} of yours, which stay where they are"
            ));
        }
    }
    lines.extend(left_out.iter().map(|line| format!("# not managed: {line}")));
    observed.firewall = Some(lines);
}

/// Everything read off the machine for the sections above.
pub fn observe(host: &Arc<dyn Host>, found: &Found) -> Observed {
    let docker = Docker::new(Arc::clone(host));
    let containers = docker.containers_inspect().unwrap_or_default();
    let routers = crate::traefik::routers(host.as_ref(), &docker);
    let mut observed = Observed::default();
    probes(found, &routers, &mut observed);
    edge(&routers, &docker, &containers, &mut observed);
    heal(&containers, &mut observed);
    network_card(host.as_ref(), &mut observed);
    boot(found, &containers, &mut observed);
    firewall(host.as_ref(), &mut observed);
    observed
}
