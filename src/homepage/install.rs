//! moi's own Homepage: installed where none runs, as a compose project of two pinned images on the
//! shared network, from the first configuration ([`super::first`]). A Homepage that is there is used
//! where it is and never comes through here.
//!
//! Spec: ARCHITECTURE.md § Homepage cards.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use super::first::{CONTAINER, DIR, First, MADE, first};
use crate::docker::Docker;
use crate::host::{Cmd, FileKind, Host};
use crate::net::Client;

/// The port Homepage listens on inside its container.
pub const PORT: u16 = 3000;

/// How long pulling the two images and starting the containers may take.
const UP_TIMEOUT: Duration = Duration::from_secs(900);
/// How long Homepage may take to answer after its container started (it builds its pages first).
const READY: Duration = Duration::from_secs(120);

fn compose_file() -> PathBuf {
    Path::new(DIR).join("compose.yaml")
}

/// Whether the compose project in [`DIR`] is the one moi wrote: by the first line of its compose
/// file, which is moi's mark on it.
pub fn installed(host: &dyn Host) -> bool {
    host.read_to_string(&compose_file()).is_ok_and(|text| text.starts_with(MADE))
}

fn compose(host: &dyn Host, args: &[&str]) -> Result<(), String> {
    let cmd =
        Cmd::new("docker").args(["compose", "--project-directory", DIR]).args(args.iter().copied()).timeout(UP_TIMEOUT);
    let out = host.run(&cmd).map_err(|e| format!("cannot run docker compose: {e}"))?;
    if out.status != 0 {
        return Err(format!("docker compose {} in {DIR} failed: {}", args.join(" "), out.stderr_str().trim()));
    }
    Ok(())
}

/// The variable of moi's compose file that moi keeps: the names Homepage answers to.
const ALLOWED: &str = "HOMEPAGE_ALLOWED_HOSTS:";

/// The names moi gives its own Homepage, from the book of names: the one at home first (it is the
/// name the look at the names asks Homepage under), then the public ones.
pub fn names(book: &crate::routes::Book) -> Vec<String> {
    let mut found: Vec<(bool, String)> =
        book.names.iter().filter(|e| e.container == CONTAINER).map(|e| (e.public, e.name.clone())).collect();
    found.sort();
    found.dedup();
    found.into_iter().map(|(_, name)| name).collect()
}

