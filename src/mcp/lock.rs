//! One change at a time: a command that changes the server takes moi's change lock, at the terminal
//! and from a session alike.
//!
//! Spec: ARCHITECTURE.md § The connector (One change at a time). A command whose row in the
//! tiers table writes or waits takes the lock for as long as it runs, and writes who holds it next to
//! it. Another waits up to a minute, then says who holds it. A command inside the one that holds it does
//! not wait: one it runs itself (`moi init` runs `moi devbox up`), and one started by a program it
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
/// How long a command waits for another to finish.
pub const WAIT: Duration = Duration::from_secs(60);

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
/// When another change holds it for longer than [`WAIT`].
pub fn take(host: &dyn Host, label: &str, by: &str) -> Result<Option<Held>, Error> {
    if host.planning() || !changes(label) {
        return Ok(None);
    }
    wait(host, by)
}

/// The daemon's part of it, for a job (`by`) that puts the server right by what moi has on record: a
/// command that is in the middle of taking a name away has neither the old record nor the new one there.
///
/// # Errors
/// When a change holds it for longer than [`WAIT`]: the job has its next turn.
pub fn take_for_job(host: &dyn Host, by: &str) -> Result<Option<Held>, Error> {
    wait(host, by)
}

fn wait(host: &dyn Host, by: &str) -> Result<Option<Held>, Error> {
    if HELD.with(Cell::get) > 0 {
        HELD.with(|h| h.set(h.get() + 1));
        return Ok(Some(Held { _guard: None }));
    }
    let start = host.monotonic();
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
        if host.monotonic().saturating_sub(start) >= WAIT {
            let who = host.read_to_string(Path::new(WHO)).unwrap_or_default();
            let who = who.lines().next().unwrap_or_default().trim();
            let who = if who.is_empty() { "another command".to_string() } else { format!("`{who}`") };
            return Err(Error::Usage(format!(
                "another change is running ({who}): moi waited a minute for it; run this again when it is done"
            )));
        }
        host.sleep(Duration::from_millis(250));
    }
}
