//! The state dir as a git repository: one commit per snapshot that changed something, written with
//! gitoxide (no `git` binary).
//!
//! Spec: ARCHITECTURE.md § Snapshot (History). Only `snapshot/`, `NOTES.md` and `.gitignore` are committed.
//! Trees are built straight from the files (no index), so the repository never depends on a working
//! tree state that a crash could leave half-updated. The repository is opened *isolated*: neither the
//! machine's nor any user's git configuration is read.
//!
//! gitoxide needs a real directory, like SQLite needs a real file: `Host::real_path` is the bridge.

use std::collections::BTreeMap;
use std::path::Path;

use gix::bstr::ByteSlice;
use gix::objs::tree::EntryKind;
use serde::Serialize;
use serde_json::Value;

use super::StateDir;
use crate::error::Error;
use crate::host::{self, FileKind, Host};

const GITIGNORE: &str = "volatile/\nCONTEXT.md\naudit.md\n";
const BRANCH: &str = "refs/heads/main";
/// Name-status lines listed in a commit body.
const MAX_STATUS_LINES: usize = 60;
/// Commits kept in `volatile/changelog.txt` for the context file.
const CHANGELOG_COMMITS: usize = 25;

pub struct History {
    repo: gix::Repository,
}

impl std::fmt::Debug for History {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "History({})", self.repo.git_dir().display())
    }
}

/// One commit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// Full commit id.
    pub id: String,
    /// RFC 3339, UTC.
    pub time: String,
    pub subject: String,
    pub body: String,
}

/// How a path changed between two commits.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum Status {
    #[serde(rename = "A")]
    Added,
    #[serde(rename = "M")]
    Modified,
    #[serde(rename = "D")]
    Deleted,
}

impl Status {
    pub fn letter(self) -> char {
        match self {
            Status::Added => 'A',
            Status::Modified => 'M',
            Status::Deleted => 'D',
        }
    }
}

/// One changed file of a commit, with both versions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Change {
    pub status: Status,
    /// Relative to the state dir: `snapshot/docker/containers.json`.
    pub path: String,
    pub old: Option<Vec<u8>>,
    pub new: Option<Vec<u8>>,
}

fn git(e: impl std::fmt::Display) -> Error {
    Error::History(e.to_string())
}

/// Path → (kind, blob id) of every file in a tree.
type Files = BTreeMap<String, (EntryKind, gix::ObjectId)>;

impl History {
    /// Open the repository in the state dir, creating it on first use.
    pub fn open(host: &dyn Host, state: &StateDir) -> Result<Self, Error> {
        let dir = state.state();
        let real =
            host.real_path(&dir).map_err(|e| Error::host(format!("cannot open history in {}", dir.display()), e))?;
        // isolated from the machine's git configuration; the identity is for reflog lines only
        let options =
            gix::open::Options::isolated().config_overrides(["committer.name=moi", "committer.email=moi@localhost"]);
        let repo = if real.join(".git").is_dir() {
            gix::ThreadSafeRepository::open_opts(&real, options).map_err(git)?
        } else {
            gix::ThreadSafeRepository::init_opts(
                &real,
                gix::create::Kind::WithWorktree,
                gix::create::Options::default(),
                options,
            )
            .map_err(git)?
        };
        let ignore = dir.join(".gitignore");
        if host.read_to_string(&ignore).ok().as_deref() != Some(GITIGNORE) {
            host.write(&ignore, GITIGNORE.as_bytes(), 0o600).map_err(|e| Error::host("cannot write .gitignore", e))?;
        }
        Ok(Self { repo: repo.to_thread_local() })
    }

