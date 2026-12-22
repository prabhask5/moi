//! Beszel's hub on this server: moi's own, a compose project of one pinned release, or one that runs
//! already, used where it is (ARCHITECTURE.md § Beszel (The hub)).

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::hub;
use crate::docker::Docker;
use crate::host::{Cmd, Host};

pub const IMAGE: &str = "henrygd/beszel";
/// The image of Beszel's agent in a container: one on this server reports to the hub that is here.
pub const AGENT_IMAGE: &str = "henrygd/beszel-agent";
/// The release moi installs: the one the integration stage runs this module against
/// (`scripts/it-services.sh`; `tests/beszel.rs` holds the two equal). The agent on the server is the
/// same release ([`super::agent::PROGRAM`]).
pub const VERSION: &str = "0.21.2";
/// The compose project's directory: the hub's data in `beszel_data/`, the folder it shares with the
/// server in `beszel_socket/`, as in Beszel's own example.
pub const DIR: &str = "/opt/services/beszel";
pub const CONTAINER: &str = "beszel";
/// The name moi's hub takes when another container already has [`CONTAINER`].
pub const SECOND: &str = "moi-beszel";
/// The port the hub listens on inside its container.
pub const PORT: u16 = 8090;
/// Where a hub sees the folder it shares with its server.
pub const SOCKETS: &str = "/beszel_socket";
/// Where a hub keeps its data.
pub const DATA: &str = "/beszel_data";

/// The first line of moi's compose file: how a file that is there is known as moi's.
const BY_MOI: &str = "# Beszel's hub, made by moi. The release is pinned: moi moves it on, nothing else does.";

const UP_TIMEOUT: Duration = Duration::from_secs(900);
/// How long the hub may take to answer after its container started.
const READY: Duration = Duration::from_secs(120);

/// Where the port moi's own hub has on this server is kept (`moi.db`), so that it is the same one
/// after every boot and at every look.
pub const PORT_KEPT: &str = "beszel.port";

/// The lines that publish the hub's port, as they stand in moi's compose file.
fn ports(port: u16) -> String {
    format!("    ports:\n      - \"127.0.0.1:{port}:{PORT}\"\n")
}

/// The port of moi's own hub on this server: the one kept, else [`PORT`] or the first after it that
/// nothing on this server listens on, kept from then on.
pub fn port(host: &dyn Host, db: &crate::state::db::Db) -> u16 {
    if let Some(kept) = db.setting(PORT_KEPT).and_then(|kept| kept.parse().ok()) {
        return kept;
    }
    let taken: Vec<u16> =
        crate::sockets::listening(host).into_iter().filter(|s| s.protocol == "tcp").map(|s| s.port).collect();
    let port = (PORT..PORT.saturating_add(100)).find(|port| !taken.contains(port)).unwrap_or(PORT);
    db.set_setting(PORT_KEPT, &port.to_string());
    port
}

/// The compose file of moi's own hub, on the shared network.
///
/// Its port is published on the server itself and nowhere else (`127.0.0.1`): that is where moi and
/// the agent reach it, at an address that is the same after every boot, which its container's on a
/// Docker network is not. People reach it through its name on the proxy. No `USER_EMAIL` and no `USER_PASSWORD`: the first user is made through the hub's own
/// call, so no password stands in this file.
pub fn compose(network: &str, container: &str, port: u16) -> String {
    let mark = crate::network::MARK;
    let ports = ports(port);
    format!(
        r#"{BY_MOI}
name: {container}
services:
  beszel:
    image: {IMAGE}:{VERSION}
    container_name: {container}
    restart: unless-stopped
{ports}    volumes:
      - ./beszel_data:{DATA}
      - ./beszel_socket:{SOCKETS}
    networks:
      - shared
    labels:
      {mark}: "beszel"
      com.centurylinklabs.watchtower.enable: "false"
networks:
  shared:
    name: {network}
    external: true
"#
    )
}

/// Whether an image is the hub's, whatever registry and tag it comes with (`henrygd/beszel-agent` is not).
fn is_hub(image: &str) -> bool {
    let name = image.split('@').next().unwrap_or_default();
    let name = name.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map_or(name, |(name, _)| name);
    name == IMAGE || name.ends_with(&format!("/{IMAGE}"))
}

/// A hub as Docker shows it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub container: String,
    pub running: bool,
    /// moi's label is on it: moi installed it.
    pub ours: bool,
    /// The directory of this server the hub sees as [`SOCKETS`], when it shares one (a bind mount, or a
    /// named volume, whose directory is Docker's on this server).
    pub sockets: Option<PathBuf>,
    /// The directory of this server the hub keeps its data in, when it is one.
    pub data: Option<PathBuf>,
    /// Where it answers: the port it publishes on this server, else its address on the shared
    /// network, else the first it has.
    pub url: Option<String>,
    /// It publishes its port on this server, so [`Found::url`] is the same after every boot.
    pub published: bool,
}

