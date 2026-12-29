//! The service: the one long-running process. It runs the checks on their intervals and the calendar
//! jobs at their times, tells systemd it is alive, and answers the CLI on `/run/moi.sock`.
//!
//! Spec: ARCHITECTURE.md § Daemon. Plain threads, no async runtime: the daemon waits — for the next due
//! job, for a job to finish, for a connection — and every job is blocking work that already bounds
//! itself with timeouts. One thread sleeping on a channel costs nothing; a runtime would be the
//! largest dependency of the binary and buy no concurrency the jobs could use.

pub mod calendar;
mod jobs;
pub use jobs::record_boot;
pub(crate) use jobs::{boot_dealt_with, boot_id};
pub mod watch;
pub mod zone;

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::thread;
use std::time::Duration;

use serde::Serialize;
use serde_json::{Value, json};

use crate::checks::Check;
use crate::config::{Config, HealRule, Loaded, Paths, When};
use crate::error::Error;
use crate::host::{self, Host};
use crate::log::Logger;
use crate::redact::Masker;
use crate::state::StateDir;
use calendar::Calendar;
pub use jobs::compose_dirs;
use zone::Zone;

/// Where the CLI reaches the daemon.
pub const SOCKET: &str = "/run/moi.sock";
/// When the daily snapshot, audit and housekeeping run (local time): after a night's backup, before
/// anyone is up.
const DAILY_AT: &str = "05:00";
/// A calendar job missed while the machine was off runs this long after the daemon starts.
const CATCH_UP: i64 = 300;
/// Longest the loop sleeps, so a clock set from outside is noticed.
const MAX_SLEEP: Duration = Duration::from_secs(60);
/// How long after a container started the shared network is looked at.
const NETWORK_SETTLE: i64 = 5;
/// How soon after a container stops, starts or is removed its monitors are looked at: a stop of the user's pauses
/// them before Uptime Kuma's retries alert, and a start watches again.
const MONITORS_SOON: i64 = 15;
/// How soon after a container of a Compose project starts, stops or is removed the record of which
/// stacks of the boot list run is renewed: once for a whole `docker compose stop`, and well before a
/// reboot that follows it.
const STACKS_SOON: i64 = 3;
/// Seconds before a look at Cloudflare that could not reach it is tried again.
const CLOUDFLARE_AGAIN: i64 = 60;
/// How long a network card that a heal rule watches may send nothing before the rule has a look.
const SILENCE: i64 = 30;

/// When a job runs.
#[derive(Debug, Clone)]
pub enum Schedule {
    /// Every so often, counted from the daemon's start; never two runs at once.
    Every(Duration),
    /// At calendar times; a run missed while the daemon was down is caught up.
    At(Calendar),
    /// When something asks for it: a change on the machine, a heal trigger.
    OnDemand,
}

/// What a job does.
#[derive(Clone)]
pub enum Work {
    Check(Arc<dyn Check>),
    /// Snapshot, audit, housekeeping, drift report.
    Daily,
    /// The nightly backup.
    Backup,
    /// The restore drill.
    Drill,
    /// The night's look at the images of what moi keeps up to date (`crate::updates`).
    Updates(crate::config::Paths),
    /// A snapshot because something changed, and the container monitors that follow from it.
    Snapshot,
    /// A heal rule whose trigger fired, and what fired it.
    Heal(Box<HealRule>, String),
    /// Once after the machine started: firewall, mounts, compose stacks.
    Boot,
    /// The check after a boot that everything that ran before it runs again.
    Verify,
    /// Put the managed chains back (Docker restarted and may have rebuilt its own).
    Firewall,
    /// Start a SMART self-test (`short` or `long`) on every disk.
    SelfTest(&'static str),
    /// Keep devbox's SSH host record on the public address, with this Cloudflare API token.
    DevboxDns(crate::config::Secret),
    /// The daily look at what moi has at Cloudflare; what is moi's own is put right.
    Cloudflare(Paths),
    /// moi's DNS records alone, every ten minutes: one something else changed is put back, and who
    /// probably did it written down.
    Records(Paths),
    /// Keep moi's monitors in Uptime Kuma as moi wants them.
    Monitors,
    /// Keep the names of the apps: on the LAN for every container with a page, and the public ones.
    Routes(Paths),
    /// The house: AdGuard Home answers and holds moi's names, the certificate for the names answered
    /// at home is current, the router's port for devbox is open.
    House(Paths),
    /// Keep the proxy and the containers the user named on the shared network.
    Network,
    /// Keep what moi has for Beszel: the agent, the relay, the two systems, the devbox's paused while it sleeps.
    Metrics,
    /// Which stacks of the boot list run, kept for the next boot.
    Stacks,
}

impl std::fmt::Debug for Work {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Work::Check(check) => write!(f, "Check({})", check.name()),
            Work::Daily => f.write_str("Daily"),
            Work::Backup => f.write_str("Backup"),
            Work::Drill => f.write_str("Drill"),
            Work::Updates(_) => f.write_str("Updates"),
            Work::Snapshot => f.write_str("Snapshot"),
            Work::Heal(rule, _) => write!(f, "Heal({})", rule.name),
            Work::Boot => f.write_str("Boot"),
            Work::Verify => f.write_str("Verify"),
            Work::Firewall => f.write_str("Firewall"),
            Work::SelfTest(kind) => write!(f, "SelfTest({kind})"),
            Work::DevboxDns(_) => f.write_str("DevboxDns"),
            Work::Cloudflare(_) => f.write_str("Cloudflare"),
            Work::Records(_) => f.write_str("Records"),
            Work::Monitors => f.write_str("Monitors"),
            Work::Routes(_) => f.write_str("Routes"),
            Work::House(_) => f.write_str("House"),
            Work::Network => f.write_str("Network"),
            Work::Metrics => f.write_str("Metrics"),
            Work::Stacks => f.write_str("Stacks"),
        }
    }
}

/// A job's last run as `schedule_runs` keeps it: when, its status, what it said, how long it took.
type LastRun = (i64, Option<String>, Option<String>, Option<i64>);

/// How soon a boot that is still settling is verified again.
const VERIFY_AGAIN: i64 = 60;

