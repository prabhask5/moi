//! One change at a time: a command that changes the server takes moi's change lock, at the terminal
//! and from a session alike.
//!
//! Spec: ARCHITECTURE.md § The connector (One change at a time). A command whose row in the
//! tiers table writes or waits takes the lock for as long as it runs, and writes who holds it next to
//! it. Another waits up to a minute, then says who holds it. A command that runs another already
//! holds it: in the same process (`moi init` runs `moi devbox up`), and through a program it started
//! (`moi devbox update` runs `devbox up`, which runs `moi firewall apply`).

use std::cell::Cell;
use std::path::Path;
use std::time::Duration;

use super::tiers::{self, Tier};
use crate::error::Error;
use crate::host::Host;

/// The lock.
pub const LOCK: &str = "/run/moi-change.lock";
/// Who holds it: the command and who ran it, and on a second line its process, if what it starts may
/// run commands of moi's inside its change.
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
    wait(host, by, Some(std::process::id()))
}

/// Whether the command that holds the lock is one this process was started by, however many programs
/// lie between: it waits for this one to end, so this one cannot wait for it.
fn inside(host: &dyn Host) -> bool {
    let holder = host.read_to_string(Path::new(WHO)).unwrap_or_default();
    let Some(holder) = holder.lines().nth(1).and_then(|pid| pid.trim().parse::<u32>().ok()) else { return false };
    let mut of = "self".to_string();
    // a chain of processes is a few long; the bound is for a /proc that makes no sense
    for _ in 0..64 {
        let stat = host.read_to_string(Path::new(&format!("/proc/{of}/stat"))).unwrap_or_default();
        // `pid (name) state parent …`, and a name may hold spaces and brackets
        let parent = stat.rsplit_once(')').and_then(|(_, rest)| rest.split_whitespace().nth(1)?.parse::<u32>().ok());
        match parent {
            Some(pid) if pid == holder => return true,
            Some(pid) if pid > 1 => of = pid.to_string(),
            _ => return false,
        }
    }
    false
}

/// The daemon's part of it, for a job (`by`) that puts the server right by what moi has on record: a
/// command that is in the middle of taking a name away has neither the old record nor the new one there.
///
/// # Errors
/// When a change holds it for longer than [`WAIT`]: the job has its next turn.
pub fn take_for_job(host: &dyn Host, by: &str) -> Result<Option<Held>, Error> {
    wait(host, by, None)
}

fn wait(host: &dyn Host, by: &str, pid: Option<u32>) -> Result<Option<Held>, Error> {
    if HELD.with(Cell::get) > 0 {
        HELD.with(|h| h.set(h.get() + 1));
        return Ok(Some(Held { _guard: None }));
    }
    let start = host.monotonic();
    loop {
        match host.lock(Path::new(LOCK)) {
            Ok(Some(guard)) => {
                let _ = host.write(
                    Path::new(WHO),
                    format!("{by}\n{}\n", pid.map_or_else(String::new, |p| p.to_string())).as_bytes(),
                    0o600,
                );
                HELD.with(|h| h.set(h.get() + 1));
                return Ok(Some(Held { _guard: Some(guard) }));
            }
            // where the lock cannot be made (a read-only machine) there is no other change to wait for
            Err(_) => return Ok(None),
            Ok(None) if pid.is_some() && inside(host) => return Ok(None),
            Ok(None) => {}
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
