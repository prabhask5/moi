//! Writing a snapshot: generated files, verbatim copies of host files, the manifest, and the cleanup of
//! what is no longer produced. Every file in `snapshot/` and `volatile/` has a row in `moi.db`
//! (`snapshot_files`) naming the collector that owns it; for copied host files the row is also the
//! `(size, mtime, inode) → sha256` cache that lets an unchanged file be skipped without reading it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use super::Output;
use crate::error::Error;
use crate::host::{FileKind, Host, Metadata};
use crate::state::StateDir;
use crate::state::db::Db;

/// Files larger than `capture.max_file` are not copied but still hashed for the manifest, up to this
/// size; beyond it the manifest records `-` (hashing tens of gigabytes is not a snapshot's job).
const HASH_LIMIT: u64 = 64 << 20;

const GENERATED: &str = "gen";
const COPIED: &str = "file";
const LINK: &str = "link";
const SKIPPED: &str = "skipped";
const MANIFEST: &str = "snapshot/files.manifest.tsv";

/// A file that changed in this many snapshots in a row, with nothing else and no command in between,
/// changes by itself (ARCHITECTURE.md § Snapshot, A file that changes by itself).
pub const IN_A_ROW: i64 = 3;

/// Two changes further apart than this are not "in a row": a file somebody edits now and then.
const ROW_WINDOW: i64 = 86_400;

/// A file that changed alone this many times within [`TIMES_WINDOW`], each time with no command in the
/// hour before, changes by itself too: what an app rewrites once a day is never "in a row".
pub const TIMES: usize = 3;

/// The days [`TIMES`] changes must fall in.
pub const TIMES_DAYS: i64 = 7;

const TIMES_WINDOW: i64 = TIMES_DAYS * 86_400;

/// How long before a change a command must not have made one, for the change to count as the file's own.
const CALM: i64 = 3600;

/// Set once the history was looked at for what changed alone before this moi counted it.
const LEARNT: &str = "snapshot.learnt_from_history";

/// How many entries of the history that look reads at most.
const LEARN_FROM: usize = 1000;

/// What moi knows of a file that may change by itself (`self_changing` in `moi.db`).
#[derive(Debug, Clone, Default)]
struct Itself {
    streak: i64,
    last: i64,
    since: Option<i64>,
    /// When it changed alone with no command in the hour before, within [`TIMES_WINDOW`].
    times: Vec<i64>,
}

/// The files that change by themselves, as recorded: their copies are in the volatile tree.
pub fn by_itself(db: &Db) -> Vec<String> {
    let Ok(mut statement) = db.conn().prepare("SELECT path FROM self_changing WHERE since IS NOT NULL ORDER BY path")
    else {
        return Vec::new();
    };
    statement.query_map([], |row| row.get::<_, String>(0)).map(|rows| rows.flatten().collect()).unwrap_or_default()
}

/// Take `path`, or what is below it, off the files that change by themselves: the next snapshot
/// records them again. Returns the files taken off.
pub fn forget_by_itself(db: &Db, path: &str) -> Vec<String> {
    let path = path.trim_end_matches('/');
    let gone: Vec<String> =
        by_itself(db).into_iter().filter(|file| file == path || file.starts_with(&format!("{path}/"))).collect();
    for file in &gone {
        let _ = db.conn().execute("DELETE FROM self_changing WHERE path = ?1", [file]);
    }
    gone
}

fn by_times() -> String {
    format!("it changed by itself {TIMES} times in {TIMES_DAYS} days with nothing else")
}

/// The change that says a file's changes are out of the history from now on.
fn left_the_history(source: &str, why: String) -> crate::talk::Change {
    crate::talk::Change::new(crate::talk::Place::Server, format!("the history of {source}"), why)
        .before("every change of it was an entry")
        .after("its changes are out of the history, alone or with anything else; the backup holds it as before")
        .undo(format!("`moi audit --forget {source}`"))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Row {
    collector: String,
    kind: String,
    /// Host path of a copied file; empty for generated files.
    source: String,
    size: u64,
    mtime_ns: i64,
    inode: u64,
    mode: u32,
    uid: u32,
    gid: u32,
    /// Hex digest; `-> target` for symlinks; `-` when not hashed.
    sha256: String,
}

pub(crate) struct Outcome {
    pub changed: Vec<String>,
    pub stable_files: usize,
    pub files_read: usize,
}

pub(crate) struct Store<'a> {
    host: &'a dyn Host,
    root: PathBuf,
    db: &'a Db,
    max_file: u64,
    previous: BTreeMap<String, Row>,
    next: BTreeMap<String, Row>,
    changed: BTreeSet<String>,
    files_read: usize,
    /// No command of the owner's or of moi's made a change since the snapshot before this one.
    quiet: bool,
    /// Nothing of moi's made a change since then, the daemon's jobs neither: what a file holds now is
    /// not what moi wrote.
    untouched: bool,
    /// When the snapshot before this one was taken.
    before: Option<i64>,
    /// moi's own directories: nothing in them ever counts as changing by itself.
    own: [PathBuf; 2],
    now: i64,
    itself: BTreeMap<String, Itself>,
}

