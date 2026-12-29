//! What a tool looks at for longer than a chat waits: it goes on by itself, and `moi_wait` gives what it
//! found. A chat's own limit ends a call after about a minute, and what a plan of a backup reads can
//! take more.
//!
//! Spec: ARCHITECTURE.md § The connector (What takes long).

use std::collections::BTreeMap;
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::{Duration, Instant};

use super::plan::Plan;

/// How long a call waits before it is answered with an id.
pub const PATIENCE: Duration = Duration::from_secs(25);
/// How long what was found is kept for a chat that comes back for it.
const KEPT: Duration = Duration::from_secs(30 * 60);
/// How many may go on at once, for the whole server.
const AT_ONCE: usize = 4;

/// What was found.
#[derive(Debug)]
pub enum Found {
    /// What a command that only reads printed, and its error with its exit code.
    Read { line: String, text: String, error: Option<(String, i32)> },
    /// A plan, or why there is none.
    Planned { line: String, made: Box<Result<Plan, String>> },
}

#[derive(Default)]
struct Slot {
    found: Mutex<Option<Found>>,
    ready: Condvar,
}

impl Slot {
    /// What was found, if it is there within `limit` of real time.
    fn wait(&self, limit: Duration) -> Option<Found> {
        let guard = self.found.lock().unwrap_or_else(PoisonError::into_inner);
        let (mut guard, _) =
            self.ready.wait_timeout_while(guard, limit, |f| f.is_none()).unwrap_or_else(PoisonError::into_inner);
        guard.take()
    }
}

struct Going {
    grant: String,
    since: Instant,
    slot: Arc<Slot>,
}

static GOING: Mutex<BTreeMap<String, Going>> = Mutex::new(BTreeMap::new());

fn going() -> std::sync::MutexGuard<'static, BTreeMap<String, Going>> {
    let mut all = GOING.lock().unwrap_or_else(PoisonError::into_inner);
    all.retain(|_, g| g.since.elapsed() < KEPT);
    all
}

/// Look, for at most `patience`: what was found, or `None` where it goes on under `id`.
///
/// # Errors
/// Too much goes on already.
pub fn look(
    id: &str,
    grant: &str,
    patience: Duration,
    what: impl FnOnce() -> Found + Send + 'static,
) -> Result<Option<Found>, String> {
    let slot = Arc::new(Slot::default());
    {
        let mut all = going();
        if all.values().filter(|g| Arc::strong_count(&g.slot) > 1).count() >= AT_ONCE {
            return Err("moi is still looking at other things for its chats: ask again in a minute.".into());
        }
        all.insert(id.to_string(), Going { grant: grant.to_string(), since: Instant::now(), slot: Arc::clone(&slot) });
    }
    // the thread holds the slot for as long as it looks: that is how it is counted
    let theirs = Arc::clone(&slot);
    std::thread::spawn(move || {
        let found = std::panic::catch_unwind(std::panic::AssertUnwindSafe(what)).unwrap_or_else(|_| Found::Read {
            line: String::new(),
            text: String::new(),
            error: Some(("moi stopped in the middle of it: `moi log` and the journal say more".into(), 2)),
        });
        *theirs.found.lock().unwrap_or_else(PoisonError::into_inner) = Some(found);
        theirs.ready.notify_all();
    });
    let found = slot.wait(patience);
    if found.is_some() {
        going().remove(id);
    }
    Ok(found)
}

/// What a call left behind under an id.
#[derive(Debug)]
pub enum Left {
    /// Nothing of this grant's has the id.
    Nothing,
    Going,
    Found(Found),
}

/// Whether what goes on under `id` is there now.
pub fn take(id: &str, grant: &str) -> Left {
    let slot = match going().get(id).filter(|g| g.grant == grant) {
        Some(g) => Arc::clone(&g.slot),
        None => return Left::Nothing,
    };
    match slot.wait(Duration::ZERO) {
        Some(found) => {
            going().remove(id);
            Left::Found(found)
        }
        None => Left::Going,
    }
}
