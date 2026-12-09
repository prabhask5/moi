//! Adoption: what the server runs today, read off the machine and written as configuration, each value
//! with where it came from (ARCHITECTURE.md § Config (Adopting a legacy setup)).
//!
//! Each source is a function of the host that returns sections of `moi.toml` and the decisions it could
//! not take. Observed state (Docker, systemd, Kuma's database, the live firewall, Traefik) is trusted
//! before what the legacy scripts say; where the two disagree the observed value is written and a
//! `decide:` line names both. Nothing here changes the machine: it only reads.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use super::Found;
use crate::docker::Docker;
use crate::host::{FileKind, Host};
use crate::monitors::inventory::{self, Inventory};

/// Where legacy scripts live (the default of `capture.script_dirs` without the per-user glob).
const SCRIPT_DIRS: [&str; 4] = ["/usr/local/bin", "/usr/local/sbin", "/opt/scripts", "/root/bin"];
const UNIT_DIR: &str = "/etc/systemd/system";
/// Scripts larger than this are not scripts.
const SCRIPT_LIMIT: u64 = 512 * 1024;
pub const HOOK_DIR: &str = "/etc/moi/hooks";

/// What adoption found: sections of `moi.toml` (each a header and its lines, comments included), the
/// files that go with them, and what the owner has to decide.
#[derive(Debug, Clone, Default)]
pub struct Adoption {
    /// `[checks.resources]`, `[checks.storage]`: lines added to the section init writes anyway.
    pub resources: Vec<String>,
    pub storage: Vec<String>,
    /// The disks with their temperature limit: replaces init's own list.
    pub disks: Vec<String>,
    /// `[checks.services]` body, replacing the commented examples.
    pub services: Option<Vec<String>>,
    pub edge: Option<Vec<String>>,
    pub backup_monitor: Option<String>,
    pub heal: Vec<Vec<String>>,
    pub boot: Option<Vec<String>>,
    pub firewall: Option<Vec<String>>,
    pub backup: Option<Vec<String>>,
    pub kuma: Option<Vec<String>>,
    pub devbox: Vec<String>,
    /// Files written with the configuration: (path, content, mode).
    pub files: Vec<(PathBuf, Vec<u8>, u32)>,
    /// What init could not decide, one line each.
    pub decide: Vec<String>,
    /// A legacy piece was adopted (`migrate plan` will find something).
    pub legacy: bool,
    /// The Kuma URL written, for logging in.
    pub kuma_url: Option<String>,
    /// The username of a Kuma login that was entered and works: it and the reference to the password are
    /// written live.
    pub kuma_login: Option<String>,
}

/// A script of the legacy setup.
#[derive(Debug, Clone)]
struct Script {
    path: String,
    text: String,
}

/// A unit file under `/etc/systemd/system`.
#[derive(Debug, Clone)]
struct Unit {
    name: String,
    keys: Vec<(String, String)>,
}

impl Unit {
    fn get(&self, key: &str) -> Option<&str> {
        self.keys.iter().find(|(k, _)| k == key).map(|(_, v)| v.as_str())
    }

    fn all(&self, key: &str) -> Vec<&str> {
        self.keys.iter().filter(|(k, _)| k == key).map(|(_, v)| v.as_str()).collect()
    }

    fn stem(&self) -> &str {
        self.name.rsplit_once('.').map_or(self.name.as_str(), |(stem, _)| stem)
    }

    fn kind(&self) -> &str {
        self.name.rsplit_once('.').map_or("", |(_, kind)| kind)
    }

    /// Enabled into a boot target, and not one of the prototype's own units (`migrate::boots`).
    fn boots(&self) -> bool {
        let mut wanted = self.all("WantedBy");
        wanted.extend(self.all("RequiredBy"));
        crate::migrate::boots(&wanted) && !crate::migrate::is_serverstate(&self.name)
    }
}

/// What calls a script.
#[derive(Debug, Clone)]
enum Caller {
    Cron(String),
    Unit(String),
}

/// The legacy setup as files.
struct Legacy {
    scripts: Vec<Script>,
    units: Vec<Unit>,
    /// `(file, line)` of every cron job.
    cron: Vec<(String, String)>,
}

impl Legacy {
    fn read(host: &dyn Host) -> Self {
        let text = |path: &Path| -> Option<String> {
            let md = host.metadata(path).ok()?;
            (md.kind == FileKind::File && md.size < SCRIPT_LIMIT).then(|| host.read_to_string(path).ok())?
        };
        let mut scripts = Vec::new();
        for dir in SCRIPT_DIRS {
            let mut names = host.read_dir(Path::new(dir)).unwrap_or_default();
            names.sort();
            for name in names {
                let path = Path::new(dir).join(&name);
                if let Some(text) = text(&path).filter(|t| t.starts_with("#!")) {
                    scripts.push(Script { path: path.display().to_string(), text });
                }
            }
        }
        let mut units = Vec::new();
        let mut names = host.read_dir(Path::new(UNIT_DIR)).unwrap_or_default();
        names.sort();
        for name in
            names.into_iter().filter(|n| n.ends_with(".service") || n.ends_with(".timer") || n.ends_with(".path"))
        {
            if name == "moi.service" {
                continue;
            }
            let Some(content) = text(&Path::new(UNIT_DIR).join(&name)) else { continue };
            let keys = content
                .lines()
                .map(str::trim)
                .filter(|l| !l.starts_with('#') && !l.starts_with('['))
                .filter_map(|l| l.split_once('='))
                .map(|(k, v)| (k.trim().to_string(), v.trim().to_string()))
                .collect();
            units.push(Unit { name, keys });
        }
        let mut cron = Vec::new();
        let mut files = vec!["/etc/crontab".to_string()];
        let mut names = host.read_dir(Path::new("/etc/cron.d")).unwrap_or_default();
        names.sort();
        files.extend(names.into_iter().map(|n| format!("/etc/cron.d/{n}")));
        for file in files {
            for line in text(Path::new(&file)).unwrap_or_default().lines() {
                let line = line.trim();
                if !line.is_empty() && !line.starts_with('#') && !line.contains('=') {
                    cron.push((file.clone(), line.to_string()));
                }
            }
        }
        Self { scripts, units, cron }
    }

    fn script(&self, path: &str) -> Option<&Script> {
        self.scripts.iter().find(|s| s.path == path)
    }

    /// The script a service runs, looking past wrappers and interpreters (`flock … backup.sh`,
    /// `python3 guard.py`): `migrate::exec_script`.
    fn runs(&self, unit: &Unit) -> Option<&Script> {
        unit.all("ExecStart")
            .into_iter()
            .find_map(|e| crate::migrate::exec_script(e, |w| self.script(w).is_some()))
            .and_then(|path| self.script(path))
    }

    fn unit(&self, name: &str) -> Option<&Unit> {
        self.units.iter().find(|u| u.name == name)
    }

    /// Who starts a script: cron jobs naming it, services whose `ExecStart` runs it.
    fn callers(&self, path: &str) -> Vec<Caller> {
        let mut out: Vec<Caller> = self
            .cron
            .iter()
            .filter(|(_, line)| line.split_whitespace().any(|w| w == path))
            .map(|(_, line)| Caller::Cron(line.clone()))
            .collect();
        out.extend(
            self.units
                .iter()
                .filter(|u| u.kind() == "service" && self.runs(u).is_some_and(|s| s.path == path))
                .map(|u| Caller::Unit(u.name.clone())),
        );
        out
    }

    /// The timer of a service (`x.timer` for `x.service`).
    fn timer_of(&self, service: &str) -> Option<&Unit> {
        let stem = service.strip_suffix(".service")?;
        self.unit(&format!("{stem}.timer"))
    }

