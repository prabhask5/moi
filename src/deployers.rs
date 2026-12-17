//! Apps another tool deploys: one general rule, judged by the signs any orchestrator leaves, never by
//! a tool's name (the owner's decision, 2026-12-17). ARCHITECTURE.md § Routes ("Deployed by another
//! tool").
//!
//! - Every Swarm service and every Swarm task: moi never deploys one, so whatever made it is the
//!   owner's tool.
//! - A Compose project whose working directory is inside a directory that a running container mounts
//!   together with the Docker socket: that container is the tool that deploys it (it can start
//!   containers, and keeps their files in that directory).
//!
//! moi leaves what such a tool deploys to it: no name at home, no card, no network, no question, no
//! cleanup. A name the owner asked for himself (`moi route add`, `moi route edit`) is his choice and
//! stays; the rule only stops moi from doing it by itself. The one test of it, used by every place
//! that acts on every container.

use serde_json::Value;

/// Where the Docker socket is mounted from.
const SOCKETS: [&str; 2] = ["/var/run/docker.sock", "/run/docker.sock"];

/// Directories too wide to say a tool keeps its apps in them: every project would be inside.
const TOO_WIDE: [&str; 9] = ["/", "/etc", "/opt", "/srv", "/home", "/root", "/var", "/var/lib", "/data"];

/// A container that can deploy others: it mounts the Docker socket, and directories beside it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Tool {
    /// Its name: the swarm service's where it is a task, else the container's.
    pub name: String,
    pub socket: String,
    /// The directories it mounts from this machine, but the socket.
    pub dirs: Vec<String>,
}

/// Who deploys something moi leaves alone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum By {
    /// A Swarm service, or a task of one.
    Swarm,
    /// The container that mounts the socket and the directory the project is in.
    Tool { name: String, socket: String, dir: String },
}

impl By {
    /// Who it is, in words: "a Swarm service", "the container deployer (it mounts … and …)".
    pub fn who(&self) -> String {
        match self {
            By::Swarm => "Swarm (moi never deploys a Swarm service)".to_string(),
            By::Tool { name, socket, dir } => format!("the container {name} (it mounts {socket} and {dir})"),
        }
    }

    /// What moi says of what it leaves alone, where it says why it does nothing for it.
    pub fn reason(&self) -> String {
        format!("deployed by {}: left to it", self.who())
    }
}

/// The tools on this machine, from Docker's list of containers (as it lists them, inspects them, or as
/// the snapshot keeps them).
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

/// The sources of its mounts from this machine.
fn sources(c: &Value) -> Vec<String> {
    let mounts = c["Mounts"].as_array().or_else(|| c["mounts"].as_array());
    mounts
        .into_iter()
        .flatten()
        .filter_map(|m| m["Source"].as_str().or_else(|| m["source"].as_str()))
        .map(|s| s.trim_end_matches('/').to_string())
        .filter(|s| !s.is_empty())
        .collect()
}

/// Whether `path` is `dir` or inside it.
fn inside(path: &str, dir: &str) -> bool {
    let path = path.trim_end_matches('/');
    path == dir || path.strip_prefix(dir).is_some_and(|rest| rest.starts_with('/'))
}

impl Deployers {
    pub fn of(containers: &[Value]) -> Self {
        let tools = containers
            .iter()
            .filter(|c| running(c))
            .filter_map(|c| {
                let sources = sources(c);
                let socket = sources.iter().find(|s| SOCKETS.contains(&s.as_str()))?.clone();
                let dirs: Vec<String> = sources
                    .into_iter()
                    .filter(|s| !SOCKETS.contains(&s.as_str()) && !TOO_WIDE.contains(&s.as_str()))
                    .filter(|s| !s.starts_with("/var/lib/docker/"))
                    .collect();
                let service = label(c, "com.docker.swarm.service.name");
                let name = if service.is_empty() { name_of(c) } else { service.to_string() };
                (!dirs.is_empty()).then_some(Tool { name, socket, dirs })
            })
            .collect();
        Deployers { tools }
    }

    /// Who deploys a container, a task or a Swarm service (Docker's description of it, or the
    /// snapshot's), if not the owner by hand.
    pub fn by(&self, c: &Value) -> Option<By> {
        // a service as Docker describes it, as the snapshot keeps it, or a task of one
        let service = c["Spec"].is_object()
            || !c["replicas"].is_null()
            || !c["mode"].is_null()
            || !label(c, "com.docker.swarm.service.name").is_empty()
            || !label(c, "com.docker.swarm.task.id").is_empty();
        if service {
            return Some(By::Swarm);
        }
        self.by_dir(label(c, "com.docker.compose.project.working_dir"), &name_of(c))
    }

    /// The tool that keeps `path` in a directory it mounts (a project's working directory, a file of
    /// the reverse proxy's), but `own`: a tool is not deployed by itself.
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
