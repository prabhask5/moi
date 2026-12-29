//! `moi undo`: the way back from a change, as one command (ARCHITECTURE.md § How moi talks, "Every
//! undo is a moi command").
//!
//! A change whose way back is something moi can do itself (put a file back from the copy it kept, a
//! unit or a container back as it was, a notification, a record or a rewrite back) names an
//! [`Action`] when it is made: [`command`] returns its undo text, `` `moi undo <code>` `` and what it
//! does, and keeps the action until the run's changes are stored, when [`keep`] writes it into
//! `moi.db` beside them. The code is the action's own digest, so the same change always has the same
//! code, and a change made again needs no second row. `moi undo` alone lists the changes that can be
//! undone, newest first; `moi undo <code>` says what it does, asks at a terminal, does it and records
//! it as a change of its own, with the way back again where there is one.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, LazyLock, Mutex};

use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

use crate::host::{Cmd, Host};
use crate::state::db::Db;
use crate::talk::Change;

/// What `moi undo` does.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "do", rename_all = "kebab-case")]
pub enum Action {
    /// Put a file back from the copy moi kept; without a copy, the file was not there: take it away
    /// (into the archive).
    File { path: String, copy: Option<String> },
    /// A line moi added to a file, taken out again (the rest of the file stays).
    LineGone { path: String, line: String },
    /// A line moi took out of a file, put back at its end.
    LineBack { path: String, line: String },
    /// Move what moi moved back to where it was.
    Moved { now: String, was: String },
    /// A systemd unit: started or stopped, enabled at boot or not (`None`: left as it is).
    Unit { unit: String, active: Option<bool>, enabled: Option<bool> },
    /// A container started or stopped.
    Container { name: String, running: bool },
    /// A container moi made, removed.
    ContainerGone { name: String },
    /// A container put on a Docker network, or taken off it.
    Joined { network: String, container: String, joined: bool },
    /// A Docker network moi made, removed once nothing is on it.
    NetworkGone { name: String },
    /// A Compose project brought up again from its directory.
    Compose { dir: String },
    /// A Compose project's containers stopped again (`docker compose stop`: they stay, with their data).
    ComposeStopped { dir: String },
    /// A file's or directory's permissions.
    Mode { path: String, mode: u32 },
    /// A directory moi made, taken away again while it is empty.
    DirGone { path: String },
    /// A unit told to read its configuration again.
    Reload { unit: String },
    /// The machine's name.
    Hostname { name: String },
    /// The machine's time zone.
    Timezone { name: String },
    /// A user's crontab as it was (`None`: they had none).
    Crontab { user: String, text: Option<String> },
    /// A system user moi made, removed (its home stays).
    UserGone { user: String },
    /// What an archive of moi's holds, unpacked back where it came from.
    Unpack { archive: String },
    /// Packages moi installed, removed through the system's package manager.
    Packages { remove: Vec<String> },
    /// A RAID array, a ZFS pool or an LVM volume group a rebuild brought up, let go again.
    Storage { kind: StorageKind, name: String },
    /// Uptime Kuma: a notification's "Default enabled".
    KumaDefault { notification: String, on: bool },
    /// Uptime Kuma: a notification moi made, deleted.
    KumaNotificationGone { notification: String },
    /// Uptime Kuma: the status page moi made, deleted.
    KumaStatusPageGone { slug: String },
    /// Uptime Kuma: a monitor moi deleted after a yes, made again from the copy in the archive (without
    /// its history).
    KumaMonitorBack { copy: String },
    /// Cloudflare: a DNS record moi made, deleted (by its id), and the record that was there before
    /// made again (its fields, as Cloudflare had them).
    CloudflareRecord { zone: String, made: Option<String>, before: Option<serde_json::Value> },
    /// Cloudflare: fields of a DNS record set back to how they were (`content`, by its id).
    CloudflarePatch { zone: String, id: String, fields: serde_json::Value },
    /// Cloudflare: something of Zero Trust's made again from the copy moi kept (`kind` is the API's,
    /// `applications`, `policies`).
    CloudflareAccess { kind: String, copy: String },
    /// AdGuard Home: a rewrite taken away, and the one before put back.
    AdGuardRewrite { name: String, made: Option<String>, before: Option<String> },
    /// AdGuard Home's DHCP server switched off.
    AdGuardDhcpOff,
    /// `moi.toml`: an entry (as TOML, `"/opt/x"`) taken out of the list `section.key` again.
    ConfigRemove { section: String, key: String, item: String },
    /// `moi.toml`: an entry (as TOML) put into the list `section.key` again.
    ConfigAdd { section: String, key: String, item: String },
    /// `moi.toml`: `section.key` set back to how it was (as TOML; `None`: it was not there).
    ConfigSet { section: String, key: String, value: Option<String> },
    /// A setting moi keeps in `moi.db` (what it asks again, what it remembers of the user's answers)
    /// set back to how it was (`None`: it was not there).
    Setting { key: String, value: Option<String>, means: String },
    /// What the cleanup removed after a backup held it, restored from that backup to where it was.
    Restored { path: String },
    /// A Docker volume the cleanup removed, made again (empty: its files come from the backup).
    VolumeBack { name: String },
    /// A stopped container the cleanup removed, made again from the export the backup held: its
    /// files as an image of their own, its settings as Docker described them.
    ContainerBack { name: String, export: String },
    /// A virtual machine the cleanup removed, imported again from the export the backup held.
    VmBack { name: String, export: String },
    /// What is left over and the user's from now on (`moi keep`), or no longer.
    Kept { ids: Vec<String>, kept: bool },
    /// An app moi updated, back on the image it ran before, with what it kept then (`crate::updates`).
    Updated { back: Box<crate::updates::Back> },
    /// A container moi removed, made again from the description it kept.
    Remade { name: String, described: String },
    /// Each of these, in order. (A struct variant: with the tag `do`, serde cannot write a bare list,
    /// and a list's undo had no code of its own.)
    All { all: Vec<Action> },
}

