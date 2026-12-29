//! A host that changes nothing: what a command would do, made by running it.
//!
//! Spec: ARCHITECTURE.md § The connector (Plans). A plan is the command itself, run as at the
//! terminal, on this host: everything it reads comes from the machine, everything it would change is
//! kept here instead and written down. Files it writes are kept in memory, so that what it reads back
//! is what it wrote; a program that changes something is not run; a request that is not a read is
//! not sent, and is answered as if it was accepted; the clock moves on past every wait at once. Every
//! question is answered from the answers given, or by its default, and written down with its id.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Cursor, Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use serde::{Deserialize, Serialize};

use super::{Cmd, CmdOutput, Conn, FileKind, FsUsage, Host, Listener, Metadata, Watch};
use crate::talk::{Change, Record, Terminal};

/// A file as the command left it, in memory.
#[derive(Debug, Clone)]
enum Kept {
    File { data: Vec<u8>, mode: u32 },
    Dir,
    Link(PathBuf),
    Gone,
}

/// Something the command would have done to the machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Effect {
    /// A file written: its text before and after where it is short text, else only its size.
    Write {
        path: String,
        before: Option<String>,
        after: Option<String>,
    },
    Remove {
        path: String,
    },
    Dir {
        path: String,
    },
    Link {
        path: String,
        target: String,
    },
    Mode {
        path: String,
        mode: String,
    },
    /// A program that changes something.
    Run {
        line: String,
    },
    /// A request that is not a read, without its body or headers (they can hold a secret).
    Send {
        method: String,
        to: String,
    },
}

/// A question the command asked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Asked {
    /// What a session gives the answer as: the question's text, hashed.
    pub id: String,
    pub text: String,
    /// `yes_no`, `choice`, `line` or `secret`.
    pub kind: String,
    /// The answer Enter gives: `yes`, `no`, a choice's name, or nothing.
    pub default: Option<String>,
    pub choices: Vec<String>,
    /// What it was answered with in this run: `None` for a secret, which is typed on the approval page.
    pub answer: Option<String>,
    /// Whether the answer was given, rather than taken from the default.
    pub given: bool,
}

impl Asked {
    /// What the command takes `answer` as: `yes` for `Y`, a choice's name for its number or its first
    /// letters, the default for nothing. One it would not take stays as it is.
    #[must_use]
    pub fn means(&self, answer: &str) -> String {
        let answer = answer.trim();
        if answer.is_empty() {
            return self.default.clone().unwrap_or_default();
        }
        match (self.kind.as_str(), answer.to_lowercase().as_str()) {
            ("yes_no", "y" | "yes") => "yes".into(),
            ("yes_no", "n" | "no") => "no".into(),
            ("choice", _) => {
                let names: Vec<&str> = self.choices.iter().map(String::as_str).collect();
                devbox_core::talk::chosen(answer, &names, 0).map_or_else(|| answer.into(), |i| names[i].into())
            }
            _ => answer.into(),
        }
    }

    /// The question in one line: what it is about, then what is asked, without what it explains between.
    #[must_use]
    pub fn question(&self) -> String {
        let lines: Vec<&str> = self.text.lines().filter(|l| !l.trim().is_empty()).collect();
        let about = lines.iter().take_while(|l| !l.starts_with("  ")).count().max(1).min(lines.len());
        let mut words = lines[..about].join(" ");
        if self.kind != "choice"
            && let Some(last) = lines[about..].last()
        {
            words = format!("{words} {}", last.trim());
        }
        words.split_whitespace().collect::<Vec<_>>().join(" ")
    }
}

#[derive(Debug, Default)]
struct Shared {
    files: BTreeMap<PathBuf, Kept>,
    effects: Vec<Effect>,
    asked: Vec<Asked>,
    /// Time skipped by waits that were not waited for.
    skipped: Duration,
    /// Random bytes given so far.
    random: u64,
    /// Changes announced so far.
    changes: usize,
    /// The first request that was not sent, and how many changes and effects came before it: what
    /// follows it depends on an answer the plan made up.
    first_send: Option<(usize, usize, String)>,
    /// How much the command had printed when it got to that request.
    printed: usize,
    /// What the command prints, as far as it got.
    output: Option<Arc<Mutex<Vec<u8>>>>,
    /// Uptime Kuma's made-up answers to the events that were not sent, by socket.io session, until they
    /// are polled.
    kuma: BTreeMap<String, Vec<String>>,
}

