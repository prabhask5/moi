//! One change at a time: a command that changes the server takes moi's change lock, at the terminal
//! and from a session alike.
//!
//! Spec: ARCHITECTURE.md § The connector (One change at a time). A command whose row in the
//! tiers table writes or waits takes the lock for as long as it runs, and writes who holds it next to
//! it. Another waits up to a minute, then says who holds it. A command that runs another (`moi init`
//! runs `moi devbox up`) already holds it.

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use super::tiers::{self, Tier};
use crate::error::Error;
use crate::host::Host;

/// The lock.
pub const LOCK: &str = "/run/moi-change.lock";
/// Who holds it: the command and who ran it.
pub const WHO: &str = "/run/moi-change.who";
/// How long a command waits for another to finish.
pub const WAIT: Duration = Duration::from_secs(60);

thread_local! {
    static HELD: Cell<usize> = const { Cell::new(0) };
}

/// The lock, held until it is dropped.
#[derive(Debug)]
pub struct Held {
    _guard: Option<Box<dyn std::any::Any + Send>>,
}

impl Drop for Held {
    fn drop(&mut self) {
        HELD.with(|h| h.set(h.get().saturating_sub(1)));
    }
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
                let _ = host.write(Path::new(WHO), by.as_bytes(), 0o600);
                HELD.with(|h| h.set(h.get() + 1));
                return Ok(Some(Held { _guard: Some(guard) }));
            }
            // where the lock cannot be made (a read-only machine) there is no other change to wait for
            Err(_) => return Ok(None),
            Ok(None) => {}
        }
        if host.monotonic().saturating_sub(start) >= WAIT {
            let who = host.read_to_string(Path::new(WHO)).unwrap_or_default();
            let who = if who.trim().is_empty() { "another command".to_string() } else { format!("`{}`", who.trim()) };
            return Err(Error::Usage(format!(
                "another change is running ({who}): moi waited a minute for it; run this again when it is done"
            )));
        }
        host.sleep(Duration::from_millis(250));
    }
}