impl Action {
    /// Each of `all`, in order, as one undo.
    pub fn all(all: Vec<Action>) -> Action {
        Action::All { all }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum StorageKind {
    Raid,
    Zfs,
    Lvm,
}

/// The undo of a question, before the change it asks about is made: the change, once made, names its
/// code, and `moi undo` lists it.
pub const LISTED: &str = "`moi undo` lists it once it is done, with the code that undoes it";

/// Where moi keeps the copies [`keep_copy`] makes: the archive of the state directory the
/// configuration at `paths` names (moi's default where there is none yet).
pub fn archive(host: &dyn Host, paths: &crate::config::Paths) -> std::path::PathBuf {
    crate::config::load(host, paths)
        .map(|loaded| crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir)).archive())
        .unwrap_or_else(|_| std::path::PathBuf::from("/var/lib/moi/archive"))
}

/// The actions named by undo texts of this process that are not stored yet, by code.
static PENDING: LazyLock<Mutex<BTreeMap<String, Action>>> = LazyLock::new(|| Mutex::new(BTreeMap::new()));

/// The code of an action: the first eight hex digits of the digest of what it does.
pub fn code(action: &Action) -> String {
    let json = serde_json::to_string(action).unwrap_or_default();
    let digest = Sha256::digest(json.as_bytes());
    digest.iter().take(4).map(|b| format!("{b:02x}")).collect()
}

/// The undo text of a change whose way back is `action`: `` `moi undo <code>` `` and what it does.
/// The action is kept until the change is stored ([`keep`]).
pub fn command(action: Action) -> String {
    let code = code(&action);
    let what = action.describe();
    if let Ok(mut pending) = PENDING.lock() {
        pending.insert(code.clone(), action);
    }
    format!("`moi undo {code}` {what}")
}

/// [`command`] for putting `path` back from the copy moi kept of it (`None`: it was not there).
pub fn file(path: impl AsRef<Path>, copy: Option<&Path>) -> String {
    command(Action::File { path: path.as_ref().display().to_string(), copy: copy.map(|c| c.display().to_string()) })
}

/// Keep a copy of `path` as it is now, before moi changes it, and return the undo text that puts it
/// back: in `<state>/archive/undo/<time>/<path>`. A file that is not there gets the undo that takes the
/// new one away.
pub fn keep_copy(host: &dyn Host, archive: &Path, path: &Path) -> String {
    command(copied(host, archive, path))
}

/// [`keep_copy`]'s way back as an action, for an undo that does more than put one file back
/// ([`Action::all`]).
pub fn copied(host: &dyn Host, archive: &Path, path: &Path) -> Action {
    let copy = host.read(path).ok().and_then(|bytes| {
        let copy = fresh(host, archive, path);
        let mode = host.metadata(path).map(|m| m.mode & 0o7777).unwrap_or(0o600);
        copy.parent()
            .map_or(Ok(()), |dir| host.create_dir_all(dir, 0o700))
            .and_then(|()| host.write(&copy, &bytes, mode))
            .ok()
            .map(|()| copy)
    });
    Action::File { path: path.display().to_string(), copy: copy.map(|c| c.display().to_string()) }
}

/// Where a copy of `path` is kept now: `<archive>/undo/<time>/<path>`, or with `.2`, `.3` … where a
/// copy of the same second is there already (two changes to one file in a second each keep theirs).
fn fresh(host: &dyn Host, archive: &Path, path: &Path) -> std::path::PathBuf {
    let stamp = crate::host::format_rfc3339(host.now()).replace(':', "");
    let first = archive.join("undo").join(stamp).join(path.strip_prefix("/").unwrap_or(path));
    std::iter::once(first.clone())
        .chain((2..).map(|n| std::path::PathBuf::from(format!("{}.{n}", first.display()))))
        .find(|copy| !host.exists(copy))
        .unwrap_or(first)
}