impl Found {
    /// What a hub of the owner's lacks for moi to use it where it is
    /// (ARCHITECTURE.md § An app that was there): the folder it shares with the server, and a port published on the server.
    pub fn misfits(&self) -> Vec<crate::fit::Misfit> {
        let mut misfits = Vec::new();
        if self.sockets.is_none() {
            misfits.push(crate::fit::Misfit::new(
                format!("shares no folder with this server (a volume at {SOCKETS}, as in Beszel's own example)"),
                "it cannot reach an agent that has no port, and moi cannot put this server into it",
            ));
        }
        if !self.published {
            misfits.push(crate::fit::Misfit::new(
                "publishes no port on this server",
                "the agent here can dial it only at its container's address, which Docker gives anew at every start: the agent is rewritten and restarted after every boot",
            ));
        }
        misfits
    }
}

fn found(container: &Value, network: Option<&str>) -> Found {
    let bind = |at: &str| {
        container["Mounts"].as_array().into_iter().flatten().find_map(|mount| {
            // a named volume is a directory of this server too, under Docker's own
            (matches!(mount["Type"].as_str(), Some("bind" | "volume"))
                && mount["Destination"].as_str().map(|d| d.trim_end_matches('/')) == Some(at))
            .then(|| mount["Source"].as_str().map(PathBuf::from))
            .flatten()
        })
    };
    let networks = container["NetworkSettings"]["Networks"].as_object();
    let ip = |net: &Value| net["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(str::to_string);
    let address = networks.and_then(|networks| {
        network.and_then(|name| networks.get(name)).and_then(ip).or_else(|| networks.values().find_map(ip))
    });
    // a port the hub publishes on this server is where it is after every boot; its address on a
    // Docker network is whichever was free when it started this time (6W of QA pass 6)
    let published = container["NetworkSettings"]["Ports"][format!("{PORT}/tcp")].as_array().and_then(|bound| {
        bound.iter().find_map(|at| {
            let port = at["HostPort"].as_str().filter(|port| !port.is_empty())?;
            match at["HostIp"].as_str().unwrap_or_default() {
                "" | "0.0.0.0" | "127.0.0.1" => Some(format!("http://127.0.0.1:{port}")),
                _ => None,
            }
        })
    });
    Found {
        container: container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string(),
        running: container["State"]["Running"] == true,
        ours: container["Config"]["Labels"][crate::network::MARK] == "beszel",
        sockets: bind(SOCKETS),
        data: bind(DATA),
        published: published.is_some(),
        url: published.or_else(|| address.map(|ip| format!("http://{ip}:{PORT}"))),
    }
}

/// Every container of a hub image that is there, running or not; moi's own first.
pub fn existing(docker: &Docker, network: Option<&str>) -> Vec<Found> {
    let mut all: Vec<Found> = docker
        .containers_inspect()
        .unwrap_or_default()
        .iter()
        .filter(|c| c["Config"]["Image"].as_str().is_some_and(is_hub))
        .map(|c| found(c, network))
        .collect();
    all.sort_by_key(|hub| !hub.ours);
    all
}

/// The hub in the container the configuration names.
pub fn named(docker: &Docker, container: &str, network: Option<&str>) -> Option<Found> {
    docker.container(container).ok().map(|c| found(&c, network))
}

/// The name moi's own hub takes: [`CONTAINER`], unless a container that is not moi's has it.
/// `gone` is the container moi just removed for it, which has the name no longer.
pub fn free_name(docker: &Docker, gone: Option<&str>) -> &'static str {
    if gone == Some(CONTAINER) {
        return CONTAINER;
    }
    match docker.container(CONTAINER) {
        Ok(there) if there["Config"]["Labels"][crate::network::MARK] != "beszel" => SECOND,
        _ => CONTAINER,
    }
}

/// What stands in the way of installing moi's own hub, known before anything is touched: [`DIR`]
/// holding something moi did not write.
pub fn in_the_way(host: &dyn Host) -> Option<String> {
    let dir = Path::new(DIR);
    let theirs = match host.read_to_string(&dir.join("compose.yaml")) {
        Ok(text) => !text.starts_with(BY_MOI),
        Err(_) => !host.read_dir(dir).unwrap_or_default().is_empty(),
    };
    theirs.then(|| {
        format!(
            "{DIR} is there and holds something moi did not write: moi installs nothing over it. Start the hub that belongs to it, or move the directory away, and run `moi init beszel` again"
        )
    })
}