    fn head(&self) -> Option<gix::Commit<'_>> {
        self.repo.head_commit().ok()
    }

    /// Commit the current `snapshot/`, `NOTES.md` and `.gitignore` if they differ from the last commit.
    /// Returns the new commit, or `None` when nothing changed.
    pub fn commit(&self, host: &dyn Host, state: &StateDir) -> Result<Option<Entry>, Error> {
        let root = state.state();
        let mut files: Vec<String> = crate::snapshot::list_tree(host, &root, "snapshot");
        files.extend([".gitignore", "NOTES.md"].iter().filter(|f| host.exists(&root.join(f))).map(ToString::to_string));

        let mut editor = self.repo.edit_tree(gix::ObjectId::empty_tree(self.repo.object_hash())).map_err(git)?;
        for rel in &files {
            let path = root.join(rel);
            let (kind, content) = match host.symlink_metadata(&path).map(|m| m.kind) {
                Ok(FileKind::Symlink) => {
                    let target =
                        host.read_link(&path).map_err(|e| Error::host(format!("cannot read {}", path.display()), e))?;
                    (EntryKind::Link, target.to_string_lossy().into_owned().into_bytes())
                }
                Ok(FileKind::File) => (
                    EntryKind::Blob,
                    host.read(&path).map_err(|e| Error::host(format!("cannot read {}", path.display()), e))?,
                ),
                _ => continue,
            };
            let blob = self.repo.write_blob(&content).map_err(git)?;
            editor.upsert(rel.as_str(), kind, blob).map_err(git)?;
        }
        let tree = editor.write().map_err(git)?.detach();

        let head = self.head();
        if head.as_ref().and_then(|c| c.tree_id().ok()).is_some_and(|id| id.detach() == tree) {
            return Ok(None);
        }
        let message = match &head {
            None => format!("initial snapshot of {}", host::short_hostname(host)),
            Some(parent) => {
                let old = parent.tree_id().map_err(git)?.detach();
                let changes = self.changes_between(Some(old), tree)?;
                // a lock or a log an earlier moi recorded, leaving: no change of the server, so no
                // entry by itself. It goes with the next one, whose list of files says so
                if changes.iter().any(left) && changes.iter().all(|c| left(c) || c.path == MANIFEST) {
                    return Ok(None);
                }
                format!("changed: {}\n\n{}", subject(&changes), body(&changes))
            }
        };
        let name = "moi";
        let email = format!("moi@{}", host::short_hostname(host));
        let time = format!("{} +0000", host::unix_seconds(host.now()));
        let signature = gix::actor::SignatureRef { name: name.into(), email: email.as_str().into(), time: &time };
        let parents: Vec<gix::ObjectId> = head.iter().map(|c| c.id).collect();
        let id = self.repo.commit_as(signature, signature, BRANCH, message.trim_end(), tree, parents).map_err(git)?;
        self.entry(id.detach()).map(Some)
    }

    fn entry(&self, id: gix::ObjectId) -> Result<Entry, Error> {
        let commit = self.repo.find_commit(id).map_err(git)?;
        let message = commit.message().map_err(git)?;
        let seconds = commit.time().map_err(git)?.seconds;
        let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(seconds).unwrap_or(0));
        Ok(Entry {
            id: id.to_string(),
            time: host::format_rfc3339(time),
            subject: message.title.to_str_lossy().trim().to_string(),
            body: message.body.map(|b| b.to_str_lossy().trim_end().to_string()).unwrap_or_default(),
        })
    }

    /// The most recent `limit` commits, newest first.
    pub fn log(&self, limit: usize) -> Result<Vec<Entry>, Error> {
        let Some(head) = self.head() else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for info in self.repo.rev_walk([head.id]).first_parent_only().all().map_err(git)?.take(limit) {
            out.push(self.entry(info.map_err(git)?.id)?);
        }
        Ok(out)
    }

    /// Fold every commit older than `cutoff` (unix seconds) into one: the state as it was at the last of
    /// them, dated like it, saying how many snapshots it stands for. Newer commits keep everything but
    /// their ids. Objects nothing refers to any more are deleted, so the space comes back. Returns how
    /// many commits were folded (0 when fewer than two are that old).
    pub fn squash_before(&self, host: &dyn Host, state: &StateDir, cutoff: i64) -> Result<usize, Error> {
        let Some(head) = self.head() else { return Ok(0) };
        let mut all: Vec<gix::ObjectId> = Vec::new();
        for info in self.repo.rev_walk([head.id]).first_parent_only().all().map_err(git)? {
            all.push(info.map_err(git)?.id);
        }
        all.reverse();
        let seconds = |id: &gix::ObjectId| -> Result<i64, Error> {
            Ok(self.repo.find_commit(*id).map_err(git)?.time().map_err(git)?.seconds)
        };
        let mut old = 0;
        for id in &all {
            if seconds(id)? >= cutoff {
                break;
            }
            old += 1;
        }
        // the newest commit always stays itself, and one old commit is already as small as it gets
        let old = old.min(all.len().saturating_sub(1));
        if old < 2 {
            return Ok(0);
        }
        let last_old = self.repo.find_commit(all[old - 1]).map_err(git)?;
        let decoded = last_old.decode().map_err(git)?;
        let when = seconds(&all[old - 1])?;
        let date = host::format_rfc3339(
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(when).unwrap_or(0)),
        );
        let root = gix::objs::Commit {
            tree: last_old.tree_id().map_err(git)?.detach(),
            parents: Default::default(),
            author: decoded.author().map_err(git)?.to_owned().map_err(git)?,
            committer: decoded.committer().map_err(git)?.to_owned().map_err(git)?,
            encoding: None,
            message: format!(
                "history up to {} ({old} snapshots folded into one by state.history_keep)",
                local(host, &date)
            )
            .into(),
            extra_headers: Vec::new(),
        };
        let mut parent = self.repo.write_object(&root).map_err(git)?.detach();
        for id in &all[old..] {
            let commit = self.repo.find_commit(*id).map_err(git)?;
            let decoded = commit.decode().map_err(git)?;
            let rewritten = gix::objs::Commit {
                tree: commit.tree_id().map_err(git)?.detach(),
                parents: std::iter::once(parent).collect(),
                author: decoded.author().map_err(git)?.to_owned().map_err(git)?,
                committer: decoded.committer().map_err(git)?.to_owned().map_err(git)?,
                encoding: None,
                message: decoded.message.to_owned(),
                extra_headers: Vec::new(),
            };
            parent = self.repo.write_object(&rewritten).map_err(git)?.detach();
        }
        self.repo
            .reference(BRANCH, parent, gix::refs::transaction::PreviousValue::Any, "moi: old history folded")
            .map_err(git)?;
        self.prune(host, state, parent)?;
        Ok(old)
    }

    /// Delete every loose object that the history ending in `tip` does not reach, and the reflog that
    /// still names the old commits.
    fn prune(&self, host: &dyn Host, state: &StateDir, tip: gix::ObjectId) -> Result<(), Error> {
        let mut keep: std::collections::BTreeSet<gix::ObjectId> = std::collections::BTreeSet::new();
        for info in self.repo.rev_walk([tip]).all().map_err(git)? {
            let id = info.map_err(git)?.id;
            keep.insert(id);
            let mut trees = vec![self.repo.find_commit(id).map_err(git)?.tree_id().map_err(git)?.detach()];
            while let Some(tree) = trees.pop() {
                if !keep.insert(tree) {
                    continue;
                }
                for entry in self.repo.find_tree(tree).map_err(git)?.iter() {
                    let entry = entry.map_err(git)?;
                    match entry.kind() {
                        EntryKind::Tree => trees.push(entry.object_id()),
                        _ => {
                            keep.insert(entry.object_id());
                        }
                    }
                }
            }
        }
        let objects = state.state().join(".git/objects");
        for fan in host.read_dir(&objects).unwrap_or_default().into_iter().filter(|n| n.len() == 2) {
            let dir = objects.join(&fan);
            for name in host.read_dir(&dir).unwrap_or_default() {
                let reached =
                    gix::ObjectId::from_hex(format!("{fan}{name}").as_bytes()).is_ok_and(|id| keep.contains(&id));
                if !reached {
                    let _ = host.remove_file(&dir.join(&name));
                }
            }
        }
        let logs = state.state().join(".git/logs");
        if host.exists(&logs) {
            let _ = crate::init::remove_tree(host, &logs);
        }
        Ok(())
    }

    /// A commit and what it changed. `rev` is git revision syntax (`HEAD`, `HEAD~3`, an id prefix).
    pub fn show(&self, rev: &str) -> Result<(Entry, Vec<Change>), Error> {
        let id = self
            .repo
            .rev_parse_single(rev)
            .map_err(|_| Error::History(format!("no such revision: {rev} (see `moi log`)")))?
            .detach();
        let commit = self.repo.find_commit(id).map_err(|_| Error::History(format!("{rev} is not a commit")))?;
        let parent = commit.parent_ids().next().and_then(|p| self.repo.find_commit(p.detach()).ok());
        let old = parent.as_ref().and_then(|p| p.tree_id().ok()).map(gix::Id::detach);
        let changes = self.changes_between(old, commit.tree_id().map_err(git)?.detach())?;
        Ok((self.entry(id)?, changes))
    }

    /// The entries since `since` (unix seconds), newest first, in which nothing but captured files
    /// changed their content: no section moi writes, no file that came or went, no owner or mode.
    /// At most `limit` entries are looked at.
    pub fn alone_since(&self, since: i64, limit: usize) -> Result<Vec<Alone>, Error> {
        let Some(head) = self.head() else { return Ok(Vec::new()) };
        let mut out = Vec::new();
        for info in self.repo.rev_walk([head.id]).first_parent_only().all().map_err(git)?.take(limit) {
            let commit = self.repo.find_commit(info.map_err(git)?.id).map_err(git)?;
            let time = commit.time().map_err(git)?.seconds;
            if time < since {
                break;
            }
            let Some(parent) = commit.parent_ids().next().and_then(|p| self.repo.find_commit(p.detach()).ok()) else {
                break;
            };
            let old = parent.tree_id().map_err(git)?.detach();
            let changes = self.changes_between(Some(old), commit.tree_id().map_err(git)?.detach())?;
            let files: Vec<String> = changes
                .iter()
                .filter(|change| change.path != MANIFEST)
                .filter_map(|change| host_path(&change.path).map(str::to_string))
                .collect();
            let only_content = changes.iter().all(|change| {
                change.status == Status::Modified
                    && (host_path(&change.path).is_some()
                        || (change.path == MANIFEST && whose(change.old.as_deref()) == whose(change.new.as_deref())))
            });
            if only_content && !files.is_empty() {
                out.push(Alone { time, before: parent.time().map_err(git)?.seconds, files });
            }
        }
        Ok(out)
    }

    /// `volatile/changelog.txt`: the last commits, for the context file.
    pub fn changelog(&self, host: &dyn Host) -> Result<String, Error> {
        let zone = crate::daemon::zone::load(host);
        let mut out = String::new();
        for e in self.log(CHANGELOG_COMMITS)? {
            out.push_str(&format!("### {} — {}\n", display_time_in(&zone, &e.time), e.subject));
            if !e.body.is_empty() {
                out.push_str(&e.body);
                out.push('\n');
            }
        }
        Ok(out)
    }

    fn files(&self, tree: gix::ObjectId, prefix: &str, out: &mut Files) -> Result<(), Error> {
        files_of(&self.repo, tree, prefix, out)
    }

    fn changes_between(&self, old: Option<gix::ObjectId>, new: gix::ObjectId) -> Result<Vec<Change>, Error> {
        let (mut before, mut after) = (Files::new(), Files::new());
        if let Some(old) = old {
            self.files(old, "", &mut before)?;
        }
        self.files(new, "", &mut after)?;
        let blob =
            |id: &gix::ObjectId| -> Result<Vec<u8>, Error> { Ok(self.repo.find_blob(*id).map_err(git)?.data.clone()) };
        let mut out = Vec::new();
        for (path, (kind, id)) in &after {
            match before.get(path) {
                None => out.push(Change { status: Status::Added, path: path.clone(), old: None, new: Some(blob(id)?) }),
                Some((old_kind, old_id)) if old_kind != kind || old_id != id => out.push(Change {
                    status: Status::Modified,
                    path: path.clone(),
                    old: Some(blob(old_id)?),
                    new: Some(blob(id)?),
                }),
                Some(_) => {}
            }
        }
        for (path, (_, id)) in &before {
            if !after.contains_key(path) {
                out.push(Change { status: Status::Deleted, path: path.clone(), old: Some(blob(id)?), new: None });
            }
        }
        out.sort_by(|a, b| a.path.cmp(&b.path));
        Ok(out)
    }
}

