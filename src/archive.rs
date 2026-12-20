//! `moi archive`: what moi keeps before it removes or replaces something, and `moi archive clean`,
//! which empties it for good once the owner types `delete` (ARCHITECTURE.md § The archive).
//!
//! Everything moi removes or replaces goes into the state directory's `archive/` first: a route file
//! (`routes/`), Homepage's cards (`homepage/`), a monitor of Kuma's (`kuma/`), the rules an apply
//! replaced (`firewall/`), a file a change rewrote (`undo/`), what `moi clean` removed (`clean/`), a
//! restore phase's way back (`restore/`). Each entry is one thing kept there, with its date (from its
//! name where moi wrote one, else the file's), its size, and the undo that needs it: a stored `moi undo`
//! whose action names a path inside it, or a change whose undo text does. Removing an entry is a change
//! in `moi log` that cannot be undone and says so; `moi undo` afterwards says which `moi archive clean`
//! removed its copy, and when, instead of failing on a missing file.

use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde_json::{Value, json};

use crate::host::{FileKind, Host};
use crate::state::StateDir;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

pub use devbox_core::archive::{Clean, age, size_words};

/// Past this, `moi doctor` mentions the archive: 1 GiB, or 5% of the disk it is on, whichever is
/// less.
pub const LIMIT_BYTES: u64 = 1024 * 1024 * 1024;

/// The key in `moi.db` that records an entry `moi archive clean` removed, with the path after it.
const REMOVED: &str = "archive-removed:";

/// One thing moi's archive holds.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    /// What it is, as people read it: "route files moi replaced".
    pub what: String,
    /// Where it is.
    pub path: String,
    /// When it was kept, in Unix seconds; `None` when it cannot be told.
    pub at: Option<i64>,
    /// Its size in bytes.
    pub bytes: u64,
    /// The undos that need it, which stop working once it is removed (empty: none does).
    pub needed_by: Vec<String>,
}

impl Entry {
    /// What stops working without it, in a few words.
    fn needed(&self) -> String {
        if self.needed_by.is_empty() { "no undo of moi's".to_owned() } else { self.needed_by.join("; ") }
    }
}

/// What a folder of the archive holds, by its name.
fn group_words(group: &str) -> &'static str {
    match group {
        "routes" => "route files and proxy rules moi replaced",
        "homepage" => "Homepage's cards and files moi replaced",
        "kuma" => "Uptime Kuma's monitors moi deleted",
        "firewall" => "firewall rules an apply replaced",
        "ssh" => "SSH files moi replaced",
        "house" => "the house's DNS and DHCP settings moi replaced",
        "clean" => "what `moi clean` removed",
        "undo" => "files a change of moi's rewrote, kept for `moi undo`",
        "restore" => "files a restore phase replaced",
        _ => "other things moi kept",
    }
}

/// When an entry was kept: Unix seconds at the start of its name (`1797281953-routes`), or an undo
/// stamp (`2026-12-15T181500Z`); `None` when the name says neither.
fn named_time(name: &str) -> Option<i64> {
    let digits: String = name.chars().take_while(char::is_ascii_digit).collect();
    if digits.len() >= 10
        && let Ok(at) = digits.parse::<i64>()
        && at >= 1_000_000_000
    {
        return Some(at);
    }
    // 2026-12-15T181500Z
    let b = name.as_bytes();
    if b.len() >= 18 && b[4] == b'-' && b[7] == b'-' && b[10] == b'T' {
        let number = |range: std::ops::Range<usize>| name.get(range)?.parse::<i64>().ok();
        let days = crate::host::days_from_civil(number(0..4)?, number(5..7)?, number(8..10)?);
        return Some(days * 86_400 + number(11..13)? * 3600 + number(13..15)? * 60 + number(15..17)?);
    }
    None
}

/// The archive's folders: the state directory's, and restore's where the state directory is elsewhere.
fn roots(state: &StateDir) -> Vec<PathBuf> {
    let mut roots = vec![state.archive()];
    let fixed = PathBuf::from("/var/lib/moi/archive");
    if !roots.contains(&fixed) {
        roots.push(fixed);
    }
    roots
}

