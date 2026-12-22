//! moi's routes in Traefik: one file of moi's own, `moi.yml`, in the directory the running Traefik's
//! file provider watches. The file is written whole from moi's routes each time; its first line says
//! whose it is and the lines after it record the routes, so the file is its own record.
//!
//! Spec: ARCHITECTURE.md § Proxy routes (Traefik).

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value, json};

use super::{Applied, Doors, Entry, Error, Found, Kind, Name, Owner, PROBE_STATUS, Paths, Result, Route, To, Write};
use crate::docker::{Docker, LogOptions};
use crate::host::{FileKind, Host, unix_seconds};
use crate::traefik::{self as reader, Backend, Router, Running};
use crate::yaml;

/// moi's file in the provider's directory.
pub const FILE: &str = "moi.yml";

/// The first line of moi's file. A `moi.yml` that starts otherwise is somebody else's.
pub const MARK: &str =
    "# moi's routes, written by moi from the records below. Change them with moi: this file is rewritten whole.";

/// Spellings a path is refused in whatever it names, on a route that refuses paths or lets only some
/// through: an encoded slash, backslash or semicolon, a NUL, a backslash, a semicolon. Traefik matches
/// a path with its dot segments and doubled slashes resolved and its other escapes decoded, but leaves
/// these as they came, and an application behind it may read them as a slash or cut the path there.
const ODD: &str = r"(?i)(%2f|%5c|%3b|%00|\x00|\\|;)";

/// The sections of a dynamic file whose parts Traefik refuses when they are there and hold nothing.
const SECTIONS: [&str; 3] = ["http", "tcp", "udp"];

/// A file that stops every reload of Traefik's file provider, moi's file included, by the one fault
/// [`repair`] takes away: sections that are there and hold nothing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Broken {
    pub file: PathBuf,
    /// What is wrong with it.
    pub error: String,
}

#[derive(Debug)]
pub struct Traefik {
    host: Arc<dyn Host>,
    docker: Docker,
    running: Running,
    /// The provider's directory, on this machine.
    directory: PathBuf,
}

/// The directory moi can write its file into, or why this Traefik has none.
fn directory(host: &dyn Host, running: &Running) -> std::result::Result<PathBuf, String> {
    let name = running.name();
    let Some(inside) = running.setting("providers.file.directory").and_then(Value::as_str) else {
        return Err(match running.setting("providers.file.filename").and_then(Value::as_str) {
            Some(file) => format!(
                "{name}'s file provider reads the single file {file}: moi adds a file of its own and needs a directory (providers.file.directory, with watch)"
            ),
            None => format!(
                "{name} has no file provider: moi needs providers.file.directory (with watch) in its static configuration"
            ),
        });
    };
    let watch = running.setting("providers.file.watch").and_then(Value::as_str);
    if watch.is_some_and(|w| w.eq_ignore_ascii_case("false")) {
        return Err(format!(
            "{name}'s file provider does not watch {inside} (providers.file.watch is false), so a new file would not be read"
        ));
    }
    let Some(outside) = running.outside(inside) else {
        return Err(format!(
            "{inside}, the directory {name} reads routes from (its file provider), is not mounted from this server, so moi has nowhere to write its routes: mount it from a directory of this server in {name}'s compose file"
        ));
    };
    match host.metadata(&outside) {
        Ok(md) if md.kind == FileKind::Dir => Ok(outside),
        _ => Err(format!("{} (mounted as {inside} in {name}) is not a directory", outside.display())),
    }
}

/// The Traefik that runs here, and whether moi can write to it.
pub(super) fn found(host: &Arc<dyn Host>, docker: &Docker) -> Option<Found> {
    let running = Running::find(host.as_ref(), docker)?;
    let write = match directory(host.as_ref(), &running) {
        Err(why) => Write::No(why),
        Ok(dir) => match host.read_to_string(&dir.join(FILE)) {
            Ok(text) if text.lines().next() != Some(MARK) => Write::No(format!(
                "{} is there and moi did not write it, so moi leaves it as it is and writes no routes: move it away if nothing uses it",
                dir.join(FILE).display()
            )),
            _ => Write::Ready,
        },
    };
    Some(Found { kind: Kind::Traefik, container: running.name(), write })
}

