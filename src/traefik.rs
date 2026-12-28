//! Traefik's routers as moi reads them: from the files of its file provider and from Docker labels on
//! containers and swarm services. Traefik's own API is often switched off, so it is not used.
//!
//! Spec: ARCHITECTURE.md § Checks (Edge from Traefik). Used by the edge check
//! (`public_urls = "traefik"`) and by `moi init`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::Value;

use crate::config::EdgeCheck;
use crate::docker::Docker;
use crate::host::Host;
use crate::yaml;

/// What a router sends its requests to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Backend {
    /// The container that carries the router's labels.
    Container(String),
    /// The swarm service that carries the router's labels.
    Service(String),
    /// The host of a file-provider server URL (`http://some-app:3000`): a container, a compose
    /// service or a swarm service of that name, or something else.
    Named(String),
    /// Not known (another provider's service, no URL).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Router {
    pub name: String,
    /// The rule as it is written.
    pub rule: String,
    /// The hosts of a rule made of `Host(…)` terms only; empty for any other rule.
    pub hosts: Vec<String>,
    /// Empty: every entrypoint (Traefik's default).
    pub entrypoints: Vec<String>,
    pub tls: bool,
    pub backend: Backend,
    /// The port it leads to, where the configuration says it (a file's server URL, a label's
    /// `loadbalancer.server.port`).
    pub port: Option<u16>,
    /// Where it was read: a file, or `label of <container>` / `label of service <name>`.
    pub source: String,
}

/// The hosts of a rule that is only `Host(…)` terms joined by `||` (`Host(`a`, `b`) || Host(`c`)`).
/// Anything else (`PathPrefix`, `HostRegexp`, `&&`, `!`) gives none: what such a router answers for
/// `/` is not known.
pub fn rule_hosts(rule: &str) -> Vec<String> {
    let mut hosts = Vec::new();
    let mut rest = rule.trim();
    loop {
        rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '(');
        let Some(after) = rest.strip_prefix("Host(") else { return Vec::new() };
        let Some(close) = after.find(')') else { return Vec::new() };
        for part in after[..close].split(',') {
            let name = part.trim().trim_matches(|c| c == '`' || c == '"' || c == '\'');
            if name.is_empty() || name.contains(char::is_whitespace) {
                return Vec::new();
            }
            hosts.push(name.to_ascii_lowercase());
        }
        rest = after[close + 1..].trim_start_matches(|c: char| c.is_whitespace() || c == ')');
        if rest.is_empty() {
            return hosts;
        }
        let Some(next) = rest.strip_prefix("||") else { return Vec::new() };
        rest = next;
    }
}

/// Every name in a `Host(…)` term of a rule, whatever else the rule holds (`&&`, paths): the names a
/// router can answer for, which is what "is this name taken" asks.
pub fn rule_names(rule: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut rest = rule;
    while let Some(at) = rest.find("Host(") {
        // `HostRegexp(` and the like are other matchers
        let boundary = rest[..at].chars().next_back().is_none_or(|c| !c.is_ascii_alphanumeric());
        rest = &rest[at + 5..];
        let Some(close) = rest.find(')') else { break };
        if boundary {
            for part in rest[..close].split(',') {
                let name = part.trim().trim_matches(|c| c == '`' || c == '"' || c == '\'');
                if !name.is_empty() {
                    names.push(name.to_ascii_lowercase());
                }
            }
        }
        rest = &rest[close..];
    }
    names
}

fn strings(value: &Value) -> Vec<String> {
    match value {
        Value::String(s) => s.split(',').map(|p| p.trim().to_string()).filter(|p| !p.is_empty()).collect(),
        Value::Array(items) => items.iter().filter_map(Value::as_str).map(str::to_string).collect(),
        _ => Vec::new(),
    }
}

