//! The cleanup: what is left on a server that is nobody's, shown with what it costs, and removed only
//! after the user said so (ARCHITECTURE.md § Cleanup).
//!
//! Leftover is decided by ownership, never by recognising a tool: what is moi's, the system's, a
//! workload's or was kept before is not looked at any further. Everything else is listed in three
//! classes: marked for removal, shown, and data. What is removed goes into one archive first, except
//! data, which is removed only after the name of its group was typed.

mod docker;
pub mod files;
pub mod held;
pub mod names;
pub mod replaced;
pub mod stacks;
mod works;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::audit::human;
use crate::config::Config;
use crate::docker::Docker;
use crate::host::{self, Host};
use crate::state::StateDir;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

/// What the user chose to keep when asked (the `settings` table).
const KEPT: &str = "clean.kept";
/// What the daily look found, for the screen.
const STANDING: &str = "clean.standing";
/// What the cleanup of the daily job last did, for the screen.
const DAILY: &str = "clean.daily";

/// How an item is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    /// Proposed for removal: a yes removes it.
    Marked,
    /// Shown with what it costs; removed only when the user marks it.
    Shown,
    /// Holds data: never marked, never archived, removed only after its group's name was typed, and
    /// offered only after a full backup in the same run.
    Data,
}

/// How an item goes (ARCHITECTURE.md § Cleanup, the table of what goes when).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum Goes {
    /// With the daily cleanup: nothing uses it, and it cannot work or comes back by itself.
    Daily,
    /// At the first cleanup after an off-site backup that holds it: it holds data.
    AfterBackup,
    /// After one question, the first time it is found: somebody wrote it, and it still works.
    Asked,
}

impl Goes {
    fn of(class: Class, group: &str) -> Self {
        match class {
            Class::Marked => Self::Daily,
            Class::Data => Self::AfterBackup,
            Class::Shown if ["packages nothing needs", "large logs", "the journal"].contains(&group) => Self::Daily,
            Class::Shown => Self::Asked,
        }
    }
}

/// How an item is removed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Action {
    /// Files, after the units among them were stopped and disabled.
    Files {
        files: Vec<String>,
        units: Vec<String>,
    },
    /// One line of a crontab.
    CronLine {
        file: String,
        line: String,
    },
    Container(String),
    Image(String),
    Network(String),
    Volume(String),
    BuildCache,
    /// These packages, which nothing needs.
    Packages(Vec<String>),
    /// A log: one that is still written to is emptied, an older generation deleted.
    Log {
        path: String,
        live: bool,
    },
    Journal,
    Vm(String),
    Tree(String),
    /// A directory with everything in it, which goes into the archive first.
    Stack(String),
}

/// What something that runs uses.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Use {
    pub since: i64,
    pub memory: u64,
    /// Thousandths of one processor, on average since it started.
    pub processor: u64,
}

/// One thing that is nobody's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    /// Stays the same from one look to the next (`cron:/etc/cron.d/x`).
    pub id: String,
    pub class: Class,
    pub group: &'static str,
    pub what: String,
    /// What removing it frees, where that is known.
    pub size: Option<u64>,
    /// What starts it.
    pub starts: String,
    pub last_ran: Option<i64>,
    pub running: Option<Use>,
    /// What goes with it: the scripts only it starts.
    pub with: Vec<(String, u64)>,
    pub note: String,
    /// How it goes: with the daily cleanup, once a backup holds it, or after the user's answer.
    pub goes: Goes,
    /// Where its data is on this machine, where that is not said by what it is (a volume's files).
    #[serde(skip)]
    pub(crate) data: Option<String>,
    #[serde(skip)]
    pub(crate) action: Action,
}

impl Item {
    pub(crate) fn new(id: String, class: Class, group: &'static str, what: String, action: Action) -> Self {
        Self {
            id,
            class,
            group,
            what,
            size: None,
            starts: String::new(),
            last_ran: None,
            running: None,
            with: Vec::new(),
            note: String::new(),
            goes: Goes::of(class, group),
            data: None,
            action,
        }
    }

    /// Everything removing it frees.
    pub fn bytes(&self) -> u64 {
        self.size.unwrap_or(0) + self.with.iter().map(|(_, size)| size).sum::<u64>()
    }
}

/// What a look found.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Survey {
    pub server: String,
    pub items: Vec<Item>,
    /// What was looked at and is never offered, with whose it is: the reason it is not in `items`.
    pub never: Vec<(String, String)>,
    /// What the user kept before.
    pub kept: Vec<String>,
    /// What the user kept and is not left over now, though it is still on this server or moi
    /// cannot tell: something uses it again.
    pub kept_gone: Vec<String>,
    /// What the user kept and is on this server no more, by the key it is kept under.
    #[serde(skip)]
    pub(crate) kept_missing: Vec<String>,
    /// Nothing says which files packages own: every file counts as the system's.
    pub ownership_unknown: bool,
    /// The server's zone, for the times a person reads.
    #[serde(skip)]
    pub(crate) zone: Option<crate::daemon::zone::Zone>,
}

/// The groups, in the order they are listed.
const GROUPS: &[(&str, Class)] = &[
    ("cron jobs", Class::Marked),
    ("timers and units", Class::Marked),
    ("firewall tools moi replaces", Class::Marked),
    ("copies left in /etc", Class::Marked),
    ("containers moi replaces", Class::Marked),
    ("images nothing uses", Class::Marked),
    ("networks nothing uses", Class::Marked),
    ("build cache", Class::Marked),
    ("finished task containers", Class::Marked),
    ("services somebody wrote", Class::Shown),
    ("images built here", Class::Shown),
    (stacks::GROUP, Class::Shown),
    ("packages nothing needs", Class::Shown),
    ("large logs", Class::Shown),
    ("the journal", Class::Shown),
    ("stopped containers", Class::Data),
    ("unused volumes", Class::Data),
    ("other VMs", Class::Data),
    ("directories nothing owns", Class::Data),
];

/// A time as a person on the server reads it: local, with the zone's name (`2026-11-26 12:00 EST`).
fn when(zone: Option<&crate::daemon::zone::Zone>, at: i64) -> String {
    match zone {
        Some(zone) => zone.stamp(at),
        None => {
            let text =
                host::format_rfc3339(std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(at).unwrap_or(0)));
            format!("{} UTC", text.get(..16).unwrap_or(&text).replace('T', " "))
        }
    }
}

/// What something an app left is, where moi's own replaced that app: the words of its line.
fn left_by(zone: Option<&crate::daemon::zone::Zone>, container: &str, one: &replaced::Replaced) -> String {
    format!("left by {} (the container {container}), which moi's own replaced on {}", one.app, when(zone, one.at))
}

