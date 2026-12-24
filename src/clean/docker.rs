//! What is left over in Docker: images and networks nothing uses, the build cache, finished task
//! containers, stopped containers and unused volumes (ARCHITECTURE.md § Cleanup (Whose it is)).
//!
//! A workload owns its containers, images, volumes and networks: every running container, every
//! compose project and every swarm service at any number of replicas. An image of a repository that a
//! workload uses is that workload's too, whatever its tag: that is how earlier builds kept for going
//! back (a deploying tool's rollbacks) stay.

use std::collections::BTreeSet;

use serde_json::Value;

use super::{Action, Class, Item, Survey};
use crate::config::Config;
use crate::docker::Docker;
use crate::host;
use crate::state::db::Db;

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn strings(value: &Value) -> Vec<String> {
    value.as_array().into_iter().flatten().filter_map(|v| v.as_str()).map(str::to_string).collect()
}

/// An image reference without tag and digest: `registry/name`.
fn repository(reference: &str) -> String {
    let name = reference.split('@').next().unwrap_or_default();
    let slash = name.rfind('/').map_or(0, |at| at + 1);
    match name[slash..].find(':') {
        Some(colon) => name[..slash + colon].to_string(),
        None => name.to_string(),
    }
}

/// What the workloads hold.
#[derive(Debug, Default)]
struct Held {
    /// Image ids containers were made from.
    images: BTreeSet<String>,
    /// Image references containers and services name, and their repositories.
    references: BTreeSet<String>,
    repositories: BTreeSet<String>,
    /// Compose projects and swarm services that exist.
    projects: BTreeSet<String>,
    services: BTreeSet<String>,
    networks: BTreeSet<String>,
    volumes: BTreeSet<String>,
}

fn held(containers: &[Value], services: &[Value]) -> Held {
    let mut held = Held::default();
    let name = |held: &mut Held, reference: &str| {
        if !reference.is_empty() && !reference.starts_with("sha256:") {
            held.references.insert(reference.to_string());
            held.references.insert(reference.split('@').next().unwrap_or_default().to_string());
            held.repositories.insert(repository(reference));
        }
        // `name:tag@sha256:…` names the image by its digest as well
        if let Some((_, digest)) = reference.split_once('@') {
            held.references.insert(digest.to_string());
        }
    };
    for container in containers {
        held.images.insert(text(&container["Image"]).to_string());
        name(&mut held, text(&container["Config"]["Image"]));
        // the image it ran before moi updated it, kept for the way back while the container is there
        held.references.insert(crate::updates::before(&crate::deployers::name_of(container)));
        let labels = &container["Config"]["Labels"];
        if let Some(project) = labels["com.docker.compose.project"].as_str() {
            held.projects.insert(project.to_string());
        }
        if let Some(networks) = container["NetworkSettings"]["Networks"].as_object() {
            for (network, settings) in networks {
                held.networks.insert(network.clone());
                held.networks.insert(text(&settings["NetworkID"]).to_string());
            }
        }
        for mount in container["Mounts"].as_array().into_iter().flatten() {
            if mount["Type"] == "volume" {
                held.volumes.insert(text(&mount["Name"]).to_string());
            }
        }
    }
    for service in services {
        let spec = &service["Spec"];
        held.services.insert(text(&spec["Name"]).to_string());
        name(&mut held, text(&spec["TaskTemplate"]["ContainerSpec"]["Image"]));
        // a service names its repository after itself where it is built on the machine
        held.repositories.insert(text(&spec["Name"]).to_string());
        for network in spec["TaskTemplate"]["Networks"].as_array().into_iter().flatten() {
            held.networks.insert(text(&network["Target"]).to_string());
        }
        for network in spec["Networks"].as_array().into_iter().flatten() {
            held.networks.insert(text(&network["Target"]).to_string());
        }
        for mount in spec["TaskTemplate"]["ContainerSpec"]["Mounts"].as_array().into_iter().flatten() {
            held.volumes.insert(text(&mount["Source"]).to_string());
        }
    }
    held
}

