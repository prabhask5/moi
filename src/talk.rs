//! How moi talks to the owner: one shape for every question ([`Question`]), one for every step the
//! owner takes outside the server ([`Steps`]), and one record of every change moi makes ([`Change`],
//! kept by the [`Record`] of the `Host`).
//!
//! Spec: ARCHITECTURE.md § How moi talks. Whoever reads this text runs their own server and knows what
//! it is for, but not moi's words for its parts; often they are on a phone. So every question says what
//! is there now, what a yes changes and what a no keeps, in the names of the owner's own things, and how
//! to undo it; every change is shown as it happens, before → after and why, again at the end of the run,
//! and later in `moi log`.

use std::cell::RefCell;
use std::fmt::Write as _;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;

use crate::host::Host;

/// How long a question waits for its answer.
pub const WAIT: Duration = Duration::from_secs(600);

/// The width plain output is written for, as the screen's goldens are.
const PLAIN_WIDTH: usize = 76;
/// Below this many columns a label stands on a line of its own, above its text.
const NARROW: usize = 60;

/// The columns to write for: the terminal's on a live terminal (at most [`PLAIN_WIDTH`]), otherwise
/// [`PLAIN_WIDTH`], so that output for pipes and tests never depends on where it runs.
pub fn width() -> usize {
    let style = crate::ui::current().style();
    if style.live { style.width.clamp(20, PLAIN_WIDTH) } else { PLAIN_WIDTH }
}

/// Words of `text` in lines of at most `width` columns (a word longer than that stands alone). Line
/// breaks in `text` are kept.
pub fn wrap(text: &str, width: usize) -> Vec<String> {
    let mut lines = Vec::new();
    for paragraph in text.split('\n') {
        let mut line = String::new();
        for word in paragraph.split(' ').filter(|w| !w.is_empty()) {
            if !line.is_empty() && line.chars().count() + 1 + word.chars().count() > width {
                lines.push(std::mem::take(&mut line));
            }
            if !line.is_empty() {
                line.push(' ');
            }
            line.push_str(word);
        }
        lines.push(line);
    }
    lines
}

/// `label` and `text` as a block: on a wide terminal the label in a column of its own, the text
/// wrapped beside it; on a narrow one the label on its line and the text under it.
fn labelled(out: &mut String, indent: usize, label: &str, column: usize, text: &str, width: usize) {
    let pad = " ".repeat(indent);
    if width < NARROW {
        let _ = writeln!(out, "{pad}{label}");
        for line in wrap(text, width.saturating_sub(indent + 2).max(12)) {
            let _ = writeln!(out, "{pad}  {line}");
        }
        return;
    }
    let lead = format!("{label:<column$}");
    let room = width.saturating_sub(indent + column).max(20);
    for (n, line) in wrap(text, room).into_iter().enumerate() {
        let first = if n == 0 { lead.as_str() } else { "" };
        let _ = writeln!(out, "{pad}{first:<column$}{line}");
    }
}

// ------------------------------------------------------------------------------------------ Question

/// What kind of answer a [`Question`] takes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// Yes or no.
    YesNo,
    /// A line of text; Enter alone keeps what [`Question::no`] says.
    Text,
    /// A line of text that is not shown as it is typed (a password, a token).
    Secret,
}

/// One question to the owner, rendered the same way everywhere:
///
/// ```text
/// The catch-all record *.example.com
///   Now:      every name in example.com without a record of its own …
///   If yes:   the same names go to Traefik through this server's tunnel …
///   If no:    nothing changes …
///   Undo:     `moi init domain` puts the old record back …
/// Change it? [y/N]
/// ```
///
/// `Now` and `If yes` name the owner's own things (names, containers, files, records, units), not
/// categories. `If no` is always there. `Undo` names the command, or the copy and how to put it back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Question {
    pub subject: String,
    pub now: Option<String>,
    pub yes: Option<String>,
    pub no: String,
    pub undo: Option<String>,
    pub prompt: String,
    pub kind: Kind,
}