fn under<'a>(node: &'a Value, path: &str) -> Option<&'a Value> {
    let mut node = node;
    for part in path.split('.') {
        node = node.as_object()?.iter().find(|(k, _)| k.eq_ignore_ascii_case(part))?.1;
    }
    Some(node)
}

/// The entry point that listens on a port (`:80`, `0.0.0.0:443/tcp`), with its settings.
fn entry_point(running: &Running, port: u16) -> Option<(String, &Value)> {
    let points = running.setting("entrypoints")?.as_object()?;
    points.iter().find_map(|(name, point)| {
        let address = under(point, "address")?.as_str()?;
        let (address, protocol) = address.split_once('/').unwrap_or((address, "tcp"));
        let listens = address.rsplit_once(':')?.1.parse() == Ok(port) && protocol.eq_ignore_ascii_case("tcp");
        listens.then(|| (name.clone(), point))
    })
}

/// What every route's routers are written with: the entry points and how a certificate is asked for.
#[derive(Debug, Clone)]
struct Plan {
    /// The entry point on port 80, or why plain HTTP cannot be answered.
    plain: std::result::Result<String, String>,
    /// The entry point on port 443, or why HTTPS cannot be answered.
    tls: std::result::Result<String, String>,
    /// The certificate resolver a TLS router names; none when the entry point names one itself, or
    /// when Traefik has none or several.
    resolver: Option<String>,
}

impl Plan {
    fn of(running: &Running) -> Self {
        let name = running.name();
        let plain = match entry_point(running, 80) {
            None => Err(format!("{name} has no entry point on port 80, so it cannot answer plain HTTP")),
            Some((point, settings)) => match under(settings, "http.redirections.entrypoint.to") {
                Some(to) => Err(format!(
                    "{name} redirects everything on its entry point {point} to {}: no name can be answered over plain HTTP there",
                    to.as_str().unwrap_or("another one")
                )),
                None => Ok(point),
            },
        };
        let secure = entry_point(running, 443);
        let own = secure.as_ref().is_some_and(|(_, settings)| under(settings, "http.tls.certresolver").is_some());
        let resolvers: Vec<&String> = running
            .setting("certificatesresolvers")
            .and_then(Value::as_object)
            .into_iter()
            .flatten()
            .map(|(k, _)| k)
            .collect();
        let resolver = match resolvers.as_slice() {
            [one] if !own => Some((*one).clone()),
            _ => None,
        };
        let tls = secure
            .map(|(point, _)| point)
            .ok_or_else(|| format!("{name} has no entry point on port 443, so it cannot answer HTTPS"));
        Self { plain, tls, resolver }
    }
}

/// A name for a router, service or middleware of a route: `moi_<host with _ for .>`, and `__<part>`
/// for what belongs to it. A deploying tool's names (`<app>-router-<n>`) hold no underscore, a host name holds
/// none either, so neither two hosts nor a host and a part can give the same name.
fn named(host: &str, part: &str) -> String {
    let base = format!("moi_{}", host.replace('.', "_"));
    if part.is_empty() { base } else { format!("{base}__{part}") }
}

