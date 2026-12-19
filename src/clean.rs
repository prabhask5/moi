//! The cleanup: what is left on a server that is nobody's, shown with what it costs, and removed only
//! after the owner said so (ARCHITECTURE.md § Cleanup).
//!
//! Leftover is decided by ownership, never by recognising a tool: what is moi's, the system's, a
//! workload's or was kept before is not looked at any further. Everything else is listed in three
//! classes: marked for removal, shown, and data. What is removed goes into one archive first, except
//! data, which is removed only after the name of its group was typed.

mod docker;
pub mod files;
mod works;

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::audit::human;
use crate::config::Config;
use crate::docker::Docker;
use crate::host::{self, Host};
use crate::state::StateDir;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

pub use docker::tidy;

/// From how much on the screen says that a cleanup would free space. *Why 1 GB:* the line stands on a
/// screen that is read at every login, and below that a cleanup changes no decision about a disk.
pub const WORTH_SAYING: u64 = 1 << 30;
/// What the owner chose to keep when asked (the `settings` table).
const KEPT: &str = "clean.kept";
/// What the daily look found, for the screen.
const STANDING: &str = "clean.standing";
/// What the weekly cleanup last did, for the screen.
const TIDIED: &str = "clean.tidied";

/// How an item is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Class {
    /// Proposed for removal: a yes removes it.
    Marked,
    /// Shown with what it costs; removed only when the owner marks it.
    Shown,
    /// Holds data: never marked, never archived, removed only after its group's name was typed, and
    /// offered only after a full backup in the same run.
    Data,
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
    /// What the owner kept before.
    pub kept: Vec<String>,
    /// Nothing says which files packages own: every file counts as the system's.
    pub ownership_unknown: bool,
    /// The server's zone, for the times a person reads (sweep 1 of QA pass 4).
    #[serde(skip)]
    pub(crate) zone: Option<crate::daemon::zone::Zone>,
}

/// The groups, in the order they are listed.
const GROUPS: &[(&str, Class)] = &[
    ("cron jobs", Class::Marked),
    ("timers and units", Class::Marked),
    ("firewall tools moi replaces", Class::Marked),
    ("containers moi replaces", Class::Marked),
    ("images nothing uses", Class::Marked),
    ("networks nothing uses", Class::Marked),
    ("build cache", Class::Marked),
    ("finished task containers", Class::Marked),
    ("services somebody wrote", Class::Shown),
    ("images built here", Class::Shown),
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

/// Look at the machine. Nothing is changed.
pub fn survey(host: &Arc<dyn Host>, config: &Config, state: &StateDir, db: Option<&Db>) -> Survey {
    let mut survey = Survey {
        server: config.server.name.clone(),
        zone: Some(crate::daemon::zone::load(host.as_ref())),
        ..Survey::default()
    };
    let kept: BTreeSet<String> =
        db.and_then(|db| db.setting(KEPT)).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(120));
    let docker = engine.ping();
    let containers = if docker { engine.containers_inspect().unwrap_or_default() } else { Vec::new() };
    files::survey(host, config, state, &containers, &mut survey);
    if docker {
        docker::survey(&engine, config, db, &containers, &mut survey);
    }
    // what the owner kept before is theirs
    survey.kept = survey.items.iter().filter(|i| kept.contains(&i.id)).map(|i| i.what.clone()).collect();
    survey.items.retain(|i| !kept.contains(&i.id));
    let place = |i: &Item| GROUPS.iter().position(|(g, _)| *g == i.group).unwrap_or(usize::MAX);
    survey.items.sort_by(|a, b| place(a).cmp(&place(b)).then_with(|| a.what.cmp(&b.what)));
    survey
}

impl Survey {
    /// What removing everything marked would free.
    pub fn marked_bytes(&self) -> u64 {
        self.items.iter().filter(|i| i.class == Class::Marked).map(Item::bytes).sum()
    }