    /// Scripts that a script calls by their path (offsite-backup.sh from backup.sh).
    fn called_by<'a>(&'a self, script: &Script) -> Vec<&'a Script> {
        self.scripts.iter().filter(|s| s.path != script.path && script.text.contains(&s.path)).collect()
    }
}

// ---------------------------------------------------------------------------------------- shell

/// `NAME=value` in a shell script, the first assignment (quotes removed). Not an array.
fn var(text: &str, name: &str) -> Option<String> {
    for line in text.lines() {
        for part in line.trim().split("; ") {
            let Some(value) = part.trim().strip_prefix(name).and_then(|r| r.strip_prefix('=')) else { continue };
            if value.starts_with('(') {
                return None;
            }
            let value = match value.chars().next() {
                Some(q @ ('"' | '\'')) => value[1..].split(q).next().unwrap_or_default().to_string(),
                _ => value
                    .split(|c: char| c.is_whitespace() || c == ';' || c == '#')
                    .next()
                    .unwrap_or_default()
                    .to_string(),
            };
            return Some(value);
        }
    }
    None
}

/// Every `NAME=value` assignment, for expanding `$NAME` in texts.
fn vars(text: &str) -> BTreeMap<String, String> {
    let mut out = BTreeMap::new();
    for line in text.lines() {
        for part in line.trim().split("; ") {
            let Some((name, _)) = part.trim().split_once('=') else { continue };
            if !name.is_empty()
                && name.chars().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_')
                && let Some(value) = var(part.trim(), name)
            {
                out.entry(name.to_string()).or_insert(value);
            }
        }
    }
    out
}

/// `NAME=( … )` in a shell script: its items, quoted or bare, comments left out.
fn array(text: &str, name: &str) -> Vec<String> {
    let start = format!("{name}=(");
    let mut out = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let mut rest = line.trim();
        if !inside {
            let Some(after) = rest.strip_prefix(&start) else { continue };
            inside = true;
            rest = after;
        }
        let mut chars = rest.chars().peekable();
        let mut word = String::new();
        let mut done = false;
        while let Some(c) = chars.next() {
            match c {
                '"' | '\'' => {
                    // `\"` inside double quotes is a quote of the text
                    let mut quoted = String::new();
                    while let Some(x) = chars.next() {
                        match x {
                            '\\' if c == '"' => quoted.extend(chars.next()),
                            x if x == c => break,
                            x => quoted.push(x),
                        }
                    }
                    out.push(quoted);
                }
                '#' if word.is_empty() => break,
                ')' => {
                    done = true;
                    break;
                }
                c if c.is_whitespace() => {
                    if !word.is_empty() {
                        out.push(std::mem::take(&mut word));
                    }
                }
                c => word.push(c),
            }
        }
        if !word.is_empty() {
            out.push(word);
        }
        if done {
            break;
        }
    }
    out
}

/// `$NAME` and `${NAME}` replaced by what the script assigned.
fn expand(text: &str, vars: &BTreeMap<String, String>) -> String {
    let mut out = text.to_string();
    for (name, value) in vars.iter().rev() {
        out = out.replace(&format!("${{{name}}}"), value).replace(&format!("${name}"), value);
    }
    out
}

/// The texts a script adds to its message after a line containing `needle`: `bad+="…"`, in order.
fn reports_after(text: &str, needle: &str) -> Vec<String> {
    let vars = vars(text);
    let mut out = Vec::new();
    let mut seen = false;
    for line in text.lines() {
        if !seen {
            seen = line.contains(needle) && !line.trim_start().starts_with('#');
            continue;
        }
        if let Some(i) = line.find("bad+=\"") {
            let rest = &line[i + 6..];
            let end = rest.find('"').unwrap_or(rest.len());
            out.push(expand(rest[..end].trim_end(), &vars));
            if out.len() == 2 {
                break;
            }
        }
    }
    out
}

/// A seconds count as moi writes durations (`1800` → `30m`).
fn duration(seconds: u64) -> String {
    match seconds {
        s if s > 0 && s % 86_400 == 0 => format!("{}d", s / 86_400),
        s if s > 0 && s % 3600 == 0 => format!("{}h", s / 3600),
        s if s > 0 && s % 60 == 0 => format!("{}m", s / 60),
        s => format!("{s}s"),
    }
}

/// A systemd time span (`4min`, `90s`, `1h 30min`) in seconds.
fn systemd_seconds(span: &str) -> Option<u64> {
    let mut total = 0;
    for part in span.split_whitespace() {
        let digits: String = part.chars().take_while(char::is_ascii_digit).collect();
        let n: u64 = digits.parse().ok()?;
        total += n * match &part[digits.len()..] {
            "" | "s" | "sec" => 1,
            "m" | "min" => 60,
            "h" | "hr" => 3600,
            "d" => 86_400,
            _ => return None,
        };
    }
    Some(total)
}

fn quote(text: &str) -> String {
    toml::Value::String(text.to_string()).to_string()
}

fn list(items: &[String]) -> String {
    format!("[{}]", items.iter().map(|i| quote(i)).collect::<Vec<_>>().join(", "))
}

fn tail(token: &str) -> String {
    let chars: Vec<char> = token.chars().collect();
    chars[chars.len().saturating_sub(4)..].iter().collect()
}

// ---------------------------------------------------------------------------------------- sources

/// A legacy script that pushes to Kuma, and what it does.
#[derive(Debug, Clone)]
struct Pusher {
    path: String,
    token: String,
    base: String,
    /// `resources`, `storage`, `services`, `backup`, or unknown.
    role: Option<&'static str>,
    callers: Vec<Caller>,
}

/// What a pushing script does: its name first (the legacy-parity scripts), then the commands it runs.
fn role(script: &Script, legacy: &Legacy) -> Option<&'static str> {
    let stem = script.path.rsplit('/').next().unwrap_or_default().split('.').next().unwrap_or_default();
    let by_name = match stem {
        "resource-check" | "resources-check" | "resources" => Some("resources"),
        "storage-check" | "storage" => Some("storage"),
        "service-check" | "services-check" | "services" => Some("services"),
        "backup" | "server-backup" => Some("backup"),
        _ => None,
    };
    if by_name.is_some() {
        return by_name;
    }
    let text: String = std::iter::once(script.text.as_str())
        .chain(legacy.called_by(script).iter().map(|s| s.text.as_str()))
        .collect::<Vec<_>>()
        .join("\n");
    if text.contains("restic ") {
        Some("backup")
    } else if text.contains("smartctl") || text.contains("df -") {
        Some("storage")
    } else if text.contains("docker ps") || text.contains("docker inspect") {
        Some("services")
    } else if ["/proc/loadavg", "/proc/meminfo", "sensors"].iter().any(|w| text.contains(w)) {
        Some("resources")
    } else {
        None
    }
}

fn pushers(legacy: &Legacy) -> Vec<Pusher> {
    let mut out = Vec::new();
    for script in &legacy.scripts {
        let stale = [".bak", ".old", ".orig", "~"].iter().any(|s| script.path.ends_with(s));
        let callers = legacy.callers(&script.path);
        if stale || callers.is_empty() {
            continue;
        }
        let Some(e) = crate::snapshot::endpoints(&script.text).into_iter().find(|e| e.kind == "uptime-kuma-push")
        else {
            continue;
        };
        out.push(Pusher {
            path: script.path.clone(),
            token: e.token,
            base: e.base,
            role: role(script, legacy),
            callers,
        });
    }
    out
}

/// The tag a job logs under: `systemd-cat -t X` or `logger -t X` in its cron line, a unit's
/// `SyslogIdentifier`.
fn journal_tag(pusher: &Pusher, legacy: &Legacy) -> Option<String> {
    for caller in &pusher.callers {
        match caller {
            Caller::Cron(line) => {
                let words: Vec<&str> = line.split_whitespace().collect();
                if let Some(i) = words.windows(2).position(|w| {
                    (w[0] == "-t") && words.iter().any(|x| *x == "systemd-cat" || *x == "logger") && !w[1].is_empty()
                }) {
                    return Some(words[i + 1].to_string());
                }
            }
            Caller::Unit(name) => {
                if let Some(tag) = legacy.unit(name).and_then(|u| u.get("SyslogIdentifier")) {
                    return Some(tag.to_string());
                }
            }
        }
    }
    None
}

