//! Applies and exec commands, each on a thread of its own, written down in `mcp_jobs` as they go:
//! what a page shows live and what `moi_wait` answers from.
//!
//! Spec: ARCHITECTURE.md § The connector (Jobs). A job is written when it starts, after each change it
//! makes, and when it ends; a daemon that stops leaves its running jobs to be reported as stopped,
//! with what they had done, when it starts again. Ending a grant or a root window stops its running
//! exec command.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use serde_json::{Value, json};

use super::plan::{self, Applied, Plan};
use super::store::{self, Job, Store};
use crate::host::{Cmd, Host};

/// What is done with a job once it ended.
pub type Ended = Box<dyn FnOnce(&Job) + Send>;

/// What runs jobs: the daemon's threads.
pub struct Jobs {
    host: Arc<dyn Host>,
    /// The moi.db to write jobs to.
    db: std::path::PathBuf,
    /// Exec commands that run now, by job id: what stops them.
    running: Mutex<BTreeMap<String, Arc<std::sync::atomic::AtomicBool>>>,
}

impl std::fmt::Debug for Jobs {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Jobs").field("db", &self.db).finish_non_exhaustive()
    }
}

/// The most an exec command may run.
pub const EXEC_LIMIT: Duration = Duration::from_secs(30 * 60);
/// What the scope of a root command begins with: `moi-exec-<job>.scope`.
pub const SCOPE: &str = "moi-exec-";
/// The most memory a root command may take, in MB.
const MEMORY: u64 = 2048;

/// What this one may take: a quarter of what is free stays free, or the kernel would look for something to
/// end on the whole server, and could end an app of the user's, before the command met a limit of its own.
fn memory(host: &dyn Host) -> u64 {
    let free = crate::checks::resources::memory_available(host);
    free.map_or(MEMORY, |mb| (mb / 4 * 3).clamp(256, MEMORY))
}

/// How often, and how many times, the end of a job is written down again where there was no room: a day.
const ENDS_AGAIN: Duration = Duration::from_secs(5);
const ENDS_TRIED: usize = 24 * 60 * 12;

impl Jobs {
    pub fn new(host: Arc<dyn Host>, db: std::path::PathBuf) -> Arc<Self> {
        Arc::new(Self { host, db, running: Mutex::default() })
    }

    fn with_db<T>(&self, f: impl FnOnce(&Store<'_>) -> Result<T, crate::error::Error>) -> Option<T> {
        let db = crate::state::db::Db::open(self.host.as_ref(), &self.db).ok()?;
        f(&Store::new(&db)).ok()
    }

    /// Write down how a job ended, once there is room: until then it is said to run, and never to have ended
    /// in a way nobody knows.
    fn ends(&self, f: impl Fn(&Store<'_>) -> Result<(), crate::error::Error>) {
        for _ in 0..ENDS_TRIED {
            if self.with_db(&f).is_some() {
                crate::app::live::stir_all();
                return;
            }
            self.host.sleep(ENDS_AGAIN);
        }
    }

    /// Write a job down before it starts: one that nobody could follow is not begun.
    fn begins(&self, job: &Job) -> Result<(), String> {
        let kept = crate::state::db::Db::open(self.host.as_ref(), &self.db).and_then(|db| Store::new(&db).add_job(job));
        crate::app::live::stir_all();
        kept.map_err(|e| format!("it could not be written down, so it was not begun: {e}"))
    }

    /// What moi.db knows of a job is not as it was: every open page is told.
    fn keeps<T>(&self, f: impl FnOnce(&Store<'_>) -> Result<T, crate::error::Error>) -> Option<T> {
        let kept = self.with_db(f);
        crate::app::live::stir_all();
        kept
    }

    /// Start applying `plan` for `grant`, as `by`, with the secrets typed on the approval page; the
    /// job's id. `window` is the write window it goes through, if one.
    ///
    /// # Errors
    /// It could not be written down (a full disk), so nothing was begun.
    pub fn apply(
        self: &Arc<Self>,
        grant: &str,
        plan: Plan,
        secrets: BTreeMap<String, String>,
        by: String,
        window: Option<String>,
        done: Option<Ended>,
    ) -> Result<String, String> {
        let id =
            store::random(self.host.as_ref(), 9).unwrap_or_else(|_| format!("j{}", store::now(self.host.as_ref())));
        let job = Job {
            id: id.clone(),
            grant: grant.to_string(),
            kind: "apply".into(),
            words: plan.words.join(" "),
            state: "running".into(),
            output: String::new(),
            changes: json!([]),
            exit: None,
            started: store::now(self.host.as_ref()),
            ended: None,
            window,
        };
        self.begins(&job)?;
        let me = Arc::clone(self);
        let made: Arc<Mutex<Vec<Value>>> = Arc::default();
        std::thread::spawn(move || {
            let seen = Arc::clone(&made);
            let writer = Arc::clone(&me);
            let job_id = job.id.clone();
            let progress: crate::host::answering::Progress = Arc::new(move |change| {
                let mut all = seen.lock().unwrap_or_else(PoisonError::into_inner);
                all.push(serde_json::to_value(change).unwrap_or(Value::Null));
                let now = Value::Array(all.clone());
                writer.keeps(|s| s.update_job(&job_id, "running", "", &now, None, None));
            });
            let host = Arc::clone(&me.host);
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                plan::apply(&host, &plan, &secrets, &by, Some(progress))
            }));
            let ended = store::now(me.host.as_ref());
            let (state, output, changes) = match outcome {
                Ok(Ok(Applied::Done { changes, output, error, .. })) => {
                    let changes = serde_json::to_value(&changes).unwrap_or(json!([]));
                    match error {
                        None => ("done", output, changes),
                        Some(e) => ("failed", format!("{output}\n{e}"), changes),
                    }
                }
                Ok(Ok(Applied::Changed { plan })) => {
                    ("changed", serde_json::to_string(&plan).unwrap_or_default(), json!([]))
                }
                Ok(Err(e)) => ("failed", e, json!([])),
                Err(_) => (
                    "failed",
                    "the apply stopped on an error inside moi".into(),
                    Value::Array(made.lock().unwrap_or_else(PoisonError::into_inner).clone()),
                ),
            };
            me.ends(|s| s.update_job(&job.id, state, &crate::redact::text(&output), &changes, None, Some(ended)));
            if let (Some(done), Some(job)) = (done, me.with_db(|s| s.job(&job.id)).flatten()) {
                done(&job);
                crate::app::live::stir_all();
            }
        });
        Ok(id)
    }