/// Every router Traefik has on this machine, files first, then labels.
pub fn routers(host: &dyn Host, docker: &Docker) -> Vec<Router> {
    let mut found = Vec::new();
    for file in provider_files(host, docker) {
        let Ok(text) = host.read_to_string(&file) else { continue };
        found.extend(file_routers(&parse(&file, &text), &file.display().to_string()));
    }
    for container in docker.containers(true).unwrap_or_default() {
        let name = container["Names"][0].as_str().unwrap_or_default().trim_start_matches('/').to_string();
        let labels = &container["Labels"];
        if crate::docker::is_task(&container) {
            continue;
        }
        found.extend(label_routers(labels, &Backend::Container(name.clone()), &format!("label of {name}")));
    }
    for service in docker.services().unwrap_or_default() {
        let name = service["Spec"]["Name"].as_str().unwrap_or_default().to_string();
        let backend = Backend::Service(name.clone());
        found.extend(label_routers(&service["Spec"]["Labels"], &backend, &format!("label of service {name}")));
    }
    found
}

/// A static or dynamic file of Traefik's as a tree: TOML by its extension, YAML otherwise.
pub fn parse(path: &Path, text: &str) -> Value {
    if path.extension().is_some_and(|e| e == "toml") {
        toml::from_str::<Value>(text).unwrap_or(Value::Null)
    } else {
        yaml::parse(text)
    }
}

/// Routers of one dynamic configuration file.
pub fn file_routers(doc: &Value, source: &str) -> Vec<Router> {
    let services = &doc["http"]["services"];
    let Some(routers) = doc["http"]["routers"].as_object() else { return Vec::new() };
    routers
        .iter()
        .map(|(name, r)| {
            let service = r["service"].as_str().unwrap_or_default();
            let (service, provider) = service.split_once('@').unwrap_or((service, "file"));
            let url = services[service]["loadBalancer"]["servers"][0]["url"].as_str();
            let backend = match url.and_then(url_host) {
                Some(h) if provider == "file" => Backend::Named(h),
                _ => Backend::Unknown,
            };
            Router {
                name: name.clone(),
                rule: r["rule"].as_str().unwrap_or_default().to_string(),
                hosts: r["rule"].as_str().map(rule_hosts).unwrap_or_default(),
                entrypoints: strings(&r["entryPoints"]),
                tls: !r["tls"].is_null(),
                backend,
                port: url.and_then(url_port),
                source: source.to_string(),
            }
        })
        .collect()
}

fn url_port(url: &str) -> Option<u16> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?']).next()?;
    authority.rsplit_once(':')?.1.parse().ok()
}

fn url_host(url: &str) -> Option<String> {
    let rest = url.split_once("://")?.1;
    let authority = rest.split(['/', '?']).next()?;
    let host = authority
        .rsplit_once(':')
        .map_or(authority, |(h, port)| if port.chars().all(|c| c.is_ascii_digit()) { h } else { authority });
    (!host.is_empty()).then(|| host.to_string())
}

/// Routers in `traefik.http.routers.<name>.*` labels.
pub fn label_routers(labels: &Value, backend: &Backend, source: &str) -> Vec<Router> {
    let Some(labels) = labels.as_object() else { return Vec::new() };
    if labels.get("traefik.enable").and_then(Value::as_str) == Some("false") {
        return Vec::new();
    }
    let mut by_name: BTreeMap<&str, Router> = BTreeMap::new();
    for (key, value) in labels {
        let Some(rest) = key.strip_prefix("traefik.http.routers.") else { continue };
        let Some((name, setting)) = rest.split_once('.') else { continue };
        let router = by_name.entry(name).or_insert_with(|| Router {
            name: name.to_string(),
            rule: String::new(),
            hosts: Vec::new(),
            entrypoints: Vec::new(),
            tls: false,
            backend: backend.clone(),
            port: labels
                .iter()
                .find(|(k, _)| k.to_ascii_lowercase().ends_with(".loadbalancer.server.port"))
                .and_then(|(_, v)| v.as_str()?.parse().ok()),
            source: source.to_string(),
        });
        let value = value.as_str().unwrap_or_default();
        match setting.to_ascii_lowercase().as_str() {
            "rule" => {
                router.hosts = rule_hosts(value);
                router.rule = value.to_string();
            }
            "entrypoints" => router.entrypoints = strings(&Value::String(value.to_string())),
            "tls" => router.tls |= value == "true",
            s if s.starts_with("tls.") => router.tls = true,
            _ => {}
        }
    }
    by_name.into_values().collect()
}

