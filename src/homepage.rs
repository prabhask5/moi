//! Homepage (gethomepage.dev), the dashboard: finding one that runs, reading the cards of its
//! `services.yaml`, adding one, removing one, giving one another address, and the files of a new install.
//!
//! Spec: ARCHITECTURE.md § Homepage. This file and [`services`] are the building block: they report
//! what stands in the file and change the lines of one card. Whose card it is, is [`cards`]'s
//! (§ Homepage cards): the daemon's look that keeps moi's cards, and `moi init`'s group.

pub mod cards;
pub mod first;
pub mod install;
pub mod services;

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::docker::{Docker, DockerError};
use crate::host::Host;
pub use first::{CONTAINER, DIR, DOCKER_SERVER, Drive, First, GROUP, Weather, first};
pub use services::{Card, Group, MARK, Refused, Services};

/// The file of the cards, in Homepage's configuration directory.
const SERVICES: &str = "services.yaml";

/// Where a running Homepage has its configuration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Config {
    /// A directory of the host is the container's configuration directory: a file in it is replaced
    /// whole (written beside it, then renamed), so a half-written one is never read.
    Directory(PathBuf),
    /// Only `services.yaml` is mounted, from this file of the host. The container holds the file itself,
    /// not its name: a file renamed into its place would never be seen, so this one is written in place.
    File(PathBuf),
    /// In the container itself or somewhere moi does not see: nothing to read or change.
    Inside,
}

/// A running Homepage.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Homepage {
    pub container: String,
    pub config: Config,
}

#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// The text reads the same for every kind of refusal, so that it can be shown as it is.
    #[error("{}, {reason}. moi changes this file only when it understands all of it: nothing was changed", path.display())]
    Refused { path: PathBuf, reason: Refused },
    #[error("{} has changed since it was read: no card {name:?} begins on line {line} any more. Read it again", path.display())]
    Moved { path: PathBuf, name: String, line: usize },
    #[error("the configuration of the Homepage in container {0} is not in a directory of this server")]
    NotOnHost(String),
    #[error("{} was changed while moi looked at it: nothing was written, and the next look reads it again", path.display())]
    Changed { path: PathBuf },
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
}

/// Every running Homepage, known by its image (the label Homepage's build gives it, or the image's
/// name), never by what the container is called.
pub fn find(docker: &Docker) -> Result<Vec<Homepage>, DockerError> {
    let mut found = Vec::new();
    for summary in docker.containers(false)? {
        let Some(id) = summary["Id"].as_str() else { continue };
        let container = match docker.container(id) {
            Ok(container) => container,
            Err(e) if e.is_not_found() => continue,
            Err(e) => return Err(e),
        };
        if !is_homepage(&container) {
            continue;
        }
        let name = container["Name"].as_str().unwrap_or(id).trim_start_matches('/').to_string();
        found.push(Homepage { container: name, config: config_of(&container) });
    }
    Ok(found)
}

/// A container of a Homepage image that is there and does not run: its name. One that is there is
/// used where it is, also when it is stopped, and never installed a second time.
pub fn existing(docker: &Docker) -> Option<String> {
    docker.containers_inspect().ok()?.into_iter().find_map(|c| {
        (is_homepage(&c) && c["State"]["Running"] != true)
            .then(|| c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string())
    })
}

fn is_homepage(container: &Value) -> bool {
    let source = container["Config"]["Labels"]["org.opencontainers.image.source"].as_str().unwrap_or_default();
    // registry and tag or digest aside: `ghcr.io/gethomepage/homepage:v1.2.3`
    let image = container["Config"]["Image"].as_str().unwrap_or_default();
    let image = image.split('@').next().unwrap_or_default();
    let image = image.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map_or(image, |(name, _)| name);
    source.trim_end_matches('/').eq_ignore_ascii_case("https://github.com/gethomepage/homepage")
        || ["gethomepage/homepage", "benphelps/homepage"]
            .iter()
            .any(|known| image.strip_suffix(known).is_some_and(|before| before.is_empty() || before.ends_with('/')))
}

/// The host's side of the container's configuration directory, from its mounts.
fn config_of(container: &Value) -> Config {
    let env = container["Config"]["Env"].as_array().map(Vec::as_slice).unwrap_or_default();
    let dir = env
        .iter()
        .filter_map(Value::as_str)
        .find_map(|e| e.strip_prefix("HOMEPAGE_CONFIG_DIR="))
        .filter(|d| !d.is_empty())
        .unwrap_or("/app/config");
    let file = Path::new(dir).join(SERVICES);
    let mounts = container["Mounts"].as_array().map(Vec::as_slice).unwrap_or_default();
    let mounts: Vec<(&Path, &Path)> = mounts
        .iter()
        .filter_map(|m| Some((Path::new(m["Source"].as_str()?), Path::new(m["Destination"].as_str()?))))
        .filter(|(source, _)| source.is_absolute())
        .collect();
    if let Some((source, _)) = mounts.iter().find(|(_, destination)| *destination == file) {
        return Config::File(source.to_path_buf());
    }
    // the mount nearest to the directory wins: a mount of `/app` under one of `/app/config`
    mounts
        .iter()
        .filter_map(|(source, destination)| Some((source, Path::new(dir).strip_prefix(destination).ok()?)))
        .min_by_key(|(_, below)| below.components().count())
        .map_or(Config::Inside, |(source, below)| Config::Directory(source.join(below)))
}

impl Homepage {
    /// What a Homepage of the owner's lacks for moi to use it where it is
    /// (ARCHITECTURE.md § An app that was there): its configuration in a directory of this server.
    pub fn misfits(&self) -> Vec<crate::fit::Misfit> {
        match self.config {
            Config::Inside => vec![crate::fit::Misfit::new(
                "keeps its configuration inside its container, not in a directory of this server",
                "moi cannot write a card into it, and what you set up in it is gone whenever its container is made again",
            )],
            Config::Directory(_) | Config::File(_) => Vec::new(),
        }
    }

