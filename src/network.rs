//! The shared Docker network: the one bridge network the proxy and the containers with a web page are
//! on, so that the proxy reaches each of them by name (ARCHITECTURE.md § The shared network).
//!
//! `moi init` finds it, or makes one called `moi`; the daemon puts the proxy and the containers the
//! owner named back on it after they are recreated. Nothing is ever taken off a network here.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::Config;
use crate::docker::Docker;
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{Change, Place};

/// The name of the network moi makes where there is none to use.
pub const OWN: &str = "moi";
/// The label on what moi made in Docker; its value says what it is.
pub const MARK: &str = "moi.made";
/// How often the daemon looks without having been told that a container started.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(3600);
const STANDING: &str = "network.standing";
/// The name of the network moi made, kept so that it is known as moi's when it is gone.
const MADE: &str = "network.made";

/// A container, as far as the network is concerned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Member {
    pub name: String,
    /// What it is, for the owner: the app's name, the store's, else its image.
    pub what: String,
    /// The port of its web page, if it has one.
    pub page: Option<u16>,
    pub proxy: bool,
    pub running: bool,
    /// It publishes a port on the machine.
    pub published: bool,
    /// The networks it is on.
    pub networks: Vec<String>,
    /// Why Docker cannot put it on another network, if it cannot.
    pub fixed: Option<String>,
    /// Its compose project, its service in it and the project's files.
    pub compose: Option<(String, String, String)>,
    /// Something moi installed.
    pub mois: bool,
}

/// A network that could be the shared one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Candidate {
    pub name: String,
    /// The proxy is on it.
    pub proxy: bool,
    /// The containers with a web page on it.
    pub pages: Vec<String>,
    /// Everything else on it.
    pub others: Vec<String>,
}

/// What the machine shows.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Survey {
    pub proxies: Vec<String>,
    /// Best first.
    pub candidates: Vec<Candidate>,
    /// Networks the proxy is on that cannot be the shared one, and why.
    pub unfit: Vec<(String, String)>,
    pub members: Vec<Member>,
    /// Every network by name: its driver, and whether moi made it.
    pub networks: BTreeMap<String, (String, bool)>,
}

/// What to ask.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proposal {
    /// One network is the obvious one.
    Use(Candidate),
    /// Several could be.
    Choose(Vec<Candidate>),
    /// None can be: make one.
    Create,
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn name_of(container: &Value) -> String {
    text(&container["Name"]).trim_start_matches('/').to_string()
}

/// A store of data and nothing to look at (a database, a pooler, a cache: the stores of the table of
/// apps): never put on the shared network.
fn store(container: &Value) -> bool {
    crate::apps::store(text(&container["Config"]["Image"]), &container["Config"]["Env"]).is_some()
}

/// The port of a container's web page: the app's own where moi knows the app, else the lowest TCP
/// port it exposes, as `moi init`'s probes take it. A store of data has none, whatever its ports answer.
pub fn page(container: &Value) -> Option<u16> {
    if store(container) {
        return None;
    }
    if let Some(app) = crate::apps::lookup(text(&container["Config"]["Image"])) {
        return Some(app.port_in(&container["Config"]["Env"]));
    }
    container["Config"]["ExposedPorts"]
        .as_object()?
        .keys()
        .filter(|p| p.ends_with("/tcp"))
        .filter_map(|p| p.split('/').next()?.parse().ok())
        .min()
}

fn member(container: &Value, proxies: &[String]) -> Member {
    let name = name_of(container);
    let labels = &container["Config"]["Labels"];
    let mode = text(&container["HostConfig"]["NetworkMode"]);
    let task = labels["com.docker.swarm.task.id"].as_str().is_some_and(|id| !id.is_empty());
    let fixed = if task {
        Some("a swarm service's task: its networks are the service's".to_string())
    } else if mode == "host" {
        Some("on the host's own network".to_string())
    } else if mode == "none" {
        Some("started without a network".to_string())
    } else if mode.starts_with("container:") {
        Some("in another container's network".to_string())
    } else {
        None
    };
    let published = container["HostConfig"]["PortBindings"]
        .as_object()
        .is_some_and(|ports| ports.values().any(|b| b.as_array().is_some_and(|b| !b.is_empty())));
    let compose = labels["com.docker.compose.project"].as_str().map(|project| {
        (
            project.to_string(),
            text(&labels["com.docker.compose.service"]).to_string(),
            text(&labels["com.docker.compose.project.config_files"]).to_string(),
        )
    });
    let proxy = proxies.contains(&name);
    Member {
        page: if proxy { None } else { page(container) },
        proxy,
        running: container["State"]["Running"] == true,
        published,
        networks: container["NetworkSettings"]["Networks"]
            .as_object()
            .map(|n| n.keys().cloned().collect())
            .unwrap_or_default(),
        fixed,
        compose,
        mois: labels[MARK].is_string(),
        what: crate::apps::described(text(&container["Config"]["Image"]), &container["Config"]["Env"]),
        name,
    }
}