/// Everything the archive holds, grouped as `moi archive` lists it, oldest first in each group.
pub fn entries(host: &dyn Host, state: &StateDir, db: Option<&Db>) -> Vec<Entry> {
    let mut entries = Vec::new();
    for root in roots(state) {
        let mut groups = host.read_dir(&root).unwrap_or_default();
        groups.sort();
        for group in groups {
            let dir = root.join(&group);
            let Ok(meta) = host.symlink_metadata(&dir) else { continue };
            // restore's folder under the fixed path only, where the state directory is elsewhere
            if root != state.archive() && group != "restore" {
                continue;
            }
            if meta.kind != FileKind::Dir {
                entries.push(entry(host, db, group_words(""), &dir, &group, meta.mtime));
                continue;
            }
            let mut names = host.read_dir(&dir).unwrap_or_default();
            names.sort();
            for name in names {
                let path = dir.join(&name);
                let Ok(meta) = host.symlink_metadata(&path) else { continue };
                entries.push(entry(host, db, group_words(&group), &path, &name, meta.mtime));
            }
        }
    }
    let order = |what: &str| entries.iter().position(|e| e.what == what).unwrap_or(usize::MAX);
    let mut sorted = entries.clone();
    sorted.sort_by(|a, b| order(&a.what).cmp(&order(&b.what)).then(a.at.cmp(&b.at)).then(a.path.cmp(&b.path)));
    sorted
}

fn entry(host: &dyn Host, db: Option<&Db>, what: &str, path: &Path, name: &str, mtime: std::time::SystemTime) -> Entry {
    let at = named_time(name).or(Some(crate::host::unix_seconds(mtime)));
    let path_text = path.display().to_string();
    Entry {
        what: what.to_owned(),
        bytes: crate::backup::run::tree_size(host, path),
        at,
        needed_by: firewall_saving(path)
            .map_or_else(|| db.map(|db| needed_by(db, &path_text)).unwrap_or_default(), |back| vec![back]),
        path: path_text,
    }
}

/// A saving of the firewall's rules (`<archive>/firewall/2026-12-14T221322Z.v6.rules`) is the way
/// back of its apply, named by the file itself: `moi firewall restore 2026-12-14T221322Z`, whichever
/// of its families the file is (5F of QA pass 5). Never a stored text, which could name other tools.
fn firewall_saving(path: &Path) -> Option<String> {
    let name = path.file_name()?.to_string_lossy();
    let in_firewall = path.parent().and_then(Path::file_name).is_some_and(|dir| dir == "firewall");
    let saving = name.strip_suffix(".v4.rules").or_else(|| name.strip_suffix(".v6.rules")).filter(|_| in_firewall)?;
    Some(format!("`moi firewall restore {saving}` (the firewall's rules as they were before that apply)"))
}

/// The undos that need what is at `path`: stored `moi undo`s not done yet whose action names a path
/// inside it, and other changes whose undo text names it (`moi firewall restore …`).
fn needed_by(db: &Db, path: &str) -> Vec<String> {
    let inside =
        |text: &str| text.contains(&format!("{path}/")) || text.contains(&format!("{path}\"")) || text.ends_with(path);
    let mut found = Vec::new();
    if let Ok(mut statement) = db.conn().prepare("SELECT code, action FROM undos WHERE done IS NULL ORDER BY time") {
        let rows = statement.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)));
        for (code, action) in rows.into_iter().flatten().flatten() {
            if inside(&action) {
                found.push(format!("`moi undo {code}`"));
            }
        }
    }
    let name = Path::new(path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if let Ok(mut statement) =
        db.conn().prepare("SELECT what, undo FROM changes WHERE undo LIKE ?1 OR undo LIKE ?2 ORDER BY time")
    {
        let rows = statement.query_map([format!("%{path}%"), format!("%restore {name}`%")], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
        });
        for (what, undo) in rows.into_iter().flatten().flatten() {
            let undo = undo.unwrap_or_default();
            if undo.contains("`moi undo ") {
                continue; // named above, by its code
            }
            // 5AC of QA pass 5: only a whole command of moi's is an undo that stops working; a text
            // that names the file without one is no undo of moi's
            let Some(command) =
                undo.split('`').nth(1).filter(|c| crate::undo::is_a_moi_command(&format!("`{c}`")).is_ok())
            else {
                continue;
            };
            let command = format!("`{command}` ({what})");
            if !found.contains(&command) {
                found.push(command);
            }
        }
    }
    found
}

/// All the bytes it holds.
pub fn total(entries: &[Entry]) -> u64 {
    entries.iter().map(|e| e.bytes).sum()
}

/// The archive's line for `moi status` and the screen, or `None` when it is empty.
pub fn status_line(entries: &[Entry]) -> Option<String> {
    let n = entries.len();
    (n > 0).then(|| {
        format!(
            "{} in {n} {} (`moi archive` lists {}, `moi archive clean` empties it)",
            size_words(total(entries)),
            if n == 1 { "thing" } else { "things" },
            if n == 1 { "it" } else { "them" }
        )
    })
}

/// Whether it has grown past what `moi doctor` mentions: [`LIMIT_BYTES`], or 5% of the disk it is on.
pub fn too_big(host: &dyn Host, state: &StateDir, bytes: u64) -> bool {
    let disk = host.statvfs(&state.archive()).ok().map(|fs| fs.blocks * fs.block_size / 20);
    bytes > disk.map_or(LIMIT_BYTES, |five| five.min(LIMIT_BYTES))
}