/// How often what a boot left not back is looked at again.
const LOOK_AGAIN: i64 = 300;

/// How a run ended.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Outcome {
    /// `up`/`down` for a check, `ok`/`failed` for other jobs; `skipped` for a self-test that waited for
    /// a backup; `settling` for a verification of a boot that is still starting.
    pub status: String,
    pub message: String,
    pub duration_ms: u64,
}

#[derive(Debug)]
pub struct Job {
    pub name: String,
    pub schedule: Schedule,
    /// When it is next due (seconds since the epoch).
    pub next: i64,
    pub running: bool,
    /// When it last finished, and how.
    pub last: Option<(i64, Outcome)>,
    work: Work,
}

/// What a job needs to do its work; shared with the threads jobs run on.
#[derive(Debug)]
pub struct Core {
    pub host: Arc<dyn Host>,
    pub config: Arc<Config>,
    /// Where `config` was read from: the secrets a setting does not name are found there.
    pub paths: crate::config::Paths,
    pub masker: Masker,
    pub state: StateDir,
    pub zone: Zone,
}

/// Who changed what writing the screen's facts changed.
const SCREEN: &str = "the daemon's screen";

impl Core {
    /// What `moi` shows is as fresh as the last job.
    fn screen(&self) {
        // what gathering the screen changes (the proof that the router's port is reached) is its own
        // run in `moi log`, never the next job's
        {
            let _by = crate::talk::by(SCREEN);
            if let Err(e) =
                crate::screen::write(&self.host, &self.config, &self.paths.config, &self.state, &self.masker, true)
            {
                Logger::new(Arc::clone(&self.host), "moi")
                    .with_masker(self.masker.clone())
                    .warn(&format!("screen: {e}"), &[]);
            }
        }
        jobs::keep_changes(self, SCREEN);
    }
}

#[derive(Debug)]
pub struct Daemon {
    core: Arc<Core>,
    /// Where the configuration came from, for reloading it.
    paths: Paths,
    jobs: Vec<Job>,
    started: i64,
    /// Changes seen and not yet snapshotted.
    changes: watch::Debounce,
    /// Running jobs: when each began, and whether it has been said that it is taking too long.
    since: std::collections::BTreeMap<String, (i64, bool)>,
    /// How the last job ended could not be written down, which was said.
    unkept: bool,
    /// Writing the screen's facts, beside the loop.
    screens: crate::screen::turns::Turns<Arc<Core>>,
    /// Interfaces that heal rules watch: when each was looked at, and the packets it had sent by then.
    sent: std::collections::BTreeMap<String, (i64, u64)>,
}

/// A running job that is past the time it may take.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Overdue {
    pub job: String,
    pub running_for: Duration,
    pub limit: Duration,
    /// Past twice its limit: it will not come back, and only a restart of the service ends it.
    pub stuck: bool,
}

impl Work {
    /// The job as `moi log` names it: `check storage`, `snapshot`.
    pub fn label(&self) -> String {
        let debug = format!("{self:?}");
        let word: String = debug.chars().take_while(char::is_ascii_alphanumeric).collect();
        let mut label = String::new();
        for (n, c) in word.chars().enumerate() {
            if c.is_uppercase() && n > 0 {
                label.push(' ');
            }
            label.push(c.to_ascii_lowercase());
        }
        if let Work::Check(check) = self {
            label = format!("check {}", check.name());
        }
        label
    }

    /// How long a job may run before the daemon says so. A thread cannot be stopped from outside, so
    /// the limit is a report, and at twice the limit a restart. Backups and drills take as long as the
    /// data is big: no limit.
    fn limit(&self, config: &Config) -> Option<Duration> {
        let minutes = |m: u64| Some(Duration::from_secs(m * 60));
        match self {
            Work::Check(check) => Some(check.timeout(config) + Duration::from_secs(60)),
            Work::Daily | Work::Snapshot => minutes(30),
            Work::Boot | Work::Verify => minutes(20),
            Work::Heal(..) => minutes(15),
            Work::Firewall => minutes(5),
            // starting a test takes a moment per disk; the disk tests on its own
            Work::SelfTest(_) => minutes(10),
            Work::DevboxDns(_) => minutes(2),
            Work::Cloudflare(_) => minutes(10),
            Work::Records(_) => minutes(5),
            Work::Monitors => minutes(10),
            Work::Routes(_) => minutes(10),
            // a new certificate waits for its proof to reach Cloudflare's name servers
            Work::House(_) => minutes(15),
            Work::Network | Work::Stacks => minutes(5),
            // the hub is asked a handful of times, each with ten seconds to answer
            Work::Metrics => minutes(3),
            Work::Backup | Work::Drill | Work::Updates(_) => None,
        }
    }
}

/// Something the loop wakes up for.
enum Event {
    Done(String, Outcome),
    /// The CLI asks for a job to run now.
    Trigger(String),
    Docker(crate::docker::Event),
    /// The engine's event stream is back after having been gone: Docker restarted.
    DockerBack,
    File(std::path::PathBuf),
}

/// No cable, or nothing at its other end: that is why nothing is sent.
fn unplugged(host: &dyn Host, interface: &str) -> bool {
    host.read_to_string(Path::new(&format!("/sys/class/net/{interface}/carrier"))).is_ok_and(|c| c.trim() == "0")
}

/// Start a thread the daemon is no daemon without (its sockets, what it watches). One that dies of an error
/// inside moi takes the process with it, and systemd starts moi again: better than a daemon that is up and
/// deaf.
///
/// # Errors
/// The thread cannot be started.
pub(crate) fn vital(name: &str, work: impl FnOnce() + Send + 'static) -> std::io::Result<()> {
    thread::Builder::new()
        .name(name.to_string())
        .spawn(move || {
            if std::panic::catch_unwind(std::panic::AssertUnwindSafe(work)).is_err() {
                std::process::abort();
            }
        })
        .map(drop)
}

fn db_err(e: rusqlite::Error) -> Error {
    Error::Db(e.to_string())
}

