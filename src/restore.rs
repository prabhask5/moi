//! Rebuilding a server on new hardware from a state bundle and the data backup, and proving
//! afterwards — and after every boot — that everything that should run does.
//!
//! Spec: ARCHITECTURE.md § Restore and verify. The safety rules: every phase asks first, every file that is overwritten is kept as `*.pre-moi`, an error is a warning and the next thing is
//! tried, a disk is formatted only for someone who types `FORMAT /dev/…`, and a dry run prints every
//! action without doing any.

mod apps;
mod storage;
mod system;
pub mod verify;

use std::collections::BTreeMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use crate::config::{Loaded, Paths};
use crate::error::Error;
use crate::host::{self, Cmd, CmdOutput, FileKind, Host};
use crate::system::System;
use crate::system::names::{self, Tool};
use crate::talk::{self, Change, Place, Question};

/// The phases, in order, with what each does.
pub const PHASES: [(&str, &str); 21] = [
    ("preflight", "compare the old server with this machine; install base tools"),
    ("packages", "the package manager's repositories and keys, the packages you chose, holds, snaps, pipx, npm"),
    ("users", "groups and users with the same ids, password hashes, group memberships"),
    ("home", "home directories as captured: dotfiles, ~/.ssh, tool configuration"),
    ("storage", "map the old mounts to this machine's disks; fstab"),
    ("dirs", "recreate the directory trees of the data roots with owners and modes"),
    ("docker-engine", "install Docker and the compose plugin; /etc/docker and its drop-ins"),
    ("data", "restore the backed-up data from the off-site repository"),
    ("config", "/etc as it was: ssh, sysctl, sudoers and every other captured file; hostname, time zone"),
    (
        "ssh",
        "the tunnel connector for SSH from anywhere, its rule and DNS record confirmed; SSH tried through the public name",
    ),
    ("scripts", "script directories and every script a unit or cron job refers to"),
    ("incus", "Incus with its storage pools, networks and profiles; instances as declared"),
    ("docker", "networks, databases first with their dumps, then every stack; swarm services"),
    ("moi", "moi's own configuration and history; the service"),
    ("systemd", "remaining custom units; units that were enabled"),
    ("cron", "crontabs and /etc/cron.*"),
    ("devbox", "the devbox's VM rebuilt from the restored /etc/devbox, or used again when its disk came along"),
    ("metrics", "Beszel: the agent on this server, the relay to the devbox, and whether the hub's key came back"),
    ("firewall", "the managed firewall chains, with the way back arranged first"),
    ("monitors", "Uptime Kuma: every monitor must be found again, none created"),
    ("verify", "check everything against the old server; the reboot that proves it"),
];

/// How to run.
#[derive(Debug, Clone, Default)]
pub struct Options {
    pub dry_run: bool,
    pub only: Vec<String>,
    pub from: Option<String>,
    pub skip: Vec<String>,
    /// Do not ask before each phase. Never answers a disk-format or firewall question.
    pub yes: bool,
    /// A restic snapshot to restore the data from, instead of the latest one.
    pub snapshot: Option<String>,
}

/// One restore in progress: where the bundle is, how to act, where to say what happens.
pub struct Run<'a> {
    pub host: &'a Arc<dyn Host>,
    pub options: &'a Options,
    /// The old server's state: `snapshot/` (with `files/`), `volatile/`.
    pub snap: PathBuf,
    pub vol: PathBuf,
    pub files: PathBuf,
    /// The old server's `/etc/moi`.
    pub etc_moi: PathBuf,
    /// The old server's configuration, when the bundle's loads.
    pub old: Option<Loaded>,
    /// The system this machine runs ([`crate::system`]).
    pub system: System,
    /// The system the old server ran, from its snapshot.
    pub old_system: crate::system::Release,
    /// Whether this machine is another system than the old server's: another family, or another
    /// major version. Then packages are listed and not installed, and `/etc` files that belong to a
    /// package here stay as this system has them.
    pub crossing: Option<crate::system::Crossing>,
    /// What the data phase brought back: the only directories whose labels a later phase may set.
    pub brought_back: Vec<PathBuf>,
    /// mode, owner, group of every captured file.
    manifest: BTreeMap<String, (u32, String, String)>,
    out: &'a mut dyn Write,
    pub warnings: usize,
    /// What the running phase did (or, in a dry run, would do): commands run, files put back.
    acted: usize,
    written: usize,
    /// The command lines the running phase ran (or would run), for its change's before.
    commands: Vec<String>,
    /// What the running phase would do, in a rehearsal, that is neither a command nor a file put back
    /// (`step`): how this machine is before it, what it does, and its undo where that is not the
    /// phase's own.
    steps: Vec<(String, String)>,
    step_undo: Option<String>,
    /// The running phase: its way back is written as it goes, so a restore killed halfway can still
    /// be undone up to where it stopped.
    phase: String,
    /// The way back from the running phase, for `moi restore --undo <phase>`: each file it wrote, with
    /// the `.pre-moi` copy of what was there (none: it was not there), and what else it did.
    way_back: WayBack,
}

