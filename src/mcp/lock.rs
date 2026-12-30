//! One change at a time: a command that changes the server takes moi's change lock, at the terminal
//! and from a session alike.
//!
//! Spec: ARCHITECTURE.md § The connector (One change at a time). A command whose row in the
//! tiers table writes or waits takes the lock for as long as it runs, and writes who holds it next to
//! it. Another waits up to a minute, then says who holds it; for the daemon's own jobs, which end by
//! themselves, a command waits up to five. A command inside the one that holds it does not wait: one it runs itself (`moi init` runs `moi devbox up`), and one started by a program it
//! started, however far down (`moi devbox update` starts the new release's `devbox up`, which starts
//! `moi firewall apply`). The holder gives what it starts a mark ([`MARK`]), and writes the same one next
//! to the lock. *The mark and not the holder's process:* the daemon holds the lock for one of its jobs
//! while its other threads start programs that have nothing to do with it.

use std::cell::{Cell, RefCell};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use super::tiers::{self, Tier};
use crate::error::Error;
use crate::host::{self, Host, lineage};

/// The lock.
pub const LOCK: &str = "/run/moi-change.lock";
/// Who holds it: the command and who ran it, and on a second line its mark.
pub const WHO: &str = "/run/moi-change.who";
/// How long a command waits for another to finish, and a job of the daemon's for anything.
pub const WAIT: Duration = Duration::from_secs(60);
/// How long a command waits for the daemon's own jobs: several may follow each other (the daemon has
/// just started and looks at everything once), and each ends by itself.
pub const WAIT_FOR_JOBS: Duration = Duration::from_secs(300);
/// What the name of a holder starts with when it is one of the daemon's own jobs.
const DAEMONS: &str = "the daemon's ";

/// The variable that says to what a holder starts which holder that is.
pub const MARK: &str = "MOI_CHANGE";

thread_local! {
    static HELD: Cell<usize> = const { Cell::new(0) };
    /// The mark of the lock this thread holds, or is inside of.
    static HOLDS: RefCell<Option<String>> = const { RefCell::new(None) };
    /// Whether another process holds the lock this thread is inside of.
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

/// The lock, held until it is dropped.
#[derive(Debug)]
pub struct Held {
    _guard: Option<Box<dyn std::any::Any + Send>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        HELD.with(|h| h.set(h.get().saturating_sub(1)));
        if HELD.with(Cell::get) == 0 {
            HOLDS.with(|m| m.borrow_mut().take());
            STARTED.with(|s| s.set(false));
        }
    }
}

/// What a program started now is started with besides: the mark, while this thread holds the lock.
pub fn handed_down() -> Option<(&'static str, String)> {
    HOLDS.with(|m| m.borrow().clone()).map(|mark| (MARK, mark))
}

/// Whether this command runs inside a change of another process, which started it.
pub fn started_by_the_holder() -> bool {
    STARTED.with(Cell::get)
}

/// A mark no other holder has: this process, the moment, and how many it had before.
fn new_mark(host: &dyn Host) -> String {
    static COUNT: AtomicU64 = AtomicU64::new(0);
    let count = COUNT.fetch_add(1, Ordering::Relaxed);
    format!("{}.{}.{count}", std::process::id(), host::unix_seconds(host.now()))
}

/// The mark of who holds the lock now, where this command, or one it was started from, was given it.
/// Not only its own environment: a `sudo` on the way drops that.
fn inside(host: &dyn Host) -> Option<String> {
    let who = host.read_to_string(Path::new(WHO)).ok()?;
    let mark = who.lines().nth(1).filter(|mark| !mark.is_empty())?;
    let given = host.env(MARK).as_deref() == Some(mark)
        || lineage::of_this(host).iter().any(|p| p.env(host, MARK).as_deref() == Some(mark));
    given.then(|| mark.to_string())
}

fn hold(mark: String, guard: Option<Box<dyn std::any::Any + Send>>) -> Held {
    HELD.with(|h| h.set(h.get() + 1));
    HOLDS.with(|m| *m.borrow_mut() = Some(mark));
    STARTED.with(|s| s.set(guard.is_none()));
    Held { _guard: guard }
}