/// An entry in which only captured files changed their content.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Alone {
    /// When it was recorded (unix seconds), and the entry before it.
    pub time: i64,
    pub before: i64,
    /// The files, as they are on the server.
    pub files: Vec<String>,
}

/// Mode, owner and group of every file a manifest lists (`snapshot::files::Store::manifest`).
fn whose(manifest: Option<&[u8]>) -> BTreeMap<String, String> {
    String::from_utf8_lossy(manifest.unwrap_or_default())
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split('\t').collect();
            Some(((*fields.get(3)?).to_string(), fields.get(..3)?.join("\t")))
        })
        .collect()
}

/// Every file of a tree, by path.
fn files_of(repo: &gix::Repository, tree: gix::ObjectId, prefix: &str, out: &mut Files) -> Result<(), Error> {
    let tree = repo.find_tree(tree).map_err(git)?;
    for entry in tree.iter() {
        let entry = entry.map_err(git)?;
        let path = format!("{prefix}{}", entry.filename().to_str_lossy());
        match entry.kind() {
            EntryKind::Tree => files_of(repo, entry.object_id(), &format!("{path}/"), out)?,
            kind => {
                out.insert(path, (kind, entry.object_id()));
            }
        }
    }
    Ok(())
}

/// `2026-11-26T17:00:00Z` → `2026-11-26 17:00`, UTC without saying so: only where a time cannot be
/// read, and kept to this file (sweep 8 of QA pass 5: a person reads local time, with its zone).
fn display_time(rfc3339: &str) -> String {
    rfc3339.get(..16).map_or_else(|| rfc3339.to_string(), |s| s.replace('T', " "))
}