/// The way back from one phase of a rebuild: kept in [`WAY_BACK`]`/<phase>.json` once the phase is
/// done, and done by `moi restore --undo <phase>`.
#[derive(Debug, Default, Clone, serde::Serialize, serde::Deserialize)]
pub struct WayBack {
    /// Each file the phase wrote, and the copy of what was there before.
    pub files: Vec<(String, Option<String>)>,
    /// What else it did, undone in the opposite order after the files.
    pub actions: Vec<crate::undo::Action>,
}

/// What a phase finds on this machine, in words, from its way back: the files of this machine's it
/// replaces, named, those it adds, and the commands it runs. A dry run names the same, from what is
/// there now.
fn phase_before(way_back: &WayBack, written: usize, commands: &[String]) -> String {
    let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
    let replaced: Vec<&str> =
        way_back.files.iter().filter(|(_, copy)| copy.is_some()).map(|(path, _)| path.as_str()).collect();
    let added = way_back.files.len() - replaced.len();
    let mut parts = Vec::new();
    if !replaced.is_empty() {
        let shown: Vec<&str> = replaced.iter().take(3).copied().collect();
        let more = replaced.len().saturating_sub(shown.len());
        parts.push(format!(
            "this machine's own {} ({}{}), which the old server's {}",
            if replaced.len() == 1 { "file" } else { "files" },
            shown.join(", "),
            if more > 0 { format!(" and {more} more") } else { String::new() },
            if replaced.len() == 1 { "replaces" } else { "replace" }
        ));
    }
    if added > 0 {
        parts.push(format!("{} of the old server's not here", count(added, "file", "files")));
    }
    if way_back.files.is_empty() && written > 0 {
        parts.push(format!("{} of the old server's not put back", count(written, "file", "files")));
    }
    if let Some(first) = commands.first() {
        let more = commands.len() - 1;
        parts.push(format!(
            "before `{first}`{}",
            if more > 0 { format!(" and {}", count(more, "more command", "more commands")) } else { String::new() }
        ));
    }
    if parts.is_empty() { "as this machine was".to_string() } else { parts.join("; ") }
}

/// Where the way back from each phase is kept.
pub const WAY_BACK: &str = "/var/lib/moi/restore/undo";