impl Daemon {
    pub fn new(host: Arc<dyn Host>, loaded: Loaded) -> Result<Self, Error> {
        let state = StateDir::new(loaded.config.state.dir.clone());
        state.ensure(host.as_ref())?;
        let config = Arc::new(loaded.config);
        let core = Arc::new(Core {
            zone: crate::daemon::zone::load(host.as_ref()),
            host,
            config,
            paths: loaded.paths.clone(),
            masker: loaded.masker,
            state,
        });
        let started = host::unix_seconds(core.host.now());
        let mut daemon = Self {
            core,
            paths: loaded.paths,
            jobs: Vec::new(),
            started,
            changes: watch::Debounce::default(),
            since: Default::default(),
            unkept: false,
            screens: Default::default(),
            sent: Default::default(),
        };
        daemon.plan()?;
        daemon.remember_last_runs();
        daemon.note_update();
        Ok(daemon)
    }

    /// What each job did last, from `moi.db`: a restart does not make the backup "not run yet".
    fn remember_last_runs(&mut self) {
        let Ok(db) = self.core.state.open_db(self.core.host.as_ref()) else { return };
        for job in self.jobs.iter_mut().filter(|job| job.last.is_none()) {
            // what it said and how long it took, as the run before the daemon's start left them; a row
            // without a message says when it ran, never nothing
            let found: Option<LastRun> = db
                .conn()
                .query_row(
                    "SELECT last_run, last_status, last_message, last_duration_ms FROM schedule_runs WHERE job = ?1",
                    [&job.name],
                    |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
                )
                .ok();
            if let Some((at, Some(status), message, duration)) = found {
                job.last = Some((
                    at,
                    Outcome {
                        status,
                        message: message
                            .filter(|m| !m.is_empty())
                            .unwrap_or_else(|| "before the daemon last started".to_string()),
                        duration_ms: duration.and_then(|d| u64::try_from(d).ok()).unwrap_or(0),
                    },
                ));
            }
        }
    }