/// Kuma: the monitors behind the tokens, the notifications they share, the docker host, the URL.
struct Kuma {
    inventory: Option<Inventory>,
    lines: Vec<String>,
    url: String,
}

fn monitor_of<'a>(kuma: &'a Kuma, token: &str) -> Option<&'a str> {
    kuma.inventory.as_ref()?.monitors.iter().find(|m| m.push_token.as_deref() == Some(token)).map(|m| m.name.as_str())
}

fn kuma(host: &Arc<dyn Host>, found: &Found, pushers: &[Pusher], decide: &mut Vec<String>) -> Option<Kuma> {
    let docker = Docker::new(Arc::clone(host));
    let db = inventory::locate(host.as_ref(), &docker);
    let inventory = db.as_deref().and_then(|db| inventory::read(host.as_ref(), db));
    let kuma_container = docker.containers_inspect().unwrap_or_default().into_iter().find(|c| {
        let image = c["Config"]["Image"].as_str().unwrap_or_default();
        image.split('@').next().unwrap_or_default().split(':').next().unwrap_or_default().ends_with("uptime-kuma")
    });
    let url = found.kuma_url.clone()?;
    let mut lines = Vec::new();
    let mut chosen = url.clone();
    // a container address is only worth writing when Docker keeps it, on the network that keeps it
    // (an overlay address of the same container is not reachable from the host)
    let port = url.rsplit(':').next().filter(|p| p.chars().all(|c| c.is_ascii_digit())).unwrap_or("3001");
    let fixed = kuma_container.as_ref().and_then(|c| {
        c["NetworkSettings"]["Networks"].as_object()?.values().find_map(|net| {
            net["IPAMConfig"]["IPv4Address"].as_str().filter(|a| !a.is_empty()).map(|a| format!("http://{a}:{port}"))
        })
    });
    let published = url.starts_with("http://127.0.0.1:");
    let bases: BTreeSet<&str> = pushers.iter().map(|p| p.base.as_str()).collect();
    if published {
        lines.push(format!("url = {}        # Kuma's container, published port", quote(&url)));
    } else if let [base] = bases.iter().copied().collect::<Vec<_>>()[..] {
        // the scripts have been reaching Kuma there all along
        chosen = base.to_string();
        lines.push(format!("url = {}        # the address the legacy scripts push to", quote(base)));
    } else if let Some(fixed) = fixed {
        chosen = fixed.clone();
        lines.push(format!("url = {}        # Kuma's container, fixed address", quote(&fixed)));
    } else {
        lines.push(format!("url = {}", quote(&url)));
        decide.push(format!(
            "monitors.kuma.url: {url} is the Kuma container's address now, and Docker may give it another one: publish a port or use a name that answers from this host"
        ));
    }
    match &inventory {
        Some(inv) => {
            // the notifications most of the fed monitors have
            let fed: Vec<&Vec<String>> = pushers
                .iter()
                .filter_map(|p| inv.monitors.iter().find(|m| m.push_token.as_deref() == Some(p.token.as_str())))
                .map(|m| &m.notifications)
                .collect();
            let mut counts: BTreeMap<&Vec<String>, usize> = BTreeMap::new();
            for set in &fed {
                *counts.entry(set).or_default() += 1;
            }
            if let Some((set, _)) = counts.into_iter().filter(|(s, _)| !s.is_empty()).max_by_key(|(_, n)| *n) {
                lines.push(format!(
                    "notifications = {}        # what the monitors of the legacy scripts notify",
                    list(set)
                ));
            }
            match &inv.docker_hosts[..] {
                [] => {}
                [one] => lines.push(format!("docker_host = {}        # Kuma's only Docker host", quote(&one.name))),
                many => decide.push(format!(
                    "monitors.kuma.docker_host: Kuma has {} Docker hosts ({}): name the one that is this server",
                    many.len(),
                    many.iter().map(|h| h.name.as_str()).collect::<Vec<_>>().join(", ")
                )),
            }
        }
        None => decide.push(
            "monitors: Kuma's database was not found, so no monitor, notification or Docker host could be read from it"
                .to_string(),
        ),
    }
    Some(Kuma { inventory, lines, url: chosen })
}

/// The checks the legacy scripts feed, with their monitors and their settings.
fn checks(legacy: &Legacy, pushers: &[Pusher], kuma: Option<&Kuma>, adoption: &mut Adoption) {
    for pusher in pushers {
        let monitor = kuma.and_then(|k| monitor_of(k, &pusher.token));
        let from = match monitor {
            Some(m) => format!("Kuma \"{m}\" (push …{}), fed by {}", tail(&pusher.token), pusher.path),
            None => format!("push …{}, fed by {}", tail(&pusher.token), pusher.path),
        };
        let Some(role) = pusher.role else {
            adoption.decide.push(format!(
                "{} pushes to Kuma{} and moi cannot tell what it checks: `moi migrate plan` leaves it running",
                pusher.path,
                monitor.map(|m| format!(" (\"{m}\")")).unwrap_or_default()
            ));
            continue;
        };
        adoption.legacy = true;
        let script = legacy.script(&pusher.path);
        let text = script.map(|s| s.text.as_str()).unwrap_or_default();
        let mut lines = Vec::new();
        match monitor {
            Some(m) => lines.push(format!("monitor = {}        # {from}", quote(m))),
            None => adoption.decide.push(format!(
                "checks.{role}.monitor: the monitor of push token …{} ({}) is not in Kuma's database",
                tail(&pusher.token),
                pusher.path
            )),
        }
        if role == "backup" {
            if let Some(m) = monitor {
                adoption.backup_monitor = Some(format!("monitor = {}        # {from}", quote(m)));
            }
            continue;
        }
        if let Some(tag) = journal_tag(pusher, legacy) {
            lines.push(format!("journal_tag = {}        # what {} logged as", quote(&tag), pusher.path));
        }
        let numbers: &[&str] = match role {
            "resources" => &["CPU_LIMIT", "MEM_LIMIT", "SWAP_LIMIT", "TEMP_LIMIT"],
            "storage" => &["DISK_LIMIT", "INODE_LIMIT", "NVME_WEAR_LIMIT", "ALLOWED_BAD_SECTORS"],
            _ => &[],
        };
        for name in numbers {
            if let Some(value) = var(text, name).filter(|v| v.parse::<u64>().is_ok()) {
                lines.push(format!("{} = {value}        # {name} in {}", name.to_lowercase(), pusher.path));
            }
        }
        match role {
            "resources" => adoption.resources = lines,
            "storage" => {
                adoption.storage = lines;
                // the legacy disk table: device | type | temperature limit
                for item in array(text, "DISKS") {
                    let parts: Vec<&str> = item.split('|').collect();
                    if let [device, kind, temp] = parts[..] {
                        adoption.disks.push(format!(
                            "  {{ device = {}, type = {}, temp_max = {temp} }},        # DISKS in {}",
                            quote(device),
                            quote(kind),
                            pusher.path
                        ));
                    }
                }
            }
            "services" => adoption.services = Some(lines),
            _ => {}
        }
    }
}

/// The containers there are, by every name a check could use.
fn container_names(containers: &[Value]) -> BTreeSet<String> {
    let mut names = BTreeSet::new();
    for c in containers {
        names.insert(c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string());
        let labels = &c["Config"]["Labels"];
        for key in ["com.docker.compose.service", "com.docker.swarm.service.name"] {
            if let Some(name) = labels[key].as_str() {
                names.insert(name.to_string());
            }
        }
    }
    names
}