/// `moi restore --undo <phase>`: put back what the phase replaced, from the `.pre-moi` copy next to
/// each file (a file it added goes into moi's archive), then undo what else it did, last first. Asks at
/// a terminal unless `yes`; records a change. Returns how many files are as they were.
///
/// # Errors
/// No way back is kept for the phase, nothing was said yes to, or a step failed (what was done before
/// it stays done, and the way back is kept for another try).
pub fn undo_phase(host: &Arc<dyn Host>, phase: &str, yes: bool) -> Result<usize, String> {
    if !PHASES.iter().any(|(name, _)| *name == phase) {
        return Err(format!("{phase} is not a phase of a rebuild: `moi restore --list` names them"));
    }
    let file = Path::new(WAY_BACK).join(format!("{phase}.json"));
    let way_back: WayBack =
        host.read_to_string(&file).ok().and_then(|text| serde_json::from_str(&text).ok()).ok_or_else(|| {
            format!("no rebuild on this machine ran the phase {phase}, or it was undone already: nothing to undo")
        })?;
    let replaced = way_back.files.iter().filter(|(_, copy)| copy.is_some()).count();
    let added = way_back.files.len() - replaced;
    let mut does = vec![format!(
        "{replaced} file(s) it replaced come back from their .pre-moi copies, {added} it added go into moi's archive"
    )];
    does.extend(way_back.actions.iter().rev().map(crate::undo::Action::describe));
    let question = Question::yes_no(format!("Undo the rebuild's phase {phase}"), "Undo it?", "nothing changes")
        .now(format!("the phase {phase} of `moi restore` ran on this machine"))
        .yes(format!("moi {}", does.join("; ")))
        .undo(format!("`moi restore --only {phase}` does the phase again"));
    if !yes && talk::ask_yes_no(host.as_ref(), &question, false) != Some(true) {
        return Err(format!("nothing was undone: `moi restore --undo {phase}` at a terminal asks first, or add --yes"));
    }
    let archive = Path::new("/var/lib/moi/archive")
        .join("restore")
        .join(format!("{phase}-{}", crate::host::unix_seconds(host.now())));
    let mut done = 0;
    for (path, copy) in way_back.files.iter().rev() {
        let target = Path::new(path);
        match copy {
            Some(copy) => {
                let copy = Path::new(copy);
                let bytes = host.read(copy).map_err(|e| format!("cannot read {}: {e}", copy.display()))?;
                let mode = host.metadata(copy).map_or(0o644, |m| m.mode & 0o7777);
                host.write(target, &bytes, mode).map_err(|e| format!("cannot write {path}: {e}"))?;
                let _ = host.remove_file(copy);
            }
            None => {
                if let Ok(bytes) = host.read(target) {
                    let kept = archive.join(path.trim_start_matches('/'));
                    if let Some(dir) = kept.parent() {
                        let _ = host.create_dir_all(dir, 0o700);
                    }
                    host.write(&kept, &bytes, 0o600).map_err(|e| format!("cannot keep {path}: {e}"))?;
                    host.remove_file(target).map_err(|e| format!("cannot remove {path}: {e}"))?;
                }
            }
        }
        done += 1;
    }
    for action in way_back.actions.iter().rev() {
        crate::undo::local(host, &archive, action)?;
    }
    let _ = host.remove_file(&file);
    talk::changed(
        host.as_ref(),
        Change::new(
            Place::Server,
            format!("restore phase {phase}"),
            format!("you asked for it with `moi restore --undo {phase}`"),
        )
        .before("as the old server had it")
        .after(format!("as this machine was before the phase: {}", does.join("; ")))
        .undo(format!("`moi restore --only {phase}` does the phase again")),
    );
    Ok(done)
}

/// The undo every phase of a rebuild prints, and each question in it.
pub fn undo_text(phase: &str) -> String {
    format!(
        "`moi restore --undo {phase}` puts back what the phase replaced, from the .pre-moi copy next to each file, and undoes what else it did{}",
        match phase {
            "users" => "; the accounts and groups it made stay",
            "packages" => "; a package it holds at its version stays held",
            _ => "",
        }
    )
}

impl std::fmt::Debug for Run<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Run({})", self.snap.display())
    }
}

pub const LOG: &str = "/var/lib/moi/restore/restore.log";

impl<'a> Run<'a> {
    /// Open a bundle directory as `moi pull` leaves it (`var/lib/moi/state`, `etc/moi`).
    pub fn open(
        host: &'a Arc<dyn Host>,
        bundle: &Path,
        options: &'a Options,
        out: &'a mut dyn Write,
    ) -> Result<Self, Error> {
        let state = bundle.join("var/lib/moi/state");
        let snap = state.join("snapshot");
        if !host.exists(&snap) {
            return Err(Error::Usage(format!(
                "{} is not a copy of moi's state from the old server (it has no var/lib/moi/state/snapshot): give the directory `moi pull` printed, or run `moi pull` first",
                bundle.display()
            )));
        }
        let etc_moi = bundle.join("etc/moi");
        let mut manifest = BTreeMap::new();
        for line in host.read_to_string(&snap.join("files.manifest.tsv")).unwrap_or_default().lines() {
            let cells: Vec<&str> = line.split('\t').collect();
            if let [mode, owner, group, path, ..] = cells.as_slice() {
                manifest.insert(
                    (*path).to_string(),
                    (u32::from_str_radix(mode, 8).unwrap_or(0o644), (*owner).to_string(), (*group).to_string()),
                );
            }
        }
        // the old server's settings say where its data lives and how to get it back; a file this moi
        // cannot read (a key it does not know) stops the restore here, before anything is changed
        let settings = etc_moi.join("moi.toml");
        let old = if host.exists(&settings) {
            Some(crate::config::load(host.as_ref(), &Paths::new(settings, None))?)
        } else {
            None
        };
        let system = crate::system::detect(host.as_ref());
        let old_system =
            crate::system::release_of(&host.read_to_string(&snap.join("meta/os-release")).unwrap_or_default());
        let crossing = system.crossing(&old_system);
        Ok(Self {
            host,
            options,
            old_system,
            crossing,
            brought_back: Vec::new(),
            vol: state.join("volatile"),
            files: snap.join("files"),
            snap,
            etc_moi,
            old,
            system,
            manifest,
            out,
            warnings: 0,
            acted: 0,
            written: 0,
            commands: Vec::new(),
            steps: Vec::new(),
            step_undo: None,
            phase: String::new(),
            way_back: WayBack::default(),
        })
    }

