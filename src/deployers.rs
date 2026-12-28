//! Apps another tool deploys: one general rule, judged by the signs any orchestrator leaves, never by
//! a tool's name.
//! ARCHITECTURE.md § Routes (Deployed by another tool).
//!
//! - A deployer is a running container, or a Swarm task, that mounts the Docker socket and folders of
//!   this machine, and deploys something by one of the two signs below. It is an app like any other
//!   itself: never deployed by another tool.
//! - A Compose project whose working directory is inside one of a deployer's folders is that
//!   deployer's (it starts containers, and keeps their files there).
//! - Every other Swarm service, and its tasks, is a deployer's only when that deployer runs in the
//!   Swarm itself. Where none does, a Swarm service is the user's (`docker stack deploy` by hand), and
//!   treated like any container.
//!
//! moi leaves what a deployer deploys to it: no name at home, no card, no network, no question, no
//! cleanup, no storage placement. A name the user asked for himself (`moi route add`, `moi route
//! edit`) is his choice and stays. Backups still dump its databases: data is never left to a tool.

use std::collections::BTreeMap;

use serde_json::Value;

/// Where the Docker socket is mounted from.
const SOCKETS: [&str; 2] = ["/var/run/docker.sock", "/run/docker.sock"];

/// Directories too wide to say a tool keeps its apps in them: every project would be inside.
const TOO_WIDE: [&str; 9] = ["/", "/etc", "/opt", "/srv", "/home", "/root", "/var", "/var/lib", "/data"];

/// A container or Swarm task that deploys others: it mounts the Docker socket, and folders beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    /// Its name: the Swarm service's where it is a task of one, else the container's.
    pub name: String,
    pub socket: String,
    /// The folders it mounts from this machine, but the socket.
    pub dirs: Vec<String>,
    /// It runs in the Swarm: every other Swarm service is its.
    pub swarm: bool,
}

/// Who deploys something moi leaves alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    /// A Swarm service, or a task of one, where a deployer runs in the Swarm.
    Swarm { name: String },
    /// The deployer that mounts the socket and the folder the project is in.
    Tool { name: String, socket: String, dir: String },
}

impl By {
    /// The deployer's name.
    pub fn name(&self) -> &str {
        match self {
            By::Swarm { name } | By::Tool { name, .. } => name,
        }
    }

    /// Who it is, in words: "deployer, which runs in the Swarm with the Docker socket", "the container
    /// coolify (it mounts … and …)".
    pub fn who(&self) -> String {
        match self {
            By::Swarm { name } => format!("{name}, which runs in the Swarm with the Docker socket"),
            By::Tool { name, socket, dir } => format!("the container {name} (it mounts {socket} and {dir})"),
        }
    }

    /// What moi says of what it leaves alone, where it says why it does nothing for it.
    pub fn reason(&self) -> String {
        match self {
            By::Swarm { name } => {
                format!("deployed in the Swarm by {name}, which runs there with the Docker socket: left to it")
            }
            By::Tool { .. } => format!("deployed by {}: left to it", self.who()),
        }
    }
}

/// The deployers on this machine, from Docker's containers and Swarm services (as it lists them,
/// inspects them, or as the snapshot keeps them).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Deployers {
    pub tools: Vec<Tool>,
}

use crate::docker::labels;

fn label<'a>(c: &'a Value, key: &str) -> &'a str {
    labels(c)[key].as_str().unwrap_or_default()
}

/// A container's name in any of Docker's forms.
pub fn name_of(c: &Value) -> String {
    let name = c["Name"]
        .as_str()
        .or_else(|| c["Names"].as_array().and_then(|n| n.first()).and_then(Value::as_str))
        .or_else(|| c["name"].as_str())
        .unwrap_or_default();
    name.trim_start_matches('/').to_string()
}

/// Whether it runs; a form that does not say (the snapshot's) counts as running.
fn running(c: &Value) -> bool {
    match (&c["State"], &c["state"]) {
        (Value::Object(state), _) => state["Running"].as_bool().unwrap_or(true),
        (Value::String(state), _) | (_, Value::String(state)) => state == "running",
        _ => true,
    }
}

/// The mounts of a container, a task, or a service's spec, in any of Docker's forms.
fn mounts(c: &Value) -> impl Iterator<Item = &Value> {
    c["Mounts"]
        .as_array()
        .or_else(|| c["mounts"].as_array())
        .or_else(|| c.pointer("/Spec/TaskTemplate/ContainerSpec/Mounts").and_then(Value::as_array))
        .into_iter()
        .flatten()
}