/// `2026-11-26T17:00:00Z` as the server's clock shows it, with its zone's name: `2026-11-26 12:00 EST`
/// (G of QA pass 3, 4D of QA pass 4: a person reads local time, with the zone said).
pub fn display_time_in(zone: &crate::daemon::zone::Zone, rfc3339: &str) -> String {
    let Some(at) = crate::host::parse_rfc3339(rfc3339) else { return display_time(rfc3339) };
    zone.stamp(crate::host::unix_seconds(at))
}

/// An RFC 3339 time as a person on this server reads it near now: `21:05 EST`, `yesterday 18:15 EST`,
/// `tomorrow 03:30 EST`, else the date (4D of QA pass 4).
pub fn near(host: &dyn crate::host::Host, rfc3339: &str) -> String {
    let Some(at) = crate::host::parse_rfc3339(rfc3339) else { return display_time(rfc3339) };
    crate::daemon::zone::load(host).near(crate::host::unix_seconds(at), crate::host::unix_seconds(host.now()))
}

/// An RFC 3339 time as a person on this server reads it, with the date: `2026-11-26 12:00 EST`.
pub fn local(host: &dyn crate::host::Host, rfc3339: &str) -> String {
    display_time_in(&crate::daemon::zone::load(host), rfc3339)
}