/// [`keep_copy`] for a file moi has already written: `before` is its text before the write, kept in
/// the archive, and the undo puts it back.
pub fn keep_text(host: &dyn Host, archive: &Path, path: &Path, before: &str) -> String {
    let copy = fresh(host, archive, path);
    let kept = copy.parent().map_or(Ok(()), |dir| host.create_dir_all(dir, 0o700)).and_then(|()| {
        let mode = host.metadata(path).map(|m| m.mode & 0o7777).unwrap_or(0o600);
        host.write(&copy, before.as_bytes(), mode)
    });
    match kept {
        Ok(()) => file(path, Some(&copy)),
        Err(_) => file(path, None),
    }
}

/// The codes an undo text names.
fn codes(text: &str) -> Vec<String> {
    text.match_indices("`moi undo ")
        .filter_map(|(at, start)| {
            let rest = &text[at + start.len()..];
            let code: String = rest.chars().take_while(char::is_ascii_hexdigit).collect();
            (code.len() == 8).then_some(code)
        })
        .collect()
}

/// Store the actions the changes' undo texts name, beside the changes ([`crate::talk::store`]).
///
/// # Errors
/// When the database refuses the row.
pub fn keep(db: &Db, time: i64, changes: &[Change]) -> Result<(), crate::error::Error> {
    for change in changes {
        for code in codes(change.undo.as_deref().unwrap_or_default()) {
            let action = PENDING.lock().ok().and_then(|mut pending| pending.remove(&code));
            if let Some(action) = action {
                db.conn()
                    .execute(
                        "INSERT INTO undos (code, action, time) VALUES (?1, ?2, ?3)
                         ON CONFLICT(code) DO UPDATE SET time = excluded.time, done = NULL",
                        rusqlite::params![code, serde_json::to_string(&action).unwrap_or_default(), time],
                    )
                    .map_err(|e| crate::error::Error::Db(e.to_string()))?;
            }
        }
    }
    Ok(())
}

/// The action stored for a code, and when it was done if it was (unix seconds).
pub fn stored(db: &Db, code: &str) -> Option<(Action, Option<i64>)> {
    db.conn()
        .query_row("SELECT action, done FROM undos WHERE code = ?1", [code], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<i64>>(1)?))
        })
        .ok()
        .and_then(|(json, done)| serde_json::from_str(&json).ok().map(|action| (action, done)))
}

/// The action of a code, if it can be undone now.
///
/// # Errors
/// Why it cannot be: no change has this code, it was undone before, or the copy it needs is gone.
pub fn ready(host: &dyn Host, db: &Db, code: &str) -> Result<Action, String> {
    let (action, done) = stored(db, code)
        .ok_or_else(|| format!("no change of moi's has the undo code {code}: `moi undo` lists those that have one"))?;
    if let Some(done) = done {
        return Err(format!(
            "{code} was undone {}: what that did is in `moi log`, with its own way back",
            when(&crate::daemon::zone::load(host), done)
        ));
    }
    // a copy it needs that `moi archive clean` removed: said, rather than failing on a missing file
    match crate::archive::removed_for(host, db, &serde_json::to_string(&action).unwrap_or_default()) {
        Some(why) => Err(format!("{code} cannot be undone: {why}")),
        None => Ok(action),
    }
}

/// A time as the list of what can be undone shows it.
pub fn when(zone: &crate::daemon::zone::Zone, time: i64) -> String {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(time).unwrap_or(0));
    crate::state::history::display_time_in(zone, &crate::host::format_rfc3339(time))
}

/// Record that the action of `code` was done.
pub fn done(db: &Db, code: &str, time: i64) {
    let _ = db.conn().execute("UPDATE undos SET done = ?2 WHERE code = ?1", rusqlite::params![code, time]);
}

/// One change that can be undone, for `moi undo`'s list.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Undoable {
    pub code: String,
    pub time: i64,
    pub what: String,
    pub by: String,
    pub does: String,
    pub done: Option<i64>,
}

/// The changes that can be undone, newest first.
pub fn list(db: &Db, count: usize) -> Vec<Undoable> {
    let Ok(mut statement) = db.conn().prepare(
        "SELECT c.time, c.what, c.by, c.undo, u.code, u.action, u.done FROM changes c
         JOIN undos u ON instr(c.undo, '`moi undo ' || u.code || '`') > 0
         ORDER BY c.time DESC, c.id DESC LIMIT ?1",
    ) else {
        return Vec::new();
    };
    let rows = statement.query_map([i64::try_from(count).unwrap_or(i64::MAX)], |r| {
        let action: String = r.get(5)?;
        Ok(Undoable {
            time: r.get(0)?,
            what: r.get(1)?,
            by: r.get(2)?,
            code: r.get(4)?,
            does: serde_json::from_str::<Action>(&action).map(|a| a.describe()).unwrap_or_default(),
            done: r.get(6)?,
        })
    });
    rows.map(|rows| rows.filter_map(Result::ok).collect()).unwrap_or_default()
}