    pub fn dry(&self) -> bool {
        self.options.dry_run
    }

    /// Something the running phase did that `moi restore --undo <phase>` undoes, besides its files.
    pub fn way_back(&mut self, action: crate::undo::Action) {
        if !self.dry() {
            self.way_back.actions.push(action);
            self.keep_way_back();
        }
    }

    /// Write the running phase's way back down as it stands now.
    fn keep_way_back(&self) {
        if self.phase.is_empty() {
            return;
        }
        let file = Path::new(WAY_BACK).join(format!("{}.json", self.phase));
        let _ = self.host.create_dir_all(Path::new(WAY_BACK), 0o700);
        let _ =
            self.host.write(&file, serde_json::to_string_pretty(&self.way_back).unwrap_or_default().as_bytes(), 0o600);
    }

    /// A file the running phase wrote outside [`Run::restore_path`], with the copy of what was there.
    pub fn wrote(&mut self, path: &Path, copy: Option<&Path>) {
        if !self.dry() {
            self.way_back.files.push((path.display().to_string(), copy.map(|c| c.display().to_string())));
            self.keep_way_back();
        }
    }

    /// Say something: to the terminal, and (when really running) to the restore log.
    pub fn say(&mut self, line: &str) {
        let _ = writeln!(self.out, "{line}");
        if !self.dry() {
            let _ = self.host.append(Path::new(LOG), format!("{line}\n").as_bytes(), 0o600);
        }
    }

    pub fn info(&mut self, message: &str) {
        self.say(&format!("    {message}"));
    }

    pub fn ok(&mut self, message: &str) {
        self.say(&format!("  ✓ {message}"));
    }

    /// Something went wrong that the restore goes on from.
    pub fn warn(&mut self, message: &str) {
        self.warnings += 1;
        self.say(&format!("WARN: {message}"));
    }

    /// A yes/no question. `--yes` and a dry run take the default; without a terminal the default answers.
    pub fn confirm(&mut self, question: &Question, default: bool) -> bool {
        if self.options.yes || self.dry() {
            return default;
        }
        talk::ask_yes_no(self.host.as_ref(), question, default).unwrap_or(default)
    }

    /// A question only a person can answer by typing (never taken by `--yes`). Empty when nobody is there.
    pub fn prompt(&mut self, question: &Question) -> String {
        // a typed word that `--yes` never gives, which may come through a pipe: asked without a terminal too
        talk::ask_line_within(self.host.as_ref(), question, Duration::from_secs(3600)).unwrap_or_default()
    }

    /// Do something that changes the machine — or, in a dry run, say what would be done.
    pub fn act(&mut self, command: &[&str]) -> bool {
        self.act_cmd(Cmd::new(command[0]).args(command[1..].iter().copied()))
    }

    pub fn act_cmd(&mut self, cmd: Cmd) -> bool {
        self.commands.push(cmd.line());
        if self.dry() {
            self.say(&format!("    [dry-run] {}", cmd.line()));
            self.acted += 1;
            return true;
        }
        let line = cmd.line();
        match self.host.run(&cmd.timeout(Duration::from_secs(3600))) {
            Ok(out) if out.status == 0 => {
                self.acted += 1;
                true
            }
            Ok(out) => {
                let said = out.stderr_str();
                let _ = self.host.append(
                    Path::new(LOG),
                    format!("    `{line}` exited {}: {}\n", out.status, said.trim()).as_bytes(),
                    0o600,
                );
                false
            }
            Err(e) => {
                let _ =
                    self.host.append(Path::new(LOG), format!("    `{line}` could not run: {e}\n").as_bytes(), 0o600);
                false
            }
        }
    }