const MANIFEST: &str = "snapshot/files.manifest.tsv";

/// A state path the way people know it: `snapshot/files/etc/hosts` is `/etc/hosts`.
pub fn host_path(path: &str) -> Option<&str> {
    path.strip_prefix("snapshot/files").filter(|p| p.starts_with('/'))
}

/// A file of the server that the snapshot no longer records by its name (a lock, a log:
/// [`crate::deployers::is_lock`], [`crate::deployers::is_log`]) and that leaves the history.
fn left(change: &Change) -> bool {
    change.new.is_none()
        && host_path(&change.path)
            .and_then(|path| path.rsplit('/').next())
            .is_some_and(|name| crate::deployers::is_lock(name) || crate::deployers::is_log(name))
}

/// `<areas>, <up to 4 file paths> +N files`. A file that only leaves ([`left`]) is not named.
fn subject(changes: &[Change]) -> String {
    let mut areas = std::collections::BTreeSet::new();
    let mut files = Vec::new();
    for c in changes.iter().filter(|c| c.path != MANIFEST && !left(c)) {
        if let Some(file) = host_path(&c.path) {
            files.push(file);
        } else if let Some(area) = c.path.strip_prefix("snapshot/") {
            areas.insert(area.split('/').next().unwrap_or(area));
        } else {
            areas.insert(c.path.as_str());
        }
    }
    let mut parts: Vec<&str> = areas.into_iter().collect();
    parts.extend(files.iter().take(4));
    let mut subject = if parts.is_empty() { "misc".to_string() } else { parts.join(", ") };
    if files.len() > 4 {
        subject.push_str(&format!(" +{} files", files.len() - 4));
    }
    subject
}