/// Docker's own networks: none of them can be the shared one (on `bridge` containers do not find each
/// other by name).
fn predefined(name: &str) -> bool {
    ["bridge", "host", "none", "ingress", "docker_gwbridge"].contains(&name)
}

/// Look at the containers and networks there are.
pub fn survey(host: &Arc<dyn Host>, docker: &Docker) -> Survey {
    let proxies: Vec<String> = crate::proxy::find(host, docker).into_iter().map(|p| p.container).collect();
    let containers = docker.containers_inspect().unwrap_or_default();
    // what another tool deploys is its own: moi puts none of it on a network (L of QA pass 3)
    let deployers = crate::deployers::Deployers::on(host.as_ref(), &containers);
    let members: Vec<Member> =
        containers.iter().filter(|c| deployers.by(c).is_none()).map(|c| member(c, &proxies)).collect();
    let mut survey = Survey { proxies, members, ..Survey::default() };
    for network in docker.networks().unwrap_or_default() {
        let name = text(&network["Name"]).to_string();
        let driver = text(&network["Driver"]).to_string();
        survey.networks.insert(name.clone(), (driver.clone(), network["Labels"][MARK].is_string()));
        if predefined(&name) {
            continue;
        }
        let on: Vec<&Member> = survey.members.iter().filter(|m| m.networks.contains(&name)).collect();
        let proxy = on.iter().any(|m| m.proxy);
        if driver != "bridge" || network["Scope"].as_str().is_some_and(|s| s != "local") {
            if proxy {
                let why = if driver == "overlay" {
                    "an overlay network: the server itself cannot reach it".to_string()
                } else {
                    format!("a {driver} network, not a bridge")
                };
                survey.unfit.push((name, why));
            }
            continue;
        }
        if network["Internal"] == true {
            if proxy {
                survey.unfit.push((name, "an internal network: nothing on it reaches outside".to_string()));
            }
            continue;
        }
        let pages: Vec<String> = on.iter().filter(|m| m.page.is_some()).map(|m| m.name.clone()).collect();
        let others: Vec<String> = on.iter().filter(|m| m.page.is_none() && !m.proxy).map(|m| m.name.clone()).collect();
        // with a proxy: the networks it is on; without one: a network that more than one project shares
        let projects: BTreeSet<String> =
            on.iter().map(|m| m.compose.as_ref().map_or_else(|| m.name.clone(), |c| c.0.clone())).collect();
        let fits = if survey.proxies.is_empty() { projects.len() > 1 && !pages.is_empty() } else { proxy };
        if fits {
            survey.candidates.push(Candidate { name, proxy, pages, others });
        }
    }
    survey.candidates.sort_by(|a, b| b.pages.len().cmp(&a.pages.len()).then_with(|| a.name.cmp(&b.name)));
    survey.unfit.sort();
    survey
}

impl Survey {
    /// What to ask the owner.
    pub fn proposal(&self) -> Proposal {
        match self.candidates.as_slice() {
            [] => Proposal::Create,
            [one] => Proposal::Use(one.clone()),
            several => Proposal::Choose(several.to_vec()),
        }
    }

    /// The containers with a web page that are not on `network` and could be: running, movable, and
    /// either publishing a port or already on a network that others share. One that publishes nothing
    /// and is on its own project's network only was kept apart on purpose, and stays so.
    pub fn off(&self, network: &str) -> Vec<&Member> {
        self.members
            .iter()
            .filter(|m| m.page.is_some() && m.running && m.fixed.is_none() && !m.networks.iter().any(|n| n == network))
            .filter(|m| m.published || !self.apart(m))
            .collect()
    }

    /// The containers with a web page that are left alone: they publish nothing and every network they
    /// are on is their own project's.
    pub fn kept_apart(&self, network: &str) -> Vec<&Member> {
        self.members
            .iter()
            .filter(|m| m.page.is_some() && m.running && m.fixed.is_none() && !m.networks.iter().any(|n| n == network))
            .filter(|m| !m.published && self.apart(m))
            .collect()
    }

    /// Whether every network a container is on is used by its own project only.
    fn apart(&self, member: &Member) -> bool {
        let project = |m: &Member| m.compose.as_ref().map_or_else(|| m.name.clone(), |c| c.0.clone());
        member.networks.iter().all(|network| {
            !predefined(network)
                && self.members.iter().filter(|m| m.networks.contains(network)).all(|m| project(m) == project(member))
        })
    }
}

