//! Docker Engine API over the unix socket: containers, networks, volumes, swarm services and nodes,
//! events, exec, logs. No `docker` CLI.
//!
//! Spec: ARCHITECTURE.md § Snapshot (Docker normalization). Payloads are returned as `serde_json::Value` exactly as the
//! engine sent them: the snapshot normalizer picks the stable fields, and nothing breaks when an engine
//! version adds or drops one. Requests use unversioned paths, i.e. the engine's own current API version.
//!
//! Sync (see `http`); every connection comes from `host::Host`, so tests replay fixture files.

use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};
use thiserror::Error;

use crate::host::{self, Host};
use crate::net::http1 as http;

/// Where the engine listens unless told otherwise.
pub const DEFAULT_SOCKET: &str = "/var/run/docker.sock";

#[derive(Debug, Error)]
pub enum DockerError {
    /// No engine: socket missing, connection refused, permission denied.
    #[error("docker is not reachable at {socket}: {source}")]
    Unavailable {
        socket: PathBuf,
        #[source]
        source: std::io::Error,
    },
    /// The engine answered with an error status.
    #[error("docker: {method} {path}: {status} {message}")]
    Api { method: &'static str, path: String, status: u16, message: String },
    /// The connection broke or the answer was not what the API promises.
    #[error("docker: {method} {path}: {message}")]
    Protocol { method: &'static str, path: String, message: String },
}

impl DockerError {
    pub fn is_not_found(&self) -> bool {
        matches!(self, DockerError::Api { status: 404, .. })
    }
}

type Result<T> = std::result::Result<T, DockerError>;

/// A handle on the engine. Cheap to clone; every call opens its own connection.
#[derive(Debug, Clone)]
pub struct Docker {
    host: Arc<dyn Host>,
    socket: PathBuf,
    timeout: Duration,
}

/// Engine version as reported by `/version`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Version {
    pub version: String,
    pub api_version: String,
}

/// One engine event (`/events`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Event {
    /// `container`, `network`, `volume`, `service`, …
    pub kind: String,
    /// `start`, `die`, `create`, `destroy`, `update`, …
    pub action: String,
    /// Id of the object the event is about.
    pub id: String,
    /// Actor attributes: `name`, `image`, labels, …
    pub attributes: BTreeMap<String, String>,
    /// Unix seconds.
    pub time: i64,
}

impl Event {
    /// The object's name (containers, networks, volumes, services all set it).
    pub fn name(&self) -> Option<&str> {
        self.attributes.get("name").map(String::as_str)
    }
}

/// What a command run inside a container produced.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExecOutput {
    pub exit_code: i64,
    pub stdout: Vec<u8>,
    pub stderr: Vec<u8>,
}

impl ExecOutput {
    pub fn success(&self) -> bool {
        self.exit_code == 0
    }

    pub fn stdout_str(&self) -> std::borrow::Cow<'_, str> {
        String::from_utf8_lossy(&self.stdout)
    }
}

/// Options for [`Docker::exec`].
#[derive(Debug, Clone, Default)]
pub struct ExecOptions {
    pub user: Option<String>,
    pub env: Vec<String>,
    pub workdir: Option<String>,
}

/// Options for [`Docker::logs`].
#[derive(Debug, Clone, Default)]
pub struct LogOptions {
    /// Only entries at or after this unix time.
    pub since: Option<i64>,
    /// Only the last N lines.
    pub tail: Option<u32>,
}

/// A live `/events` stream; ends when the engine closes it.
pub struct Events {
    lines: std::io::Lines<BufReader<http::Body>>,
}

impl std::fmt::Debug for Events {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Events")
    }
}

impl Iterator for Events {
    type Item = Result<Event>;