impl Question {
    /// A question with a yes or no answer: `subject` is what it is about (its first line), `prompt` the
    /// question itself (its last line), `no` what the answer that keeps things as they are does.
    pub fn yes_no(subject: impl Into<String>, prompt: impl Into<String>, no: impl Into<String>) -> Self {
        Self {
            subject: subject.into(),
            now: None,
            yes: None,
            no: no.into(),
            undo: None,
            prompt: prompt.into(),
            kind: Kind::YesNo,
        }
    }

    /// A question answered with a line of text: `yes` says what the answer does, `no` what Enter alone
    /// does.
    pub fn text(subject: impl Into<String>, prompt: impl Into<String>, no: impl Into<String>) -> Self {
        Self { kind: Kind::Text, ..Self::yes_no(subject, prompt, no) }
    }

    /// Like [`Question::text`], and what is typed is not shown.
    pub fn secret(subject: impl Into<String>, prompt: impl Into<String>, no: impl Into<String>) -> Self {
        Self { kind: Kind::Secret, ..Self::yes_no(subject, prompt, no) }
    }

    /// What is there now.
    #[must_use]
    pub fn now(mut self, text: impl Into<String>) -> Self {
        self.now = Some(text.into());
        self
    }

    /// What the yes (or the typed answer) changes.
    #[must_use]
    pub fn yes(mut self, text: impl Into<String>) -> Self {
        self.yes = Some(text.into());
        self
    }

    /// How to undo it: the command, or the copy and how to put it back.
    #[must_use]
    pub fn undo(mut self, text: impl Into<String>) -> Self {
        self.undo = Some(text.into());
        self
    }

    fn labels(&self) -> (&'static str, &'static str) {
        match self.kind {
            Kind::YesNo => ("If yes:", "If no:"),
            Kind::Text | Kind::Secret => ("Typed:", "If empty:"),
        }
    }

    /// Everything above the prompt line.
    pub fn body(&self, width: usize) -> String {
        let (yes, no) = self.labels();
        let column = 10;
        let mut out = String::new();
        for line in wrap(&self.subject, width) {
            let _ = writeln!(out, "{line}");
        }
        if let Some(now) = &self.now {
            labelled(&mut out, 2, "Now:", column, now, width);
        }
        if let Some(text) = &self.yes {
            labelled(&mut out, 2, yes, column, text, width);
        }
        labelled(&mut out, 2, no, column, &self.no, width);
        if let Some(undo) = &self.undo {
            labelled(&mut out, 2, "Undo:", column, undo, width);
        }
        out
    }

    /// The question as it is asked: its body, then the prompt with `hint` (`[y/N]`) after it.
    pub fn render(&self, hint: &str, width: usize) -> String {
        let hint = if hint.is_empty() { String::new() } else { format!(" {hint}") };
        format!("{}{}{hint} ", self.body(width), self.prompt)
    }
}

/// `[Y/n]` or `[y/N]`.
pub fn hint(default: bool) -> &'static str {
    if default { "[Y/n]" } else { "[y/N]" }
}

/// Put a yes-or-no [`Question`] to whoever is at the terminal: `None` when nobody is there (no
/// terminal, no answer in time, or three answers that were neither yes nor no).
pub fn ask_yes_no(host: &dyn Host, question: &Question, default: bool) -> Option<bool> {
    if !host.at_terminal() {
        return None;
    }
    let text = question.render(hint(default), width());
    for _ in 0..3 {
        let answer = host.ask(&text, WAIT).ok().flatten()?;
        match answer.trim().to_lowercase().as_str() {
            "" => return Some(default),
            "y" | "yes" => return Some(true),
            "n" | "no" => return Some(false),
            _ => {}
        }
    }
    None
}

/// Put a [`Question`] answered with text: the line, trimmed (empty for Enter alone); `None` when
/// nobody is there. A [`Kind::Secret`] question is not echoed.
pub fn ask_line(host: &dyn Host, question: &Question) -> Option<String> {
    let text = question.render("", width());
    let answer = match question.kind {
        Kind::Secret => host.ask_secret(&text, WAIT),
        Kind::YesNo | Kind::Text => {
            if !host.at_terminal() {
                return None;
            }
            host.ask(&text, WAIT)
        }
    };
    answer.ok().flatten().map(|a| a.trim().to_string())
}