impl Action {
    /// What it does, in a few words, after the command: "puts /etc/x back as it was".
    pub fn describe(&self) -> String {
        match self {
            Action::File { path, copy: Some(copy) } => format!("puts {path} back from the copy moi kept ({copy})"),
            Action::File { path, copy: None } => format!("takes {path} away again (into moi's archive)"),
            Action::Moved { now, was } => format!("moves {now} back to {was}"),
            Action::LineGone { path, .. } => format!("takes the line moi added out of {path} again"),
            Action::LineBack { path, line } => format!("puts the line \"{line}\" back into {path}"),
            Action::Unit { unit, active, enabled } => {
                let run = active.map(|on| if on { "starts" } else { "stops" });
                let boot = enabled.map(|on| if on { "enables" } else { "disables" });
                match (run, boot) {
                    (Some(run), Some(boot)) => format!("{run} {unit} and {boot} it at boot again"),
                    (Some(run), None) => format!("{run} {unit} again"),
                    (None, Some(boot)) => format!("{boot} {unit} at boot again"),
                    (None, None) => format!("leaves {unit} as it is"),
                }
            }
            Action::Container { name, running: true } => format!("starts the container {name} again"),
            Action::Container { name, running: false } => format!("stops the container {name} again"),
            Action::ContainerGone { name } => format!("removes the container {name} again"),
            Action::Joined { network, container, joined: true } => {
                format!("puts the container {container} back on the network {network}")
            }
            Action::Joined { network, container, joined: false } => {
                format!("takes the container {container} off the network {network} again")
            }
            Action::NetworkGone { name } => format!("removes the network {name} again, once nothing is on it"),
            Action::Compose { dir } => format!("brings the app in {dir} up again as it was"),
            Action::ComposeStopped { dir } => {
                format!("stops the containers of {dir} again (they stay, with their data)")
            }
            Action::Mode { path, mode } => format!("gives {path} its permissions {mode:o} back"),
            Action::Hostname { name } => format!("gives the machine its name {name} back"),
            Action::Timezone { name } => format!("gives the machine its time zone {name} back"),
            Action::Crontab { user, text: Some(_) } => format!("gives {user} their crontab back"),
            Action::Crontab { user, text: None } => format!("takes the crontab of {user} away, who had none"),
            Action::DirGone { path } => format!("takes {path} away again while it is empty"),
            Action::Reload { unit } => format!("reloads {unit}, so that it reads its files again"),
            Action::UserGone { user } => format!("removes the user {user} again (its home stays)"),
            Action::Unpack { archive } => format!("puts back what {archive} holds, where it was"),
            Action::Packages { remove } => format!("removes {} again", remove.join(", ")),
            Action::Storage { kind, name } if name.is_empty() => match kind {
                StorageKind::Raid => "takes apart again the arrays it brought up".to_string(),
                StorageKind::Zfs => "lets the pools go again".to_string(),
                StorageKind::Lvm => "makes the volume groups inactive again".to_string(),
            },
            Action::Storage { kind, name } => match kind {
                StorageKind::Raid => format!("takes the array {name} apart again"),
                StorageKind::Zfs => format!("lets the pool {name} go again"),
                StorageKind::Lvm => format!("makes the volume group {name} inactive again"),
            },
            Action::KumaDefault { notification, on: false } => {
                format!("turns \"Default enabled\" off again for Uptime Kuma's notification \"{notification}\"")
            }
            Action::KumaDefault { notification, on: true } => {
                format!("turns \"Default enabled\" on again for Uptime Kuma's notification \"{notification}\"")
            }
            Action::KumaNotificationGone { notification } => {
                format!("deletes Uptime Kuma's notification \"{notification}\" again")
            }
            Action::KumaStatusPageGone { slug } => format!("deletes the status page /status/{slug} again"),
            Action::KumaMonitorBack { copy } => {
                format!("makes the monitor again in Uptime Kuma from its copy {copy} (its history does not come back)")
            }
            Action::CloudflareRecord { made, before, .. } => match (made, before) {
                (Some(_), Some(_)) => "puts the record at Cloudflare back as it was".to_string(),
                (Some(_), None) => "deletes the record at Cloudflare again".to_string(),
                (None, _) => "makes the record at Cloudflare again as it was".to_string(),
            },
            Action::CloudflarePatch { .. } => "sets the record at Cloudflare back to what it said".to_string(),
            Action::CloudflareAccess { copy, .. } => {
                format!("makes it again at Cloudflare from the copy moi kept ({copy})")
            }
            Action::AdGuardRewrite { name, before: Some(before), .. } => {
                format!("puts AdGuard Home's rewrite of {name} back to {before}")
            }
            Action::AdGuardRewrite { name, .. } => format!("takes AdGuard Home's rewrite of {name} away again"),
            Action::AdGuardDhcpOff => "switches AdGuard Home's DHCP server off again".to_string(),
            Action::ConfigRemove { section, key, item } => {
                format!("takes {item} out of {section}.{key} in moi.toml again")
            }
            Action::ConfigAdd { section, key, item } => {
                format!("puts {item} into {section}.{key} in moi.toml again")
            }
            Action::ConfigSet { section, key, value: Some(value) } => {
                format!("sets {section}.{key} in moi.toml back to {value}")
            }
            Action::ConfigSet { section, key, value: None } => format!("takes {section}.{key} out of moi.toml again"),
            Action::Setting { means, .. } => means.clone(),
            Action::Restored { path } => format!("restores {path} from the backup that holds it"),
            Action::VolumeBack { name } => format!("makes the volume {name} again"),
            Action::ContainerBack { name, .. } => {
                format!("makes the container {name} again from it, stopped as it was")
            }
            Action::VmBack { name, .. } => format!("imports the virtual machine {name} again from it"),
            Action::Kept { ids, kept } => {
                let names = ids.iter().map(|id| crate::clean::shown(id)).collect::<Vec<_>>().join(", ");
                if *kept {
                    format!("keeps {names} as yours, so the cleanup leaves it")
                } else {
                    format!("no longer keeps {names} as yours: the cleanup looks at it again")
                }
            }
            Action::Updated { back } => format!(
                "puts {} back to {}, with its settings and its data as they were before the update (what it wrote since goes into moi's archive)",
                back.app, back.was
            ),
            Action::Remade { name, .. } => format!("makes the container {name} again as it was"),
            Action::All { all } => all.iter().map(Action::describe).collect::<Vec<_>>().join("; "),
        }
    }

