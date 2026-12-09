//! SELinux labels for what moi writes: every file, link and directory moi creates outside its own
//! directories gets the label its place should have, here, in the one place that writes files
//! (ARCHITECTURE.md § Firewalls, SELinux and other systems, SELinux).
//!
//! A file written beside its target and renamed over it has the label of a new file in that
//! directory, not the one the policy gives that path, and a service that may not read it fails with
//! a message that names no label. `restorecon` asks the policy for the path and sets what it says;
//! it leaves alone the types the policy calls customizable (a container's volume).

use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::Duration;

use super::{Cmd, Host};

/// Where the kernel says that SELinux is on.
pub(crate) const ENFORCE: &str = "/sys/fs/selinux/enforce";

/// moi's own directories, and the kernel's: a new file there has the right label by being there.
const OWN: [&str; 7] = ["/etc/moi", "/var/lib/moi", "/run", "/tmp", "/proc", "/sys", "/dev"];

/// Directories a host was told are moi's own (a state directory somewhere else).
#[derive(Debug, Default)]
pub(crate) struct Own(Mutex<Vec<PathBuf>>);

impl Own {
    pub(crate) fn add(&self, dir: &Path) {
        let mut dirs = self.0.lock().unwrap_or_else(PoisonError::into_inner);
        if !dirs.iter().any(|known| known == dir) {
            dirs.push(dir.to_path_buf());
        }
    }

    fn has(&self, path: &Path) -> bool {
        OWN.iter().any(|dir| path.starts_with(dir))
            || self.0.lock().unwrap_or_else(PoisonError::into_inner).iter().any(|dir| path.starts_with(dir))
    }
}

/// Whether a write to `path` is followed by a label: SELinux is on, and the place is not moi's own.
pub(crate) fn wanted(host: &dyn Host, own: &Own, path: &Path) -> bool {
    !own.has(path) && host.exists(Path::new(ENFORCE))
}

/// The highest directory on the way to `path` that is not there yet: what a `create_dir_all` makes.
pub(crate) fn first_missing(host: &dyn Host, path: &Path) -> Option<PathBuf> {
    let mut missing = None;
    let mut current = Some(path);
    while let Some(dir) = current.filter(|dir| !host.exists(dir)) {
        missing = Some(dir.to_path_buf());
        current = dir.parent();
    }
    missing
}

/// Give `path` (with `below`: and everything under it) the label the policy has for it. A failure is
/// not the write's failure: without the tool, or on a path the policy does not know, the file keeps
/// the label of its directory, as before.
pub(crate) fn put(host: &dyn Host, path: &Path, below: bool) {
    let mut cmd = Cmd::new("restorecon");
    if below {
        cmd = cmd.arg("-R");
    }
    let _ = host.run(&cmd.arg(path.to_string_lossy()).timeout(Duration::from_secs(60)));
}
