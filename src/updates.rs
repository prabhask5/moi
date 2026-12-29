//! Containers kept up to date (ARCHITECTURE.md § Updates): which ones, what their registries have
//! for them, and the night's run. One update and its way back are in [`apply`], what is asked of a
//! registry in [`registry`], how far a step is in [`version`], what moi writes in a compose file in
//! [`compose`], and what becomes of a Watchtower that did this job in [`watchtower`].

mod apply;
mod compose;
pub mod registry;
pub mod version;
pub mod watchtower;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub use apply::{Back, Copied, before, put_back};
use apply::{Compose, Done, Next, name_of, running};
use registry::{Image, Registry};
use version::{Step, Version};

use crate::config::Config;
use crate::docker::{Docker, labels};
use crate::host::{Host, unix_seconds};
use crate::routes::Cx;
use crate::state::db::Db;
use crate::state::record::{self, Base};
use crate::talk::{self, Change, Place, Question};

/// The owner of the push monitor the night's run reports to.
pub const MONITOR: &str = "updates";
const RECORD: &str = "updates";
/// One update at a time, whoever starts it: the daemon or somebody at a terminal. A backup waits for
/// it (`backup::run`), because an app that is away for its update has nothing to dump.
pub const LOCK: &str = "/run/moi-updates.lock";
/// How long what a registry answered counts as now, for the list.
const FRESH: i64 = 3600;

/// The last time moi updated an app.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Last {
    pub at: i64,
    pub from: String,
    pub to: String,
    /// Why it is not on the new one: it was not well, and was put back.
    pub why: Option<String>,
    /// The image and the copies from before it, which go when the next one succeeds.
    pub image: String,
    pub kept: String,
}

/// Something newer than what runs.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Newer {
    /// The image as the container would name it.
    pub reference: String,
    pub digest: String,
    /// The release, where the image or its tag says one.
    pub version: Option<String>,
    /// Why moi does not take it by itself; `None`: it does, the next night.
    pub waits: Option<String>,
}

/// What a registry has for an app: something newer under its tag (or its pin, where that is moi's),
/// and a newer release than the tag it pins.
type Found = (Option<Newer>, Option<Newer>);

/// What moi knows of one app's image.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct App {
    /// What people call it, and its container: for the screen, which asks nobody.
    pub app: String,
    pub container: String,
    pub looked: i64,
    pub newer: Option<Newer>,
    /// A newer release than the tag the user pinned.
    pub release: Option<Newer>,
    /// Why nothing could be said.
    pub problem: Option<String>,
    pub last: Option<Last>,
    /// Digests that were not well here, or that the user undid: never taken again by itself.
    pub refused: Vec<String>,
}

/// moi's record of its updates.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub apps: BTreeMap<String, App>,
    /// What moi manages and has put on the list once: taken off by the user, it stays off.
    pub seeded: Vec<String>,
    /// What the user said to taking Watchtower's list over, and to removing it.
    pub watchtower: BTreeMap<String, bool>,
    #[serde(skip)]
    base: Base,
}

impl Kept {
    pub fn load(db: &Db) -> Self {
        record::load(db, RECORD, |kept: &Kept| &kept.base)
    }

    pub fn save(&self, db: &Db) {
        record::save(db, RECORD, self, &self.base);
    }
}

/// Never take `digest` for `key` again by itself.
fn refuse(db: &Db, key: &str, digest: &str) {
    let mut kept = Kept::load(db);
    let app = kept.apps.entry(key.to_string()).or_default();
    if !digest.is_empty() && !app.refused.iter().any(|d| d == digest) {
        app.refused.push(digest.to_string());
    }
    kept.save(db);
}

/// A container, as `moi updates` lists it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct One {
    /// The name it is watched under: `project/service` for one of Compose, else the container's.
    pub key: String,
    pub container: String,
    /// The app's name for people.
    pub app: String,
    pub image: String,
    pub watched: bool,
    /// Why moi cannot keep it up to date: whose it is, or where its image comes from.
    pub not: Option<String>,
    /// moi installed it, and so moves the release its compose file pins.
    pub mois: bool,
    /// moi works with it, whoever installed it.
    pub managed: bool,
    #[serde(skip)]
    c: Value,
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// The name a container is watched under.
pub fn key_of(c: &Value) -> String {
    let label = |key: &str| text(&labels(c)[key]).to_string();
    let (project, service) = (label("com.docker.compose.project"), label("com.docker.compose.service"));
    if project.is_empty() || service.is_empty() { name_of(c) } else { format!("{project}/{service}") }
}