/// Short text is kept whole in a plan; anything else only by its size.
const TEXT: usize = 16 * 1024;

fn text_of(data: &[u8]) -> String {
    if data.len() <= TEXT
        && let Ok(text) = std::str::from_utf8(data)
    {
        return text.to_string();
    }
    format!("({} bytes)", data.len())
}

fn normal(path: &Path) -> PathBuf {
    let mut out = PathBuf::from("/");
    for c in path.components() {
        match c {
            Component::Normal(part) => out.push(part),
            Component::ParentDir => {
                out.pop();
            }
            _ => {}
        }
    }
    out
}

/// The host a plan runs on: `inner`, which is only read.
#[derive(Debug)]
pub struct DryHost {
    inner: Arc<dyn Host>,
    answers: BTreeMap<String, String>,
    shared: Arc<Mutex<Shared>>,
    record: Record,
    /// The time the plan is made at, where it is made again.
    clock: Option<SystemTime>,
}

/// What a run on a [`DryHost`] did instead of changing the machine.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Done {
    pub effects: Vec<Effect>,
    pub asked: Vec<Asked>,
    /// The first request that was not sent: (changes before it, effects before it, where it went).
    pub first_send: Option<(usize, usize, String)>,
    /// How many bytes the command had printed by then.
    pub printed: usize,
}

impl DryHost {
    /// A host that reads `inner` and changes nothing; questions are answered from `answers` (by
    /// [`question_id`]), each one not there by its default.
    pub fn new(inner: Arc<dyn Host>, answers: BTreeMap<String, String>) -> Self {
        Self { inner, answers, shared: Arc::default(), record: Record::default(), clock: None }
    }

    /// Watch what the command prints into `output`, to tell how far it had got at the first request
    /// that was not sent.
    #[must_use]
    pub fn printing_into(self, output: Arc<Mutex<Vec<u8>>>) -> Self {
        self.lock().output = Some(output);
        self
    }

    /// Make the plan as at `clock`: made again later, a name or a text that holds the time is the same.
    #[must_use]
    pub fn at(mut self, clock: SystemTime) -> Self {
        self.clock = Some(clock);
        self
    }