    /// Start `command` as root, by `sh -c`, within `limit`, in a systemd scope with a memory cap.
    ///
    /// # Errors
    /// It could not be written down, so it was not begun.
    pub fn exec(
        self: &Arc<Self>,
        grant: &str,
        command: &str,
        limit: Duration,
        window: Option<String>,
    ) -> Result<String, String> {
        let id =
            store::random(self.host.as_ref(), 9).unwrap_or_else(|_| format!("x{}", store::now(self.host.as_ref())));
        let job = Job {
            id: id.clone(),
            grant: grant.to_string(),
            kind: "exec".into(),
            words: command.to_string(),
            state: "running".into(),
            output: String::new(),
            changes: json!([]),
            exit: None,
            started: store::now(self.host.as_ref()),
            ended: None,
            window,
        };
        self.begins(&job)?;
        let stop = Arc::new(std::sync::atomic::AtomicBool::new(false));
        self.running.lock().unwrap_or_else(PoisonError::into_inner).insert(id.clone(), Arc::clone(&stop));
        let me = Arc::clone(self);
        let limit = limit.min(EXEC_LIMIT);
        let unit = format!("{SCOPE}{}", id.chars().filter(char::is_ascii_alphanumeric).collect::<String>());
        let memory = memory(self.host.as_ref());
        let most = format!("MemoryMax={memory}M");
        let cmd = Cmd::new("systemd-run")
            .args(["--scope", "--quiet", "--collect", "-p", &most, "--unit", &unit, "--", "sh", "-c", command])
            .timeout(limit);
        std::thread::spawn(move || {
            let out = me.host.run(&cmd);
            let ended = store::now(me.host.as_ref());
            let stopped = stop.load(std::sync::atomic::Ordering::SeqCst);
            let (state, output, exit) = match out {
                Ok(o) if o.timed_out => (
                    "stopped",
                    format!("{}{}\nstopped at its time limit", o.stdout_str(), o.stderr_str()),
                    Some(i64::from(o.status)),
                ),
                Ok(o) if stopped => (
                    "stopped",
                    format!("{}{}\nstopped: the window or the grant ended", o.stdout_str(), o.stderr_str()),
                    Some(i64::from(o.status)),
                ),
                // 128 and the signal: what ends a command from outside is no failure of its own. A scope that is
                // out of memory is ended by the same signal as one the shutdown ends
                Ok(o) if matches!(o.status, 137 | 143) => (
                    "stopped",
                    format!(
                        "{}{}\nstopped: something ended it from outside: the server going down, or more than the {memory} MB of memory it could take",
                        o.stdout_str(),
                        o.stderr_str()
                    ),
                    Some(i64::from(o.status)),
                ),
                Ok(o) => (
                    if o.success() { "done" } else { "failed" },
                    format!("{}{}", o.stdout_str(), o.stderr_str()),
                    Some(i64::from(o.status)),
                ),
                Err(e) => ("failed", format!("it could not start: {e}"), None),
            };
            me.running.lock().unwrap_or_else(PoisonError::into_inner).remove(&job.id);
            me.ends(|s| s.update_job(&job.id, state, &cap(&output), &json!([]), exit, Some(ended)));
        });
        Ok(id)
    }

    /// Stop the exec commands of `jobs` that still run: their scope is stopped.
    pub fn stop(&self, jobs: &[String]) {
        for id in jobs {
            let flag = self.running.lock().unwrap_or_else(PoisonError::into_inner).get(id).cloned();
            if let Some(flag) = flag {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                let unit =
                    format!("{SCOPE}{}.scope", id.chars().filter(char::is_ascii_alphanumeric).collect::<String>());
                let _ = self.host.run(&Cmd::new("systemctl").args(["stop", &unit]));
            }
        }
    }
}

/// An exec command's output, kept to its last 64 KB.
fn cap(text: &str) -> String {
    const KEEP: usize = 64 * 1024;
    if text.len() <= KEEP {
        return text.to_string();
    }
    let mut start = text.len() - KEEP;
    while !text.is_char_boundary(start) {
        start += 1;
    }
    format!("(the first {} bytes left out)\n{}", start, &text[start..])
}