    /// `services.yaml` on the host.
    fn path(&self) -> Result<PathBuf, Error> {
        match &self.config {
            Config::Directory(dir) => Ok(dir.join(SERVICES)),
            Config::File(file) => Ok(file.clone()),
            Config::Inside => Err(Error::NotOnHost(self.container.clone())),
        }
    }

    /// The groups and cards of `services.yaml`.
    pub fn read(&self, host: &dyn Host) -> Result<Services, Error> {
        let path = self.path()?;
        let text = host.read_to_string(&path).map_err(|source| Error::Io { path: path.clone(), source })?;
        services::parse(&text).map_err(|reason| Error::Refused { path, reason })
    }

    /// The text of `services.yaml` as it stands.
    pub fn text(&self, host: &dyn Host) -> Result<String, Error> {
        let path = self.path()?;
        host.read_to_string(&path).map_err(|source| Error::Io { path, source })
    }

    /// Put `new` in the place of `old`, in the way of writing that this container sees: several
    /// changes worked out on the text in one write. Refused when the file no longer holds `old`,
    /// because the owner may edit it at any moment.
    pub fn replace(&self, host: &dyn Host, old: &str, new: &str) -> Result<(), Error> {
        self.change(host, |services, path| {
            if services.text() != old {
                return Err(Error::Changed { path: path.to_path_buf() });
            }
            // what moi writes must read as well as what it found
            services::parse(new).map_err(|reason| Error::Refused { path: path.to_path_buf(), reason })?;
            Ok(new.to_string())
        })
    }

    /// The name of the Docker server in this Homepage's `docker.yaml` that a card with a
    /// `container` names: the one that is this machine's socket (directly or through a proxy), which
    /// is the only one where there is one. `None`: no `docker.yaml` moi can read, or no server in it.
    pub fn docker_server(&self, host: &dyn Host) -> Option<String> {
        self.docker_entry(host).map(|(name, _)| name)
    }

    /// Whether that server is asked as a swarm (`swarm: true` in `docker.yaml`): Homepage then
    /// shows a swarm service under the `container:` that is the service's name (its documentation,
    /// "Docker Swarm": services are given "with the same `server` and `container` notation").
    pub fn swarm(&self, host: &dyn Host) -> bool {
        self.docker_entry(host).is_some_and(|(_, server)| server["swarm"] == true || server["swarm"] == "true")
    }

    fn docker_entry(&self, host: &dyn Host) -> Option<(String, serde_json::Value)> {
        let Config::Directory(dir) = &self.config else { return None };
        let text = host.read_to_string(&dir.join("docker.yaml")).ok()?;
        let servers = crate::yaml::parse(&text);
        let servers = servers.as_object()?;
        // a server with a socket is this machine's; else the first, which is the only one for most
        servers
            .iter()
            .find(|(_, server)| server["socket"].as_str().is_some())
            .or_else(|| servers.iter().next())
            .map(|(name, server)| (name.clone(), server.clone()))
    }

    /// Read, change, write: the way of writing that this container sees (see [`Config`]).
    fn change(
        &self,
        host: &dyn Host,
        change: impl FnOnce(&Services, &Path) -> Result<String, Error>,
    ) -> Result<(), Error> {
        let path = self.path()?;
        let io = |source| Error::Io { path: path.clone(), source };
        let old = host.read_to_string(&path).map_err(io)?;
        let services = services::parse(&old).map_err(|reason| Error::Refused { path: path.clone(), reason })?;
        let new = change(&services, &path)?;
        if new == old {
            return Ok(());
        }
        match self.config {
            Config::File(_) => host.overwrite(&path, new.as_bytes()),
            _ => host.metadata(&path).and_then(|md| host.write(&path, new.as_bytes(), md.mode & 0o7777)),
        }
        .map_err(io)
    }

    /// Put a card at the end of the group of this name; the group is made, with [`MARK`], when the file
    /// has none.
    pub fn add(&self, host: &dyn Host, group: &str, card: &Card) -> Result<(), Error> {
        self.change(host, |services, path| {
            services.add(group, card).map_err(|reason| Error::Refused { path: path.to_path_buf(), reason })
        })
    }

    /// Take away a card that [`Homepage::read`] gave, and with it a group that carries [`MARK`] and has
    /// no other card.
    pub fn remove(&self, host: &dyn Host, card: &Card) -> Result<(), Error> {
        self.change(host, |services, path| {
            still_there(services.groups(), card, path)?;
            services.remove(card.line).map_err(|reason| Error::Refused { path: path.to_path_buf(), reason })
        })
    }

    /// Give a card that [`Homepage::read`] gave another address.
    pub fn set_address(&self, host: &dyn Host, card: &Card, address: &str) -> Result<(), Error> {
        self.change(host, |services, path| {
            still_there(services.groups(), card, path)?;
            services
                .set_address(card.line, address)
                .map_err(|reason| Error::Refused { path: path.to_path_buf(), reason })
        })
    }
}

/// The card stands where it was read: the file is the owner's to edit at any time.
fn still_there(groups: &[Group], card: &Card, path: &Path) -> Result<(), Error> {
    fn has(groups: &[Group], card: &Card) -> bool {
        groups
            .iter()
            .any(|g| g.cards.iter().any(|c| c.line == card.line && c.name == card.name) || has(&g.groups, card))
    }
    if has(groups, card) {
        return Ok(());
    }
    Err(Error::Moved { path: path.to_path_buf(), name: card.name.clone(), line: card.line })
}
