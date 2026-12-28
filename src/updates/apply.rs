//! One update from beginning to end, and the way back: the image pulled, the app stopped for the
//! copy of what it keeps, its container made again with the same settings on the new image, and its
//! health watched; what does not come up is put back, image and data (ARCHITECTURE.md § Updates).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::backup::under;
use crate::docker::{Docker, labels};
use crate::host::{Cmd, Host};
use crate::net::Client;
use crate::routes::Cx;
use crate::undo::Action;

/// How long an app may take to be well on its new image.
const WELL: Duration = Duration::from_secs(5 * 60);
/// How long a container with nothing to ask must run without starting again.
const STEADY: Duration = Duration::from_secs(60);
/// A folder larger than this is what an app serves, not what it is: it is not copied, and said.
const LARGE: u64 = 10 * 1024 * 1024 * 1024;
/// What stays free on the disk the copies go to.
const SPARE: u64 = 2 * 1024 * 1024 * 1024;
const PULL: Duration = Duration::from_secs(45 * 60);
const LONG: Duration = Duration::from_secs(15 * 60);
/// Folders too wide to be one app's: other apps' files are in them.
const WIDE: [&str; 12] =
    ["/", "/etc", "/opt", "/srv", "/home", "/root", "/var", "/var/lib", "/data", "/mnt", "/media", "/opt/services"];

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

pub fn name_of(c: &Value) -> String {
    text(&c["Name"]).trim_start_matches('/').to_string()
}

pub fn running(c: &Value) -> bool {
    c["State"]["Running"] == true
}

/// The Compose service a container is, where its files are here to make it again from.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Compose {
    pub project: String,
    pub dir: String,
    pub files: Vec<String>,
    env_files: Vec<String>,
    pub service: String,
}

impl Compose {
    /// `None` for a container Compose did not make, or whose files are not on this server (a tool
    /// that keeps them inside itself): that one is made again from its own description.
    pub fn of(host: &dyn Host, c: &Value) -> Option<Self> {
        let label = |key: &str| text(&labels(c)[format!("com.docker.compose.{key}").as_str()]).to_string();
        let list = |key: &str| -> Vec<String> {
            label(key).split(',').map(str::trim).filter(|f| !f.is_empty()).map(str::to_string).collect()
        };
        let this = Self {
            project: label("project"),
            dir: label("project.working_dir"),
            files: list("project.config_files"),
            env_files: list("project.environment_file"),
            service: label("service"),
        };
        let whole = !this.project.is_empty() && !this.service.is_empty() && !this.files.is_empty();
        (whole && this.files.iter().all(|file| host.exists(Path::new(file)))).then_some(this)
    }

    /// Whether the service's image is built from its own files.
    pub fn builds(&self, host: &dyn Host) -> bool {
        self.files.iter().any(|file| {
            let text = host.read_to_string(Path::new(file)).unwrap_or_default();
            !crate::yaml::parse(&text)["services"][self.service.as_str()]["build"].is_null()
        })
    }

    fn command(&self, rest: &[&str]) -> Cmd {
        let mut args = vec!["compose", "-p", self.project.as_str(), "--project-directory", self.dir.as_str()];
        for file in &self.files {
            args.extend(["-f", file.as_str()]);
        }
        for file in &self.env_files {
            args.extend(["--env-file", file.as_str()]);
        }
        args.extend(rest);
        Cmd::new("docker").args(args).timeout(LONG)
    }
}

pub fn ran(host: &dyn Host, cmd: Cmd) -> Result<(), String> {
    let shown = cmd.line();
    match host.run(&cmd) {
        Ok(out) if out.success() => Ok(()),
        Ok(out) => Err(format!("`{shown}` failed: {}", out.stderr_str().trim())),
        Err(e) => Err(format!("`{shown}` could not run: {e}")),
    }
}