/// Every container that runs here or is watched, by the app's name.
///
/// # Errors
/// Docker did not answer.
pub fn list(host: &Arc<dyn Host>, docker: &Docker, config: &Config) -> Result<Vec<One>, String> {
    let all = docker.containers_inspect().map_err(|e| format!("Docker does not answer: {e}"))?;
    let services = docker.services().unwrap_or_default();
    let deployers =
        crate::deployers::Deployers::on(host.as_ref(), &all.iter().chain(&services).cloned().collect::<Vec<_>>());
    let stacks = crate::uninstall::own_stacks(host.as_ref());
    let mut ones: Vec<One> = Vec::new();
    for c in &all {
        // a task of the Swarm goes by its service: its own name is another after each update
        let service = crate::docker::service_of(c);
        let task = crate::docker::is_task(c) && !service.is_empty();
        let (key, container) = if task { (service.to_string(), service.to_string()) } else { (key_of(c), name_of(c)) };
        let image = text(&c["Config"]["Image"]).to_string();
        let app = crate::routes::lan::app_of(c).map_or(container.as_str(), |app| app.name).to_string();
        let mois = Docker::compose_dir(c).is_some_and(|dir| stacks.contains(&dir.trim_end_matches('/')));
        let is = |wanted: &Option<String>| wanted.as_deref() == Some(container.as_str());
        let managed = mois
            || (config.monitors.kuma.enabled
                && (is(&config.monitors.kuma.container)
                    || (config.monitors.kuma.container.is_none() && app == "Uptime Kuma")))
            || (config.beszel.enabled && is(&config.beszel.container))
            || (config.adguard.username.is_some() && app == "AdGuard Home")
            || (config.homepage.on() && app == "Homepage");
        let watched = config.updates.watch.contains(&key);
        if !running(c) && !watched {
            continue;
        }
        let source_of_a_tool = || {
            c["Mounts"].as_array().into_iter().flatten().find_map(|m| deployers.by_dir(text(&m["Source"]), &container))
        };
        let not = if let Some(by) = deployers.by(c).or_else(|| (!mois).then(source_of_a_tool).flatten()) {
            Some(by.reason())
        } else if crate::docker::is_task(c) || deployers.tools.iter().any(|t| t.name == container) {
            Some("it deploys other apps, or belongs to the Swarm: updated by its own means".to_string())
        } else if c["HostConfig"]["AutoRemove"] == true {
            Some("it is made for one run and removed when it ends".to_string())
        } else if Compose::of(host.as_ref(), c).is_some_and(|compose| compose.builds(host.as_ref()))
            || built_here(docker, c)
        {
            Some("its image is built on this server: no registry has a newer one".to_string())
        } else if Image::parse(&image).is_none() {
            Some("its image is one fixed build (a digest), not a tag that moves".to_string())
        } else {
            None
        };
        // several containers of one service are one app here
        if !ones.iter().any(|one| one.key == key) {
            ones.push(One { key, container, app, image, watched, not, mois, managed, c: c.clone() });
        }
    }
    ones.sort_by(|a, b| {
        (!a.watched, a.app.to_lowercase(), &a.container).cmp(&(!b.watched, b.app.to_lowercase(), &b.container))
    });
    Ok(ones)
}

/// The one a user means: its container, the name it is watched under, its service, or its app's name.
pub fn named<'a>(ones: &'a [One], name: &str) -> Option<&'a One> {
    let word = |text: &str| text.to_lowercase().replace([' ', '-', '_'], "");
    ones.iter()
        .find(|one| one.container == name || one.key == name)
        .or_else(|| ones.iter().find(|one| one.key.rsplit('/').next() == Some(name)))
        .or_else(|| {
            let mut found =
                ones.iter().filter(|one| word(&one.app) == word(name) || word(&one.app).ends_with(&word(name)));
            found.next().filter(|_| found.next().is_none())
        })
}

/// The labels of the image a container was made from; the container's own, which hold them, where the
/// image has no name here any more.
fn labels_of(image: &Value, c: &Value) -> BTreeMap<String, String> {
    let from = if image["Config"]["Labels"].is_object() { &image["Config"]["Labels"] } else { labels(c) };
    from.as_object()
        .into_iter()
        .flatten()
        .filter_map(|(key, value)| Some((key.clone(), value.as_str()?.to_string())))
        .collect()
}

/// Whether an image has no digest of a registry: it was built on this server.
fn built_here(docker: &Docker, c: &Value) -> bool {
    docker.image(text(&c["Image"])).is_ok_and(|image| words(&image["RepoDigests"]).is_empty())
}

/// The release an image says it is: its label, unless that is its base system's own.
fn release(labels: &BTreeMap<String, String>) -> Option<String> {
    let base = labels.get("org.opencontainers.image.ref.name").map(String::as_str);
    if matches!(base, Some("ubuntu" | "debian" | "alpine" | "fedora" | "rockylinux" | "almalinux")) {
        return None;
    }
    let label =
        ["org.opencontainers.image.version", "org.label-schema.version"].iter().find_map(|key| labels.get(*key))?;
    // (a label that says `nightly` or `main` names no release)
    (label.len() <= 60 && label.contains(|c: char| c.is_ascii_digit())).then(|| label.clone())
}