/// Whether the command `label` (`moi route add`) changes the server.
fn changes(label: &str) -> bool {
    let path = label.strip_prefix("moi").unwrap_or(label).trim();
    let mut words: Vec<&str> = path.split(' ').filter(|w| !w.is_empty()).collect();
    while !words.is_empty() {
        if let Some(row) = tiers::row_of(&words.join(" ")) {
            return matches!(row.tier, Tier::Write | Tier::Waits(_));
        }
        words.pop();
    }
    false
}

/// Take the lock for the command `label`, run by `by`: `None` when it needs none (it only reads, or
/// runs inside a command that holds it).
///
/// # Errors
/// When another command holds it for longer than [`WAIT`], or the daemon's jobs for longer than
/// [`WAIT_FOR_JOBS`].
pub fn take(host: &dyn Host, label: &str, by: &str) -> Result<Option<Held>, Error> {
    if host.planning() || !changes(label) {
        return Ok(None);
    }
    take_turn(host, by)
}

/// [`take`] for a command that knows it changes the server.
///
/// # Errors
/// As [`take`].
pub fn take_turn(host: &dyn Host, by: &str) -> Result<Option<Held>, Error> {
    wait(host, by, WAIT_FOR_JOBS)
}

/// The daemon's part of it, for a job (`by`) that puts the server right by what moi has on record: a
/// command that is in the middle of taking a name away has neither the old record nor the new one there.
///
/// # Errors
/// When a change holds it for longer than [`WAIT`]: the job has its next turn.
pub fn take_for_job(host: &dyn Host, by: &str) -> Result<Option<Held>, Error> {
    wait(host, by, WAIT)
}

/// Who holds the lock now, as its first line says: empty when that cannot be read.
fn holder(host: &dyn Host) -> String {
    let who = host.read_to_string(Path::new(WHO)).unwrap_or_default();
    who.lines().next().unwrap_or_default().trim().to_string()
}

fn wait(host: &dyn Host, by: &str, for_jobs: Duration) -> Result<Option<Held>, Error> {
    if HELD.with(Cell::get) > 0 {
        HELD.with(|h| h.set(h.get() + 1));
        return Ok(Some(Held { _guard: None }));
    }
    let start = host.monotonic();
    // since when no job of the daemon's held it
    let mut others = None;
    let mut told = None;
    loop {
        match host.lock(Path::new(LOCK)) {
            Ok(Some(guard)) => {
                let mark = new_mark(host);
                let _ = host.write(Path::new(WHO), format!("{}\n{mark}\n", by.replace('\n', " ")).as_bytes(), 0o600);
                return Ok(Some(hold(mark, Some(guard))));
            }
            // where the lock cannot be made (a read-only machine) there is no other change to wait for
            Err(_) => return Ok(None),
            Ok(None) => {
                if let Some(mark) = inside(host) {
                    return Ok(Some(hold(mark, None)));
                }
            }
        }
        let (now, who) = (host.monotonic(), holder(host));
        let waited = now.saturating_sub(start);
        let given_up = if who.starts_with(DAEMONS) {
            others = None;
            waited >= for_jobs
        } else {
            now.saturating_sub(*others.get_or_insert(now)) >= WAIT
        };
        if given_up {
            let who = if who.is_empty() { "another command".to_string() } else { format!("`{who}`") };
            let long = match waited.as_secs() / 60 {
                0 | 1 => "a minute".to_string(),
                minutes => format!("{minutes} minutes"),
            };
            return Err(Error::Usage(format!(
                "another change is running ({who}): moi waited {long} for it; run this again when it is done"
            )));
        }
        // a short wait is nobody's to read about
        if told.is_none() && for_jobs > WAIT && waited >= Duration::from_secs(1) {
            told = Some(
                crate::ui::current()
                    .task("Waiting for another change to finish")
                    .explain("moi makes one change at a time, and this one starts by itself after it"),
            );
        }
        host.sleep(Duration::from_millis(250));
    }
}