// ---------------------------------------------------------------------------------------------- Steps

/// One step of [`Steps`], with a warning where a wrong click costs something.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub text: String,
    pub careful: Option<String>,
}

/// What the owner does outside the server (at Cloudflare, on the router, on a phone, in another app),
/// rendered the same way everywhere: numbered steps from the exact address, the exact clicks and
/// values, how moi checks it afterwards and what to do when that check fails; the simplest way first,
/// then another.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Steps {
    /// What is done, and where: "At Cloudflare: give the token moi has one more permission".
    pub title: String,
    /// Why it is needed, in the owner's words.
    pub why: Option<String>,
    pub steps: Vec<Step>,
    /// How moi checks it afterwards.
    pub check: String,
    /// What to do when that check fails.
    pub fails: String,
    /// Another way, when the first is not possible.
    pub instead: Option<Box<Steps>>,
}

impl Steps {
    pub fn new(title: impl Into<String>, check: impl Into<String>, fails: impl Into<String>) -> Self {
        Self {
            title: title.into(),
            why: None,
            steps: Vec::new(),
            check: check.into(),
            fails: fails.into(),
            instead: None,
        }
    }

    #[must_use]
    pub fn why(mut self, text: impl Into<String>) -> Self {
        self.why = Some(text.into());
        self
    }

    /// The next step.
    #[must_use]
    pub fn step(mut self, text: impl Into<String>) -> Self {
        self.steps.push(Step { text: text.into(), careful: None });
        self
    }

    /// The next step, with a warning about what a wrong click costs.
    #[must_use]
    pub fn careful(mut self, text: impl Into<String>, careful: impl Into<String>) -> Self {
        self.steps.push(Step { text: text.into(), careful: Some(careful.into()) });
        self
    }

    /// Another way to the same end.
    #[must_use]
    pub fn instead(mut self, other: Steps) -> Self {
        self.instead = Some(Box::new(other));
        self
    }

    pub fn render(&self, width: usize) -> String {
        let mut out = String::new();
        self.write(&mut out, width);
        out
    }

    fn write(&self, out: &mut String, width: usize) {
        for line in wrap(&self.title, width) {
            let _ = writeln!(out, "{line}");
        }
        if let Some(why) = &self.why {
            labelled(out, 2, "Why:", 6, why, width);
        }
        for (n, step) in self.steps.iter().enumerate() {
            let number = format!("{}.", n + 1);
            let column = number.len() + 1;
            labelled(out, 2, &number, column, &step.text, width);
            if let Some(careful) = &step.careful {
                labelled(out, 2 + column, "Careful:", 10, careful, width);
            }
        }
        labelled(out, 2, "Then:", 12, &self.check, width);
        labelled(out, 2, "If not:", 12, &self.fails, width);
        if let Some(other) = &self.instead {
            let _ = writeln!(out, "Or, instead:");
            other.write(out, width);
        }
    }
}

// --------------------------------------------------------------------------------------------- Change

/// Where a change happened: the summary at the end of a run groups by it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Place {
    Server,
    Cloudflare,
    Kuma,
    Proxy,
    AdGuard,
    Homepage,
    Beszel,
    Router,
}

impl Place {
    pub fn title(self) -> &'static str {
        match self {
            Place::Server => "This server",
            Place::Cloudflare => "Cloudflare",
            Place::Kuma => "Uptime Kuma",
            Place::Proxy => "The reverse proxy",
            Place::AdGuard => "AdGuard Home",
            Place::Homepage => "Homepage",
            Place::Beszel => "Beszel",
            Place::Router => "The router",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Place::Server => "server",
            Place::Cloudflare => "cloudflare",
            Place::Kuma => "kuma",
            Place::Proxy => "proxy",
            Place::AdGuard => "adguard",
            Place::Homepage => "homepage",
            Place::Beszel => "beszel",
            Place::Router => "router",
        }
    }

    pub fn from_key(key: &str) -> Self {
        [Place::Cloudflare, Place::Kuma, Place::Proxy, Place::AdGuard, Place::Homepage, Place::Beszel, Place::Router]
            .into_iter()
            .find(|p| p.key() == key)
            .unwrap_or(Place::Server)
    }
}

