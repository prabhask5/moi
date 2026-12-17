//! Apps another tool deploys: one general rule, judged by the signs any orchestrator leaves, never by
//! a tool's name (the owner's decisions, 2026-12-17).
//! ARCHITECTURE.md § Routes (Deployed by another tool).
//!
//! - A deployer is a running container, or a Swarm task, that mounts the Docker socket and folders of
//!   this machine, and deploys something by one of the two signs below. It is an app like any other
//!   itself: never deployed by another tool.
//! - A Compose project whose working directory is inside one of a deployer's folders is that
//!   deployer's (it starts containers, and keeps their files there).
//! - Every other Swarm service, and its tasks, is a deployer's only when that deployer runs in the
//!   Swarm itself. Where none does, a Swarm service is the owner's (`docker stack deploy` by hand), and
//!   treated like any container.
//!
//! moi leaves what a deployer deploys to it: no name at home, no card, no network, no question, no
//! cleanup, no storage placement. A name the owner asked for himself (`moi route add`, `moi route
//! edit`) is his choice and stays. Backups still dump its databases: data is never left to a tool.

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

fn labels(c: &Value) -> &Value {
    ["/Config/Labels", "/Labels", "/labels"]
        .iter()
        .find_map(|at| c.pointer(at).filter(|l| l.is_object()))
        .unwrap_or(&Value::Null)
}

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

/// The sources of its mounts from this machine (a container's, a task's, or a service's spec).
fn sources(c: &Value) -> Vec<String> {
    let mounts = c["Mounts"]
        .as_array()
        .or_else(|| c["mounts"].as_array())
        .or_else(|| c.pointer("/Spec/TaskTemplate/ContainerSpec/Mounts").and_then(Value::as_array));
    mounts
        .into_iter()
        .flatten()
        .filter_map(|m| m["Source"].as_str().or_else(|| m["source"].as_str()))
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| s.starts_with('/'))
        .collect()
}

/// Whether `path` is `dir` or inside it.
pub fn inside(path: &str, dir: &str) -> bool {
    let path = path.trim_end_matches('/');
    path == dir || path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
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
}

impl Item {
    fn of(c: &Value) -> Self {
        let is_service = c["Spec"].is_object() || !c["replicas"].is_null() || !c["mode"].is_null();
        let name = if is_service {
            c.pointer("/Spec/Name")
                .and_then(Value::as_str)
                .unwrap_or_else(|| c["name"].as_str().unwrap_or_default())
                .to_string()
        } else {
            name_of(c)
        };
        let task = label(c, "com.docker.swarm.service.name");
        let service = if is_service {
            name.clone()
        } else if !task.is_empty() {
            task.to_string()
        } else if !label(c, "com.docker.swarm.task.id").is_empty() {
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
        }
    }

    /// The name a deployer goes by: its service's in the Swarm.
    fn own(&self) -> &str {
        if self.service.is_empty() { &self.name } else { &self.service }
    }
}

impl Deployers {
    /// The deployers among `items`: containers and Swarm services, in any of Docker's forms.
    pub fn of(items: &[Value]) -> Self {
        let items: Vec<Item> = items.iter().map(Item::of).collect();
        let mut tools: Vec<Tool> = Vec::new();
        for it in items.iter().filter(|it| it.running) {
            let Some(socket) = it.sources.iter().find(|s| SOCKETS.contains(&s.as_str())) else { continue };
            let dirs: Vec<String> = it
                .sources
                .iter()
                .filter(|s| !SOCKETS.contains(&s.as_str()) && !TOO_WIDE.contains(&s.as_str()))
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
    /// snapshot's), if not the owner by hand. A deployer itself is nobody's.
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

/// Names of a folder that holds an app's logs.
const LOGS: [&str; 2] = ["logs", "log"];

/// Folders that are made again by themselves, with why: never backed up, never a gap (pillar 1).
///
/// - The working directory of a Compose project a deployer deploys, and of a Swarm service it
///   deploys (a folder named after the service in one of the deployer's folders, at most two levels
///   down): the deployer writes them again on a redeploy. The deployer's own folders and data stay
///   identity.
/// - A logs folder (`logs`, `log`) of any app: a folder it mounts with that name, or one with that
///   name directly inside a folder it mounts.
pub fn remade(host: &dyn crate::host::Host, items: &[Value]) -> Vec<(String, String)> {
    use crate::host::FileKind;
    let deployers = Deployers::of(items);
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
            Some(By::Swarm { name }) if it.service == it.name => {
                let Some(tool) = deployers.tools.iter().find(|t| t.name == name) else { continue };
                let found = tool.dirs.iter().flat_map(|d| {
                    let first = children(d);
                    let second: Vec<String> = first.iter().flat_map(|c| children(c)).collect();
                    first.into_iter().chain(second)
                });
                for dir in found.filter(|d| d.rsplit('/').next() == Some(it.service.as_str())) {
                    add(
                        dir,
                        format!(
                            "the working directory of the Swarm service {}, which {name} deploys and writes again on a redeploy",
                            it.service
                        ),
                    );
                }
            }
            _ => {}
        }
    }
    for c in items {
        let it = Item::of(c);
        let owner = it.own().to_string();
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
    out.sort();
    out
}