/// Whether a mount is read-only, in any of Docker's forms (`RW: false`, `ReadOnly: true`, `ro: true`).
fn read_only(m: &Value) -> bool {
    m["RW"] == false || m["ReadOnly"] == true || m["ro"] == true
}

fn source_of(m: &Value) -> Option<String> {
    let source = m["Source"].as_str().or_else(|| m["source"].as_str())?.trim_end_matches('/');
    source.starts_with('/').then(|| source.to_string())
}

/// The image of a container, a task or a service, in any of Docker's forms.
fn image_of(c: &Value) -> &str {
    c["image"]
        .as_str()
        .or_else(|| c.pointer("/Config/Image").and_then(Value::as_str))
        .or_else(|| c.pointer("/Spec/TaskTemplate/ContainerSpec/Image").and_then(Value::as_str))
        .unwrap_or_default()
}

/// Where a path inside a container is on this machine: through the mount that holds it, the one
/// deepest inside where several do.
fn on_host(c: &Value, inside_it: &str) -> Option<String> {
    mounts(c)
        .filter_map(|m| {
            let at = ["Destination", "destination", "Target"].iter().find_map(|key| m[*key].as_str())?;
            let at = at.trim_end_matches('/');
            let rest = inside_it.strip_prefix(at).filter(|rest| rest.is_empty() || rest.starts_with('/'))?;
            Some((at.len(), format!("{}{rest}", source_of(m)?)))
        })
        .max_by_key(|(depth, _)| *depth)
        .map(|(_, path)| path)
}

/// The sources of its mounts from this machine (a container's, a task's, or a service's spec).
fn sources(c: &Value) -> Vec<String> {
    mounts(c).filter_map(source_of).collect()
}

/// The sources it mounts read-write: only what it can write in can it deploy into.
fn writable(c: &Value) -> Vec<String> {
    mounts(c).filter(|m| !read_only(m)).filter_map(source_of).collect()
}