/// Look at the machine. Nothing on it is changed; what moi's own replaced and is in use again or
/// gone leaves moi's record of it.
pub fn survey(host: &Arc<dyn Host>, config: &Config, state: &StateDir, db: Option<&Db>) -> Survey {
    let mut survey = Survey {
        server: config.server.name.clone(),
        zone: Some(crate::daemon::zone::load(host.as_ref())),
        ..Survey::default()
    };
    let kept: BTreeSet<String> = db.map(kept_ids).unwrap_or_default();
    let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(120));
    let docker = engine.ping();
    let containers = if docker { engine.containers_inspect().unwrap_or_default() } else { Vec::new() };
    // what a Swarm runs, at any number of replicas (a server without one has none); `None` where
    // Docker did not answer
    let services = docker.then(|| engine.services().unwrap_or_default());
    files::survey(host, config, state, (&containers, services.as_deref()), db, &mut survey);
    if docker {
        docker::survey(&engine, config, db, &containers, &mut survey);
    }
    // what the user kept before is theirs, also a directory that is known now as a Compose project
    let mut kept = kept;
    for item in &survey.items {
        if item.id.strip_prefix("stack:").is_some_and(|path| kept.remove(&format!("dir:{path}"))) {
            kept.insert(item.id.clone());
        }
    }
    survey.kept = survey.items.iter().filter(|i| kept.contains(&i.id)).map(|i| i.what.clone()).collect();
    // a key into the devbox is no leftover: it is kept for as long as it is let in
    let (keys, rest): (Vec<&String>, Vec<&String>) = kept.iter().partition(|id| id.starts_with("key:"));
    if let Some(db) = db {
        let (there, gone): (Vec<&String>, Vec<&String>) =
            keys.into_iter().partition(|id| crate::devbox::has_key(host.as_ref(), config, db, named(id)));
        survey.kept.extend(there.into_iter().map(|id| shown(id)));
        survey.kept_missing.extend(gone.into_iter().cloned());
    }
    let absent: Vec<&String> = rest.into_iter().filter(|id| !survey.items.iter().any(|i| &i.id == *id)).collect();
    if !absent.is_empty() {
        let docker = docker.then_some(&engine);
        let (missing, unused): (Vec<&String>, Vec<&String>) =
            absent.into_iter().partition(|id| missing(host.as_ref(), docker, &containers, id));
        survey.kept_missing.extend(missing.into_iter().cloned());
        survey.kept_gone = unused.into_iter().map(|id| shown(id)).collect();
    }
    survey.items.retain(|i| !kept.contains(&i.id));
    // a yes to one too large for the archive: it goes as data does, once a backup holds it
    let agreed: BTreeSet<String> = db.map(agreed).unwrap_or_default();
    for item in survey.items.iter_mut().filter(|i| agreed.contains(&i.id)) {
        if let Action::Stack(dir) = &item.action {
            item.action = Action::Tree(dir.clone());
            (item.class, item.goes) = (Class::Data, Goes::AfterBackup);
        }
    }
    let place = |i: &Item| GROUPS.iter().position(|(g, _)| *g == i.group).unwrap_or(usize::MAX);
    survey.items.sort_by(|a, b| place(a).cmp(&place(b)).then_with(|| a.what.cmp(&b.what)));
    survey
}

impl Survey {
    /// What removing everything marked would free.
    pub fn marked_bytes(&self) -> u64 {
        self.items.iter().filter(|i| i.class == Class::Marked).map(Item::bytes).sum()
    }

    /// The list, as `moi clean` shows it: what is left over, in the three ways it goes, each data
    /// item with whether a backup holds it.
    pub fn list(&self, host: &dyn Host, config: &Config, state: &StateDir, db: &Db) -> String {
        let mut out = String::new();
        if self.items.is_empty() {
            let _ = writeln!(out, "Nothing is left over on {}.", self.server);
        } else {
            let _ = writeln!(
                out,
                "Left over on {}: what is not moi's, not the system's and not a running app's.",
                self.server
            );
        }
        for goes in [Goes::Daily, Goes::AfterBackup, Goes::Asked] {
            let of_kind: Vec<&Item> = self.items.iter().filter(|i| i.goes == goes).collect();
            if of_kind.is_empty() {
                continue;
            }
            let total: u64 = of_kind.iter().map(|i| i.bytes()).sum();
            let _ = writeln!(
                out,
                "\n{} ({})",
                match goes {
                    Goes::Daily => "Goes with the daily cleanup, into moi's archive first",
                    Goes::AfterBackup => "Holds data: goes with the daily cleanup once an off-site backup holds it",
                    Goes::Asked => "Still works: moi asks once whether it goes, at a terminal",
                },
                human(total)
            );
            let mut group = "";
            for item in of_kind {
                if item.group != group {
                    group = item.group;
                    let _ = writeln!(out, "  {group}");
                }
                let size = item.size.map_or_else(|| "size not known".to_string(), human);
                let _ = writeln!(out, "    {}  {size}", item.what);
                let mut facts: Vec<String> = Vec::new();
                if !item.starts.is_empty() {
                    facts.push(item.starts.clone());
                }
                if let Some(at) = item.last_ran {
                    facts.push(format!("last ran {}", when(self.zone.as_ref(), at)));
                }
                if let Some(used) = &item.running {
                    facts.push(format!(
                        "running since {}, {} of memory, {}.{} % of a processor",
                        when(self.zone.as_ref(), used.since),
                        human(used.memory),
                        used.processor / 10,
                        used.processor % 10
                    ));
                }
                if !item.note.is_empty() {
                    facts.push(item.note.clone());
                }
                if goes == Goes::AfterBackup {
                    facts.push(match held::holds(host, config, state, db, item) {
                        Ok(held) => format!("the backup of {} holds it", when(self.zone.as_ref(), held.at)),
                        Err(why) => why,
                    });
                }
                if !facts.is_empty() {
                    let _ = writeln!(out, "          {}", facts.join("; "));
                }
                for (path, size) in &item.with {
                    let _ = writeln!(out, "          with {path}  {}", human(*size));
                }
            }
        }
        if !self.items.is_empty() {
            let _ =
                writeln!(out, "\n`moi keep <name>` keeps one of these as yours: the cleanup leaves it from then on.");
        }
        if !self.kept.is_empty() {
            let _ = writeln!(out, "\nKept by you, and left alone (`moi keep --list`): {}.", self.kept.join(", "));
        }
        if self.ownership_unknown {
            let _ = writeln!(
                out,
                "\nNo file is removed: nothing here says which files the system's packages own, so every file counts as the system's."
            );
        }
        out
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What a cleanup did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Done {
    pub removed: Vec<String>,
    /// What could not be removed, and why.
    pub failed: Vec<(String, String)>,
    pub freed: u64,
    /// Where what was removed is kept.
    pub archive: Option<PathBuf>,
    /// The undo that puts back what the archive holds.
    pub undo: Option<String>,
    /// When the backup started that holds the data removed.
    pub held_at: Option<i64>,
}

/// Remove a directory the user said goes (`moi audit`'s question): every file in it into moi's
/// archive first, a change with the undo that unpacks it. False when nothing was removed.
pub fn remove_directory(
    host: &Arc<dyn Host>,
    state: &StateDir,
    db: &Db,
    dir: &str,
    said: &str,
    out: &mut dyn std::io::Write,
) -> bool {
    let files: Vec<String> =
        crate::snapshot::walk_files(host.as_ref(), Path::new(dir), &crate::snapshot::Walk::default())
            .into_iter()
            .map(|file| file.display().to_string())
            .collect();
    let id = format!("directory:{dir}");
    let mut item = Item::new(
        id,
        Class::Marked,
        "directories you removed",
        format!("directory {dir}"),
        Action::Files { files, units: Vec::new() },
    );
    item.size = Some(crate::backup::run::tree_size(host.as_ref(), Path::new(dir)));
    let engine = Docker::new(Arc::clone(host));
    let removal = Removal { host, engine: &engine, state, db, said };
    let mut done = Done::default();
    if !removal.archive_and_take(&[&item], &mut done, out) || !done.failed.is_empty() {
        return false;
    }
    // the directories themselves, empty now
    let _ = crate::init::remove_tree(host.as_ref(), Path::new(dir));
    true
}

/// The archive while it is written.
struct Pack<'a> {
    host: &'a dyn Host,
    tar: tar::Builder<flate2::write::GzEncoder<Box<dyn std::io::Write + Send>>>,
    /// How many files went in.
    wanted: usize,
}

impl Pack<'_> {
    fn put(&mut self, name: &str, mode: u32, data: &[u8]) -> std::io::Result<()> {
        let mut header = tar::Header::new_gnu();
        header.set_entry_type(tar::EntryType::Regular);
        header.set_mode(mode);
        header.set_mtime(u64::try_from(host::unix_seconds(self.host.now())).unwrap_or(0));
        header.set_size(data.len() as u64);
        self.wanted += 1;
        self.tar.append_data(&mut header, name, data)
    }