/// The lines that put a container on the network for good, in its own compose file.
pub fn compose_lines(member: &Member, network: &str) -> String {
    match &member.compose {
        Some((_, service, files)) => {
            let file = files.split(',').next().filter(|f| !f.is_empty()).unwrap_or("its compose file");
            format!(
                "{}: in {file}\n    services:\n      {service}:\n        networks: [default, {network}]\n    networks:\n      {network}:\n        external: true\n",
                member.name
            )
        }
        None => {
            format!(
                "{}: started without compose: add `--network {network}` to the `docker run` that starts it\n",
                member.name
            )
        }
    }
}

/// Make the network called `name`, marked as moi's, and record it (because `why`).
pub fn create(docker: &Docker, db: &Db, name: &str, why: &str) -> Result<(), String> {
    docker
        .network_create(&json!({ "Name": name, "Driver": "bridge", "Labels": { MARK: "shared-network" } }))
        .map_err(|e| format!("cannot create the network {name}: {e}"))?;
    db.set_setting(MADE, name);
    crate::talk::changed(
        docker.host().as_ref(),
        Change::new(Place::Server, format!("Docker network {name}"), why)
            .before(format!("none: Docker had no network {name}"))
            .after("a bridge network, marked as moi's, that the proxy and the apps share")
            .undo(crate::undo::command(crate::undo::Action::NetworkGone { name: name.to_string() })),
    );
    Ok(())
}

/// Put `container` on `network` and record it: it then reaches, and is reached by, the proxy and the
/// other apps on the network by name; the networks it was on stay.
pub fn connect(docker: &Docker, network: &str, container: &str, why: &str) -> Result<(), String> {
    docker.network_connect(network, container).map_err(|e| e.to_string())?;
    crate::talk::changed(
        docker.host().as_ref(),
        Change::new(Place::Server, format!("container {container}"), why)
            .before(format!("not on {network}"))
            .after(format!("on {network} as well"))
            .undo(crate::undo::command(crate::undo::Action::Joined {
                network: network.to_string(),
                container: container.to_string(),
                joined: false,
            })),
    );
    Ok(())
}

/// The last look of the daemon, for the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standing {
    pub at: i64,
    pub network: String,
    /// Containers with a web page that are not on it and could be.
    pub off: Vec<String>,
    /// What could not be put right.
    pub problems: Vec<String>,
}

/// What a look did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Kept {
    /// Put back on the network.
    pub connected: Vec<String>,
    pub standing: Standing,
}

/// The last look, where there was one.
pub fn standing(db: &Db) -> Option<Standing> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}

/// Keep the shared network as it is meant to be: it exists (where moi made it), and the proxy, what
/// moi installed and the containers the owner named are on it. With `act` false nothing is changed.
pub fn keep(host: &Arc<dyn Host>, docker: &Docker, config: &Config, db: &Db, act: bool) -> Option<Kept> {
    let network = config.network.shared.as_deref()?;
    let mut kept = Kept {
        standing: Standing {
            at: crate::host::unix_seconds(host.now()),
            network: network.to_string(),
            ..Standing::default()
        },
        ..Kept::default()
    };
    let survey = survey(host, docker);
    if !survey.networks.contains_key(network) {
        // gone: moi makes its own again; another's is for whoever made it
        if db.setting(MADE).as_deref() != Some(network) {
            kept.standing.problems.push(format!(
                "the shared network {network} is gone, and moi did not make it, so it does not make it again: the proxy no longer reaches the apps on it by name. `moi init network` chooses or makes another"
            ));
        } else if act
            && let Err(why) = create(docker, db, network, "moi made it for the shared network, and it was gone")
        {
            kept.standing.problems.push(why);
        }
    }
    if kept.standing.problems.is_empty() {
        let wanted = |m: &&Member| m.proxy || m.mois || config.network.connect.contains(&m.name);
        for member in survey.members.iter().filter(wanted) {
            if !member.running || member.fixed.is_some() || member.networks.iter().any(|n| n == network) {
                continue;
            }
            if !act {
                continue;
            }
            let why = if member.proxy {
                format!("the reverse proxy reaches the apps through {network}, and it had been made again without it")
            } else if member.mois {
                format!("moi installed it on {network}, and it had been made again without it")
            } else {
                format!(
                    "you said yes to connecting it in `moi init` (network.connect), and it had been made again without {network}"
                )
            };
            match connect(docker, network, &member.name, &why) {
                Ok(()) => kept.connected.push(member.name.clone()),
                Err(e) => kept.standing.problems.push(format!(
                    "{} could not be put back on {network} ({e}): the proxy does not reach it until it is; `moi init network` tries again",
                    member.name
                )),
            }
        }
        kept.standing.off = survey
            .off(network)
            .into_iter()
            .filter(|m| !m.proxy && !m.mois && !config.network.connect.contains(&m.name))
            .map(|m| m.name.clone())
            .collect();
    }
    if act {
        db.set_setting(STANDING, &serde_json::to_string(&kept.standing).unwrap_or_default());
    }
    Some(kept)
}