/// The major version of a database's data, from its image's environment: what is in its folder is
/// not read by another.
fn engine_major(env: &[String]) -> Option<String> {
    let value = |key: &str| env.iter().find_map(|line| line.strip_prefix(key)?.strip_prefix('=')).map(str::to_string);
    let two = |version: String| {
        let version = version.rsplit(':').next().unwrap_or_default().to_string();
        version.split('.').take(2).collect::<Vec<_>>().join(".")
    };
    value("PG_MAJOR").or_else(|| value("MYSQL_MAJOR")).or_else(|| value("MARIADB_VERSION").map(two))
}

fn words(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect()
}

fn short(digest: &str) -> &str {
    let digest = digest.rsplit("sha256:").next().unwrap_or(digest);
    digest.get(..12).unwrap_or(digest)
}

/// An image for people: its release where it says one, and which build.
fn called(version: Option<&str>, digest: &str) -> String {
    match version {
        Some(version) => format!("{version} ({})", short(digest)),
        None => format!("the build {}", short(digest)),
    }
}

/// Ask the registry what it has for one app.
///
/// # Errors
/// Why nothing can be said, in words.
fn ask(registry: &Registry, docker: &Docker, config: &Config, one: &One, refused: &[String]) -> Result<Found, String> {
    let image = Image::parse(&one.image).ok_or("its image names no tag of a registry")?;
    let here = docker.image(text(&one.c["Image"])).unwrap_or(Value::Null);
    // an engine that keeps its images in containerd calls one by its digest, and has it no more once
    // its tag moved on
    let mut digests = words(&here["RepoDigests"]);
    digests.push(text(&one.c["Image"]).to_string());
    let have = labels_of(&here, &one.c);
    let env = &one.c["Config"]["Env"];
    let engine = crate::backup::database_engine(&one.image, env);
    let machine = here["Architecture"].as_str().unwrap_or("amd64");
    // why moi leaves a release to the user, if it does
    let waits = |image: &Image, from: Option<&str>| -> Result<(Option<String>, Option<String>), String> {
        let new = registry.describe(image, machine)?;
        let version = release(&new.labels)
            .or_else(|| Version::parse(&image.tag).filter(Version::pins).map(|_| image.tag.clone()));
        if engine.is_some() {
            let (had, gets) = (engine_major(&words(env)), engine_major(&new.env));
            if let (Some(had), Some(gets)) = (&had, &gets)
                && had != gets
            {
                return Ok((
                    version,
                    Some(format!(
                        "it is a database, and {gets} does not read the data {had} wrote: its data is moved to it by hand, with a dump"
                    )),
                ));
            }
        }
        let step =
            from.and_then(Version::parse).zip(version.as_deref().and_then(Version::parse)).map(|(a, b)| a.step(&b));
        let large = step == Some(Step::Major) && config.updates.major == "ask";
        Ok((
            version,
            large.then(|| "it is a new major version, whose authors may have changed what it needs".to_string()),
        ))
    };
    let had = release(&have).or_else(|| Version::parse(&image.tag).filter(Version::pins).map(|_| image.tag.clone()));
    let digest = registry.digest(&image)?;
    let mut newer = None;
    if !digests.iter().any(|d| d.ends_with(&digest)) {
        let (version, waits) = waits(&image, had.as_deref())?;
        let waits = waits
            .or_else(|| refused.contains(&digest).then(|| "it did not run well here, or you undid it".to_string()));
        newer = Some(Newer { reference: one.image.clone(), digest, version, waits });
    }
    let mut found = None;
    if Version::parse(&image.tag).is_some_and(|v| v.pins()) {
        let tags = registry.tags(&image)?;
        let of = |tag: String| -> Result<Newer, String> {
            let to = Image { tag: tag.clone(), ..image.clone() };
            let digest = registry.digest(&to)?;
            let (_, waits) = waits(&to, Some(&image.tag))?;
            let name = one.image.rsplit_once(':').map_or(one.image.as_str(), |(name, _)| name);
            Ok(Newer { reference: format!("{name}:{tag}"), digest, version: Some(tag), waits })
        };
        let list = || tags.iter().map(String::as_str);
        // moi's own pin moves within its major version by itself, and that is one update, not two
        if one.mois
            && let Some(tag) = version::newest(&image.tag, list(), true)
        {
            let mut next = of(tag)?;
            if refused.contains(&next.digest) {
                next.waits = Some("it did not run well here, or you undid it".to_string());
            }
            newer = Some(next);
        }
        let known = newer.as_ref().and_then(|n| n.version.clone());
        if let Some(tag) = version::newest(&image.tag, list(), false).filter(|tag| known.as_ref() != Some(tag)) {
            let mut next = of(tag)?;
            next.waits = next.waits.or_else(|| {
                Some(
                    "your compose file or the container pins a release, and moi changes that only after a yes"
                        .to_string(),
                )
            });
            found = Some(next);
        }
    }
    Ok((newer, found))
}

