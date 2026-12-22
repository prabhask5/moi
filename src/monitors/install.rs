//! moi's own Uptime Kuma: installed where none runs, as a compose project of one pinned release
//! (ARCHITECTURE.md § Alerts (Installing Kuma)). A Kuma that is there is used where it is and
//! never comes through here.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::kuma::Kuma;
use crate::docker::Docker;
use crate::host::{Cmd, Host};

pub const IMAGE: &str = "louislam/uptime-kuma";
/// The release moi installs: the one the integration stage runs every test of this module against
/// (`scripts/it-services.sh`; `tests/alerts.rs` holds the two equal). A new one comes with a new moi.
pub const VERSION: &str = "2.5.13";
/// The compose project's directory; Kuma's data lies in `data/` below it.
pub const DIR: &str = "/opt/services/uptime-kuma";
pub const CONTAINER: &str = "uptime-kuma";
/// The port Kuma listens on inside its container.
pub const PORT: u16 = 3001;

/// How the compose file of moi's own Uptime Kuma begins: what makes it moi's.
pub const BY_MOI: &str = "# Uptime Kuma, made by moi. The release is pinned: moi moves it on, nothing else does.";

/// Whether the compose project in [`DIR`] is the one moi wrote: by its first line.
pub fn installed(host: &dyn Host) -> bool {
    host.read_to_string(&Path::new(DIR).join("compose.yaml")).is_ok_and(|text| text.starts_with(BY_MOI))
}

/// How long pulling the image and starting the container may take.
const UP_TIMEOUT: Duration = Duration::from_secs(900);
/// How long Kuma may take to answer after its container started (it builds its database first).
const READY: Duration = Duration::from_secs(180);

/// Where the port moi's own Uptime Kuma has on this server is kept (`moi.db`).
pub const PORT_KEPT: &str = "kuma.port";

/// The lines that publish Kuma's port, as they stand in moi's compose file.
fn ports(port: u16) -> String {
    format!("    ports:\n      - \"127.0.0.1:{port}:{PORT}\"\n")
}

/// The port of moi's own Uptime Kuma on this server: the one kept, else [`PORT`] or the first
/// after it that nothing on this server listens on, kept from then on.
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

/// The compose file of moi's own Uptime Kuma, on the shared network.
///
/// Its port is published on the server itself and nowhere else (`127.0.0.1`): that is where moi
/// reaches it and where what reports to it by address pushes (devbox's update report, whose
/// address stands in devbox's own file), the same after every boot, which its container's address
/// on a Docker network is not. People reach it through the name it gets on the proxy. SQLite is chosen up front, so Kuma 2 shows no page asking for a
/// database. Docker's socket is mounted read-only, because moi's container monitors ask Docker through it.
pub fn compose(network: &str, port: u16) -> String {
    let mark = crate::network::MARK;
    let ports = ports(port);
    format!(
        r#"{BY_MOI}
name: {CONTAINER}
services:
  uptime-kuma:
    image: {IMAGE}:{VERSION}
    container_name: {CONTAINER}
    restart: unless-stopped
{ports}    environment:
      UPTIME_KUMA_DB_TYPE: sqlite
    volumes:
      - ./data:/app/data
    networks:
      - shared
    labels:
      {mark}: "uptime-kuma"
      com.centurylinklabs.watchtower.enable: "false"
networks:
  shared:
    name: {network}
    external: true
"#
    )
}

/// Whether an image is Uptime Kuma's, whatever registry and tag it comes with.
fn is_kuma(image: &str) -> bool {
    let name = image.split('@').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
    name.split(':').next() == Some("uptime-kuma")
}

/// A container of an Uptime Kuma image that is there, running or not: its name, and whether it runs.
pub fn existing(docker: &Docker) -> Option<(String, bool)> {
    docker.containers_inspect().ok()?.into_iter().find_map(|c| {
        is_kuma(c["Config"]["Image"].as_str()?).then(|| {
            let name = c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
            (name, c["State"]["Running"] == true)
        })
    })
}