    /// A file of the machine, under the path it has.
    fn file(&mut self, path: &str) -> Result<(), String> {
        let data = self.host.read(Path::new(path)).map_err(|e| format!("cannot read {path}: {e}"))?;
        let mode = self.host.metadata(Path::new(path)).map_or(0o644, |m| m.mode & 0o7777);
        self.put(path.trim_start_matches('/'), mode, &data).map_err(|e| format!("cannot keep {path}: {e}"))
    }

    /// A directory with everything below it, each with its owner: what an undo puts back is as it was.
    /// A socket, a device and a pipe are not kept: what listens makes them again.
    fn tree(&mut self, dir: &Path) -> Result<(), String> {
        let failed = |path: &Path, e: std::io::Error| format!("cannot keep {}: {e}", path.display());
        let mut stack = vec![dir.to_path_buf()];
        while let Some(path) = stack.pop() {
            let meta = self.host.symlink_metadata(&path).map_err(|e| failed(&path, e))?;
            let mut header = tar::Header::new_gnu();
            header.set_mode(meta.mode);
            header.set_uid(u64::from(meta.uid));
            header.set_gid(u64::from(meta.gid));
            header.set_mtime(u64::try_from(host::unix_seconds(meta.mtime)).unwrap_or(0));
            header.set_size(0);
            let name = path.strip_prefix("/").unwrap_or(&path);
            match meta.kind {
                host::FileKind::Dir => {
                    header.set_entry_type(tar::EntryType::Directory);
                    self.tar.append_data(&mut header, name, std::io::empty()).map_err(|e| failed(&path, e))?;
                    let below = self.host.read_dir(&path).map_err(|e| failed(&path, e))?;
                    stack.extend(below.into_iter().map(|entry| path.join(entry)));
                }
                host::FileKind::File => {
                    let data = self.host.read(&path).map_err(|e| failed(&path, e))?;
                    header.set_entry_type(tar::EntryType::Regular);
                    header.set_size(data.len() as u64);
                    self.tar.append_data(&mut header, name, data.as_slice()).map_err(|e| failed(&path, e))?;
                }
                host::FileKind::Symlink => {
                    let target = self.host.read_link(&path).map_err(|e| failed(&path, e))?;
                    header.set_entry_type(tar::EntryType::Symlink);
                    self.tar.append_link(&mut header, name, &target).map_err(|e| failed(&path, e))?;
                }
                _ => continue,
            }
            self.wanted += 1;
        }
        Ok(())
    }
}