/// `moi archive`: what it holds, grouped by what each is, with its date, size and what needs it.
pub fn list(host: &dyn Host, entries: &[Entry]) -> String {
    if entries.is_empty() {
        return "moi's archive is empty.\n".to_owned();
    }
    let zone = crate::devbox::zone(host);
    let now = crate::host::unix_seconds(host.now());
    let mut text = format!(
        "moi's archive holds {} in {} {}:\n",
        size_words(total(entries)),
        entries.len(),
        if entries.len() == 1 { "thing" } else { "things" }
    );
    let mut groups: Vec<&str> = entries.iter().map(|e| e.what.as_str()).collect();
    groups.dedup();
    for group in groups {
        let _ = writeln!(text, "\n{}:", capitalized(group));
        for entry in entries.iter().filter(|e| e.what == group) {
            let _ = writeln!(text, "  {}", line(entry, &zone, now));
            let _ = writeln!(text, "    needed by {}", entry.needed());
        }
    }
    text.push_str(
        "\n`moi archive clean` removes it for good, once you type delete; `--older-than 30d` only what is older, `--dry-run` only shows what would go.\n",
    );
    text
}

/// The archive as `--json` shows it.
pub fn json(entries: &[Entry]) -> Value {
    json!({ "ok": true, "total_bytes": total(entries), "entries": entries })
}

fn line(entry: &Entry, zone: &devbox_core::zone::Zone, now: i64) -> String {
    let at = entry.at.map_or_else(|| "date not known".to_owned(), |at| zone.near(at, now));
    format!("{} ({}, {at})", entry.path, size_words(entry.bytes))
}

fn capitalized(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map_or_else(String::new, |first| first.to_uppercase().chain(chars).collect())
}

/// An age as people say it: "2 weeks", "30 days", "12 hours".
pub(crate) fn age_words(secs: u64) -> String {
    let (n, unit) = match secs {
        s if s % (7 * 86_400) == 0 => (s / (7 * 86_400), "week"),
        s if s % 86_400 == 0 => (s / 86_400, "day"),
        s => (s.div_ceil(3600), "hour"),
    };
    format!("{n} {unit}{}", if n == 1 { "" } else { "s" })
}

/// `moi archive clean`: what would go, the space it frees and every undo that stops working; then,
/// once `delete` is typed, each is removed for good and kept as a change, and recorded so that `moi
/// undo` can say why its copy is gone. One that cannot be removed is said and the rest go on. A dry
/// run stops after the list. Returns how many were removed.
pub fn clean(host: &dyn Host, db: &Db, entries: &[Entry], asked: Clean, out: &mut dyn Write) -> usize {
    let zone = crate::devbox::zone(host);
    let now = crate::host::unix_seconds(host.now());
    let limit = asked.older_than.map(|age| now - i64::try_from(age).unwrap_or(i64::MAX / 2));
    let chosen: Vec<&Entry> =
        entries.iter().filter(|e| limit.is_none_or(|limit| e.at.is_some_and(|at| at <= limit))).collect();
    let older = asked.older_than.map(|age| format!(" kept more than {} ago", age_words(age))).unwrap_or_default();
    if chosen.is_empty() {
        let _ = writeln!(out, "Nothing in moi's archive{older}: nothing to remove.");
        return 0;
    }
    let freed: u64 = chosen.iter().map(|e| e.bytes).sum();
    let _ = writeln!(
        out,
        "{} moi's archive{older}, {}:",
        if asked.dry_run { "Would remove from" } else { "To remove from" },
        size_words(freed)
    );
    for entry in &chosen {
        let _ = writeln!(out, "  {}: {}", line(entry, &zone, now), entry.what);
        let _ = writeln!(out, "    stops working: {}", entry.needed());
    }
    let undated = entries.iter().filter(|e| limit.is_some() && e.at.is_none()).count();
    if undated > 0 {
        let _ = writeln!(out, "  ({undated} with no date to tell stays.)");
    }
    if asked.dry_run {
        let _ = writeln!(out, "Nothing removed: a dry run.");
        return 0;
    }
    let n = chosen.len();
    let question =
        Question::text("Remove from moi's archive for good", "Type delete to remove them", "nothing is removed.")
            .now(if n == 1 {
                format!("the archive holds this one, {}, listed above.", size_words(freed))
            } else {
                format!("the archive holds these {n}, {}, listed above.", size_words(freed))
            })
            .yes("delete typed: each is removed for good, and the undos above stop working.")
            .undo("none: what is removed cannot come back.");
    if !typed_delete(host, &question, out) {
        let _ = writeln!(out, "Nothing removed.");
        return 0;
    }
    let (mut removed, mut gone_bytes, mut failed) = (0, 0, Vec::new());
    for entry in chosen {
        match remove(host, db, entry, now, "you asked `moi archive clean` and typed delete") {
            Ok(()) => {
                removed += 1;
                gone_bytes += entry.bytes;
            }
            Err(why) => failed.push(format!("{} ({why})", entry.path)),
        }
    }
    let _ = writeln!(out, "✓ removed {removed} of {n} from moi's archive, freeing {}", size_words(gone_bytes));
    for failure in &failed {
        let _ = writeln!(out, "  ✗ couldn't remove {failure}; it stays");
    }
    removed
}