    /// A new release of moi, found as the daemon starts: one change in `moi log`, with both versions,
    /// so that an update shows in `moi log`.
    fn note_update(&self) {
        const KEY: &str = "moi.version";
        const SCHEMA: &str = "moi.schema";
        let host = self.core.host.as_ref();
        let Ok(db) = self.core.state.open_db(host) else { return };
        let now = env!("CARGO_PKG_VERSION");
        // a release reads what the ones before it kept, never what a later one changed the form of
        let schema = db.schema_version().map(|v| v.to_string()).unwrap_or_default();
        let same = db.setting(SCHEMA).is_some_and(|before| before == schema);
        db.set_setting(SCHEMA, &schema);
        match db.setting(KEY) {
            Some(before) if before != now => {
                const BY: &str = "the daemon, as it started";
                let by = crate::talk::by(BY.to_string());
                crate::talk::changed(
                    host,
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        "moi",
                        format!("a new release was installed, and the daemon started with it (release notes: https://github.com/prabhask5/moi/releases/tag/v{now})"),
                    )
                    .before(format!("moi {before}"))
                    .after(format!("moi {now}"))
                    .undo(if same {
                        format!("`moi update --release {before}`")
                    } else {
                        format!("none: what moi keeps has a new form that {before} does not read")
                    }),
                );
                drop(by);
                jobs::keep_changes(&self.core, BY);
                db.set_setting(KEY, now);
            }
            Some(_) => {}
            None => db.set_setting(KEY, now),
        }
    }

    /// What a new release puts right by itself as it starts. The timer of moi's own updates is as `moi.toml`
    /// has it, from the first start on (`moi update --auto` changes both by itself); and what the terminal at
    /// `https://ssh.<domain>/` left goes, without `moi ssh up` being run again.
    fn puts_itself_right(&self, log: &Logger) {
        let core = Arc::clone(&self.core);
        let spawned = thread::Builder::new().name("moi-start".into()).spawn(move || {
            const BY: &str = "the daemon, as it started";
            let by = crate::talk::by(BY.to_string());
            let kept = crate::update::keep(core.host.as_ref(), &core.config, "moi keeps itself up to date");
            let gone = jobs::browser_terminal_gone(&core);
            drop(by);
            jobs::keep_changes(&core, BY);
            if let Err(why) = gone {
                Logger::new(Arc::clone(&core.host), "moi")
                    .warn(&format!("what the terminal in a browser left is still here: {why}"), &[]);
            }
            if let Err(why) = kept {
                Logger::new(Arc::clone(&core.host), "moi")
                    .warn(&format!("moi's own updates are not in order: {why}"), &[]);
            }
        });
        if let Err(e) = spawned {
            log.warn(&format!("what moi puts right as it starts could not be looked at: {e}"), &[]);
        }
    }

    /// Read the configuration again (it changed on disk). A configuration that does not load is not
    /// taken: the daemon keeps running with the one it has.
    pub fn reload(&mut self) -> Result<(), Error> {
        let host = Arc::clone(&self.core.host);
        let loaded = crate::config::load(host.as_ref(), &self.paths)?;
        let state = StateDir::new(loaded.config.state.dir.clone());
        state.ensure(host.as_ref())?;
        let previous = std::mem::take(&mut self.jobs);
        self.core = Arc::new(Core {
            zone: crate::daemon::zone::load(host.as_ref()),
            host,
            config: Arc::new(loaded.config),
            paths: loaded.paths,
            masker: loaded.masker,
            state,
        });
        self.plan()?;
        // jobs that are still there keep their place in time and what they last did
        for job in &mut self.jobs {
            if let Some(old) = previous.iter().find(|old| old.name == job.name) {
                job.last = old.last.clone();
                job.running = old.running;
                if !matches!(job.schedule, Schedule::At(_)) {
                    job.next = old.next;
                }
            }
        }
        Ok(())
    }

    /// Set up the jobs the configuration asks for.
    fn plan(&mut self) -> Result<(), Error> {
        let core = Arc::clone(&self.core);
        let db = core.state.open_db(core.host.as_ref())?;
        let last_run = |job: &str| -> Option<i64> {
            db.conn().query_row("SELECT last_run FROM schedule_runs WHERE job = ?1", [job], |r| r.get(0)).ok()
        };
        // checks run right away, then on their interval
        for check in crate::checks::enabled(&core.config) {
            let interval = check.interval(&core.config);
            self.jobs.push(Job {
                name: format!("check:{}", check.name()),
                schedule: Schedule::Every(interval),
                next: self.started,
                running: false,
                last: None,
                work: Work::Check(check),
            });
        }
        let mut calendar = |name: &str, when: &str, work: Work| -> Result<(), Error> {
            let calendar = Calendar::parse(when)
                .ok_or_else(|| Error::Usage(format!("\"{when}\", the schedule of the job {name}, is not one moi can read (such as \"03:30\" or \"Sun 04:30\"), and the service did not start: `moi config check` says where it is")))?;
            // from the last run on: an occurrence that has passed since then was missed
            let since = last_run(name).unwrap_or(self.started);
            let due = calendar.next_after(since, &core.zone).unwrap_or(i64::MAX);
            let next = if due <= self.started { self.started + CATCH_UP } else { due };
            self.jobs.push(Job {
                name: name.to_string(),
                schedule: Schedule::At(calendar),
                next,
                running: false,
                last: None,
                work,
            });
            Ok(())
        };
        calendar("daily", DAILY_AT, Work::Daily)?;
        if core.config.backup.enabled {
            calendar("backup", &core.config.backup.schedule, Work::Backup)?;
            if let Some(when) = &core.config.backup.drill {
                calendar("drill", when, Work::Drill)?;
            }
        }
        // the images of the apps moi keeps up to date: with the nightly backup, and so right after it
        // (`later`), where the user gave no time of its own
        if core.host.exists(std::path::Path::new(crate::docker::DEFAULT_SOCKET)) {
            let when = match core.config.updates.time.as_str() {
                "" if core.config.backup.enabled => core.config.backup.schedule.clone(),
                "" => "03:30".to_string(),
                time => time.to_string(),
            };
            calendar("updates", &when, Work::Updates(self.paths.clone()))?;
        }
        // SMART self-tests; the storage check reads their results from the disks' logs
        if core.config.checks.storage.common.enabled {
            let tests = &core.config.checks.storage.self_test;
            for (kind, when) in [("short", &tests.short), ("long", &tests.long)] {
                if let Some(when) = when {
                    calendar(&format!("storage:{kind}-test"), when, Work::SelfTest(kind))?;
                }
            }
        }
        // devbox's SSH host record, where moi keeps one (the job finds out quickly when it does not)
        if crate::devbox::enabled(core.host.as_ref(), &core.config)
            && core.config.devbox.dns != crate::config::DevboxDns::Off
            && let Some(token) = crate::cloudflare::token::of(core.host.as_ref(), &core.config, &core.paths)
        {
            self.jobs.push(Job {
                name: "devbox:dns".to_string(),
                schedule: Schedule::Every(crate::devbox::dns::EVERY),
                next: self.started,
                running: false,
                last: None,
                work: Work::DevboxDns(token),
            });
        }
        // what moi has at Cloudflare, looked at once a day and put right (the job ends at once on a
        // server that has nothing there)
        if core.config.ssh.enabled
            || crate::cloudflare::token::of(core.host.as_ref(), &core.config, &core.paths).is_some()
        {
            self.jobs.push(Job {
                name: "cloudflare".to_string(),
                schedule: Schedule::Every(Duration::from_secs(86_400)),
                next: self.started,
                running: false,
                last: None,
                work: Work::Cloudflare(self.paths.clone()),
            });
            // moi's records, more often: another program that changes one is noticed within the hour
            self.jobs.push(Job {
                name: "dns-records".to_string(),
                schedule: Schedule::Every(Duration::from_secs(600)),
                next: self.started,
                running: false,
                last: None,
                work: Work::Records(self.paths.clone()),
            });
        }
        // the names of the apps, where Docker is: looked at every five minutes, and a minute after
        // the start, when Docker has had time to answer with every container
        if core.host.exists(std::path::Path::new(crate::docker::DEFAULT_SOCKET)) {
            self.jobs.push(Job {
                name: "routes".to_string(),
                schedule: Schedule::Every(crate::routes::EVERY),
                next: self.started + 60,
                running: false,
                last: None,
                work: Work::Routes(self.paths.clone()),
            });
        }
        // the house (AdGuard Home's answers, the certificate, the router's port): two minutes after
        // the start, when the proxy and AdGuard Home have had time to come up, then every five
        if core.host.exists(std::path::Path::new(crate::docker::DEFAULT_SOCKET)) {
            self.jobs.push(Job {
                name: "house".to_string(),
                schedule: Schedule::Every(crate::house::EVERY),
                next: self.started + 120,
                running: false,
                last: None,
                work: Work::House(self.paths.clone()),
            });
        }
        // moi's monitors, kept as moi wants them; the snapshot after a change looks as well
        if core.config.monitors.kuma.enabled {
            self.jobs.push(Job {
                name: "monitors".to_string(),
                schedule: Schedule::Every(crate::monitors::EVERY),
                next: self.started + i64::try_from(crate::monitors::EVERY.as_secs()).unwrap_or(300),
                running: false,
                last: None,
                work: Work::Monitors,
            });
        }
        // the shared network: looked at when the daemon starts, every hour, and whenever a container starts
        if core.config.network.shared.is_some() {
            self.jobs.push(Job {
                name: "network".to_string(),
                schedule: Schedule::Every(crate::network::EVERY),
                next: self.started,
                running: false,
                last: None,
                work: Work::Network,
            });
        }
        // Beszel: looked at every minute, and half a minute after the start, when Docker answers
        if core.config.beszel.enabled {
            self.jobs.push(Job {
                name: "metrics".to_string(),
                schedule: Schedule::Every(crate::beszel::EVERY),
                next: self.started + 30,
                running: false,
                last: None,
                work: Work::Metrics,
            });
        }
        // on demand: the snapshot after a change, and the heal rules that fire on events
        let on_demand = |name: String, work: Work| Job {
            name,
            schedule: Schedule::OnDemand,
            next: i64::MAX,
            running: false,
            last: None,
            work,
        };
        self.jobs.push(on_demand("snapshot".to_string(), Work::Snapshot));
        // which stacks of the boot list run: at every start and stop of a container of theirs, and as
        // the service starts
        if !core.config.boot.compose_up.is_empty() {
            self.jobs.push(on_demand("stacks".to_string(), Work::Stacks));
        }
        for rule in core.config.heal.iter().filter(|rule| !matches!(rule.when, When::Failing(_))) {
            self.jobs.push(on_demand(format!("heal:{}", rule.name), Work::Heal(Box::new(rule.clone()), String::new())));
        }
        if core.config.firewall.manage {
            self.jobs.push(on_demand("firewall".to_string(), Work::Firewall));
        }
        // the first start since the machine booted (not a restart of the service) has more to do
        let mut boot = on_demand("boot".to_string(), Work::Boot);
        let booted: Option<String> =
            db.conn().query_row("SELECT value FROM settings WHERE key = 'daemon.boot_id'", [], |r| r.get(0)).ok();
        let this_boot = jobs::boot_id(core.host.as_ref());
        if this_boot.as_ref().is_some_and(|id| Some(id) != booted.as_ref()) {
            boot.next = self.started;
            // from here until it has been verified, this boot is held to what ran before it
            if let Some(id) = &this_boot {
                crate::restore::verify::expect_verification(&db, id);
                crate::restore::verify::start_settling(&db, self.started);
            }
        }
        self.jobs.push(boot);
        // the verification a boot is owed: some minutes after it, so that everything had time to start
        let mut verify = on_demand("verify".to_string(), Work::Verify);
        if crate::restore::verify::pending(&db).is_some() {
            verify.next = self.started + i64::try_from(core.config.boot.verify_after.as_secs()).unwrap_or(240);
        } else if crate::restore::verify::last(&db).is_some_and(|boot| !boot.failed.is_empty()) {
            // what the last boot left not back is looked at again by a daemon that starts later too:
            // after an update of moi restarts the service, a verdict of days ago must not stand until
            // the user runs `moi verify`
            verify.next = self.started + LOOK_AGAIN;
        }
        self.jobs.push(verify);
        Ok(())
    }

    /// Docker came back after a restart: its chains may be new, so the managed ones are put back.
    pub fn docker_back(&mut self) {
        let now = self.now();
        if let Some(job) = self.jobs.iter_mut().find(|j| j.name == "firewall") {
            job.next = now;
        }
    }

    /// Something on the machine changed: a snapshot follows once things are quiet.
    pub fn changed(&mut self) {
        let now = self.now();
        self.changes.note(now);
        let due = self.changes.due_at().unwrap_or(i64::MAX);
        if let Some(job) = self.jobs.iter_mut().find(|j| j.name == "snapshot") {
            job.next = due;
        }
    }

    /// An event from the Docker engine.
    pub fn docker_event(&mut self, event: &crate::docker::Event) {
        if watch::matters(event) {
            self.changed();
        }
        let now = self.now();
        // a container that started may be one that was recreated off the shared network: a moment
        // later, so that a stack coming up is looked at once
        if event.kind == "container"
            && event.action == "start"
            && let Some(job) = self.jobs.iter_mut().find(|j| j.name == "network" && !j.running)
        {
            job.next = job.next.min(now + NETWORK_SETTLE);
        }
        if event.kind == "container"
            && matches!(event.action.as_str(), "die" | "start" | "destroy")
            && let Some(job) = self.jobs.iter_mut().find(|j| j.name == "monitors" && !j.running)
        {
            job.next = job.next.min(now + MONITORS_SOON);
        }
        if event.kind == "container"
            && matches!(event.action.as_str(), "die" | "start" | "destroy")
            && event.attributes.contains_key("com.docker.compose.project.working_dir")
            && let Some(job) = self.jobs.iter_mut().find(|j| j.name == "stacks" && !j.running)
        {
            job.next = job.next.min(now + STACKS_SOON);
        }
        for job in &mut self.jobs {
            if let Work::Heal(rule, why) = &mut job.work
                && let When::DockerEvent { container, action } = &rule.when
                && event.kind == "container"
                && event.action == *action
                && event.name() == Some(container.as_str())
            {
                *why = format!("{container} {action}");
                job.next = now;
            }
        }
    }

    /// A watched file changed.
    pub fn file_changed(&mut self, path: &Path) {
        // moi's own configuration: take it at once
        if path == self.paths.config || path == self.paths.secrets {
            let log = Logger::new(Arc::clone(&self.core.host), "moi").with_masker(self.core.masker.clone());
            match self.reload() {
                Ok(()) => log.info("configuration reloaded", &[]),
                Err(e) => log.warn(&format!("configuration not reloaded, keeping the one in use: {e}"), &[]),
            }
        }
        let now = self.now();
        for job in &mut self.jobs {
            if let Work::Heal(rule, why) = &mut job.work
                && matches!(&rule.when, When::PathChanged(watched) if Path::new(watched) == path)
            {
                *why = format!("{} changed", path.display());
                job.next = now;
            }
        }
        if !watch::noise(path) {
            self.changed();
        }
    }

    /// Make the rule of a network card due that has sent nothing since the last look. Only a counter is
    /// read here; whether the card hangs or the server was just quiet is asked by the rule's own job
    /// (`Healer::needed`), because that takes a process.
    fn look_at_network(&mut self) {
        let now = self.now();
        let mut seen = std::collections::BTreeMap::new();
        for job in &mut self.jobs {
            let Work::Heal(rule, why) = &mut job.work else { continue };
            let When::NetworkHang(interface) = &rule.when else { continue };
            let before = self.sent.get(interface).copied();
            if let Some((at, count)) = before
                && (0..SILENCE).contains(&(now - at))
            {
                seen.insert(interface.clone(), (at, count));
                continue;
            }
            let Some(count) = crate::heal::packets_sent(self.core.host.as_ref(), interface) else { continue };
            seen.insert(interface.clone(), (now, count));
            if let Some((at, _)) = before.filter(|(at, sent)| *sent == count && *at < now)
                && !job.running
                && !unplugged(self.core.host.as_ref(), interface)
            {
                *why = format!("{interface} hangs: nothing sent for {} s", now - at);
                job.next = now;
            }
        }
        self.sent = seen;
    }

    /// The names of the jobs that start at the next turn.
    pub fn due_now(&self) -> Vec<String> {
        self.due(self.now()).into_iter().map(|i| self.jobs[i].name.clone()).collect()
    }

    pub fn jobs(&self) -> &[Job] {
        &self.jobs
    }

    fn now(&self) -> i64 {
        host::unix_seconds(self.core.host.now())
    }

    /// Jobs that should start now.
    fn due(&self, now: i64) -> Vec<usize> {
        (0..self.jobs.len())
            .filter(|i| !self.jobs[*i].running && self.jobs[*i].next <= now && !self.later(*i, now))
            .collect()
    }

    /// Whether a due job stays due for now: the updates wait until a backup, a drill and the start
    /// after a boot are over (a copy of what the apps keep is there before any of them changes), and a
    /// backup or a drill waits for the updates, which take apps away for a moment.
    fn later(&self, index: usize, now: i64) -> bool {
        let busy = |kinds: fn(&Work) -> bool, due: bool| {
            self.jobs.iter().any(|j| kinds(&j.work) && (j.running || (due && j.next <= now)))
        };
        match self.jobs[index].work {
            Work::Updates(_) => {
                busy(|w| matches!(w, Work::Backup | Work::Drill | Work::Boot | Work::Verify), true)
                    || self
                        .core
                        .state
                        .open_db(self.core.host.as_ref())
                        .is_ok_and(|db| crate::restore::verify::settling(self.core.host.as_ref(), &db).is_some())
            }
            Work::Backup | Work::Drill => busy(|w| matches!(w, Work::Updates(_)), false),
            _ => false,
        }
    }

    /// A job ended: remember how, and decide when it runs next.
    /// What cannot be written down (a full disk) ends nothing: the daemon is what tells of a full disk.
    fn finish(&mut self, index: usize, outcome: Outcome) {
        let now = self.now();
        let core = Arc::clone(&self.core);
        self.since.remove(&self.jobs[index].name);
        let job = &mut self.jobs[index];
        job.running = false;
        match &job.schedule {
            // from the time it was due, not from when it ended: no drift; ticks it ran through are skipped
            Schedule::Every(interval) => {
                let step = i64::try_from(interval.as_secs()).unwrap_or(i64::MAX).max(1);
                job.next += step * ((now - job.next).div_euclid(step) + 1);
            }
            Schedule::At(calendar) => job.next = calendar.next_after(now, &core.zone).unwrap_or(i64::MAX),
            Schedule::OnDemand => job.next = i64::MAX,
        }
        // a look at Cloudflare that found no way there (at boot, before the network is up) is not
        // left for a day: it is tried again a minute later
        if job.name == "cloudflare"
            && outcome.status == "failed"
            && outcome.message.contains(crate::cloudflare::UNREACHABLE)
        {
            job.next = job.next.min(now + CLOUDFLARE_AGAIN);
        }
        // a boot that is still settling is looked at again in a minute, until all is back or its
        // time is up: then one verification, and one alert for what did not come back
        if job.name == "verify" && outcome.status == "settling" {
            job.next = now + VERIFY_AGAIN;
        }
        // what the boot's verification found not back is looked at again, until it is
        if job.name == "verify"
            && job.next == i64::MAX
            && let Ok(db) = core.state.open_db(core.host.as_ref())
            && crate::restore::verify::last(&db).is_some_and(|boot| !boot.failed.is_empty())
        {
            job.next = now + LOOK_AGAIN;
        }
        // changes seen while the snapshot was being taken want another one
        if job.name == "snapshot" {
            job.next = self.changes.due_at().unwrap_or(i64::MAX);
        }
        let ran =
            (&job.name, now, &outcome.status, &outcome.message, i64::try_from(outcome.duration_ms).unwrap_or(i64::MAX));
        let kept = core.state.open_db(core.host.as_ref()).and_then(|db| {
            db.conn()
                .execute(
                    "INSERT INTO schedule_runs (job, last_run, last_status, last_message, last_duration_ms)
                     VALUES (?1, ?2, ?3, ?4, ?5)
                     ON CONFLICT(job) DO UPDATE SET last_run = excluded.last_run, last_status = excluded.last_status,
                     last_message = excluded.last_message, last_duration_ms = excluded.last_duration_ms",
                    ran,
                )
                .map_err(db_err)
        });
        // once, until it works again: a full disk is no place for a line a minute
        if let (Err(e), false) = (&kept, self.unkept) {
            Logger::new(Arc::clone(&core.host), "moi")
                .with_masker(core.masker.clone())
                .warn(&format!("how {} ended cannot be written down, and moi goes on without: {e}", job.name), &[]);
        }
        self.unkept = kept.is_err();
        job.last = Some((now, outcome));
    }

    /// Run every job that is due, one after the other, and return what ran (or was skipped). The service loop does the
    /// same on threads; this is the loop's logic without its waiting.
    pub fn tick(&mut self) -> Result<Vec<(String, Outcome)>, Error> {
        let mut ran = Vec::new();
        self.look_at_network();
        for index in self.due(self.now()) {
            if let Some(why) = self.waits(index) {
                self.finish(index, why.clone());
                ran.push((self.jobs[index].name.clone(), why));
                continue;
            }
            let work = self.start(index);
            let outcome = jobs::run(&self.core, &work);
            self.finish(index, outcome.clone());
            ran.push((self.jobs[index].name.clone(), outcome));
        }
        if !ran.is_empty() {
            self.core.screen();
        }
        Ok(ran)
    }

    /// Why a due job does not run this turn: a self-test is not started while a backup or a drill reads
    /// the disks, and it waits for its next time.
    fn waits(&self, index: usize) -> Option<Outcome> {
        if !matches!(self.jobs[index].work, Work::SelfTest(_)) {
            return None;
        }
        let busy = self.jobs.iter().find(|j| j.running && matches!(j.work, Work::Backup | Work::Drill))?;
        Some(Outcome {
            status: "skipped".to_string(),
            message: format!("skipped: the {} is running", busy.name),
            duration_ms: 0,
        })
    }

    /// Mark a job as running and hand out its work.
    fn start(&mut self, index: usize) -> Work {
        self.jobs[index].running = true;
        let now = self.now();
        self.since.insert(self.jobs[index].name.clone(), (now, false));
        if self.jobs[index].name == "snapshot" {
            // what was seen so far is being acted on; later changes start a new wait
            self.changes.take();
        }
        self.jobs[index].work.clone()
    }

    /// Mark a job as running without running it (what the loop does before it hands the job to a thread).
    pub fn begin(&mut self, name: &str) -> bool {
        match self.jobs.iter().position(|j| j.name == name) {
            Some(index) => {
                self.start(index);
                true
            }
            None => false,
        }
    }

    /// Running jobs that are past their limit. Each is returned once when it passes the limit, and
    /// again (as `stuck`) every time it is asked about once it is past twice the limit.
    pub fn overdue(&mut self) -> Vec<Overdue> {
        let now = self.now();
        let mut out = Vec::new();
        for job in self.jobs.iter().filter(|j| j.running) {
            let (Some(limit), Some((began, said))) = (job.work.limit(&self.core.config), self.since.get_mut(&job.name))
            else {
                continue;
            };
            let running_for = Duration::from_secs(u64::try_from(now - *began).unwrap_or(0));
            let stuck = running_for >= limit * 2;
            if stuck || (running_for >= limit && !*said) {
                *said = true;
                out.push(Overdue { job: job.name.clone(), running_for, limit, stuck });
            }
        }
        out
    }

    /// Make a job due now (`moi status` shows it running; the CLI's triggers end up here).
    pub fn trigger(&mut self, name: &str) -> bool {
        let now = self.now();
        match self.jobs.iter_mut().find(|j| j.name == name) {
            Some(job) => {
                job.next = job.next.min(now);
                if let Work::Heal(_, why) = &mut job.work {
                    *why = "asked for by hand".to_string();
                }
                true
            }
            None => false,
        }
    }

    /// What `moi status` shows.
    pub fn status(&self) -> Value {
        let time = |secs: i64| {
            host::format_rfc3339(std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(secs).unwrap_or(0)))
        };
        let jobs: Vec<Value> = self
            .jobs
            .iter()
            .map(|j| {
                json!({
                    "name": j.name,
                    "running": j.running,
                    // a job that waits to be asked for has no next time
                    "next": (j.next != i64::MAX).then(|| time(j.next)),
                    "last": j.last.as_ref().map(|(at, o)| json!({ "at": time(*at), "status": o.status, "message": o.message, "duration_ms": o.duration_ms })),
                })
            })
            .collect();
        json!({ "running": true, "started": time(self.started), "now": time(self.now()), "version": env!("CARGO_PKG_VERSION"), "jobs": jobs })
    }

    /// The line systemd shows for the unit: what comes next.
    fn status_line(&self) -> String {
        let mut next: Vec<(&i64, &str)> =
            self.jobs.iter().filter(|j| !j.running && j.next != i64::MAX).map(|j| (&j.next, j.name.as_str())).collect();
        next.sort();
        let running = self.jobs.iter().filter(|j| j.running).count();
        let upcoming: Vec<String> = next
            .iter()
            .take(3)
            .map(|(at, name)| {
                // `systemctl status moi` is read by a person: local, with the zone's name
                format!("{name} {}", self.core.zone.near(**at, self.now()))
            })
            .collect();
        format!("{} jobs, {running} running; next: {}", self.jobs.len(), upcoming.join(", "))
    }

    /// The service loop. Returns only on an error that makes going on pointless.
    pub fn run(mut self) -> Result<(), Error> {
        let host = Arc::clone(&self.core.host);
        let log = Logger::new(Arc::clone(&host), "moi").with_masker(self.core.masker.clone());
        // which stacks of the boot list run may have changed while the service did not
        self.trigger("stacks");
        let (events, inbox) = mpsc::channel::<Event>();
        let shared = Arc::new(Mutex::new(self.status()));
        // the CLI's side door
        let listener = host
            .listen_unix(Path::new(SOCKET), 0o600)
            .map_err(|e| Error::host(format!("cannot listen on {SOCKET}"), e))?;
        {
            let (shared, events) = (Arc::clone(&shared), events.clone());
            vital("moi-ipc", move || {
                loop {
                    let Ok(conn) = listener.accept() else { continue };
                    answer(conn, &shared, &events);
                }
            })
            .map_err(Error::Io)?;
        }
        // the app's side door, for moi-app
        if self.core.config.app.enabled
            && let Err(e) = crate::mcp::serve::in_daemon(&host, &self.core.paths, &self.core.state)
        {
            log.warn(&format!("the app: cannot listen on {}: {e}", crate::mcp::serve::SOCKET), &[]);
        }
        // said before the first job has ended: the screen at a login in the first minute after a
        // boot knows that the service runs and is taking its first look
        if let Err(e) = crate::screen::started(&host, self.started) {
            log.warn(&format!("screen: {e}"), &[]);
        }
        self.watchers(&events, &log);
        self.puts_itself_right(&log);
        // systemd's watchdog: pinged at half the interval it allows, by this loop only — if the loop
        // hangs, the pings stop and systemd restarts the service
        let watchdog = host
            .env("WATCHDOG_USEC")
            .and_then(|usec| usec.parse::<u64>().ok())
            .map(|usec| Duration::from_micros(usec / 2));
        log.info(&format!("started: {}", self.status_line()), &[]);
        let _ = host.notify("READY=1");
        loop {
            let now = self.now();
            self.look_at_network();
            for index in self.due(now) {
                if let Some(why) = self.waits(index) {
                    self.finish(index, why);
                    continue;
                }
                let work = self.start(index);
                let (core, done, name) = (Arc::clone(&self.core), events.clone(), self.jobs[index].name.clone());
                let spawned = thread::Builder::new().name(format!("moi-{name}")).spawn(move || {
                    let outcome = jobs::run(&core, &work);
                    let _ = done.send(Event::Done(name, outcome));
                });
                if let Err(e) = spawned {
                    self.finish(
                        index,
                        Outcome { status: "failed".into(), message: format!("could not start: {e}"), duration_ms: 0 },
                    );
                }
            }
            // a job that does not come back: said once, and at twice its limit the service gives up so
            // that systemd starts a fresh one (a thread cannot be stopped; a process can)
            for late in self.overdue() {
                let minutes = |d: Duration| d.as_secs() / 60;
                if late.stuck {
                    log.error(
                        &format!(
                            "{} has been running for {} minutes (limit {}): restarting the service",
                            late.job,
                            minutes(late.running_for),
                            minutes(late.limit)
                        ),
                        &[("job", &late.job)],
                    );
                    return Err(Error::Usage(format!(
                        "the job {} is stuck: exiting so that systemd restarts moi",
                        late.job
                    )));
                }
                log.warn(
                    &format!(
                        "{} has been running for {} minutes (limit {}); at twice that the service restarts itself",
                        late.job,
                        minutes(late.running_for),
                        minutes(late.limit)
                    ),
                    &[("job", &late.job)],
                );
            }
            *shared.lock().unwrap_or_else(PoisonError::into_inner) = self.status();
            let _ = host.notify(&format!("WATCHDOG=1\nSTATUS={}", self.status_line()));
            // sleep until the next job is due, something happens, or the watchdog wants to hear from us
            let next = self.jobs.iter().filter(|j| !j.running).map(|j| j.next).min().unwrap_or(i64::MAX);
            let until_next = Duration::from_secs(u64::try_from(next.saturating_sub(now)).unwrap_or(0));
            let wait = until_next.min(watchdog.unwrap_or(MAX_SLEEP)).min(MAX_SLEEP);
            match inbox.recv_timeout(wait) {
                Ok(Event::Done(name, outcome)) => {
                    if matches!(outcome.status.as_str(), "failed") {
                        log.warn(&format!("{name} failed: {}", outcome.message), &[("job", &name)]);
                    }
                    // by name: a reload may have reordered the jobs, or removed this one
                    if let Some(index) = self.jobs.iter().position(|j| j.name == name) {
                        self.finish(index, outcome);
                    }
                    // on a thread of its own: a disk or an Incus that hangs must not stop this loop
                    self.screens.take("moi-screen", Arc::clone(&self.core), |core| core.screen());
                }
                Ok(Event::Docker(event)) => self.docker_event(&event),
                Ok(Event::DockerBack) => self.docker_back(),
                Ok(Event::File(path)) => self.file_changed(&path),
                Ok(Event::Trigger(name)) => {
                    self.trigger(&name);
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {}
                Err(mpsc::RecvTimeoutError::Disconnected) => return Ok(()),
            }
        }
    }
}