/// Put what is about to be removed into one archive: the files as they are, and of what Docker holds
/// its description. Returns the archive's path once it is written and can be read back whole.
/// Everything of `items` into one archive, first. What Docker no longer has (removed between the
/// list and the yes) is gone already: it is returned by its id, and never stops the rest: one
/// image gone must not make the whole cleanup remove nothing.
fn archive(
    host: &Arc<dyn Host>,
    state: &StateDir,
    engine: &Docker,
    items: &[&Item],
) -> Result<(PathBuf, Vec<String>), String> {
    let mut gone_already = Vec::new();
    use flate2::Compression;
    use flate2::write::GzEncoder;
    let dir = state.archive().join("clean");
    host.create_dir_all(&dir, 0o700).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let stamp = host::format_rfc3339(host.now()).replace(':', "");
    // two archives of one second (what goes by itself, then what the user answered) are two files
    let target = (1..)
        .map(|n| dir.join(if n == 1 { format!("{stamp}.tar.gz") } else { format!("{stamp}-{n}.tar.gz") }))
        .find(|path| !host.exists(path))
        .unwrap_or_else(|| dir.join(format!("{stamp}.tar.gz")));
    let failed = |e: std::io::Error| format!("cannot write {}: {e}", target.display());
    let out = host.create(&target, 0o600).map_err(failed)?;
    let mut pack =
        Pack { host: host.as_ref(), tar: tar::Builder::new(GzEncoder::new(out, Compression::default())), wanted: 0 };
    let mut readme = format!(
        "Removed by `moi clean` on {}. Each file is here under the path it had:\n  tar -xzf {} -C / <path without the leading />\nputs one back. What Docker held is under docker/ as Docker described it.\n\n",
        host::format_rfc3339(host.now()),
        target.display()
    );
    for item in items {
        let _ = writeln!(readme, "{}: {}", item.group, item.what);
        match &item.action {
            Action::Files { files, .. } => {
                for path in files {
                    pack.file(path)?;
                    let _ = writeln!(readme, "  {path}");
                }
            }
            Action::CronLine { file, line } => {
                pack.file(file)?;
                let _ = writeln!(readme, "  the line `{line}` of {file} (the file is here as it was)");
            }
            Action::Log { path, .. } => {
                pack.file(path)?;
                let _ = writeln!(readme, "  {path}");
            }
            Action::Container(id) | Action::Image(id) | Action::Network(id) => {
                let (kind, described) = match &item.action {
                    Action::Container(_) => ("containers", engine.container(id)),
                    Action::Image(_) => ("images", engine.image(id)),
                    _ => ("networks", engine.network(id)),
                };
                let described = match described {
                    Ok(described) => described,
                    Err(e) if e.is_not_found() => {
                        gone_already.push(item.id.clone());
                        continue;
                    }
                    Err(e) => return Err(format!("cannot describe {}: {e}", item.what)),
                };
                let name: String =
                    item.what.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' { c } else { '_' }).collect();
                let text = serde_json::to_string_pretty(&described).unwrap_or_default();
                pack.put(&format!("docker/{kind}/{name}.json"), 0o600, text.as_bytes()).map_err(failed)?;
                let _ = writeln!(readme, "  docker/{kind}/{name}.json");
            }
            Action::BuildCache => readme.push_str("  nothing to keep: a build makes it again\n"),
            Action::Packages(_) => {
                let _ = writeln!(readme, "  {} (the package manager installs them again)", item.note);
            }
            Action::Journal => readme.push_str("  older entries of the journal: not kept\n"),
            Action::Stack(dir) => {
                pack.tree(Path::new(dir))?;
                let _ = writeln!(readme, "  {dir}, with everything in it");
            }
            Action::Volume(_) | Action::Vm(_) | Action::Tree(_) => {}
        }
        for (path, _) in &item.with {
            pack.file(path)?;
            let _ = writeln!(readme, "  {path}");
        }
    }
    pack.put("README", 0o644, readme.as_bytes()).map_err(failed)?;
    let wanted = pack.wanted;
    let mut gz = pack.tar.into_inner().map_err(failed)?;
    gz.try_finish().map_err(failed)?;
    gz.get_mut().flush().map_err(failed)?;
    drop(gz);
    // an archive that cannot be read back is no archive
    let read = host.open(&target).map_err(failed)?;
    let mut back = tar::Archive::new(flate2::read::GzDecoder::new(read));
    let found = back.entries().map_err(failed)?.filter(Result::is_ok).count();
    if found != wanted {
        return Err(format!("{} holds {found} of {wanted} files", target.display()));
    }
    Ok((target, gone_already))
}

/// Remove one item. What it freed is what the look measured.
fn remove(host: &Arc<dyn Host>, engine: &Docker, item: &Item) -> Result<(), String> {
    let h = host.as_ref();
    let gone = |e: &std::io::Error| e.kind() == std::io::ErrorKind::NotFound;
    let delete = |path: &str| match h.remove_file(Path::new(path)) {
        Err(e) if !gone(&e) => Err(format!("cannot remove {path}: {e}")),
        _ => Ok(()),
    };
    match &item.action {
        Action::Files { files, units } => {
            if !units.is_empty() {
                // one that is not loaded or not enabled is fine
                let units: Vec<&str> = units.iter().map(String::as_str).collect();
                crate::system::switch_off(h, &units);
            }
            for path in files {
                delete(path)?;
            }
            if !units.is_empty() {
                let _ = h.run(&host::Cmd::new("systemctl").arg("daemon-reload"));
            }
            Ok(())
        }
        Action::CronLine { file, line } => {
            let text = h.read_to_string(Path::new(file)).map_err(|e| format!("cannot read {file}: {e}"))?;
            let rest: Vec<&str> = text.lines().filter(|l| l.trim() != line).collect();
            let mut out = rest.join("\n");
            out.push('\n');
            h.overwrite(Path::new(file), out.as_bytes()).map_err(|e| format!("cannot write {file}: {e}"))
        }
        // what Docker no longer has is gone already: that is what was wanted
        Action::Container(id) => engine.remove_container(id).or_else(gone_is_done).map_err(|e| e.to_string()),
        Action::Image(id) => engine.remove_image(id).or_else(gone_is_done).map_err(|e| e.to_string()),
        Action::Network(id) => engine.remove_network(id).or_else(gone_is_done).map_err(|e| e.to_string()),
        Action::Volume(name) => engine.remove_volume(name).or_else(gone_is_done).map_err(|e| e.to_string()),
        Action::BuildCache => engine.build_prune().map(|_| ()).map_err(|e| e.to_string()),
        Action::Packages(packages) => files::remove_packages(h, packages),
        Action::Log { path, live } => {
            if *live {
                h.overwrite(Path::new(path), b"").map_err(|e| format!("cannot empty {path}: {e}"))
            } else {
                delete(path)
            }
        }
        Action::Journal => files::limit_journal(h),
        Action::Vm(name) => {
            let out = h
                .run(&host::Cmd::new("incus").args(["delete", name.as_str()]).timeout(Duration::from_secs(300)))
                .map_err(|e| format!("cannot run incus: {e}"))?;
            if out.success() { Ok(()) } else { Err(out.stderr_str().trim().to_string()) }
        }
        Action::Tree(path) | Action::Stack(path) => {
            crate::init::remove_tree(h, Path::new(path)).map_err(|e| format!("cannot remove {path}: {e}"))
        }
    }
}

/// A removal Docker answers with "no such": gone already, which is done.
fn gone_is_done(e: crate::docker::DockerError) -> Result<(), crate::docker::DockerError> {
    if e.is_not_found() { Ok(()) } else { Err(e) }
}

/// What removes items, and the reason its changes give.
struct Removal<'a> {
    host: &'a Arc<dyn Host>,
    engine: &'a Docker,
    state: &'a StateDir,
    db: &'a Db,
    /// Why: the user's yes and where it was given, or the daily cleanup.
    said: &'a str,
}

/// Where what is removed can come back from.
enum Back<'a> {
    /// The archive moi wrote first, with the undo that unpacks it.
    Archive(&'a Path, &'a str),
    /// The off-site backup that holds it.
    Backup(&'a held::Held),
}