/// Ask the registries for all of `ones`, some at a time, and keep what they said.
pub fn look(host: &Arc<dyn Host>, docker: &Docker, config: &Config, db: &Db, ones: &[&One]) -> Kept {
    let registry = Registry::new(host);
    let before = Kept::load(db);
    let none = Vec::new();
    let mut said: Vec<(String, Result<Found, String>)> = Vec::new();
    for some in ones.chunks(8) {
        std::thread::scope(|scope| {
            let asked: Vec<_> = some
                .iter()
                .map(|one| {
                    let refused = before.apps.get(&one.key).map_or(&none, |app| &app.refused);
                    let registry = &registry;
                    (one.key.clone(), scope.spawn(move || ask(registry, docker, config, one, refused)))
                })
                .collect();
            for (key, answer) in asked {
                said.push((key, answer.join().unwrap_or_else(|_| Err("moi could not ask for it".to_string()))));
            }
        });
    }
    let now = unix_seconds(host.now());
    let mut kept = Kept::load(db);
    for (key, answer) in said {
        let Some(one) = ones.iter().find(|one| one.key == key) else { continue };
        let app = kept.apps.entry(key).or_default();
        (app.app, app.container) = (one.app.clone(), one.container.clone());
        app.looked = now;
        match answer {
            Ok((newer, release)) => (app.newer, app.release, app.problem) = (newer, release, None),
            Err(why) => app.problem = Some(why),
        }
    }
    kept.save(db);
    kept
}

/// Whether what is kept of an app is no older than an hour.
pub fn fresh(host: &dyn Host, kept: &Kept, key: &str) -> bool {
    kept.apps.get(key).is_some_and(|app| app.looked > unix_seconds(host.now()) - FRESH)
}

/// Put apps on the list, or take them off, as one change with the other command as its undo. Returns
/// how many changed.
///
/// # Errors
/// `moi.toml` could not be written.
pub fn watch(cx: &Cx<'_>, ones: &[&One], on: bool, why: &str) -> Result<usize, String> {
    // read again: an earlier step of the same run may have written it
    let there = crate::config::load(cx.host.as_ref(), &cx.loaded.paths).map_err(|e| e.to_string())?;
    let changed: Vec<&&One> = ones.iter().filter(|one| there.config.updates.watch.contains(&one.key) != on).collect();
    let Some(first) = changed.first() else { return Ok(0) };
    crate::init::edit::apply(cx.host.as_ref(), &cx.loaded.paths, |text| {
        changed.iter().fold(text.to_string(), |text, one| {
            let item = crate::secret::quote(&one.key);
            if on {
                crate::init::edit::append(&text, "updates", "watch", &item)
            } else {
                crate::init::edit::remove(&text, "updates", "watch", &item)
            }
        })
    })
    .map_err(|e| e.to_string())?;
    let words = |on: bool| if on { "kept up to date by moi, after each night's backup" } else { "not updated by moi" };
    let names: Vec<&str> = changed.iter().map(|one| one.container.as_str()).collect();
    let what = if changed.len() == 1 {
        format!("{} (the container {})", first.app, first.container)
    } else {
        format!("{} containers ({})", changed.len(), names.join(", "))
    };
    let names = names.join(" ");
    talk::changed(
        cx.host.as_ref(),
        Change::new(Place::Server, what, why).before(words(!on)).after(words(on)).undo(if on {
            format!("`moi updates unwatch {names}`")
        } else {
            format!("`moi updates watch {names}`")
        }),
    );
    Ok(changed.len())
}

/// What moi manages is watched from the first look on, without a question; each once, so that one the
/// user takes off the list stays off.
pub fn seed(cx: &Cx<'_>, ones: &mut [One]) {
    let mut kept = Kept::load(cx.db);
    let mut added = false;
    for one in ones.iter_mut().filter(|one| one.managed && one.not.is_none()) {
        if kept.seeded.contains(&one.key) {
            continue;
        }
        let why = if one.mois {
            "moi installed it, and keeps what it installed up to date"
        } else {
            "moi works with it, and keeps what it works with up to date"
        };
        if one.watched || watch(cx, &[one], true, why).is_ok() {
            one.watched = true;
            kept.seeded.push(one.key.clone());
            added = true;
        }
    }
    if added {
        kept.save(cx.db);
    }
}

/// What a run did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Report {
    /// A line for each update that was done.
    pub updated: Vec<String>,
    /// A line for each that was put back, or could not be done.
    pub failed: Vec<String>,
    /// What waits for the user, each with its command.
    pub waiting: Vec<String>,
    /// Apps whose registry said nothing.
    pub unknown: Vec<String>,
    pub looked: usize,
}

