//! Homepage (gethomepage.dev), the dashboard: finding one that runs, reading the cards of its
//! `services.yaml`, adding one, removing one, giving one another address, and the files of a new install.
//!
//! Spec: ARCHITECTURE.md § Homepage. A building block: no command, configuration key or daemon job
//! uses it yet. Whose card it is, and whether to ask the owner, is the caller's; this module reports
//! what stands in the file and changes the lines of one card.

pub mod first;
pub mod services;

use std::io;
use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::docker::{Docker, DockerError};
use crate::host::Host;
pub use first::{DOCKER_SERVER, Drive, First, GROUP, first};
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