/// Whether the archive is how an item comes back: not what a pull, a build or the package manager
/// brings again, and not journal entries, which are not kept.
fn in_archive(item: &Item) -> bool {
    match &item.action {
        Action::Image(_) | Action::BuildCache | Action::Packages(_) | Action::Journal => false,
        Action::Container(_) => item.group != "finished task containers",
        _ => true,
    }
}

impl Removal<'_> {
    /// Everything into one archive first, then each removed: one that fails, or is gone already, never
    /// stops the others. False when the archive could not be written, and then
    /// nothing was removed.
    fn archive_and_take(&self, items: &[&Item], done: &mut Done, out: &mut dyn std::io::Write) -> bool {
        if items.is_empty() {
            return true;
        }
        match archive(self.host, self.state, self.engine, items) {
            Ok((path, gone_already)) => {
                // what the archive puts back is the user's from then on: the next cleanup leaves it
                let ids: Vec<String> = items.iter().filter(|i| in_archive(i)).map(|i| i.id.clone()).collect();
                let mut back = vec![crate::undo::Action::Unpack { archive: path.display().to_string() }];
                back.extend(files::as_they_ran(self.host.as_ref(), items));
                back.push(crate::undo::Action::Kept { ids, kept: true });
                let undo = crate::undo::command(crate::undo::Action::all(back));
                for item in items {
                    if gone_already.contains(&item.id) {
                        let _ = writeln!(out, "{} is gone already: nothing to do", item.what);
                        continue;
                    }
                    self.take(item, done, out, &Back::Archive(&path, &undo));
                }
                done.archive = Some(path);
                done.undo = Some(undo);
                true
            }
            Err(why) => {
                let _ = writeln!(
                    out,
                    "Nothing was removed: moi keeps a copy of everything before it removes it, and the archive could not be written ({why})."
                );
                done.failed.push(("moi's archive".to_string(), why));
                false
            }
        }
    }

    /// Remove one item, with the scripts only it started, each a change with its way back.
    fn take(&self, item: &Item, done: &mut Done, out: &mut dyn std::io::Write, back: &Back<'_>) {
        let host = self.host;
        // the way back of data is worked out while it is still there
        let restore = match back {
            Back::Backup(_) => held::way_back(self.state, item).map(crate::undo::command),
            Back::Archive(..) => None,
        };
        match remove(host, self.engine, item) {
            Ok(()) => {
                done.freed += item.size.unwrap_or(0);
                done.removed.push(item.what.clone());
                let gone = |what: &str, size: Option<u64>| {
                    let mut change = Change::new(Place::Server, what.to_string(), self.said.to_string())
                        .before(size.map_or_else(|| "left over".to_string(), |b| format!("left over, {}", human(b))));
                    change = match back {
                        Back::Archive(archive, undo) if in_archive(item) => {
                            change.copy(archive.display().to_string()).undo((*undo).to_string())
                        }
                        Back::Archive(..) => change.undo(match &item.action {
                            Action::Packages(_) => "none needed: the system's package manager installs them again",
                            Action::Journal => "none: the journal's older entries are not kept",
                            Action::Container(_) => "none needed: its service starts a new task when it needs one",
                            _ => "none needed: a pull or a build makes it again",
                        }),
                        Back::Backup(held) => change
                            .after(format!(
                                "removed; the backup of {} holds it",
                                when(Some(&crate::daemon::zone::load(host.as_ref())), held.at)
                            ))
                            .undo(restore.clone().unwrap_or_else(|| "none: moi cannot restore it".to_string())),
                    };
                    talk::changed(host.as_ref(), change);
                };
                gone(&item.what, item.size);
                if matches!(back, Back::Backup(_)) {
                    held::gone(host.as_ref(), self.state, self.db, item);
                }
                // the scripts only it started
                for (path, size) in &item.with {
                    match host.remove_file(Path::new(path)) {
                        Ok(()) => {
                            done.freed += size;
                            gone(path, Some(*size));
                        }
                        Err(e) => done.failed.push((path.clone(), e.to_string())),
                    }
                }
            }
            Err(why) => {
                let _ = writeln!(out, "not removed, and left as it was: {} ({why})", item.what);
                done.failed.push((item.what.clone(), why));
            }
        }
    }

    /// Remove what goes by itself: everything but data through the archive, and data once the backup
    /// holds it. What the last backup does not hold is handed to the next one; `backup` takes one
    /// now, where the caller has a way to. Returns what stays for now, each with why.
    fn sweep(
        &self,
        config: &Config,
        found: &Survey,
        done: &mut Done,
        out: &mut dyn std::io::Write,
        backup: Option<&mut dyn FnMut() -> bool>,
    ) -> Vec<(String, String)> {
        let h = self.host.as_ref();
        let data: Vec<&Item> = found.items.iter().filter(|i| i.goes == Goes::AfterBackup).collect();
        held::settle(h, self.state, self.db, &data);
        let daily: Vec<&Item> = found.items.iter().filter(|i| i.goes == Goes::Daily).collect();
        if !self.archive_and_take(&daily, done, out) {
            return Vec::new();
        }
        let holds = |item: &Item| held::holds(h, config, self.state, self.db, item);
        let offsite = config.backup.enabled && config.backup.offsite.enabled;
        let mut stays: Vec<(String, String)> = Vec::new();
        let mut handed = 0;
        for item in data.iter().filter(|i| holds(i).is_err()) {
            if !offsite {
                continue;
            }
            match held::want(self.host, self.state, self.db, item) {
                Ok(()) => handed += 1,
                Err(why) => stays.push((item.what.clone(), why)),
            }
        }
        if handed > 0
            && let Some(backup) = backup
        {
            let _ = writeln!(
                out,
                "A backup first: the last one does not hold {} that would go.",
                count(handed, "thing", "things")
            );
            if !backup() {
                let _ = writeln!(out, "The backup did not succeed, so nothing that holds data is removed.");
            }
        }
        let mut by: Option<i64> = None;
        for item in &data {
            if stays.iter().any(|(what, _)| what == &item.what) {
                continue;
            }
            match holds(item) {
                Ok(held) => {
                    by = Some(held.at);
                    self.take(item, done, out, &Back::Backup(&held));
                }
                Err(why) => stays.push((item.what.clone(), why)),
            }
        }
        done.held_at = by;
        stays
    }
}

/// What is the user's from now on, or no longer (`moi keep`, the answer to "Remove it?", an undo).
pub fn keep(db: &Db, ids: &[String], kept: bool) {
    let mut all = kept_ids(db);
    for id in ids {
        if kept {
            all.insert(id.clone());
        } else {
            all.remove(id);
        }
    }
    db.set_setting(KEPT, &serde_json::to_string(&all).unwrap_or_default());
}

/// What the user said yes to and is too large for moi's archive: it goes once a backup holds it.
const AGREED: &str = "clean.agreed";