/// Keep the one line of moi's compose file that moi goes on keeping: `HOMEPAGE_ALLOWED_HOSTS`, the
/// names moi gives this Homepage, and nothing else. Homepage refuses a request under any other name
/// (its guard against DNS rebinding), so the line follows the names: changed, the file is written
/// and Homepage made again with it. The change is recorded (`crate::talk`), so there is nothing
/// left to say: always `Ok(None)` (the return stays for the callers that print what is left).
///
/// A Homepage moi did not install keeps its own setting: nothing is read or written there. A
/// compose file of moi's whose owner took the line out is left as it is.
///
/// # Errors
/// The file that cannot be written, or Compose failing; the file then holds the new names, and the
/// next look starts Homepage with them.
pub fn allow(host: &dyn Host, names: &[String]) -> Result<Option<String>, String> {
    if !installed(host) {
        return Ok(None);
    }
    let path = compose_file();
    let text = host.read_to_string(&path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let value = super::first::quoted(&names.join(","));
    let mut was = None;
    let lines: Vec<String> = text
        .split_inclusive('\n')
        .map(|line| {
            let body = line.trim_start();
            if !body.starts_with(ALLOWED) {
                return line.to_string();
            }
            let indent = &line[..line.len() - body.len()];
            let end = if line.ends_with('\n') { "\n" } else { "" };
            let new = format!("{indent}{ALLOWED} {value}{end}");
            if new != line {
                was = Some(body[ALLOWED.len()..].trim().trim_matches('"').to_string());
            }
            new
        })
        .collect();
    let Some(was) = was else { return Ok(None) };
    host.write(&path, lines.concat().as_bytes(), 0o644).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    compose(host, &["up", "-d", CONTAINER])?;
    let words = |list: &str| {
        if list.is_empty() { "no name but localhost".to_string() } else { list.replace(',', ", ") }
    };
    crate::talk::changed(
        host,
        crate::talk::Change::new(
            crate::talk::Place::Homepage,
            format!("the names Homepage answers to (HOMEPAGE_ALLOWED_HOSTS in {})", path.display()),
            "Homepage refuses to open under a name it was not given, and its names changed",
        )
        .before(words(&was))
        .after(format!("{}; Homepage started again with them", words(&names.join(","))))
        .undo("none needed: the line follows Homepage's names (`moi route list`), and moi keeps it so"),
    );
    Ok(None)
}

/// Where the container answers, on the shared network.
fn address(docker: &Docker, network: Option<&str>) -> Option<String> {
    let inspected = docker.container(CONTAINER).ok()?;
    let networks = inspected["NetworkSettings"]["Networks"].as_object()?;
    let ip = |net: &serde_json::Value| net["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(str::to_string);
    let found = network.and_then(|name| networks.get(name)).and_then(ip).or_else(|| networks.values().find_map(ip))?;
    Some(format!("http://{found}:{PORT}"))
}

/// Install moi's own Homepage and wait until it answers.
///
/// A project of moi's that is there already (stopped, or taken down by hand) is started as it is:
/// its configuration has been the owner's since the day it was written, and is not written again.
///
/// # Errors
/// What stands in the way, in words for the owner: a directory that holds something moi did not
/// write, Compose failing, or a Homepage that does not answer in time. Nothing that was there is
/// changed.
pub fn install(host: &Arc<dyn Host>, docker: &Docker, from: &First) -> Result<(), String> {
    let dir = Path::new(DIR);
    if !installed(host.as_ref()) {
        if !host.read_dir(dir).unwrap_or_default().is_empty() {
            return Err(format!(
                "{DIR} is there and holds files moi did not write, so moi installs nothing over them. Start the Homepage they belong to, or move the directory away; then `sudo moi init homepage`"
            ));
        }
        for (path, text) in first(from) {
            let file = dir.join(path);
            if let Some(parent) = file.parent() {
                host.create_dir_all(parent, 0o755).map_err(|e| format!("cannot create {}: {e}", parent.display()))?;
            }
            host.write(&file, text.as_bytes(), 0o644).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
        }
    }
    compose(host.as_ref(), &["up", "-d", "--quiet-pull"])?;
    let started = host.monotonic();
    let mut last = String::from("its container has no address yet");
    let client = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(5));
    while host.monotonic().saturating_sub(started) < READY {
        if let Some(url) = address(docker, from.network.as_deref()) {
            // Homepage answers any name only as `localhost:<its port>`; under the container's
            // address it refuses with 400
            let local = format!("localhost:{PORT}");
            match client.send_as("GET", &format!("{url}/api/healthcheck"), Some(&local), &[], None) {
                Ok(answer) if (200..300).contains(&answer.status) => return Ok(()),
                Ok(answer) => last = format!("it answers {}", answer.status),
                Err(e) => last = e.to_string(),
            }
        }
        host.sleep(Duration::from_secs(3));
    }
    Err(format!(
        "Homepage was started and does not answer yet ({last}): `sudo moi init homepage` goes on from here once it does"
    ))
}

/// Take moi's own Homepage away: its containers, and its directory into `keep`, because the
/// configuration in it has been the owner's to edit. Returns what was done, in words.
///
/// # Errors
/// Compose failing, or a file that cannot be moved; what was moved until then stays in `keep`.
pub fn remove(host: &dyn Host, keep: &Path) -> Result<Vec<String>, String> {
    if !installed(host) {
        return Err(format!("{DIR} is not a Homepage moi installed: nothing was removed"));
    }
    compose(host, &["down", "--remove-orphans"])?;
    let mut done = vec![format!("stopped and removed the containers of {DIR}")];
    move_tree(host, Path::new(DIR), keep)?;
    done.push(format!("moved {DIR} to {}", keep.display()));
    Ok(done)
}

/// Move a directory with everything in it: copy, then delete. Through [`Host`], which has no rename
/// across directories; the trees here are a handful of small text files.
fn move_tree(host: &dyn Host, from: &Path, to: &Path) -> Result<(), String> {
    host.create_dir_all(to, 0o700).map_err(|e| format!("cannot create {}: {e}", to.display()))?;
    for name in host.read_dir(from).map_err(|e| format!("cannot read {}: {e}", from.display()))? {
        let (source, target) = (from.join(&name), to.join(&name));
        let meta = host.metadata(&source).map_err(|e| format!("cannot read {}: {e}", source.display()))?;
        if meta.kind == FileKind::Dir {
            move_tree(host, &source, &target)?;
        } else {
            let data = host.read(&source).map_err(|e| format!("cannot read {}: {e}", source.display()))?;
            host.write(&target, &data, 0o600).map_err(|e| format!("cannot write {}: {e}", target.display()))?;
            host.remove_file(&source).map_err(|e| format!("cannot remove {}: {e}", source.display()))?;
        }
    }
    host.remove_dir(from).map_err(|e| format!("cannot remove {}: {e}", from.display()))
}