/// A container's description as one to make it again from, on `image`: what it got from the image it
/// was made from is left out, so that the new image's own takes its place.
pub fn spec_of(c: &Value, old: &Value, image: &str) -> Value {
    let mut config = c["Config"].clone();
    config["Image"] = json!(image);
    let from = &old["Config"];
    let id = text(&c["Id"]);
    if let Some(fields) = config.as_object_mut() {
        for key in ["Cmd", "Entrypoint", "WorkingDir", "User", "Healthcheck", "StopSignal", "Volumes", "ExposedPorts"] {
            if fields.get(key).is_some_and(|value| *value == from[key]) {
                fields.remove(key);
            }
        }
        if fields.get("Hostname").and_then(Value::as_str).is_some_and(|name| !name.is_empty() && id.starts_with(name)) {
            fields.remove("Hostname");
        }
        if let Some(env) = fields.get_mut("Env").and_then(Value::as_array_mut) {
            let theirs = from["Env"].as_array().cloned().unwrap_or_default();
            env.retain(|line| !theirs.contains(line));
        }
        if let Some(own) = fields.get_mut("Labels").and_then(Value::as_object_mut) {
            own.retain(|key, value| from["Labels"][key.as_str()] != *value);
        }
    }
    let mut spec = config;
    spec["HostConfig"] = c["HostConfig"].clone();
    // a volume without a name of the user's: the new container gets the same one
    let known = |at: &str| {
        let binds = c["HostConfig"]["Binds"].as_array().into_iter().flatten().filter_map(Value::as_str);
        let mounts = c["HostConfig"]["Mounts"].as_array().into_iter().flatten().filter_map(|m| m["Target"].as_str());
        binds
            .filter_map(|b| b.split(':').nth(1))
            .chain(mounts)
            .any(|t| t.trim_end_matches('/') == at.trim_end_matches('/'))
    };
    for m in c["Mounts"].as_array().into_iter().flatten().filter(|m| m["Type"] == "volume") {
        if !known(text(&m["Destination"])) {
            let bind = json!(format!("{}:{}", text(&m["Name"]), text(&m["Destination"])));
            match spec["HostConfig"]["Binds"].as_array_mut() {
                Some(binds) => binds.push(bind),
                None => spec["HostConfig"]["Binds"] = json!([bind]),
            }
        }
    }
    // its networks with the names and addresses it was given on each, not those Docker made up
    let shares = text(&c["HostConfig"]["NetworkMode"]).starts_with("container:");
    if !shares && let Some(networks) = c["NetworkSettings"]["Networks"].as_object() {
        let ends: serde_json::Map<String, Value> = networks
            .iter()
            .map(|(name, n)| {
                let aliases: Vec<&str> = n["Aliases"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .filter(|alias| !id.starts_with(alias))
                    .collect();
                let mut end = json!({ "Aliases": aliases });
                for key in ["IPAMConfig", "Links", "DriverOpts"] {
                    if !n[key].is_null() {
                        end[key] = n[key].clone();
                    }
                }
                (name.clone(), end)
            })
            .collect();
        spec["NetworkingConfig"] = json!({ "EndpointsConfig": ends });
    }
    spec
}

/// How an app is asked whether it is well: decided while the old image still runs, so that what
/// never answered is not held against the new one.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Judge {
    /// Docker's own health check of the container.
    Docker,
    /// Its address in the app table: port, path, and the name to ask under.
    Page { port: u16, path: String, name: Option<String> },
    /// It runs, and goes on running.
    Runs,
}

fn answers(host: &Arc<dyn Host>, c: &Value, port: u16, path: &str, name: Option<&str>) -> bool {
    let Some(at) = crate::routes::lan::address(c) else { return false };
    Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(5))
        .send_as("GET", &format!("http://{at}:{port}{path}"), name, &[], None)
        .is_ok_and(|answer| answer.is_success())
}

impl Judge {
    fn of(host: &Arc<dyn Host>, c: &Value) -> Self {
        if c["State"]["Health"]["Status"] == "healthy" {
            return Judge::Docker;
        }
        let Some(app) = crate::routes::lan::app_of(c) else { return Judge::Runs };
        let env = &c["Config"]["Env"];
        let port = app.port_written(host.as_ref(), c).unwrap_or_else(|| app.port_in(env));
        let name = app.host_in(env, port);
        if answers(host, c, port, app.health, name.as_deref()) {
            Judge::Page { port, path: app.health.to_string(), name }
        } else {
            Judge::Runs
        }
    }