fn agreed(db: &Db) -> BTreeSet<String> {
    db.setting(AGREED).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// Whether the user keeps what this id names.
pub(crate) fn is_kept(db: &Db, id: &str) -> bool {
    kept_ids(db).contains(id)
}

fn kept_ids(db: &Db) -> BTreeSet<String> {
    db.setting(KEPT).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// What an id says after its kind: the path, the unit or the name the user typed.
fn named(id: &str) -> &str {
    id.split_once(':').map_or(id, |(_, name)| name)
}

/// Whether what a kept id names is on this server no more. What cannot be asked (Docker does not
/// answer, a kind with no place to look) is never said to be gone.
fn missing(host: &dyn Host, docker: Option<&Docker>, containers: &[Value], id: &str) -> bool {
    let Some((kind, name)) = id.split_once(':') else { return false };
    // listed, and not among them
    let absent = |listed: Result<Vec<Value>, crate::docker::DockerError>, key: &str| {
        listed.is_ok_and(|all| !all.iter().any(|one| one[key].as_str() == Some(name)))
    };
    match kind {
        "copy" | "log" | "dir" | "stack" => !host.exists(Path::new(name)),
        // a line of a crontab is kept as `<file>:<command>`
        "cron" => !host.exists(Path::new(name.split(':').next().unwrap_or(name))),
        "unit" => !host.exists(&Path::new("/etc/systemd/system").join(name)),
        "image" => docker.is_some_and(|engine| absent(engine.images(), "Id")),
        "volume" => docker.is_some_and(|engine| absent(engine.volumes(), "Name")),
        "stopped" | "replaced" => {
            docker.is_some()
                && !containers.iter().any(|c| c["Name"].as_str().is_some_and(|n| n.trim_start_matches('/') == name))
        }
        _ => false,
    }
}

/// An id as a person reads it: the path, the unit or the name, and an image without a name as
/// `the image` with the start of its id.
pub(crate) fn shown(id: &str) -> String {
    match id.strip_prefix("image:sha256:") {
        Some(hex) => format!("the image {}", hex.get(..12).unwrap_or(hex)),
        None => id.strip_prefix("key:").map_or_else(|| named(id).to_string(), |key| format!("the devbox key {key}")),
    }
}

/// `moi keep <path|unit|container>`: what is left over under that name is the user's from now on,
/// a change with its undo. Returns what was kept, as the list names it.
///
/// # Errors
/// When nothing left over has that name.
pub fn keep_named(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    name: &str,
) -> Result<String, crate::error::Error> {
    let name = name.trim_end_matches('/');
    if let Some(key) = name.strip_prefix("key:") {
        return keep_key(host.as_ref(), config, db, key);
    }
    if kept_ids(db).iter().any(|id| named(id) == name) {
        return Ok(format!("{name} (kept before)"));
    }
    let found = survey(host, config, state, Some(db));
    let Some(item) = found.items.iter().find(|i| {
        named(&i.id) == name
            || i.what == name
            || i.what.rsplit(' ').next() == Some(name)
            || i.with.iter().any(|(path, _)| path == name)
    }) else {
        // a container that runs is not left over: what it wrote inside itself is what is kept as it
        // is, made again by its image (`moi audit` names this command for it)
        if !name.starts_with('/') && Docker::new(Arc::clone(host)).container(name).is_ok() {
            return Ok(if crate::audit::keep_rebuilt(host.as_ref(), db, name) {
                format!("what the container {name} wrote inside itself, which its image makes again")
            } else {
                format!("what the container {name} wrote inside itself (said before)")
            });
        }
        return Err(crate::error::Error::Usage(format!(
            "{name} is not among what is left over on this server, so there is nothing to keep: `moi clean` lists what is, and what is in use or the system's is never removed"
        )));
    };
    yours(host.as_ref(), state, db, item, format!("you ran `moi keep {name}`"));
    keep_standing(host.as_ref(), db, &survey(host, config, state, Some(db)));
    Ok(item.what.clone())
}

/// A thing that was nobody's is the user's from now on, a change with its undo.
fn yours(host: &dyn Host, state: &StateDir, db: &Db, item: &Item, why: String) {
    keep(db, std::slice::from_ref(&item.id), true);
    held::gone(host, state, db, item);
    talk::changed(
        host,
        Change::new(Place::Server, format!("whose {} is", item.what), why)
            .before("nobody's: the cleanup would remove it, or ask about it")
            .after("yours: the cleanup leaves it, and `moi keep --list` shows it")
            .undo(crate::undo::command(crate::undo::Action::Kept { ids: vec![item.id.clone()], kept: false })),
    );
}

/// `moi keep key:<name>`: a key into the devbox that is meant to be there, used or not. moi's screen
/// says no more that it was not used, a change with its undo.
fn keep_key(host: &dyn Host, config: &Config, db: &Db, name: &str) -> Result<String, crate::error::Error> {
    let (id, what) = (format!("key:{name}"), format!("the devbox key {name}"));
    if is_kept(db, &id) {
        return Ok(format!("{what} (kept before)"));
    }
    if !crate::devbox::has_key(host, config, db, name) {
        return Err(crate::error::Error::Usage(format!(
            "no key into the devbox is named {name}, so there is nothing to keep: `moi devbox ssh keys` lists them"
        )));
    }
    keep(db, std::slice::from_ref(&id), true);
    talk::changed(
        host,
        Change::new(Place::Server, what.clone(), format!("you ran `moi keep {}`", crate::devbox::key_word(&id)))
            .before("moi's screen says when it was not used for weeks")
            .after("yours to keep, used or not: moi's screen says nothing of it")
            .undo(crate::undo::command(crate::undo::Action::Kept { ids: vec![id], kept: false })),
    );
    Ok(what)
}

/// `moi keep --list`: what the user kept, as it is named, and what of it is no longer there.
pub fn kept_list(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
) -> (Vec<String>, Vec<String>, Vec<String>) {
    let found = survey(host, config, state, Some(db));
    // what is on this server no more is kept no more: nothing is left to keep
    keep(db, &found.kept_missing, false);
    let dropped: Vec<String> = found.kept_missing.iter().map(|id| shown(id)).collect();
    for what in &dropped {
        talk::changed(
            host.as_ref(),
            Change::new(Place::Server, what.clone(), "it is on this server no more, so nothing is left to keep")
                .before("kept as yours: the cleanup left it")
                .after("no longer kept")
                .undo("none needed: nothing is left to keep"),
        );
    }
    (found.kept, found.kept_gone, dropped)
}

/// Whether an item is too large for moi's archive.
fn large(item: &Item) -> bool {
    matches!(item.action, Action::Stack(_)) && item.bytes() > stacks::ARCHIVE_MOST
}

/// One question for each thing that is nobody's and still works, the first time it is found at a
/// terminal (`moi clean`, `moi doctor`, `moi init`): removed after a yes, into the archive first, a
/// change with its undo; a no keeps it as the user's, and it is not asked about again. An item gone
/// before the yes is said so. Everything else that is left over goes by itself.
pub fn offer_each(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    asked_in: &str,
    out: &mut dyn std::io::Write,
) -> Done {
    let mut done = Done::default();
    if !host.at_terminal() {
        return done;
    }
    let found = survey(host, config, state, Some(db));
    let mut yes: Vec<&Item> = Vec::new();
    for item in found.items.iter().filter(|i| i.goes == Goes::Asked) {
        let size = item.size.map(|b| format!(" ({})", human(b))).unwrap_or_default();
        let ran = item.last_ran.map(|at| format!(", last ran {}", when(found.zone.as_ref(), at))).unwrap_or_default();
        let question = Question::yes_no(
            format!("{}{size}", item.what),
            "Remove it?",
            "it is yours from now on: the cleanup leaves it, moi does not ask about it again, and `moi keep --list` shows it.",
        )
        // what starts it and why it is here, as `moi clean` lists them; never an empty reason
        .now({
            let said: Vec<&str> =
                [item.starts.as_str(), item.note.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
            if said.is_empty() {
                format!("{}{ran}. Nobody on this server owns it, and it still works.", item.what)
            } else {
                format!("{}: {}{ran}. Nobody on this server owns it, and it still works.", item.what, said.join("; "))
            }
        })
        .yes(if large(item) {
            "it is too large for moi's archive: the next off-site backup takes it along, and the daily cleanup removes it once that backup holds it.".to_string()
        } else { format!(
            "moi puts it into an archive in {} first, where it stays {}, then removes it{}.",
            state.archive().display(),
            crate::archive::age_words(config.archive.keep.as_secs()),
            if item.with.is_empty() {
                String::new()
            } else {
                format!(
                    ", with {} only it started",
                    item.with.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>().join(", ")
                )
            }
        )})
        .undo(if large(item) {
            "`moi keep` with its path keeps it until then; afterwards `moi undo` lists it with its code, which puts it back from the backup."
        } else {
            "`moi undo` lists it with its code afterwards, and `moi undo` with that code puts it back from the archive."
        });
        match talk::ask_yes_no(host.as_ref(), &question, false) {
            Some(true) if large(item) => {
                db.change_json(AGREED, |all: &mut BTreeSet<String>| {
                    all.insert(item.id.clone());
                });
                let _ = writeln!(
                    out,
                    "{}: {}.",
                    item.what,
                    if config.backup.enabled && config.backup.offsite.enabled {
                        "removed by the daily cleanup, once an off-site backup holds it"
                    } else {
                        "it stays, since no off-site backup is set up to hold it (`moi init backup`)"
                    }
                );
            }
            Some(true) => yes.push(item),
            Some(false) => {
                yours(host.as_ref(), state, db, item, format!("you said no to removing it in `{asked_in}`"));
            }
            None => break,
        }
    }
    if yes.is_empty() {
        return done;
    }
    let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(600));
    let said = format!("nobody owned it, and you said yes to removing it in `{asked_in}`");
    let by = Removal { host, engine: &engine, state, db, said: &said };
    by.archive_and_take(&yes, &mut done, out);
    if !done.removed.is_empty() {
        let _ = writeln!(
            out,
            "Removed {} left over, freeing {}: `moi undo` lists how to put each back.",
            done.removed.len(),
            human(done.freed)
        );
    }
    done
}

/// Remove one thing that is left over and still works, named by who runs this: that is the answer to its
/// question. Into the archive first, a change with its undo, like a yes at the terminal.
///
/// # Errors
/// When nothing of that name waits for an answer.
pub fn remove_one(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    name: &str,
    out: &mut dyn std::io::Write,
) -> Result<Done, crate::error::Error> {
    let found = survey(host, config, state, Some(db));
    let of = |i: &&Item| i.goes == Goes::Asked && (i.id == name || named(&i.id) == name || i.what == name);
    let Some(item) = found.items.iter().find(of) else {
        return Err(crate::error::Error::Usage(format!(
            "{name} is not among what waits for your answer, so nothing was removed: `moi clean` lists what is left over"
        )));
    };
    let mut done = Done::default();
    let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(600));
    let said = "nobody owned it, and you said to remove it";
    Removal { host, engine: &engine, state, db, said }.archive_and_take(&[item], &mut done, out);
    keep_standing(host.as_ref(), db, &survey(host, config, state, Some(db)));
    Ok(done)
}

/// `moi clean`: show what is left over and how each goes and, at a terminal, do now what the daily
/// cleanup would do, after one yes. `backup` takes a backup, and is called only when something that
/// would go holds data the last off-site backup does not hold as it is now. Without a terminal the
/// list is all there is.
pub fn run(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    backup: &mut dyn FnMut() -> bool,
    out: &mut dyn std::io::Write,
) -> (Survey, Done) {
    let found = survey(host, config, state, Some(db));
    let mut done = Done::default();
    let _ = write!(out, "{}", found.list(host.as_ref(), config, state, db));
    if !host.at_terminal() {
        return (found, done);
    }
    let goes: Vec<&Item> = found.items.iter().filter(|i| i.goes != Goes::Asked).collect();
    if !goes.is_empty() {
        let question = Question::yes_no(
            format!(
                "{} left over that go by themselves ({})",
                count(goes.len(), "thing", "things"),
                human(goes.iter().map(|i| i.bytes()).sum())
            ),
            "Remove them now?",
            "nothing is removed now: the daily cleanup removes them, as their lines above say.",
        )
        .now("each is left over: nothing on this server uses or starts it. Its line above says what it is, its size, what starts it and when it last ran.")
        .yes("moi puts what is not data into one archive first, then removes it. What holds data goes only when an off-site backup holds it as it is now: moi takes a backup first where the last one does not.")
        .undo("`moi undo` lists each removal with the code that puts it back: from moi's archive, or what held data from the backup");
        if talk::ask_yes_no(host.as_ref(), &question, false) == Some(true) {
            let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(600));
            let by = Removal {
                host,
                engine: &engine,
                state,
                db,
                said: "nothing on this server used it, and you said yes in `moi clean`",
            };
            let mut took = false;
            let mut taking = || {
                took = true;
                backup()
            };
            let stays = by.sweep(config, &found, &mut done, out, Some(&mut taking));
            if let Some(at) = done.held_at.filter(|_| !took) {
                let zone = crate::daemon::zone::load(host.as_ref());
                let _ = writeln!(
                    out,
                    "No backup was needed: the backup of {} holds everything removed here.",
                    crate::monitors::clock(&zone, at)
                );
            }
            for (what, why) in &stays {
                let _ = writeln!(out, "stays: {what} ({why})");
            }
            let _ = writeln!(out, "\nFreed {} on this server.", human(done.freed));
            if let (Some(path), Some(undo)) = (&done.archive, &done.undo) {
                let _ = writeln!(
                    out,
                    "What was removed and is not data is in {} (its README says what is in it): `moi archive` lists it, and {undo}.",
                    path.display()
                );
            }
        } else {
            let _ = writeln!(out, "Nothing was removed: everything listed stays as it is.");
        }
    }
    // what somebody wrote and still works: asked about once
    let asked = offer_each(host, config, state, db, "moi clean", out);
    done.removed.extend(asked.removed);
    done.failed.extend(asked.failed);
    done.freed += asked.freed;
    // what is left now, for the screen
    look(host, config, state, db);
    (found, done)
}