    /// The list, as `moi clean` shows it. `marks` are the items chosen for removal, by their place in
    /// `items`; `data` says whether a full backup succeeded in this run.
    pub fn list(&self, marks: &BTreeSet<usize>, data: bool) -> String {
        let mut out = String::new();
        let offered = |i: &Item| data || i.class != Class::Data;
        if !self.items.iter().any(offered) {
            let _ = writeln!(out, "Nothing is left over on {}.", self.server);
        } else {
            let _ = writeln!(
                out,
                "Left over on {}: what is not moi's, not the system's and not a running app's.",
                self.server
            );
        }
        for class in [Class::Marked, Class::Shown, Class::Data] {
            let of_class: Vec<(usize, &Item)> =
                self.items.iter().enumerate().filter(|(_, i)| i.class == class && offered(i)).collect();
            if of_class.is_empty() {
                continue;
            }
            let total: u64 = of_class.iter().map(|(_, i)| i.bytes()).sum();
            let _ = writeln!(
                out,
                "\n{} ({})",
                match class {
                    Class::Marked => "Marked for removal",
                    Class::Shown => "Shown, not marked",
                    Class::Data => "Data: not marked, not archived, removed only after you type its group's name",
                },
                human(total)
            );
            let mut group = "";
            for (n, item) in of_class {
                if item.group != group {
                    group = item.group;
                    let _ = writeln!(out, "  {group}");
                }
                let mark = if marks.contains(&n) { 'x' } else { ' ' };
                let size = item.size.map_or_else(|| "size not known".to_string(), human);
                let _ = writeln!(out, "  {:>3} [{mark}] {}  {size}", n + 1, item.what);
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
                if !facts.is_empty() {
                    let _ = writeln!(out, "          {}", facts.join("; "));
                }
                for (path, size) in &item.with {
                    let _ = writeln!(out, "          with {path}  {}", human(*size));
                }
            }
        }
        let held: Vec<&Item> = self.items.iter().filter(|i| !offered(i)).collect();
        if !held.is_empty() {
            let _ = writeln!(
                out,
                "\nNot offered, because no full backup succeeded in this run: {} that hold data ({}).",
                count(held.len(), "thing", "things"),
                human(held.iter().map(|i| i.bytes()).sum())
            );
        }
        if !self.kept.is_empty() {
            let _ = writeln!(out, "\nKept by you before, and not asked about again: {}.", self.kept.join(", "));
        }
        if self.ownership_unknown {
            let _ = writeln!(
                out,
                "\nNo file is offered: nothing here says which files the system's packages own, so every file counts as the system's."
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
}

/// The marks an answer asks for: `+3 -5 7` marks 3 and 7 and unmarks 5. `None` when it is no such
/// answer.
fn marks_from(answer: &str, marks: &BTreeSet<usize>, items: usize) -> Option<BTreeSet<usize>> {
    let mut out = marks.clone();
    let mut any = false;
    for word in answer.split([' ', ',']).filter(|w| !w.is_empty()) {
        let (add, number) = match word.strip_prefix('-') {
            Some(rest) => (false, rest),
            None => (true, word.strip_prefix('+').unwrap_or(word)),
        };
        let n: usize = number.parse().ok().filter(|n| (1..=items).contains(n))?;
        if add {
            out.insert(n - 1);
        } else {
            out.remove(&(n - 1));
        }
        any = true;
    }
    any.then_some(out)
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
}

/// Put what is about to be removed into one archive: the files as they are, and of what Docker holds
/// its description. Returns the archive's path once it is written and can be read back whole.
/// Everything of `items` into one archive, first. What Docker no longer has (removed between the
/// list and the yes) is gone already: it is returned by its id, and never stops the rest (4S of QA
/// pass 4: one image gone made the whole cleanup remove nothing).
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
    let target = dir.join(format!("{stamp}.tar.gz"));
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
        // what Docker no longer has is gone already: that is what was wanted (4S)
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
        Action::Tree(path) => {
            crate::init::remove_tree(h, Path::new(path)).map_err(|e| format!("cannot remove {path}: {e}"))
        }
    }
}

/// A removal Docker answers with "no such": gone already, which is done.
fn gone_is_done(e: crate::docker::DockerError) -> Result<(), crate::docker::DockerError> {
    if e.is_not_found() { Ok(()) } else { Err(e) }
}

/// What removes the items the owner said yes to, and the reason its changes give.
struct Removal<'a> {
    host: &'a Arc<dyn Host>,
    engine: &'a Docker,
    /// Why, for what is not data: the yes the owner gave, and where.
    said: &'a str,
}

