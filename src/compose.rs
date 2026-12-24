//! Starting a Compose project of moi's own for the first time: its images come from a registry, and a
//! registry has bad moments.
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
    let mut waits = WAITS.iter();
    loop {
        let out = host.run(&up).map_err(|e| format!("cannot run docker compose: {e}"))?;
        if out.status == 0 {
            return Ok(());
        }
        match waits.next() {
            Some(wait) if lacks_an_image(host, dir) => host.sleep(*wait),
            _ => return Err(format!("docker compose up in {dir} failed: {}", out.stderr_str().trim())),
        }
    }
}

/// Whether an image the project names is not here. What cannot be asked is not a reason to try again.
fn lacks_an_image(host: &dyn Host, dir: &str) -> bool {
    let asked =
        |args: &[&str]| host.run(&Cmd::new("docker").args(args.iter().copied()).timeout(Duration::from_secs(60)));
    let Ok(named) = asked(&["compose", "--project-directory", dir, "config", "--images"]) else { return false };
    named.status == 0
        && named
            .stdout_str()
            .lines()
            .map(str::trim)
            .filter(|image| !image.is_empty())
            .any(|image| asked(&["image", "inspect", "--format", "{{.Id}}", image]).is_ok_and(|out| out.status != 0))
}