    fn next(&mut self) -> Option<Self::Item> {
        loop {
            let protocol = |message: String| DockerError::Protocol { method: "GET", path: "/events".into(), message };
            let line = match self.lines.next()? {
                Ok(line) => line,
                Err(e) => return Some(Err(protocol(e.to_string()))),
            };
            if line.trim().is_empty() {
                continue;
            }
            let v: Value = match serde_json::from_str(&line) {
                Ok(v) => v,
                Err(e) => return Some(Err(protocol(format!("event is not JSON: {e}")))),
            };
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            let attributes = v["Actor"]["Attributes"]
                .as_object()
                .map(|m| m.iter().map(|(k, v)| (k.clone(), text(v))).collect())
                .unwrap_or_default();
            return Some(Ok(Event {
                kind: text(&v["Type"]),
                action: text(&v["Action"]),
                id: text(&v["Actor"]["ID"]),
                attributes,
                time: v["time"].as_i64().unwrap_or_default(),
            }));
        }
    }
}

impl Docker {
    /// The engine at the default socket.
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self::at(host, Path::new(DEFAULT_SOCKET))
    }

    /// The engine at another socket path.
    pub fn at(host: Arc<dyn Host>, socket: &Path) -> Self {
        Self { host, socket: socket.to_path_buf(), timeout: Duration::from_secs(30) }
    }

    /// How long a request may wait for the engine (default 30 s; event streams never time out).
    #[must_use]
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    fn send(&self, method: &'static str, path: &str, body: Option<&Value>, upgrade: bool) -> Result<http::Response> {
        let mut conn = self
            .host
            .connect_unix(&self.socket)
            .map_err(|source| DockerError::Unavailable { socket: self.socket.clone(), source })?;
        let protocol =
            |e: std::io::Error| DockerError::Protocol { method, path: path.to_string(), message: e.to_string() };
        conn.set_timeout(Some(self.timeout)).map_err(protocol)?;
        let payload = body.map(|b| b.to_string().into_bytes());
        let json = [("Content-Type".to_string(), "application/json".to_string())];
        let request = http::Request {
            method,
            target: path,
            host: "docker",
            headers: if payload.is_some() { &json } else { &[] },
            body: payload.as_deref(),
            upgrade,
        };
        let response = http::request(conn, &request).map_err(protocol)?;
        if response.status >= 400 {
            let status = response.status;
            let raw = response.bytes().unwrap_or_default();
            let message = serde_json::from_slice::<Value>(&raw)
                .ok()
                .and_then(|v| v["message"].as_str().map(str::to_string))
                .unwrap_or_else(|| String::from_utf8_lossy(&raw).trim().to_string());
            return Err(DockerError::Api { method, path: path.to_string(), status, message });
        }
        Ok(response)
    }

    fn get(&self, path: &str) -> Result<Value> {
        let raw = self.send("GET", path, None, false)?.bytes().map_err(|e| DockerError::Protocol {
            method: "GET",
            path: path.to_string(),
            message: e.to_string(),
        })?;
        serde_json::from_slice(&raw).map_err(|e| DockerError::Protocol {
            method: "GET",
            path: path.to_string(),
            message: format!("answer is not JSON: {e}"),
        })
    }

    fn list(&self, path: &str) -> Result<Vec<Value>> {
        match self.get(path)? {
            Value::Array(items) => Ok(items),
            Value::Null => Ok(Vec::new()),
            _ => {
                Err(DockerError::Protocol { method: "GET", path: path.to_string(), message: "expected a list".into() })
            }
        }
    }

    /// True if an engine answers on the socket.
    pub fn ping(&self) -> bool {
        self.send("GET", "/_ping", None, false).is_ok()
    }

    pub fn version(&self) -> Result<Version> {
        let v = self.get("/version")?;
        let text = |key: &str| v[key].as_str().unwrap_or_default().to_string();
        Ok(Version { version: text("Version"), api_version: text("ApiVersion") })
    }

    /// `/info`: `DockerRootDir`, `Swarm.LocalNodeState`, …
    pub fn info(&self) -> Result<Value> {
        self.get("/info")
    }

    /// True if this engine is an active swarm node.
    pub fn swarm_active(&self) -> Result<bool> {
        Ok(self.info()?["Swarm"]["LocalNodeState"] == "active")
    }

    /// Container summaries (`/containers/json`), stopped ones included when `all`.
    pub fn containers(&self, all: bool) -> Result<Vec<Value>> {
        self.list(if all { "/containers/json?all=true" } else { "/containers/json" })
    }

    /// Container summaries with `SizeRw` (bytes written inside the container) and `SizeRootFs`. The engine
    /// walks every container's layer for this: audits ask, snapshots do not.
    pub fn containers_with_sizes(&self) -> Result<Vec<Value>> {
        self.list("/containers/json?all=true&size=true")
    }

    /// What a container changed in its own file system since it was made (`docker diff`): each with
    /// its `Path` and `Kind` (0 changed, 1 added, 2 deleted).
    pub fn changes(&self, id: &str) -> Result<Vec<Value>> {
        self.list(&format!("/containers/{}/changes", http::encode(id)))
    }

    /// Full description of one container, by id or name.
    pub fn container(&self, id: &str) -> Result<Value> {
        self.get(&format!("/containers/{}/json", http::encode(id)))
    }

    /// Full descriptions of every container (one list call, one inspect each). A container removed
    /// between the two is skipped.
    pub fn containers_inspect(&self) -> Result<Vec<Value>> {
        let mut out = Vec::new();
        for summary in self.containers(true)? {
            let Some(id) = summary["Id"].as_str() else { continue };
            match self.container(id) {
                Ok(c) => out.push(c),
                Err(e) if e.is_not_found() => {}
                Err(e) => return Err(e),
            }
        }
        Ok(out)
    }

    /// Networks with IPAM configuration.
    pub fn networks(&self) -> Result<Vec<Value>> {
        self.list("/networks")
    }

    /// Volumes, anonymous ones included.
    pub fn volumes(&self) -> Result<Vec<Value>> {
        match self.get("/volumes")? {
            Value::Object(mut o) => match o.remove("Volumes") {
                Some(Value::Array(items)) => Ok(items),
                _ => Ok(Vec::new()),
            },
            _ => Ok(Vec::new()),
        }
    }

    pub fn images(&self) -> Result<Vec<Value>> {
        self.list("/images/json")
    }

    /// Swarm services (an error on engines that are not swarm managers).
    pub fn services(&self) -> Result<Vec<Value>> {
        self.list("/services")
    }

    /// Swarm services with `ServiceStatus` (tasks running and wanted), as `docker service ls` shows
    /// them. Engines older than 20.10 leave the status out.
    pub fn services_status(&self) -> Result<Vec<Value>> {
        self.list("/services?status=true")
    }

    /// Swarm tasks, every service's, as `docker service ps` shows them: running, failed and done.
    pub fn tasks(&self) -> Result<Vec<Value>> {
        self.list("/tasks")
    }

    /// Create a container (not started) from an Engine API description; returns its id.
    pub fn create_container(&self, name: &str, spec: &Value) -> Result<String> {
        let path = format!("/containers/create?name={}", http::encode(name));
        let raw = self.send("POST", &path, Some(spec), false)?.bytes().map_err(|e| DockerError::Protocol {
            method: "POST",
            path: path.clone(),
            message: e.to_string(),
        })?;
        let created: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        created["Id"].as_str().map(str::to_string).ok_or(DockerError::Protocol {
            method: "POST",
            path,
            message: "no container id in the answer".into(),
        })
    }

    /// Give a container another name.
    pub fn rename(&self, container: &str, name: &str) -> Result<()> {
        let path = format!("/containers/{}/rename?name={}", http::encode(container), http::encode(name));
        self.send("POST", &path, None, false).map(|_| ())
    }

    pub fn start(&self, container: &str) -> Result<()> {
        self.send("POST", &format!("/containers/{}/start", http::encode(container)), None, false).map(|_| ())
    }

    /// Remove a container with its anonymous volumes, running or not.
    pub fn remove_container(&self, container: &str) -> Result<()> {
        self.send("DELETE", &format!("/containers/{}?force=true&v=true", http::encode(container)), None, false)
            .map(|_| ())
    }

    /// Remove a container and nothing else: the volumes it made without a name stay, with what
    /// they hold. For a container moi did not make.
    pub fn remove_container_only(&self, container: &str) -> Result<()> {
        self.send("DELETE", &format!("/containers/{}?force=true", http::encode(container)), None, false).map(|_| ())
    }

    /// Stop a container, by id or name. One that is not running is fine.
    pub fn stop(&self, container: &str) -> Result<()> {
        self.send("POST", &format!("/containers/{}/stop", http::encode(container)), None, false).map(|_| ())
    }

    /// Change a container's restart policy (`no`, `always`, `unless-stopped`, `on-failure`).
    pub fn set_restart_policy(&self, container: &str, policy: &str) -> Result<()> {
        let body = json!({ "RestartPolicy": { "Name": policy } });
        self.send("POST", &format!("/containers/{}/update", http::encode(container)), Some(&body), false).map(|_| ())
    }

    /// Restart a container (stop, then start), by id or name.
    pub fn restart(&self, container: &str) -> Result<()> {
        self.send("POST", &format!("/containers/{}/restart", http::encode(container)), None, false).map(|_| ())
    }

    /// Attach a container to a network.
    pub fn network_connect(&self, network: &str, container: &str) -> Result<()> {
        let path = format!("/networks/{}/connect", http::encode(network));
        self.send("POST", &path, Some(&json!({ "Container": container })), false).map(|_| ())
    }

    /// The network on which one container reaches another by its name: one both are on that has
    /// Docker's name service, the first by name. That is a bridge network somebody made, or an
    /// overlay network; not the default `bridge` (containers on it see each other by address only)
    /// and not `docker_gwbridge`. Both arguments are containers as [`Docker::container`] gives them.
    pub fn shared_network(&self, one: &Value, other: &Value) -> Result<Option<String>> {
        let networks = self.networks()?;
        let with_names = |name: &str| {
            !matches!(name, "bridge" | "docker_gwbridge")
                && networks
                    .iter()
                    .any(|n| n["Name"] == name && matches!(n["Driver"].as_str(), Some("bridge" | "overlay")))
        };
        let on = |container: &Value| -> Vec<String> {
            container["NetworkSettings"]["Networks"].as_object().into_iter().flatten().map(|(n, _)| n.clone()).collect()
        };
        let theirs = on(other);
        let mut shared: Vec<String> = on(one).into_iter().filter(|n| theirs.contains(n) && with_names(n)).collect();
        shared.sort();
        Ok(shared.into_iter().next())
    }

    pub fn nodes(&self) -> Result<Vec<Value>> {
        self.list("/nodes")
    }

    /// Swarm secrets: metadata only, the engine never returns their content.
    pub fn secrets(&self) -> Result<Vec<Value>> {
        self.list("/secrets")
    }

    pub fn configs(&self) -> Result<Vec<Value>> {
        self.list("/configs")
    }

    /// Follow engine events. `filters` are the API's filters (`{"type": ["container"], "event": ["start"]}`);
    /// `since`/`until` are unix seconds (with `until` the stream ends by itself).
    pub fn events(
        &self,
        filters: &BTreeMap<String, Vec<String>>,
        since: Option<i64>,
        until: Option<i64>,
    ) -> Result<Events> {
        let mut query = Vec::new();
        if !filters.is_empty() {
            query.push(format!("filters={}", http::encode(&json!(filters).to_string())));
        }
        if let Some(since) = since {
            query.push(format!("since={since}"));
        }
        if let Some(until) = until {
            query.push(format!("until={until}"));
        }
        let path = if query.is_empty() { "/events".to_string() } else { format!("/events?{}", query.join("&")) };
        let mut body = self.send("GET", &path, None, false)?.into_body();
        body.set_timeout(None).map_err(|e| DockerError::Protocol { method: "GET", path, message: e.to_string() })?;
        Ok(Events { lines: BufReader::new(body).lines() })
    }

    /// Run a command inside a running container and wait for it (no TTY, no stdin).
    pub fn exec(&self, container: &str, cmd: &[&str], options: &ExecOptions) -> Result<ExecOutput> {
        let create_path = format!("/containers/{}/exec", http::encode(container));
        let mut spec = json!({ "AttachStdout": true, "AttachStderr": true, "Tty": false, "Cmd": cmd });
        if let Some(user) = &options.user {
            spec["User"] = json!(user);
        }
        if !options.env.is_empty() {
            spec["Env"] = json!(options.env);
        }
        if let Some(dir) = &options.workdir {
            spec["WorkingDir"] = json!(dir);
        }
        let protocol = |method: &'static str, path: &str, message: String| DockerError::Protocol {
            method,
            path: path.to_string(),
            message,
        };
        let raw = self
            .send("POST", &create_path, Some(&spec), false)?
            .bytes()
            .map_err(|e| protocol("POST", &create_path, e.to_string()))?;
        let created: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let id = created["Id"]
            .as_str()
            .ok_or_else(|| protocol("POST", &create_path, "no exec id in the answer".into()))?
            .to_string();

        let start_path = format!("/exec/{id}/start");
        let mut output = Vec::new();
        self.send("POST", &start_path, Some(&json!({ "Detach": false, "Tty": false })), true)?
            .into_body()
            .read_to_end(&mut output)
            .map_err(|e| protocol("POST", &start_path, e.to_string()))?;
        let (stdout, stderr) = http::demux(&output);

        let state = self.get(&format!("/exec/{id}/json"))?;
        Ok(ExecOutput { exit_code: state["ExitCode"].as_i64().unwrap_or(-1), stdout, stderr })
    }

    /// Run a command inside a container and stream its standard output into `sink` as it comes (a
    /// database dump is far too big to hold). Returns the exit code and what it wrote to standard error
    /// (the last 64 KiB).
    pub fn exec_to(
        &self,
        container: &str,
        cmd: &[&str],
        options: &ExecOptions,
        sink: &mut dyn std::io::Write,
    ) -> Result<(i64, Vec<u8>)> {
        let create_path = format!("/containers/{}/exec", http::encode(container));
        let mut spec = json!({ "AttachStdout": true, "AttachStderr": true, "Tty": false, "Cmd": cmd });
        if let Some(user) = &options.user {
            spec["User"] = json!(user);
        }
        if !options.env.is_empty() {
            spec["Env"] = json!(options.env);
        }
        let protocol = |method: &'static str, path: &str, message: String| DockerError::Protocol {
            method,
            path: path.to_string(),
            message,
        };
        let raw = self
            .send("POST", &create_path, Some(&spec), false)?
            .bytes()
            .map_err(|e| protocol("POST", &create_path, e.to_string()))?;
        let created: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let id = created["Id"]
            .as_str()
            .ok_or_else(|| protocol("POST", &create_path, "no exec id in the answer".into()))?
            .to_string();
        let start_path = format!("/exec/{id}/start");
        let mut stream =
            self.send("POST", &start_path, Some(&json!({ "Detach": false, "Tty": false })), true)?.into_body();
        // a dump may be silent for a long time while the database works
        stream.set_timeout(None).map_err(|e| protocol("POST", &start_path, e.to_string()))?;
        let mut stderr: Vec<u8> = Vec::new();
        let mut header = [0u8; 8];
        let mut chunk = vec![0u8; 64 * 1024];
        let failed = |e: std::io::Error| protocol("POST", &start_path, e.to_string());
        loop {
            // frames: stream id, three zero bytes, big-endian length, payload
            match stream.read_exact(&mut header) {
                Ok(()) => {}
                Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
                Err(e) => return Err(failed(e)),
            }
            let mut left = u32::from_be_bytes([header[4], header[5], header[6], header[7]]) as usize;
            while left > 0 {
                let want = left.min(chunk.len());
                stream.read_exact(&mut chunk[..want]).map_err(failed)?;
                if header[0] == 2 {
                    stderr.extend_from_slice(&chunk[..want]);
                    let excess = stderr.len().saturating_sub(64 * 1024);
                    stderr.drain(..excess);
                } else {
                    sink.write_all(&chunk[..want]).map_err(failed)?;
                }
                left -= want;
            }
        }
        let state = self.get(&format!("/exec/{id}/json"))?;
        Ok((state["ExitCode"].as_i64().unwrap_or(-1), stderr))
    }

    /// Run a command inside a container with `input` as its standard input (a dump being loaded).
    /// Returns the exit code and the last of what it printed.
    pub fn exec_from(
        &self,
        container: &str,
        cmd: &[&str],
        options: &ExecOptions,
        input: &mut dyn std::io::Read,
    ) -> Result<(i64, Vec<u8>)> {
        use std::io::Write;
        let create_path = format!("/containers/{}/exec", http::encode(container));
        let mut spec =
            json!({ "AttachStdin": true, "AttachStdout": true, "AttachStderr": true, "Tty": false, "Cmd": cmd });
        if let Some(user) = &options.user {
            spec["User"] = json!(user);
        }
        if !options.env.is_empty() {
            spec["Env"] = json!(options.env);
        }
        let protocol = |method: &'static str, path: &str, message: String| DockerError::Protocol {
            method,
            path: path.to_string(),
            message,
        };
        let raw = self
            .send("POST", &create_path, Some(&spec), false)?
            .bytes()
            .map_err(|e| protocol("POST", &create_path, e.to_string()))?;
        let created: Value = serde_json::from_slice(&raw).unwrap_or(Value::Null);
        let id = created["Id"]
            .as_str()
            .ok_or_else(|| protocol("POST", &create_path, "no exec id in the answer".into()))?
            .to_string();
        let start_path = format!("/exec/{id}/start");
        let mut stream =
            self.send("POST", &start_path, Some(&json!({ "Detach": false, "Tty": false })), true)?.into_body();
        stream.set_timeout(None).map_err(|e| protocol("POST", &start_path, e.to_string()))?;
        let failed = |e: std::io::Error| protocol("POST", &start_path, e.to_string());
        // everything in, then say that was all; the command's own output is short and read afterwards
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let n = input.read(&mut chunk).map_err(failed)?;
            if n == 0 {
                break;
            }
            stream.conn().write_all(&chunk[..n]).map_err(failed)?;
        }
        stream.conn().flush().map_err(failed)?;
        stream.conn().close_write().map_err(failed)?;
        let mut output = Vec::new();
        stream.read_to_end(&mut output).map_err(failed)?;
        let (mut said, stderr) = http::demux(&output);
        said.extend(stderr);
        let keep = said.len().saturating_sub(4096);
        let state = self.get(&format!("/exec/{id}/json"))?;
        Ok((state["ExitCode"].as_i64().unwrap_or(-1), said[keep..].to_vec()))
    }

    /// What Docker's data takes: images with what they share, containers with what they wrote, volumes
    /// and the build cache (`/system/df`). The engine walks its data for this: it can take seconds.
    pub fn df(&self) -> Result<Value> {
        self.get("/system/df")
    }

    /// Full description of one image, by id or name.
    pub fn image(&self, id: &str) -> Result<Value> {
        self.get(&format!("/images/{}/json", http::encode(id)))
    }

    /// Full description of one network, by id or name.
    pub fn network(&self, id: &str) -> Result<Value> {
        self.get(&format!("/networks/{}", http::encode(id)))
    }

    /// Remove an image nothing uses. Docker refuses one a container was made from, or another image
    /// is built on (never forced).
    pub fn remove_image(&self, id: &str) -> Result<()> {
        self.send("DELETE", &format!("/images/{}", http::encode(id)), None, false).map(|_| ())
    }

    /// Remove a network no container is on (Docker refuses another).
    /// The directory of the Compose project a container was made from, as Docker labels it: one
    /// container's inspect document, or one entry of the container list.
    pub fn compose_dir(container: &Value) -> Option<String> {
        let labels = if container["Config"]["Labels"].is_object() {
            &container["Config"]["Labels"]
        } else {
            &container["Labels"]
        };
        labels["com.docker.compose.project.working_dir"].as_str().map(str::to_string)
    }

    /// Take a container off a network (`moi undo`).
    pub fn network_disconnect(&self, network: &str, container: &str) -> Result<()> {
        let path = format!("/networks/{}/disconnect", http::encode(network));
        self.send("POST", &path, Some(&json!({ "Container": container })), false).map(|_| ())
    }

    pub fn remove_network(&self, id: &str) -> Result<()> {
        self.send("DELETE", &format!("/networks/{}", http::encode(id)), None, false).map(|_| ())
    }

    /// Remove a volume no container mounts (Docker refuses another; never forced).
    pub fn remove_volume(&self, name: &str) -> Result<()> {
        self.send("DELETE", &format!("/volumes/{}", http::encode(name)), None, false).map(|_| ())
    }

    /// Clear the build cache that no build is using. The bytes it freed, where the engine says.
    pub fn build_prune(&self) -> Result<u64> {
        let raw = self.send("POST", "/build/prune", None, false)?.bytes().unwrap_or_default();
        Ok(serde_json::from_slice::<Value>(&raw).ok().and_then(|v| v["SpaceReclaimed"].as_u64()).unwrap_or(0))
    }

    /// Create a network from an Engine API description.
    pub fn network_create(&self, spec: &Value) -> Result<()> {
        self.send("POST", "/networks/create", Some(spec), false).map(|_| ())
    }

    /// Make this engine a one-node swarm.
    pub fn swarm_init(&self, advertise: Option<&str>) -> Result<()> {
        let mut spec = json!({ "ListenAddr": "0.0.0.0:2377" });
        if let Some(address) = advertise {
            spec["AdvertiseAddr"] = json!(address);
        }
        self.send("POST", "/swarm/init", Some(&spec), false).map(|_| ())
    }

    /// Create a swarm service from an Engine API description.
    pub fn service_create(&self, spec: &Value) -> Result<()> {
        self.send("POST", "/services/create", Some(spec), false).map(|_| ())
    }

    /// Change a Swarm service: the one found (its id and version are what Docker asks for) to `spec`.
    pub fn service_update(&self, found: &Value, spec: &Value) -> Result<()> {
        let path = format!(
            "/services/{}/update?version={}",
            http::encode(found["ID"].as_str().unwrap_or_default()),
            found["Version"]["Index"].as_u64().unwrap_or(0)
        );
        self.send("POST", &path, Some(spec), false).map(|_| ())
    }

    /// The host this client talks through.
    pub fn host(&self) -> &Arc<dyn Host> {
        &self.host
    }

    /// A container's log output so far, as (stdout, stderr). TTY containers have everything in stdout.
    pub fn logs(&self, container: &str, options: &LogOptions) -> Result<(Vec<u8>, Vec<u8>)> {
        let mut path = format!("/containers/{}/logs?stdout=true&stderr=true", http::encode(container));
        if let Some(since) = options.since {
            path.push_str(&format!("&since={since}"));
        }
        if let Some(tail) = options.tail {
            path.push_str(&format!("&tail={tail}"));
        }
        let raw = self.send("GET", &path, None, false)?.bytes().map_err(|e| DockerError::Protocol {
            method: "GET",
            path: path.clone(),
            message: e.to_string(),
        })?;
        Ok(http::demux(&raw))
    }
}

