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
/// The token the agent dials the hub with, root's alone; the unit hands it to the agent.
pub const TOKEN: &str = "/etc/moi/beszel-agent-token";

/// Where the agent keeps the fingerprint it dials the hub with: made once from the machine's id, in
/// its own state directory (Beszel's `agent/fingerprint.go`).
pub const FINGERPRINT: &str = "/var/lib/moi-metrics-agent/fingerprint";

/// The fingerprint the agent on this machine dials with, once it made one.
pub fn fingerprint(host: &dyn Host) -> Option<String> {
    host.read_to_string(Path::new(FINGERPRINT)).ok().map(|text| text.trim().to_string()).filter(|f| !f.is_empty())
}
/// At most this many other file systems are named to the agent.
const MOST_DRIVES: usize = 16;

/// File systems that are a disk of their own (the snapshot's list knows more kinds; these are the
/// ones a drive somebody plugs in or builds a pool of comes with).
const DISK_KINDS: [&str; 9] = ["ext4", "ext3", "ext2", "xfs", "btrfs", "f2fs", "ntfs3", "exfat", "bcachefs"];

/// The drives besides the root disk, by where they are mounted, for the agent's `EXTRA_FILESYSTEMS`:
/// Beszel shows only the root disk by itself. One entry for each device, and nothing of Docker's, of
/// the boot loader's or of a snap. The same after every boot of the same machine (6W of QA pass 6):
/// named by where they are mounted, never by the kernel's name for the device, and a device mounted
/// in two places is named by the first of them in the alphabet, not by the first the kernel lists,
/// which is the order they came up in this time.
pub fn drives(host: &dyn Host) -> Vec<String> {
    let mut mounts = crate::snapshot::mounts(host);
    mounts.sort_by(|a, b| a.target.cmp(&b.target));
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
/// - `HUB_URL` and the token (`dial`): the agent dials the hub, over a WebSocket to the hub's port,
///   and the socket is only what the hub falls back to. *Why:* where SELinux is on, a container
///   (`container_t`) may not connect to a socket a host service (`unconfined_service_t`) listens on,
///   and nothing but a policy of moi's own could allow it; a host service may dial a container's
///   port. The token is a credential of the unit's (`LoadCredential`), never in this file, which
///   everyone may read. The agent has no updater that runs by itself, and `ProtectSystem=strict`
///   keeps `beszel-agent update` from replacing the pinned program.
pub fn unit(
    program: &Path,
    socket: &Path,
    key: &str,
    groups: &[&str],
    drives: &[String],
    dial: Option<&str>,
) -> String {
    let dir = socket.parent().unwrap_or(Path::new("/")).display();
    let dial = dial.map_or_else(String::new, |hub| {
        format!("Environment=HUB_URL={hub}\nLoadCredential=token:{TOKEN}\nEnvironment=TOKEN_FILE=%d/token\n")
    });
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
         {dial}\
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

/// What a unit's text sets, by setting: `HUB_URL`, `EXTRA_FILESYSTEMS` (an `Environment=` line by its
/// variable), `SupplementaryGroups`, `ExecStart` (any other line by its key). Comments and section
/// headers are not settings.
fn settings(text: &str) -> std::collections::BTreeMap<String, String> {
    text.lines()
        .filter(|line| !line.starts_with('#') && !line.starts_with('['))
        .filter_map(|line| {
            let (key, value) = line.split_once('=')?;
            if key != "Environment" {
                return Some((key.to_string(), value.to_string()));
            }
            let (name, value) = value.trim_matches('"').split_once('=')?;
            Some((name.to_string(), value.to_string()))
        })
        .collect()
}

/// The settings two units differ in: each with what it was and what it is (`None`: not set).
fn differences(before: &str, wanted: &str) -> Vec<(String, Option<String>, Option<String>)> {
    let (had, wants) = (settings(before), settings(wanted));
    let keys: std::collections::BTreeSet<&String> = had.keys().chain(wants.keys()).collect();
    let mut out: Vec<(String, Option<String>, Option<String>)> = keys
        .into_iter()
        .filter(|key| had.get(*key) != wants.get(*key))
        .map(|key| (key.clone(), had.get(key).cloned(), wants.get(key).cloned()))
        .collect();
    // a difference that is no setting's (a comment, the order of the lines) is said as one too
    if out.is_empty() {
        out.push((
            "the unit's text".to_string(),
            Some("as an earlier moi wrote it".to_string()),
            Some("as this moi writes it".to_string()),
        ));
    }
    out
}

/// `HUB_URL=http://172.20.0.5:8090, EXTRA_FILESYSTEMS=(not set)`: one side of what differs.
fn side(differences: &[(String, Option<String>, Option<String>)], before: bool) -> String {
    differences
        .iter()
        .map(|(key, was, is)| {
            let value = if before { was } else { is };
            match (key.as_str(), value) {
                ("the unit's text", Some(value)) => format!("{key} {value}"),
                (_, None) => format!("{key}=(not set)"),
                // the hub's public key is long, and no secret: its end tells two apart
                ("KEY", Some(value)) => {
                    let end: String = value.chars().rev().take(8).collect::<Vec<_>>().into_iter().rev().collect();
                    format!("KEY=ssh-ed25519 …{end}")
                }
                (_, Some(value)) => format!("{key}={value}"),
            }
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// Why the unit differs, by the settings that do.
fn why_it_differs(differences: &[(String, Option<String>, Option<String>)]) -> String {
    let mut why: Vec<&str> = Vec::new();
    for (key, was, is) in differences {
        let reason = match (key.as_str(), was, is) {
            ("HUB_URL", Some(_), Some(_)) => "the hub is at another address than the one the service dialed",
            ("HUB_URL" | "LoadCredential" | "TOKEN_FILE", None, _) => {
                "the agent dials the hub now, with the token the hub gave it"
            }
            ("HUB_URL" | "LoadCredential" | "TOKEN_FILE", _, None) => {
                "the hub gave no token for the agent to dial it with, so the agent only answers it"
            }
            ("KEY", ..) => "the hub has another key than the one the service let in",
            ("EXTRA_FILESYSTEMS", ..) => {
                "the drives mounted on this server besides its own disk are not the ones the service named"
            }
            ("SupplementaryGroups", ..) => "the groups for Docker's socket and the journal on this system are others",
            ("LISTEN" | "ReadWritePaths", ..) => "the folder the hub shares with this server is another",
            ("ExecStart", ..) => "this release of moi brings another release of Beszel's agent",
            _ => "this release of moi writes the service otherwise",
        };
        if !why.contains(&reason) {
            why.push(reason);
        }
    }
    why.join("; ")
}

/// A unit's text without its `ExecStart` line: what is the same when only the release differs.
fn unit_without_program(text: &str) -> String {
    text.lines().filter(|l| !l.starts_with("ExecStart=")).collect::<Vec<_>>().join("\n")
}

/// The program the unit that is there starts (`ExecStart`): the release that runs.
pub fn started(host: &dyn Host) -> Option<String> {
    let text = host.read_to_string(Path::new(UNIT)).ok()?;
    text.lines().find_map(|line| line.strip_prefix("ExecStart=")).map(str::to_string)
}

/// The agent onto moi's release of it, whatever the hub says (H of QA pass 3): a unit that starts an
/// older program gets the pinned one in its place, and the service is started again, so that no update
/// leaves the old release running while the hub cannot be reached or refuses moi's login. Nothing else
/// of the unit changes; that is [`up`]'s, with the hub's answers. Nothing to do: `Ok(false)`.
///
/// # Errors
/// The release could not be downloaded, or the service not started again.
pub fn keep_release(host: &Arc<dyn Host>) -> Result<bool, String> {
    let h = host.as_ref();
    let want = PROGRAM.path().display().to_string();
    let Some(was) = started(h) else { return Ok(false) };
    if was == want {
        return Ok(false);
    }
    if !PROGRAM.installed(h) {
        PROGRAM.install(host)?;
    }
    let text = h.read_to_string(Path::new(UNIT)).map_err(|e| format!("cannot read {UNIT}: {e}"))?;
    let text = text.replace(&format!("ExecStart={was}\n"), &format!("ExecStart={want}\n"));
    h.write(Path::new(UNIT), text.as_bytes(), 0o644).map_err(|e| format!("cannot write {UNIT}: {e}"))?;
    systemctl(h, &["daemon-reload"])?;
    systemctl(h, &["restart", SERVICE])?;
    changed(
        h,
        Change::new(
            Place::Server,
            format!("the service {SERVICE} ({UNIT})"),
            format!("this release of moi brings Beszel's agent {}, and the service still ran the one before", PROGRAM.version),
        )
        .before(format!("running {was}"))
        .after(format!("running release {} ({want})", PROGRAM.version))
        .undo("none needed: moi keeps the agent on the release it was built with, and installing the moi before brings its own back"),
    );
    Ok(true)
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

/// A folder on the way to the agent's sockets that its user cannot pass through: the agent cannot
/// make its socket behind it, and the hub has no reading (seen on a real server: the folder the hub
/// shares was `drwx------ root root`, and the agent said "permission denied" every 10 seconds for 21
/// hours).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub dir: PathBuf,
    /// Its owner and group, by name where `/etc/passwd` and `/etc/group` have them.
    pub owner: String,
    pub group: String,
    pub mode: u32,
}

impl Blocked {
    /// What is wrong, in the shape of the CLI text: the folder, its owner and mode, and what it keeps.
    pub fn sentence(&self) -> String {
        format!(
            "{} is {} {} {} ({:04o}): the agent (user {USER}) cannot reach its socket through it",
            self.dir.display(),
            ls_mode(self.mode),
            self.owner,
            self.group,
            self.mode
        )
    }

    /// The change that lets the agent through, and nothing more.
    pub fn change(&self) -> String {
        format!("add o+x to {} (others may pass through, not list or read it)", self.dir.display())
    }
}

/// A directory's mode as `ls -ld` shows it: `drwx------`.
fn ls_mode(mode: u32) -> String {
    let mut out = String::from("d");
    for shift in [6, 3, 0] {
        let bits = (mode >> shift) & 0o7;
        out.push(if bits & 4 == 0 { '-' } else { 'r' });
        out.push(if bits & 2 == 0 { '-' } else { 'w' });
        out.push(if bits & 1 == 0 { '-' } else { 'x' });
    }
    out
}

/// A name for an id from `/etc/passwd` or `/etc/group`, else the number.
fn named(host: &dyn Host, file: &str, id: u32) -> String {
    let text = host.read_to_string(Path::new(file)).unwrap_or_default();
    text.lines()
        .find_map(|line| {
            let fields: Vec<&str> = line.split(':').collect();
            (fields.get(2) == Some(&id.to_string().as_str())).then(|| fields[0].to_string())
        })
        .unwrap_or_else(|| id.to_string())
}

/// Every folder from `/` down to the one the sockets are in (that one excluded: it is moi's own, and
/// [`up`] gives it to the agent's user) that the agent's user cannot pass through, outermost first.
/// The user's ids where it is there; before it is made, only what others may do counts.
pub fn blocked(host: &dyn Host, shared: &Path) -> Vec<Blocked> {
    let (uid, gid) = user(host).map_or((u32::MAX, u32::MAX), |(uid, gid, _)| (uid, gid));
    let dir = socket_dir(shared);
    let mut out = Vec::new();
    let mut ancestors: Vec<&Path> = dir.ancestors().skip(1).collect();
    ancestors.reverse();
    for folder in ancestors {
        let Ok(meta) = host.metadata(folder) else { continue };
        let passes = if meta.uid == uid {
            meta.mode & 0o100 != 0
        } else if meta.gid == gid {
            meta.mode & 0o010 != 0
        } else {
            meta.mode & 0o001 != 0
        };
        if !passes {
            out.push(Blocked {
                dir: folder.to_path_buf(),
                owner: named(host, "/etc/passwd", meta.uid),
                group: named(host, "/etc/group", meta.gid),
                mode: meta.mode & 0o7777,
            });
        }
    }
    out
}

/// Let the agent through `blocked`: `o+x` added to each folder and nothing else, recorded as a change.
/// Only after the owner said yes (`moi init beszel`, `moi doctor --fix`).
///
/// # Errors
/// A folder whose mode could not be changed.
pub fn let_through(host: &dyn Host, blocked: &[Blocked]) -> Result<(), String> {
    for folder in blocked {
        let mode = folder.mode | 0o001;
        host.set_mode(&folder.dir, mode).map_err(|e| format!("cannot change {}: {e}", folder.dir.display()))?;
        changed(
            host,
            Change::new(
                Place::Server,
                folder.dir.display().to_string(),
                format!("Beszel's agent (user {USER}) could not reach its socket through it, and you said yes"),
            )
            .before(format!("{} ({:04o})", ls_mode(folder.mode), folder.mode))
            .after(format!("{} ({mode:04o}): others may pass through, not list or read it", ls_mode(mode)))
            .undo(crate::undo::command(crate::undo::Action::Mode {
                path: folder.dir.display().to_string(),
                mode: folder.mode,
            })),
        );
    }
    Ok(())
}

/// What the agent said last that went wrong, from its journal, in words: `None` where it said nothing
/// of the kind.
pub fn last_error(host: &dyn Host) -> Option<String> {
    let out = host
        .run(
            &Cmd::new("journalctl")
                .args(["-u", SERVICE, "-n", "50", "-o", "cat", "--no-pager"])
                .timeout(Duration::from_secs(20)),
        )
        .ok()
        .filter(|out| out.status == 0)?;
    let text = out.stdout_str();
    let line =
        text.lines().rev().find(|line| line.contains("WARN") || line.contains("ERROR") || line.contains("err="))?;
    Some(said(line))
}

/// One line of the agent's log, in words. The agent 0.21.2 writes `WARN SSH server failed to start
/// err="remove <socket>: permission denied"` when it cannot make its socket.
fn said(line: &str) -> String {
    let err = line.split_once("err=").map(|(_, err)| err.trim().trim_matches('"'));
    if let Some(err) = err
        && line.contains("SSH server failed to start")
    {
        let (path, why) = err.rsplit_once(": ").unwrap_or(("", err));
        let path = path.split_once(' ').map_or(path, |(_, path)| path);
        let folder = Path::new(path).parent().map(|p| p.display().to_string()).unwrap_or_default();
        return format!("the agent cannot make its socket: {why} on {folder}");
    }
    let line = line.trim();
    format!("the agent says: {}", line.strip_prefix("WARN ").or_else(|| line.strip_prefix("ERROR ")).unwrap_or(line))
}

/// The agent in place and running: the program, the user, the directory of the sockets, the unit
/// with the hub's `key`. What it changes is recorded (`crate::talk`) as it happens; the lines it returns
/// are what is left to say (none today).
///
/// # Errors
/// What stands in the way, in words for the owner.
/// The agent, its user and its service, answering on the socket in `shared` and, with `dial` (the
/// hub's address and the system's token), dialing the hub.
pub fn up(host: &Arc<dyn Host>, shared: &Path, key: &str, dial: Option<(&str, &str)>) -> Result<Vec<String>, String> {
    let h = host.as_ref();
    if !is_key(key) {
        return Err("what the hub gave as its public key is not one: the agent was not changed".to_string());
    }
    let done = Vec::new();
    let undo = "`moi init beszel --no-beszel` removes the agent, its service and its user";
    if !PROGRAM.installed(h) {
        PROGRAM.install(host)?;
        changed(
            h,
            Change::new(
                Place::Server,
                format!("Beszel's agent in {}", PROGRAM.dir().display()),
                "Beszel's hub reads this server's processor, memory, disks and containers through it",
            )
            .before(format!("none: {} had no agent", PROGRAM.dir().display()))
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
            .before(format!("none: /etc/passwd had no user {USER}"))
            .after("a user without a login or a password, for the agent alone")
            .undo(undo),
        );
    }
    let dir = socket_dir(shared);
    if let Some(first) = blocked(h, shared).first() {
        return Err(format!("{}; `{}` asks to {}", first.sentence(), super::INIT, first.change()));
    }
    if !h.exists(&dir) {
        h.create_dir_all(&dir, 0o755).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
        // where Docker runs with SELinux, the hub must be allowed to the sockets in it
        let _ = crate::selinux::label_volume(h, &dir, std::slice::from_ref(&dir));
    }
    if h.metadata(&dir).is_ok_and(|m| m.uid != uid) {
        h.set_owner(&dir, uid, gid).map_err(|e| format!("cannot give {} to {USER}: {e}", dir.display()))?;
    }
    // moi's own folder: its user makes and removes the sockets in it
    if h.metadata(&dir).is_ok_and(|m| m.mode & 0o300 != 0o300) {
        h.set_mode(&dir, 0o755).map_err(|e| format!("cannot let {USER} write in {}: {e}", dir.display()))?;
    }
    let mut new_token = false;
    if let Some((_, token)) = dial
        && h.read_to_string(Path::new(TOKEN)).ok().as_deref() != Some(token)
    {
        new_token = true;
        let was = h.exists(Path::new(TOKEN));
        h.write(Path::new(TOKEN), token.as_bytes(), 0o600).map_err(|e| format!("cannot write {TOKEN}: {e}"))?;
        let mut change = Change::new(
            Place::Server,
            format!("the agent's token for the hub ({TOKEN})"),
            "the agent dials the hub with it, as the hub's own page has an agent do",
        )
        .after("the system's token in the hub (root only; not shown)")
        .undo(undo);
        if was {
            change = change.before("another token");
        }
        changed(h, change);
    }
    let wanted = unit(&PROGRAM.path(), &dir.join(SOCKET), key, &groups(h), &drives(h), dial.map(|(hub, _)| hub));
    let before = h.read_to_string(Path::new(UNIT)).ok();
    if before.as_deref() != Some(wanted.as_str()) {
        h.write(Path::new(UNIT), wanted.as_bytes(), 0o644).map_err(|e| format!("cannot write {UNIT}: {e}"))?;
        systemctl(h, &["daemon-reload"])?;
        systemctl(h, &["enable", SERVICE])?;
        systemctl(h, &["restart", SERVICE])?;
        let mut change = Change::new(
            Place::Server,
            format!("the service {SERVICE} ({UNIT})"),
            match &before {
                // the release alone is said as such, not as settings that did not change
                Some(before) if unit_without_program(before) == unit_without_program(&wanted) => {
                    "this release of moi brings another release of Beszel's agent".to_string()
                }
                Some(before) => why_it_differs(&differences(before, &wanted)),
                None => "Beszel is on, and its hub asks this server's agent every minute".to_string(),
            },
        )
        .after(match (&before, dial) {
            // exactly what differs, setting by setting (6W of QA pass 6)
            (Some(before), _) => format!("{}; restarted with it", side(&differences(before, &wanted), false)),
            (None, dial) => match dial {
                Some((hub, _)) => format!(
                    "enabled at boot and running: Beszel's agent, dialing the hub at {hub} and answering it at {}",
                    dir.join(SOCKET).display()
                ),
                None => format!(
                    "enabled at boot and running: Beszel's agent, answering the hub at {} and nowhere else",
                    dir.join(SOCKET).display()
                ),
            },
        })
        .undo(undo);
        if let Some(before) = &before {
            change = change.before(side(&differences(before, &wanted), true));
        }
        changed(h, change);
    } else if new_token && running(h) {
        // the unit reads the token only when it starts
        systemctl(h, &["restart", SERVICE])?;
        changed(
            h,
            Change::new(Place::Server, format!("the service {SERVICE}"), "it dials the hub with the new token")
                .before("running with the old token")
                .after("running")
                .undo(undo),
        );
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
        // a unit that failed once stays among the failed ones, file gone or not
        let _ = systemctl(host, &["reset-failed", SERVICE]);
    }
    if host.exists(Path::new(TOKEN)) {
        host.remove_file(Path::new(TOKEN)).map_err(|e| format!("cannot remove {TOKEN}: {e}"))?;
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