impl Daemon {
    /// Start the threads that watch the Docker engine and the file system.
    fn watchers(&self, events: &mpsc::Sender<Event>, log: &Logger) {
        let host = Arc::clone(&self.core.host);
        let docker = crate::docker::Docker::new(Arc::clone(&host));
        // the engine's event stream; when it ends (Docker restarted) it is picked up where it stopped
        {
            let (docker, events) = (docker.clone(), events.clone());
            let _ = vital("moi-docker-events", move || {
                let mut since = None;
                let mut connected_before = false;
                loop {
                    let types = ["container", "network", "volume", "service"].map(str::to_string).to_vec();
                    let filters = std::collections::BTreeMap::from([("type".to_string(), types)]);
                    if let Ok(stream) = docker.events(&filters, since, None) {
                        if connected_before && events.send(Event::DockerBack).is_err() {
                            return;
                        }
                        connected_before = true;
                        for event in stream.flatten() {
                            since = Some(event.time + 1);
                            if events.send(Event::Docker(event)).is_err() {
                                return;
                            }
                        }
                    }
                    // real time on purpose: this paces reconnecting, it is not something to simulate
                    thread::park_timeout(Duration::from_secs(5));
                }
            });
        }
        let dirs = watch::dirs(host.as_ref(), &self.core.config, &docker);
        match host.watch(&dirs) {
            Ok(mut watching) => {
                let events = events.clone();
                let _ = vital("moi-files", move || {
                    while let Ok(path) = watching.next() {
                        // a directory that appeared below a watched one is watched from now on
                        if host.symlink_metadata(&path).is_ok_and(|m| m.kind == host::FileKind::Dir) {
                            let _ = watching.add(&path);
                        }
                        if events.send(Event::File(path)).is_err() {
                            return;
                        }
                    }
                });
            }
            Err(e) => log.info(&format!("not watching files ({e}): changes are picked up by the daily snapshot"), &[]),
        }
    }
}