    /// The action that undoes this one, where there is one.
    pub fn inverse(&self) -> Option<Action> {
        Some(match self {
            Action::Moved { now, was } => Action::Moved { now: was.clone(), was: now.clone() },
            Action::Unit { unit, active, enabled } => {
                Action::Unit { unit: unit.clone(), active: active.map(|a| !a), enabled: enabled.map(|e| !e) }
            }
            Action::Container { name, running } => Action::Container { name: name.clone(), running: !running },
            Action::Compose { dir } => Action::ComposeStopped { dir: dir.clone() },
            Action::ComposeStopped { dir } => Action::Compose { dir: dir.clone() },
            Action::Joined { network, container, joined } => {
                Action::Joined { network: network.clone(), container: container.clone(), joined: !joined }
            }
            Action::LineGone { path, line } => Action::LineBack { path: path.clone(), line: line.clone() },
            Action::LineBack { path, line } => Action::LineGone { path: path.clone(), line: line.clone() },
            Action::KumaDefault { notification, on } => {
                Action::KumaDefault { notification: notification.clone(), on: !on }
            }
            Action::Kept { ids, kept } => Action::Kept { ids: ids.clone(), kept: !kept },
            Action::All { all } => Action::all(all.iter().rev().map(Action::inverse).collect::<Option<Vec<_>>>()?),
            _ => return None,
        })
    }
}

/// What [`run`] needs beyond the machine: the configuration, for the apps it talks to.
pub use crate::routes::Cx;

fn ran(host: &dyn Host, cmd: Cmd) -> Result<(), String> {
    let shown = cmd.line();
    match host.run(&cmd) {
        Ok(out) if out.success() => Ok(()),
        Ok(out) => Err(format!("`{shown}` failed: {}", out.stderr_str().trim())),
        Err(e) => Err(format!("`{shown}` could not run: {e}")),
    }
}

