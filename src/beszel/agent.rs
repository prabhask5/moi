//! Beszel's agent for the server itself: a pinned program as `moi-metrics-agent.service`, under a user
//! of its own, listening on a socket in the folder the hub shares with the server and nowhere else
//! (ARCHITECTURE.md § Beszel (The agent on the server)). A host service, not a container: it reads the
//! machine's own disks, sensors and units, which a container sees only through mounts.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::host::{Cmd, Host};
use crate::pinned::Pinned;
use crate::talk::{Change, Place, changed};

/// Beszel's release archive of the agent, as published on GitHub with its checksums.
pub const PROGRAM: Pinned = Pinned {
    name: "beszel-agent",
    version: super::install::VERSION,
    url: "https://github.com/henrygd/beszel/releases/download/v{version}/beszel-agent_linux_{cpu}.tar.gz",
    builds: &[
        ("x86_64", "amd64", "0359a4c3b9d800ba865b2be4081c7f0df8ba29a8c5c0ac76e72f490f28496909"),
        ("aarch64", "arm64", "4f5dcea27c3f9e2ba30218e7d7039f4df548ded1c470df9eefe00975722aad13"),
    ],
    member: Some("beszel-agent"),
};
pub const SERVICE: &str = "moi-metrics-agent.service";
pub const UNIT: &str = "/etc/systemd/system/moi-metrics-agent.service";
/// The user the agent runs as.
pub const USER: &str = "moi-metrics";
/// What the user's comment field says: how a user of that name is known as moi's.
const USER_MARK: &str = "moi's metrics agent";
/// The socket the hub reaches the server's agent at, in the shared folder.
pub const SOCKET: &str = "moi-server.sock";
/// At most this many other file systems are named to the agent.
const MOST_DRIVES: usize = 16;

/// File systems that are a disk of their own (the snapshot's list knows more kinds; these are the
/// ones a drive somebody plugs in or builds a pool of comes with).
const DISK_KINDS: [&str; 9] = ["ext4", "ext3", "ext2", "xfs", "btrfs", "f2fs", "ntfs3", "exfat", "bcachefs"];

/// The drives besides the root disk, by where they are mounted, for the agent's `EXTRA_FILESYSTEMS`:
/// Beszel shows only the root disk by itself. One entry for each device, and nothing of Docker's, of
/// the boot loader's or of a snap.
pub fn drives(host: &dyn Host) -> Vec<String> {
    let mounts = crate::snapshot::mounts(host);
    let root = mounts.iter().find(|m| m.target == "/").map(|m| m.source.clone());
    let mut seen: Vec<&str> = Vec::new();
    let mut out = Vec::new();
    for mount in &mounts {
        let target = mount.target.as_str();
        let skip = !mount.source.starts_with("/dev/")
            || mount.source.starts_with("/dev/loop")
            || Some(&mount.source) == root.as_ref()
            || !DISK_KINDS.contains(&mount.fstype.as_str())
            || ["/boot", "/efi", "/var/lib/docker", "/var/lib/containers", "/snap", "/run", "/sysroot"]
                .iter()
                .any(|at| target == *at || target.starts_with(&format!("{at}/")))
            // the agent's list is split at commas, and a unit's line at spaces
            || target.contains([',', ' ', '"', '%', '\\'])
            || seen.contains(&mount.source.as_str());
        if !skip {
            seen.push(&mount.source);
            out.push(target.to_string());
        }
    }
    out.sort();
    out.truncate(MOST_DRIVES);
    out
}

/// Whether a line is a public key as a hub gives it, and safe inside a unit's quotes.
pub fn is_key(key: &str) -> bool {
    let mut words = key.split(' ');
    matches!(
        (words.next(), words.next(), words.next()),
        (Some("ssh-ed25519"), Some(blob), None)
            if blob.len() > 40 && blob.bytes().all(|b| b.is_ascii_alphanumeric() || b"+/=".contains(&b))
    )
}