/// Serve one CLI connection: one JSON request line, one JSON answer line.
fn answer(conn: Box<dyn host::Conn>, shared: &Arc<Mutex<Value>>, events: &mpsc::Sender<Event>) {
    let mut reader = BufReader::new(conn);
    let mut line = String::new();
    if reader.get_mut().set_timeout(Some(Duration::from_secs(5))).is_err() || reader.read_line(&mut line).is_err() {
        return;
    }
    let request: Value = serde_json::from_str(&line).unwrap_or(Value::Null);
    let status = || shared.lock().unwrap_or_else(PoisonError::into_inner).clone();
    let response = match request["cmd"].as_str() {
        Some("status") => status(),
        Some("run") => {
            let name = request["job"].as_str().unwrap_or_default();
            let known = status()["jobs"].as_array().is_some_and(|jobs| jobs.iter().any(|j| j["name"] == name));
            if known && events.send(Event::Trigger(name.to_string())).is_ok() {
                json!({ "ok": true })
            } else {
                json!({ "ok": false, "error": format!("no such job: {name}") })
            }
        }
        _ => json!({ "ok": false, "error": "unknown request" }),
    };
    let _ = writeln!(reader.get_mut(), "{response}");
}

/// Ask the running daemon to run these jobs now: a command that changed what they judge (a name, a
/// monitor, Beszel, the house) has them judge it again, so that the screen and `moi status` never show
/// a problem that was put right. Nothing when no daemon runs.
pub fn judge_again(host: &dyn Host, jobs: &[&str]) {
    for job in jobs {
        let _ = ask(host, &json!({ "cmd": "run", "job": job }));
    }
}

/// Ask the running daemon something. `None` when no daemon answers.
pub fn ask(host: &dyn Host, request: &Value) -> Option<Value> {
    let mut conn = host.connect_unix(Path::new(SOCKET)).ok()?;
    conn.set_timeout(Some(Duration::from_secs(5))).ok()?;
    writeln!(conn, "{request}").ok()?;
    let mut line = String::new();
    BufReader::new(conn).read_line(&mut line).ok()?;
    serde_json::from_str(&line).ok()
}