    /// What the command would have done, and what it asked.
    pub fn done(&self) -> Done {
        let shared = self.lock();
        Done {
            effects: shared.effects.clone(),
            asked: shared.asked.clone(),
            first_send: shared.first_send.clone(),
            printed: shared.printed,
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Shared> {
        self.shared.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn kept(&self, path: &Path) -> Option<Kept> {
        self.lock().files.get(&normal(path)).cloned()
    }

    fn effect(&self, effect: Effect) {
        self.lock().effects.push(effect);
    }

    fn keep_file(&self, path: &Path, data: Vec<u8>, mode: u32) {
        let path = normal(path);
        let before = match self.kept(&path) {
            Some(Kept::File { data, .. }) => Some(text_of(&data)),
            Some(_) => None,
            None => self.inner.read(&path).ok().map(|d| text_of(&d)),
        };
        let after = Some(text_of(&data));
        let mut shared = self.lock();
        let shown = path.display().to_string();
        // a file written again in the same run is one change
        shared.effects.retain(|e| !matches!(e, Effect::Write { path, .. } if *path == shown));
        if before != after {
            shared.effects.push(Effect::Write { path: shown, before, after });
        }
        shared.files.insert(path, Kept::File { data, mode });
    }

    fn answer(&self, prompt: &str, secret: bool) -> Option<String> {
        let asked = parse_question(prompt, secret);
        let given = self.answers.get(&asked.id).map(|a| asked.means(a));
        let answer = if secret { None } else { given.clone().or_else(|| asked.default.clone()) };
        let is_given = given.is_some();
        self.lock().asked.push(Asked { answer: answer.clone(), given: is_given, ..asked });
        if secret {
            return None;
        }
        // the terminal's own words for the default: Enter
        if is_given { given } else { Some(String::new()) }
    }
}

/// The id of a question: its subject (the first line) and its prompt (the last), hashed. The same
/// question asked again, by a plan made again or by the apply, has the same id, also where what it
/// says in between follows from other answers.
pub fn question_id(prompt: &str) -> String {
    let text = strip_hint(prompt);
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
    let (first, last) = (lines.first().copied().unwrap_or(""), lines.last().copied().unwrap_or(""));
    let words: String = format!("{first} {last}").split_whitespace().collect::<Vec<_>>().join(" ");
    use sha2::Digest;
    let hash = sha2::Sha256::digest(words.as_bytes());
    hash.iter().take(6).map(|b| format!("{b:02x}")).collect()
}

/// `text` without the terminal's escapes for bold and colour.
fn plain(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        if c == '\u{1b}' {
            // ESC [ … letter
            for e in chars.by_ref() {
                if e.is_ascii_alphabetic() {
                    break;
                }
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn strip_hint(prompt: &str) -> String {
    let mut text = plain(prompt.trim_end());
    for hint in ["[Y/n]", "[y/N]"] {
        if let Some(cut) = text.strip_suffix(hint) {
            text = cut.trim_end().to_string();
        }
    }
    if let Some(at) = text.rfind("Number or name [") {
        text.truncate(at);
    }
    text
}

/// A question's id, kind, default and choices, from how the terminal shows it.
fn parse_question(prompt: &str, secret: bool) -> Asked {
    let plain = plain(prompt);
    let trimmed = plain.trim_end();
    let id = question_id(prompt);
    let text = strip_hint(prompt).trim().to_string();
    let mut asked =
        Asked { id, text, kind: "line".into(), default: None, choices: Vec::new(), answer: None, given: false };
    if secret {
        asked.kind = "secret".into();
    } else if trimmed.ends_with("[Y/n]") {
        asked.kind = "yes_no".into();
        asked.default = Some("yes".into());
    } else if trimmed.ends_with("[y/N]") {
        asked.kind = "yes_no".into();
        asked.default = Some("no".into());
    } else if let Some(at) = trimmed.rfind("Number or name [") {
        asked.kind = "choice".into();
        for line in trimmed.lines() {
            let line = line.trim_start();
            if let Some((n, rest)) = line.split_once(". ")
                && n.parse::<usize>().is_ok()
            {
                let rest = rest.trim_end_matches(" (Enter)");
                let name = rest.split("  ").next().unwrap_or(rest).trim().to_string();
                if line.ends_with(" (Enter)") {
                    asked.default = Some(name.clone());
                }
                asked.choices.push(name);
            }
        }
        let _ = at;
    }
    asked
}

/// Whether a command line, as `Cmd::line` writes it, only reads (for tests that look at what ran).
#[must_use]
pub fn only_reads_line(line: &str) -> bool {
    let mut words = line.split_whitespace();
    let Some(program) = words.next() else { return true };
    only_reads(&Cmd::new(program).args(words))
}

/// Programs, and their first words, that only read: these run during a plan, as everything else
/// moi reads does. Every other program is not run, and is written down.
fn only_reads(cmd: &Cmd) -> bool {
    let args: Vec<&str> = cmd.args.iter().map(String::as_str).collect();
    let first = args.iter().copied().find(|a| !a.starts_with('-')).unwrap_or("");
    let has = |flag: &str| args.iter().any(|a| a.starts_with(flag));
    match cmd.program.as_str() {
        "systemctl" => {
            matches!(first, "show" | "is-active" | "is-enabled" | "is-failed" | "is-system-running" | "cat" | "status")
                || first.starts_with("list-")
        }
        "journalctl" => !has("--vacuum") && !has("--rotate") && !has("--flush"),
        "docker" => match first {
            "ps" | "inspect" | "images" | "version" | "info" => true,
            "compose" => matches!(compose_verb(&args), "ls" | "ps" | "config" | "images"),
            "volume" | "image" | "network" | "container" => {
                matches!(args.get(1), Some(&("ls" | "inspect" | "list")))
            }
            _ => false,
        },
        "ip" => !args.iter().any(|a| matches!(*a, "add" | "del" | "delete" | "set" | "flush" | "change" | "replace")),
        "ss"
        | "lsblk"
        | "blkid"
        | "uname"
        | "smartctl"
        | "lvs"
        | "pvs"
        | "vgs"
        | "rpm"
        | "apt-cache"
        | "getent"
        | "id"
        | "iptables-save"
        | "ip6tables-save"
        | "sshd"
        | "wg"
        | "hostname"
        | "df"
        | "systemd-detect-virt" => true,
        "iptables" | "ip6tables" => args.iter().any(|a| matches!(*a, "-S" | "-L" | "--list" | "--list-rules")),
        "nft" => first == "list",
        "firewall-cmd" => {
            args.iter().all(|a| {
                a.starts_with("--state")
                    || a.starts_with("--list")
                    || a.starts_with("--get")
                    || a.starts_with("--query")
                    || a.starts_with("--zone")
                    || a.starts_with("--permanent")
            }) && !args.is_empty()
                && !args.iter().all(|a| a.starts_with("--zone") || a.starts_with("--permanent"))
        }
        "ufw" => matches!(first, "status" | "show"),
        "ipset" => first == "list",
        "cscli" => args.get(1) == Some(&"list"),
        "tailscale" => matches!(first, "status" | "ip" | "version"),
        "resolvectl" => matches!(args.as_slice(), [] | ["status" | "dns"] | ["query", ..]),
        "fail2ban-client" => matches!(first, "status" | "version" | "ping"),
        "mdadm" => has("--detail") || has("--examine") || has("--query"),
        "zfs" | "zpool" => matches!(first, "list" | "get" | "status"),
        "btrfs" => args.iter().any(|a| matches!(*a, "show" | "list" | "usage" | "df")),
        "restic" => matches!(first, "version" | "snapshots" | "stats" | "ls" | "cat" | "check" | "find"),
        "incus" => {
            matches!(first, "list" | "info" | "version")
                || matches!(args.as_slice(), ["config" | "profile" | "network" | "storage" | "project", "show", ..])
                || args.starts_with(&["snapshot", "list"])
                || args == ["admin", "init", "--dump"]
        }
        "apt-get" => has("-s") || has("--simulate"),
        "dnf" => {
            (has("-C") || first == "repoquery") && !args.iter().any(|a| matches!(*a, "install" | "remove" | "upgrade"))
        }
        "pacman" => args.first().is_some_and(|a| a.starts_with("-Q") || a.starts_with("-Sl") || a.starts_with("-Si")),
        "zypper" => matches!(first, "list-updates" | "packages" | "search"),
        "crontab" => has("-l"),
        "systemd-tmpfiles" => has("--cat-config"),
        "timedatectl" | "hostnamectl" | "loginctl" => matches!(first, "show" | "status" | "list-sessions" | ""),
        _ => false,
    }
}

/// What `docker compose` is asked to do: the first word after its own options. A word further on can be
/// the name of a service.
fn compose_verb<'a>(args: &[&'a str]) -> &'a str {
    let mut rest = args.iter().copied().skip_while(|a| *a != "compose").skip(1);
    while let Some(word) = rest.next() {
        if !word.starts_with('-') {
            return word;
        }
        // these take a value: the word after them, where it is not joined with `=`
        if matches!(
            word,
            "-p" | "--project-name" | "--project-directory" | "-f" | "--file" | "--env-file" | "--profile"
        ) {
            rest.next();
        }
    }
    ""
}

impl Terminal for DryHost {
    fn ask(&self, prompt: &str, _timeout: Duration) -> io::Result<Option<String>> {
        Ok(self.answer(prompt, false))
    }

    fn at_terminal(&self) -> bool {
        true
    }

    fn ask_secret(&self, prompt: &str, _timeout: Duration) -> io::Result<Option<String>> {
        Ok(self.answer(prompt, true))
    }

    fn changes(&self) -> &Record {
        &self.record
    }

    fn changed(&self, change: Change) {
        self.lock().changes += 1;
        self.record.keep(change);
    }
}

/// A writer that keeps what it is given in the plan's files when it is dropped.
struct Keeping {
    host: Arc<Mutex<Shared>>,
    inner: Arc<dyn Host>,
    path: PathBuf,
    mode: u32,
    data: Vec<u8>,
}

impl Write for Keeping {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.data.extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Drop for Keeping {
    fn drop(&mut self) {
        let dry = DryHost {
            inner: Arc::clone(&self.inner),
            answers: BTreeMap::new(),
            shared: Arc::clone(&self.host),
            record: Record::default(),
            clock: None,
        };
        dry.keep_file(&self.path, std::mem::take(&mut self.data), self.mode);
    }
}

fn metadata_of(kept: &Kept) -> io::Result<Metadata> {
    let (kind, size, mode) = match kept {
        Kept::File { data, mode } => (FileKind::File, data.len() as u64, *mode),
        Kept::Dir => (FileKind::Dir, 0, 0o755),
        Kept::Link(_) => (FileKind::Symlink, 0, 0o777),
        Kept::Gone => return Err(io::ErrorKind::NotFound.into()),
    };
    Ok(Metadata { kind, size, on_disk: size, mode, uid: 0, gid: 0, mtime: SystemTime::UNIX_EPOCH, inode: 0, dev: 0 })
}

impl Host for DryHost {
    fn planning(&self) -> bool {
        true
    }

    fn session(&self) -> bool {
        true
    }

    fn wall_clock(&self) -> SystemTime {
        self.inner.wall_clock()
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        match self.kept(path) {
            Some(Kept::File { data, .. }) => Ok(data),
            Some(Kept::Link(target)) => self.read(&target),
            Some(Kept::Dir) => Err(io::Error::new(io::ErrorKind::IsADirectory, "a directory")),
            Some(Kept::Gone) => Err(io::ErrorKind::NotFound.into()),
            None => self.inner.read(path),
        }
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn Read + Send>> {
        match self.kept(path) {
            None => self.inner.open(path),
            Some(_) => Ok(Box::new(Cursor::new(self.read(path)?))),
        }
    }

    fn create(&self, path: &Path, mode: u32) -> io::Result<Box<dyn Write + Send>> {
        Ok(Box::new(Keeping {
            host: Arc::clone(&self.shared),
            inner: Arc::clone(&self.inner),
            path: path.to_path_buf(),
            mode,
            data: Vec::new(),
        }))
    }

    fn append(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        let mut all = self.read(path).unwrap_or_default();
        all.extend_from_slice(data);
        self.keep_file(path, all, mode);
        Ok(())
    }

    fn lock(&self, _path: &Path) -> io::Result<Option<Box<dyn std::any::Any + Send>>> {
        // a plan holds no lock: the apply takes it
        Ok(Some(Box::new(())))
    }

    fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        match self.kept(path) {
            Some(Kept::Link(target)) => self.metadata(&target),
            Some(kept) => metadata_of(&kept),
            None => self.inner.metadata(path),
        }
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<Metadata> {
        match self.kept(path) {
            Some(kept) => metadata_of(&kept),
            None => self.inner.symlink_metadata(path),
        }
    }

    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        match self.kept(path) {
            Some(Kept::Link(target)) => Ok(target),
            Some(_) => Err(io::Error::new(io::ErrorKind::InvalidInput, "not a link")),
            None => self.inner.read_link(path),
        }
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<String>> {
        let dir = normal(path);
        let shared = self.lock();
        let made = matches!(shared.files.get(&dir), Some(Kept::Dir));
        let mut names: BTreeSet<String> = match self.inner.read_dir(&dir) {
            Ok(names) => names.into_iter().collect(),
            Err(_) if made => BTreeSet::new(),
            Err(e) => return Err(e),
        };
        for (p, kept) in &shared.files {
            if p.parent() == Some(dir.as_path())
                && let Some(name) = p.file_name()
            {
                let name = name.to_string_lossy().to_string();
                if matches!(kept, Kept::Gone) {
                    names.remove(&name);
                } else {
                    names.insert(name);
                }
            }
        }
        Ok(names.into_iter().collect())
    }

    fn write(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        self.keep_file(path, data.to_vec(), mode);
        Ok(())
    }

    fn overwrite(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        let mode = self.metadata(path).map_or(0o644, |m| m.mode);
        self.keep_file(path, data.to_vec(), mode);
        Ok(())
    }

    fn create_dir_all(&self, path: &Path, _mode: u32) -> io::Result<()> {
        let path = normal(path);
        let mut missing = Vec::new();
        let mut at = Some(path.as_path());
        while let Some(dir) = at {
            if dir == Path::new("/") || self.metadata(dir).is_ok_and(|m| m.kind == FileKind::Dir) {
                break;
            }
            missing.push(dir.to_path_buf());
            at = dir.parent();
        }
        let mut shared = self.lock();
        for dir in missing.into_iter().rev() {
            shared.effects.push(Effect::Dir { path: dir.display().to_string() });
            shared.files.insert(dir, Kept::Dir);
        }
        Ok(())
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.symlink_metadata(path)?;
        let path = normal(path);
        let mut shared = self.lock();
        shared.effects.push(Effect::Remove { path: path.display().to_string() });
        shared.files.insert(path, Kept::Gone);
        Ok(())
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.remove_file(path)
    }

    fn symlink(&self, target: &Path, path: &Path) -> io::Result<()> {
        let path = normal(path);
        let mut shared = self.lock();
        shared.effects.push(Effect::Link { path: path.display().to_string(), target: target.display().to_string() });
        shared.files.insert(path, Kept::Link(target.to_path_buf()));
        Ok(())
    }

    fn set_mode(&self, path: &Path, mode: u32) -> io::Result<()> {
        if self.metadata(path).is_ok_and(|m| m.mode == mode) {
            return Ok(());
        }
        let path = normal(path);
        let mut shared = self.lock();
        match shared.files.get_mut(&path) {
            Some(Kept::File { mode: kept, .. }) => {
                *kept = mode;
                return Ok(());
            }
            // a directory the plan makes is made with its mode
            Some(Kept::Dir) => return Ok(()),
            _ => {}
        }
        shared.effects.push(Effect::Mode { path: path.display().to_string(), mode: format!("{mode:o}") });
        Ok(())
    }

    fn set_owner(&self, _path: &Path, _uid: u32, _gid: u32) -> io::Result<()> {
        Ok(())
    }

    fn real_path(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.real_path(path)
    }

    fn run(&self, cmd: &Cmd) -> io::Result<CmdOutput> {
        if only_reads(cmd) {
            return self.inner.run(cmd);
        }
        self.effect(Effect::Run { line: crate::redact::line(&cmd.line()) });
        Ok(CmdOutput::default())
    }

    fn run_interactive(&self, cmd: &Cmd) -> io::Result<i32> {
        self.effect(Effect::Run { line: crate::redact::line(&cmd.line()) });
        Ok(0)
    }

    fn connect_unix(&self, path: &Path) -> io::Result<Box<dyn Conn>> {
        if path == Path::new(crate::daemon::SOCKET) {
            // a plan never asks the daemon: the command runs here, on this host
            return Err(io::ErrorKind::NotFound.into());
        }
        Ok(Box::new(DryConn::new(Arc::clone(&self.inner), Arc::clone(&self.shared), Target::Unix(path.to_path_buf()))))
    }

    fn stdin_line(&self) -> io::Result<Option<String>> {
        Ok(None)
    }

    fn watch(&self, dirs: &[PathBuf]) -> io::Result<Box<dyn Watch>> {
        self.inner.watch(dirs)
    }

    fn listen_unix(&self, _path: &Path, _mode: u32) -> io::Result<Box<dyn Listener>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "a plan listens on nothing"))
    }

    fn notify(&self, _state: &str) -> io::Result<bool> {
        Ok(false)
    }

    fn statvfs(&self, path: &Path) -> io::Result<FsUsage> {
        self.inner.statvfs(path)
    }

    fn connect_tcp(&self, host: &str, port: u16, _timeout: Duration) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(DryConn::new(
            Arc::clone(&self.inner),
            Arc::clone(&self.shared),
            Target::Tcp(host.to_string(), port),
        )))
    }