/// An image nothing uses, or whose it is.
fn image_free(image: &Value, held: &Held) -> Result<(), &'static str> {
    let id = text(&image["Id"]);
    let tags: Vec<String> = strings(&image["RepoTags"]).into_iter().filter(|t| t != "<none>:<none>").collect();
    let digests: Vec<String> =
        strings(&image["RepoDigests"]).into_iter().filter(|d| !d.starts_with("<none>")).collect();
    if held.images.contains(id) {
        return Err("a workload's: a container was made from it");
    }
    if tags.iter().chain(&digests).any(|r| held.references.contains(r))
        || digests.iter().filter_map(|d| d.split_once('@')).any(|(_, digest)| held.references.contains(digest))
        || held.references.contains(id)
    {
        return Err("a workload's: a container or a swarm service names it, at any number of replicas");
    }
    if tags.iter().chain(&digests).any(|r| held.repositories.contains(&repository(r))) {
        return Err("a workload's: another build of an image that is in use, kept for going back");
    }
    let labels = &image["Labels"];
    if labels["com.docker.compose.project"].as_str().is_some_and(|p| held.projects.contains(p)) {
        return Err("a workload's: built for a compose project that exists");
    }
    if image["Containers"].as_i64().is_some_and(|n| n > 0) {
        return Err("a workload's: a container was made from it");
    }
    Ok(())
}

fn short(id: &str) -> &str {
    let id = id.strip_prefix("sha256:").unwrap_or(id);
    id.get(..12).unwrap_or(id)
}

/// What an image frees: what it does not share with another.
fn image_size(image: &Value) -> u64 {
    let size = image["Size"].as_u64().unwrap_or(0);
    match image["SharedSize"].as_u64() {
        Some(shared) => size.saturating_sub(shared),
        None => size,
    }
}

fn unix(rfc3339: &str) -> Option<i64> {
    host::parse_rfc3339(rfc3339).map(host::unix_seconds).filter(|at| *at > 0)
}

