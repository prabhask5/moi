//! Moving a server from its legacy scripts, cron jobs and units to moi: what replaces what
//! ([`plan`]), and — in the submodules to come — running in the shadow, comparing, switching and
//! going back.
//!
//! Spec: ARCHITECTURE.md § Migration.
//!
//! Nothing here knows a particular server. What is legacy is recognized by what it *does*: a script
//! that pushes to the monitor a moi check reports to, a unit named like a heal rule, a unit that
//! starts compose stacks when `boot.compose_up` does, a unit that loads firewall rules when moi
//! manages the firewall. What cannot be recognized is named in `migrate.remove`.

pub mod compare;
pub mod shadow;
pub mod switch;

use std::collections::BTreeSet;
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::config::Config;
use crate::host::Host;
use crate::state::StateDir;

/// What kind of thing a legacy piece is — which decides how it is switched off and put back.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    /// A file in `/etc/cron.d`: moved away to stop it.
    Cron,
    /// A systemd unit: disabled and stopped.
    Unit,
    /// A script or a configuration file of the legacy setup.
    File,
    /// What the legacy scripts remembered between runs.
    State,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Cron => "cron",
            Kind::Unit => "unit",
            Kind::File => "file",
            Kind::State => "state",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Legacy {
    pub kind: Kind,
    pub path: String,
}

/// One thing that moves from legacy to moi as a whole.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Item {
    /// `resources`, `backup`, `heal:<rule>`, `boot`, `firewall`, `stale`, `serverstate`.
    pub name: String,
    /// The part of moi that takes over.
    pub by: String,
    pub legacy: Vec<Legacy>,
    /// What stays the same across the switch.
    pub keeps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Plan {
    pub items: Vec<Item>,
    /// Things that look like the legacy setup's but that moi does not replace, each with why.
    pub untouched: Vec<(String, String)>,
}

/// A custom unit file with what it runs.
struct Unit {
    path: String,
    name: String,
    exec: Vec<String>,
    wanted_by: Vec<String>,
}

impl Unit {
    fn stem(&self) -> &str {
        self.name.rsplit_once('.').map_or(self.name.as_str(), |(stem, _)| stem)
    }

    /// The script a unit runs, if it runs a file of its own (not just `/usr/bin/docker`), looking past
    /// wrappers such as `flock` and interpreters such as `python3`.
    fn script(&self, host: &dyn Host) -> Option<String> {
        let is_script = |w: &str| host.metadata(Path::new(w)).is_ok_and(|m| m.kind == crate::host::FileKind::File);
        self.exec.iter().find_map(|e| exec_script(e, is_script)).map(str::to_string)
    }

    /// Enabled into a boot target, and not one of the prototype's own units.
    fn boots(&self) -> bool {
        let wanted: Vec<&str> = self.wanted_by.iter().map(String::as_str).collect();
        boots(&wanted) && !is_serverstate(&self.name)
    }
}

/// The script an `ExecStart=` line runs: its first path that `is_script` accepts, looking past
/// wrappers and interpreters (`/usr/bin/flock -n /run/x.lock /opt/scripts/backup.sh`,
/// `/usr/bin/python3 /opt/scripts/guard.py`). Programs of the system (`/usr/bin`, `/bin`, `/usr/sbin`,
/// `/sbin`) are never the script.
pub(crate) fn exec_script(exec: &str, is_script: impl Fn(&str) -> bool) -> Option<&str> {
    exec.split_whitespace()
        .map(|w| w.trim_start_matches(['-', '@', '+', '!']).trim_matches(['"', '\'', ';']))
        .filter(|w| w.starts_with('/'))
        .filter(|w| !["/usr/bin/", "/bin/", "/usr/sbin/", "/sbin/"].iter().any(|d| w.starts_with(d)))
        .find(|w| is_script(w))
}