/// The dynamic configuration of all of moi's routes. Every leaf is a string, as the file is read back.
fn document(entries: &BTreeMap<String, Entry>, plan: &Plan) -> Value {
    let (mut routers, mut services, mut middlewares) = (Map::new(), Map::new(), Map::new());
    let nobody = json!(["255.255.255.255/32"]);
    for (host, entry) in entries {
        let route = &entry.route;
        // where a request that is let through goes
        let (service, through): (String, Vec<String>) = match &route.to {
            To::Redirect(address) => {
                let name = named(host, "redirect");
                middlewares.insert(name.clone(), json!({ "redirectRegex": { "regex": ".*", "replacement": address } }));
                ("noop@internal".into(), vec![name])
            }
            To::Container { port, .. } | To::Host { port } => {
                let url = format!("http://{}:{port}", entry.at);
                services.insert(named(host, ""), json!({ "loadBalancer": { "servers": [{ "url": url }] } }));
                (named(host, ""), Vec::new())
            }
        };
        let refused = vec!["moi_refuse".to_string()];
        let probed = vec!["moi_probe".to_string()];
        let alternatives = route.alternatives();
        let over = entry.over.then_some(super::OVER);
        // (part, the rest of the rule, priority, middlewares)
        let mut parts: Vec<(&str, String, Option<u32>, &Vec<String>)> = Vec::new();
        match &route.paths {
            Paths::All => parts.push(("", String::new(), over, &through)),
            Paths::Refuse(_) => {
                parts.push(("", String::new(), over, &through));
                let rule = format!(" && PathRegexp(`(?i)^/+({alternatives})(/|$)`)");
                parts.push(("refused", rule, Some(100_000), &refused));
            }
            Paths::Only(_) => {
                parts.push(("", String::new(), over, &refused));
                let rule = format!(" && PathRegexp(`^/+({alternatives})(/|$)`)");
                parts.push(("only", rule, Some(100_000), &through));
            }
        }
        if route.paths != Paths::All {
            parts.push(("odd", format!(" && PathRegexp(`{ODD}`)"), Some(200_000), &refused));
        }
        parts.push(("probe", format!(" && Path(`{}`)", entry.probe()), Some(300_000), &probed));
        // every router once per scheme: one without TLS never answers a TLS request, so a refusal
        // that existed only there would not hold over HTTPS
        let schemes = [
            (route.scheme.plain(), "http", plan.plain.as_deref().unwrap_or("web"), None),
            (route.scheme.tls(), "https", plan.tls.as_deref().unwrap_or("websecure"), Some(&plan.resolver)),
        ];
        for (on, scheme, point, tls) in schemes {
            if !on {
                continue;
            }
            for (part, rest, priority, with) in &parts {
                let mut router = Map::new();
                router.insert("rule".into(), json!(format!("Host(`{host}`){rest}")));
                router.insert("entryPoints".into(), json!([point]));
                router.insert("service".into(), json!(service));
                if let Some(priority) = priority {
                    router.insert("priority".into(), json!(priority.to_string()));
                }
                if !with.is_empty() {
                    router.insert("middlewares".into(), json!(with));
                }
                if let Some(resolver) = tls {
                    router.insert("tls".into(), resolver.as_ref().map_or(json!({}), |r| json!({ "certResolver": r })));
                }
                let name = if part.is_empty() { scheme.to_string() } else { format!("{scheme}_{part}") };
                routers.insert(named(host, &name), Value::Object(router));
            }
        }
    }
    if entries.values().any(|e| e.route.paths != Paths::All) {
        middlewares.insert("moi_refuse".into(), json!({ "ipAllowList": { "sourceRange": nobody } }));
    }
    let status = PROBE_STATUS.to_string();
    middlewares
        .insert("moi_probe".into(), json!({ "ipAllowList": { "sourceRange": nobody, "rejectStatusCode": status } }));
    let mut http = Map::new();
    http.insert("routers".into(), Value::Object(routers));
    http.insert("middlewares".into(), Value::Object(middlewares));
    if !services.is_empty() {
        http.insert("services".into(), Value::Object(services));
    }
    json!({ "http": http })
}

/// Plain block YAML of a tree of maps, lists and strings: keys as they are, every string in single
/// quotes.
fn emit(node: &Value, indent: usize, out: &mut String) {
    let pad = " ".repeat(indent);
    let quoted = |v: &Value| format!("'{}'", v.as_str().unwrap_or_default().replace('\'', "''"));
    match node {
        Value::Object(map) => {
            for (key, value) in map {
                match value {
                    Value::Object(inner) if inner.is_empty() => out.push_str(&format!("{pad}{key}: {{}}\n")),
                    Value::Object(_) | Value::Array(_) => {
                        out.push_str(&format!("{pad}{key}:\n"));
                        emit(value, indent + 2, out);
                    }
                    other => out.push_str(&format!("{pad}{key}: {}\n", quoted(other))),
                }
            }
        }
        Value::Array(items) => {
            for item in items {
                if item.is_object() {
                    let mut inner = String::new();
                    emit(item, indent + 2, &mut inner);
                    out.push_str(&format!("{pad}- {}", inner.trim_start()));
                } else {
                    out.push_str(&format!("{pad}- {}\n", quoted(item)));
                }
            }
        }
        _ => {}
    }
}