    fn udp_ask(&self, address: &str, port: u16, payload: &[u8], wait: Duration) -> io::Result<Vec<(String, Vec<u8>)>> {
        self.inner.udp_ask(address, port, payload, wait)
    }

    fn dhcp_discover(
        &self,
        broadcast: std::net::Ipv4Addr,
        payload: &[u8],
        wait: Duration,
    ) -> io::Result<Vec<(String, Vec<u8>)>> {
        self.inner.dhcp_discover(broadcast, payload, wait)
    }

    fn resolve(&self, name: &str, timeout: Duration) -> io::Result<Vec<std::net::IpAddr>> {
        self.inner.resolve(name, timeout)
    }

    fn sleep(&self, duration: Duration) {
        self.lock().skipped += duration;
    }

    fn wait_out(&self, duration: Duration) {
        self.inner.sleep(duration);
    }

    fn monotonic(&self) -> Duration {
        self.inner.monotonic() + self.lock().skipped
    }

    fn random_bytes(&self, count: usize) -> io::Result<Vec<u8>> {
        // never used: the apply makes its own. The same each time, so that a plan made again is the same
        use sha2::Digest as _;
        let mut shared = self.lock();
        let mut out = Vec::with_capacity(count + 32);
        while out.len() < count {
            shared.random += 1;
            out.extend_from_slice(&sha2::Sha256::digest(format!("a plan's random bytes, {}", shared.random)));
        }
        out.truncate(count);
        Ok(out)
    }