/// Text that loads firewall rules, not text that only looks at them: a restore, an `nft -f`, or
/// iptables (by name or through a variable, `$ipt -F INPUT`) changing the host's own chains.
pub(crate) fn loads_rules(text: &str) -> bool {
    ["iptables-restore", "ip6tables-restore", "iptables -A", "iptables -I", "nft -f"].iter().any(|w| text.contains(w))
        || (text.contains("iptables")
            && ["-P INPUT", "-F INPUT", "-A INPUT", "-I INPUT", "-F DOCKER-USER", "-A DOCKER-USER", "-I DOCKER-USER"]
                .iter()
                .any(|w| text.contains(w)))
}

/// A unit enabled into a boot target: only such a unit can be what loads the firewall or starts the
/// stacks at boot. A unit run by a timer or by hand cannot.
pub(crate) fn boots(wanted_by: &[&str]) -> bool {
    const TARGETS: [&str; 7] = [
        "multi-user.target",
        "default.target",
        "graphical.target",
        "basic.target",
        "sysinit.target",
        "network.target",
        "network-pre.target",
    ];
    wanted_by.iter().flat_map(|v| v.split_whitespace()).any(|t| TARGETS.contains(&t))
}

/// The value of `Key=` in a unit's text, the last one set.
fn unit_value<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().filter_map(|l| l.trim().strip_prefix(key)?.strip_prefix('=')).map(str::trim).next_back()
}

/// A check that runs once after boot, which `moi verify` after boot (`boot.verify_after`) replaces: its
/// timer fires a while after boot (`OnBootSec`, `OnStartupSec`) and nothing repeats it, and its service
/// says it is a check, by its name or its description. The timer's time after boot, as written.
pub(crate) fn boot_check<'a>(timer: &'a str, service_name: &str, service: &str) -> Option<&'a str> {
    let repeats = ["OnCalendar", "OnUnitActiveSec", "OnUnitInactiveSec", "OnActiveSec"];
    if repeats.iter().any(|key| unit_value(timer, key).is_some()) {
        return None;
    }
    let after = unit_value(timer, "OnBootSec").or_else(|| unit_value(timer, "OnStartupSec"))?;
    let words = format!("{service_name} {}", unit_value(service, "Description").unwrap_or_default()).to_lowercase();
    words.contains("check").then_some(after)
}

/// A probe that one container network reaches a host and port: what a post-boot check does with
/// `docker run --rm --network <net> <image> nc -z [-w <s>] <host> <port>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Reach {
    /// What the script says when it works (`echo "OK   supabase containers reach db"`), else `host:port`.
    pub name: String,
    pub network: String,
    pub image: String,
    pub host: String,
    pub port: u16,
}

/// The reachability probes of a script, one per line that has one.
pub(crate) fn reach_probes(script: &str) -> Vec<Reach> {
    let mut out = Vec::new();
    for line in script.lines() {
        let words: Vec<&str> = line.split_whitespace().map(|w| w.trim_matches(['"', '\'', ';'])).collect();
        let Some(run) = words.windows(2).position(|w| w[0] == "docker" && w[1] == "run") else { continue };
        // the options of `docker run`, then the image, then the command
        let (mut network, mut at) = (None, run + 2);
        while let Some(word) = words.get(at).filter(|w| w.starts_with('-')) {
            if let Some(value) = word.strip_prefix("--network=").or_else(|| word.strip_prefix("--net=")) {
                network = Some(value.to_string());
            } else if matches!(*word, "--network" | "--net") {
                network = words.get(at + 1).map(|w| (*w).to_string());
                at += 1;
            } else if matches!(*word, "-e" | "--env" | "--name" | "-v" | "--volume" | "--entrypoint") {
                at += 1;
            }
            at += 1;
        }
        let (Some(network), Some(image)) = (network, words.get(at)) else { continue };
        let command = &words[at + 1..];
        if command.first() != Some(&"nc") || !command.contains(&"-z") {
            continue;
        }
        // the host and port are the two words that are not options or option values, up to a redirect
        let mut free = Vec::new();
        let mut skip = false;
        for word in &command[1..] {
            if word.starts_with('>') || word.starts_with('&') || word.starts_with('|') || word.starts_with("2>") {
                break;
            }
            if skip {
                skip = false;
            } else if word.starts_with('-') {
                skip = matches!(*word, "-w" | "-W" | "-i" | "-s" | "-p");
            } else {
                free.push(*word);
            }
        }
        let [host, port] = free[..] else { continue };
        let Ok(port) = port.parse::<u16>() else { continue };
        let said = line.split("echo \"OK").nth(1).and_then(|rest| rest.split('"').next()).map(str::trim);
        let name = said.filter(|s| !s.is_empty()).map_or_else(|| format!("{host}:{port}"), str::to_string);
        out.push(Reach { name, network, image: (*image).to_string(), host: host.to_string(), port });
    }
    out
}

