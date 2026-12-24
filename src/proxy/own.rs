//! moi's own reverse proxy: Traefik, installed where a server has none, after one question
//! (ARCHITECTURE.md § Proxy routes (moi's own Traefik)). A proxy that is there is used where it is
//! and never comes through here. It is an ordinary Traefik with a file provider, so that moi writes
//! its routes into it as into any other ([`super::traefik`]).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::apps::{APP, App};
use crate::docker::Docker;
use crate::host::{Cmd, Host};
use crate::net::Client;
use crate::routes::Cx;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

pub const IMAGE: &str = "traefik";
/// The release moi installs: the one the integration stage writes every route into
/// (`tests/it/services.sh`; `tests/suite/own_proxy.rs` holds the two equal).
pub const VERSION: &str = "v3.8.3";
/// The compose project's directory. Everything in it is written by moi.
pub const DIR: &str = "/opt/services/traefik";
pub const CONTAINER: &str = "moi-traefik";
/// The port of its dashboard inside the container; not published.
pub const DASHBOARD: u16 = 8080;

/// Its page, for looking only: the entry of the app table that only moi's own Traefik has, because
/// the table goes by the image, and a Traefik of somebody else's shows its page only where its
/// settings say so.
pub static PAGE: App = App {
    images: &[IMAGE],
    name: "Traefik",
    lan: Some("traefik"),
    icon: "traefik",
    port: DASHBOARD,
    health: "/ping",
    answer: Some("OK"),
    ..APP
};

/// How the compose file begins: what makes it moi's.
pub const BY_MOI: &str =
    "# Traefik, made by moi. The release is pinned: moi moves it on, nothing else does. Its routes are in dynamic/.";

/// The setting of `moi.db` with the user's no to the question.
const DECLINED: &str = "proxy.own.declined";
/// The setting of `moi.db` with the other proxy the user let stand beside moi's.
const BESIDE: &str = "proxy.own.beside";
/// The setting of `moi.db` with the other proxy the last look of the daemon found beside moi's.
const RIVAL: &str = "proxy.own.rival";

/// What `moi init` leaves open where nobody answers the question.
pub const OPEN: &str = "no reverse proxy runs on this server, so no app gets a name: `moi init network` at a terminal asks whether moi installs Traefik; `--proxy` says yes, `--no-proxy` no";

const UP_TIMEOUT: Duration = Duration::from_secs(900);
const READY: Duration = Duration::from_secs(60);

/// Whether the compose project in [`DIR`] is the one moi wrote: by its first line.
pub fn installed(host: &dyn Host) -> bool {
    host.read_to_string(&Path::new(DIR).join("compose.yaml")).is_ok_and(|text| text.starts_with(BY_MOI))
}

/// The compose file. No Docker socket: moi writes every route into a file, so this Traefik asks
/// Docker nothing. No certificate resolver: moi gets the certificates and gives them to it. The
/// dashboard is for looking only, is not published, and gets a name at home like any app.
pub fn compose(network: &str) -> String {
    let mark = crate::network::MARK;
    format!(
        r#"{BY_MOI}
name: {CONTAINER}
services:
  traefik:
    image: {IMAGE}:{VERSION}
    container_name: {CONTAINER}
    restart: unless-stopped
    command:
      - --global.checknewversion=false
      - --global.sendanonymoususage=false
      - --entrypoints.web.address=:80
      - --entrypoints.websecure.address=:443
      - --entrypoints.traefik.address=:{DASHBOARD}
      - --providers.file.directory=/etc/traefik/dynamic
      - --providers.file.watch=true
      - --api.insecure=true
      - --ping=true
    healthcheck:
      test: ["CMD", "traefik", "healthcheck", "--ping"]
      interval: 30s
      timeout: 5s
      retries: 3
    ports:
      - "80:80"
      - "443:443"
    volumes:
      - ./dynamic:/etc/traefik/dynamic:ro
    networks:
      - shared
    labels:
      {mark}: "traefik"
networks:
  shared:
    name: {network}
    external: true
"#
    )
}

fn name_of(container: &Value) -> String {
    container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string()
}