/// Whether `path` is `dir` or inside it.
pub fn inside(path: &str, dir: &str) -> bool {
    let path = path.trim_end_matches('/');
    path == dir || path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

/// Whether this describes a Swarm service, in any of Docker's forms.
fn is_service(c: &Value) -> bool {
    c["Spec"].is_object() || !c["replicas"].is_null() || !c["mode"].is_null()
}

/// What the rule reads of one container, task or service.
struct Item {
    /// The container's name, or the service's.
    name: String,
    /// The Swarm service it is or belongs to; empty outside the Swarm.
    service: String,
    workdir: String,
    running: bool,
    sources: Vec<String>,
    writable: Vec<String>,
}

impl Item {
    fn of(c: &Value) -> Self {
        let is_service = is_service(c);
        let name = if is_service {
            c.pointer("/Spec/Name")
                .and_then(Value::as_str)
                .unwrap_or_else(|| c["name"].as_str().unwrap_or_default())
                .to_string()
        } else {
            name_of(c)
        };
        let task = crate::docker::service_of(c);
        let service = if is_service {
            name.clone()
        } else if !task.is_empty() {
            task.to_string()
        } else if crate::docker::is_task(c) {
            name.split('.').next().unwrap_or_default().to_string()
        } else {
            String::new()
        };
        Item {
            name,
            service,
            workdir: label(c, "com.docker.compose.project.working_dir").to_string(),
            running: is_service || running(c),
            sources: sources(c),
            writable: writable(c),
        }
    }

    /// The name a deployer goes by: its service's in the Swarm.
    fn own(&self) -> &str {
        if self.service.is_empty() { &self.name } else { &self.service }
    }
}

impl Deployers {
    /// The deployers among `items`: containers and Swarm services, in any of Docker's forms. Where the
    /// machine can be asked, [`Deployers::on`] also counts its filesystems' mount points as too wide.
    pub fn of(items: &[Value]) -> Self {
        Self::with(items, &[])
    }

    /// [`Deployers::of`] on `host`: a folder that is a filesystem's mount point (from
    /// `/proc/self/mountinfo`) is too wide to make a container a deployer, as `/opt` is: Homepage
    /// mounts the socket and the whole data disk for its disk widget, which must not make every Compose
    /// project on that disk "deployed by homepage".
    pub fn on(host: &dyn crate::host::Host, items: &[Value]) -> Self {
        let points: Vec<String> =
            crate::snapshot::mounts(host).into_iter().map(|m| m.target).filter(|t| t != "/").collect();
        Self::with(items, &points)
    }

    fn with(items: &[Value], points: &[String]) -> Self {
        let items: Vec<Item> = items.iter().map(Item::of).collect();
        let mut tools: Vec<Tool> = Vec::new();
        for it in items.iter().filter(|it| it.running) {
            let Some(socket) = it.sources.iter().find(|s| SOCKETS.contains(&s.as_str())) else { continue };
            let dirs: Vec<String> = it
                .writable
                .iter()
                .filter(|s| !SOCKETS.contains(&s.as_str()) && !TOO_WIDE.contains(&s.as_str()))
                .filter(|s| !points.contains(s))
                .filter(|s| !s.starts_with("/var/lib/docker/"))
                .cloned()
                .collect();
            let name = it.own().to_string();
            if dirs.is_empty() || tools.iter().any(|t| t.name == name) {
                continue;
            }
            let swarm = !it.service.is_empty();
            // it deploys something: a Compose project in its folders, or (in the Swarm) another service
            let projects = items
                .iter()
                .any(|o| o.own() != name && !o.workdir.is_empty() && dirs.iter().any(|d| inside(&o.workdir, d)));
            let services = swarm && items.iter().any(|o| !o.service.is_empty() && o.service != name);
            if projects || services {
                tools.push(Tool { name, socket: socket.clone(), dirs, swarm });
            }
        }
        Deployers { tools }
    }

    /// Who deploys a container, a task or a Swarm service (Docker's description of it, or the
    /// snapshot's), if not the user by hand. A deployer itself is nobody's.
    pub fn by(&self, c: &Value) -> Option<By> {
        let it = Item::of(c);
        if self.tools.iter().any(|t| t.name == it.own()) {
            return None;
        }
        if !it.service.is_empty() {
            return self.tools.iter().find(|t| t.swarm).map(|t| By::Swarm { name: t.name.clone() });
        }
        self.by_dir(&it.workdir, &it.name)
    }

    /// Who deploys the Swarm service `name`.
    pub fn by_service(&self, name: &str) -> Option<By> {
        self.by(&serde_json::json!({ "Spec": { "Name": name } }))
    }

    /// The deployer that keeps `path` in a folder it mounts (a project's working directory, a file of
    /// the reverse proxy's), but `own`: a deployer is not deployed by itself.
    pub fn by_dir(&self, path: &str, own: &str) -> Option<By> {
        if path.is_empty() {
            return None;
        }
        self.tools.iter().filter(|t| t.name != own).find_map(|t| {
            let dir = t.dirs.iter().filter(|d| inside(path, d)).max_by_key(|d| d.len())?;
            Some(By::Tool { name: t.name.clone(), socket: t.socket.clone(), dir: dir.clone() })
        })
    }
}

/// The short-lived services among these Swarm services (as Docker lists them, or as the snapshot keeps
/// them), each with the service it is a preview of: what a deployer makes for a pull request and takes
/// away with it. Being built, failing and going away are its everyday, and the pull request says them:
/// no check judges one, and no record keeps one. How a deployer names them is the app table's
/// (`apps::Previews`).
#[must_use]
pub fn previews(services: &[Value]) -> BTreeMap<String, String> {
    let named: Vec<String> = services.iter().filter(|s| is_service(s)).map(|s| Item::of(s).name).collect();
    previews_among(&named, services)
}

/// The previews among these names, which need not be services: a deployer gives a preview its address
/// before it builds it, so until the build is done (and for a moment after the preview is taken away)
/// the reverse proxy leads to a service that is not there.
#[must_use]
pub fn previews_among(names: &[String], services: &[Value]) -> BTreeMap<String, String> {
    let running: Vec<String> = services.iter().filter(|s| is_service(s)).map(|s| Item::of(s).name).collect();
    let running: Vec<&str> = running.iter().map(String::as_str).collect();
    let mut out = BTreeMap::new();
    for deployer in services.iter().filter(|s| is_service(s)) {
        let Some(rule) = crate::apps::lookup(image_of(deployer)).and_then(|app| app.previews) else { continue };
        for name in names {
            if let Some(app) = rule.of(name, &running) {
                out.insert(name.clone(), app.to_string());
            }
        }
    }
    out
}

/// Names of a folder that holds an app's logs.
pub const LOGS: [&str; 2] = ["logs", "log"];

/// Whether a file's name is a log's: `app.log`, and the rotated ones (`app.log.2026-12-10`,
/// `app.log-20261210`, `app.log.1.gz`, `.app-log`). The rotated ones do not end in `.log`, and
/// change at every snapshot like the log itself.
#[must_use]
pub fn is_log(name: &str) -> bool {
    name.ends_with(".log") || name.contains(".log.") || name.contains(".log-") || name.ends_with("-log")
}

/// Whether a file's name is a lock's: it says that a program runs, not how the server is set up
/// (an app's `lockfile` in its configuration folder would be among every snapshot's changes). A file
/// that pins versions (`flake.lock`, `Cargo.lock`) is none.
#[must_use]
pub fn is_lock(name: &str) -> bool {
    matches!(name, "lockfile" | "lock" | ".lock" | "LOCK") || name.ends_with(".lck") || name.ends_with(".lockfile")
}

/// What a walker of the server's files that records its configuration (the snapshot's collectors,
/// the watcher, the audit's custom files) leaves out: [`remade`] and [`app_data_in_etc`], with why.
/// The one list: no walker composes its own. The backup and the copy an update keeps
/// take [`remade`] alone, for an app's data in `/etc` is in both.
#[must_use]
pub fn left_out(host: &dyn crate::host::Host, items: &[Value]) -> Vec<(String, String)> {
    remade(host, items).into_iter().chain(app_data_in_etc(host, items)).chain(preview_files(host, items)).collect()
}

/// How deep in a deployer's folder what it keeps for one service is: `traefik/dynamic/<service>.yml`,
/// `applications/<service>`.
const SERVICE_DEPTH: usize = 3;

/// What a deployer keeps in its folders for its previews, each file or folder named after the preview's
/// service (its route in the reverse proxy, its code, its build's log): it comes and goes with the
/// preview, and is no configuration of this server.
fn preview_files(host: &dyn crate::host::Host, items: &[Value]) -> Vec<(String, String)> {
    let previews = previews(items);
    let mut out = Vec::new();
    if previews.is_empty() {
        return out;
    }
    let mut dirs: Vec<(String, usize)> =
        Deployers::on(host, items).tools.into_iter().flat_map(|t| t.dirs).map(|dir| (dir, 1)).collect();
    while let Some((dir, depth)) = dirs.pop() {
        for name in host.read_dir(std::path::Path::new(&dir)).unwrap_or_default() {
            let path = format!("{dir}/{name}");
            let service = name.split_once('.').map_or(name.as_str(), |(stem, _)| stem);
            if let Some(app) = previews.get(service) {
                out.push((path, format!("what a deployer keeps for a preview of {app}: it goes with the preview")));
            } else if depth < SERVICE_DEPTH
                && host
                    .symlink_metadata(std::path::Path::new(&path))
                    .is_ok_and(|m| m.kind == crate::host::FileKind::Dir)
            {
                dirs.push((path, depth + 1));
            }
        }
    }
    out.sort();
    out
}

/// The folders under `/etc` that a running container mounts read-write: that app's data, which it
/// writes as it runs, and not the system's configuration. The snapshot's `/etc` leaves them out, and
/// the audit does not count them as custom files of `/etc`; the backup keeps them through
/// `backup.paths`. Decided by the mount alone, never by an app's name. A folder
/// mounted read-only stays configuration.
#[must_use]
pub fn app_data_in_etc(host: &dyn crate::host::Host, items: &[Value]) -> Vec<(String, String)> {
    use crate::host::FileKind;
    let mut out: Vec<(String, String)> = Vec::new();
    for c in items.iter().filter(|c| running(c)) {
        let it = Item::of(c);
        for source in &it.writable {
            let under_etc = source.starts_with("/etc/") && source.matches('/').count() >= 2;
            let dir = host.symlink_metadata(std::path::Path::new(source)).is_ok_and(|m| m.kind == FileKind::Dir);
            if under_etc && dir && !out.iter().any(|(p, _)| inside(source, p)) {
                out.retain(|(p, _)| !inside(p, source));
                out.push((
                    source.clone(),
                    format!("data of {}: it mounts the folder read-write and writes it as it runs", it.own()),
                ));
            }
        }
    }
    out.sort();
    out
}

/// Folders that are made again by themselves, with why: never backed up, never a gap (pillar 1).
///
/// - The working directory of a Compose project a deployer deploys, and of a Swarm service it
///   deploys (what its spec says: its working-dir label, or the folders it mounts inside the
///   deployer's): the deployer writes them again on a redeploy. The deployer's own folders and data
///   stay identity.
/// - A logs folder (`logs`, `log`) of any app: a folder it mounts with that name, or one with that
///   name directly inside a folder it mounts.
pub fn remade(host: &dyn crate::host::Host, items: &[Value]) -> Vec<(String, String)> {
    use crate::host::FileKind;
    let deployers = Deployers::on(host, items);
    let is_dir = |path: &str| host.symlink_metadata(std::path::Path::new(path)).is_ok_and(|m| m.kind == FileKind::Dir);
    let children = |dir: &str| -> Vec<String> {
        let mut names = host.read_dir(std::path::Path::new(dir)).unwrap_or_default();
        names.sort();
        names.into_iter().map(|n| format!("{dir}/{n}")).filter(|p| is_dir(p)).collect()
    };
    let mut out: Vec<(String, String)> = Vec::new();
    let mut add = |path: String, why: String| {
        if !out.iter().any(|(p, _)| inside(&path, p)) {
            out.retain(|(p, _)| !inside(p, &path));
            out.push((path, why));
        }
    };
    for c in items {
        let it = Item::of(c);
        match deployers.by(c) {
            Some(by @ By::Tool { .. }) if !it.workdir.is_empty() => {
                let project = label(c, "com.docker.compose.project");
                add(
                    it.workdir.clone(),
                    format!(
                        "the working directory of the Compose project {project}, which {} deploys and writes again on a redeploy",
                        by.who()
                    ),
                );
            }
            // a Swarm service's working directory is only what its own spec says: the folders it mounts
            // in the deployer's, or a working-dir label the deployer sets. Never a folder that only
            // shares its name (the deployer's monitoring numbers for the service, for one)
            Some(By::Swarm { name }) => {
                let Some(tool) = deployers.tools.iter().find(|t| t.name == name) else { continue };
                if !it.workdir.is_empty() {
                    add(
                        it.workdir.clone(),
                        format!(
                            "the working directory of the Swarm service {}, which {name} deploys and writes again on a redeploy",
                            it.service
                        ),
                    );
                }
                for dir in it.sources.iter().filter(|s| tool.dirs.iter().any(|d| inside(s, d) && *s != d)) {
                    if is_dir(dir) {
                        add(
                            dir.clone(),
                            format!(
                                "a folder the Swarm service {} mounts inside {name}'s, which {name} deploys and writes again on a redeploy",
                                it.service
                            ),
                        );
                    }
                }
            }
            _ => {}
        }
    }
    // an app of the table by its own name, anything else by its container's
    let called = |c: &Value| crate::apps::called(image_of(c), Item::of(c).own()).to_string();
    for c in items {
        let it = Item::of(c);
        let owner = called(c);
        for source in it.sources.iter().filter(|s| !SOCKETS.contains(&s.as_str()) && !TOO_WIDE.contains(&s.as_str())) {
            if crate::backup::HOST_SYSTEM_PATHS.iter().any(|p| inside(source, p)) || !is_dir(source) {
                continue;
            }
            let named = |p: &str| LOGS.contains(&p.rsplit('/').next().unwrap_or_default());
            let logs: Vec<String> = if named(source) {
                vec![source.clone()]
            } else {
                children(source).into_iter().filter(|p| named(p)).collect()
            };
            for dir in logs {
                add(dir, format!("logs of {owner}: written again as it runs"));
            }
        }
    }
    // a log an app of the table keeps among its data, and its older generations
    for c in items {
        let Some(app) = crate::apps::lookup(image_of(c)) else { continue };
        let owner = app.name;
        for log in app.logs {
            let on_host = on_host(c, log);
            let Some((dir, name)) = on_host.as_deref().and_then(|path| path.rsplit_once('/')) else {
                continue;
            };
            let mut files = host.read_dir(std::path::Path::new(dir)).unwrap_or_default();
            files.sort();
            for file in files.into_iter().filter(|file| file.starts_with(name)) {
                add(format!("{dir}/{file}"), format!("a log of {owner}: written again as it runs"));
            }
        }
    }
    out.sort();
    out
}