/// The whole text of moi's file, or why it is not written: it is read back with moi's own reader, and
/// a text that does not give back the configuration and the routes it was made from never reaches
/// the directory.
fn text(entries: &BTreeMap<String, Entry>, plan: &Plan) -> Result<String> {
    let doc = document(entries, plan);
    let mut out = format!("{MARK}\n");
    for entry in entries.values() {
        out.push_str(&entry.line());
        out.push('\n');
    }
    emit(&doc, 0, &mut out);
    if yaml::parse(&out) != doc || records(&out).as_ref().ok() != Some(entries) {
        return Err(Error::Invalid(format!(
            "the text of {FILE} does not read back as the routes it was written from, and was not written"
        )));
    }
    Ok(out)
}

/// The routes a text of moi's file records.
fn records(text: &str) -> std::result::Result<BTreeMap<String, Entry>, String> {
    let mut entries = BTreeMap::new();
    for line in text.lines().skip(1).take_while(|l| l.starts_with('#')) {
        if let Some(entry) = Entry::of(line) {
            let entry = entry?;
            entries.insert(entry.route.host.clone(), entry);
        }
    }
    Ok(entries)
}

/// Sections of a dynamic file that are there and hold nothing (`routers: {}` under `http`, a bare
/// `http:`), as `http.routers` or `http`: Traefik refuses such a file ("cannot be a standalone
/// element").
fn empty_sections(doc: &Value) -> Vec<String> {
    let hollow = |v: &Value| v.is_null() || v.as_object().is_some_and(Map::is_empty);
    let mut found = Vec::new();
    for section in SECTIONS {
        let Some(node) = doc.get(section) else { continue };
        if hollow(node) {
            found.push(section.to_string());
            continue;
        }
        for (key, value) in node.as_object().into_iter().flatten() {
            if hollow(value) {
                found.push(format!("{section}.{key}"));
            }
        }
    }
    found
}

/// The files in Traefik's directory that stop its reloads by the one fault moi knows by reading:
/// sections that hold nothing. A deploying tool may write `routers: {}` for an application without a domain.
pub fn broken(host: &dyn Host, docker: &Docker) -> Vec<Broken> {
    let mut found = Vec::new();
    for file in reader::provider_files(host, docker) {
        if file.extension().is_some_and(|e| e == "toml") {
            continue;
        }
        let Ok(text) = host.read_to_string(&file) else { continue };
        let empty = empty_sections(&yaml::parse(&text));
        if !empty.is_empty() {
            let verb = if empty.len() == 1 { "is" } else { "are" };
            let error = format!(
                "{} {verb} there and empty: Traefik refuses the file, and with it every reload",
                empty.join(", ")
            );
            found.push(Broken { file, error });
        }
    }
    found
}