impl Report {
    /// The run in one line: the job's, and the monitor's.
    pub fn line(&self) -> String {
        let mut parts = Vec::new();
        parts.extend(self.failed.iter().cloned());
        parts.extend(self.updated.iter().cloned());
        if parts.is_empty() {
            parts.push(format!("{} looked at, nothing new to take", crate::init::count(self.looked, "app", "apps")));
        }
        if !self.waiting.is_empty() {
            parts.push(format!("{} for you to decide (`moi updates`)", self.waiting.len()));
        }
        if !self.unknown.is_empty() {
            parts.push(format!("{} not answered for ({})", self.unknown.len(), self.unknown[0]));
        }
        parts.join("; ")
    }
}

/// Update one app to `next`, and keep how it ended. A line for the report: `Ok` when it was done
/// (`None`: there was nothing to do after all).
fn take(
    cx: &Cx<'_>,
    docker: &Docker,
    one: &One,
    newer: &Newer,
    why: &str,
    large: bool,
) -> Result<Option<String>, String> {
    let here = docker.image(text(&one.c["Image"])).unwrap_or(Value::Null);
    let have = labels_of(&here, &one.c);
    let tag = |reference: &str| {
        Image::parse(reference).map(|i| i.tag).filter(|tag| Version::parse(tag).is_some_and(|v| v.pins()))
    };
    let from = called(
        tag(&one.image).or_else(|| release(&have)).as_deref(),
        words(&here["RepoDigests"]).first().map_or(text(&one.c["Image"]), |d| d),
    );
    let to = called(newer.version.as_deref(), &newer.digest);
    // another tag is written into the compose file, or nothing is done
    let file = if newer.reference == one.image {
        None
    } else {
        match Compose::of(cx.host.as_ref(), &one.c) {
            None => None,
            Some(compose) => {
                let mut failed = String::from("it has no compose file here");
                let mut found = None;
                for path in &compose.files {
                    let text = cx.host.read_to_string(Path::new(path)).unwrap_or_default();
                    match compose::with_image(&text, &compose.service, &one.image, &newer.reference) {
                        Ok(new) => found = Some((path.clone(), new)),
                        Err(why) => failed = format!("{path}: {why}"),
                    }
                }
                Some(found.ok_or(failed)?)
            }
        }
    };
    let next = Next {
        reference: newer.reference.clone(),
        digest: newer.digest.clone(),
        from: from.clone(),
        to: to.clone(),
        why: why.to_string(),
    };
    let task = crate::ui::current()
        .task(&format!("updating {}", one.app))
        .explain("its new image is loaded; then it stops for a copy of what it keeps, starts on the new image, and moi waits until it is well");
    // its card in the app shows each step
    let done = apply::update(cx, docker, &one.key, &one.container, &next, file, large);
    crate::app::apps::worked(&one.container, matches!(done, Done::Updated { .. }));
    let mut kept = Kept::load(cx.db);
    let app = kept.apps.entry(one.key.clone()).or_default();
    let now = unix_seconds(cx.host.now());
    let result = match done {
        Done::Updated { back, left_out } => {
            let undo = apply::undo(&back);
            let mut change =
                Change::new(Place::Server, format!("{} (the container {})", one.app, one.container), next.why)
                    .before(format!("{}, {from}", one.image))
                    .after(format!(
                        "{}, {to}{}",
                        newer.reference,
                        if left_out.is_empty() {
                            String::new()
                        } else {
                            format!("; not in moi's copy from before: {}", left_out.join(", "))
                        }
                    ))
                    .undo(undo);
            if let Some(file) = &back.file {
                change = change.copy(file.copy.clone());
            }
            talk::changed(cx.host.as_ref(), change);
            // what was kept for the update before this one has served
            if let Some(last) = app.last.take() {
                if !last.image.is_empty() && last.image != back.image {
                    // its name went to the one from before this update; where that leaves it without
                    // any, nothing else would take it away
                    let _ = docker.remove_image(&last.image);
                }
                if !last.kept.is_empty() {
                    let _ = crate::init::remove_tree(cx.host.as_ref(), Path::new(&last.kept));
                }
            }
            app.last = Some(Last {
                at: now,
                from,
                to: to.clone(),
                why: None,
                image: back.image.clone(),
                kept: back.kept.clone(),
            });
            app.newer = None;
            Ok(Some(format!("{} updated to {to}", one.app)))
        }
        Done::Same => {
            app.newer = None;
            // asked again each night otherwise: its digest names the same image here
            app.refused.push(newer.digest.clone());
            Ok(None)
        }
        Done::Not(why) => Err(format!("{} was not updated: {why}", one.app)),
        Done::Back(why) => {
            app.last = Some(Last {
                at: now,
                from: from.clone(),
                to: to.clone(),
                why: Some(why.clone()),
                ..app.last.clone().unwrap_or_default()
            });
            if !app.refused.contains(&newer.digest) {
                app.refused.push(newer.digest.clone());
            }
            app.newer =
                Some(Newer { waits: Some("it did not run well here, or you undid it".to_string()), ..newer.clone() });
            Err(format!("{} was not well on {to} and is back on {from}, with its data as it was: {why}", one.app))
        }
        Done::Stuck(why) => {
            app.refused.push(newer.digest.clone());
            app.last = Some(Last {
                at: now,
                from,
                to: to.clone(),
                why: Some(why.clone()),
                ..app.last.clone().unwrap_or_default()
            });
            Err(format!("{} was not well on {to}, and needs you: {why}", one.app))
        }
    };
    kept.save(cx.db);
    match &result {
        Ok(_) => task.end(true, ""),
        Err(why) => task.end(false, why),
    }
    result
}