/// Whether an image is a reverse proxy moi knows, whatever registry and tag it comes with.
fn is_proxy(image: &str) -> bool {
    let name = image.split('@').next().unwrap_or_default().rsplit('/').next().unwrap_or_default();
    matches!(name.split(':').next(), Some("traefik" | "nginx-proxy-manager"))
}

/// The container that publishes a port on this server.
fn publisher(containers: &[Value], port: u16) -> Option<String> {
    let port = port.to_string();
    containers.iter().find_map(|c| {
        let ports = c["NetworkSettings"]["Ports"].as_object()?;
        ports
            .iter()
            .filter(|(inside, _)| inside.ends_with("/tcp"))
            .any(|(_, at)| at.as_array().is_some_and(|at| at.iter().any(|at| at["HostPort"] == port.as_str())))
            .then(|| name_of(c))
    })
}

/// What keeps moi from installing its Traefik, known before anything is asked: a program on port 80 or
/// 443, a proxy that is there and stopped, or a directory that is somebody else's.
pub fn in_the_way(host: &dyn Host, docker: &Docker) -> Option<String> {
    let containers = docker.containers_inspect().unwrap_or_default();
    if let Some(stopped) = containers.iter().find(|c| {
        c["Config"]["Image"].as_str().is_some_and(is_proxy) && c["State"]["Running"] != true && name_of(c) != CONTAINER
    }) {
        let name = name_of(stopped);
        return Some(format!(
            "the reverse proxy {name} is on this server and does not run: `docker start {name}` starts it, and moi writes the names into it. Remove its container first if you want moi's Traefik instead"
        ));
    }
    let sockets = crate::sockets::listening(host);
    let held: Vec<String> = [80_u16, 443]
        .into_iter()
        .filter_map(|port| {
            if let Some(container) = publisher(&containers, port).filter(|name| name != CONTAINER) {
                return Some(format!("the container {container} has port {port}"));
            }
            let socket = sockets.iter().find(|s| s.protocol == "tcp" && s.port == port)?;
            // what publishes moi's own ports is Docker's proxy program
            if publisher(&containers, port).is_some() {
                return None;
            }
            let unit = socket.pid.and_then(|pid| crate::sockets::unit_of(host, pid));
            Some(match (&socket.process, unit) {
                (Some(process), Some(unit)) => format!("{process} ({unit}) has port {port}"),
                (Some(process), None) => format!("{process} has port {port}"),
                _ => format!("another program has port {port}"),
            })
        })
        .collect();
    if !held.is_empty() {
        return Some(format!(
            "a reverse proxy needs the ports 80 and 443 of this server, and {}: moi installs none beside it. Stop it, or give it another port, then `moi route proxy install`",
            held.join("; ")
        ));
    }
    let dir = Path::new(DIR);
    (!installed(host) && !host.read_dir(dir).unwrap_or_default().is_empty()).then(|| {
        format!(
            "{DIR} is there and holds something moi did not write: moi installs nothing over it. Move the directory away, then `moi route proxy install`"
        )
    })
}

/// Whether a reverse proxy runs here that moi knows, whoever made it.
pub fn found(host: &Arc<dyn Host>, docker: &Docker) -> bool {
    !super::find(host, docker).is_empty()
}

/// Whether the user said no to the question. The one function that reads it (docs/sources.md).
pub fn declined(db: &Db) -> bool {
    db.setting(DECLINED).is_some()
}

/// Whether the question waits for the user: Docker runs, no proxy does, nothing is in the way, and
/// it was not answered with no.
pub fn wanted(host: &Arc<dyn Host>, docker: &Docker, db: &Db) -> bool {
    docker.ping() && !found(host, docker) && !declined(db) && in_the_way(host.as_ref(), docker).is_none()
}