/// One change moi made (or, in a dry run, would make): what, before → after, why, where the copy of
/// the old state is kept and how to undo it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub place: Place,
    /// The thing changed, by its own name: "DNS record *.example.com", "monitor cestmoi: dozzle".
    pub what: String,
    /// How it was; `None` when it did not exist.
    pub before: Option<String>,
    /// How it is now; `None` when it is gone.
    pub after: Option<String>,
    /// Why: the answer, the flag or what moi saw that made it.
    pub why: String,
    /// Where the copy of what was there is kept.
    pub copy: Option<String>,
    /// The command (or the steps) that undoes it.
    pub undo: Option<String>,
    /// The command or the daemon's job that made it; filled in by the [`Record`].
    pub by: String,
}

impl Change {
    /// A change to `what` at `place`, because `why`.
    pub fn new(place: Place, what: impl Into<String>, why: impl Into<String>) -> Self {
        Self {
            place,
            what: what.into(),
            before: None,
            after: None,
            why: why.into(),
            copy: None,
            undo: None,
            by: String::new(),
        }
    }

    #[must_use]
    pub fn before(mut self, text: impl Into<String>) -> Self {
        self.before = Some(text.into());
        self
    }

    #[must_use]
    pub fn after(mut self, text: impl Into<String>) -> Self {
        self.after = Some(text.into());
        self
    }

    #[must_use]
    pub fn copy(mut self, text: impl Into<String>) -> Self {
        self.copy = Some(text.into());
        self
    }

    #[must_use]
    pub fn undo(mut self, text: impl Into<String>) -> Self {
        self.undo = Some(text.into());
        self
    }

    /// `before → after`, with "none" and "gone" for the ends that are not there.
    pub fn transition(&self) -> String {
        let before = self.before.as_deref().unwrap_or("none");
        let after = self.after.as_deref().unwrap_or("gone");
        format!("{before} → {after}")
    }

    /// The change on one line: `what: before → after; because why; the old one is in copy; undo: …`.
    pub fn line(&self) -> String {
        let mut line = format!("{}: {}; because {}", self.what, self.transition(), self.why);
        if let Some(copy) = &self.copy {
            let _ = write!(line, "; the old one is in {copy}");
        }
        if let Some(undo) = &self.undo {
            let _ = write!(line, "; undo: {undo}");
        }
        line
    }

    /// The same line for a dry run: what would change.
    pub fn would(&self) -> String {
        let mut line = format!("would change {}: {}; because {}", self.what, self.transition(), self.why);
        if let Some(undo) = &self.undo {
            let _ = write!(line, "; undo: {undo}");
        }
        line
    }
}

/// The summary of `changes`, grouped by where they happened: empty when there are none.
pub fn summary(changes: &[Change], width: usize) -> String {
    if changes.is_empty() {
        return String::new();
    }
    let mut out = String::new();
    let count = changes.len();
    let _ = writeln!(out, "What changed in this run ({count} {}):", if count == 1 { "change" } else { "changes" });
    let mut places: Vec<Place> = changes.iter().map(|c| c.place).collect();
    places.sort();
    places.dedup();
    for place in places {
        let _ = writeln!(out, "  {}", place.title());
        for change in changes.iter().filter(|c| c.place == place) {
            for (n, line) in wrap(&change.line(), width.saturating_sub(6).max(20)).into_iter().enumerate() {
                let _ = writeln!(out, "    {}{line}", if n == 0 { "- " } else { "  " });
            }
        }
    }
    let _ = writeln!(out, "Every change is kept: `moi log` shows them again, with what made each.");
    out
}