impl Removal<'_> {
    /// Everything into one archive first, then each removed: one that fails, or is gone already, never
    /// stops the others (sweep 4 of QA pass 4). False when the archive could not be written, and then
    /// nothing was removed.
    fn archive_and_take(
        &self,
        state: &StateDir,
        items: &[&Item],
        done: &mut Done,
        out: &mut dyn std::io::Write,
    ) -> bool {
        match archive(self.host, state, self.engine, items) {
            Ok((path, gone_already)) => {
                for item in items {
                    if gone_already.contains(&item.id) {
                        let _ = writeln!(out, "{} is gone already: nothing to do", item.what);
                        continue;
                    }
                    self.take(item, done, out, Some(&path));
                }
                done.archive = Some(path);
                true
            }
            Err(why) => {
                let _ = writeln!(
                    out,
                    "Nothing was removed: moi keeps a copy of everything before it removes it, and the archive could not be written ({why})."
                );
                false
            }
        }
    }

    /// Remove one item, with the scripts only it started, each a change; `copy` is the archive that
    /// holds it, none for data.
    fn take(&self, item: &Item, done: &mut Done, out: &mut dyn std::io::Write, copy: Option<&Path>) {
        let host = self.host;
        match remove(host, self.engine, item) {
            Ok(()) => {
                done.freed += item.size.unwrap_or(0);
                done.removed.push(item.what.clone());
                let gone = |what: &str, size: Option<u64>| {
                    let mut change = Change::new(
                        Place::Server,
                        what.to_string(),
                        match copy {
                            Some(_) => self.said.to_string(),
                            None => format!("you typed {} in `moi clean`", item.group),
                        },
                    )
                    .before(size.map_or_else(|| "left over".to_string(), |b| format!("left over, {}", human(b))));
                    change = match copy {
                        Some(archive) => change.copy(archive.display().to_string()).undo(crate::undo::command(
                            crate::undo::Action::Unpack { archive: archive.display().to_string() },
                        )),
                        None => change.undo("none: data is not put into the archive"),
                    };
                    talk::changed(host.as_ref(), change);
                };
                gone(&item.what, item.size);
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
}

/// `moi doctor` at a terminal (4M of QA pass 4): one question for each thing left over that nobody
/// uses, with its size and what it is, never data (that needs `moi clean`'s backup first). A yes puts
/// it into the archive and removes it, as a change with its undo; a no is kept, and it is not asked
/// about again. Returns what was done; nothing without a terminal.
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
    let mut kept: BTreeSet<String> = db.setting(KEPT).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    let mut yes: Vec<&Item> = Vec::new();
    for item in found.items.iter().filter(|i| i.class != Class::Data) {
        let size = item.size.map(|b| format!(" ({})", human(b))).unwrap_or_default();
        let ran = item.last_ran.map(|at| format!(", last ran {}", when(found.zone.as_ref(), at))).unwrap_or_default();
        let question = Question::yes_no(
            format!("{}{size}", item.what),
            "Remove it?",
            "it stays as it is, and moi does not ask about it again (`moi clean` still lists it as kept).",
        )
        // what starts it and why it is here, as `moi clean` lists them; never an empty reason
        .now({
            let said: Vec<&str> =
                [item.starts.as_str(), item.note.as_str()].into_iter().filter(|s| !s.is_empty()).collect();
            if said.is_empty() {
                format!("{}{ran}. Nothing on this server uses it.", item.what)
            } else {
                format!("{}: {}{ran}. Nothing on this server uses it.", item.what, said.join("; "))
            }
        })
        .yes(format!(
            "moi puts it into an archive in {} first, then removes it{}.",
            state.archive().display(),
            if item.with.is_empty() {
                String::new()
            } else {
                format!(
                    ", with {} only it started",
                    item.with.iter().map(|(p, _)| p.as_str()).collect::<Vec<_>>().join(", ")
                )
            }
        ))
        .undo("`moi undo` lists it with its code afterwards, and `moi undo` with that code puts it back from the archive.");
        match talk::ask_yes_no(host.as_ref(), &question, false) {
            Some(true) => yes.push(item),
            Some(false) => {
                kept.insert(item.id.clone());
            }
            None => break,
        }
    }
    db.set_setting(KEPT, &serde_json::to_string(&kept).unwrap_or_default());
    if yes.is_empty() {
        return done;
    }
    let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(600));
    let said = format!("you said yes to removing it in `{asked_in}`");
    let by = Removal { host, engine: &engine, said: &said };
    by.archive_and_take(state, &yes, &mut done, out);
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

/// Show what is left over and, at a terminal, remove what the owner says. `backed_up` says whether a
/// full backup succeeded in this run: without one nothing that holds data is offered. Without a
/// terminal the list is all there is.
pub fn run(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    backed_up: bool,
    out: &mut dyn std::io::Write,
) -> (Survey, Done) {
    let found = survey(host, config, state, Some(db));
    let mut done = Done::default();
    let offered = |i: &Item| backed_up || i.class != Class::Data;
    let mut marks: BTreeSet<usize> =
        found.items.iter().enumerate().filter(|(_, i)| i.class == Class::Marked).map(|(n, _)| n).collect();
    // without a terminal the list is all there is: it shows everything that could be offered
    if !host.at_terminal() {
        let _ = write!(out, "{}", found.list(&marks, true));
        return (found, done);
    }
    let _ = write!(out, "{}", found.list(&marks, backed_up));
    if !found.items.iter().any(offered) {
        return (found, done);
    }
    // the question `--yes` never answers: what moi did not make goes only after a yes typed here
    let chosen = loop {
        let free: u64 = marks.iter().filter_map(|n| found.items.get(*n)).map(Item::bytes).sum();
        let question = Question::text(
            format!("The {} marked [x] above ({})", marks.len(), human(free)),
            "y to remove them, or numbers to mark and unmark (+7 -3):",
            "nothing is removed, and nothing changes.",
        )
        .now("each is left over: nothing on this server uses or starts it. Its line above says what it is, its size, what starts it and when it last ran.")
        .yes("y: moi puts them all into one archive first, then removes them; what was proposed and you unmarked is not proposed again. Numbers change the marks, and the list is shown again.")
        .undo(format!(
            "`moi undo` lists each removal with the code that puts it back from the archive moi makes first (in {})",
            state.archive().display()
        ));
        let Some(answer) = talk::ask_line(host.as_ref(), &question) else { break false };
        let answer = answer.as_str();
        match answer.to_lowercase().as_str() {
            "y" | "yes" => break true,
            "" | "n" | "no" => break false,
            _ => match marks_from(answer, &marks, found.items.len()) {
                Some(new) => {
                    marks = new.into_iter().filter(|n| found.items.get(*n).is_some_and(offered)).collect();
                    let _ = write!(out, "\n{}", found.list(&marks, backed_up));
                }
                None => {
                    let _ = writeln!(
                        out,
                        "`{answer}` is neither y nor numbers to mark (such as +7 -3): nothing was changed."
                    );
                }
            },
        }
    };
    if !chosen || marks.is_empty() {
        let _ = writeln!(out, "Nothing was removed: everything listed stays as it is.");
        return (found, done);
    }
    // what was proposed and unmarked is the owner's from now on
    let mut kept: BTreeSet<String> = db.setting(KEPT).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default();
    kept.extend(
        found
            .items
            .iter()
            .enumerate()
            .filter(|(n, i)| i.class == Class::Marked && !marks.contains(n))
            .map(|(_, i)| i.id.clone()),
    );
    db.set_setting(KEPT, &serde_json::to_string(&kept).unwrap_or_default());
    let engine = Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(600));
    let selected: Vec<&Item> = marks.iter().filter_map(|n| found.items.get(*n)).collect();
    let (data, rest): (Vec<&Item>, Vec<&Item>) = selected.into_iter().partition(|i| i.class == Class::Data);
    let by = Removal { host, engine: &engine, said: "it was marked in `moi clean` and you said yes" };
    if !rest.is_empty() && !by.archive_and_take(state, &rest, &mut done, out) {
        return (found, done);
    }
    // data: group by group, each after its name was typed
    let groups: Vec<&'static str> =
        GROUPS.iter().map(|(g, _)| *g).filter(|g| data.iter().any(|i| i.group == *g)).collect();
    for group in groups {
        let of_group: Vec<&&Item> = data.iter().filter(|i| i.group == group).collect();
        let size: u64 = of_group.iter().map(|i| i.bytes()).sum();
        let names: Vec<&str> = of_group.iter().map(|i| i.what.as_str()).collect();
        let question = Question::text(
            format!("{} of {group}, which hold data ({})", count(of_group.len(), "item", "items"), human(size)),
            format!("Type {group} to delete them for good:"),
            "they stay as they are.",
        )
        .now(format!("{}: nothing uses them, and they hold data.", names.join(", ")))
        .yes("moi deletes them for good. Data is not put into the archive (it would fill the disk it frees).")
        .undo("none from this server: the full backup this run just made holds what of them was backed up.");
        if talk::ask_line(host.as_ref(), &question).is_some_and(|a| a == group) {
            for item in of_group {
                by.take(item, &mut done, out, None);
            }
        } else {
            let _ = writeln!(out, "kept: {group} (nothing of it was removed)");
        }
    }
    let _ = writeln!(out, "\nFreed {} on this server.", human(done.freed));
    if let Some(path) = &done.archive {
        // what puts it back is a command of moi's, never one to type after sudo (sweep 2 of QA pass 4)
        let undo = crate::undo::command(crate::undo::Action::Unpack { archive: path.display().to_string() });
        let _ = writeln!(
            out,
            "What was removed is in {} (its README says what is in it): `moi archive` lists it, and {undo} puts it all back.",
            path.display()
        );
    }
    // what is left now, for the screen
    if !done.removed.is_empty() {
        look(host, config, state, db);
    }
    (found, done)
}

