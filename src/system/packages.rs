//! The package manager, as far as moi uses one: one small interface that apt, dnf, pacman and zypper
//! implement (ARCHITECTURE.md § The system, Package managers).
//!
//! Reading never leaves a trace: what is installed, what the owner chose and which files packages own
//! come from the managers' own state files. Only the methods that say so run the manager.

use std::collections::BTreeSet;
use std::fmt;
use std::path::{Path, PathBuf};

use md5::{Digest, Md5};
use rusqlite::{Connection, OpenFlags};
use sha2::{Sha256, Sha512};

use super::Family;
use crate::host::{Cmd, FileKind, Host};

/// Where a manager's state is read from, and where a copy may be put when a file cannot be read in
/// place without changing it (a database with changes not yet written into it).
#[derive(Debug, Clone, Copy)]
pub struct Read<'a> {
    pub host: &'a dyn Host,
    /// A directory of moi's own. Without one such a database is read as it is on disk.
    pub scratch: Option<&'a Path>,
}

/// An installed package.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Package {
    pub name: String,
    pub version: String,
    /// The owner asked for it; it did not come along as a dependency.
    pub chosen: bool,
}

/// The repositories' files and keys, as `moi restore` puts them back.
#[derive(Debug, Clone, Copy, Default)]
pub struct Repositories {
    /// Put back as they were (what was there is kept as `*.pre-moi`).
    pub replace: &'static [&'static str],
    /// Only what this machine does not have: the system's own files stay.
    pub add: &'static [&'static str],
    /// Put back only on the same release of the same system.
    pub same_release: &'static [&'static str],
}

/// What moi asks of a package manager.
pub trait PackageManager: fmt::Debug + Send + Sync {
    fn family(&self) -> Family;

    /// The program that installs (`apt-get`, `dnf`, `pacman`, `zypper`).
    fn program(&self) -> &'static str;

    /// Install these packages without questions.
    fn install(&self, packages: &[&str]) -> Cmd;

    /// Fetch the repositories' lists before installing, where that is safe by itself. pacman has none:
    /// new lists without an upgrade leave a system that may not boot, and moi never upgrades a system.
    fn refresh(&self) -> Option<Cmd> {
        None
    }