/// The running Traefik: its container as Docker describes it, and its static configuration (the
/// arguments of the container over its static file, which is how the two are read here; Traefik itself
/// takes one or the other).
#[derive(Debug, Clone)]
pub struct Running {
    /// The container, inspected.
    pub container: Value,
    settings: Value,
}

impl Running {
    /// The running container whose image is Traefik, with its settings read.
    pub fn find(host: &dyn Host, docker: &Docker) -> Option<Self> {
        let container = traefik_container(docker)?;
        let mut running = Self { container, settings: Value::Null };
        let mut args: Vec<String> = Vec::new();
        for part in ["Entrypoint", "Cmd"]
            .map(|k| &running.container["Config"][k])
            .iter()
            .chain([&running.container["Args"]].iter())
        {
            args.extend(part.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
        }
        let flags = flags(&args);
        let candidates = match lookup(&flags, "configfile").and_then(Value::as_str) {
            Some(file) => vec![file.to_string()],
            None => [
                "/etc/traefik/traefik.yml",
                "/etc/traefik/traefik.yaml",
                "/etc/traefik/traefik.toml",
                "/traefik.yml",
                "/traefik.yaml",
                "/traefik.toml",
            ]
            .map(str::to_string)
            .to_vec(),
        };
        for inside in candidates {
            let Some(path) = running.outside(&inside) else { continue };
            let Ok(text) = host.read_to_string(&path) else { continue };
            running.settings = parse(&path, &text);
            break;
        }
        overlay(&mut running.settings, flags);
        Some(running)
    }

    /// The container's name.
    pub fn name(&self) -> String {
        self.container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string()
    }

    /// A static setting by its dotted path (`providers.file.directory`), whatever the case of its keys.
    pub fn setting(&self, path: &str) -> Option<&Value> {
        lookup(&self.settings, path)
    }

    /// A path inside the container as a path on this machine, through the container's mounts.
    pub fn outside(&self, inside: &str) -> Option<PathBuf> {
        let mounts = self.container["Mounts"].as_array()?;
        mounts
            .iter()
            .filter_map(|m| Some((m["Source"].as_str()?, m["Destination"].as_str()?)))
            .filter(|(_, dest)| inside == *dest || inside.starts_with(&format!("{}/", dest.trim_end_matches('/'))))
            .max_by_key(|(_, dest)| dest.len())
            .map(|(src, dest)| PathBuf::from(format!("{src}{}", &inside[dest.len()..])))
    }

    /// The directory the file provider watches, on this machine.
    pub fn directory(&self) -> Option<PathBuf> {
        self.outside(self.setting("providers.file.directory")?.as_str()?)
    }

    /// The single file the file provider reads, on this machine.
    pub fn file(&self) -> Option<PathBuf> {
        self.outside(self.setting("providers.file.filename")?.as_str()?)
    }
}

/// `--a.b=c`, `--a.b c` and `--a.b` (true) as a tree.
fn flags(args: &[String]) -> Value {
    let mut tree = Value::Null;
    let mut at = 0;
    while let Some(arg) = args.get(at) {
        at += 1;
        let Some(bare) = arg.strip_prefix('-').map(|a| a.trim_start_matches('-')) else { continue };
        let (key, value) = match bare.split_once('=') {
            Some((key, value)) => (key, value.to_string()),
            None => match args.get(at).filter(|next| !next.starts_with('-')) {
                Some(next) => {
                    at += 1;
                    (bare, next.clone())
                }
                None => (bare, "true".to_string()),
            },
        };
        let mut node = &mut tree;
        for part in key.split('.') {
            if !node.is_object() {
                *node = Value::Object(serde_json::Map::new());
            }
            let Value::Object(map) = node else { break };
            let name = map.keys().find(|k| k.eq_ignore_ascii_case(part)).cloned().unwrap_or_else(|| part.to_string());
            node = map.entry(name).or_insert(Value::Null);
        }
        *node = Value::String(value);
    }
    tree
}

/// Lay `over` on `base`: its leaves win, keys are matched whatever their case.
fn overlay(base: &mut Value, over: Value) {
    let Value::Object(over) = over else {
        if !over.is_null() {
            *base = over;
        }
        return;
    };
    if !base.is_object() {
        *base = Value::Object(serde_json::Map::new());
    }
    let Value::Object(map) = base else { return };
    for (key, value) in over {
        let name = map.keys().find(|k| k.eq_ignore_ascii_case(&key)).cloned().unwrap_or(key);
        overlay(map.entry(name).or_insert(Value::Null), value);
    }
}

fn lookup<'a>(tree: &'a Value, path: &str) -> Option<&'a Value> {
    let mut node = tree;
    for part in path.split('.') {
        node = node.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(part))?.1;
    }
    (!node.is_null()).then_some(node)
}