    fn now(&self) -> SystemTime {
        self.clock.unwrap_or_else(|| self.inner.now()) + self.lock().skipped
    }

    fn env(&self, name: &str) -> Option<String> {
        self.inner.env(name)
    }

    fn journal(&self, _fields: &[(String, String)]) -> io::Result<()> {
        Ok(())
    }
}

#[derive(Debug, Clone)]
enum Target {
    Unix(PathBuf),
    Tcp(String, u16),
}

/// A connection that sends reads on, and keeps every other request.
#[derive(Debug)]
struct DryConn {
    inner: Arc<dyn Host>,
    shared: Arc<Mutex<Shared>>,
    target: Target,
    /// The caller asked for TLS: the real connection gets it when a read is sent on.
    tls: bool,
    timeout: Option<Duration>,
    /// The request so far, while it is not yet known whether it only reads.
    pending: Vec<u8>,
    real: Option<Box<dyn Conn>>,
    answer: Option<Cursor<Vec<u8>>>,
}

impl DryConn {
    fn new(inner: Arc<dyn Host>, shared: Arc<Mutex<Shared>>, target: Target) -> Self {
        Self { inner, shared, target, tls: false, timeout: None, pending: Vec::new(), real: None, answer: None }
    }

    /// Whether a whole request is in `pending`: its method, target and site, and where its body begins.
    fn request(&self) -> Option<(String, String, String, usize)> {
        let end = self.pending.windows(4).position(|w| w == b"\r\n\r\n")? + 4;
        let head = String::from_utf8_lossy(&self.pending[..end]).to_string();
        let mut lines = head.split("\r\n");
        let mut first = lines.next()?.split(' ');
        let (method, path) = (first.next()?.to_string(), first.next()?.to_string());
        let mut length = 0;
        let mut site = String::new();
        for line in lines {
            if let Some((name, value)) = line.split_once(':') {
                match name.trim().to_ascii_lowercase().as_str() {
                    "content-length" => length = value.trim().parse().unwrap_or(0),
                    "host" => site = value.trim().to_string(),
                    _ => {}
                }
            }
        }
        (self.pending.len() >= end + length).then_some((method, path, site, end))
    }