/// `[checks.services]` from the legacy service check's tables; without one, the containers Traefik
/// routes to.
fn services(
    host: &Arc<dyn Host>,
    found: &Found,
    legacy: &Legacy,
    pushers: &[Pusher],
    containers: &[Value],
    adoption: &mut Adoption,
) {
    let names = container_names(containers);
    let pusher = pushers.iter().find(|p| p.role == Some("services"));
    let Some(script) = pusher.and_then(|p| legacy.script(&p.path)) else {
        // no legacy table: one probe per container Traefik routes to
        let docker = Docker::new(Arc::clone(host));
        let routed: BTreeSet<String> = crate::traefik::routers(host.as_ref(), &docker)
            .into_iter()
            .filter_map(|r| match r.backend {
                crate::traefik::Backend::Container(c) | crate::traefik::Backend::Named(c) => Some(c),
                _ => None,
            })
            .collect();
        let probes: Vec<&String> = found
            .http_examples
            .iter()
            .filter(|e| routed.iter().any(|c| e.starts_with(&format!("{{ name = \"{c}\""))))
            .collect();
        if probes.is_empty() {
            return;
        }
        let mut lines =
            vec!["http = [        # the containers Traefik routes to, at their first exposed port".to_string()];
        lines.extend(probes.iter().map(|p| format!("  {p},")));
        lines.push("]".to_string());
        lines.push(exec_lines(found, &[]));
        adoption.services = Some(lines);
        return;
    };
    let mut lines = adoption.services.take().unwrap_or_default();
    let text = &script.text;
    let vars = vars(text);
    let from = &script.path;
    // the network the probes go over: `.NetworkSettings.Networks "homelab"`
    if let Some(i) = text.find(".NetworkSettings.Networks \"") {
        let rest = &text[i + 27..];
        let network = rest.split('"').next().unwrap_or_default();
        if !network.is_empty() {
            lines.push(format!("network = {}        # the network {from} reaches containers on", quote(network)));
        }
    }
    if let Some(ignore) = var(text, "IGNORE") {
        let items: Vec<String> = ignore.split_whitespace().map(str::to_string).collect();
        lines.push(format!("ignore = {}        # IGNORE in {from}", list(&items)));
    }
    let exists = |target: &str| target == "localhost" || names.contains(target);
    let mut dropped = Vec::new();
    lines.push(format!("http = [        # CHECKS in {from}"));
    for item in array(text, "CHECKS") {
        let parts: Vec<&str> = item.split('|').collect();
        let [name, target, path, key, trouble] = parts[..] else { continue };
        if !exists(target) {
            dropped.push(format!("{name} (container {target} does not exist)"));
            continue;
        }
        let mut probe = format!("name = {}, target = {}, path = {}", quote(name), quote(target), quote(path));
        if !key.is_empty() {
            let secret = match key.strip_prefix('$') {
                Some(var) => var.trim_matches(['{', '}']).to_lowercase(),
                None => {
                    adoption.decide.push(format!(
                        "checks.services.http {name}: {from} has its API key written in; `moi init` asks for it as {name}_key"
                    ));
                    format!("{name}_key")
                }
            };
            probe.push_str(&format!(", api_key = {}", quote(&format!("secret:{secret}"))));
        }
        if !trouble.is_empty() {
            probe.push_str(&format!(", trouble = {}", quote(&expand(trouble, &vars))));
        }
        lines.push(format!("  {{ {probe} }},"));
    }
    lines.push("]".to_string());
    let mut legacy_exec = Vec::new();
    for item in array(text, "EXEC_CHECKS") {
        let parts: Vec<&str> = item.split('|').collect();
        let [name, container, cmd, expect] = parts[..] else { continue };
        if !exists(container) {
            dropped.push(format!("{name} (container {container} does not exist)"));
            continue;
        }
        let mut probe = format!("name = {}, container = {}, cmd = {}", quote(name), quote(container), quote(cmd));
        if !expect.is_empty() {
            probe.push_str(&format!(", expect = {}", quote(expect)));
        }
        legacy_exec.push((container.to_string(), format!("{{ {probe} }}")));
    }
    lines.push(exec_lines(found, &legacy_exec));
    for d in &dropped {
        lines.push(format!("# dropped: {d}; {from} still lists it"));
    }
    adoption.services = Some(lines);
}

/// `exec = [ … ]`: the legacy checks, and every database and redis container they leave out.
fn exec_lines(found: &Found, legacy: &[(String, String)]) -> String {
    let mut out = String::from("exec = [\n");
    for (_, probe) in legacy {
        out.push_str(&format!("  {probe},\n"));
    }
    for example in &found.exec_examples {
        let container = example.split("container = \"").nth(1).and_then(|r| r.split('"').next()).unwrap_or_default();
        if !legacy.iter().any(|(c, _)| c == container) {
            out.push_str(&format!("  {example},        # a database container\n"));
        }
    }
    out.push(']');
    out
}

/// `[checks.edge]` from the legacy check's edge lists, the public URLs from Traefik (#81).
fn edge(host: &Arc<dyn Host>, legacy: &Legacy, pushers: &[Pusher], containers: &[Value], adoption: &mut Adoption) {
    let Some(script) = pushers.iter().find(|p| p.role == Some("services")).and_then(|p| legacy.script(&p.path)) else {
        return;
    };
    let text = &script.text;
    let from = &script.path;
    let lan = array(text, "EDGE_LAN");
    let public = array(text, "EDGE_PUBLIC");
    let required = array(text, "FW_REQUIRED");
    if lan.is_empty() && public.is_empty() && required.is_empty() {
        return;
    }
    let mut lines = Vec::new();
    let proxy = containers.iter().find(|c| {
        let image = c["Config"]["Image"].as_str().unwrap_or_default();
        image.split('@').next().unwrap_or_default().split(':').next().unwrap_or_default().rsplit('/').next()
            == Some("traefik")
    });
    let proxy_name = proxy.and_then(|c| c["Name"].as_str()).map(|n| n.trim_start_matches('/').to_string());
    if let Some(name) = &proxy_name {
        lines.push(format!("proxy_container = {}        # the running Traefik", quote(name)));
    }
    if !lan.is_empty() {
        lines.push(format!("lan_hosts = {}        # EDGE_LAN in {from}", list(&lan)));
    }
    let host_of = |url: &str| -> (String, String) {
        let rest = url.split("://").nth(1).unwrap_or(url);
        let (h, p) = rest.split_once('/').map_or((rest, ""), |(h, p)| (h, p));
        (h.to_lowercase(), format!("/{p}"))
    };
    if proxy_name.is_some() && !public.is_empty() {
        let docker = Docker::new(Arc::clone(host));
        let routers = crate::traefik::routers(host.as_ref(), &docker);
        let containers = docker.containers(true).unwrap_or_default();
        let services = docker.services().unwrap_or_default();
        let entrypoints = vec!["web".to_string(), "websecure".to_string()];
        let how = crate::traefik::Derive { entrypoints: &entrypoints, paths: &BTreeMap::new(), exclude: &[] };
        let derived = crate::traefik::public(&routers, &containers, &services, &how);
        let mut routed: BTreeSet<String> = derived.urls.iter().map(|u| host_of(u).0).collect();
        routed.extend(derived.lan.iter().map(|(h, _)| h.clone()));
        routed.extend(derived.paused.iter().map(|(h, _)| h.clone()));
        let listed: BTreeMap<String, String> = public.iter().map(|u| host_of(u)).collect();
        lines.push("public_urls = \"traefik\"        # derived from Traefik's routers on every run".to_string());
        let paths: Vec<String> = listed
            .iter()
            .filter(|(h, p)| *p != "/" && routed.contains(*h))
            .map(|(h, p)| format!("{} = {}", quote(h), quote(p)))
            .collect();
        if !paths.is_empty() {
            lines.push(format!("paths = {{ {} }}        # the paths EDGE_PUBLIC in {from} probes", paths.join(", ")));
        }
        let exclude: Vec<String> = routed.iter().filter(|h| !listed.contains_key(*h)).cloned().collect();
        if !exclude.is_empty() {
            lines
                .push(format!("exclude = {}        # routed by Traefik, not in EDGE_PUBLIC in {from}", list(&exclude)));
        }
        // probed today and served by something other than Traefik: still probed, as the script did
        let also: Vec<String> = public.iter().filter(|u| !routed.contains(&host_of(u).0)).cloned().collect();
        if !also.is_empty() {
            lines.push(format!("also = {}        # in EDGE_PUBLIC in {from}, served outside Traefik", list(&also)));
        }
    } else if !public.is_empty() {
        lines.push(format!("public_urls = {}        # EDGE_PUBLIC in {from}", list(&public)));
    }
    if let Some(log) = var(text, "PROBE_LOG") {
        lines.push(format!("public_log = {}        # PROBE_LOG in {from}", quote(&log)));
    }
    if !required.is_empty() {
        lines.push(format!("firewall_required = {}        # FW_REQUIRED in {from}", list(&required)));
    }
    adoption.edge = Some(lines);
}