/// Container and service differences in words, then name-status lines.
fn body(changes: &[Change]) -> String {
    let mut lines = Vec::new();
    for (path, noun) in [("snapshot/docker/containers.json", "container"), ("snapshot/docker/services.json", "service")]
    {
        if let Some(c) = changes.iter().find(|c| c.path == path) {
            lines.extend(describe_list(noun, c.old.as_deref(), c.new.as_deref()));
        }
    }
    let status: Vec<String> = changes
        .iter()
        .filter(|c| c.path != MANIFEST)
        .map(|c| format!("{}\t{}", c.status.letter(), host_path(&c.path).unwrap_or(&c.path)))
        .collect();
    let more = status.len().saturating_sub(MAX_STATUS_LINES);
    lines.extend(status.into_iter().take(MAX_STATUS_LINES));
    if more > 0 {
        lines.push(format!("… and {more} more"));
    }
    lines.join("\n")
}

/// `+ container x (image)`, `- container y (image)`, `~ container z: env, mounts`.
fn describe_list(noun: &str, old: Option<&[u8]>, new: Option<&[u8]>) -> Vec<String> {
    let parse = |bytes: Option<&[u8]>| -> BTreeMap<String, Value> {
        let list: Vec<Value> = bytes.and_then(|b| serde_json::from_slice(b).ok()).unwrap_or_default();
        list.into_iter().filter_map(|item| Some((item["name"].as_str()?.to_string(), item))).collect()
    };
    let (old, new) = (parse(old), parse(new));
    let image = |item: &Value| item["image"].as_str().unwrap_or_default().to_string();
    let mut out = Vec::new();
    for (name, item) in &new {
        match old.get(name) {
            None => out.push(format!("+ {noun} {name} ({})", image(item))),
            Some(before) if before != item => {
                let keys: std::collections::BTreeSet<&String> =
                    before.as_object().into_iter().chain(item.as_object()).flat_map(|o| o.keys()).collect();
                let changed: Vec<&str> =
                    keys.into_iter().filter(|k| before[k.as_str()] != item[k.as_str()]).map(String::as_str).collect();
                out.push(format!("~ {noun} {name}: {}", changed.join(", ")));
            }
            Some(_) => {}
        }
    }
    for (name, item) in &old {
        if !new.contains_key(name) {
            out.push(format!("- {noun} {name} ({})", image(item)));
        }
    }
    out.sort_by(|a, b| a[2..].cmp(&b[2..]));
    out
}

/// `volatile/` file of the last commits for a program to read: `<RFC 3339 time>\t<subject>` lines. The
/// changelog is a person's, its times local with their zone, and is never parsed.
pub const CHANGES: &str = "changes.tsv";

/// Record the current state: commit if something changed and refresh `volatile/changelog.txt` and
/// [`CHANGES`].
pub fn record(host: &dyn Host, state: &StateDir) -> Result<Option<Entry>, Error> {
    let history = History::open(host, state)?;
    let committed = history.commit(host, state)?;
    let changelog = state.volatile().join("changelog.txt");
    let text = history.changelog(host)?;
    if host.read_to_string(&changelog).ok().as_deref() != Some(text.as_str()) {
        host.create_dir_all(&state.volatile(), 0o700).map_err(|e| Error::host("cannot write changelog", e))?;
        host.write(&changelog, text.as_bytes(), 0o600).map_err(|e| Error::host("cannot write changelog", e))?;
    }
    let changes = state.volatile().join(CHANGES);
    let lines: String =
        history.log(CHANGELOG_COMMITS)?.iter().map(|e| format!("{}\t{}\n", e.time, e.subject)).collect();
    if host.read_to_string(&changes).ok().as_deref() != Some(lines.as_str()) {
        host.create_dir_all(&state.volatile(), 0o700).map_err(|e| Error::host("cannot write changes", e))?;
        host.write(&changes, lines.as_bytes(), 0o600).map_err(|e| Error::host("cannot write changes", e))?;
    }
    Ok(committed)
}

/// True if this process may show secrets from the state dir: only root can read it anyway.
pub fn is_root(host: &dyn Host) -> bool {
    host.read_to_string(Path::new("/proc/self/status"))
        .ok()
        .and_then(|s| {
            s.lines().find_map(|l| l.strip_prefix("Uid:").map(|rest| rest.split_whitespace().nth(1) == Some("0")))
        })
        .unwrap_or(false)
}