pub(super) fn survey(engine: &Docker, config: &Config, db: Option<&Db>, containers: &[Value], survey: &mut Survey) {
    let services = engine.services().unwrap_or_default();
    let held = held(containers, &services);
    let never = |survey: &mut Survey, what: String, why: &str| survey.never.push((what, why.to_string()));
    let replaced = db.map(super::replaced::all).unwrap_or_default();
    let df = engine.df().unwrap_or(Value::Null);

    // ---- containers
    let deployers = crate::deployers::Deployers::on(engine.host().as_ref(), containers);
    for container in containers {
        let name = text(&container["Name"]).trim_start_matches('/').to_string();
        let labels = &container["Config"]["Labels"];
        let id = text(&container["Id"]).to_string();
        let running = container["State"]["Running"] == true || container["State"]["Restarting"] == true;
        let size = df["Containers"]
            .as_array()
            .into_iter()
            .flatten()
            .find(|c| c["Id"] == id.as_str())
            .and_then(|c| c["SizeRw"].as_u64());
        let finished = unix(text(&container["State"]["FinishedAt"]));
        // what another tool deploys is its own, finished tasks included; what it holds
        // is still in use, so its images stay
        if let Some(by) = deployers.by(container) {
            never(survey, format!("the container {name}"), &by.reason());
            continue;
        }
        // the user's own Swarm (no deployer runs there): a task is its service's
        if crate::docker::is_task(container) {
            if running {
                never(survey, format!("the container {name}"), "a workload's: a swarm service's running task");
            } else {
                let mut item = Item::new(
                    format!("task:{id}"),
                    Class::Marked,
                    "finished task containers",
                    name,
                    Action::Container(id),
                );
                item.size = size;
                item.starts = format!("a finished task of the service {}", crate::docker::service_of(container));
                item.last_ran = finished;
                survey.items.push(item);
            }
        } else if replaced.contains_key(&name) && !running {
            let mut item = Item::new(
                format!("replaced:{name}"),
                Class::Marked,
                "containers moi replaces",
                name,
                Action::Container(id),
            );
            item.size = size;
            item.last_ran = finished;
            item.note = "moi does its job now".to_string();
            survey.items.push(item);
        } else if running {
            never(survey, format!("the container {name}"), "a workload's: it runs");
        } else if let Some(project) = labels["com.docker.compose.project"].as_str() {
            never(survey, format!("the container {name}"), &format!("a workload's: of the compose project {project}"));
        } else {
            let volumes: Vec<String> = container["Mounts"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|m| m["Type"] == "volume")
                .map(|m| text(&m["Name"]).to_string())
                .collect();
            let mut item =
                Item::new(format!("stopped:{name}"), Class::Data, "stopped containers", name, Action::Container(id));
            item.size = size;
            item.starts = match text(&container["HostConfig"]["RestartPolicy"]["Name"]) {
                "" | "no" => "nothing starts it".to_string(),
                policy => format!("Docker would start it again ({policy}), and it is stopped"),
            };
            item.last_ran = finished;
            item.note = if volumes.is_empty() {
                format!("image {}", text(&container["Config"]["Image"]))
            } else {
                format!(
                    "image {}; its volumes stay unless they have no name: {}",
                    text(&container["Config"]["Image"]),
                    volumes.iter().map(|v| short(v).to_string()).collect::<Vec<_>>().join(", ")
                )
            };
            survey.items.push(item);
        }
    }

    // ---- images
    let images = match df["Images"].as_array() {
        Some(images) => images.clone(),
        None => engine.images().unwrap_or_default(),
    };
    for image in &images {
        let id = text(&image["Id"]).to_string();
        let tags: Vec<String> = strings(&image["RepoTags"]).into_iter().filter(|t| t != "<none>:<none>").collect();
        let pullable = strings(&image["RepoDigests"]).iter().any(|d| !d.starts_with("<none>"));
        let name = tags.first().cloned().unwrap_or_else(|| format!("untagged {}", short(&id)));
        if let Err(whose) = image_free(image, &held) {
            never(survey, format!("the image {name}"), whose);
            continue;
        }
        if tags.iter().any(|tag| crate::boot::own_images(config).iter().any(|own| crate::boot::same_image(tag, own))) {
            never(
                survey,
                format!("the image {name}"),
                "moi's: `moi verify` runs it after each boot, to try what [[boot.reach]] names",
            );
            continue;
        }
        let (class, group, note) = if tags.is_empty() {
            (Class::Marked, "images nothing uses", "untagged: what a newer build or pull left behind")
        } else if pullable {
            (Class::Marked, "images nothing uses", "a pull fetches it again")
        } else {
            (Class::Shown, "images built here", "built on this machine: no registry has it")
        };
        let mut item = Item::new(format!("image:{id}"), class, group, name, Action::Image(id));
        item.size = Some(image_size(image));
        item.last_ran = image["Created"].as_i64();
        item.starts = "no container, compose project or swarm service uses it".to_string();
        item.note = note.to_string();
        // "last ran" of an image is when it was made
        if let Some(made) = item.last_ran.take() {
            item.note = format!("{}; made {}", item.note, super::when(survey.zone.as_ref(), made));
        }
        survey.items.push(item);
    }

    // ---- networks
    let shared = config.network.shared.as_deref();
    for network in engine.networks().unwrap_or_default() {
        let name = text(&network["Name"]).to_string();
        let id = text(&network["Id"]).to_string();
        let labels = &network["Labels"];
        let whose = if ["bridge", "host", "none", "ingress", "docker_gwbridge"].contains(&name.as_str())
            || network["Ingress"] == true
        {
            Some("Docker's own")
        } else if Some(name.as_str()) == shared || labels[crate::network::MARK].is_string() {
            Some("moi's own: the shared network")
        } else if held.networks.contains(&name) || held.networks.contains(&id) {
            Some("a workload's: a container or a swarm service is on it")
        } else if labels["com.docker.compose.project"].as_str().is_some_and(|p| held.projects.contains(p)) {
            Some("a workload's: of a compose project that exists")
        } else if labels["com.docker.stack.namespace"]
            .as_str()
            .is_some_and(|stack| held.services.iter().any(|service| service.starts_with(&format!("{stack}_"))))
        {
            Some("a workload's: of a stack that exists")
        } else {
            None
        };
        if let Some(whose) = whose {
            never(survey, format!("the network {name}"), whose);
            continue;
        }
        let mut item =
            Item::new(format!("network:{name}"), Class::Marked, "networks nothing uses", name, Action::Network(id));
        item.size = Some(0);
        item.starts = "no container or swarm service is on it".to_string();
        survey.items.push(item);
    }

    // ---- volumes
    let mut unused: BTreeSet<String> = BTreeSet::new();
    let sizes = &df["Volumes"];
    let volumes = engine.volumes();
    let listed = volumes.is_ok();
    for volume in volumes.unwrap_or_default() {
        let name = text(&volume["Name"]).to_string();
        let labels = &volume["Labels"];
        let whose = if held.volumes.contains(&name) {
            Some("a workload's: a container or a swarm service mounts it")
        } else if labels["com.docker.compose.project"].as_str().is_some_and(|p| held.projects.contains(p)) {
            Some("a workload's: of a compose project that exists")
        } else if labels["com.docker.stack.namespace"]
            .as_str()
            .is_some_and(|stack| held.services.iter().any(|service| service.starts_with(&format!("{stack}_"))))
        {
            Some("a workload's: of a stack that exists")
        } else if volume["Driver"].as_str().is_some_and(|d| d != "local") {
            Some("not on this machine: another driver keeps it")
        } else {
            None
        };
        if let Some(whose) = whose {
            never(survey, format!("the volume {}", short(&name)), whose);
            continue;
        }
        let mut item = Item::new(
            format!("volume:{name}"),
            Class::Data,
            "unused volumes",
            name.clone(),
            Action::Volume(name.clone()),
        );
        item.size = sizes
            .as_array()
            .into_iter()
            .flatten()
            .find(|v| v["Name"] == name.as_str())
            .and_then(|v| v["UsageData"]["Size"].as_u64());
        item.starts = "no container or swarm service mounts it".to_string();
        item.data = volume["Mountpoint"].as_str().map(str::to_string);
        item.last_ran = unix(text(&volume["CreatedAt"]));
        if let Some(made) = item.last_ran.take() {
            item.note = format!("made {}", super::when(survey.zone.as_ref(), made));
        }
        if let Some((container, one)) = super::replaced::of_volume(&replaced, &name) {
            let left = super::left_by(survey.zone.as_ref(), container, one);
            item.note = if item.note.is_empty() { left } else { format!("{left}; {}", item.note) };
        }
        unused.insert(name);
        survey.items.push(item);
    }
    // a volume of a replaced app that something mounts again, or that is gone, is nothing moi replaced
    if let Some(db) = db.filter(|_| listed) {
        super::replaced::settle(db, &|_| true, &|volume| unused.contains(volume));
    }

    // ---- build cache
    let cache: u64 = df["BuildCache"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|c| c["InUse"] != true)
        .filter_map(|c| c["Size"].as_u64())
        .sum();
    if cache > 0 {
        let mut item = Item::new(
            "build-cache".to_string(),
            Class::Marked,
            "build cache",
            "Docker's build cache".to_string(),
            Action::BuildCache,
        );
        item.size = Some(cache);
        item.note = "the next build makes again what it needs".to_string();
        survey.items.push(item);
    }
}