/// Heal rules from the units that do the work today, and from containers that share another's network.
fn heal(host: &dyn Host, legacy: &Legacy, pushers: &[Pusher], containers: &[Value], adoption: &mut Adoption) {
    let service_script = pushers.iter().find(|p| p.role == Some("services")).and_then(|p| legacy.script(&p.path));
    let report_lines =
        |needle: &str| -> Vec<String> { service_script.map(|s| reports_after(&s.text, needle)).unwrap_or_default() };
    // a service that keeps a container on a network: `docker network connect <net> <container>`
    for unit in legacy.units.iter().filter(|u| u.kind() == "service") {
        let Some(script) = legacy.runs(unit) else { continue };
        let program = script.path.as_str();
        // a check that also reconnects (service-check.sh) is the services check's heal, from the unit that only does that
        if pushers.iter().any(|p| p.path == script.path) {
            continue;
        }
        let Some(line) =
            script.text.lines().find(|l| l.contains("docker network connect") && !l.trim_start().starts_with('#'))
        else {
            continue;
        };
        let words: Vec<&str> = line.split_whitespace().collect();
        let Some(at) = words.windows(3).position(|w| w == ["docker", "network", "connect"]) else { continue };
        let (Some(network), Some(container)) = (words.get(at + 3), words.get(at + 4)) else { continue };
        let network = network.trim_matches(['"', '\'']);
        let container = container.trim_matches(['"', '\'']);
        let pair = format!("{{ container = {}, network = {} }}", quote(container), quote(network));
        let mut rule = vec![
            format!("[[heal]]        # was {} ({program})", unit.name),
            format!("name = {}", quote(unit.stem())),
            format!("when = {{ docker_event = {{ container = {}, action = \"start\" }} }}", quote(container)),
            format!("check = {{ container_on_network = {pair} }}"),
            format!("action = {{ network_connect = {pair} }}"),
        ];
        let reports = report_lines(&format!("network connect {network} {container}"));
        if let Some(report) = reports.first() {
            rule.push(format!("report = {}", quote(report)));
        }
        if let Some(failed) = reports.get(1) {
            rule.push(format!("report_failed = {}", quote(failed)));
        }
        adoption.heal.push(rule);
        adoption.legacy = true;
    }
    // a .path unit that runs a script: the script becomes a hook, because `migrate finish` removes it
    for unit in legacy.units.iter().filter(|u| u.kind() == "path") {
        let Some(watched) = unit.get("PathChanged").or_else(|| unit.get("PathModified")) else { continue };
        let service = unit.get("Unit").map_or_else(|| format!("{}.service", unit.stem()), str::to_string);
        let Some(script) = legacy.unit(&service).and_then(|u| legacy.runs(u)) else { continue };
        let program = script.path.as_str();
        let file = program.rsplit('/').next().unwrap_or_default();
        let hook = format!("{HOOK_DIR}/{file}");
        adoption.files.push((PathBuf::from(&hook), script.text.clone().into_bytes(), 0o700));
        adoption.heal.push(vec![
            format!("[[heal]]        # was {} + {service}", unit.name),
            format!("name = {}", quote(unit.stem())),
            format!("when = {{ path_changed = {} }}", quote(watched)),
            format!("action = {{ run = {} }}        # a copy of {program}", quote(&hook)),
            "report_stdout = true".to_string(),
        ]);
        adoption.legacy = true;
    }
    // containers that live in another's network namespace: restarted after it, when any of them fails
    let by_id: BTreeMap<String, String> = containers
        .iter()
        .filter_map(|c| Some((c["Id"].as_str()?.to_string(), c["Name"].as_str()?.trim_start_matches('/').to_string())))
        .collect();
    let mut groups: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for c in containers {
        let Some(target) = c["HostConfig"]["NetworkMode"].as_str().and_then(|m| m.strip_prefix("container:")) else {
            continue;
        };
        let owner = by_id.get(target).cloned().unwrap_or_else(|| target.to_string());
        let name = c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
        groups.entry(owner).or_default().insert(name);
    }
    let probes: Vec<(String, String)> = adoption
        .services
        .iter()
        .flatten()
        .filter_map(|l| {
            let name = l.split("name = \"").nth(1)?.split('"').next()?;
            let target = l.split("target = \"").nth(1)?.split('"').next()?;
            Some((name.to_string(), target.to_string()))
        })
        .collect();
    for (owner, deps) in groups {
        // only a restart the legacy check already did is adopted: a new one changes the machine
        let restarts = service_script.is_some_and(|s| s.text.contains(&format!("docker restart {owner}")));
        if !restarts {
            continue;
        }
        let mut failing: BTreeSet<String> = deps.clone();
        failing.insert(owner.clone());
        failing.extend(probes.iter().filter(|(_, t)| *t == owner).map(|(n, _)| n.clone()));
        let deps: Vec<String> = deps.into_iter().collect();
        let failing: Vec<String> = failing.into_iter().collect();
        let script_text = service_script.map(|s| s.text.as_str()).unwrap_or_default();
        let cooldown =
            var(script_text, "HEAL_COOLDOWN").and_then(|s| s.parse().ok()).map_or("30m".to_string(), duration);
        // `for i in $(seq 1 24) … sleep 5`: how long the legacy fix waited for health
        let wait = script_text
            .split("$(seq 1 ")
            .nth(1)
            .and_then(|r| r.split(')').next()?.parse::<u64>().ok())
            .zip(script_text.split("sleep ").nth(1).and_then(|r| r.split_whitespace().next()?.parse::<u64>().ok()))
            .map_or("2m".to_string(), |(n, s)| duration(n * s));
        let mut rule = vec![
            format!("[[heal]]        # {} share {owner}'s network: restarted after it", deps.join(" and ")),
            format!("name = {}", quote(&format!("{owner}-stack"))),
            format!("when = {{ failing = {} }}", list(&failing)),
            format!(
                "action = {{ restart = {}, wait_healthy = {{ container = {}, timeout = {} }}, then_restart = {} }}",
                list(std::slice::from_ref(&owner)),
                quote(&owner),
                quote(&wait),
                list(&deps)
            ),
            format!("cooldown = {}", quote(&cooldown)),
        ];
        let reports = report_lines(&format!("docker restart {owner}"));
        if let Some(report) = reports.first() {
            rule.push(format!("report = {}", quote(report)));
        }
        if let Some(cooled) = reports.get(1) {
            rule.push(format!("report_cooldown = {}", quote(cooled)));
        }
        // the services check waits for the restart
        if let Some(services) = adoption.services.as_mut() {
            services.insert(
                0,
                format!("timeout = \"4m\"        # the {owner} heal waits up to {wait} for it to be healthy"),
            );
        }
        adoption.heal.push(rule);
    }
    let _ = host;
}