/// Do an action. Returns the undo text of what it did, where there is a way back again.
///
/// # Errors
/// What stopped it, in words; what was done before that stays done.
pub fn run(cx: &Cx<'_>, action: &Action) -> Result<Option<String>, String> {
    let host = cx.host.as_ref();
    let back = action.inverse().map(command);
    match action {
        Action::KumaDefault { notification, on } => {
            let mut kuma = kuma(cx)?;
            crate::monitors::alerts::set_default(&mut kuma, notification, *on)?;
        }
        Action::KumaNotificationGone { notification } => {
            let mut kuma = kuma(cx)?;
            let id = kuma
                .notifications()?
                .into_iter()
                .find(|n| &n.name == notification)
                .map(|n| n.id)
                .ok_or_else(|| format!("Uptime Kuma has no notification \"{notification}\": nothing to delete"))?;
            kuma.delete_notification(id)?;
        }
        Action::KumaStatusPageGone { slug } => kuma(cx)?.delete_status_page(slug)?,
        Action::KumaMonitorBack { copy } => {
            let text = cx.host.read_to_string(Path::new(copy)).map_err(|e| format!("cannot read {copy}: {e}"))?;
            let kept: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| format!("{copy} does not read: {e}"))?;
            let mut monitor = kept["monitor"].clone();
            if let Some(fields) = monitor.as_object_mut() {
                // Kuma gives it a new id; its tags are put on by the one who made it
                for key in ["id", "tags", "path", "pathName", "childrenIDs"] {
                    fields.remove(key);
                }
            }
            kuma(cx)?.add_monitor(monitor)?;
        }
        Action::CloudflareRecord { zone, made, before } => {
            let api = cloudflare(cx)?;
            if let Some(id) = made {
                api.delete_record(zone, id).map_err(|e| e.to_string())?;
            }
            if let Some(before) = before {
                let mut record = before.clone();
                if let Some(fields) = record.as_object_mut() {
                    for key in ["id", "zone_id", "zone_name", "created_on", "modified_on", "meta", "locked"] {
                        fields.remove(key);
                    }
                }
                api.create_record(zone, &record).map_err(|e| e.to_string())?;
            }
        }
        Action::CloudflarePatch { zone, id, fields } => {
            cloudflare(cx)?.patch_record(zone, id, fields).map_err(|e| e.to_string())?;
        }
        Action::CloudflareAccess { kind, copy } => {
            let api = cloudflare(cx)?;
            let text = host.read_to_string(Path::new(copy)).map_err(|e| format!("cannot read the copy {copy}: {e}"))?;
            let mut body: serde_json::Value =
                serde_json::from_str(&text).map_err(|e| format!("the copy {copy} is not JSON: {e}"))?;
            if let Some(fields) = body.as_object_mut() {
                for key in ["id", "uid", "created_at", "updated_at", "aud"] {
                    fields.remove(key);
                }
            }
            let account =
                api.first_account().map_err(|e| e.to_string())?.ok_or("the Cloudflare token reaches no account")?;
            api.create_access(&account, kind, &body).map_err(|e| e.to_string())?;
        }
        Action::AdGuardRewrite { name, made, before } => {
            let client = adguard(cx)?;
            if let Some(made) = made {
                client.remove_rewrite_to(name, made).map_err(|e| e.to_string())?;
            }
            if let Some(before) = before {
                let address: std::net::IpAddr =
                    before.parse().map_err(|_| format!("{before} is not an address AdGuard Home can be given"))?;
                client.add_rewrite(name, address).map_err(|e| e.to_string())?;
            }
        }
        Action::AdGuardDhcpOff => adguard(cx)?.dhcp_off().map_err(|e| e.to_string())?,
        Action::ConfigRemove { section, key, item } => {
            crate::init::edit::apply(host, &cx.loaded.paths, |text| {
                crate::init::edit::remove(text, section, key, item)
            })
            .map_err(|e| e.to_string())?;
        }
        Action::ConfigAdd { section, key, item } => {
            crate::init::edit::apply(host, &cx.loaded.paths, |text| {
                crate::init::edit::append(text, section, key, item)
            })
            .map_err(|e| e.to_string())?;
        }
        Action::ConfigSet { section, key, value } => {
            crate::init::edit::apply(host, &cx.loaded.paths, |text| match value {
                Some(value) => crate::init::edit::set(text, section, key, value),
                None => crate::init::edit::unset(text, section, key),
            })
            .map_err(|e| e.to_string())?;
        }
        Action::Setting { key, value, .. } => match value {
            Some(value) => cx.db.set_setting(key, value),
            None => cx.db.unset_setting(key),
        },
        Action::Kept { ids, kept } => crate::clean::keep(cx.db, ids, *kept),
        Action::Restored { path } => {
            let restic = crate::backup::offsite::Restic::new(cx.host, &cx.loaded.config.backup.offsite)
                .map_err(|e| e.to_string())?;
            let out = restic
                .run(&["restore", "latest", "--path", path.as_str(), "--include", path.as_str(), "--target", "/"], None)
                .map_err(|e| format!("restic could not run: {e}"))?;
            if out.status != 0 || !host.exists(Path::new(path)) {
                return Err(format!(
                    "the backup no longer holds {path} (it keeps a snapshot only as long as `backup.offsite.keep` says): {}",
                    out.stderr_str().trim()
                ));
            }
        }
        Action::VolumeBack { name } => ran(host, Cmd::new("docker").args(["volume", "create", name.as_str()]))?,
        Action::ContainerBack { name, export } => {
            let read = |file: &str| {
                host.read_to_string(&Path::new(export).join(file))
                    .map_err(|e| format!("cannot read {export}/{file}: {e}"))
            };
            let described: serde_json::Value =
                serde_json::from_str(&read("container.json")?).map_err(|e| format!("{export}/container.json: {e}"))?;
            let image = format!("moi-restored/{}", name.to_lowercase());
            ran(host, Cmd::new("docker").args(["import", &format!("{export}/files.tar"), image.as_str()]))?;
            let mut spec = described["Config"].clone();
            spec["Image"] = serde_json::Value::String(image);
            spec["HostConfig"] = described["HostConfig"].clone();
            crate::docker::Docker::new(cx.host.clone()).create_container(name, &spec).map_err(|e| e.to_string())?;
            let _ = crate::init::remove_tree(host, Path::new(export));
        }
        Action::VmBack { export, .. } => {
            ran(host, Cmd::new("incus").args(["import", &format!("{export}/instance.tar.gz")]))?;
            let _ = crate::init::remove_tree(host, Path::new(export));
        }
        Action::Updated { back } => {
            crate::updates::put_back(cx, &crate::docker::Docker::new(cx.host.clone()), back)?;
        }
        Action::Remade { name, described } => {
            crate::updates::watchtower::remade(cx, &crate::docker::Docker::new(cx.host.clone()), name, described)?;
        }
        Action::All { all } => {
            for one in all {
                run(cx, one)?;
            }
        }
        _ => return local(cx.host, &cx.state.archive(), action),
    }
    Ok(back)
}