    fn open_real(&mut self, site: &str) -> io::Result<()> {
        let mut conn = match &self.target {
            Target::Unix(path) => self.inner.connect_unix(path)?,
            Target::Tcp(host, port) => {
                self.inner.connect_tcp(host, *port, self.timeout.unwrap_or(Duration::from_secs(30)))?
            }
        };
        conn.set_timeout(self.timeout)?;
        if self.tls {
            if let Some(outcome) = conn.fake_tls() {
                outcome?;
            } else {
                let name = site.rsplit_once(':').map_or(site, |(name, _)| name);
                let local =
                    matches!(&self.target, Target::Tcp(h, _) if h == "127.0.0.1" || h == "localhost" || h == "::1");
                let client = crate::net::Client::new(Arc::clone(&self.inner));
                let client = if local { client.unverified() } else { client };
                conn = client.secure(conn, name)?;
            }
        }
        self.real = Some(conn);
        Ok(())
    }

    fn decide(&mut self) -> io::Result<()> {
        let Some((method, path, site, body)) = self.request() else { return Ok(()) };
        let mut reads = matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS");
        let mut event = String::new();
        if let (Target::Tcp(..), Some(session)) = (&self.target, kuma_session(&path)) {
            let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
            if reads {
                // Kuma has nothing to say of an event it never got: its poll would last until the next ping
                if let Some(waiting) = shared.kuma.remove(&session) {
                    self.answer = Some(Cursor::new(answered("200 OK", &waiting.join("\u{1e}"))));
                    return Ok(());
                }
            } else {
                match kuma_event(&String::from_utf8_lossy(&self.pending[body..])) {
                    Some((id, name)) if !KUMA_READS.contains(&name.as_str()) => {
                        shared.kuma.entry(session).or_default().push(format!(
                            r#"43{id}[{{"ok":true,"msg":"planned","id":0,"monitorID":0,"tag":{{"id":0}}}}]"#
                        ));
                        event = format!(" {name}");
                    }
                    // the connection itself (joining, a pong, leaving) and what only asks
                    _ => reads = true,
                }
            }
        }
        if reads {
            self.open_real(&site)?;
            let pending = std::mem::take(&mut self.pending);
            if let Some(real) = self.real.as_mut() {
                real.write_all(&pending)?;
            }
            return Ok(());
        }
        // a trial of what a token may do: an empty body Cloudflare refuses, or a question of its numbers.
        // It would change nothing, and nothing of the plan depends on it
        let trial = site == "api.cloudflare.com" && method == "POST" && {
            let asked = String::from_utf8_lossy(&self.pending[body..]);
            asked.trim() == "{}" || path.ends_with("/graphql")
        };
        if trial {
            self.pending.clear();
            self.answer = Some(Cursor::new(accepted(&self.target, &method, &path)));
            return Ok(());
        }
        let to = match &self.target {
            Target::Unix(socket) => format!("{} {path}", socket.display()),
            Target::Tcp(host, port) => {
                let scheme = if self.tls { "https" } else { "http" };
                let shown = if site.is_empty() { format!("{host}:{port}") } else { site };
                format!("{scheme}://{shown}{}{event}", path.split('?').next().unwrap_or(&path))
            }
        };
        let mut shared = self.shared.lock().unwrap_or_else(PoisonError::into_inner);
        if shared.first_send.is_none() {
            shared.first_send = Some((shared.changes, shared.effects.len(), format!("{method} {to}")));
            shared.printed =
                shared.output.as_ref().map_or(0, |o| o.lock().unwrap_or_else(PoisonError::into_inner).len());
        }
        shared.effects.push(Effect::Send { method: method.clone(), to });
        drop(shared);
        self.pending.clear();
        self.answer = Some(Cursor::new(accepted(&self.target, &method, &path)));
        Ok(())
    }
}