/// Whether moi's compose file is in [`DIR`].
pub fn installed(host: &dyn Host) -> bool {
    host.read_to_string(&Path::new(DIR).join("compose.yaml")).is_ok_and(|text| text.starts_with(BY_MOI))
}

/// Install moi's own hub on `network` and wait until it answers. Returns its address.
///
/// # Errors
/// What stands in the way, in words for the owner: a directory that holds something moi did not
/// write, Compose failing, or a hub that does not answer in time. Nothing that was there is changed.
pub fn install(
    host: &Arc<dyn Host>,
    docker: &Docker,
    network: &str,
    container: &str,
    port: u16,
) -> Result<String, String> {
    let h = host.as_ref();
    let dir = Path::new(DIR);
    let file = dir.join("compose.yaml");
    if let Some(why) = in_the_way(h) {
        return Err(why);
    }
    for sub in ["beszel_data", "beszel_socket"] {
        h.create_dir_all(&dir.join(sub), 0o755).map_err(|e| format!("cannot create {DIR}/{sub}: {e}"))?;
    }
    h.write(&file, compose(network, container, port).as_bytes(), 0o644)
        .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    // where Docker runs with SELinux the hub must be allowed into its own two directories
    let _ = crate::selinux::label_volume(h, dir, &[dir.to_path_buf()]);
    up(host, docker, container, Some(network))
}

/// Bring moi's compose project up and wait until its hub answers. Returns its address.
fn up(host: &Arc<dyn Host>, docker: &Docker, container: &str, network: Option<&str>) -> Result<String, String> {
    let h = host.as_ref();
    let up = Cmd::new("docker")
        .args(["compose", "--project-directory", DIR, "up", "-d", "--quiet-pull"])
        .timeout(UP_TIMEOUT);
    let out = h.run(&up).map_err(|e| format!("cannot run docker compose: {e}"))?;
    if out.status != 0 {
        return Err(format!("docker compose up in {DIR} failed: {}", out.stderr_str().trim()));
    }
    let started = h.monotonic();
    let mut last = String::from("its container has no address yet");
    while h.monotonic().saturating_sub(started) < READY {
        if let Some(url) = named(docker, container, network).and_then(|hub| hub.url) {
            match hub::healthy(host, &url) {
                Ok(()) => return Ok(url),
                Err(e) => last = e,
            }
        }
        h.sleep(Duration::from_secs(2));
    }
    Err(format!("the hub was started and is not ready yet ({last}): `moi init beszel` goes on from here once it is"))
}

/// Give a hub moi installed before its port was published that port, on the server itself: the two
/// lines in moi's compose file, and the container made again from it, once. `None`: nothing to do
/// (not moi's hub, or it has the lines). Returns the port.
///
/// # Errors
/// A file that cannot be written, Compose failing, or a hub that does not answer afterwards.
pub fn publish(
    host: &Arc<dyn Host>,
    docker: &Docker,
    db: &crate::state::db::Db,
    hub: &Found,
    network: Option<&str>,
) -> Result<Option<u16>, String> {
    let h = host.as_ref();
    let file = Path::new(DIR).join("compose.yaml");
    let Some(text) = h.read_to_string(&file).ok().filter(|text| hub.ours && text.starts_with(BY_MOI)) else {
        return Ok(None);
    };
    let before = "    volumes:\n";
    if text.contains("\n    ports:\n") || !text.contains(before) {
        return Ok(None);
    }
    let port = port(h, db);
    let with = text.replacen(before, &format!("{}{before}", ports(port)), 1);
    h.write(&file, with.as_bytes(), 0o644).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    up(host, docker, &hub.container, network)?;
    Ok(Some(port))
}

/// Take moi's own hub away: the container, then the directory with everything the hub recorded.
///
/// # Errors
/// Compose failing, or a file that cannot be removed. A directory that is not moi's is not touched.
pub fn remove(host: &dyn Host) -> Result<(), String> {
    if !installed(host) {
        return Err(format!("{DIR} holds no hub moi installed: nothing was removed"));
    }
    let down = Cmd::new("docker").args(["compose", "--project-directory", DIR, "down"]).timeout(UP_TIMEOUT);
    let out = host.run(&down).map_err(|e| format!("cannot run docker compose: {e}"))?;
    if out.status != 0 {
        return Err(format!("docker compose down in {DIR} failed: {}", out.stderr_str().trim()));
    }
    crate::init::remove_tree(host, Path::new(DIR)).map_err(|e| format!("cannot remove {DIR}: {e}"))
}