/// Where the Traefik container's file provider reads, as paths on this machine: the files, or the
/// files in the directory (and below it). Nothing when there is no Traefik container or no file
/// provider.
pub fn provider_files(host: &dyn Host, docker: &Docker) -> Vec<PathBuf> {
    let Some(running) = Running::find(host, docker) else { return Vec::new() };
    let mut files = Vec::new();
    if let Some(path) = running.file() {
        files.push(path);
    }
    if let Some(dir) = running.directory() {
        collect(host, &dir, 0, &mut files);
    }
    files
}

fn collect(host: &dyn Host, dir: &Path, depth: usize, files: &mut Vec<PathBuf>) {
    if depth > 4 {
        return;
    }
    for name in host.read_dir(dir).unwrap_or_default() {
        let path = dir.join(&name);
        match host.metadata(&path).map(|m| m.kind) {
            Ok(crate::host::FileKind::Dir) => collect(host, &path, depth + 1, files),
            Ok(crate::host::FileKind::File) if [".yml", ".yaml", ".toml"].iter().any(|e| name.ends_with(e)) => {
                files.push(path);
            }
            _ => {}
        }
    }
}

/// The running container whose image is Traefik, inspected.
/// moi's own where that runs: beside it another can only have other ports.
fn traefik_container(docker: &Docker) -> Option<Value> {
    let own = format!("/{}", crate::proxy::own::CONTAINER);
    let list = docker.containers(false).ok()?;
    match list.iter().find(|c| c["State"] == "running" && c["Names"][0] == own.as_str()) {
        Some(_) => docker.container(crate::proxy::own::CONTAINER).ok(),
        None => container_of(docker, "traefik"),
    }
}

/// The running container of an image, whatever its registry, owner and tag (`traefik`,
/// `docker.io/library/traefik:v3`), inspected.
pub fn container_of(docker: &Docker, image: &str) -> Option<Value> {
    let list = docker.containers(false).ok()?;
    let id = list.iter().filter(|c| c["State"] == "running").find_map(|c| {
        let full = c["Image"].as_str()?;
        let repo =
            full.split('@').next()?.rsplit_once(':').map_or(full, |(r, tag)| if tag.contains('/') { full } else { r });
        (repo == image || repo.ends_with(&format!("/{image}"))).then(|| c["Id"].as_str().map(str::to_string))?
    })?;
    docker.container(&id).ok()
}