/// Take the empty sections out of a file of somebody else's, and nothing else: the lines `key: {}` and
/// `key:` right under `http`, `tcp` or `udp`, and such a section when nothing is left in it. Every
/// other line stays byte for byte. The file as it was is kept in `keep` first. `false` when the file
/// has no such fault, or when taking the lines out would change anything else: then nothing is
/// written.
pub fn repair(host: &dyn Host, file: &Path, keep: &Path) -> Result<bool> {
    let before = host.read_to_string(file)?;
    let doc = yaml::parse(&before);
    let empty = empty_sections(&doc);
    if empty.is_empty() {
        return Ok(false);
    }
    // what the file must mean afterwards
    let mut wanted = doc.clone();
    for path in &empty {
        let (map, key) = match path.split_once('.') {
            Some((section, key)) => (wanted[section].as_object_mut(), key),
            None => (wanted.as_object_mut(), path.as_str()),
        };
        if let Some(map) = map {
            map.remove(key);
        }
    }
    for section in SECTIONS {
        if wanted.get(section).and_then(Value::as_object).is_some_and(Map::is_empty)
            && let Some(map) = wanted.as_object_mut()
        {
            map.remove(section);
        }
    }
    let lines: Vec<&str> = before.lines().collect();
    let significant = |l: &str| !l.trim().is_empty() && !l.trim_start().starts_with('#');
    let indent = |l: &str| l.len() - l.trim_start().len();
    let key = |l: &str| l.trim().split(':').next().unwrap_or_default().trim().to_string();
    let mut gone = vec![false; lines.len()];
    let mut section: Option<String> = None;
    for (i, line) in lines.iter().enumerate() {
        if !significant(line) {
            continue;
        }
        // only a line with nothing below it
        let alone = lines[i + 1..].iter().find(|l| significant(l)).is_none_or(|n| indent(n) <= indent(line));
        if indent(line) == 0 {
            section = Some(key(line));
            gone[i] = alone && empty.contains(&key(line));
        } else if let Some(name) = &section {
            gone[i] = alone && empty.contains(&format!("{name}.{}", key(line)));
        }
    }
    // a section whose every line went
    let tops: Vec<usize> = (0..lines.len()).filter(|&i| significant(lines[i]) && indent(lines[i]) == 0).collect();
    for (n, &top) in tops.iter().enumerate() {
        let end = tops.get(n + 1).copied().unwrap_or(lines.len());
        let mut below = (top + 1..end).filter(|&j| significant(lines[j])).peekable();
        if SECTIONS.contains(&key(lines[top]).as_str()) && below.peek().is_some() && below.all(|j| gone[j]) {
            gone[top] = true;
        }
    }
    let mut after: String = lines.iter().zip(&gone).filter(|(_, g)| !**g).map(|(l, _)| format!("{l}\n")).collect();
    if !before.ends_with('\n') && after.ends_with('\n') {
        after.pop();
    }
    let nothing = |v: &Value| v.as_object().is_none_or(Map::is_empty);
    let read = yaml::parse(&after);
    if read != wanted && !(nothing(&read) && nothing(&wanted)) {
        return Ok(false);
    }
    host.create_dir_all(keep, 0o700)?;
    let name = file.file_name().and_then(|n| n.to_str()).unwrap_or(FILE);
    host.write(
        &keep.join(format!("{name}.{}", crate::archive::stamp_at(unix_seconds(host.now())))),
        before.as_bytes(),
        0o600,
    )?;
    host.write(file, after.as_bytes(), host.metadata(file).map_or(0o644, |m| m.mode))?;
    Ok(true)
}

/// Whose a router of somebody else's is: another tool's where it leads to an app that tool deploys
/// ([`crate::deployers`]): by the labels of a Swarm service or of a deployed container, or, for a
/// file, by the container or service its server URL names. A file whose URL names no container here
/// (the app is stopped) is the tool's when it lies in a directory the tool mounts and names a bare
/// Docker name; one that leads to an address or a host with dots goes outside Docker, so a person
/// wrote it, wherever it lies (the proxy's folder may lie inside a tool's, with a file written by
/// hand there for another machine). The proxy is never the tool of its own folder.
fn owner(router: &Router, proxy: &str, containers: &[Value]) -> Owner {
    use crate::deployers::{By, Deployers, name_of};
    let deployers = Deployers::of(containers);
    let of = |by: Option<By>| by.map_or(Owner::Other, |by| Owner::Tool(by.who()));
    if let Some(service) = router.source.strip_prefix("label of service ") {
        return of(deployers.by_service(service));
    }
    let label = |c: &Value, key: &str| {
        ["/Config/Labels", "/Labels"]
            .iter()
            .find_map(|at| c.pointer(at))
            .and_then(|l| l[key].as_str())
            .unwrap_or_default()
            .to_string()
    };
    let named = |target: &str| {
        containers.iter().find(|c| {
            name_of(c) == target
                || crate::docker::service_of(c) == target
                || label(c, "com.docker.compose.service") == target
        })
    };
    if let Some(container) = router.source.strip_prefix("label of ") {
        return of(containers.iter().find(|c| name_of(c) == container).and_then(|c| deployers.by(c)));
    }
    match &router.backend {
        Backend::Named(target) | Backend::Container(target) => match named(target) {
            Some(c) => of(deployers.by(c)),
            None if !target.contains('.') && !target.contains(':') => of(deployers.by_dir(&router.source, proxy)),
            None => Owner::Other,
        },
        Backend::Service(service) => of(deployers.by_service(service)),
        Backend::Unknown => of(deployers.by_dir(&router.source, proxy)),
    }
}