    /// Ask the machine something (never changes it, so it also runs in a dry run).
    pub fn look(&self, command: &[&str]) -> Option<CmdOutput> {
        self.host.run(&Cmd::new(command[0]).args(command[1..].iter().copied()).timeout(Duration::from_secs(60))).ok()
    }

    pub fn have(&self, tool: &str) -> bool {
        crate::system::has(self.host.as_ref(), tool)
    }

    /// A file of the old server's snapshot, or nothing.
    pub fn snapshot_file(&self, relative: &str) -> String {
        self.host.read_to_string(&self.snap.join(relative)).unwrap_or_default()
    }

    pub fn snapshot_lines(&self, relative: &str) -> Vec<String> {
        self.snapshot_file(relative).lines().map(str::trim).filter(|l| !l.is_empty()).map(str::to_string).collect()
    }

    pub fn volatile_file(&self, relative: &str) -> String {
        self.host.read_to_string(&self.vol.join(relative)).unwrap_or_default()
    }

    /// Whether the bundle has a copy of this host path.
    pub fn captured(&self, path: &str) -> bool {
        self.host.exists(&self.files.join(path.trim_start_matches('/')))
    }

    /// Names → ids on this machine, for giving restored files their owners back.
    fn ids(&self, file: &str) -> BTreeMap<String, u32> {
        self.host
            .read_to_string(Path::new(file))
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let mut cells = l.split(':');
                Some((cells.next()?.to_string(), cells.nth(1)?.parse().ok()?))
            })
            .collect()
    }

    /// Put a captured path (file or directory) back where it was. Files that exist and differ are kept
    /// as `<name>.pre-moi` first — unless `keep_existing`, which leaves them alone. Returns how many
    /// files were written.
    pub fn restore_path(&mut self, path: &str, keep_existing: bool) -> usize {
        self.restore_path_where(path, keep_existing, &|_| true)
    }

    /// [`Run::restore_path`] for the files `wanted` says yes to (by the path they go to).
    pub fn restore_path_where(&mut self, path: &str, keep_existing: bool, wanted: &dyn Fn(&Path) -> bool) -> usize {
        let source = self.files.join(path.trim_start_matches('/'));
        if self.host.symlink_metadata(&source).is_err() {
            return 0;
        }
        // every file below it, in order
        let mut entries: Vec<(PathBuf, FileKind)> = Vec::new();
        let mut stack = vec![source.clone()];
        while let Some(at) = stack.pop() {
            let Ok(meta) = self.host.symlink_metadata(&at) else { continue };
            if meta.kind == FileKind::Dir {
                let mut names = self.host.read_dir(&at).unwrap_or_default();
                names.sort();
                stack.extend(names.into_iter().rev().map(|n| at.join(n)));
            } else if at.strip_prefix(&self.files).is_ok_and(|relative| wanted(&Path::new("/").join(relative))) {
                entries.push((at, meta.kind));
            }
        }
        if entries.is_empty() {
            return 0;
        }
        if self.dry() {
            // what would replace a file of this machine's, for the phase's before (never written)
            for (from, _) in &entries {
                if let Ok(relative) = from.strip_prefix(&self.files) {
                    let target = Path::new("/").join(relative);
                    let exists = self.host.symlink_metadata(&target).is_ok();
                    if !(exists && keep_existing) {
                        self.way_back.files.push((target.display().to_string(), exists.then(String::new)));
                    }
                }
            }
            self.say(&format!(
                "    [dry-run] restore {path} ({} {}{})",
                entries.len(),
                if entries.len() == 1 { "file" } else { "files" },
                if keep_existing { ", keeping what is there" } else { "" }
            ));
            self.written += entries.len();
            return entries.len();
        }
        let (users, groups) = (self.ids("/etc/passwd"), self.ids("/etc/group"));
        let mut written = 0;
        for (from, kind) in entries {
            let Ok(relative) = from.strip_prefix(&self.files) else { continue };
            let target = Path::new("/").join(relative);
            let exists = self.host.symlink_metadata(&target).is_ok();
            if exists && keep_existing {
                continue;
            }
            if let Some(parent) = target.parent() {
                let _ = self.host.create_dir_all(parent, 0o755);
            }
            let (mode, owner, group) = self.manifest.get(&target.to_string_lossy().into_owned()).cloned().unwrap_or((
                0o644,
                "root".into(),
                "root".into(),
            ));
            let done = if kind == FileKind::Symlink {
                self.host.read_link(&from).and_then(|link| self.host.symlink(&link, &target))
            } else {
                let Ok(content) = self.host.read(&from) else { continue };
                if exists && self.host.read(&target).is_ok_and(|now| now == content) {
                    continue;
                }
                // what was there stays, once, next to it
                let kept = PathBuf::from(format!("{}.pre-moi", target.display()));
                if exists
                    && !self.host.exists(&kept)
                    && let Ok(previous) = self.host.read(&target)
                {
                    let previous_mode = self.host.metadata(&target).map_or(0o600, |m| m.mode);
                    let _ = self.host.write(&kept, &previous, previous_mode);
                }
                self.way_back.files.push((
                    target.display().to_string(),
                    (exists && self.host.exists(&kept)).then(|| kept.display().to_string()),
                ));
                self.keep_way_back();
                self.host.write(&target, &content, mode)
            };
            match done {
                Ok(()) => {
                    let _ = self.host.set_owner(
                        &target,
                        users.get(&owner).copied().unwrap_or(0),
                        groups.get(&group).copied().unwrap_or(0),
                    );
                    written += 1;
                }
                Err(e) => self.warn(&format!("could not put {} back: {e}", target.display())),
            }
        }
        self.written += written;
        written
    }

    /// In a rehearsal: something the phase would do that is neither a command (`act`) nor a file put
    /// back (`restore_path`), said as its `[dry-run]` line and kept for the phase's change line. `before`
    /// is how this machine is, as read; `undo` where it is not the phase's own `moi restore --undo`.
    /// The phases that do their work this way (data's restic, dirs, metrics, firewall, moi, ssh,
    /// devbox) have their change line in the rehearsal from it.
    pub(crate) fn step(&mut self, before: impl Into<String>, what: impl Into<String>, undo: Option<&str>) {
        if !self.dry() {
            return;
        }
        let what = what.into();
        self.say(&format!("    [dry-run] {what}"));
        self.steps.push((before.into(), what));
        if let Some(undo) = undo {
            self.step_undo = Some(undo.to_string());
        }
    }

    /// What the phase that just ran changed, as one change for the summary and `moi log` (or, in a dry
    /// run, the line of what it would change, or that it would change nothing).
    fn phase_done(&mut self, phase: &str) {
        let (acted, written) = (std::mem::take(&mut self.acted), std::mem::take(&mut self.written));
        let way_back = std::mem::take(&mut self.way_back);
        let commands = std::mem::take(&mut self.commands);
        let steps = std::mem::take(&mut self.steps);
        let step_undo = self.step_undo.take();
        if acted == 0 && written == 0 && steps.is_empty() {
            if self.dry() {
                self.say(&format!("  restore phase {phase}: nothing to change"));
            }
            return;
        }
        if !self.dry() {
            let file = Path::new(WAY_BACK).join(format!("{phase}.json"));
            let _ = self.host.create_dir_all(Path::new(WAY_BACK), 0o700);
            let _ =
                self.host.write(&file, serde_json::to_string_pretty(&way_back).unwrap_or_default().as_bytes(), 0o600);
        }
        let count = |n: usize, one: &str, many: &str| format!("{n} {}", if n == 1 { one } else { many });
        let mut after: Vec<String> = steps.iter().map(|(_, what)| what.clone()).collect();
        if written > 0 {
            after.push(format!("{} of the old server's put back", count(written, "file", "files")));
        }
        if acted > 0 {
            after.push(format!("{} run", count(acted, "command", "commands")));
        }
        // why: what the phase puts back, to make this server the old one again, never the command
        let puts_back = PHASES.iter().find(|(name, _)| *name == phase).map_or("", |(_, what)| *what);
        let mut change = Change::new(
            Place::Server,
            format!("restore phase {phase}"),
            format!(
                "{}: this server is rebuilt as the old one was, and this phase does its part ({puts_back})",
                if self.options.yes { "`moi restore --yes`" } else { "you said yes to the phase" }
            ),
        )
        .before({
            let mut before: Vec<String> = steps.iter().map(|(before, _)| before.clone()).collect();
            before.dedup();
            if acted > 0 || written > 0 || before.is_empty() {
                before.push(phase_before(&way_back, written, &commands));
            }
            before.join("; ")
        })
        .after(after.join(", "))
        .undo(step_undo.unwrap_or_else(|| undo_text(phase)));
        if written > 0 {
            change = change.copy("a copy of each file it replaced, next to it, with .pre-moi at the end of its name");
        }
        if self.dry() {
            change.why =
                format!("this server would be rebuilt as the old one was, and this phase does its part ({puts_back})");
            self.say(&format!("  {}", change.would()));
        } else {
            talk::changed(self.host.as_ref(), change);
        }
    }

    /// Install packages with this system's package manager, without questions. Where nothing can be
    /// installed the reason is a warning.
    pub fn install(&mut self, packages: &[&str]) -> bool {
        match self.system.installer(self.host.as_ref()) {
            Ok(manager) => self.act_cmd(manager.install(packages)),
            Err(why) => {
                self.warn(&format!("{} not installed: {why}", packages.join(", ")));
                false
            }
        }
    }

    /// Install a tool under the name its package has on this system, with what its repository needs
    /// first. A tool this system's repositories do not have is a warning that names `phase`, the one
    /// to run again once the user has installed it.
    pub fn install_tool(&mut self, tool: Tool, phase: &str) -> bool {
        let Some(cell) = names::cell(&self.system, tool) else {
            let sentence = names::not_installed(&self.system, tool);
            self.warn(&format!("{sentence}: install it, then run `moi restore --from {phase}` again"));
            return false;
        };
        if !cell.first.is_empty() && !self.install(cell.first) {
            return false;
        }
        if let Some(repo) = cell.repo
            && !self.act_cmd(repo.fetch())
        {
            self.warn(&format!("could not fetch {} into {}", repo.url, repo.file));
            return false;
        }
        self.install(cell.packages)
    }

    /// When the snapshot in the bundle was taken.
    pub fn captured_at(&self) -> String {
        self.volatile_file("captured-at").trim().to_string()
    }
}