/// The port of the server a Kuma publishes its own on, where the server itself reaches it.
fn published(inspected: &Value) -> Option<String> {
    inspected["NetworkSettings"]["Ports"][format!("{PORT}/tcp")].as_array()?.iter().find_map(|at| {
        let port = at["HostPort"].as_str().filter(|port| !port.is_empty())?;
        matches!(at["HostIp"].as_str().unwrap_or_default(), "" | "0.0.0.0" | "127.0.0.1")
            .then(|| format!("http://127.0.0.1:{port}"))
    })
}

/// An address Docker keeps for a container: one its compose file fixes.
fn fixed(inspected: &Value) -> bool {
    inspected["NetworkSettings"]["Networks"].as_object().is_some_and(|networks| {
        networks.values().any(|net| net["IPAMConfig"]["IPv4Address"].as_str().is_some_and(|ip| !ip.is_empty()))
    })
}

/// What an Uptime Kuma of the owner's lacks for moi to use it where it is
/// (ARCHITECTURE.md § An app that was there): an address on this server that is the same after every boot, which is a
/// port it publishes or an address its compose file fixes.
pub fn misfits(docker: &Docker, container: &str) -> Vec<crate::fit::Misfit> {
    let Ok(inspected) = docker.container(container) else { return Vec::new() };
    if published(&inspected).is_some() || fixed(&inspected) {
        return Vec::new();
    }
    let reached = inspected["NetworkSettings"]["Networks"].as_object().is_some_and(|networks| {
        networks.values().any(|net| net["IPAddress"].as_str().is_some_and(|ip| !ip.is_empty()))
    });
    vec![if reached {
        crate::fit::Misfit::new(
            "publishes no port on this server and has no fixed address",
            "moi reaches it at its container's address, which Docker gives anew at every start: what reports to it by address (devbox's update report) reports to nowhere after a boot",
        )
    } else {
        crate::fit::Misfit::new(
            "has no address on a network of this server's",
            "moi cannot reach it, and makes no monitor in it",
        )
    }]
}

/// Where a container answers: the port it publishes on this server, else its address on a network
/// (the shared one; without one, the first it has an address on).
pub fn address(docker: &Docker, container: &str, network: Option<&str>) -> Option<String> {
    let inspected = docker.container(container).ok()?;
    if let Some(url) = published(&inspected) {
        return Some(url);
    }
    let networks = inspected["NetworkSettings"]["Networks"].as_object()?;
    let ip = |net: &Value| net["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(str::to_string);
    let found = network.and_then(|name| networks.get(name)).and_then(ip).or_else(|| networks.values().find_map(ip))?;
    Some(format!("http://{found}:{PORT}"))
}

/// What stands in the way of installing moi's own Uptime Kuma, known before anything is touched:
/// [`DIR`] holding something moi did not write.
pub fn in_the_way(host: &dyn Host) -> Option<String> {
    let dir = Path::new(DIR);
    let theirs = match host.read_to_string(&dir.join("compose.yaml")) {
        Ok(text) => !text.starts_with(BY_MOI),
        // a directory with something in it and no compose file of moi's is somebody's
        Err(_) => !host.read_dir(dir).unwrap_or_default().is_empty(),
    };
    theirs.then(|| {
        format!(
            "{DIR} is there and holds something moi did not write: moi installs nothing over it. Start the Uptime Kuma that belongs to it, or move the directory away, and run `moi init` again"
        )
    })
}

/// Install moi's own Uptime Kuma on `network` and wait until it answers. Returns its address.
///
/// # Errors
/// What stands in the way, in words for the owner: a directory that holds something moi did not
/// write, Compose failing, or a Kuma that does not answer in time. Nothing that was there is changed.
pub fn install(host: &Arc<dyn Host>, docker: &Docker, network: &str, port: u16) -> Result<String, String> {
    let dir = Path::new(DIR);
    let file = dir.join("compose.yaml");
    if let Some(why) = in_the_way(host.as_ref()) {
        return Err(why);
    }
    host.create_dir_all(dir, 0o755).map_err(|e| format!("cannot create {DIR}: {e}"))?;
    host.write(&file, compose(network, port).as_bytes(), 0o644)
        .map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    // its data directory made here, not by Docker, and labelled for containers where SELinux is on:
    // without the label Kuma may not write its database and never answers (seen on Fedora)
    host.create_dir_all(&dir.join("data"), 0o755).map_err(|e| format!("cannot create {DIR}/data: {e}"))?;
    crate::selinux::label_volume(host.as_ref(), dir, &[dir.to_path_buf()])
        .map_err(|e| format!("cannot label {DIR} for containers: {e}"))?;
    let up = Cmd::new("docker")
        .args(["compose", "--project-directory", DIR, "up", "-d", "--quiet-pull"])
        .timeout(UP_TIMEOUT);
    let out = host.run(&up).map_err(|e| format!("cannot run docker compose: {e}"))?;
    if out.status != 0 {
        return Err(format!("docker compose up in {DIR} failed: {}", out.stderr_str().trim()));
    }
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("the container {CONTAINER}"),
            "you said yes to installing Uptime Kuma: no Uptime Kuma ran here",
        )
        .before("none: no Uptime Kuma ran here")
        .after(format!(
            "running {IMAGE}:{VERSION} on the network {network}, from {}, its data in {DIR}/data",
            file.display()
        ))
        .undo("`moi uninstall` asks whether to remove it, with its data last"),
    );
    // it answers once its database is made
    let started = host.monotonic();
    let mut last = String::from("its container has no address yet");
    while host.monotonic().saturating_sub(started) < READY {
        if let Some(url) = address(docker, CONTAINER, Some(network)) {
            match Kuma::connect(host, &url) {
                Ok(_) => return Ok(url),
                Err(e) => last = e,
            }
        }
        host.sleep(Duration::from_secs(3));
    }
    Err(format!("Uptime Kuma was started and does not answer yet ({last}): `moi init` goes on from here once it does"))
}