/// The prototype's own units are the `serverstate` item and nothing else, whatever its text says
/// (its rebuild code mentions `iptables-restore` and `compose … up`).
pub(crate) fn is_serverstate(unit: &str) -> bool {
    unit.starts_with("serverstate")
}

/// The stack directories a boot command starts: `find /opt/services …` and `for d in /opt/services/*/`.
pub(crate) fn stack_dirs(text: &str) -> Vec<String> {
    let words: Vec<&str> = text.split_whitespace().map(|w| w.trim_matches(['"', '\'', ';'])).collect();
    let mut dirs: Vec<String> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let dir = if *w == "find" {
            words.get(i + 1).filter(|d| d.starts_with('/')).map(|d| d.trim_end_matches('/').to_string())
        } else if w.starts_with('/') && w.contains('*') {
            Some(w.split('*').next().unwrap_or_default().trim_end_matches('/').to_string())
        } else {
            None
        };
        if let Some(dir) = dir.filter(|d| !d.is_empty() && !dirs.contains(d)) {
            dirs.push(dir);
        }
    }
    dirs
}

fn file_name(path: &str) -> &str {
    path.rsplit('/').next().unwrap_or(path)
}

/// `NAME=/path` assignments in a shell script: where it keeps what it remembers, and the files it
/// reads its settings from.
fn assigned_paths(script: &str) -> Vec<String> {
    script
        .lines()
        .filter_map(|line| {
            let (name, value) = line.trim().split_once('=')?;
            let named =
                !name.is_empty() && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_');
            let value = value.split_whitespace().next()?.trim_matches(['"', '\'']);
            (named && value.starts_with('/')).then(|| value.to_string())
        })
        .collect()
}

/// Where a legacy script keeps its own state: its directory under `/var/lib`, a stamp in `/var/tmp`,
/// a settings file under `/root`. Logs stay (other tools read them); so does everything of Docker and moi.
fn state_of(host: &dyn Host, script: &str) -> Vec<Legacy> {
    let mut out = Vec::new();
    for path in assigned_paths(script) {
        let kept = if let Some(rest) = path.strip_prefix("/var/lib/") {
            let top = rest.split('/').next().unwrap_or_default();
            (!["docker", "moi", "incus", ""].contains(&top)).then(|| format!("/var/lib/{top}"))
        } else if path.starts_with("/var/tmp/") || path.starts_with("/root/") {
            Some(path.clone())
        } else {
            None
        };
        if let Some(path) = kept.filter(|p| host.exists(Path::new(p))) {
            out.push(Legacy { kind: Kind::State, path });
        }
    }
    out
}