/// What the cleanup of the daily job did, for the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Daily {
    pub at: i64,
    pub removed: usize,
    pub freed: u64,
    /// Why it did not run, when it did not.
    pub skipped: String,
    /// What holds data and waits for a backup to hold it.
    pub waiting: usize,
    pub problems: Vec<String>,
}

/// Whether the cleanup may run: where backups are on, the last one must have succeeded within the
/// last day (26 hours: the backup and the daily job are hours apart). `Err` says why not.
fn after_the_backup(host: &dyn Host, config: &Config, db: &Db) -> Result<(), String> {
    if !config.backup.enabled {
        return Ok(());
    }
    let last = db
        .conn()
        .query_row("SELECT at, status, message FROM backup_runs ORDER BY id DESC LIMIT 1", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?))
        })
        .ok();
    match last {
        None => Err("no backup has run yet".to_string()),
        Some((_, status, message)) if status != "ok" => Err(format!("the last backup failed ({message})")),
        Some((at, ..)) if host::unix_seconds(host.now()) - at > 26 * 3600 => {
            Err("no backup ran in the last day".to_string())
        }
        Some(_) => Ok(()),
    }
}

/// The cleanup of the daily job (ARCHITECTURE.md § Cleanup, Every day): after the night's backup
/// succeeded, everything left over that goes by itself is removed, what is not data into the archive
/// first and what is data only once the backup holds it; the secrets nothing uses go into the
/// archive; the archive drops what is older than it keeps. Nothing is asked.
pub fn daily(host: &Arc<dyn Host>, config: &Config, paths: &crate::config::Paths, state: &StateDir, db: &Db) -> Daily {
    let mut daily = Daily { at: host::unix_seconds(host.now()), ..Daily::default() };
    if let Err(why) = after_the_backup(host.as_ref(), config, db) {
        daily.skipped = why;
        db.set_setting(DAILY, &serde_json::to_string(&daily).unwrap_or_default());
        return daily;
    }
    let found = survey(host, config, state, Some(db));
    let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(600));
    let by = Removal {
        host,
        engine: &engine,
        state,
        db,
        said: "the daily cleanup: nothing on this server uses it (`moi keep` keeps such a thing)",
    };
    let mut done = Done::default();
    let stays = by.sweep(config, &found, &mut done, &mut std::io::sink(), None);
    daily.waiting = stays.len();
    daily.removed = done.removed.len();
    daily.freed = done.freed;
    daily.problems = done.failed.iter().map(|(what, why)| format!("{what}: {why}")).collect();
    let (secrets, failed) = crate::secret::remove_unused(host.as_ref(), paths, &state.archive(), db);
    daily.removed += secrets;
    daily.problems.extend(failed);
    let pruned = crate::archive::prune(host.as_ref(), db, state, &config.archive);
    daily.problems.extend(pruned.failed.iter().map(|f| format!("moi's archive: {f}")));
    db.set_setting(DAILY, &serde_json::to_string(&daily).unwrap_or_default());
    look(host, config, state, db);
    daily
}