/// The question, with what there is now in it.
pub fn question(network: &str, ending: &str) -> Question {
    Question::yes_no(
        "A reverse proxy for this server",
        "Install Traefik?",
        "no app gets a name; each stays at this server's address and its port. moi does not ask again: `moi route proxy install` does.",
    )
    .now("no reverse proxy runs on this server, so no app can have a name like photos.home or photos.example.com.")
    .yes(format!(
        "moi installs Traefik ({IMAGE}:{VERSION}, the official image) with Docker Compose in {DIR}, on the network {network}, on the ports 80 and 443 of this server. moi writes every name into it, starts it at boot and keeps it up to date; its page, for looking only, is traefik.{ending} at home."
    ))
    .undo("`moi route proxy remove` takes it away again.")
}

/// Remember that the user wants none, so that nobody is asked twice.
pub fn decline(db: &Db) {
    db.set_setting(DECLINED, "1");
}

fn docker_compose(host: &dyn Host, args: &[&str]) -> Result<(), String> {
    let mut all = vec!["compose", "--project-directory", DIR];
    all.extend(args);
    let out = host
        .run(&Cmd::new("docker").args(all).timeout(UP_TIMEOUT))
        .map_err(|e| format!("cannot run docker compose: {e}"))?;
    if out.status == 0 {
        Ok(())
    } else {
        Err(format!("docker compose {} in {DIR} failed: {}", args.join(" "), out.stderr_str().trim()))
    }
}

/// Install Traefik on `network` and wait until it answers.
///
/// # Errors
/// What stands in the way, in words for the user. Nothing that was there is changed.
pub fn install(host: &Arc<dyn Host>, docker: &Docker, db: &Db, network: &str) -> Result<(), String> {
    if let Some(why) = in_the_way(host.as_ref(), docker) {
        return Err(why);
    }
    let dir = Path::new(DIR);
    let write = |path: &Path, text: &str| {
        host.write(path, text.as_bytes(), 0o644).map_err(|e| format!("cannot write {}: {e}", path.display()))
    };
    host.create_dir_all(&dir.join("dynamic"), 0o755).map_err(|e| format!("cannot create {DIR}: {e}"))?;
    write(&dir.join("compose.yaml"), &compose(network))?;
    crate::selinux::label_volume(host.as_ref(), dir, &[dir.to_path_buf()])
        .map_err(|e| format!("cannot label {DIR} for containers: {e}"))?;
    let task = crate::ui::current()
        .task("installing Traefik")
        .explain("Docker loads its image and starts it; it answers a few seconds later");
    let up = docker_compose(host.as_ref(), &["up", "-d", "--quiet-pull"]);
    if let Err(why) = up {
        task.end(false, &why);
        return Err(why);
    }
    db.unset_setting(DECLINED);
    talk::changed(
        host.as_ref(),
        Change::new(
            Place::Server,
            format!("the container {CONTAINER}"),
            "you said yes to installing Traefik: no reverse proxy ran here",
        )
        .before("none: no reverse proxy ran here")
        .after(format!(
            "running {IMAGE}:{VERSION} on the network {network}, on the ports 80 and 443, from {DIR}/compose.yaml"
        ))
        .undo("`moi route proxy remove`"),
    );
    // any answer is one: with no route yet it is 404
    let client = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(5));
    let started = host.monotonic();
    let mut last = String::from("nothing answers");
    while host.monotonic().saturating_sub(started) < READY {
        match client.send("GET", "http://127.0.0.1:80/", &[], None) {
            Ok(_) => {
                task.end(true, "");
                return Ok(());
            }
            Err(why) => last = why.to_string(),
        }
        host.sleep(Duration::from_secs(2));
    }
    let why = format!(
        "Traefik was started and does not answer on port 80 yet ({last}): `docker logs {CONTAINER}` says why; the names are written into it as soon as it does"
    );
    task.end(false, &why);
    Err(why)
}