/// What it means that this machine runs another system than the old server did.
fn crossing_statement(run: &Run<'_>, crossing: crate::system::Crossing) -> Vec<String> {
    let (old, new) = (&run.old_system, &run.system);
    let kind = match crossing {
        crate::system::Crossing::Family => format!(
            "another family of systems ({} here, {} there)",
            new.family.map_or("no package manager moi knows", crate::system::Family::manager),
            old.family.map_or("none moi knows", crate::system::Family::manager)
        ),
        crate::system::Crossing::Version => "another version of the system".to_string(),
    };
    vec![
        String::new(),
        format!("This machine runs {}; the old server ran {}: {kind}.", new.name, old.name),
        "  Comes back: containers and their data, databases, users and their homes, your own units, scripts and cron jobs, moi and devbox.".to_string(),
        "  Listed, not installed: the old server's packages. Their names and versions do not fit here; the list is in the bundle under snapshot/packages, and each phase installs the one tool it needs under its name here.".to_string(),
        "  Stay as this system has them: files under /etc that belong to one of its packages. The old server's are in the bundle under snapshot/files/etc.".to_string(),
        "  Kept for reading, never applied: the old server's network configuration.".to_string(),
    ]
}

/// Which phases a set of options selects, in order.
pub fn selected(options: &Options) -> Result<Vec<&'static str>, Error> {
    let known = |name: &String| PHASES.iter().any(|(phase, _)| phase == name);
    for name in options.only.iter().chain(&options.skip).chain(options.from.iter()) {
        if !known(name) {
            return Err(Error::Usage(format!(
                "there is no phase {name}: `moi restore --list` shows the phases, in order"
            )));
        }
    }
    let mut started = options.from.is_none();
    let mut out = Vec::new();
    for (phase, _) in PHASES {
        started |= options.from.as_deref() == Some(phase);
        let wanted = options.only.is_empty() || options.only.iter().any(|o| o == phase);
        if started && wanted && !options.skip.iter().any(|s| s == phase) {
            out.push(phase);
        }
    }
    Ok(out)
}