/// The unit. What it sets, and why:
///
/// - `LISTEN`: the socket and nothing else, so there is no port and no firewall rule.
/// - `SMART_DEVICES=` (set, and empty): Beszel's switch for "no SMART at all". Unset, the agent runs
///   `smartctl` and wakes a sleeping disk for its first reading.
/// - `DISK_USAGE_CACHE=15m`: the other file systems are asked how full they are at most that often.
/// - `DOCKER_IMAGE_CHECK=false`, `PACKAGE_UPDATES_INTERVAL=0`: the agent asks no registry which images
///   moved on and runs no package manager; moi's screen says what waits.
/// - No `HUB_URL` and no `TOKEN`: the agent dials nobody. It has no updater that runs by itself, and
///   `ProtectSystem=strict` keeps `beszel-agent update` from replacing the pinned program.
pub fn unit(program: &Path, socket: &Path, key: &str, groups: &[&str], drives: &[String]) -> String {
    let dir = socket.parent().unwrap_or(Path::new("/")).display();
    let extra =
        if drives.is_empty() { String::new() } else { format!("Environment=EXTRA_FILESYSTEMS={}\n", drives.join(",")) };
    let groups = if groups.is_empty() { String::new() } else { format!("SupplementaryGroups={}\n", groups.join(" ")) };
    format!(
        "# Written by moi (`moi init`, the group Beszel); it goes when Beszel is turned off there.\n\
         [Unit]\n\
         Description=Beszel's agent for this server (moi)\n\
         After=network.target docker.service\n\
         \n\
         [Service]\n\
         ExecStart={program}\n\
         User={USER}\n\
         {groups}\
         Environment=LISTEN={socket}\n\
         Environment=\"KEY={key}\"\n\
         Environment=SMART_DEVICES=\n\
         Environment=DISK_USAGE_CACHE=15m\n\
         Environment=DOCKER_IMAGE_CHECK=false\n\
         Environment=PACKAGE_UPDATES_INTERVAL=0\n\
         {extra}\
         Environment=DATA_DIR=/var/lib/moi-metrics-agent\n\
         StateDirectory=moi-metrics-agent\n\
         StateDirectoryMode=0700\n\
         UMask=0111\n\
         Restart=always\n\
         RestartSec=5\n\
         NoNewPrivileges=yes\n\
         ProtectSystem=strict\n\
         ReadWritePaths={dir}\n\
         ProtectHome=read-only\n\
         PrivateTmp=yes\n\
         \n\
         [Install]\n\
         WantedBy=multi-user.target\n",
        program = program.display(),
        socket = socket.display(),
    )
}

/// The hub's key the unit that is there lets in.
pub fn key(host: &dyn Host) -> Option<String> {
    let text = host.read_to_string(Path::new(UNIT)).ok()?;
    text.lines().find_map(|line| Some(line.strip_prefix("Environment=\"KEY=")?.strip_suffix('"')?.to_string()))
}

pub(super) fn systemctl(host: &dyn Host, args: &[&str]) -> Result<(), String> {
    let line = format!("systemctl {}", args.join(" "));
    match host.run(&Cmd::new("systemctl").args(args.iter().copied()).timeout(Duration::from_secs(120))) {
        Ok(out) if out.status == 0 => Ok(()),
        Ok(out) => Err(format!("`{line}` failed: {}", out.stderr_str().trim())),
        Err(e) => Err(format!("`{line}` could not run: {e}")),
    }
}

pub(super) fn active(host: &dyn Host, unit: &str) -> bool {
    host.run(&Cmd::new("systemctl").args(["is-active", "--quiet", unit]).timeout(Duration::from_secs(10)))
        .is_ok_and(|o| o.status == 0)
}

pub fn running(host: &dyn Host) -> bool {
    active(host, SERVICE)
}

