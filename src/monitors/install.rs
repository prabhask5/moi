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
/// (`scripts/it-services.sh`; `tests/suite/alerts.rs` holds the two equal). A new one comes with a new moi.
pub const VERSION: &str = "2.5.13";
/// The compose project's directory; Kuma's data lies in `data/` below it.
pub const DIR: &str = "/opt/services/uptime-kuma";
pub const CONTAINER: &str = "uptime-kuma";
/// The port Kuma listens on inside its container.
pub const PORT: u16 = 3001;

/// The first line of moi's compose file: how a file that is there is known as moi's.
const BY_MOI: &str = "# Uptime Kuma, made by moi. The release is pinned: moi moves it on, nothing else does.";

/// Whether the compose project in [`DIR`] is the one moi wrote: by its first line.
pub fn installed(host: &dyn Host) -> bool {
    host.read_to_string(&Path::new(DIR).join("compose.yaml")).is_ok_and(|text| text.starts_with(BY_MOI))
}

/// How long pulling the image and starting the container may take.
const UP_TIMEOUT: Duration = Duration::from_secs(900);
/// How long Kuma may take to answer after its container started (it builds its database first).
const READY: Duration = Duration::from_secs(180);

/// The compose file of moi's own Uptime Kuma, on the shared network.
///
/// No port is published: moi reaches it at its container's address, and people through the name it
/// gets on the shared network's proxy. SQLite is chosen up front, so Kuma 2 shows no page asking for a
/// database. Docker's socket is mounted read-only, because moi's container monitors ask Docker through it.
pub fn compose(network: &str) -> String {
    let mark = crate::network::MARK;
    format!(
        r#"{BY_MOI}
name: {CONTAINER}
services:
  uptime-kuma:
    image: {IMAGE}:{VERSION}
    container_name: {CONTAINER}
    restart: unless-stopped
    environment:
      UPTIME_KUMA_DB_TYPE: sqlite
    volumes:
      - ./data:/app/data
      - /var/run/docker.sock:/var/run/docker.sock:ro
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

/// Where a container answers on a network (the shared one; without one, the first it has an address on).
pub fn address(docker: &Docker, container: &str, network: Option<&str>) -> Option<String> {
    let inspected = docker.container(container).ok()?;
    let networks = inspected["NetworkSettings"]["Networks"].as_object()?;
    let ip = |net: &Value| net["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(str::to_string);
    let found = network.and_then(|name| networks.get(name)).and_then(ip).or_else(|| networks.values().find_map(ip))?;
    Some(format!("http://{found}:{PORT}"))
}

/// Install moi's own Uptime Kuma on `network` and wait until it answers. Returns its address.
///
/// # Errors
/// What stands in the way, in words for the owner: a directory that holds something moi did not
/// write, Compose failing, or a Kuma that does not answer in time. Nothing that was there is changed.
pub fn install(host: &Arc<dyn Host>, docker: &Docker, network: &str) -> Result<String, String> {
    let dir = Path::new(DIR);
    let file = dir.join("compose.yaml");
    let theirs = match host.read_to_string(&file) {
        Ok(text) => !text.starts_with(BY_MOI),
        // a directory with something in it and no compose file of moi's is somebody's
        Err(_) => !host.read_dir(dir).unwrap_or_default().is_empty(),
    };
    if theirs {
        return Err(format!(
            "{DIR} is there and holds something moi did not write: moi installs nothing over it. Start the Uptime Kuma that belongs to it, or move the directory away, and run `moi init` again"
        ));
    }
    host.create_dir_all(dir, 0o755).map_err(|e| format!("cannot create {DIR}: {e}"))?;
    host.write(&file, compose(network).as_bytes(), 0o644)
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