/// The last cleanup of the daily job.
pub fn last_daily(db: &Db) -> Option<Daily> {
    serde_json::from_str(&db.setting(DAILY)?).ok()
}

/// What the daily look stores for the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standing {
    pub at: i64,
    /// What removing everything that goes with the daily cleanup would free.
    pub bytes: u64,
    pub items: usize,
    /// What is nobody's and still works, which waits for the user's answer.
    pub asked: usize,
    /// The same, one by one, for the app's Home.
    pub questions: Vec<Asks>,
}

/// Something left over that waits for the user's answer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Asks {
    /// [`Item::id`].
    pub id: String,
    pub what: String,
    pub note: String,
}

/// Look, and keep what was found for the screen (the daily job).
pub fn look(host: &Arc<dyn Host>, config: &Config, state: &StateDir, db: &Db) -> Standing {
    let found = survey(host, config, state, Some(db));
    keep_standing(host.as_ref(), db, &found)
}

/// Keep what a look found for the screen: every look does, the audit's and `moi clean`'s after it
/// removed what it did, so the screen and the audit say the same.
pub fn keep_standing(host: &dyn Host, db: &Db, found: &Survey) -> Standing {
    let standing = Standing {
        at: host::unix_seconds(host.now()),
        bytes: found.marked_bytes(),
        items: found.items.iter().filter(|i| i.class == Class::Marked).count(),
        asked: found.items.iter().filter(|i| i.goes == Goes::Asked).count(),
        questions: found
            .items
            .iter()
            .filter(|i| i.goes == Goes::Asked)
            .map(|i| Asks {
                id: i.id.clone(),
                what: i.what.clone(),
                note: if i.note.is_empty() {
                    "nobody on this server owns it, and it still works".into()
                } else {
                    i.note.clone()
                },
            })
            .collect(),
    };
    let stacks: Vec<&str> = found.items.iter().filter(|i| i.group == stacks::GROUP).map(|i| i.what.as_str()).collect();
    stacks::remember(db, standing.at, &stacks);
    // a yes is to what was left over then: what is used again, or gone, is asked about anew
    if agreed(db).iter().any(|id| !found.items.iter().any(|i| &i.id == id)) {
        db.change_json(AGREED, |all: &mut BTreeSet<String>| all.retain(|id| found.items.iter().any(|i| &i.id == id)));
    }
    db.set_setting(STANDING, &serde_json::to_string(&standing).unwrap_or_default());
    standing
}

/// The last daily look.
pub fn standing(db: &Db) -> Option<Standing> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}
