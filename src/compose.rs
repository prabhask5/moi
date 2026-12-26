//! Starting a Compose project for the first time on a server, one of moi's own or one that a rebuild
//! brings back: its images come from a registry, and a registry has bad moments.
//!
//! Spec: ARCHITECTURE.md § Init (An app moi installs).

use std::time::Duration;

use crate::host::{Cmd, Host};

/// How long moi waits before each further try to download an image.
const WAITS: [Duration; 2] = [Duration::from_secs(10), Duration::from_secs(30)];

/// `docker compose up -d` in `dir`. When it fails and an image of the project is not on this server,
/// the download is what failed: it is tried again, twice. Anything else is said at once.
///
/// # Errors
/// What Compose said, trimmed, or that it cannot be run.
pub fn up(host: &dyn Host, dir: &str, timeout: Duration) -> Result<(), String> {
    let up =
        Cmd::new("docker").args(["compose", "--project-directory", dir, "up", "-d", "--quiet-pull"]).timeout(timeout);
    tried(host, &["--project-directory", dir], || {
        let out = host.run(&up).map_err(|e| format!("cannot run docker compose: {e}"))?;
        if out.status == 0 {
            return Ok(());
        }
        Err(format!("docker compose up in {dir} failed: {}", out.stderr_str().trim()))
    })
}

/// `start` the project that `project` names (Compose's own flags for it), and again after a wait, twice,
/// as long as it fails and an image of the project is not on this server.
///
/// # Errors
/// What the last try said.
pub fn tried<E>(host: &dyn Host, project: &[&str], mut start: impl FnMut() -> Result<(), E>) -> Result<(), E> {
    let mut waits = WAITS.iter();
    loop {
        let Err(why) = start() else { return Ok(()) };
        match waits.next() {
            Some(wait) if lacks_an_image(host, project) => host.sleep(*wait),
            _ => return Err(why),
        }
    }
}

/// Whether an image the project names is not here. What cannot be asked is not a reason to try again.
pub fn lacks_an_image(host: &dyn Host, project: &[&str]) -> bool {
    let asked =
        |args: &[&str]| host.run(&Cmd::new("docker").args(args.iter().copied()).timeout(Duration::from_secs(60)));
    let named: Vec<&str> =
        std::iter::once("compose").chain(project.iter().copied()).chain(["config", "--images"]).collect();
    let Ok(named) = asked(&named) else { return false };
    named.status == 0
        && named
            .stdout_str()
            .lines()
            .map(str::trim)
            .filter(|image| !image.is_empty())
            .any(|image| asked(&["image", "inspect", "--format", "{{.Id}}", image]).is_ok_and(|out| out.status != 0))
}