/// The containers a router's backend can mean by this name: the container's own, its Compose
/// service's or its swarm service's.
fn containers_of<'a>(name: &str, containers: &'a [Value]) -> Vec<&'a Value> {
    containers
        .iter()
        .filter(|c| {
            c["Names"].as_array().is_some_and(|n| n.iter().any(|n| n == format!("/{name}").as_str()))
                || c["Labels"]["com.docker.compose.service"] == name
                || crate::docker::service_of(c) == name
        })
        .collect()
}

/// Whether what a router leads to is being deployed: its service or container is only just there, or
/// it is not there (yet), as while an app that has its address already is built for the first time.
/// A name with a dot, or `localhost`, is a machine's, and says nothing about a container.
fn deploying(backend: &Backend, containers: &[Value], services: &[Value], now: i64) -> bool {
    let (Backend::Service(name) | Backend::Container(name) | Backend::Named(name)) = backend else { return false };
    if let Some(service) = services.iter().find(|s| s["Spec"]["Name"] == name.as_str()) {
        return crate::docker::service_deployed_lately(service, now);
    }
    let found = containers_of(name, containers);
    if found.is_empty() {
        return !name.contains(['.', ':']) && name != "localhost";
    }
    found.iter().any(|c| crate::docker::container_deployed_lately(c, now))
}

/// Why a backend is paused (`0 replicas`, `stopped`), or `None` when it runs or cannot be judged.
pub fn paused(backend: &Backend, containers: &[Value], services: &[Value]) -> Option<String> {
    let replicas = |s: &Value| s["Spec"]["Mode"]["Replicated"]["Replicas"].as_u64();
    let service_named = |name: &str| services.iter().find(|s| s["Spec"]["Name"] == name);
    let containers_of = |name: &str| containers_of(name, containers);
    let stopped = |found: &[&Value]| !found.is_empty() && found.iter().all(|c| c["State"] != "running");
    match backend {
        Backend::Service(name) => {
            service_named(name).and_then(replicas).filter(|r| *r == 0).map(|_| "0 replicas".into())
        }
        Backend::Container(name) => stopped(&containers_of(name)).then(|| "stopped".into()),
        Backend::Named(name) => {
            if let Some(service) = service_named(name) {
                return (replicas(service) == Some(0)).then(|| "0 replicas".into());
            }
            stopped(&containers_of(name)).then(|| "stopped".into())
        }
        Backend::Unknown => None,
    }
}

/// The hosts Traefik routes, as the edge check derives them.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Public {
    /// `https://host/path`, in host order.
    pub urls: Vec<String>,
    /// `.home` names with a plain HTTP router, with the path to probe, in host order.
    pub lan: Vec<(String, String)>,
    /// Hosts all of whose routers have a paused backend, with why.
    pub paused: Vec<(String, String)>,
    /// The hosts among `urls` and `lan` that lead to something being deployed ([`derive`] only).
    pub deploying: BTreeSet<String>,
}

/// Settings of the derivation (`[checks.edge]` `entrypoints`, `paths`, `exclude`).
#[derive(Debug)]
pub struct Derive<'a> {
    pub entrypoints: &'a [String],
    pub paths: &'a BTreeMap<String, String>,
    pub exclude: &'a [String],
    /// What names on the LAN end in (`[routes] ending`).
    pub ending: &'a str,
}

/// A name for the LAN only: public DNS does not know it, and the server itself may not either.
fn lan_only(host: &str, ending: &str) -> bool {
    host == ending || host.strip_suffix(ending).is_some_and(|rest| rest.ends_with('.'))
}