fn backend(backend: &Backend) -> String {
    match backend {
        Backend::Container(name) => format!("container {name}"),
        Backend::Service(name) => format!("service {name}"),
        Backend::Named(name) => name.clone(),
        Backend::Unknown => "unknown".into(),
    }
}

impl Traefik {
    /// The Traefik that runs here, when moi can write to it.
    pub fn open(host: &Arc<dyn Host>, docker: &Docker) -> Result<Self> {
        let running = Running::find(host.as_ref(), docker)
            .ok_or_else(|| Error::Missing("no Traefik container runs on this machine".into()))?;
        let directory = directory(host.as_ref(), &running).map_err(Error::Missing)?;
        Ok(Self { host: Arc::clone(host), docker: docker.clone(), running, directory })
    }

    fn path(&self) -> PathBuf {
        self.directory.join(FILE)
    }

    /// moi's file as it is: its text and the routes it records. A file without the mark is not read
    /// any further.
    fn mine(&self) -> Result<(Option<String>, BTreeMap<String, Entry>)> {
        let path = self.path();
        let text = match self.host.read_to_string(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok((None, BTreeMap::new())),
            Err(e) => return Err(e.into()),
        };
        if text.lines().next() != Some(MARK) {
            return Err(Error::NotOurs(path.display().to_string()));
        }
        let entries = records(&text).map_err(|e| {
            Error::Invalid(format!(
                "{}: a route record cannot be read ({e}); the file is left as it is",
                path.display()
            ))
        })?;
        Ok((Some(text), entries))
    }

    /// Routers that are not moi's, with the names each answers for.
    fn others(&self) -> Vec<(Router, Vec<String>)> {
        let mine = self.path().display().to_string();
        reader::routers(self.host.as_ref(), &self.docker)
            .into_iter()
            .filter(|r| r.source != mine)
            .map(|r| {
                let names = reader::rule_names(&r.rule);
                (r, names)
            })
            .collect()
    }

    fn doors(&self) -> Doors {
        Doors {
            plain: super::published(&self.running.container, 80),
            tls: super::published(&self.running.container, 443),
        }
    }

    /// What Traefik logged about its files since a moment: each file as it is on this machine, and
    /// the error.
    fn complaints(&self, since: i64) -> Vec<(PathBuf, String)> {
        let options = LogOptions { since: Some(since), tail: Some(200) };
        let Ok((out, err)) = self.docker.logs(&self.running.name(), &options) else { return Vec::new() };
        let inside = self.running.setting("providers.file.directory").and_then(Value::as_str).unwrap_or_default();
        let mut found: Vec<(PathBuf, String)> = Vec::new();
        for line in String::from_utf8_lossy(&out).lines().chain(String::from_utf8_lossy(&err).lines()) {
            // `… collecting file configs: /dir/file.yml: what is wrong …`, in text, logfmt or JSON
            let Some((_, rest)) = line.split_once("file configs: ") else { continue };
            let Some((file, error)) = rest.split_once(": ") else { continue };
            let error = error.split(['"', '\u{1b}']).next().unwrap_or(error).trim_end_matches('\\').trim();
            let outside = match file.strip_prefix(inside) {
                Some(below) => self.directory.join(below.trim_start_matches('/')),
                None => PathBuf::from(file),
            };
            if !found.iter().any(|(f, _)| *f == outside) {
                found.push((outside, error.to_string()));
            }
        }
        found
    }