/// `[boot]`: the compose projects running now, in the order the legacy boot units start them.
fn boot(
    host: &dyn Host,
    found: &Found,
    legacy: &Legacy,
    pushers: &[Pusher],
    containers: &[Value],
    adoption: &mut Adoption,
) {
    let starts = |text: &str| {
        text.lines().any(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            words
                .iter()
                .position(|w| *w == "compose" || w.ends_with("docker-compose"))
                .is_some_and(|at| words[at + 1..].contains(&"up"))
        })
    };
    // (unit, directories it starts stacks under)
    let mut boot_units: Vec<(String, Vec<String>)> = Vec::new();
    for unit in legacy.units.iter().filter(|u| u.kind() == "service" && u.boots()) {
        let exec = unit.all("ExecStart").join("\n");
        if starts(&exec) {
            // its own directory, or an inline loop: `bash -c 'find /opt/services … compose up -d'`
            let dirs = unit
                .get("WorkingDirectory")
                .map_or_else(|| crate::migrate::stack_dirs(&exec), |dir| vec![dir.to_string()]);
            if !dirs.is_empty() {
                boot_units.push((unit.name.clone(), dirs));
            }
        } else if let Some(script) = legacy.runs(unit).filter(|s| starts(&s.text)) {
            // `for d in /opt/services/*/` → everything under /opt/services
            boot_units.push((unit.name.clone(), crate::migrate::stack_dirs(&script.text)));
        }
    }
    // in the order systemd starts them: a unit `After=` another comes after it
    let after = |name: &str| -> Vec<String> {
        legacy
            .unit(name)
            .map(|u| u.all("After").join(" "))
            .unwrap_or_default()
            .split_whitespace()
            .map(str::to_string)
            .collect()
    };
    let mut ordered_units: Vec<(String, Vec<String>)> = Vec::new();
    while !boot_units.is_empty() {
        let next = boot_units
            .iter()
            .position(|(name, _)| !boot_units.iter().any(|(other, _)| other != name && after(name).contains(other)))
            .unwrap_or(0);
        ordered_units.push(boot_units.remove(next));
    }
    let boot_units = ordered_units;
    if boot_units.is_empty() {
        return;
    }
    adoption.legacy = true;
    let mut running: Vec<String> = containers
        .iter()
        .filter(|c| c["State"]["Running"] == true)
        .filter_map(|c| c["Config"]["Labels"]["com.docker.compose.project.working_dir"].as_str().map(str::to_string))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect();
    let mut ordered = Vec::new();
    for (_, dirs) in &boot_units {
        for dir in dirs {
            let (take, keep): (Vec<String>, Vec<String>) =
                running.into_iter().partition(|p| crate::backup::under(p, dir));
            ordered.extend(take);
            running = keep;
        }
    }
    ordered.extend(running);
    let mut lines = vec![format!(
        "compose_up = [        # running now, in the order {} start them",
        boot_units.iter().map(|(u, _)| u.as_str()).collect::<Vec<_>>().join(" and ")
    )];
    lines.extend(ordered.iter().map(|p| format!("  {},", quote(p))));
    lines.push("]".to_string());
    // stacks that exist only on disk: not started at boot
    for (_, dirs) in &boot_units {
        for dir in dirs {
            for name in host.read_dir(Path::new(dir)).unwrap_or_default() {
                let project = format!("{dir}/{name}");
                let has_compose = ["docker-compose.yml", "docker-compose.yaml", "compose.yml", "compose.yaml"]
                    .iter()
                    .any(|f| host.exists(&Path::new(&project).join(f)));
                if has_compose && !ordered.contains(&project) {
                    lines.push(format!("# not running now, left out: {project}"));
                }
            }
        }
    }
    // the non-root mounts those projects bind from
    let sources: Vec<String> = containers
        .iter()
        .filter(|c| {
            c["Config"]["Labels"]["com.docker.compose.project.working_dir"]
                .as_str()
                .is_some_and(|p| ordered.iter().any(|o| o == p))
        })
        .flat_map(|c| c["Mounts"].as_array().cloned().unwrap_or_default())
        .filter(|m| m["Type"] == "bind")
        .filter_map(|m| m["Source"].as_str().map(str::to_string))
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
    // a check that runs once after boot: `moi verify` after boot takes its place, with its probes
    let text = |unit: &Unit| unit.keys.iter().map(|(k, v)| format!("{k}={v}\n")).collect::<String>();
    let mut verified = false;
    for timer in legacy.units.iter().filter(|u| u.kind() == "timer") {
        let service = format!("{}.service", timer.stem());
        let Some(unit) = legacy.unit(&service) else { continue };
        let Some(after) = crate::migrate::boot_check(&text(timer), &service, &text(unit)).and_then(systemd_seconds)
        else {
            continue;
        };
        let runs = legacy.runs(unit);
        let what = runs.map_or_else(|| unit.all("ExecStart").join("; "), |s| s.path.clone());
        lines.push(format!(
            "verify_after = {}        # OnBootSec of {}, which runs {what} once after boot",
            quote(&duration(after)),
            timer.name
        ));
        verified = true;
        let probes = runs.map(|s| crate::migrate::reach_probes(&s.text)).unwrap_or_default();
        if !probes.is_empty() {
            lines.push(format!("reach = [        # the probes of {what}"));
            for p in probes {
                let image = if p.image == "busybox" { String::new() } else { format!(", image = {}", quote(&p.image)) };
                lines.push(format!(
                    "  {{ name = {}, network = {}, host = {}, port = {}{image} }},",
                    quote(&p.name),
                    quote(&p.network),
                    quote(&p.host),
                    p.port
                ));
            }
            lines.push("]".to_string());
        }
    }
    // a pusher started by a timer after boot: when the server is looked at again
    for pusher in pushers {
        for caller in &pusher.callers {
            let Caller::Unit(service) = caller else { continue };
            let Some(timer) = legacy.timer_of(service) else { continue };
            let Some(after) = timer.get("OnBootSec").and_then(systemd_seconds) else { continue };
            if !verified {
                lines.push(format!("verify_after = {}        # OnBootSec of {}", quote(&duration(after)), timer.name));
            }
            let checked = pusher.role.is_some();
            if !checked {
                adoption.decide.push(format!(
                    "boot.verify_monitor: {} runs {} after boot and pushes to its own monitor (…{})",
                    timer.name,
                    pusher.path,
                    tail(&pusher.token)
                ));
            }
        }
    }
    adoption.boot = Some(lines);
}