/// What will be replaced by what. Reads the machine and the last snapshot; changes nothing.
pub fn plan(host: &dyn Host, config: &Config, state: &StateDir) -> Plan {
    let read = |path: &str| host.read_to_string(Path::new(path)).unwrap_or_default();
    let lines = |file: &str| -> Vec<String> {
        host.read_to_string(&state.snapshot().join(file)).unwrap_or_default().lines().map(str::to_string).collect()
    };
    let integrations: Vec<Value> = host
        .read(&state.snapshot().join("monitoring/integrations.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice::<Value>(&raw).ok())
        .and_then(|v| v.as_array().cloned())
        .unwrap_or_default();
    let units: Vec<Unit> = lines("systemd/custom-units.txt")
        .into_iter()
        .filter(|path| !path.ends_with(".conf") && !path.ends_with("/moi.service"))
        .map(|path| {
            let text = read(&path);
            let values = |key: &str| -> Vec<String> {
                text.lines().filter_map(|l| l.trim().strip_prefix(key)).map(str::to_string).collect()
            };
            let (exec, mut wanted_by) = (values("ExecStart="), values("WantedBy="));
            wanted_by.extend(values("RequiredBy="));
            Unit { name: file_name(&path).to_string(), path, exec, wanted_by }
        })
        .collect();
    let script_dirs: Vec<&str> = config.capture.script_dirs.iter().map(String::as_str).collect();
    let in_script_dir = |path: &str| script_dirs.iter().any(|dir| crate::backup::under(path, dir));

    let mut items: Vec<Item> = Vec::new();
    let mut claimed: BTreeSet<String> = BTreeSet::new();
    let add = |items: &mut Vec<Item>,
               claimed: &mut BTreeSet<String>,
               name: &str,
               by: String,
               mut legacy: Vec<Legacy>,
               keeps: Vec<String>| {
        legacy.retain(|l| claimed.insert(l.path.clone()));
        legacy.sort();
        if !legacy.is_empty() {
            items.push(Item { name: name.to_string(), by, legacy, keeps });
        }
    };
    // every unit of a family: `x.service` with its `x.timer` and `x.path`
    let family = |stem: &str| -> Vec<Legacy> {
        units.iter().filter(|u| u.stem() == stem).map(|u| Legacy { kind: Kind::Unit, path: u.path.clone() }).collect()
    };
    let with_script = |unit: &Unit, legacy: &mut Vec<Legacy>| -> String {
        let script = unit.script(host).unwrap_or_default();
        if !script.is_empty() {
            legacy.push(Legacy { kind: Kind::File, path: script.clone() });
        }
        script
    };

    // ---- heal rules: a unit named like the rule did its job before
    for rule in &config.heal {
        let mut legacy = family(&rule.name);
        for unit in units.iter().filter(|u| u.stem() == rule.name) {
            with_script(unit, &mut legacy);
        }
        add(
            &mut items,
            &mut claimed,
            &format!("heal:{}", rule.name),
            format!("heal rule {}", rule.name),
            legacy,
            Vec::new(),
        );
    }

    // ---- stacks started at boot
    if !config.boot.compose_up.is_empty() {
        let mut legacy = Vec::new();
        for unit in units.iter().filter(|u| u.boots()) {
            let script = unit.script(host).unwrap_or_default();
            // `compose … up` on one line: options may stand between the two words
            let starts = |text: &str| {
                text.lines().any(|line| {
                    let words: Vec<&str> = line.split_whitespace().collect();
                    words
                        .iter()
                        .position(|w| *w == "compose" || w.ends_with("docker-compose"))
                        .is_some_and(|at| words[at + 1..].contains(&"up"))
                })
            };
            if unit.exec.iter().any(|e| starts(e)) || (!script.is_empty() && starts(&read(&script))) {
                legacy.extend(family(unit.stem()));
                with_script(unit, &mut legacy);
            }
        }
        add(&mut items, &mut claimed, "boot", "boot.compose_up".to_string(), legacy, Vec::new());
    }

    // ---- the firewall
    if config.firewall.manage {
        let mut legacy = Vec::new();
        let mut keeps = Vec::new();
        for unit in units.iter().filter(|u| u.boots()) {
            let script = unit.script(host).unwrap_or_default();
            let script_text = if script.is_empty() { String::new() } else { read(&script) };
            // loading rules at boot, not looking at them (a health check may list the chains)
            if unit.exec.iter().any(|e| loads_rules(e)) || loads_rules(&script_text) {
                legacy.extend(family(unit.stem()));
                with_script(unit, &mut legacy);
                // the rules files it is given, or that its script names under /etc
                let words = unit
                    .exec
                    .iter()
                    .flat_map(|e| e.split_whitespace().skip(1))
                    .chain(script_text.split_whitespace().filter(|w| w.starts_with("/etc/")));
                for argument in words {
                    let argument = argument.trim_matches(['"', '\'', ';']);
                    let file = host.metadata(Path::new(argument)).is_ok_and(|m| m.kind == crate::host::FileKind::File);
                    if argument.starts_with('/') && argument != script && file {
                        legacy.push(Legacy { kind: Kind::File, path: argument.to_string() });
                    }
                }
            }
        }
        if !legacy.is_empty() {
            keeps.push(format!("the rules, now in {} and {}", config.firewall.rules_v4, config.firewall.rules_v6));
        }
        add(&mut items, &mut claimed, "firewall", "firewall".to_string(), legacy, keeps);
    }

    // ---- a check that runs once after boot: `moi verify` after boot (boot.verify_after)
    {
        let mut legacy = Vec::new();
        let mut keeps = Vec::new();
        for timer in units.iter().filter(|u| u.name.ends_with(".timer")) {
            let service = format!("{}.service", timer.stem());
            let Some(unit) = units.iter().find(|u| u.name == service) else { continue };
            if boot_check(&read(&timer.path), &service, &read(&unit.path)).is_none() {
                continue;
            }
            legacy.extend(family(timer.stem()));
            let script = with_script(unit, &mut legacy);
            // where it wrote its results: kept, like every log
            let text = if script.is_empty() { String::new() } else { read(&script) };
            keeps.extend(
                text.split_whitespace()
                    .map(|w| w.trim_matches(['"', '\'', ')', '(', ';']))
                    .filter(|w| w.starts_with("/var/log/"))
                    .map(|log| format!("its log {log}")),
            );
        }
        keeps.sort();
        keeps.dedup();
        let by = if config.boot.reach.is_empty() {
            "boot.verify_after".to_string()
        } else {
            format!(
                "boot.verify_after + {} boot.reach probe{}",
                config.boot.reach.len(),
                if config.boot.reach.len() == 1 { "" } else { "s" }
            )
        };
        add(&mut items, &mut claimed, "verify", by, legacy, keeps);
    }

    // ---- checks and the backup: the scripts that feed their monitors
    let feeders = feeders(host, config, state);
    let checks = crate::checks::enabled(config);
    for feeder in &feeders {
        let name = feeder.owner.strip_prefix("check:").unwrap_or(&feeder.owner).to_string();
        let mut legacy = vec![Legacy { kind: Kind::File, path: feeder.file.clone() }];
        let text = read(&feeder.file);
        // scripts of the same directory that only this one calls go with it
        let dir = feeder.file.rsplit_once('/').map_or("", |(dir, _)| dir);
        let mut scripts = vec![text.clone()];
        for other in host.read_dir(Path::new(dir)).unwrap_or_default() {
            let path = format!("{dir}/{other}");
            let called_elsewhere = integrations.iter().any(|i| i["file"] == path.as_str())
                || units.iter().any(|u| u.exec.iter().any(|e| e.contains(&path)));
            if path != feeder.file
                && text.contains(&path)
                && !called_elsewhere
                && host.metadata(Path::new(&path)).is_ok_and(|m| m.kind == crate::host::FileKind::File)
            {
                legacy.push(Legacy { kind: Kind::File, path: path.clone() });
                scripts.push(read(&path));
            }
        }
        for script in &scripts {
            legacy.extend(state_of(host, script));
        }
        // what starts it
        let callers = integrations
            .iter()
            .find(|i| i["file"] == feeder.file.as_str())
            .map(|i| i["called_by"].clone())
            .unwrap_or_default();
        for caller in callers.as_array().into_iter().flatten().filter_map(Value::as_str) {
            let path = caller.split(": ").next().unwrap_or_default();
            if path.starts_with("/etc/cron.d/") {
                legacy.push(Legacy { kind: Kind::Cron, path: path.to_string() });
            } else if let Some(unit) = units.iter().find(|u| u.path == path) {
                legacy.extend(family(unit.stem()));
            }
        }
        let (by, mut keeps) = if name == "backup" {
            let mut keeps = Vec::new();
            if config.backup.offsite.enabled {
                keeps.push("the off-site repository, its password and its snapshots".to_string());
            }
            (if config.backup.offsite.enabled { "backup + backup.offsite" } else { "backup" }.to_string(), keeps)
        } else {
            let mut by = format!("checks.{name}");
            let keeps = Vec::new();
            if name == "services" {
                if config.checks.edge.enabled {
                    by.push_str(" + checks.edge");
                }
                let triggered = config
                    .heal
                    .iter()
                    .filter(|h| !claimed.iter().any(|c| file_name(c).starts_with(&format!("{}.", h.name))))
                    .count();
                if triggered > 0 {
                    by.push_str(&format!(" + {triggered} heal rule{}", if triggered == 1 { "" } else { "s" }));
                }
            }
            (by, keeps)
        };
        let monitor = if name == "backup" {
            config.checks.backup.monitor.clone()
        } else {
            checks.iter().find(|c| c.name() == name).and_then(|c| c.monitor(config))
        };
        let tail: String = feeder.token.chars().rev().take(4).collect::<Vec<_>>().into_iter().rev().collect();
        keeps.insert(0, format!("push token …{tail}{}", monitor.map(|m| format!(" of \"{m}\"")).unwrap_or_default()));
        add(&mut items, &mut claimed, &name, by, legacy, keeps);
    }

    // ---- copies nothing calls, and what the owner named
    let mut stale: Vec<Legacy> = integrations
        .iter()
        .filter(|i| i["stale_copy"] == true)
        .filter_map(|i| i["file"].as_str())
        .map(|path| Legacy { kind: Kind::File, path: path.to_string() })
        .collect();
    stale.extend(
        config
            .migrate
            .remove
            .iter()
            .filter(|p| host.exists(Path::new(p)))
            .map(|path| Legacy { kind: Kind::File, path: path.clone() }),
    );
    add(
        &mut items,
        &mut claimed,
        "stale",
        "nothing (stale copies and what `migrate.remove` names)".to_string(),
        stale,
        Vec::new(),
    );

    // ---- the prototype this tool grew out of
    let serverstate: Vec<Legacy> = [
        (Kind::State, "/var/lib/serverstate"),
        (Kind::File, "/etc/serverstate.conf"),
        (Kind::File, "/usr/local/lib/serverstate"),
        (Kind::File, "/usr/local/sbin/serverstate"),
        (Kind::File, "/usr/local/bin/serverstate"),
    ]
    .into_iter()
    .filter(|(_, path)| host.exists(Path::new(path)))
    .map(|(kind, path)| Legacy { kind, path: path.to_string() })
    .chain(
        units
            .iter()
            .filter(|u| u.name.starts_with("serverstate-"))
            .map(|u| Legacy { kind: Kind::Unit, path: u.path.clone() }),
    )
    .collect();
    let keeps = vec!["its history and NOTES.md, imported into moi's state".to_string()];
    add(
        &mut items,
        &mut claimed,
        "serverstate",
        "moi's state (snapshot, history, context)".to_string(),
        serverstate,
        keeps,
    );

    // ---- what looks like the legacy setup's and stays
    let mut untouched: Vec<(String, String)> = Vec::new();
    for unit in units.iter().filter(|u| !claimed.contains(&u.path)) {
        untouched.push((unit.path.clone(), "a unit moi has no replacement for".to_string()));
    }
    for name in host.read_dir(Path::new("/etc/cron.d")).unwrap_or_default() {
        let path = format!("/etc/cron.d/{name}");
        let runs_script = read(&path).split_whitespace().any(&in_script_dir);
        if !claimed.contains(&path) && runs_script {
            untouched.push((path, "a cron job moi has no replacement for".to_string()));
        }
    }
    for integration in integrations.iter().filter(|i| i["kind"] == "uptime-kuma-push") {
        if let Some(container) = integration["container"].as_str() {
            untouched.push((format!("container {container}"), "pushes to a monitor of its own".to_string()));
        }
    }
    for dir in &script_dirs {
        for name in host.read_dir(Path::new(dir)).unwrap_or_default() {
            let path = format!("{}/{name}", dir.trim_end_matches('/'));
            let is_file = host.metadata(Path::new(&path)).is_ok_and(|m| m.kind == crate::host::FileKind::File);
            if is_file && !claimed.contains(&path) && lines("scripts/referenced.txt").contains(&path) {
                untouched.push((path, "a script something still calls".to_string()));
            }
        }
    }
    untouched.sort();
    untouched.dedup();
    Plan { items, untouched }
}

/// The plan as people read it.
/// The plan with what this migration already did to the server: an item that was switched is not seen
/// in a snapshot taken since (its cron file is gone, so no script looks called), and one rolled back is
/// not seen until the next snapshot. Every item `switch` touched is remembered until `finish`, so that
/// `rollback`, a second `switch` and `finish` find it; its legacy pieces are the ones seen now and then.
pub fn under_way(mut plan: Plan, db: &crate::state::db::Db) -> Plan {
    let order = shadow::items(db);
    for name in order.iter().chain(&shadow::switched(db)) {
        let Some(remembered) =
            db.setting(&switch::remembered_key(name)).and_then(|v| serde_json::from_str::<Item>(&v).ok())
        else {
            continue;
        };
        match plan.items.iter_mut().find(|i| &i.name == name) {
            Some(item) => {
                for legacy in remembered.legacy {
                    if !item.legacy.contains(&legacy) {
                        item.legacy.push(legacy);
                    }
                }
                item.legacy.sort();
            }
            None => plan.items.push(remembered),
        }
    }
    // in the order the migration began with; what it did not have keeps its place at the end
    plan.items.sort_by_key(|i| order.iter().position(|o| o == &i.name).unwrap_or(usize::MAX));
    plan
}

pub fn render(plan: &Plan) -> String {
    let mut out = String::new();
    if plan.items.is_empty() {
        out.push_str("nothing to migrate: no legacy script, cron job or unit does what moi is configured to do\n");
    }
    for item in &plan.items {
        out.push_str(&format!("{}  →  {}\n", item.name, item.by));
        for legacy in &item.legacy {
            out.push_str(&format!("  {:<6} {}\n", legacy.kind.as_str(), legacy.path));
        }
        for keep in &item.keeps {
            out.push_str(&format!("  keeps  {keep}\n"));
        }
        out.push('\n');
    }
    if !plan.untouched.is_empty() {
        out.push_str("untouched\n");
        for (what, why) in &plan.untouched {
            out.push_str(&format!("  {what} — {why}\n"));
        }
    }
    out
}

/// A legacy script that pushes to a Kuma monitor and that a moi check replaces: what the comparison
/// and the switch read the old messages by.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Feeder {
    pub owner: String,
    pub token: String,
    pub file: String,
}

/// The legacy feeders among the push integrations the last snapshot found: a script named like the
/// check or like `<check>-check` (`resource-check.sh` for `resources`). Stale copies and scripts nothing calls do not count.
pub fn feeders(host: &dyn Host, config: &Config, state: &StateDir) -> Vec<Feeder> {
    let file = state.snapshot().join("monitoring/integrations.json");
    let found: serde_json::Value =
        host.read(&file).ok().and_then(|raw| serde_json::from_slice(&raw).ok()).unwrap_or_default();
    let mut names: Vec<(String, String)> = Vec::new();
    for check in crate::checks::enabled(config) {
        let name = check.name();
        names.push((format!("{name}-check"), format!("check:{name}")));
        names.push((format!("{}-check", name.trim_end_matches('s')), format!("check:{name}")));
        names.push((name.clone(), format!("check:{name}")));
    }
    if config.checks.backup.monitor.is_some() {
        names.push(("backup".to_string(), "check:backup".to_string()));
    }
    let mut out: Vec<Feeder> = Vec::new();
    for item in found.as_array().into_iter().flatten() {
        let live = item["kind"] == "uptime-kuma-push"
            && item["stale_copy"] != true
            && item["called_by"].as_array().is_some_and(|c| !c.is_empty());
        let (Some(path), Some(token)) = (item["file"].as_str(), item["token"].as_str()) else { continue };
        let stem = path.rsplit('/').next().unwrap_or(path).split('.').next().unwrap_or_default();
        if let Some((_, owner)) = names.iter().find(|(name, _)| live && name == stem)
            && !out.iter().any(|f| f.owner == *owner)
        {
            out.push(Feeder { owner: owner.clone(), token: token.to_string(), file: path.to_string() });
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::{Reach, boot_check, boots, exec_script, is_serverstate, loads_rules, reach_probes, stack_dirs};

    #[test]
    fn the_script_behind_wrappers_and_interpreters() {
        let script = |w: &str| w.starts_with("/opt/scripts/") || w == "/usr/local/sbin/host-firewall";
        assert_eq!(
            exec_script("/usr/bin/flock -n /run/server-backup.lock /opt/scripts/backup.sh", script),
            Some("/opt/scripts/backup.sh")
        );
        assert_eq!(exec_script("/usr/bin/python3 /opt/scripts/guard.py", script), Some("/opt/scripts/guard.py"));
        assert_eq!(exec_script("-/usr/local/sbin/host-firewall", script), Some("/usr/local/sbin/host-firewall"));
        assert_eq!(exec_script("/usr/bin/docker compose up -d", script), None);
    }

    #[test]
    fn loading_rules_is_not_looking_at_them() {
        assert!(loads_rules("$ipt -F INPUT\napply iptables /etc/host-firewall/rules4.txt"));
        assert!(loads_rules("iptables-restore < /etc/iptables/rules.v4"));
        assert!(!loads_rules("iptables -S DOCKER-USER | grep -q DROP"));
    }

    #[test]
    fn boot_targets_and_the_prototype() {
        assert!(boots(&["multi-user.target"]));
        assert!(!boots(&["timers.target"]));
        assert!(!boots(&[]));
        assert!(is_serverstate("serverstate-watch.service"));
        assert!(!is_serverstate("host-firewall.service"));
    }

    #[test]
    fn stack_directories_of_a_loop() {
        let inline =
            "bash -c 'find /opt/services -type f -print0 | while read f; do cd \"$dir\" && docker compose up -d; done'";
        assert_eq!(stack_dirs(inline), ["/opt/services"]);
        assert_eq!(
            stack_dirs("for d in /opt/services/*/; do (cd $d && docker compose up -d); done"),
            ["/opt/services"]
        );
    }

    #[test]
    fn a_check_that_runs_once_after_boot_is_one_moi_verify_replaces() {
        let timer = "[Timer]\nOnBootSec=4min\n[Install]\nWantedBy=timers.target\n";
        let service = "[Unit]\nDescription=Homelab post-boot self-check\n[Service]\nType=oneshot\n";
        assert_eq!(boot_check(timer, "homelab-selfcheck.service", service), Some("4min"));
        assert_eq!(boot_check(timer, "x.service", "Description=Post-boot self-check\n"), Some("4min"));
        // repeated, or not a check: something else
        assert_eq!(boot_check("OnBootSec=5min\nOnUnitActiveSec=1h\n", "x-check.service", ""), None);
        assert_eq!(boot_check(timer, "warm-cache.service", "Description=Warm the cache\n"), None);
        assert_eq!(boot_check("OnCalendar=daily\n", "disk-check.service", ""), None);
    }

    #[test]
    fn reachability_probes_are_read_from_docker_run_nc_lines() {
        let script = "if docker run --rm --network supabase_default busybox nc -z -w 3 db 5432 >/dev/null 2>&1; then echo \"OK   supabase containers reach db\"; else echo \"FAIL\"; fi\n\
                      docker run --rm --net=dokploy-network alpine:3 nc -zv supabase-pooler 5432\n\
                      docker run --rm busybox nc -z db 5432\n\
                      docker run --rm --network x busybox wget -q -O- http://y\n";
        let probes = reach_probes(script);
        assert_eq!(probes.len(), 1, "{probes:?}");
        assert_eq!(
            probes[0],
            Reach {
                name: "supabase containers reach db".to_string(),
                network: "supabase_default".to_string(),
                image: "busybox".to_string(),
                host: "db".to_string(),
                port: 5432,
            }
        );
        // `-zv` is not `-z`: only the exact flag counts, so the second line is not read
    }
}