/// What the daily look stores for the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standing {
    pub at: i64,
    /// What removing everything marked would free.
    pub bytes: u64,
    pub items: usize,
}

/// Look, and keep what was found for the screen (the daily job).
pub fn look(host: &Arc<dyn Host>, config: &Config, state: &StateDir, db: &Db) -> Standing {
    let found = survey(host, config, state, Some(db));
    keep_standing(host.as_ref(), db, &found)
}

/// Keep what a look found for the screen: every look does, the audit's and `moi clean`'s after it
/// removed what it did, so the screen and the audit say the same (5I of QA pass 5).
pub fn keep_standing(host: &dyn Host, db: &Db, found: &Survey) -> Standing {
    let standing = Standing {
        at: host::unix_seconds(host.now()),
        bytes: found.marked_bytes(),
        items: found.items.iter().filter(|i| i.class == Class::Marked).count(),
    };
    db.set_setting(STANDING, &serde_json::to_string(&standing).unwrap_or_default());
    standing
}

/// The last daily look.
pub fn standing(db: &Db) -> Option<Standing> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}

/// What the weekly cleanup did.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tidied {
    pub at: i64,
    pub freed: u64,
    pub removed: usize,
    pub problems: Vec<String>,
}

/// The last weekly cleanup.
pub fn tidied(db: &Db) -> Option<Tidied> {
    serde_json::from_str(&db.setting(TIDIED)?).ok()
}

pub(crate) fn keep_tidied(db: &Db, tidied: &Tidied) {
    db.set_setting(TIDIED, &serde_json::to_string(tidied).unwrap_or_default());
}