pub fn public(routers: &[Router], containers: &[Value], services: &[Value], how: &Derive<'_>) -> Public {
    // host → (https?, live?, reasons it is paused)
    let mut hosts: BTreeMap<String, (bool, bool, BTreeSet<String>)> = BTreeMap::new();
    // the address of a pull request's preview is the pull request's to watch
    let named: Vec<String> = routers
        .iter()
        .filter_map(|r| match &r.backend {
            Backend::Service(name) | Backend::Named(name) => Some(name.clone()),
            Backend::Container(_) | Backend::Unknown => None,
        })
        .collect();
    let previews = crate::deployers::previews_among(&named, services);
    let preview = |r: &Router| match &r.backend {
        Backend::Service(name) | Backend::Named(name) => previews.contains_key(name),
        Backend::Container(_) | Backend::Unknown => false,
    };
    for r in routers.iter().filter(|r| !preview(r)) {
        let public: Vec<&String> = if r.entrypoints.is_empty() {
            how.entrypoints.iter().collect()
        } else {
            r.entrypoints.iter().filter(|e| how.entrypoints.contains(e)).collect()
        };
        if public.is_empty() {
            continue;
        }
        let https = r.tls || public.iter().any(|e| e.as_str() != "web");
        let plain = !r.tls && public.iter().any(|e| e.as_str() == "web");
        let pause = paused(&r.backend, containers, services);
        for h in &r.hosts {
            if how.exclude.iter().any(|x| x.eq_ignore_ascii_case(h)) {
                continue;
            }
            // probed over plain HTTP on this machine, which a router with TLS does not answer
            if lan_only(h, how.ending) && !plain {
                continue;
            }
            let entry = hosts.entry(h.clone()).or_default();
            entry.0 |= https;
            match &pause {
                Some(why) => {
                    entry.2.insert(why.clone());
                }
                None => entry.1 = true,
            }
        }
    }
    let mut out = Public::default();
    for (h, (https, live, reasons)) in hosts {
        if !live {
            out.paused.push((h, reasons.into_iter().collect::<Vec<_>>().join(", ")));
            continue;
        }
        let path = how.paths.get(&h).map_or("/", String::as_str);
        if lan_only(&h, how.ending) {
            let path = path.to_string();
            out.lan.push((h, path));
            continue;
        }
        out.urls.push(format!("{}://{h}{path}", if https { "https" } else { "http" }));
    }
    out
}

/// The public URLs and LAN names of `[checks.edge] public_urls = "traefik"`, read now.
pub fn derive(host: &Arc<dyn Host>, docker: &Docker, edge: &EdgeCheck, ending: &str) -> Public {
    let routers = routers(host.as_ref(), docker);
    let containers = docker.containers(true).unwrap_or_default();
    let services = docker.services().unwrap_or_default();
    let how = Derive { entrypoints: &edge.entrypoints, paths: &edge.paths, exclude: &edge.exclude, ending };
    let mut found = public(&routers, &containers, &services, &how);
    let now = crate::host::unix_seconds(host.now());
    found.deploying = routers
        .iter()
        .filter(|r| deploying(&r.backend, &containers, &services, now))
        .flat_map(|r| r.hosts.iter().map(|h| h.to_lowercase()))
        .collect();
    // served outside Traefik, probed all the same (`also`)
    for url in &edge.also {
        if !found.urls.contains(url) {
            found.urls.push(url.clone());
        }
    }
    found
}

/// `paused: a, b (0 replicas), c (stopped)`: hosts grouped by reason, in host order.
pub fn paused_note(paused: &[(String, String)]) -> Option<String> {
    if paused.is_empty() {
        return None;
    }
    let mut groups: Vec<(&str, Vec<&str>)> = Vec::new();
    for (host, why) in paused {
        match groups.iter_mut().find(|(w, _)| *w == why.as_str()) {
            Some((_, hosts)) => hosts.push(host),
            None => groups.push((why, vec![host])),
        }
    }
    let parts: Vec<String> = groups.iter().map(|(why, hosts)| format!("{} ({why})", hosts.join(", "))).collect();
    Some(format!("paused: {}", parts.join(", ")))
}