    /// Wait until the container is well; why it is not, once it cannot be or the time is up.
    fn wait(&self, host: &Arc<dyn Host>, docker: &Docker, name: &str, steady: Duration) -> Result<(), String> {
        let started = host.monotonic();
        let mut since = started;
        let mut restarts = None;
        let mut last = String::from("it did not start");
        let mut within = WELL;
        while host.monotonic().saturating_sub(started) < within {
            match docker.container(name) {
                Ok(c) if running(&c) && c["State"]["Restarting"] != true => {
                    let count = c["RestartCount"].as_i64().unwrap_or(0);
                    if restarts.is_some_and(|before| count > before) {
                        since = host.monotonic();
                        if count >= 3 {
                            return Err(format!("{name} stopped and started again {count} times"));
                        }
                    }
                    restarts = Some(count);
                    // a check that Docker makes seldom has not spoken yet after five minutes
                    let check = &c["Config"]["Healthcheck"];
                    let nanos = |key: &str| Duration::from_nanos(check[key].as_u64().unwrap_or(0));
                    if *self == Judge::Docker {
                        within = WELL.max(nanos("StartPeriod") + nanos("Interval") * 2 + STEADY).min(LONG);
                    }
                    match self {
                        Judge::Docker => match text(&c["State"]["Health"]["Status"]) {
                            "healthy" => return Ok(()),
                            "" => last = format!("{name} runs, and has no health check any more"),
                            status => last = format!("{name} is {status} to its own health check"),
                        },
                        Judge::Page { port, path, name: site } => {
                            if answers(host, &c, *port, path, site.as_deref()) {
                                return Ok(());
                            }
                            last = format!("{name} runs, and {path} on its port {port} does not answer");
                        }
                        Judge::Runs => last = format!("{name} did not run for a minute without starting again"),
                    }
                    // a new image may have dropped its health check: then a steady minute counts
                    let bare = *self == Judge::Runs || (*self == Judge::Docker && c["State"]["Health"].is_null());
                    if bare && host.monotonic().saturating_sub(since) >= steady {
                        return Ok(());
                    }
                }
                Ok(c) => {
                    since = host.monotonic();
                    last = format!("{name} does not run (exit code {})", c["State"]["ExitCode"]);
                    if c["RestartCount"].as_i64().unwrap_or(0) >= 5 {
                        return Err(format!("{name} stopped and started again {} times", c["RestartCount"]));
                    }
                }
                Err(e) => last = e.to_string(),
            }
            host.sleep(Duration::from_secs(3));
        }
        Err(last)
    }
}

/// A folder or file of an app's, and moi's copy of it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Copied {
    pub path: String,
    pub copy: String,
}

/// The name an app's image from before its last update is kept under. Without one it would be gone the
/// moment its tag moves on: an engine that keeps its images in containerd (a new Docker's default)
/// has none without a name, whatever still runs from it.
pub const BEFORE: &str = "moi-before-update/";

/// [`BEFORE`] with a container's name, as an image may be called.
pub fn before(container: &str) -> String {
    let mut name = String::new();
    for c in container.to_lowercase().chars() {
        let c = if c.is_ascii_lowercase() || c.is_ascii_digit() { c } else { '-' };
        if c != '-' || !(name.is_empty() || name.ends_with('-')) {
            name.push(c);
        }
    }
    format!("{BEFORE}{}:latest", name.trim_end_matches('-'))
}

/// The image a container was made from, or what moi kept of it.
fn image_of(docker: &Docker, c: &Value) -> Option<Value> {
    let id = text(&c["Image"]);
    docker.image(id).ok().or_else(|| docker.image(&before(&name_of(c))).ok().filter(|image| image["Id"] == id))
}

/// Everything that puts an app back as it was before an update.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Back {
    /// The app on the watched list.
    pub key: String,
    /// What people call it.
    pub app: String,
    pub container: String,
    /// The name its image goes by in the compose file or the container (`postgres:16`).
    pub reference: String,
    /// The image it ran before.
    pub image: String,
    /// What it was, for people.
    pub was: String,
    /// What it got: never taken again by itself once this was undone.
    pub got: String,
    /// The compose file, where the update changed it, and the copy from before.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub file: Option<Copied>,
    /// The folder in moi's archive with the description of its container and its data.
    pub kept: String,
    pub data: Vec<Copied>,
    /// The logs among that data: not in the copy, and left as they are when it is put back.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub logs: Vec<String>,
}