/// The labels of a container in any of Docker's forms: `Config.Labels` of an inspect, `Labels` of a
/// list, `labels` of a deploying tool's description.
pub fn labels(c: &Value) -> &Value {
    ["/Config/Labels", "/Labels", "/labels"]
        .iter()
        .find_map(|at| c.pointer(at).filter(|l| l.is_object()))
        .unwrap_or(&Value::Null)
}

/// The Swarm service a container is a task of; empty for a container that is no task. The one reading
/// of Docker's Swarm labels: every key, owner and card of a container that is
/// a task goes by its service, whose name outlives the task.
pub fn service_of(c: &Value) -> &str {
    labels(c)["com.docker.swarm.service.name"].as_str().unwrap_or_default()
}

/// How long after a container or a service was made or changed it counts as being deployed, in seconds.
const DEPLOY: i64 = 10 * 60;

/// Whether a time of Docker's is within the last [`DEPLOY`] seconds.
fn lately(at: Option<i64>, now: i64) -> bool {
    at.is_some_and(|at| now - at < DEPLOY)
}

/// Whether a container (as Docker lists them) was made a moment ago: a deploy makes a new one, while a
/// restart, a crash's too, keeps the one that is there.
pub fn container_deployed_lately(container: &Value, now: i64) -> bool {
    lately(container["Created"].as_i64(), now)
}

/// Whether a Swarm service was made or changed a moment ago; every deploy changes it.
pub fn service_deployed_lately(service: &Value, now: i64) -> bool {
    lately(service["UpdatedAt"].as_str().and_then(host::parse_rfc3339).map(host::unix_seconds), now)
}

/// Whether a container is a Swarm task.
pub fn is_task(c: &Value) -> bool {
    labels(c)["com.docker.swarm.task.id"].as_str().is_some_and(|id| !id.is_empty())
}