    /// What to tell the owner when an installation failed for a reason that is theirs to settle.
    fn when_install_fails(&self) -> Option<&'static str> {
        None
    }

    /// Every installed package, sorted by name. `None` when the manager's state cannot be read.
    fn installed(&self, cx: &Read<'_>) -> Option<Vec<Package>>;

    /// Packages held at their version, sorted.
    fn held(&self, host: &dyn Host) -> Vec<String>;

    /// Hold these packages at the version installed. `None` where a hold is a line in a configuration
    /// file, which comes back with that file.
    fn hold(&self, packages: &[&str]) -> Option<Cmd>;

    /// Which of these names the repositories have. Runs the manager. `None` when it cannot tell, and in
    /// a dry run (`quiet`) where asking would write the manager's caches.
    fn available(&self, host: &dyn Host, names: &BTreeSet<String>, quiet: bool) -> Option<BTreeSet<String>>;

    /// The files packages own, among those `want` (asked with the path as [`Aliases`] writes it), and
    /// every configuration file with the checksum its package shipped. `None` when it is not known.
    fn owned(&self, cx: &Read<'_>, aliases: Aliases, want: &dyn Fn(&str) -> bool) -> Option<Owned>;

    fn repositories(&self) -> Repositories;

    /// A package that belongs to the machine, not to the server's setup (kernel, boot loader,
    /// microcode): never installed from a list.
    fn of_the_machine(&self, name: &str) -> bool;

    /// The updates that wait, where the system has already counted them into a file. Nothing is asked.
    fn updates_counted(&self, _host: &dyn Host) -> Option<usize> {
        None
    }

    /// The updates that wait according to the package lists as they are on the machine: asked of the
    /// package manager, which is never told to fetch new lists for it. `None` when it cannot say (no
    /// lists yet). It costs a command, so the daily job asks, not the screen.
    /// The packages that came along with others and that nothing needs any more, as the manager itself
    /// says; it is only asked. `None` when it could not be asked.
    fn unneeded(&self, _host: &dyn Host) -> Option<Vec<String>> {
        None
    }

    /// The command that removes these packages (`moi undo` of an install of moi's).
    fn remove(&self, packages: &[&str]) -> Cmd;

    /// The command that removes them, after a yes in `moi clean`.
    fn remove_unneeded(&self, _packages: &[String]) -> Option<Cmd> {
        None
    }

    fn updates_asked(&self, _host: &dyn Host) -> Option<usize> {
        None
    }
}

/// Directories that are links on this system (`/bin` → `usr/bin` where `/usr` is merged, `/usr/sbin` →
/// `bin` on Fedora): a package may name a file through the link and the file be found through the
/// directory, or the other way round.
#[derive(Debug, Clone, Default)]
pub struct Aliases(Vec<(String, String)>);

/// Join a link's target to the directory the link is in, without `.` and `..`.
fn follow(link: &Path, target: &Path) -> String {
    let joined: PathBuf =
        if target.is_absolute() { target.to_path_buf() } else { link.parent().unwrap_or(Path::new("/")).join(target) };
    let mut parts: Vec<&str> = Vec::new();
    for part in joined.to_str().unwrap_or_default().split('/') {
        match part {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            part => parts.push(part),
        }
    }
    format!("/{}", parts.join("/"))
}

impl Aliases {
    pub fn read(host: &dyn Host) -> Self {
        let mut out = Vec::new();
        for dir in ["/bin", "/sbin", "/lib", "/lib32", "/lib64", "/libx32", "/usr/sbin", "/usr/lib64", "/var/run"] {
            let path = Path::new(dir);
            if host.symlink_metadata(path).is_ok_and(|m| m.kind == FileKind::Symlink)
                && let Ok(target) = host.read_link(path)
            {
                out.push((dir.to_string(), follow(path, &target)));
            }
        }
        Self(out)
    }

    /// The path with the linked directories replaced by where they lead.
    pub fn apply(&self, path: &str) -> String {
        let mut path = path.to_string();
        // `/sbin` → `/usr/sbin` → `/usr/bin`: a few rounds, never a loop
        for _ in 0..4 {
            let Some((from, to)) = self.0.iter().find(|(from, _)| {
                path.strip_prefix(from.as_str()).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
            }) else {
                break;
            };
            path = format!("{to}{}", &path[from.len()..]);
        }
        path
    }

    /// The path with every directory on the way that is a link followed. `None` when one of them
    /// cannot be followed: where the file really is, is then in doubt.
    pub fn resolve(&self, host: &dyn Host, path: &str) -> Option<String> {
        let mut path = self.apply(path);
        'again: for _ in 0..16 {
            let mut at = String::new();
            let parts: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).collect();
            // the directories on the way, not the file itself: a link is a file a package may own
            for (index, part) in parts.iter().enumerate().take(parts.len().saturating_sub(1)) {
                at.push('/');
                at.push_str(part);
                match host.symlink_metadata(Path::new(&at)) {
                    Ok(meta) if meta.kind == FileKind::Symlink => {
                        let target = host.read_link(Path::new(&at)).ok()?;
                        let rest = parts[index + 1..].join("/");
                        path = self.apply(&format!("{}/{rest}", follow(Path::new(&at), &target).trim_end_matches('/')));
                        continue 'again;
                    }
                    Ok(_) => {}
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Some(path),
                    Err(_) => return None,
                }
            }
            return Some(path);
        }
        None
    }
}

/// How a configuration file's checksum was made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algo {
    Md5,
    Sha256,
    Sha512,
}

/// A configuration file a package shipped.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Conffile {
    pub path: String,
    pub digest: String,
    pub algo: Algo,
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Conffile {
    /// Whether this content is not what the package shipped.
    pub fn differs(&self, data: &[u8]) -> bool {
        let actual = match self.algo {
            Algo::Md5 => hex(&Md5::digest(data)),
            Algo::Sha256 => hex(&Sha256::digest(data)),
            Algo::Sha512 => hex(&Sha512::digest(data)),
        };
        !actual.eq_ignore_ascii_case(&self.digest)
    }
}

/// What the packages of this system own.
#[derive(Debug, Clone, Default)]
pub struct Owned {
    aliases: Aliases,
    files: BTreeSet<String>,
    pub conffiles: Vec<Conffile>,
}

impl Owned {
    pub fn new(aliases: Aliases) -> Self {
        Self { aliases, ..Self::default() }
    }