/// An update to do.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Next {
    /// What the container's image is called after it: the same as now unless the tag changes.
    pub reference: String,
    /// The digest the registry has under it.
    pub digest: String,
    /// Before and after, for people.
    pub from: String,
    pub to: String,
    /// Why it is done, for the change.
    pub why: String,
}

/// How an update ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Done {
    /// The app runs the new image; what was left out of the copy.
    Updated { back: Box<Back>, left_out: Vec<String> },
    /// The registry's new digest is the very image that runs here (another machine's was made anew).
    Same,
    /// Nothing changed: why.
    Not(String),
    /// It was updated, was not well, and is back as it was: why.
    Back(String),
    /// It was updated, was not well, and moi could not put it back: why, and what is left to do.
    Stuck(String),
}

/// The containers one update touches: the app's, those that live in its network, and the databases of
/// its project, which stop while they are copied.
struct Group {
    main: Value,
    guests: Vec<Value>,
    databases: Vec<Value>,
}

impl Group {
    fn of(all: &[Value], main: &Value) -> Self {
        let (id, name) = (text(&main["Id"]), name_of(main));
        let guests = all.iter().filter(|c| {
            text(&c["HostConfig"]["NetworkMode"]).strip_prefix("container:").is_some_and(|of| of == id || of == name)
        });
        let project = text(&labels(main)["com.docker.compose.project"]);
        let databases = all.iter().filter(|c| {
            !project.is_empty()
                && text(&labels(c)["com.docker.compose.project"]) == project
                && c["Id"] != main["Id"]
                && running(c)
                && crate::backup::database_engine(text(&c["Config"]["Image"]), &c["Config"]["Env"]).is_some()
        });
        Self {
            guests: guests.filter(|c| running(c)).cloned().collect(),
            databases: databases.cloned().collect(),
            main: main.clone(),
        }
    }

    fn everyone(&self) -> impl Iterator<Item = &Value> {
        self.guests.iter().chain([&self.main]).chain(&self.databases)
    }