/// Remove one entry for good: a change that says which undo stops working, and remembered, so that
/// `moi undo` can say why its copy is gone.
fn remove(host: &dyn Host, db: &Db, entry: &Entry, now: i64, why: &str) -> std::io::Result<()> {
    let path = Path::new(&entry.path);
    match host.symlink_metadata(path) {
        Ok(meta) if meta.kind == FileKind::Dir => crate::init::remove_tree(host, path)?,
        Ok(_) => host.remove_file(path)?,
        // gone already: nothing to do, and nothing that needs it can use it
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
        Err(e) => return Err(e),
    }
    db.set_setting(&format!("{REMOVED}{}", entry.path), &now.to_string());
    talk::changed(
        host,
        Change::new(Place::Server, format!("moi's archive: {}", entry.path), why)
            .before(format!("kept, {}: {}", size_words(entry.bytes), entry.what))
            .after("removed for good")
            .undo(format!("none: removed for good; this no longer works: {}", entry.needed())),
    );
    Ok(())
}

/// What the daily job did to the archive.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Pruned {
    pub removed: usize,
    pub freed: u64,
    pub failed: Vec<String>,
}

/// The archive cleans itself (the daily job): what was kept longer ago than `archive.keep` goes, and
/// past `archive.max_size` the oldest goes first until the archive is under it. What has no date
/// counts as the oldest only for the size, never for the age: nothing says how old it is.
pub fn prune(host: &dyn Host, db: &Db, state: &StateDir, config: &crate::config::Archive) -> Pruned {
    let now = crate::host::unix_seconds(host.now());
    let keep = i64::try_from(config.keep.as_secs()).unwrap_or(i64::MAX / 2);
    let mut entries = entries(host, state, Some(db));
    entries.sort_by_key(|e| e.at.unwrap_or(0));
    let mut size = total(&entries);
    let mut pruned = Pruned::default();
    for entry in &entries {
        let old = entry.at.is_some_and(|at| at <= now - keep);
        let why = if old {
            format!("it was kept more than {} ago (`archive.keep`), and the daily job clears the archive", age_words(config.keep.as_secs()))
        } else if size > config.max_size.bytes() {
            format!(
                "the archive held more than {} (`archive.max_size`), and the daily job removes the oldest first",
                size_words(config.max_size.bytes())
            )
        } else {
            continue;
        };
        match remove(host, db, entry, now, &why) {
            Ok(()) => {
                pruned.removed += 1;
                pruned.freed += entry.bytes;
                size = size.saturating_sub(entry.bytes);
            }
            Err(e) => pruned.failed.push(format!("{} ({e})", entry.path)),
        }
    }
    pruned
}

/// Asks for `delete`, typed: a word that is not it is said and asked again, three times at most;
/// Enter or no answer keeps everything.
fn typed_delete(host: &dyn Host, question: &Question, out: &mut dyn Write) -> bool {
    for _ in 0..3 {
        match talk::ask_line(host, question) {
            Some(word) if word.trim() == "delete" => return true,
            Some(word) if !word.trim().is_empty() => {
                let _ = writeln!(out, "  you typed {}, not delete: nothing is removed yet", word.trim());
            }
            _ => return false,
        }
    }
    false
}

/// Why an undo cannot run: a path of moi's archive that it needs, which `moi archive clean` removed,
/// with the day. `None` when nothing it names was removed that way.
pub fn removed_for(host: &dyn Host, db: &Db, action_json: &str) -> Option<String> {
    let zone = crate::devbox::zone(host);
    let now = crate::host::unix_seconds(host.now());
    let mut statement = db.conn().prepare("SELECT key, value FROM settings WHERE key LIKE ?1").ok()?;
    let rows =
        statement.query_map([format!("{REMOVED}%")], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).ok()?;
    for (key, value) in rows.flatten() {
        let path = key.trim_start_matches(REMOVED);
        if action_json.contains(&format!("{path}/")) || action_json.contains(&format!("{path}\"")) {
            let at = value.parse::<i64>().ok().map_or_else(|| "earlier".to_owned(), |at| zone.near(at, now));
            return Some(format!(
                "its copy ({path}) was removed for good by `moi archive clean` {at}: there is nothing to put back"
            ));
        }
    }
    None
}