    /// Record a path a package owns, if it is wanted.
    pub fn add(&mut self, path: &str, want: &dyn Fn(&str) -> bool) {
        let path = self.aliases.apply(path.trim_end_matches('/'));
        if want(&path) {
            self.files.insert(path);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.files.is_empty()
    }

    /// Whether a package owns something below this directory.
    pub fn owns_below(&self, dir: &str) -> bool {
        let dir = format!("{}/", self.aliases.apply(dir.trim_end_matches('/')));
        self.files.range(dir.clone()..).next().is_some_and(|path| path.starts_with(&dir))
    }

    /// Whether a package owns this path. In doubt (a directory on the way is a link that cannot be
    /// followed) the answer is yes: a file of the system's must never look like nobody's.
    pub fn owns(&self, host: &dyn Host, path: &str) -> bool {
        if self.files.contains(&self.aliases.apply(path)) {
            return true;
        }
        match self.aliases.resolve(host, path) {
            Some(real) => self.files.contains(&real),
            None => true,
        }
    }
}

/// Whether a path is nobody's: no package owns it. **When ownership is unknown or in doubt, it counts
/// as the system's** — this is what decides whether moi may ever call a file custom, or offer to
/// remove it.
pub fn nobodys(owned: Option<&Owned>, host: &dyn Host, path: &str) -> bool {
    owned.is_some_and(|owned| !owned.owns(host, path))
}

/// Where the daily job keeps the number of updates it was told ([`PackageManager::updates_asked`]),
/// for the screen (the `settings` table).
pub const UPDATES: &str = "system.updates";

/// The output of a command that only asks, whatever its exit code: some say "there are updates" with
/// one. `None` when it could not run or took too long.
pub(super) fn answer(host: &dyn Host, cmd: Cmd) -> Option<crate::host::CmdOutput> {
    host.run(&cmd.timeout(std::time::Duration::from_secs(60))).ok().filter(|out| !out.timed_out)
}

/// Run a command that only asks. `None` unless it succeeds.
pub(super) fn query(host: &dyn Host, cmd: Cmd) -> Option<String> {
    let out = host.run(&cmd.timeout(std::time::Duration::from_secs(120))).ok()?;
    out.success().then(|| out.stdout_str().into_owned())
}

/// `key: value` of one stanza of a Debian-style control file (also zypper's locks).
pub(super) fn field<'a>(stanza: &'a str, key: &str) -> &'a str {
    stanza.lines().find_map(|l| l.strip_prefix(key).and_then(|rest| rest.strip_prefix(": "))).unwrap_or_default()
}

/// Open an SQLite database of the package manager's without changing anything next to it, and ask it
/// something. A database at rest is opened as an immutable file, so that not even its `-shm` file is
/// touched. One with changes still in its `-wal` file cannot be read that way: it is copied into
/// `scratch` and read there.
pub(super) fn with_sqlite<T>(cx: &Read<'_>, path: &Path, ask: impl FnOnce(&Connection) -> Option<T>) -> Option<T> {
    let host = cx.host;
    let wal = PathBuf::from(format!("{}-wal", path.display()));
    let pending = host.metadata(&wal).is_ok_and(|m| m.size > 0);
    if let (true, Some(scratch)) = (pending, cx.scratch) {
        // a directory of this reader's own: collectors run side by side
        let unique: String = host.random_bytes(6).ok()?.iter().map(|b| format!("{b:02x}")).collect();
        let dir = scratch.join(unique);
        let name = path.file_name()?.to_str()?;
        let copies = [dir.join(name), dir.join(format!("{name}-wal")), dir.join(format!("{name}-shm"))];
        host.create_dir_all(&dir, 0o700).ok()?;
        let copied = host
            .read(path)
            .and_then(|data| host.write(&copies[0], &data, 0o600))
            .and_then(|()| host.read(&wal))
            .and_then(|data| host.write(&copies[1], &data, 0o600));
        let answer = copied.ok().and_then(|()| {
            let conn = Connection::open(host.real_path(&copies[0]).ok()?).ok()?;
            ask(&conn)
        });
        for file in &copies {
            let _ = host.remove_file(file);
        }
        let _ = host.remove_dir(&dir);
        let _ = host.remove_dir(scratch);
        return answer;
    }
    let real = host.real_path(path).ok()?;
    let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI | OpenFlags::SQLITE_OPEN_NO_MUTEX;
    let conn = Connection::open_with_flags(format!("file:{}?mode=ro&immutable=1", real.display()), flags).ok()?;
    ask(&conn)
}