thread_local! {
    /// The command or job running on this thread, for [`Change::by`].
    static BY: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

/// While the guard lives, changes recorded on this thread were made by `by` (`moi init`, `the
/// daemon's job monitors`).
pub fn by(by: impl Into<String>) -> ByGuard {
    BY.with(|b| b.borrow_mut().push(by.into()));
    ByGuard(())
}

/// Ends what [`by`] began.
#[derive(Debug)]
pub struct ByGuard(());

impl Drop for ByGuard {
    fn drop(&mut self) {
        BY.with(|b| b.borrow_mut().pop());
    }
}

/// Who made a change on a thread that runs no command or job of its own.
const UNNAMED: &str = "moi";

fn current_by() -> String {
    BY.with(|b| b.borrow().first().cloned()).unwrap_or_else(|| UNNAMED.to_string())
}

/// The changes of the running command or job, kept by its `Host` until they are shown and stored.
#[derive(Debug, Default)]
pub struct Record {
    changes: Mutex<Vec<Change>>,
}

/// The record of a `Host` that keeps none of its own.
pub static NOWHERE: LazyLock<Record> = LazyLock::new(Record::default);

impl Record {
    /// Keep `change`, and show it on the terminal as it happens.
    pub fn add(&self, mut change: Change) {
        if change.by.is_empty() {
            change.by = current_by();
        }
        crate::ui::current().note(crate::ui::Tone::Info, &change.line());
        self.changes.lock().unwrap_or_else(std::sync::PoisonError::into_inner).push(change);
    }

    /// Everything kept so far, which is then no longer kept.
    pub fn take(&self) -> Vec<Change> {
        std::mem::take(&mut *self.changes.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
    }

    /// The changes of the command or job `by`, and those of threads that run none, which are then no
    /// longer kept (a daemon's jobs run at once on their own threads).
    pub fn take_by(&self, by: &str) -> Vec<Change> {
        let mut all = self.changes.lock().unwrap_or_else(std::sync::PoisonError::into_inner);
        // what a thread without a command or job of its own changed is the running one's
        let (mut mine, rest): (Vec<Change>, Vec<Change>) =
            std::mem::take(&mut *all).into_iter().partition(|c| c.by == by || c.by == UNNAMED);
        *all = rest;
        for change in &mut mine {
            by.clone_into(&mut change.by);
        }
        mine
    }
}

/// Record a change of `host`'s: shown at once, summed up at the end of the run, stored for `moi log`.
pub fn changed(host: &dyn Host, change: Change) {
    host.changes().add(change);
}

/// A change as `moi log` shows it: when, and the change.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    /// RFC 3339, UTC.
    pub time: String,
    #[serde(flatten)]
    pub change: Change,
}

/// Store `changes`, made at `time`, in `moi.db`.
///
/// # Errors
/// When the database cannot be written.
pub fn store(
    db: &crate::state::db::Db,
    time: std::time::SystemTime,
    changes: &[Change],
) -> Result<(), crate::error::Error> {
    let seconds = crate::host::unix_seconds(time);
    for c in changes {
        db.conn()
            .execute(
                "INSERT INTO changes (time, by, place, what, before, after, why, copy, undo)
                 VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9)",
                rusqlite::params![seconds, c.by, c.place.key(), c.what, c.before, c.after, c.why, c.copy, c.undo],
            )
            .map_err(|e| crate::error::Error::Db(e.to_string()))?;
    }
    Ok(())
}

/// The latest `count` changes stored, newest first.
///
/// # Errors
/// When the database cannot be read.
pub fn stored(db: &crate::state::db::Db, count: usize) -> Result<Vec<Kept>, crate::error::Error> {
    let err = |e: rusqlite::Error| crate::error::Error::Db(e.to_string());
    let mut statement = db
        .conn()
        .prepare(
            "SELECT time, by, place, what, before, after, why, copy, undo FROM changes
             ORDER BY time DESC, id DESC LIMIT ?1",
        )
        .map_err(err)?;
    let rows = statement
        .query_map([i64::try_from(count).unwrap_or(i64::MAX)], |r| {
            let seconds: i64 = r.get(0)?;
            let place: String = r.get(2)?;
            Ok(Kept {
                time: crate::host::format_rfc3339(
                    std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(seconds).unwrap_or(0)),
                ),
                change: Change {
                    by: r.get(1)?,
                    place: Place::from_key(&place),
                    what: r.get(3)?,
                    before: r.get(4)?,
                    after: r.get(5)?,
                    why: r.get(6)?,
                    copy: r.get(7)?,
                    undo: r.get(8)?,
                },
            })
        })
        .map_err(err)?;
    rows.collect::<Result<Vec<_>, _>>().map_err(err)
}
