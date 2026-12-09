//! Gathering for the screen asks things that can hang (a disk, Incus). Whatever hangs, the threads that
//! wait for it stay few (ARCHITECTURE.md § The screen).

use std::collections::BTreeSet;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::Duration;

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Work on a thread of its own, at most one at a time and one waiting. What waits is replaced by what
/// comes after it: it would look at the same things, later.
#[derive(Debug)]
pub struct Turns<T>(Arc<Mutex<State<T>>>);

#[derive(Debug)]
struct State<T> {
    running: bool,
    waiting: Option<T>,
}

impl<T> Default for Turns<T> {
    fn default() -> Self {
        Self(Arc::new(Mutex::new(State { running: false, waiting: None })))
    }
}

impl<T: Send + 'static> Turns<T> {
    /// Do `work` with `item` now, or after the one that runs. Never waits.
    pub fn take(&self, name: &str, item: T, work: impl Fn(T) + Send + 'static) {
        let mut state = lock(&self.0);
        state.waiting = Some(item);
        if state.running {
            return;
        }
        let turns = Arc::clone(&self.0);
        let spawned = thread::Builder::new().name(name.into()).spawn(move || {
            loop {
                let next = {
                    let mut state = lock(&turns);
                    let next = state.waiting.take();
                    state.running = next.is_some();
                    next
                };
                let Some(item) = next else { return };
                // one that crashes must not be the last one
                let _ = catch_unwind(AssertUnwindSafe(|| work(item)));
            }
        });
        state.running = spawned.is_ok();
    }
}

/// Questions that have not been answered, by whom they are for: the same one is not asked again meanwhile.
static OPEN: Mutex<BTreeSet<(usize, String)>> = Mutex::new(BTreeSet::new());

/// The answer to a question that may hang; `None` after `timeout`, and at once while the same question of
/// before is still open.
pub fn ask<H: ?Sized + Send + Sync + 'static, T: Send + 'static>(
    of: &Arc<H>,
    about: &str,
    timeout: Duration,
    question: impl FnOnce(&H) -> T + Send + 'static,
) -> Option<T> {
    let key = (Arc::as_ptr(of).cast::<()>() as usize, about.to_string());
    if !lock(&OPEN).insert(key.clone()) {
        return None;
    }
    // closed however it ends, also when the thread could not be started
    struct Asked((usize, String));
    impl Drop for Asked {
        fn drop(&mut self) {
            lock(&OPEN).remove(&self.0);
        }
    }
    let (of, asked) = (Arc::clone(of), Asked(key));
    crate::checks::with_timeout(timeout, move || {
        let _asked = asked;
        question(&of)
    })
}