/// A user's line in `/etc/passwd`: the ids and the comment.
fn user(host: &dyn Host) -> Option<(u32, u32, String)> {
    let text = host.read_to_string(Path::new("/etc/passwd")).ok()?;
    text.lines().find_map(|line| {
        let fields: Vec<&str> = line.split(':').collect();
        (fields.first() == Some(&USER) && fields.len() >= 5)
            .then(|| Some((fields[2].parse().ok()?, fields[3].parse().ok()?, fields[4].to_string())))
            .flatten()
    })
}

/// The groups of the two the agent reads through, as far as this system has them: Docker's socket and
/// the journal.
fn groups(host: &dyn Host) -> Vec<&'static str> {
    let text = host.read_to_string(Path::new("/etc/group")).unwrap_or_default();
    ["docker", "systemd-journal"]
        .into_iter()
        .filter(|group| text.lines().any(|line| line.split(':').next() == Some(group)))
        .collect()
}

/// The agent's user, made when it is missing. A user of that name that moi did not make is nobody's
/// to take.
fn ensure_user(host: &dyn Host) -> Result<(u32, u32, bool), String> {
    match user(host) {
        Some((uid, gid, comment)) if comment == USER_MARK => return Ok((uid, gid, false)),
        Some(_) => {
            return Err(format!("a user {USER} is there that moi did not make: the agent is not run under it"));
        }
        None => {}
    }
    let add = Cmd::new("useradd")
        .args(["--system", "--user-group", "--no-create-home", "--home-dir", "/nonexistent"])
        .args(["--shell", "/usr/sbin/nologin", "--comment", USER_MARK, USER])
        .timeout(Duration::from_secs(60));
    match host.run(&add) {
        Ok(out) if out.status == 0 => {}
        Ok(out) => return Err(format!("`useradd {USER}` failed: {}", out.stderr_str().trim())),
        Err(e) => return Err(format!("`useradd` could not run: {e}")),
    }
    let (uid, gid, _) = user(host).ok_or_else(|| format!("the user {USER} was made and is not in /etc/passwd"))?;
    Ok((uid, gid, true))
}

/// The directory moi's two sockets are in: one of moi's own inside the folder the hub shares, so
/// that the owner's folder keeps its owner and its mode.
pub fn socket_dir(shared: &Path) -> PathBuf {
    shared.join("moi")
}