    /// Where the app and its databases keep what makes them this server's: the folders and volumes
    /// they write, less what moi was told can be had again, their `logs`, what other containers write
    /// too (a folder of films, of downloads), the machine's own, and what is too large, which is named.
    fn data(
        &self,
        host: &dyn Host,
        config: &crate::config::Config,
        all: &[Value],
        logs: &[String],
    ) -> Result<(Vec<String>, Vec<String>), String> {
        let writes = |c: &Value| -> Vec<String> {
            c["Mounts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m["RW"] == true && matches!(text(&m["Type"]), "bind" | "volume"))
                .map(|m| text(&m["Source"]).trim_end_matches('/').to_string())
                .filter(|source| source.starts_with('/'))
                .collect()
        };
        let ours: Vec<&str> = self.everyone().map(|c| text(&c["Id"])).collect();
        let others: Vec<String> = all.iter().filter(|c| !ours.contains(&text(&c["Id"]))).flat_map(writes).collect();
        let (mut paths, mut left_out): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
        for (c, database) in [(&self.main, false)].into_iter().chain(self.databases.iter().map(|c| (c, true))) {
            let database =
                database || crate::backup::database_engine(text(&c["Config"]["Image"]), &c["Config"]["Env"]).is_some();
            for path in writes(c) {
                if WIDE.contains(&path.as_str())
                    || crate::backup::HOST_SYSTEM_PATHS.iter().any(|system| under(&path, system))
                    || config.data.fungible.iter().any(|f| under(&path, f))
                    || logs.iter().any(|log| under(&path, log))
                    || paths.iter().any(|p| under(&path, p))
                    || !host.exists(Path::new(&path))
                {
                    continue;
                }
                // (a tool that mounts a folder above it, as an editor of everything does, shares nothing)
                if others.iter().any(|other| under(other, &path)) {
                    left_out.push(format!("{path} (other apps write there too)"));
                    continue;
                }
                let size = size_without(host, &path, logs);
                if size > LARGE {
                    let words = crate::archive::size_words(size);
                    if database {
                        return Err(format!(
                            "its database in {path} holds {words}, more than moi copies before an update: `moi updates bump {}` updates it without a copy after a yes",
                            name_of(&self.main)
                        ));
                    }
                    left_out.push(format!("{path} ({words})"));
                    continue;
                }
                paths.retain(|p| !under(p, &path));
                paths.push(path);
            }
        }
        Ok((paths, left_out))
    }
}

fn copy_tree(host: &dyn Host, from: &str, to: &str) -> Result<(), String> {
    if let Some(parent) = Path::new(to).parent() {
        host.create_dir_all(parent, 0o700).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
    }
    ran(host, Cmd::new("cp").args(["-a", "--reflink=auto", "-T", from, to]).timeout(LONG))
}

/// How large a tree is without the logs in it.
fn size_without(host: &dyn Host, path: &str, logs: &[String]) -> u64 {
    let of = |path: &str| crate::backup::run::tree_size(host, Path::new(path));
    of(path).saturating_sub(logs.iter().filter(|log| under(log, path)).map(|log| of(log)).sum())
}

/// [`copy_tree`] without the logs in it: a folder that holds one is made anew, as whose it is and
/// with its permissions, and what else is in it copied piece by piece.
fn copy_without(host: &dyn Host, from: &str, to: &str, logs: &[String]) -> Result<(), String> {
    if !logs.iter().any(|log| under(log, from)) {
        return copy_tree(host, from, to);
    }
    let mode = host.metadata(Path::new(from)).map_or(0o700, |m| m.mode & 0o7777);
    host.create_dir_all(Path::new(to), mode).map_err(|e| format!("cannot create {to}: {e}"))?;
    let like = format!("--reference={from}");
    for program in ["chown", "chmod"] {
        ran(host, Cmd::new(program).args([like.as_str(), to]))?;
    }
    let mut names = host.read_dir(Path::new(from)).map_err(|e| format!("cannot read {from}: {e}"))?;
    names.sort();
    for name in names {
        let path = format!("{from}/{name}");
        if !logs.iter().any(|log| under(&path, log)) {
            copy_without(host, &path, &format!("{to}/{name}"), logs)?;
        }
    }
    Ok(())
}

/// Make a container again on the image its reference names now. `anew`: also where nothing of its own
/// changed, as for one that lives in another's network, which has another id now.
fn recreate(cx: &Cx<'_>, docker: &Docker, c: &Value, reference: &str, anew: bool) -> Result<(), String> {
    let host = cx.host.as_ref();
    if let Some(compose) = Compose::of(host, c) {
        let mut rest = vec!["up", "-d", "--no-deps", "--pull", "never"];
        if anew {
            rest.push("--force-recreate");
        }
        rest.push(&compose.service);
        return ran(host, compose.command(&rest));
    }
    let name = name_of(c);
    let old = image_of(docker, c).unwrap_or(Value::Null);
    let mut spec = spec_of(c, &old, reference);
    // the container it lives in has another id now, and the same name
    if let Some(of) = text(&c["HostConfig"]["NetworkMode"]).strip_prefix("container:") {
        let home = docker.containers_inspect().unwrap_or_default();
        let home = home.iter().find(|h| text(&h["Id"]).starts_with(of) || name_of(h) == of).map(name_of);
        if let Some(home) = home.or_else(|| c["moi"]["home"].as_str().map(str::to_string)) {
            spec["HostConfig"]["NetworkMode"] = json!(format!("container:{home}"));
        }
    }
    let there = docker.container(&name).is_ok();
    let aside = format!("{name}-before-moi");
    if there {
        let _ = docker.stop(&name);
        docker.rename(&name, &aside).map_err(|e| e.to_string())?;
    }
    let made = docker.create_container(&name, &spec).and_then(|_| docker.start(&name));
    match made {
        Ok(()) => {
            if there {
                // its volumes stay: the new container has them
                let _ = docker.remove_container_only(&aside);
            }
            Ok(())
        }
        Err(e) => {
            if there {
                let _ = docker.remove_container_only(&name);
                let _ = docker.rename(&aside, &name);
                let _ = docker.start(&name);
            }
            Err(format!("{name} could not be made again: {e}"))
        }
    }
}

/// Do one update. The caller holds the updates' lock.
///
/// `large`: also where a database is too large to copy, after the user's yes.
pub fn update(
    cx: &Cx<'_>,
    docker: &Docker,
    key: &str,
    container: &str,
    next: &Next,
    file: Option<(String, String)>,
    large: bool,
) -> Done {
    let host = cx.host.as_ref();
    let all = match docker.containers_inspect() {
        Ok(all) => all,
        Err(e) => return Done::Not(format!("Docker does not answer: {e}")),
    };
    let Some(main) = all.iter().find(|c| name_of(c) == container) else {
        return Done::Not(format!("there is no container {container} any more"));
    };
    let group = Group::of(&all, main);
    // what no backup takes either: an app writes its logs again
    let logs: Vec<String> = crate::deployers::remade(host, &group.everyone().cloned().collect::<Vec<_>>())
        .into_iter()
        .map(|(path, _)| path)
        .collect();
    let (paths, left_out) = match group.data(host, &cx.loaded.config, &all, &logs) {
        Ok(found) => found,
        Err(_) if large => (Vec::new(), vec!["its database, which is too large".to_string()]),
        Err(why) => return Done::Not(why),
    };
    let size: u64 = paths.iter().map(|p| size_without(host, p, &logs)).sum();
    if let Ok(space) = host.statvfs(&cx.state.archive()).or_else(|_| host.statvfs(Path::new("/")))
        && space.blocks_available * space.block_size < size + SPARE
    {
        return Done::Not(format!(
            "there is no room for the copy of what it keeps ({}): the disk of {} has {} left",
            crate::archive::size_words(size),
            cx.state.archive().display(),
            crate::archive::size_words(space.blocks_available * space.block_size)
        ));
    }
    let judges: Vec<(String, Judge)> =
        [main].into_iter().chain(&group.guests).map(|c| (name_of(c), Judge::of(cx.host, c))).collect();
    let old = text(&main["Image"]).to_string();
    // the image it runs gets a name of moi's before its own moves on
    let name = before(container);
    if docker.image(&old).is_err() {
        // it moved on already (a pull by hand): the registry may still have it under its digest
        let repository = next.reference.rsplit_once(':').filter(|(_, tag)| !tag.contains('/'));
        let repository = repository.map_or(next.reference.as_str(), |(name, _)| name);
        let fixed = format!("{repository}@{old}");
        if ran(host, Cmd::new("docker").args(["pull", "--quiet", fixed.as_str()]).timeout(PULL)).is_err() {
            return Done::Not(format!(
                "the image it runs is no longer on this server, so there would be no way back: `docker compose up -d` or a restart by hand takes the new one ({})",
                next.to
            ));
        }
    }
    if let Err(why) = ran(host, Cmd::new("docker").args(["tag", old.as_str(), name.as_str()])) {
        return Done::Not(why);
    }
    shows(container, "Loading it", 0.1);
    if let Err(why) = ran(host, Cmd::new("docker").args(["pull", "--quiet", next.reference.as_str()]).timeout(PULL)) {
        return Done::Not(why);
    }
    let now = crate::host::unix_seconds(host.now());
    let kept = cx.state.archive().join("updates").join(format!("{}-{container}", crate::archive::stamp_at(now)));
    let mut back = Back {
        key: key.to_string(),
        app: crate::apps::called(text(&main["Config"]["Image"]), container).to_string(),
        container: container.to_string(),
        reference: text(&main["Config"]["Image"]).to_string(),
        image: old.clone(),
        was: next.from.clone(),
        got: next.digest.clone(),
        file: None,
        kept: kept.display().to_string(),
        data: Vec::new(),
        logs: logs.into_iter().filter(|log| paths.iter().any(|path| under(log, path))).collect(),
    };
    // a plan has not pulled it, so there is nothing more to look at: one that is not well is put back
    if host.planning() {
        return Done::Updated { back: Box::new(back), left_out };
    }
    let new = match docker.image(&next.reference) {
        Ok(new) if new["Id"] == old.as_str() => return Done::Same,
        Ok(new) => text(&new["Id"]).to_string(),
        Err(e) => return Done::Not(format!("the image moi pulled is not there: {e}")),
    };

    // from here on the app is away: its checks wait, and every way out puts it back
    let names: Vec<String> = group.everyone().map(name_of).collect();
    for name in &names {
        crate::fit::replacing_for(host, cx.db, name);
    }
    shows(container, "Copying its data", 0.45);
    let copied = stop_and_copy(cx, docker, &group, &kept, &paths, &mut back);
    let updated = copied.and_then(|()| {
        if let Some((path, new)) = &file {
            back.file = Some(change_file(host, &kept, path, new)?);
        }
        shows(container, "Starting it", 0.7);
        start_databases(cx, docker, &group)?;
        recreate(cx, docker, main, &next.reference, false)?;
        judges[0].1.wait(cx.host, docker, container, STEADY)?;
        for (guest, (name, judge)) in group.guests.iter().zip(&judges[1..]) {
            recreate(cx, docker, guest, text(&guest["Config"]["Image"]), true)?;
            judge.wait(cx.host, docker, name, STEADY)?;
        }
        Ok(())
    });
    if updated.is_err() {
        shows(container, "Putting it back", 0.8);
    }
    let done = match updated {
        Ok(()) => Done::Updated { back: Box::new(back), left_out },
        Err(why) => match put_back(cx, docker, &back) {
            Ok(()) => {
                let _ = crate::init::remove_tree(host, &kept);
                // nothing runs it, and nothing will
                let _ = docker.remove_image(&new);
                Done::Back(why)
            }
            Err(stuck) => Done::Stuck(format!("{why}. Putting it back failed too: {stuck}")),
        },
    };
    for name in &names {
        crate::fit::replaced(host, cx.db, name);
    }
    done
}

/// What the app's card says while it is updated.
fn shows(container: &str, step: &str, done: f32) {
    crate::app::apps::work(container, crate::app::apps::State::Updating, step, done);
}

fn stop_and_copy(
    cx: &Cx<'_>,
    docker: &Docker,
    group: &Group,
    kept: &Path,
    paths: &[String],
    back: &mut Back,
) -> Result<(), String> {
    let host = cx.host.as_ref();
    host.create_dir_all(kept, 0o700).map_err(|e| format!("cannot create {}: {e}", kept.display()))?;
    let described = serde_json::to_string_pretty(&group.main).unwrap_or_default();
    host.write(&kept.join("container.json"), described.as_bytes(), 0o600)
        .map_err(|e| format!("cannot write {}: {e}", kept.display()))?;
    for c in group.everyone() {
        docker.stop(&name_of(c)).map_err(|e| format!("{} does not stop: {e}", name_of(c)))?;
    }
    for path in paths {
        let copy = format!("{}/data{path}", kept.display());
        copy_without(host, path, &copy, &back.logs)?;
        back.data.push(Copied { path: path.clone(), copy });
    }
    Ok(())
}

fn start_databases(cx: &Cx<'_>, docker: &Docker, group: &Group) -> Result<(), String> {
    for c in &group.databases {
        let name = name_of(c);
        docker.start(&name).map_err(|e| format!("the database {name} does not start again: {e}"))?;
        let judge = if c["State"]["Health"].is_null() { Judge::Runs } else { Judge::Docker };
        judge.wait(cx.host, docker, &name, Duration::from_secs(5))?;
    }
    Ok(())
}

fn change_file(host: &dyn Host, kept: &Path, path: &str, new: &str) -> Result<Copied, String> {
    let file = Path::new(path);
    let copy: PathBuf = kept.join("compose").join(file.file_name().unwrap_or_default());
    let mode = host.metadata(file).map(|m| m.mode & 0o7777).unwrap_or(0o644);
    let was = host.read(file).map_err(|e| format!("cannot read {path}: {e}"))?;
    host.create_dir_all(&kept.join("compose"), 0o700).map_err(|e| format!("cannot create {}: {e}", kept.display()))?;
    host.write(&copy, &was, mode).map_err(|e| format!("cannot write {}: {e}", copy.display()))?;
    host.write(file, new.as_bytes(), mode).map_err(|e| format!("cannot write {path}: {e}"))?;
    Ok(Copied { path: path.to_string(), copy: copy.display().to_string() })
}

/// Put an app back as it was before an update: its image, its compose file, and what it kept. What
/// it wrote since goes into moi's archive. Used when the new image is not well, and by `moi undo`.
///
/// # Errors
/// What stopped it, in words: what was done before that stays done.
pub fn put_back(cx: &Cx<'_>, docker: &Docker, back: &Back) -> Result<(), String> {
    let host = cx.host.as_ref();
    let kept = before(&back.container);
    if docker.image(&kept).ok().is_none_or(|image| image["Id"] != back.image.as_str()) {
        return Err(format!(
            "the image {} ran before ({}) is gone: moi keeps it until the next update of it succeeds",
            back.app, back.was
        ));
    }
    if let Some(gone) = back
        .data
        .iter()
        .map(|d| &d.copy)
        .chain(back.file.iter().map(|f| &f.copy))
        .find(|copy| !host.exists(Path::new(copy)))
    {
        return Err(format!(
            "moi's copy of what {} kept is gone ({gone}), and its older image may not read what is there now: nothing was changed",
            back.app
        ));
    }
    let described = host.read_to_string(&Path::new(&back.kept).join("container.json"));
    let was: Value = described.ok().and_then(|text| serde_json::from_str(&text).ok()).unwrap_or(Value::Null);
    let all = docker.containers_inspect().map_err(|e| format!("Docker does not answer: {e}"))?;
    let now = all.iter().find(|c| name_of(c) == back.container).unwrap_or(&was);
    // what lives in its network is made again after it, whichever of its ids it knew
    let ids = [text(&was["Id"]), text(&now["Id"]), back.container.as_str()];
    let mut guests: Vec<Value> = all
        .iter()
        .filter(|c| {
            text(&c["HostConfig"]["NetworkMode"]).strip_prefix("container:").is_some_and(|of| ids.contains(&of))
        })
        .cloned()
        .collect();
    for guest in &mut guests {
        guest["moi"] = json!({ "home": back.container });
    }
    let databases: Vec<Value> = all
        .iter()
        .filter(|c| {
            let project = text(&labels(&was)["com.docker.compose.project"]);
            !project.is_empty()
                && text(&labels(c)["com.docker.compose.project"]) == project
                && name_of(c) != back.container
                && crate::backup::database_engine(text(&c["Config"]["Image"]), &c["Config"]["Env"]).is_some()
        })
        .filter(|c| {
            let holds = |m: &Value| back.data.iter().any(|d| d.path == text(&m["Source"]).trim_end_matches('/'));
            c["Mounts"].as_array().into_iter().flatten().any(holds)
        })
        .cloned()
        .collect();
    for name in guests.iter().map(name_of).chain([back.container.clone()]).chain(databases.iter().map(name_of)) {
        let _ = docker.stop(&name);
    }
    let stamp = crate::archive::stamp_at(crate::host::unix_seconds(host.now()));
    let since = cx.state.archive().join("updates").join(format!("{stamp}-{}-since", back.container));
    for data in &back.data {
        let aside = format!("{}{}", since.display(), data.path);
        if let Some(parent) = Path::new(&aside).parent() {
            host.create_dir_all(parent, 0o700).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
        }
        ran(host, Cmd::new("mv").args(["-T", data.path.as_str(), aside.as_str()]).timeout(LONG))?;
        copy_tree(host, &data.copy, &data.path)?;
        // the logs were in no copy: they go on where they are
        for log in back.logs.iter().filter(|log| under(log, &data.path)) {
            let there = format!("{}{log}", since.display());
            if host.exists(Path::new(&there)) {
                ran(host, Cmd::new("mv").args(["-T", there.as_str(), log.as_str()]).timeout(LONG))?;
            }
        }
    }
    if let Some(file) = &back.file {
        let text = host.read(Path::new(&file.copy)).map_err(|e| format!("cannot read {}: {e}", file.copy))?;
        let mode = host.metadata(Path::new(&file.path)).map(|m| m.mode & 0o7777).unwrap_or(0o644);
        host.write(Path::new(&file.path), &text, mode).map_err(|e| format!("cannot write {}: {e}", file.path))?;
    }
    ran(host, Cmd::new("docker").args(["tag", kept.as_str(), back.reference.as_str()]))?;
    for c in &databases {
        docker.start(&name_of(c)).map_err(|e| format!("the database {} does not start again: {e}", name_of(c)))?;
    }
    let from = if was.is_null() { now } else { &was };
    recreate(cx, docker, from, &back.reference, false)?;
    // it was well on this image: what is waited for is only that it runs
    Judge::Runs.wait(cx.host, docker, &back.container, Duration::from_secs(10))?;
    for guest in &guests {
        recreate(cx, docker, guest, text(&guest["Config"]["Image"]), true)?;
    }
    super::refuse(cx.db, &back.key, &back.got);
    Ok(())
}

/// The undo of an update, as a command.
pub fn undo(back: &Back) -> String {
    crate::undo::command(Action::Updated { back: Box::new(back.clone()) })
}