/// `[firewall]`: managed when a unit loads rules at boot; the rules files are the live chains.
fn firewall(host: &dyn Host, legacy: &Legacy, adoption: &mut Adoption) {
    let loads = crate::migrate::loads_rules;
    // a unit that runs at boot and loads rules: not a timer's job, not the prototype's rebuild code
    let loader = legacy
        .units
        .iter()
        .filter(|u| u.kind() == "service" && u.boots())
        .find(|u| u.all("ExecStart").iter().any(|e| loads(e)) || legacy.runs(u).is_some_and(|s| loads(&s.text)));
    let Some(loader) = loader else { return };
    adoption.legacy = true;
    const OWNED: [&str; 4] = ["INPUT", "OUTPUT", "FORWARD", "DOCKER-USER"];
    // per family and chain: the rules moi takes over, and those it cannot (Docker's, in FORWARD)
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
    // a chain Docker writes into is not moi's: flushing it would take Docker's rules with it
    for (chain, example) in &foreign {
        let mine: usize = taken.iter().filter_map(|(_, c)| c.get(chain)).map(Vec::len).sum();
        if mine > 0 {
            adoption.decide.push(format!(
                "firewall: {chain} holds Docker's rules ({example}) and {mine} of yours, which moi leaves where they are: move them to DOCKER-USER to have moi keep them"
            ));
        }
    }
    let chains: Vec<String> = OWNED
        .iter()
        .filter(|c| !foreign.contains_key(**c) && taken.iter().any(|(_, t)| t.contains_key(**c)))
        .map(ToString::to_string)
        .collect();
    let mut files = Vec::new();
    for (file, by_chain) in &taken {
        let rules: Vec<&String> = chains.iter().filter_map(|c| by_chain.get(c)).flatten().collect();
        let mut text = rules.iter().map(|r| r.as_str()).collect::<Vec<_>>().join("\n");
        if !text.is_empty() {
            text.push('\n');
        }
        files.push((PathBuf::from(format!("/etc/moi/firewall/{file}")), text.into_bytes(), 0o644));
    }
    adoption.files.extend(files);
    adoption.firewall = Some(vec![
        format!("manage = true        # {} loads rules at boot", loader.name),
        format!("chains = {}        # the chains that hold rules now", list(&chains)),
        "rules_v4 = \"/etc/moi/firewall/rules4.txt\"        # the live rules (iptables-save), so `moi firewall diff` is empty".to_string(),
        "rules_v6 = \"/etc/moi/firewall/rules6.txt\"".to_string(),
    ]);
    for line in left_out {
        adoption.decide.push(format!("firewall: not managed by moi: {line}"));
    }
}

/// `[backup]` and `[backup.offsite]` from the legacy backup script, its timer and its restic setup.
fn backup(host: &dyn Host, found: &Found, legacy: &Legacy, pushers: &[Pusher], adoption: &mut Adoption) {
    let Some(pusher) = pushers.iter().find(|p| p.role == Some("backup")) else { return };
    let Some(script) = legacy.script(&pusher.path) else { return };
    let from = &script.path;
    let text = &script.text;
    let called = legacy.called_by(script);
    let vars = vars(text);
    let mut lines = vec![format!("enabled = true        # {from} runs today")];
    let schedule = pusher.callers.iter().find_map(|c| match c {
        Caller::Unit(service) => legacy.timer_of(service),
        Caller::Cron(_) => None,
    });
    match schedule.and_then(|t| Some((t.name.clone(), t.get("OnCalendar")?.to_string()))) {
        Some((timer, at)) => {
            let time = at.rsplit(' ').next().unwrap_or(&at);
            let hm: Vec<&str> = time.split(':').collect();
            if hm.len() >= 2 && hm[..2].iter().all(|p| p.len() == 2 && p.chars().all(|c| c.is_ascii_digit())) {
                lines.push(format!(
                    "schedule = {}        # OnCalendar of {timer}",
                    quote(&format!("{}:{}", hm[0], hm[1]))
                ));
            } else {
                adoption
                    .decide
                    .push(format!("backup.schedule: {timer} runs at `{at}`; moi runs a backup once a day at HH:MM"));
            }
        }
        None => adoption.decide.push(format!("backup.schedule: no timer runs {from}; the default is 03:30")),
    }
    if let Some(dest) = var(text, "DEST") {
        lines.push(format!("local_dir = {}        # DEST in {from}", quote(&dest)));
    }
    if let Some(mount) =
        text.lines().find_map(|l| l.split("mountpoint -q ").nth(1)).and_then(|r| r.split_whitespace().next())
    {
        lines.push(format!("require_mount = {}        # {from} refuses to run without it", quote(mount)));
    }
    if let Some(days) = var(text, "KEEP_DAYS").filter(|d| d.parse::<u64>().is_ok()) {
        lines.push(format!("keep_local = {}        # KEEP_DAYS in {from}", quote(&format!("{days}d"))));
    }
    if let Some(gb) = var(text, "MAX_TOTAL_GB").filter(|d| d.parse::<u64>().is_ok()) {
        lines.push(format!("max_local = {}        # MAX_TOTAL_GB in {from}", quote(&format!("{gb}GB"))));
    }
    // what is backed up: discovery, what the scripts archive, and moi's own configuration
    let mut paths: Vec<String> = found.backup_paths.clone();
    paths.extend(array(text, "CONFIG_DIRS"));
    for s in &called {
        paths.extend(array(&s.text, "EXTRA_PATHS"));
    }
    paths.push("/etc/moi".to_string());
    let all = paths.clone();
    paths.retain(|p| !all.iter().any(|o| o != p && crate::backup::under(p, o)));
    let mut seen = BTreeSet::new();
    paths.retain(|p| seen.insert(p.clone()));
    lines.push(format!(
        "paths = {}        # what {from} and the scripts it calls back up, what containers keep, /etc/moi",
        list(&paths)
    ));
    let mut exclude: Vec<String> = Vec::new();
    for s in std::iter::once(script).chain(called.iter().copied()) {
        for part in s.text.split("--exclude=").skip(1) {
            let pattern = part.split_whitespace().next().unwrap_or_default().trim_matches(['\'', '"']);
            if !pattern.is_empty() && !pattern.contains(['$', '{', '}', '(', ')']) {
                exclude.push(pattern.to_string());
            }
        }
        // printf '%s\n' 'a' 'b' /c > "$excl": an exclude file
        if let Some(i) = s.text.find("printf '%s\\n'") {
            let rest = &s.text[i + 13..];
            let end = rest.find('>').unwrap_or(rest.len());
            for word in rest[..end].split_whitespace() {
                let word = word.trim_matches(['\'', '"', '\\']);
                if !word.is_empty() && !word.starts_with('$') {
                    exclude.push(word.to_string());
                }
            }
        }
    }
    let mut seen = BTreeSet::new();
    exclude.retain(|p| seen.insert(p.clone()));
    if !exclude.is_empty() {
        lines.push(format!("exclude = {}        # the excludes of {from}", list(&exclude)));
    }
    lines
        .push("databases = \"auto\"        # every Postgres and MySQL container, as the legacy script did".to_string());
    // `[[ "$img" == *supabase/postgres* ]]; then user=supabase_admin`
    let mut special = Vec::new();
    for line in text.lines() {
        if let (Some(image), Some(user)) = (
            line.split("== *").nth(1).and_then(|r| r.split('*').next()),
            line.split("then user=").nth(1).and_then(|r| r.split(|c: char| c.is_whitespace() || c == ';').next()),
        ) {
            special.push(format!("{} = {}", quote(image), quote(user)));
        }
    }
    if !special.is_empty() {
        lines.push(format!("special_users = {{ {} }}        # {from}", special.join(", ")));
    }
    if let Some(log) = text
        .split_whitespace()
        .map(|w| w.trim_matches(['"', '\'']))
        .find(|w| w.starts_with("/var/log/") && w.ends_with(".log"))
    {
        lines.push(format!("log_file = {}        # {from} logs there", quote(log)));
    }
    let _ = vars;
    adoption.backup = Some(lines);
    adoption.legacy = true;
    if let Some(offsite) = called.iter().find(|s| s.text.contains("restic ")) {
        offsite_lines(host, offsite, adoption);
    }
    adoption.decide.push(
        "backup.drill: no restore drill runs today; a schedule there (and checks.backup.drill_monitor) proves the backups restore".to_string(),
    );
}