/// The agent in place and running: the program, the user, the directory of the sockets, the unit
/// with the hub's `key`. What it changes is recorded (`crate::talk`) as it happens; the lines it returns
/// are what is left to say (none today).
///
/// # Errors
/// What stands in the way, in words for the owner.
pub fn up(host: &Arc<dyn Host>, shared: &Path, key: &str) -> Result<Vec<String>, String> {
    let h = host.as_ref();
    if !is_key(key) {
        return Err("what the hub gave as its public key is not one: the agent was not changed".to_string());
    }
    let done = Vec::new();
    let undo = "`sudo moi init beszel --no-beszel` removes the agent, its service and its user";
    if !PROGRAM.installed(h) {
        PROGRAM.install(host)?;
        changed(
            h,
            Change::new(
                Place::Server,
                format!("Beszel's agent in {}", PROGRAM.dir().display()),
                "Beszel's hub reads this server's processor, memory, disks and containers through it",
            )
            .after(format!("release {}, downloaded from Beszel's releases on GitHub and checked", PROGRAM.version))
            .undo(undo),
        );
    }
    let (uid, gid, made) = ensure_user(h)?;
    if made {
        changed(
            h,
            Change::new(
                Place::Server,
                format!("the user {USER}"),
                "Beszel's agent runs as a user of its own, not as root",
            )
            .after("a user without a login or a password, for the agent alone")
            .undo(undo),
        );
    }
    let dir = socket_dir(shared);
    if !h.exists(&dir) {
        h.create_dir_all(&dir, 0o755).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        // where Docker runs with SELinux, the hub must be allowed to the sockets in it
        let _ = crate::selinux::label_volume(h, &dir, std::slice::from_ref(&dir));
    }
    if h.metadata(&dir).is_ok_and(|m| m.uid != uid) {
        h.set_owner(&dir, uid, gid).map_err(|e| format!("cannot give {} to {USER}: {e}", dir.display()))?;
    }
    let wanted = unit(&PROGRAM.path(), &dir.join(SOCKET), key, &groups(h), &drives(h));
    let before = h.read_to_string(Path::new(UNIT)).ok();
    if before.as_deref() != Some(wanted.as_str()) {
        h.write(Path::new(UNIT), wanted.as_bytes(), 0o644).map_err(|e| format!("cannot write {UNIT}: {e}"))?;
        systemctl(h, &["daemon-reload"])?;
        systemctl(h, &["enable", SERVICE])?;
        systemctl(h, &["restart", SERVICE])?;
        let mut change = Change::new(
            Place::Server,
            format!("the service {SERVICE} ({UNIT})"),
            if before.is_some() {
                "the hub's key, or the drives and groups the agent reads, are not what the service had"
            } else {
                "Beszel is on, and its hub asks this server's agent every minute"
            },
        )
        .after(format!(
            "enabled at boot and running: Beszel's agent, answering the hub at {} and nowhere else",
            dir.join(SOCKET).display()
        ))
        .undo(undo);
        if before.is_some() {
            change = change.before("running with other settings");
        }
        changed(h, change);
    } else if !running(h) {
        systemctl(h, &["enable", SERVICE])?;
        systemctl(h, &["restart", SERVICE])?;
        changed(
            h,
            Change::new(Place::Server, format!("the service {SERVICE}"), "it should run, and did not")
                .before("stopped")
                .after("running")
                .undo(undo),
        );
    }
    for old in PROGRAM.others(h) {
        PROGRAM.remove(h, &old);
        changed(
            h,
            Change::new(
                Place::Server,
                old.display().to_string(),
                format!("the agent runs release {} now", PROGRAM.version),
            )
            .before("an older release of Beszel's agent")
            .undo("none needed: nothing uses it"),
        );
    }
    Ok(done)
}

/// Whether anything of the agent is on this machine.
pub fn there(host: &dyn Host) -> bool {
    host.exists(Path::new(UNIT)) || host.exists(&PROGRAM.dir())
}

/// The agent gone: the service, its unit, the program, its user, and its socket.
///
/// # Errors
/// A step that failed; what came before it is gone.
pub fn down(host: &dyn Host, shared: Option<&Path>) -> Result<(), String> {
    if host.exists(Path::new(UNIT)) {
        systemctl(host, &["disable", "--now", SERVICE])?;
        host.remove_file(Path::new(UNIT)).map_err(|e| format!("cannot remove {UNIT}: {e}"))?;
        systemctl(host, &["daemon-reload"])?;
    }
    for dir in PROGRAM.others(host).into_iter().chain([PROGRAM.dir()]) {
        PROGRAM.remove(host, &dir);
    }
    if host.read_dir(Path::new(crate::pinned::DIR)).is_ok_and(|names| names.is_empty()) {
        let _ = host.remove_dir(Path::new(crate::pinned::DIR));
    }
    if let Some(shared) = shared {
        let dir = socket_dir(shared);
        let _ = host.remove_file(&dir.join(SOCKET));
        // the directory goes when the relay's socket is gone from it too
        let _ = host.remove_dir(&dir);
    }
    if user(host).is_some_and(|(_, _, comment)| comment == USER_MARK) {
        let gone = host.run(&Cmd::new("userdel").arg(USER).timeout(Duration::from_secs(60)));
        if !gone.is_ok_and(|out| out.status == 0) {
            return Err(format!("the user {USER} could not be removed (`userdel {USER}`)"));
        }
    }
    Ok(())
}