/// Rebuild this machine from a bundle. Returns the number of warnings.
pub fn restore(host: &Arc<dyn Host>, bundle: &Path, options: &Options, out: &mut dyn Write) -> Result<usize, Error> {
    let phases = selected(options)?;
    let mut run = Run::open(host, bundle, options, out)?;
    // a system that undoes or blocks what a restore changes is not rebuilt this way
    if let crate::system::Kind::Generated(what) = &run.system.kind {
        return Err(Error::Usage(format!(
            "moi restore does not run here: {} is {what}, and it undoes or blocks changes made from outside it. Rebuild it its own way; the data is in the restic repository the recovery card names",
            run.system.name
        )));
    }
    if !run.dry() {
        host.create_dir_all(Path::new(LOG).parent().unwrap_or(Path::new("/")), 0o700)
            .map_err(|e| Error::host("cannot create the restore log's directory", e))?;
    }
    let stamp = crate::state::history::local(host.as_ref(), &host::format_rfc3339(host.now()));
    run.say(&format!(
        "moi restore{}  bundle: {}  ({stamp})",
        if options.dry_run { " (DRY RUN — nothing will change)" } else { "" },
        bundle.display()
    ));
    // another system than the old server's: said before anything is done, and asked about
    if let Some(crossing) = run.crossing {
        for line in crossing_statement(&run, crossing) {
            run.say(&line);
        }
        let question = Question::yes_no(
            format!("Rebuild {} on {}", run.old_system.name, run.system.name),
            "Rebuild the old server on this other system?",
            "nothing is changed on this machine; a machine with the old server's system can be rebuilt instead.",
        )
        .now(format!("this machine runs {}, the old server ran {}.", run.system.name, run.old_system.name))
        .yes("moi goes through the phases, asking before each, as said above: what fits here comes back, the rest is listed.")
        .undo("none needed now: each phase that runs prints its own whole undo, such as `moi restore --undo storage`");
        if !run.dry() && !run.confirm(&question, true) {
            run.say("stopped: nothing was changed on this machine");
            return Ok(run.warnings);
        }
    }
    // the phases that warned, for the command that runs them again
    let mut warned_in: Vec<&str> = Vec::new();
    for phase in phases {
        let what = PHASES.iter().find(|(name, _)| *name == phase).map_or("", |(_, what)| what);
        run.say("");
        run.say(&format!("==> phase: {phase} — {what}"));
        // every phase asks first (the look around before anything changes does not)
        let question = Question::yes_no(
            format!("The phase {phase}: {what}"),
            "Run it?",
            format!("it is skipped and nothing in it changes; `moi restore --from {phase}` runs it later."),
        )
        .yes(format!("moi does it now ({what}), asking again before anything that cannot be undone."))
        .undo(undo_text(phase));
        if !run.dry() && phase != "preflight" && !run.confirm(&question, true) {
            run.info("skipped: nothing in it was changed");
            continue;
        }
        let task = crate::ui::current().task(&format!("restore: {phase}"));
        let before = run.warnings;
        run.phase = phase.to_string();
        match phase {
            "preflight" => system::preflight(&mut run),
            "packages" => system::packages(&mut run),
            "users" => system::users(&mut run),
            "home" => system::home(&mut run),
            "storage" => storage::storage(&mut run),
            "dirs" => system::dirs(&mut run),
            "docker-engine" => apps::docker_engine(&mut run),
            "data" => apps::data(&mut run),
            "config" => system::config(&mut run),
            "ssh" => apps::ssh(&mut run),
            "scripts" => system::scripts(&mut run),
            "incus" => apps::incus(&mut run),
            "docker" => apps::docker(&mut run),
            "moi" => apps::moi(&mut run),
            "systemd" => system::systemd(&mut run),
            "cron" => system::cron(&mut run),
            "devbox" => apps::devbox(&mut run),
            "metrics" => apps::metrics(&mut run),
            "firewall" => apps::firewall(&mut run),
            "monitors" => apps::monitors(&mut run),
            "verify" => apps::verify(&mut run),
            _ => {}
        }
        let warned = run.warnings - before;
        if warned > 0 {
            warned_in.push(phase);
        }
        task.end(warned == 0, &format!("{warned} warnings, said above"));
        run.phase_done(phase);
    }
    run.say("");
    let warnings = run.warnings;
    let ending = if options.dry_run {
        "dry run finished: nothing was changed. `moi restore` does it, asking before each phase".to_string()
    } else if warnings == 0 {
        format!(
            "restore finished, with nothing to warn about. Every step is in {LOG}; next, reboot, and after it `moi verify` proves that everything came back"
        )
    } else {
        format!(
            "restore finished with {warnings} warnings (each said above, with what to do). Every step is in {LOG}; after fixing them, `moi restore --only {}` runs {} again",
            warned_in.join(","),
            if warned_in.len() == 1 { "that phase" } else { "those phases" }
        )
    };
    run.say(&ending);
    Ok(warnings)
}