    /// Put a text in place of moi's file (or take the file away), wait until Traefik answers as `ask`
    /// wants, and put the old text back when Traefik complains about moi's file instead.
    fn replace(
        &self,
        old: Option<&str>,
        new: Option<&str>,
        ask: impl Fn() -> std::result::Result<(), String>,
    ) -> Result<Applied> {
        let path = self.path();
        let write = |text: Option<&str>| match text {
            Some(text) => self.host.write(&path, text.as_bytes(), 0o644),
            None => self.host.remove_file(&path),
        };
        let since = unix_seconds(self.host.now()) - 1;
        write(new)?;
        let Err(why) = super::settled(&self.host, ask) else {
            return Ok(Applied { changed: true, in_force: true, why_not: None });
        };
        let complaints = self.complaints(since);
        if let Some((_, error)) = complaints.iter().find(|(file, _)| *file == path) {
            write(old)?;
            return Err(Error::Refused(format!("Traefik says of {}: {error}", path.display())));
        }
        let in_the_way = complaints
            .first()
            .map(|(file, error)| (file.clone(), error.clone()))
            .or_else(|| broken(self.host.as_ref(), &self.docker).into_iter().next().map(|b| (b.file, b.error)))
            .map(|(file, error)| format!("Traefik reloads nothing because of {}: {error}", file.display()));
        Ok(Applied { changed: true, in_force: false, why_not: Some(in_the_way.unwrap_or(why)) })
    }
}

/// moi's file for its certificate, beside the one for its routes, and the two files it names.
pub const CERTIFICATE_FILE: &str = "moi-certificate.yml";
const CERTIFICATE_MARK: &str = "# Written by moi: the certificate for the names answered inside the house. Do not edit; `moi certificate` shows it.";

impl Traefik {
    /// The certificate as Traefik's file provider reads it: two files of text beside a file that
    /// names them. Traefik takes a certificate from a file for every name in it, and leaves the default
    /// certificate and everybody else's files as they are.
    fn certificate_files(&self) -> (PathBuf, PathBuf, PathBuf) {
        let file = self.directory.join(CERTIFICATE_FILE);
        (file.clone(), file.with_extension("crt"), file.with_extension("key"))
    }

    fn theirs(&self, file: &Path) -> Result<()> {
        match self.host.read_to_string(file) {
            Ok(text) if text.lines().next() != Some(CERTIFICATE_MARK) => {
                Err(Error::NotOurs(format!("{} is there and is not moi's", file.display())))
            }
            _ => Ok(()),
        }
    }

    fn put_certificate(&self, certificate: &crate::certificate::Certificate) -> Result<String> {
        let (file, chain, key) = self.certificate_files();
        self.theirs(&file)?;
        let inside = self
            .running
            .setting("providers.file.directory")
            .and_then(Value::as_str)
            .map(|dir| dir.trim_end_matches('/').to_string())
            .ok_or_else(|| Error::Missing("Traefik's file provider has no directory".into()))?;
        self.host.write(&key, certificate.key.as_bytes(), 0o600)?;
        self.host.write(&chain, certificate.chain.as_bytes(), 0o644)?;
        // the day it runs out is in the text, so a renewed certificate is a changed file and is read again
        let text = format!(
            "{CERTIFICATE_MARK}\n# for {}, until {}\ntls:\n  certificates:\n    - certFile: {inside}/{}\n      keyFile: {inside}/{}\n",
            certificate.names.join(" "),
            crate::certificate::date(certificate.not_after),
            chain.file_name().unwrap_or_default().to_string_lossy(),
            key.file_name().unwrap_or_default().to_string_lossy(),
        );
        self.host.write(&file, text.as_bytes(), 0o644)?;
        Ok(file.to_string_lossy().into_owned())
    }
}

impl super::Proxy for Traefik {
    fn certificate_put(&self, certificate: &crate::certificate::Certificate) -> Result<String> {
        self.put_certificate(certificate)
    }