fn offsite_lines(host: &dyn Host, script: &Script, adoption: &mut Adoption) {
    let text = &script.text;
    let from = &script.path;
    let env_file = var(text, "ENV_FILE").or_else(|| {
        text.lines().find_map(|l| l.trim().strip_prefix(". ").map(|f| f.trim_matches(['"', '\'']).to_string()))
    });
    // the keys: the env file's, or the ones the script requires of it
    let mut keys: Vec<String> = env_file
        .as_deref()
        .and_then(|f| host.read_to_string(Path::new(f)).ok())
        .map(|t| vars(&t).into_keys().collect())
        .unwrap_or_default();
    if keys.is_empty() {
        keys = text
            .split(|c: char| !(c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_'))
            .filter(|w| ["RESTIC_", "AWS_", "B2_", "AZURE_", "GOOGLE_", "CF_"].iter().any(|p| w.starts_with(p)))
            .filter(|w| !w.ends_with('_'))
            .map(str::to_string)
            .collect::<BTreeSet<_>>()
            .into_iter()
            .collect();
    }
    let has = |k: &str| keys.iter().any(|x| x == k);
    // `r2.env` → secrets named r2_…; an env file of another name → restic_…
    let prefix = env_file
        .as_deref()
        .and_then(|f| f.rsplit('/').next()?.strip_suffix(".env").map(str::to_string))
        .filter(|s| !s.is_empty() && s.len() <= 8 && s.chars().all(|c| c.is_ascii_alphanumeric()))
        .unwrap_or_else(|| "restic".to_string());
    let shown = env_file.clone().unwrap_or_else(|| from.clone());
    let mut lines = vec![format!("repository = \"secret:restic_repository\"        # RESTIC_REPOSITORY in {shown}")];
    if has("RESTIC_PASSWORD") || has("RESTIC_PASSWORD_FILE") {
        lines.push(format!("password = \"secret:restic_password\"        # RESTIC_PASSWORD(_FILE) in {shown}"));
    } else {
        adoption.decide.push(format!(
            "backup.offsite.password: {shown} names no restic password; `moi init` asks for it as restic_password"
        ));
        lines.push("password = \"secret:restic_password\"".to_string());
    }
    let env: Vec<String> = keys
        .iter()
        .filter(|k| !k.starts_with("RESTIC_") && !k.starts_with("CF_"))
        .map(|k| {
            let rest = k.strip_prefix("AWS_").unwrap_or(k).to_lowercase();
            format!("{k} = {}", quote(&format!("secret:{prefix}_{rest}")))
        })
        .collect();
    if !env.is_empty() {
        lines.push(format!("env = {{ {} }}        # the keys of {shown}", env.join(", ")));
    }
    let flag = |name: &str| -> Option<String> {
        text.split(name)
            .nth(1)
            .map(|r| r.trim_start_matches(['=', ' ']))
            .and_then(|r| r.split_whitespace().next())
            .map(str::to_string)
    };
    if let Some(tag) = flag("--tag") {
        lines.push(format!("tag = {}        # restic --tag in {from}", quote(&tag)));
    }
    if let Some(hours) = var(text, "MIN_HOURS_BETWEEN") {
        lines.push(format!("min_interval = {}        # MIN_HOURS_BETWEEN in {from}", quote(&format!("{hours}h"))));
    }
    if let Some(mb) = flag("--pack-size") {
        lines.push(format!("pack_size = {}        # restic --pack-size in {from}", quote(&format!("{mb}MB"))));
    }
    let keep: Vec<String> = ["daily", "weekly", "monthly"]
        .iter()
        .filter_map(|k| Some(format!("{k} = {}", flag(&format!("--keep-{k}"))?)))
        .collect();
    if !keep.is_empty() {
        lines.push(format!("keep = {{ {} }}        # restic forget in {from}", keep.join(", ")));
    }
    if let Some(day) = text.split("$(date +%u) == ").nth(1).and_then(|r| r.chars().next()?.to_digit(10)) {
        let name = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
            .get(day.saturating_sub(1) as usize)
            .copied()
            .unwrap_or("Sun");
        lines.push(format!("prune_on = {}        # {from} prunes on that day", quote(name)));
    }
    if let Some(subset) = flag("--read-data-subset") {
        lines.push(format!("check_subset = {}        # restic check in {from}", quote(&subset)));
    }
    if let Some(gb) = var(text, "MAX_REPO_GB") {
        lines.push(format!("max_repo = {}        # MAX_REPO_GB in {from}", quote(&format!("{gb}GB"))));
    }
    if has("CF_ACCOUNT_ID") && has("CF_API_TOKEN") {
        lines.push(String::new());
        lines.push("[backup.offsite.r2_guard]        # the R2 free-tier guard of the legacy script".to_string());
        lines.push(format!("account_id = \"secret:cf_account_id\"        # CF_ACCOUNT_ID in {shown}"));
        lines.push(format!("api_token = \"secret:cf_api_token\"        # CF_API_TOKEN in {shown}"));
        for (name, key, unit) in [
            ("MAX_CLASS_A", "max_class_a", ""),
            ("MAX_CLASS_B", "max_class_b", ""),
            ("MAX_STORAGE_GB", "max_storage", "GB"),
        ] {
            if let Some(value) = var(text, name) {
                let value = if unit.is_empty() { value } else { quote(&format!("{value}{unit}")) };
                lines.push(format!("{key} = {value}        # {name} in {from}"));
            }
        }
    }
    adoption.backup.get_or_insert_with(Vec::new).push(String::new());
    adoption.backup.get_or_insert_with(Vec::new).push(format!("[backup.offsite]        # {from}"));
    adoption.backup.get_or_insert_with(Vec::new).extend(lines);
}

/// The devbox monitors Kuma already has.
fn devbox(found: &Found, kuma: Option<&Kuma>, adoption: &mut Adoption) {
    if !found.devbox {
        return;
    }
    let Some(inv) = kuma.and_then(|k| k.inventory.as_ref()) else { return };
    for m in &inv.monitors {
        let name = m.name.to_lowercase();
        if !name.contains("devbox") {
            continue;
        }
        if m.kind == "push" && name.contains("update") {
            adoption.devbox.push(format!("updates_monitor = {}        # in Kuma already", quote(&m.name)));
        } else if m.kind != "push" && name.trim() == "devbox" {
            adoption.devbox.push(format!("monitor = {}        # in Kuma already", quote(&m.name)));
        }
    }
}

/// Everything adoption reads off the machine.
pub fn adopt(host: &Arc<dyn Host>, found: &Found) -> Adoption {
    let h = host.as_ref();
    let legacy = Legacy::read(h);
    let pushers = pushers(&legacy);
    let containers = Docker::new(Arc::clone(host)).containers_inspect().unwrap_or_default();
    let mut adoption = Adoption::default();
    let kuma = kuma(host, found, &pushers, &mut adoption.decide);
    checks(&legacy, &pushers, kuma.as_ref(), &mut adoption);
    services(host, found, &legacy, &pushers, &containers, &mut adoption);
    edge(host, &legacy, &pushers, &containers, &mut adoption);
    heal(h, &legacy, &pushers, &containers, &mut adoption);
    boot(h, found, &legacy, &pushers, &containers, &mut adoption);
    firewall(h, &legacy, &mut adoption);
    backup(h, found, &legacy, &pushers, &mut adoption);
    devbox(found, kuma.as_ref(), &mut adoption);
    adoption.kuma_url = kuma.as_ref().map(|k| k.url.clone());
    adoption.kuma = kuma.map(|k| k.lines);
    // what nothing calls any more, and is still there
    for script in legacy.scripts.iter().filter(|s| s.path.starts_with("/opt/scripts/")) {
        let used =
            !legacy.callers(&script.path).is_empty() || legacy.scripts.iter().any(|o| o.text.contains(&script.path));
        let stale = [".bak", ".old", ".orig", "~"].iter().any(|s| script.path.ends_with(s));
        if !used && !stale && adoption.legacy {
            adoption.decide.push(format!(
                "migrate.remove: nothing calls {}; list it under [migrate] remove if moi replaces it",
                script.path
            ));
        }
    }
    if !adoption.legacy {
        // a server without a legacy setup: nothing to decide beyond the examples
        adoption.decide.retain(|d| !d.starts_with("monitors"));
    }
    adoption
}