/// Give an Uptime Kuma moi installed before its port was published that port, on the server itself:
/// the two lines in moi's compose file, and the container made again from it, once, said as a
/// change. `None`: nothing to do (not moi's, or it has the lines). Returns the port.
///
/// # Errors
/// A file that cannot be written, or Compose failing.
pub fn publish(host: &Arc<dyn Host>, db: &crate::state::db::Db) -> Result<Option<u16>, String> {
    let h = host.as_ref();
    let file = Path::new(DIR).join("compose.yaml");
    let Some(text) = h.read_to_string(&file).ok().filter(|text| text.starts_with(BY_MOI)) else { return Ok(None) };
    let before = "    environment:\n";
    if text.contains("\n    ports:\n") || !text.contains(before) {
        return Ok(None);
    }
    let port = port(h, db);
    let with = text.replacen(before, &format!("{}{before}", ports(port)), 1);
    h.write(&file, with.as_bytes(), 0o644).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    let up = Cmd::new("docker")
        .args(["compose", "--project-directory", DIR, "up", "-d", "--quiet-pull"])
        .timeout(UP_TIMEOUT);
    let out = h.run(&up).map_err(|e| format!("cannot run docker compose: {e}"))?;
    if out.status != 0 {
        return Err(format!("docker compose up in {DIR} failed: {}", out.stderr_str().trim()));
    }
    crate::talk::changed(
        h,
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("Uptime Kuma in {DIR}"),
            "moi reached it at its container's address, which Docker gives anew at every start: what reports to it by address reported to nowhere after a boot. A port of the server itself is the same after every boot",
        )
        .before(format!("no port published: the container {CONTAINER} was reached at its address on the Docker network"))
        .after(format!(
            "{DIR}/compose.yaml publishes its port as 127.0.0.1:{port}, which answers on this server only; the container {CONTAINER} was made again from it, with its monitors and their history"
        ))
        .undo("none needed: the port answers on this server only, and nothing else of Uptime Kuma changed"),
    );
    Ok(Some(port))
}