/// Uptime Kuma's events that change nothing: signing in, and asking.
const KUMA_READS: [&str; 6] = ["login", "needSetup", "getMonitorList", "getMonitor", "getTags", "getStatusPage"];

/// The socket.io session a request is part of, empty before there is one; `None` for any other request.
fn kuma_session(path: &str) -> Option<String> {
    let query = path.split_once("/socket.io/?")?.1;
    Some(query.split('&').find_map(|p| p.strip_prefix("sid=")).unwrap_or_default().to_string())
}

/// The event a socket.io packet emits (`42<id>["name",…]`), with the id its answer has to carry; `None`
/// for the packets of the connection itself.
fn kuma_event(packet: &str) -> Option<(String, String)> {
    let rest = packet.strip_prefix("42")?;
    let at = rest.find('[')?;
    let name = serde_json::from_str::<Vec<serde_json::Value>>(&rest[at..]).ok()?.first()?.as_str()?.to_string();
    Some((rest[..at].to_string(), name))
}

/// How a request that is not sent is answered: as the other side answers one it accepted.
fn accepted(target: &Target, method: &str, path: &str) -> Vec<u8> {
    let (status, body) = match target {
        Target::Unix(_) if method == "POST" && path.contains("/create") => {
            ("201 Created", r#"{"Id":"planned","Warnings":[]}"#)
        }
        Target::Unix(_) => ("204 No Content", ""),
        Target::Tcp(..) if path.contains("/socket.io/") => ("200 OK", "ok"),
        Target::Tcp(..) => ("200 OK", r#"{"success":true,"result":{"id":"planned"},"errors":[],"messages":[]}"#),
    };
    answered(status, body)
}

fn answered(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

impl Read for DryConn {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if let Some(answer) = self.answer.as_mut() {
            return answer.read(buf);
        }
        match self.real.as_mut() {
            Some(real) => real.read(buf),
            None => Ok(0),
        }
    }
}

impl Write for DryConn {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        if let Some(real) = self.real.as_mut() {
            return real.write(buf);
        }
        if self.answer.is_some() {
            return Ok(buf.len());
        }
        self.pending.extend_from_slice(buf);
        self.decide()?;
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.real.as_mut().map_or(Ok(()), |r| r.flush())
    }
}

impl Conn for DryConn {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.timeout = timeout;
        self.real.as_mut().map_or(Ok(()), |r| r.set_timeout(timeout))
    }

    fn close_write(&mut self) -> io::Result<()> {
        self.real.as_mut().map_or(Ok(()), |r| r.close_write())
    }

    fn fake_tls(&mut self) -> Option<io::Result<()>> {
        self.tls = true;
        Some(Ok(()))
    }
}