/// Do an action that needs nothing but the machine: what [`run`] does for those, and what `moi
/// restore --undo` does, where there may be no configuration yet.
///
/// # Errors
/// What stopped it, in words.
pub fn local(host_arc: &Arc<dyn Host>, archive: &Path, action: &Action) -> Result<Option<String>, String> {
    let host = host_arc.as_ref();
    let docker = || crate::docker::Docker::new(host_arc.clone());
    let back = action.inverse().map(command);
    match action {
        Action::File { path, copy } => {
            let path = Path::new(path);
            // the copy is read first: what is there now is kept too, so this is undone the same way, and
            // that keeping must not be what is put back
            let kept = match copy {
                Some(copy) => Some((
                    host.read(Path::new(copy)).map_err(|e| format!("cannot read the copy {copy}: {e}"))?,
                    host.metadata(Path::new(copy)).map(|m| m.mode & 0o7777).unwrap_or(0o644),
                )),
                None => None,
            };
            let again = keep_copy(host, archive, path);
            match kept {
                Some((bytes, mode)) => {
                    host.write(path, &bytes, mode).map_err(|e| format!("cannot write {}: {e}", path.display()))?;
                }
                None => {
                    if host.exists(path) {
                        host.remove_file(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
                    }
                }
            }
            return Ok(Some(again));
        }
        Action::Moved { now, was } => {
            ran(host, Cmd::new("mv").args(["-T", now.as_str(), was.as_str()]))?;
        }
        Action::LineBack { path, line } => {
            let file = Path::new(path);
            let mut text = host.read_to_string(file).unwrap_or_default();
            if !text.is_empty() && !text.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(line);
            text.push('\n');
            host.overwrite(file, text.as_bytes()).map_err(|e| format!("cannot write {path}: {e}"))?;
        }
        Action::LineGone { path, line } => {
            let file = Path::new(path);
            let text = host.read_to_string(file).map_err(|e| format!("cannot read {path}: {e}"))?;
            let kept: String = text.lines().filter(|l| l.trim_end() != line).map(|l| format!("{l}\n")).collect();
            let mode = host.metadata(file).map(|m| m.mode & 0o7777).unwrap_or(0o600);
            host.write(file, kept.as_bytes(), mode).map_err(|e| format!("cannot write {path}: {e}"))?;
        }
        Action::Unit { unit, active, enabled } => {
            match enabled {
                Some(true) => ran(host, Cmd::new("systemctl").args(["enable", unit.as_str()]))?,
                Some(false) => ran(host, Cmd::new("systemctl").args(["disable", unit.as_str()]))?,
                None => {}
            }
            match active {
                Some(true) => ran(host, Cmd::new("systemctl").args(["start", unit.as_str()]))?,
                Some(false) => ran(host, Cmd::new("systemctl").args(["stop", unit.as_str()]))?,
                None => {}
            }
        }
        Action::Container { name, running } => {
            let docker = docker();
            if *running { docker.start(name) } else { docker.stop(name) }.map_err(|e| e.to_string())?;
        }
        Action::ContainerGone { name } => docker().remove_container(name).map_err(|e| e.to_string())?,
        Action::Joined { network, container, joined } => {
            let docker = docker();
            if *joined {
                docker.network_connect(network, container).map_err(|e| e.to_string())?;
            } else {
                docker.network_disconnect(network, container).map_err(|e| e.to_string())?;
            }
        }
        Action::NetworkGone { name } => docker().remove_network(name).map_err(|e| e.to_string())?,
        Action::ComposeStopped { dir } => {
            ran(host, Cmd::new("docker").args(["compose", "--project-directory", dir.as_str(), "stop"]))?;
        }
        Action::Compose { dir } => {
            ran(host, Cmd::new("docker").args(["compose", "--project-directory", dir.as_str(), "up", "-d"]))?;
        }
        Action::Mode { path, mode } => {
            host.set_mode(Path::new(path), *mode).map_err(|e| format!("cannot change {path}: {e}"))?;
        }
        Action::Hostname { name } => ran(host, Cmd::new("hostnamectl").args(["set-hostname", name.as_str()]))?,
        Action::Timezone { name } => ran(host, Cmd::new("timedatectl").args(["set-timezone", name.as_str()]))?,
        Action::Crontab { user, text: Some(text) } => {
            ran(host, Cmd::new("crontab").args(["-u", user.as_str(), "-"]).stdin(text.clone().into_bytes()))?;
        }
        Action::Crontab { user, text: None } => ran(host, Cmd::new("crontab").args(["-u", user.as_str(), "-r"]))?,
        Action::DirGone { path } => {
            let path = Path::new(path);
            if host.read_dir(path).is_ok_and(|names| names.is_empty()) {
                host.remove_dir(path).map_err(|e| format!("cannot remove {}: {e}", path.display()))?;
            }
        }
        Action::Reload { unit } => ran(host, Cmd::new("systemctl").args(["reload", unit.as_str()]))?,
        Action::UserGone { user } => {
            let force = crate::ssh::is_second_name(host, user).then_some("-f");
            ran(host, Cmd::new("userdel").args(force).arg(user.as_str()))?
        }
        Action::Unpack { archive } => ran(host, Cmd::new("tar").args(["-xzf", archive.as_str(), "-C", "/"]))?,
        Action::Packages { remove } => {
            let system = crate::system::detect(host);
            let manager = system.installer(host)?;
            let names: Vec<&str> = remove.iter().map(String::as_str).collect();
            ran(host, manager.remove(&names))?;
        }
        Action::Storage { kind, name } => {
            let cmd = match kind {
                StorageKind::Raid if name.is_empty() => Cmd::new("mdadm").args(["--stop", "--scan"]),
                StorageKind::Raid => Cmd::new("mdadm").args(["--stop", name.as_str()]),
                StorageKind::Zfs => Cmd::new("zpool").args(["export", name.as_str()]),
                StorageKind::Lvm if name.is_empty() => Cmd::new("vgchange").arg("-an"),
                StorageKind::Lvm => Cmd::new("vgchange").args(["-an", name.as_str()]),
            };
            ran(host, cmd)?;
        }
        Action::All { all } => {
            for one in all {
                local(host_arc, archive, one)?;
            }
        }
        _ => return Err(format!("{} needs moi's configuration: `moi undo` does it", action.describe())),
    }
    Ok(back)
}

fn kuma(cx: &Cx<'_>) -> Result<crate::monitors::kuma::Kuma, String> {
    crate::monitors::connect(cx.host, &cx.loaded.config).map_err(|e| e.to_string())
}

fn cloudflare(cx: &Cx<'_>) -> Result<crate::cloudflare::Api, String> {
    let token = cx
        .loaded
        .config
        .cloudflare
        .api_token
        .clone()
        .ok_or("there is no Cloudflare token: `moi init domain` asks for one")?;
    Ok(crate::cloudflare::Api::new(cx.host, token))
}

fn adguard(cx: &Cx<'_>) -> Result<crate::adguard::Client, String> {
    crate::house::session(cx, &crate::docker::Docker::new(cx.host.clone())).map(|(_, client)| client)
}

/// Whether an undo text is one of the two kinds a change may have: `none…` (nothing to undo, or it
/// cannot be undone, and why), or a moi command in backticks first, which moi's own command line
/// accepts. Every stored change is held to it in a debug build ([`crate::talk::store`]), and
/// `tests/suite/talk.rs` holds every undo text in the source to it.
///
/// # Errors
/// What is wrong with it.
pub fn is_a_moi_command(text: &str) -> Result<(), String> {
    if text.starts_with("none") {
        return Ok(());
    }
    let Some(rest) = text.strip_prefix("`moi ") else {
        return Err(format!("an undo starts with a moi command in backticks, or with \"none\": {text}"));
    };
    let Some(end) = rest.find('`') else { return Err(format!("the command has no closing backtick: {text}")) };
    let words = crate::cli::split_words(&rest[..end]);
    crate::cli::parses(&words).map_err(|e| format!("`moi {}` is not a command moi knows: {e}", &rest[..end]))
}

/// The changes of the run `by`, taken from `host` for showing and keeping: what devbox's library
/// changed names devbox's commands as typed by itself (`` `devbox down` ``), which under moi are
/// `` `moi devbox down` `` (devbox's own `commands::typed` does this for what it prints, not for the
/// changes it records).
pub fn taken(host: &dyn crate::host::Host, by: &str) -> Vec<crate::talk::Change> {
    let mut changes = host.changes().take_by(by);
    for change in &mut changes {
        if let Some(undo) = &mut change.undo {
            *undo = undo.replace("`devbox ", "`moi devbox ");
        }
    }
    changes
}