fn io(what: &str, path: &Path, e: std::io::Error) -> Error {
    Error::host(format!("cannot {what} {}", path.display()), e)
}

fn db_err(e: rusqlite::Error) -> Error {
    Error::Db(e.to_string())
}

fn mtime_ns(md: &Metadata) -> i64 {
    md.mtime.duration_since(UNIX_EPOCH).map_or(0, |d| i64::try_from(d.as_nanos()).unwrap_or(i64::MAX))
}

pub(crate) fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for byte in digest {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

impl<'a> Store<'a> {
    pub fn open(host: &'a dyn Host, state: &StateDir, db: &'a Db, max_file: u64) -> Result<Self, Error> {
        let mut previous = BTreeMap::new();
        let mut stmt = db
            .conn()
            .prepare("SELECT path, collector, kind, source, size, mtime_ns, inode, mode, uid, gid, sha256 FROM snapshot_files")
            .map_err(db_err)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    r.get::<_, String>(0)?,
                    Row {
                        collector: r.get(1)?,
                        kind: r.get(2)?,
                        source: r.get(3)?,
                        size: r.get::<_, i64>(4)?.cast_unsigned(),
                        mtime_ns: r.get(5)?,
                        inode: r.get::<_, i64>(6)?.cast_unsigned(),
                        mode: r.get(7)?,
                        uid: r.get(8)?,
                        gid: r.get(9)?,
                        sha256: r.get(10)?,
                    },
                ))
            })
            .map_err(db_err)?;
        for row in rows {
            let (path, row) = row.map_err(db_err)?;
            previous.insert(path, row);
        }
        let mut itself = BTreeMap::new();
        if let Ok(mut statement) = db.conn().prepare("SELECT path, streak, last, since, times FROM self_changing") {
            let rows = statement.query_map([], |r| {
                let times = r.get::<_, String>(4)?.split(',').filter_map(|at| at.parse().ok()).collect();
                Ok((r.get::<_, String>(0)?, Itself { streak: r.get(1)?, last: r.get(2)?, since: r.get(3)?, times }))
            });
            itself.extend(rows.map_err(db_err)?.flatten());
        }
        // what the daemon's jobs change by themselves is no command; what somebody typed is
        // (a file taken out of the history, or put back into it, is a change that wrote no file)
        let before = host
            .read_to_string(&state.volatile().join("captured-at"))
            .ok()
            .and_then(|text| crate::host::parse_rfc3339(text.trim()))
            .map(crate::host::unix_seconds);
        let quiet = before.is_some_and(|before| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM changes WHERE time > ?1 AND by NOT LIKE 'the daemon%' AND what NOT LIKE 'the history of %'",
                    [before],
                    |r| r.get::<_, i64>(0),
                )
                .is_ok_and(|commands| commands == 0)
        });
        let untouched = before.is_some_and(|before| {
            db.conn()
                .query_row(
                    "SELECT COUNT(*) FROM changes WHERE time > ?1 AND what NOT LIKE 'the history of %'",
                    [before],
                    |r| r.get::<_, i64>(0),
                )
                .is_ok_and(|changes| changes == 0)
        });
        let own = [PathBuf::from("/etc/moi"), state.state().parent().map_or_else(|| state.state(), Path::to_path_buf)];
        let mut store = Self {
            host,
            untouched,
            before,
            own,
            root: state.state(),
            db,
            max_file,
            previous,
            next: BTreeMap::new(),
            changed: BTreeSet::new(),
            files_read: 0,
            quiet,
            now: crate::host::unix_seconds(host.now()),
            itself,
        };
        if db.setting(LEARNT).is_none() {
            store.learn(state);
            db.set_setting(LEARNT, "1");
        }
        Ok(store)
    }

    /// Count what the history holds of the last [`TIMES_DAYS`] days: the entries in which a file
    /// changed alone, with nothing of moi's since the entry before and none in the hour before. A
    /// moi that counts only from its own first snapshot leaves a file an app rewrites once a day in
    /// the history for days more (seen on a real server, the day after the release that began to
    /// count). Once: from then on every snapshot counts for itself ([`Store::settle`]).
    fn learn(&mut self, state: &StateDir) {
        if !self.host.exists(&state.state().join(".git")) {
            return;
        }
        let Ok(history) = crate::state::history::History::open(self.host, state) else { return };
        let Ok(mut alone) = history.alone_since(self.now - TIMES_WINDOW, LEARN_FROM) else { return };
        alone.reverse();
        let calm = |from: i64, to: i64| {
            self.db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM changes WHERE time > ?1 AND time <= ?2 AND what NOT LIKE 'the history of %'",
                    [from, to],
                    |r| r.get::<_, i64>(0),
                )
                .is_ok_and(|changes| changes == 0)
        };
        let mut counted: BTreeSet<String> = BTreeSet::new();
        for entry in alone {
            if !calm(entry.before, entry.time) || !calm(entry.time - CALM, entry.time) {
                continue;
            }
            for source in entry.files {
                if self.own.iter().any(|dir| Path::new(&source).starts_with(dir)) {
                    continue;
                }
                let known = self.itself.entry(source.clone()).or_default();
                // a snapshot this moi counted itself is the same change, seconds before its entry
                if known.since.is_none() && !known.times.iter().any(|at| (entry.time - at).abs() <= 300) {
                    known.times.push(entry.time);
                    known.last = known.last.max(entry.time);
                    counted.insert(source);
                }
            }
        }
        for source in counted {
            let Some(known) = self.itself.get_mut(&source) else { continue };
            known.times.sort_unstable();
            if known.times.len() >= TIMES && self.previous.contains_key(&format!("snapshot/files{source}")) {
                known.since = Some(self.now);
                crate::talk::changed(self.host, left_the_history(&source, by_times()));
            }
        }
    }

    /// Store a collector's output. A path already claimed by an earlier collector is left to it.
    pub fn apply(&mut self, collector: &str, output: Output) -> Result<(), Error> {
        for (top, files) in [("snapshot", output.stable), ("volatile", output.volatile)] {
            for (rel, content) in files {
                let dest = format!("{top}/{rel}");
                if self.next.contains_key(&dest) {
                    continue;
                }
                self.write_if_changed(&dest, &content)?;
                self.next.insert(
                    dest,
                    Row {
                        collector: collector.to_string(),
                        kind: GENERATED.to_string(),
                        source: String::new(),
                        size: content.len() as u64,
                        mtime_ns: 0,
                        inode: 0,
                        mode: 0,
                        uid: 0,
                        gid: 0,
                        sha256: String::new(),
                    },
                );
            }
        }
        let sources: BTreeSet<PathBuf> = output.files.into_iter().collect();
        for source in sources {
            let dest = format!("snapshot/files{}", source.display());
            if self.next.contains_key(&dest) {
                continue;
            }
            // a file that changes by itself: its copy is kept, outside what the history holds, and what
            // the history holds of it stays as it was, whatever else changes. Only a command whose
            // change names the file has it recorded, once
            let aside = self.previous.contains_key(&dest)
                && self.itself.get(source.to_string_lossy().as_ref()).is_some_and(|known| known.since.is_some())
                && !self.named(&source.to_string_lossy());
            if aside {
                let beside = format!("volatile/files{}", source.display());
                if let Some(row) = self.copy(collector, &source, &beside)? {
                    self.next.insert(beside, row);
                    if let Some(held) = self.previous.get(&dest) {
                        self.next.insert(dest, held.clone());
                    }
                }
                continue;
            }
            if let Some(row) = self.copy(collector, &source, &dest)? {
                self.next.insert(dest, row);
            }
        }
        Ok(())
    }

    /// Keep everything a collector produced last time (it failed or timed out this time).
    pub fn keep_previous(&mut self, collector: &str) {
        for (path, row) in &self.previous {
            if row.collector == collector && !self.next.contains_key(path) {
                self.next.insert(path.clone(), row.clone());
            }
        }
    }

    /// `files.manifest.tsv`: mode, owner, group, path, size, sha256 of every captured host file, sorted
    /// by path.
    pub fn manifest(&self) -> String {
        let users = super::id_names(self.host, "/etc/passwd");
        let groups = super::id_names(self.host, "/etc/group");
        let mut rows: Vec<&Row> = self
            .next
            .iter()
            .filter(|(path, row)| path.starts_with("snapshot/") && row.kind != GENERATED)
            .map(|(_, row)| row)
            .collect();
        rows.sort_by(|a, b| a.source.cmp(&b.source));
        let mut out = String::new();
        for r in rows {
            let name = |map: &BTreeMap<u32, String>, id: u32| map.get(&id).cloned().unwrap_or_else(|| id.to_string());
            out.push_str(&format!(
                "{:o}\t{}\t{}\t{}\t{}\t{}\n",
                r.mode,
                name(&users, r.uid),
                name(&groups, r.gid),
                r.source,
                r.size,
                r.sha256
            ));
        }
        out
    }

    /// Whether a command, not a job of the daemon, made a change that names `source` since the snapshot
    /// before this one.
    fn named(&self, source: &str) -> bool {
        let Some(before) = self.before else { return false };
        let like = format!("%{}%", source.replace('%', "\\%").replace('_', "\\_"));
        self.db
            .conn()
            .query_row(
                "SELECT COUNT(*) FROM changes WHERE time > ?1 AND by NOT LIKE 'the daemon%'
                 AND what NOT LIKE 'the history of %'
                 AND (what LIKE ?2 ESCAPE '\\' OR IFNULL(before, '') LIKE ?2 ESCAPE '\\' OR IFNULL(after, '') LIKE ?2 ESCAPE '\\')",
                (before, like),
                |r| r.get::<_, i64>(0),
            )
            .is_ok_and(|commands| commands > 0)
    }

    /// After every collector's output: which captured files changed alone, and which of them did so
    /// often enough in a row to count as changing by themselves from the next snapshot on.
    ///
    /// "Alone" is: nothing but captured files changed their content (no section moi writes, no file
    /// that came or went, no owner or mode), and nothing of moi's made a change since the snapshot
    /// before. A file in moi's own directories never counts. The move is a change, with its undo.
    pub fn settle(&mut self) {
        let file = |path: &str| path.starts_with("snapshot/files/");
        let mut modified: Vec<String> = Vec::new();
        let mut other = self.changed.iter().any(|path| !file(path) && path != MANIFEST)
            || self
                .previous
                .keys()
                .any(|path| path.starts_with("snapshot/") && path != MANIFEST && !self.next.contains_key(path));
        for (path, row) in self.next.iter().filter(|(path, _)| file(path)) {
            match self.previous.get(path) {
                Some(old)
                    if (old.kind.as_str(), old.mode, old.uid, old.gid)
                        != (row.kind.as_str(), row.mode, row.uid, row.gid) =>
                {
                    other = true;
                }
                Some(old) if old.sha256 != row.sha256 => modified.push(row.source.clone()),
                Some(_) => {}
                None => other = true,
            }
        }
        let alone = self.quiet && self.untouched && !other;
        // the other way to count: alone, and nothing of moi's in the hour before, however long ago
        // the snapshot before this one was
        let calm = self.untouched
            && !other
            && self
                .db
                .conn()
                .query_row(
                    "SELECT COUNT(*) FROM changes WHERE time > ?1 AND what NOT LIKE 'the history of %'",
                    [self.now - CALM],
                    |r| r.get::<_, i64>(0),
                )
                .is_ok_and(|changes| changes == 0);
        let now = self.now;
        let mut moved = Vec::new();
        for source in modified {
            if self.own.iter().any(|dir| Path::new(&source).starts_with(dir)) {
                continue;
            }
            let known = self.itself.entry(source.clone()).or_default();
            if known.since.is_none() {
                let in_a_row = alone && known.streak > 0 && now - known.last <= ROW_WINDOW;
                known.streak = if in_a_row { known.streak + 1 } else { i64::from(alone) };
                if calm {
                    known.times.push(now);
                }
                known.times.retain(|at| now - at <= TIMES_WINDOW);
                if known.streak >= IN_A_ROW {
                    known.since = Some(now);
                    moved.push((
                        source,
                        format!("it changed by itself in {IN_A_ROW} snapshots in a row with nothing else"),
                    ));
                } else if known.times.len() >= TIMES {
                    known.since = Some(now);
                    moved.push((source, by_times()));
                }
            }
            known.last = now;
        }
        for (source, why) in moved {
            crate::talk::changed(self.host, left_the_history(&source, why));
        }
        // a file that is gone changes no more, and neither does one whose changes are too long ago
        let next = &self.next;
        self.itself.retain(|source, known| {
            known.times.retain(|at| now - at <= TIMES_WINDOW);
            (known.streak > 0 || known.since.is_some() || !known.times.is_empty())
                && next.contains_key(&format!("snapshot/files{source}"))
        });
    }

    /// Remove what nothing produced this time, drop empty directories, and record the new file table.
    pub fn finish(mut self) -> Result<Outcome, Error> {
        for top in ["snapshot", "volatile"] {
            for path in super::list_tree(self.host, &self.root, top) {
                // the changelog and its list are written after the commit that follows a snapshot
                // (state::history)
                let after_the_commit =
                    path == "volatile/changelog.txt" || path == format!("volatile/{}", crate::state::history::CHANGES);
                if self.next.contains_key(&path) || after_the_commit {
                    continue;
                }
                let abs = self.root.join(&path);
                self.host.remove_file(&abs).map_err(|e| io("remove", &abs, e))?;
                if top == "snapshot" {
                    self.changed.insert(path);
                }
            }
            self.remove_empty_dirs(&self.root.join(top));
        }
        // A row whose file is gone (state dir tampered with, failed collector's file deleted) is dropped.
        let root = self.root.clone();
        let host = self.host;
        self.next.retain(|path, row| row.kind == SKIPPED || host.exists(&root.join(path)));

        let tx = self.db.conn().unchecked_transaction().map_err(db_err)?;
        tx.execute("DELETE FROM snapshot_files", []).map_err(db_err)?;
        {
            let mut insert = tx
                .prepare(
                    "INSERT INTO snapshot_files (path, collector, kind, source, size, mtime_ns, inode, mode, uid, gid, sha256)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )
                .map_err(db_err)?;
            for (path, r) in &self.next {
                insert
                    .execute((
                        path,
                        &r.collector,
                        &r.kind,
                        &r.source,
                        r.size.cast_signed(),
                        r.mtime_ns,
                        r.inode.cast_signed(),
                        r.mode,
                        r.uid,
                        r.gid,
                        &r.sha256,
                    ))
                    .map_err(db_err)?;
            }
        }
        tx.execute("DELETE FROM self_changing", []).map_err(db_err)?;
        for (path, known) in &self.itself {
            let times = known.times.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
            tx.execute(
                "INSERT INTO self_changing (path, streak, last, since, times) VALUES (?1, ?2, ?3, ?4, ?5)",
                (path, known.streak, known.last, known.since, times),
            )
            .map_err(db_err)?;
        }
        tx.commit().map_err(db_err)?;
        let stable_files = self.next.iter().filter(|(p, r)| p.starts_with("snapshot/") && r.kind != SKIPPED).count();
        Ok(Outcome { changed: self.changed.into_iter().collect(), stable_files, files_read: self.files_read })
    }

    fn remove_empty_dirs(&self, dir: &Path) {
        for name in self.host.read_dir(dir).unwrap_or_default() {
            let child = dir.join(name);
            if self.host.symlink_metadata(&child).is_ok_and(|m| m.kind == FileKind::Dir) {
                self.remove_empty_dirs(&child);
                let _ = self.host.remove_dir(&child);
            }
        }
    }

    fn mark(&mut self, dest: &str) {
        if dest.starts_with("snapshot/") {
            self.changed.insert(dest.to_string());
        }
    }

    /// Make sure `dest`'s directory exists and nothing of the wrong type is in the way (a path that was
    /// a file last time and is a directory now, or the reverse).
    fn make_room(&self, dest: &str) -> Result<PathBuf, Error> {
        let abs = self.root.join(dest);
        let mut prefix = self.root.clone();
        let parts: Vec<&str> = dest.split('/').collect();
        for part in &parts[..parts.len().saturating_sub(1)] {
            prefix.push(part);
            if self.host.symlink_metadata(&prefix).is_ok_and(|m| m.kind != FileKind::Dir) {
                self.host.remove_file(&prefix).map_err(|e| io("replace", &prefix, e))?;
            }
        }
        if let Some(parent) = abs.parent() {
            self.host.create_dir_all(parent, 0o700).map_err(|e| io("create", parent, e))?;
        }
        if self.host.symlink_metadata(&abs).is_ok_and(|m| m.kind == FileKind::Dir) {
            self.remove_tree(&abs)?;
        }
        Ok(abs)
    }

    fn remove_tree(&self, dir: &Path) -> Result<(), Error> {
        for name in self.host.read_dir(dir).unwrap_or_default() {
            let child = dir.join(name);
            if self.host.symlink_metadata(&child).is_ok_and(|m| m.kind == FileKind::Dir) {
                self.remove_tree(&child)?;
            } else {
                self.host.remove_file(&child).map_err(|e| io("remove", &child, e))?;
            }
        }
        self.host.remove_dir(dir).map_err(|e| io("remove", dir, e))
    }

    fn write_if_changed(&mut self, dest: &str, content: &[u8]) -> Result<(), Error> {
        let abs = self.root.join(dest);
        let same = self.host.symlink_metadata(&abs).is_ok_and(|m| m.kind == FileKind::File)
            && self.host.read(&abs).is_ok_and(|old| old == content);
        if same {
            return Ok(());
        }
        let abs = self.make_room(dest)?;
        self.host.write(&abs, content, 0o600).map_err(|e| io("write", &abs, e))?;
        self.mark(dest);
        Ok(())
    }

    /// Copy one host file or symlink. `None` if it vanished or is neither.
    fn copy(&mut self, collector: &str, source: &Path, dest: &str) -> Result<Option<Row>, Error> {
        let Ok(md) = self.host.symlink_metadata(source) else { return Ok(None) };
        let mut row = Row {
            collector: collector.to_string(),
            kind: COPIED.to_string(),
            source: source.to_string_lossy().into_owned(),
            size: md.size,
            mtime_ns: mtime_ns(&md),
            inode: md.inode,
            mode: md.mode,
            uid: md.uid,
            gid: md.gid,
            sha256: String::new(),
        };
        let abs = self.root.join(dest);
        let on_disk = self.host.symlink_metadata(&abs).map(|m| m.kind).ok();
        match md.kind {
            FileKind::Symlink => {
                let Ok(target) = self.host.read_link(source) else { return Ok(None) };
                row.kind = LINK.to_string();
                row.sha256 = format!("-> {}", target.display());
                let same = on_disk == Some(FileKind::Symlink) && self.host.read_link(&abs).is_ok_and(|t| t == target);
                if !same {
                    let abs = self.make_room(dest)?;
                    self.host.symlink(&target, &abs).map_err(|e| io("write", &abs, e))?;
                    self.mark(dest);
                }
            }
            FileKind::File => {
                let too_big = md.size > self.max_file;
                row.kind = if too_big { SKIPPED } else { COPIED }.to_string();
                // Unchanged since last time: neither read nor rewritten.
                if let Some(old) = self.previous.get(dest) {
                    let unchanged =
                        Row { collector: old.collector.clone(), sha256: old.sha256.clone(), ..row.clone() } == *old;
                    if unchanged && (too_big || on_disk == Some(FileKind::File)) {
                        row.sha256.clone_from(&old.sha256);
                        return Ok(Some(row));
                    }
                }
                if too_big {
                    row.sha256 = if md.size <= HASH_LIMIT {
                        self.files_read += 1;
                        self.host.read(source).map_or_else(|_| "-".to_string(), |data| sha256_hex(&data))
                    } else {
                        "-".to_string()
                    };
                    if on_disk.is_some() {
                        self.host.remove_file(&abs).map_err(|e| io("remove", &abs, e))?;
                        self.mark(dest);
                    }
                } else {
                    let Ok(data) = self.host.read(source) else { return Ok(None) };
                    self.files_read += 1;
                    row.size = data.len() as u64;
                    row.sha256 = sha256_hex(&data);
                    self.write_if_changed(dest, &data)?;
                }
            }
            FileKind::Dir | FileKind::Other => return Ok(None),
        }
        Ok(Some(row))
    }
}