/// Look at what is watched and take what is new: the night's job, and `moi updates now`. `only`: one
/// app, named by the user, whose refused image is tried again.
///
/// # Errors
/// Docker does not answer, or another update runs.
pub fn run(cx: &Cx<'_>, docker: &Docker, only: Option<&str>) -> Result<Report, String> {
    let host = cx.host;
    let Some(_lock) = host.lock(Path::new(LOCK)).map_err(|e| format!("cannot take {LOCK}: {e}"))? else {
        return Err("another update is running now, and only one runs at a time: nothing was changed".to_string());
    };
    let mut ones = list(host, docker, &cx.loaded.config)?;
    seed(cx, &mut ones);
    let wanted: Vec<&One> = ones
        .iter()
        .filter(|one| one.not.is_none() && only.map_or(one.watched && running(&one.c), |key| one.key == key))
        .collect();
    if let Some(key) = only {
        // the user's word for this one: what was refused before is asked about anew
        let mut kept = Kept::load(cx.db);
        if let Some(app) = kept.apps.get_mut(key) {
            app.refused.clear();
        }
        kept.save(cx.db);
    }
    let kept = look(host, docker, &cx.loaded.config, cx.db, &wanted);
    let mut report = Report { looked: wanted.len(), ..Report::default() };
    for one in wanted {
        let Some(app) = kept.apps.get(&one.key) else { continue };
        if let Some(why) = &app.problem {
            report.unknown.push(format!("{}: {why}", one.app));
            continue;
        }
        if let Some(newer) = &app.newer {
            match &newer.waits {
                None => {
                    let why = if only.is_some() {
                        "you asked for it (`moi updates now`)".to_string()
                    } else {
                        format!("a newer image of {} is out, and moi keeps it up to date (`moi updates`)", one.image)
                    };
                    match take(cx, docker, one, newer, &why, false) {
                        Ok(Some(line)) => report.updated.push(line),
                        Ok(None) => {}
                        Err(line) => report.failed.push(line),
                    }
                }
                Some(why) => report.waiting.push(waiting_line(one, newer, why)),
            }
        }
        if let Some(release) = &app.release {
            report.waiting.push(waiting_line(one, release, release.waits.as_deref().unwrap_or_default()));
        }
    }
    Ok(report)
}

fn waiting_line(one: &One, newer: &Newer, why: &str) -> String {
    format!("{} is out: {why} (`moi updates bump {}`)", of_app(&one.app, newer), one.container)
}

/// Something newer of an app, for people: `notes 0.19.0`, or `a newer image of notes` where it says
/// no version (the digest says nothing to anybody).
fn of_app(app: &str, newer: &Newer) -> String {
    match &newer.version {
        Some(version) => format!("{app} {version}"),
        None => format!("a newer image of {app}"),
    }
}

/// What waits for the user, for the screen: a watched app with something newer that moi does not take
/// by itself, but what was put back or undone. Each with its command.
pub fn waiting(config: &Config, db: &Db) -> Vec<(String, String)> {
    let kept = Kept::load(db);
    let mut out = Vec::new();
    for (key, app) in kept.apps.iter().filter(|(key, _)| config.updates.watch.contains(key)) {
        let newer = [&app.release, &app.newer]
            .into_iter()
            .flatten()
            .find(|newer| newer.waits.is_some() && !app.refused.contains(&newer.digest));
        if let Some(newer) = newer {
            let name = if app.app.is_empty() { key } else { &app.app };
            out.push((
                format!("{} is out: look at it and take it with", of_app(name, newer)),
                format!("moi updates bump {}", app.container),
            ));
        }
    }
    out
}

/// What happened lately, for the screen.
pub fn lately(db: &Db, since: i64) -> Vec<(i64, String)> {
    Kept::load(db)
        .apps
        .into_values()
        .filter_map(|app| app.last.map(|last| (app.app, last)))
        .filter(|(_, last)| last.at > since)
        .map(|(app, last)| {
            let what = match last.why {
                None => format!("{app} updated to {}", last.to),
                Some(_) => format!("{app} was not well on {}: back on {}", last.to, last.from),
            };
            (last.at, what)
        })
        .collect()
}

