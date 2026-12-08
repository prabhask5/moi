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
    /// The host of a file-provider server URL (`http://shortless-app:3000`): a container, a compose
    /// service or a swarm service of that name, or something else.
    Named(String),
    /// Not known (another provider's service, no URL).
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Router {
    pub name: String,
    /// The hosts of a rule made of `Host(…)` terms only; empty for any other rule.
    pub hosts: Vec<String>,
    /// Empty: every entrypoint (Traefik's default).
    pub entrypoints: Vec<String>,
    pub tls: bool,
    pub backend: Backend,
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
        if labels.get("com.docker.swarm.task.id").is_some() {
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

fn parse(path: &Path, text: &str) -> Value {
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
                hosts: r["rule"].as_str().map(rule_hosts).unwrap_or_default(),
                entrypoints: strings(&r["entryPoints"]),
                tls: !r["tls"].is_null(),
                backend,
                source: source.to_string(),
            }
        })
        .collect()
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
            hosts: Vec::new(),
            entrypoints: Vec::new(),
            tls: false,
            backend: backend.clone(),
            source: source.to_string(),
        });
        let value = value.as_str().unwrap_or_default();
        match setting.to_ascii_lowercase().as_str() {
            "rule" => router.hosts = rule_hosts(value),
            "entrypoints" => router.entrypoints = strings(&Value::String(value.to_string())),
            "tls" => router.tls |= value == "true",
            s if s.starts_with("tls.") => router.tls = true,
            _ => {}
        }
    }
    by_name.into_values().collect()
}

/// Where the Traefik container's file provider reads, as paths on this machine: the files, or the
/// files in the directory (and below it). Nothing when there is no Traefik container or no file
/// provider.
pub fn provider_files(host: &dyn Host, docker: &Docker) -> Vec<PathBuf> {
    let Some(inspected) = traefik_container(docker) else { return Vec::new() };
    let mounts: Vec<(String, String)> = inspected["Mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|m| Some((m["Source"].as_str()?.to_string(), m["Destination"].as_str()?.to_string())))
        .collect();
    let outside = |inside: &str| -> Option<PathBuf> {
        mounts
            .iter()
            .filter(|(_, dest)| inside == dest || inside.starts_with(&format!("{}/", dest.trim_end_matches('/'))))
            .max_by_key(|(_, dest)| dest.len())
            .map(|(src, dest)| PathBuf::from(format!("{src}{}", &inside[dest.len()..])))
    };
    let mut args: Vec<String> = Vec::new();
    for part in [&inspected["Config"]["Entrypoint"], &inspected["Config"]["Cmd"], &inspected["Args"]] {
        args.extend(part.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string));
    }
    let flag = |name: &str| -> Option<String> {
        args.iter().enumerate().find_map(|(i, a)| {
            let lower = a.to_ascii_lowercase();
            let bare = lower.trim_start_matches('-');
            if let Some(value) = bare.strip_prefix(&format!("{name}=")) {
                let offset = a.len() - value.len();
                return Some(a[offset..].to_string());
            }
            (bare == name).then(|| args.get(i + 1).cloned()).flatten()
        })
    };
    let (mut directory, mut filename) = (flag("providers.file.directory"), flag("providers.file.filename"));
    if directory.is_none() && filename.is_none() {
        let candidates = match flag("configfile") {
            Some(file) => vec![file],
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
            let Some(path) = outside(&inside) else { continue };
            let Ok(text) = host.read_to_string(&path) else { continue };
            let doc = parse(&path, &text);
            let file = &doc["providers"]["file"];
            directory = file["directory"].as_str().map(str::to_string);
            filename = file["filename"].as_str().map(str::to_string);
            break;
        }
    }
    let mut files = Vec::new();
    if let Some(path) = filename.as_deref().and_then(outside) {
        files.push(path);
    }
    if let Some(dir) = directory.as_deref().and_then(outside) {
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
fn traefik_container(docker: &Docker) -> Option<Value> {
    let list = docker.containers(false).ok()?;
    let id = list.iter().find_map(|c| {
        let image = c["Image"].as_str()?;
        let repo = image.split('@').next()?.rsplit_once(':').map_or(
            image,
            |(r, tag)| {
                if tag.contains('/') { image } else { r }
            },
        );
        (repo == "traefik" || repo.ends_with("/traefik")).then(|| c["Id"].as_str().map(str::to_string))?
    })?;
    docker.container(&id).ok()
}

/// Why a backend is paused (`0 replicas`, `stopped`), or `None` when it runs or cannot be judged.
pub fn paused(backend: &Backend, containers: &[Value], services: &[Value]) -> Option<String> {
    let replicas = |s: &Value| s["Spec"]["Mode"]["Replicated"]["Replicas"].as_u64();
    let service_named = |name: &str| services.iter().find(|s| s["Spec"]["Name"] == name);
    let containers_of = |name: &str| -> Vec<&Value> {
        containers
            .iter()
            .filter(|c| {
                c["Names"].as_array().is_some_and(|n| n.iter().any(|n| n == format!("/{name}").as_str()))
                    || c["Labels"]["com.docker.compose.service"] == name
                    || c["Labels"]["com.docker.swarm.service.name"] == name
            })
            .collect()
    };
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
}

/// Settings of the derivation (`[checks.edge]` `entrypoints`, `paths`, `exclude`).
#[derive(Debug)]
pub struct Derive<'a> {
    pub entrypoints: &'a [String],
    pub paths: &'a BTreeMap<String, String>,
    pub exclude: &'a [String],
}

/// A name for the LAN only: public DNS does not know it, and the server itself may not either.
fn lan_only(host: &str) -> bool {
    host == "home" || host.ends_with(".home")
}

pub fn public(routers: &[Router], containers: &[Value], services: &[Value], how: &Derive<'_>) -> Public {
    // host → (https?, live?, reasons it is paused)
    let mut hosts: BTreeMap<String, (bool, bool, BTreeSet<String>)> = BTreeMap::new();
    for r in routers {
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
            if lan_only(h) && !plain {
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
        if lan_only(&h) {
            let path = path.to_string();
            out.lan.push((h, path));
            continue;
        }
        out.urls.push(format!("{}://{h}{path}", if https { "https" } else { "http" }));
    }
    out
}

/// The public URLs and LAN names of `[checks.edge] public_urls = "traefik"`, read now.
pub fn derive(host: &Arc<dyn Host>, docker: &Docker, edge: &EdgeCheck) -> Public {
    let routers = routers(host.as_ref(), docker);
    let containers = docker.containers(true).unwrap_or_default();
    let services = docker.services().unwrap_or_default();
    let how = Derive { entrypoints: &edge.entrypoints, paths: &edge.paths, exclude: &edge.exclude };
    let mut found = public(&routers, &containers, &services, &how);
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