/// Take moi's Traefik away: its containers and its directory, which moi wrote whole. The names stay
/// in moi's book, so that the next proxy gets them.
///
/// # Errors
/// Compose failing, or a file that cannot be removed.
pub fn remove(host: &dyn Host, db: &Db, why: &str) -> Result<(), String> {
    if !installed(host) {
        return Err(format!("moi installed no reverse proxy here ({DIR} is not moi's): nothing was removed"));
    }
    docker_compose(host, &["down", "--remove-orphans"])?;
    crate::init::remove_tree(host, Path::new(DIR)).map_err(|e| format!("cannot remove {DIR}: {e}"))?;
    db.unset_setting(BESIDE);
    db.unset_setting(RIVAL);
    talk::changed(
        host,
        Change::new(Place::Server, format!("the container {CONTAINER}"), why)
            .before(format!("running {IMAGE}:{VERSION}, with every name of moi's"))
            .after("gone, with its directory; moi remembers the names and writes them into the next proxy")
            .undo("`moi route proxy install`, which gets every name again"),
    );
    Ok(())
}

/// Another reverse proxy on this server beside moi's, running or not (Dokploy brings a Traefik of its
/// own, which cannot start while moi's has the ports), and not one the user let stand: only one can
/// have the ports 80 and 443, and which one carries the names is the user's to say.
pub fn rival(host: &dyn Host, docker: &Docker, db: &Db) -> Option<String> {
    if !installed(host) {
        return None;
    }
    let beside = db.setting(BESIDE);
    docker
        .containers_inspect()
        .ok()?
        .iter()
        .filter(|c| c["Config"]["Image"].as_str().is_some_and(is_proxy))
        .map(name_of)
        .find(|name| name != CONTAINER && beside.as_ref() != Some(name))
}

/// Look for it, and keep what was found for the screen (the daemon's job `routes`).
pub fn look(host: &dyn Host, docker: &Docker, db: &Db) -> Option<String> {
    let found = rival(host, docker, db);
    match &found {
        Some(name) => db.set_setting(RIVAL, name),
        None => db.unset_setting(RIVAL),
    }
    found
}

/// What the last [`look`] found.
pub fn standing(db: &Db) -> Option<String> {
    db.setting(RIVAL)
}

/// Ask which of the two carries the names, and do it (`moi doctor`). Returns what was done, in lines.
pub fn settle(cx: &Cx<'_>, docker: &Docker) -> Vec<String> {
    let host = cx.host.as_ref();
    let Some(other) = rival(host, docker, cx.db) else { return Vec::new() };
    if !host.at_terminal() {
        return vec![format!(
            "another reverse proxy, {other}, is on this server beside moi's Traefik: `moi doctor` at a terminal asks which of them carries the names"
        )];
    }
    let question = Question::yes_no(
        format!("Two reverse proxies: moi's Traefik and {other}"),
        format!("Let {other} carry the names?"),
        format!("moi's Traefik keeps the ports and the names, and moi does not ask about {other} again. {other} cannot use the ports 80 and 443."),
    )
    .now(format!("moi's Traefik has the ports 80 and 443 of this server and answers every name. {other} came later."))
    .yes(format!(
        "moi takes its Traefik away, starts {other}, and writes every name into it. The names do not answer for the seconds in between."
    ))
    .undo("`moi route proxy install` asks for moi's own again, once the other has gone.");
    match talk::ask_yes_no(host, &question, false) {
        Some(true) => {}
        Some(false) => {
            cx.db.set_setting(BESIDE, &other);
            cx.db.unset_setting(RIVAL);
            return vec![format!("moi's Traefik keeps the names; {other} stays as it is.")];
        }
        None => return Vec::new(),
    }
    if let Err(why) = remove(host, cx.db, &format!("you said that {other} carries the names")) {
        return vec![why];
    }
    let started = host.run(&Cmd::new("docker").args(["start", other.as_str()]).timeout(UP_TIMEOUT));
    match started {
        Ok(out) if out.status == 0 => {}
        Ok(out) => {
            return vec![format!(
                "moi's Traefik is gone and {other} did not start ({}): start it the way it was installed; moi writes the names into it within five minutes of that",
                out.stderr_str().trim()
            )];
        }
        Err(why) => return vec![format!("moi's Traefik is gone and {other} was not started: {why}")],
    }
    let kept = crate::routes::lan::keep(cx, docker, true);
    let mut lines = vec![format!("{other} carries the names now.")];
    lines.extend(kept.stopped.map(|why| format!("The names are not in it yet: {why}")));
    lines.extend(kept.problems);
    lines
}