/// `moi updates bump`: the newest release of an app, or the tag the user names, after a yes. Returns
/// what was done, in lines.
///
/// # Errors
/// What stands in the way, in words for the user.
pub fn bump(cx: &Cx<'_>, docker: &Docker, one: &One, to: Option<&str>, yes: bool) -> Result<String, String> {
    let host = cx.host;
    if let Some(why) = &one.not {
        return Err(format!("moi does not update {}: {why}", one.app));
    }
    let Some(_lock) = host.lock(Path::new(LOCK)).map_err(|e| format!("cannot take {LOCK}: {e}"))? else {
        return Err("another update is running now, and only one runs at a time: nothing was changed".to_string());
    };
    let kept = look(host, docker, &cx.loaded.config, cx.db, &[one]);
    let app = kept.apps.get(&one.key).cloned().unwrap_or_default();
    if let Some(why) = app.problem {
        return Err(format!("nothing is known of a newer {}: {why}", one.app));
    }
    let newer = match to {
        Some(tag) => {
            let image = Image::parse(&one.image).ok_or("its image names no tag of a registry")?;
            let next = Image { tag: tag.to_string(), ..image };
            let digest = Registry::new(host).digest(&next)?;
            let name = one
                .image
                .rsplit_once(':')
                .filter(|(_, tag)| !tag.contains('/'))
                .map_or(one.image.as_str(), |(name, _)| name);
            Newer { reference: format!("{name}:{tag}"), digest, version: Some(tag.to_string()), waits: None }
        }
        None => match app.release.or(app.newer) {
            Some(newer) => newer,
            None => {
                return Ok(format!(
                    "{} is as new as its registry has it ({}): nothing was changed.",
                    one.app, one.image
                ));
            }
        },
    };
    let database = crate::backup::database_engine(&one.image, &one.c["Config"]["Env"]).is_some();
    if database {
        let image = Image::parse(&newer.reference).ok_or("its image names no tag of a registry")?;
        let here = docker.image(text(&one.c["Image"])).unwrap_or(Value::Null);
        let machine = here["Architecture"].as_str().unwrap_or("amd64");
        let gets = engine_major(&Registry::new(host).describe(&image, machine)?.env);
        let had = engine_major(&words(&one.c["Config"]["Env"]));
        if gets != had {
            return Err(format!(
                "{} is a database, and {} does not read the data {} wrote: moi does not move it. Its data goes over with a dump: the nightly backup holds one of it (`databases/`)",
                one.app,
                gets.as_deref().unwrap_or("the new release"),
                had.as_deref().unwrap_or("the one that runs")
            ));
        }
    }
    let version = newer.version.clone().unwrap_or_else(|| "the newer image".to_string());
    let compose = Compose::of(host.as_ref(), &one.c).filter(|_| newer.reference != one.image);
    let question = Question::yes_no(
        of_app(&one.app, &newer),
        "Update it now?",
        format!("{} stays on {}.", one.app, one.image),
    )
    .now(format!(
        "{} runs {}.{}",
        one.app,
        one.image,
        newer.waits.as_ref().map_or_else(String::new, |why| format!(" moi did not take {version} by itself: {why}."))
    ))
    .yes(format!(
        "moi loads {}{}, stops {} for a copy of its settings and data, starts it on the new image and waits until it is well. If it is not, moi puts back what there is now. Read its release notes first.",
        newer.reference,
        compose.map_or_else(String::new, |c| format!(", writes it into {}", c.files.join(", "))),
        one.app
    ))
    .undo(crate::undo::LISTED);
    if !yes && talk::ask_yes_no(host.as_ref(), &question, false) != Some(true) {
        return Ok(format!("Nothing was changed: {} stays on {}.", one.app, one.image));
    }
    match take(cx, docker, one, &newer, "you said yes to it in `moi updates bump`", true)? {
        Some(line) => Ok(format!("{line}.")),
        None => Ok(format!("{} runs that very image already.", one.app)),
    }
}

/// Ask the registries of what was not asked within the hour, and keep what they say: what `moi updates`
/// lists, `moi apps` then says too.
pub fn refresh(host: &Arc<dyn Host>, config: &Config, db: &Db) {
    let docker = Docker::new(Arc::clone(host));
    let Ok(ones) = list(host, &docker, config) else { return };
    let kept = Kept::load(db);
    let stale: Vec<&One> =
        ones.iter().filter(|one| one.not.is_none() && !fresh(host.as_ref(), &kept, &one.key)).collect();
    if !stale.is_empty() {
        let _ = look(host, &docker, config, db, &stale);
    }
}