    fn certificate_remove(&self, _place: &str) -> Result<()> {
        let (file, chain, key) = self.certificate_files();
        self.theirs(&file)?;
        // the file that names them first, so Traefik never reads a name without its file
        if self.host.exists(&file) {
            self.host.remove_file(&file)?;
            let _ = self.host.remove_file(&chain);
            let _ = self.host.remove_file(&key);
        }
        Ok(())
    }

    fn list(&self) -> Result<Vec<Name>> {
        let (_, mine) = self.mine()?;
        let source = self.path().display().to_string();
        let mut names: Vec<Name> = mine
            .values()
            .map(|e| Name {
                host: e.route.host.clone(),
                to: e.to(),
                owner: Owner::Moi(e.route.key.clone()),
                source: source.clone(),
                port: None,
            })
            .collect();
        // as Docker inspects them: what each mounts is how a tool that deploys others is known
        let containers = self.docker.containers_inspect().unwrap_or_default();
        for (router, hosts) in self.others() {
            for host in hosts {
                if names.iter().any(|n| n.host == host && n.source == router.source) {
                    continue;
                }
                let proxy = self.running.name();
                let owner = owner(&router, &proxy, &containers);
                names.push(Name {
                    host,
                    to: backend(&router.backend),
                    owner,
                    source: router.source.clone(),
                    port: router.port,
                });
            }
        }
        names.sort_by(|a, b| (&a.host, &a.source).cmp(&(&b.host, &b.source)));
        Ok(names)
    }

    fn put(&self, route: &Route) -> Result<Applied> {
        self.put_with(route, false)
    }

    fn put_over(&self, route: &Route, _keep: &std::path::Path) -> Result<Applied> {
        self.put_with(route, true)
    }

    fn remove(&self, host: &str) -> Result<Applied> {
        let (old, mut entries) = self.mine()?;
        let Some(gone) = entries.remove(host) else {
            return Ok(Applied { changed: false, in_force: true, why_not: None });
        };
        // a file with no route in it is no file: an `http:` that holds nothing stops every reload
        let new = if entries.is_empty() { None } else { Some(text(&entries, &Plan::of(&self.running))?) };
        let doors = self.doors();
        let probe = gone.probe();
        let ask = || super::probed(&self.host, &doors, &gone.route, &probe, |status| status != PROBE_STATUS);
        self.replace(old.as_deref(), new.as_deref(), ask)
    }
}

impl Traefik {
    /// `over`: the user said that this route answers in place of somebody else's. A route that was
    /// put so stays so.
    fn put_with(&self, route: &Route, over: bool) -> Result<Applied> {
        route.check()?;
        let (old, mut entries) = self.mine()?;
        let over = over || entries.get(&route.host).is_some_and(|e| e.over);
        let other = self.others().into_iter().find(|(_, names)| names.contains(&route.host));
        if let (Some((router, _)), false) = (&other, over) {
            let by = format!("router {} ({})", router.name, router.source);
            return Err(Error::Taken { host: route.host.clone(), by });
        }
        // nobody else is on the name any more: the route needs no precedence
        let over = over && other.is_some();
        let plan = Plan::of(&self.running);
        for (on, point) in [(route.scheme.plain(), &plan.plain), (route.scheme.tls(), &plan.tls)] {
            if let (true, Err(why)) = (on, point) {
                return Err(Error::Missing(why.clone()));
            }
        }
        let at = super::reach(&self.docker, &self.running.container, &route.to)?;
        let entry = Entry { route: route.clone(), at, over };
        let probe = entry.probe();
        entries.insert(route.host.clone(), entry);
        let new = text(&entries, &plan)?;
        let doors = self.doors();
        let ask = || super::probed(&self.host, &doors, route, &probe, |status| status == PROBE_STATUS);
        if old.as_deref() == Some(new.as_str()) {
            let why_not = ask().err();
            return Ok(Applied { changed: false, in_force: why_not.is_none(), why_not });
        }
        self.replace(old.as_deref(), Some(&new), ask)
    }
}