/// Why the newer version of an app is not on this server, or when it comes; `None` where there is none.
pub fn reason(one: &One, app: &App) -> Option<String> {
    if let Some(why) = &one.not {
        return Some(format!("moi does not update it: {why}"));
    }
    if let Some(why) = &app.problem {
        return Some(format!("moi could not ask its registry: {why}"));
    }
    if app.looked == 0 {
        return Some("its registry was not asked yet: `moi updates` asks it".to_string());
    }
    let newer = app.newer.as_ref().or(app.release.as_ref())?;
    let bump = format!("`moi updates bump {}`", one.container);
    Some(if app.refused.contains(&newer.digest) {
        let why = app.last.as_ref().and_then(|last| last.why.as_deref());
        let why =
            why.map_or_else(|| "it was put back here before".to_string(), |why| format!("it was put back: {why}"));
        format!("{why}, so moi does not take it by itself again; {bump} does")
    } else if let Some(why) = &newer.waits {
        format!("it waits for you: {why}; {bump} takes it")
    } else if one.watched {
        "it comes tonight".to_string()
    } else {
        format!(
            "moi does not keep it up to date: {bump} takes it once, `moi updates watch {}` every time",
            one.container
        )
    })
}

/// What `moi updates --json` prints.
pub fn json(ones: &[One], kept: &Kept) -> Value {
    let list: Vec<Value> = ones
        .iter()
        .map(|one| {
            let mut row = serde_json::to_value(one).unwrap_or(Value::Null);
            let app = kept.apps.get(&one.key).cloned().unwrap_or_default();
            row["reason"] = serde_json::to_value(reason(one, &app)).unwrap_or(Value::Null);
            row["looked"] = serde_json::json!(app.looked);
            row["newer"] = serde_json::to_value(app.newer).unwrap_or(Value::Null);
            row["release"] = serde_json::to_value(app.release).unwrap_or(Value::Null);
            row["problem"] = serde_json::to_value(app.problem).unwrap_or(Value::Null);
            row["last"] = app.last.map_or(
                Value::Null,
                |last| serde_json::json!({ "at": last.at, "from": last.from, "to": last.to, "put_back": last.why }),
            );
            row
        })
        .collect();
    serde_json::json!({ "ok": true, "containers": list })
}

/// What `moi updates` prints: a line for each container, what waits for the user, and what moi leaves
/// alone.
pub fn render(host: &Arc<dyn Host>, config: &Config, ones: &[One], kept: &Kept) -> String {
    use std::fmt::Write as _;
    let zone = crate::devbox::zone(host.as_ref());
    let now = unix_seconds(host.now());
    let mut rows = Vec::new();
    let mut waits = Vec::new();
    for one in ones.iter().filter(|one| one.not.is_none()) {
        let app = kept.apps.get(&one.key).cloned().unwrap_or_default();
        let version = |newer: &Newer| newer.version.clone().unwrap_or_else(|| "a newer image".to_string());
        let mut state = match (&app.problem, &app.newer) {
            (Some(why), _) => format!("not known: {why}"),
            (None, Some(newer)) if newer.waits.is_some() => format!("{} is out", version(newer)),
            (None, Some(newer)) if one.watched => format!("{} comes tonight", version(newer)),
            (None, Some(newer)) => format!("{} is out", version(newer)),
            (None, None) if app.release.is_some() => String::new(),
            (None, None) => "up to date".to_string(),
        };
        for newer in [&app.newer, &app.release].into_iter().flatten() {
            if let Some(why) = &newer.waits {
                waits.push(waiting_line(one, newer, why));
            }
        }
        if let (true, Some(release)) = (app.problem.is_none(), &app.release) {
            let _ = write!(state, "{}{} is out", if state.is_empty() { "" } else { "; " }, version(release));
        }
        if let Some(last) = &app.last {
            let what = if last.why.is_none() { "updated" } else { "put back" };
            let _ = write!(state, "; {what} {}", zone.near(last.at, now));
        }
        let watched = if one.watched { "yes" } else { "no" };
        rows.push([one.container.clone(), one.image.clone(), watched.to_string(), state]);
    }
    let mut out = crate::monitors::table(["Container", "Image", "Kept up to date", "Now"], &rows);
    if !waits.is_empty() {
        out.push_str("\nFor you to decide:\n");
        for line in waits {
            let _ = writeln!(out, "  {line}");
        }
    }
    let left: Vec<&One> = ones.iter().filter(|one| one.not.is_some()).collect();
    if !left.is_empty() {
        out.push_str("\nNot moi's to update:\n");
        let mut by: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
        for one in left {
            by.entry(one.not.as_deref().unwrap_or_default()).or_default().push(&one.container);
        }
        for (why, names) in by {
            let _ = writeln!(out, "  {}: {why}", names.join(", "));
        }
    }
    let when = match config.updates.time.as_str() {
        "" if config.backup.enabled => "each night, right after the backup".to_string(),
        "" => "each night at 03:30".to_string(),
        time => format!("at {time} (`[updates] time`)"),
    };
    let _ = writeln!(
        out,
        "\nmoi updates what it keeps up to date {when}. `moi updates watch` and `moi updates unwatch` with a container's name change the list; `moi updates now` does it now."
    );
    if let Some(line) = watchtower::line(ones, kept) {
        let _ = writeln!(out, "{line}");
    }
    out
}
