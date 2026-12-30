//! `moi update` (ARCHITECTURE.md § Distribution, moi updates itself): the newest release of moi, checked
//! against its `SHA256SUMS`, tried, and put in the place of the one that runs, with the daemon and the app
//! started again on it. If they are not well, the release before is put back, and with it `moi.db` as it was:
//! a release reads the database of the ones before it, never of one after. (The images of containers are
//! `moi updates`, `crate::updates`.)

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::{Config, Loaded};
use crate::error::Error;
use crate::host::{Cmd, Host};
use crate::net::Client;
use crate::state::StateDir;
use crate::talk::{self, Change, Place, Question};

/// Where releases come from; `MOI_RELEASES_URL` names another place, for a mirror and the tests.
const RELEASES: &str = "https://github.com/prabhask5/moi/releases";
/// The one that runs.
pub const RUNNING: &str = env!("CARGO_PKG_VERSION");
/// The key of the monitor each night's update reports to.
pub const MONITOR: &str = "moi:updates";
/// The units that run it each night.
pub const SERVICE_FILE: &str = "/etc/systemd/system/moi-update.service";
pub const TIMER_FILE: &str = "/etc/systemd/system/moi-update.timer";
const TIMER: &str = "moi-update.timer";
/// Set by the timer's unit: the update waits until nothing of moi's is at work. One a person asks for does
/// not. (Not an option of the command: a release that does not know it would refuse to run, and never
/// update.)
const WAIT: &str = "MOI_UPDATE_WAIT";
/// How often a waiting update looks again, and for how long: until before the timer's next run.
const LOOK_EVERY: Duration = Duration::from_secs(60);
const WAIT_AT_MOST: Duration = Duration::from_secs(20 * 3600);
/// How long the daemon and the app have to be well on a release.
const WELL_WITHIN: Duration = Duration::from_secs(90);
/// The daemon's jobs that must not be cut short; the checks and what is looked at every few minutes run again.
const NOT_CUT_SHORT: [&str; 7] = ["backup", "drill", "updates", "boot", "verify", "daily", "snapshot"];

/// How an update went.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Outcome {
    /// The one that runs is the newest.
    UpToDate,
    /// Nothing was done: what would be.
    Planned,
    /// Something was at work all the time; the next night tries again.
    Waiting,
    /// The new release runs.
    Updated,
    /// The new release was not well, or could not be tried, and the one before runs.
    PutBack,
    /// Nobody said which release is the newest: asked again the next night.
    Unknown,
    /// It could not be done; nothing was changed.
    Failed,
}

/// What the last update came to, kept beside `moi.db` (`update.json`): not in it, because the release that
/// writes this may no longer read the database of the one it installed.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Report {
    pub at: i64,
    pub from: String,
    /// The release asked for, or the newest.
    pub to: Option<String>,
    pub outcome: Outcome,
    /// In one line.
    pub message: String,
    /// The last release that was put back: the nights leave it alone, `moi update` tries it again.
    #[serde(default)]
    pub refused: Option<String>,
}

impl Report {
    pub fn ok(&self) -> bool {
        !matches!(self.outcome, Outcome::PutBack | Outcome::Failed)
    }
}

fn record(state: &StateDir) -> PathBuf {
    state.root().join("update.json")
}

/// The last update's report.
pub fn last(host: &dyn Host, state: &StateDir) -> Option<Report> {
    serde_json::from_str(&host.read_to_string(&record(state)).ok()?).ok()
}

fn keep_report(host: &dyn Host, state: &StateDir, report: &Report) {
    let text = serde_json::to_string_pretty(report).unwrap_or_default() + "\n";
    let _ = host.write(&record(state), text.as_bytes(), 0o600);
}

/// A version as its numbers; a pre-release comes before the release of the same numbers.
fn numbers(version: &str) -> Option<(u64, u64, u64, bool)> {
    let (numbers, pre) = version.split_once('-').map_or((version, false), |(n, _)| (n, true));
    let mut parts = numbers.split('.').map(|n| n.parse::<u64>().ok());
    let found = (parts.next()??, parts.next()??, parts.next()??, !pre);
    parts.next().is_none().then_some(found)
}

/// Whether `a` is a later release than `b`.
fn later(a: &str, b: &str) -> bool {
    matches!((numbers(a), numbers(b)), (Some(a), Some(b)) if a > b)
}

/// The version of a repository's newest release, from where `<releases>/latest` leads (`…/tag/v2.1.0`);
/// `None` where nobody said.
pub fn newest_of(host: &Arc<dyn Host>, releases: &str, timeout: Duration) -> Option<String> {
    let url = format!("{releases}/latest");
    let answer = Client::new(Arc::clone(host)).with_timeout(timeout).send("GET", &url, &[], None).ok()?;
    let to = answer.header("location")?;
    to.rsplit("/tag/v").next().filter(|v| v.starts_with(|c: char| c.is_ascii_digit())).map(str::to_string)
}

fn releases(host: &dyn Host) -> String {
    let named = host.env("MOI_RELEASES_URL").filter(|url| !url.trim().is_empty());
    named.unwrap_or_else(|| RELEASES.to_string()).trim_end_matches('/').to_string()
}

/// The release's notes, for people.
fn notes(version: &str) -> String {
    format!("{RELEASES}/tag/v{version}")
}

/// Where moi is, when it may put another release there: a package's file is the package manager's.
fn place(host: &dyn Host) -> Result<&'static str, String> {
    match crate::init::binary(host) {
        Ok("/usr/bin/moi") => Err(format!(
            "moi came as a package here, so its file is the package manager's and moi does not replace it: the newest package is at {RELEASES}/latest"
        )),
        Ok(path) => Ok(path),
        Err(e) => Err(e.to_string()),
    }
}

// ------------------------------------------------------------------------------------ every night

fn service_text(binary: &str) -> String {
    format!(
        "# Made by moi; removed by `moi update --auto off` and `moi uninstall`.
[Unit]
Description=moi update: the newest release of moi, or back to the one before if it is not well
After=network-online.target
Wants=network-online.target

[Service]
Type=oneshot
Environment={WAIT}=1
ExecStart={binary} update --yes
"
    )
}

/// The same hour as devbox's own update.
const TIMER_TEXT: &str = "# Made by moi; removed by `moi update --auto off` and `moi uninstall`.
[Unit]
Description=moi update, daily

[Timer]
OnCalendar=*-*-* 04:00:00
RandomizedDelaySec=1h
Persistent=true

[Install]
WantedBy=timers.target
";

fn systemctl(host: &dyn Host, args: &[&str]) -> Result<(), String> {
    let line = format!("systemctl {}", args.join(" "));
    match host.run(&Cmd::new("systemctl").args(args.iter().copied()).timeout(Duration::from_secs(180))) {
        Ok(out) if out.success() => Ok(()),
        Ok(out) => {
            Err(format!("`{line}` did not work: {}", out.stderr_str().trim().lines().next().unwrap_or_default()))
        }
        Err(e) => Err(format!("`{line}` could not run: {e}")),
    }
}

/// Whether moi updates itself each night, on this server as it is.
pub fn nightly(host: &dyn Host, config: &Config) -> bool {
    config.updates.moi && host.exists(Path::new(TIMER_FILE))
}

/// The timer is as `moi.toml` has it: there and on, or gone. The daemon calls it as it starts, and
/// `--auto` after it changed the setting. A package's moi is left to the package manager.
///
/// # Errors
/// What systemd said, or why a unit could not be written.
pub fn keep(host: &dyn Host, config: &Config, why: &str) -> Result<(), String> {
    if !config.updates.moi {
        remove(host, why);
        return Ok(());
    }
    let Ok(binary) = place(host) else { return Ok(()) };
    let new = !host.exists(Path::new(TIMER_FILE));
    let mut wrote = false;
    for (path, text) in [(SERVICE_FILE, service_text(binary)), (TIMER_FILE, TIMER_TEXT.to_string())] {
        if host.read_to_string(Path::new(path)).ok().as_deref() != Some(text.as_str()) {
            host.write(Path::new(path), text.as_bytes(), 0o644).map_err(|e| format!("cannot write {path}: {e}"))?;
            wrote = true;
        }
    }
    if wrote {
        systemctl(host, &["daemon-reload"])?;
        systemctl(host, &["enable", "--now", TIMER])?;
    }
    if new {
        talk::changed(
            host,
            Change::new(Place::Server, format!("moi's own updates ({TIMER})"), why)
                .before("installed by hand")
                .after("installed each night between 04:00 and 05:00, and taken back if the new release is not well")
                .undo("`moi update --auto off`"),
        );
    }
    Ok(())
}

/// The timer and its service, gone. Whether they were there.
pub fn remove(host: &dyn Host, why: &str) -> bool {
    if !host.exists(Path::new(TIMER_FILE)) && !host.exists(Path::new(SERVICE_FILE)) {
        return false;
    }
    let _ = systemctl(host, &["disable", "--now", TIMER]);
    for file in [TIMER_FILE, SERVICE_FILE] {
        let _ = host.remove_file(Path::new(file));
    }
    let _ = systemctl(host, &["daemon-reload"]);
    talk::changed(
        host,
        Change::new(Place::Server, format!("moi's own updates ({TIMER})"), why)
            .before("installed each night between 04:00 and 05:00")
            .after("installed when you ask (`moi update`)")
            .undo("`moi update --auto on`"),
    );
    true
}

/// `moi update --auto on|off`: the setting, and the timer with it.
///
/// # Errors
/// Why it could not be changed.
pub fn auto(host: &dyn Host, loaded: &Loaded, on: bool) -> Result<String, Error> {
    if on {
        place(host).map_err(|why| Error::Usage(format!("{why}. Nothing was changed")))?;
    }
    if loaded.config.updates.moi != on {
        crate::init::edit::apply(host, &loaded.paths, |text| {
            crate::init::edit::set(text, "updates", "moi", if on { "true" } else { "false" })
        })?;
    } else if on == host.exists(Path::new(TIMER_FILE)) {
        let is = if on { "updates itself each night" } else { "is updated only when you ask" };
        return Ok(format!("moi {is} already: nothing was changed."));
    }
    let mut config = loaded.config.clone();
    config.updates.moi = on;
    keep(host, &config, &format!("you asked for it (`moi update --auto {}`)", if on { "on" } else { "off" }))
        .map_err(Error::Usage)?;
    Ok(if on { "moi updates itself each night." } else { "moi is updated only when you ask: `moi update`." }.into())
}

// ------------------------------------------------------------------------------------ one update

/// What `moi update` was asked.
#[derive(Debug, Clone, Default)]
pub struct Ask {
    /// This release instead of the newest, also an older one.
    pub release: Option<String>,
    pub dry_run: bool,
    pub yes: bool,
}

/// Why now is no moment to start moi again.
fn at_work(host: &dyn Host, state: &StateDir) -> Option<String> {
    let status = crate::daemon::ask(host, &serde_json::json!({ "cmd": "status" }));
    let jobs = status.as_ref().and_then(|s| s["jobs"].as_array()).cloned().unwrap_or_default();
    let running = jobs.iter().filter(|j| j["running"] == true).filter_map(|j| j["name"].as_str());
    if let Some(job) = running.into_iter().find(|j| NOT_CUT_SHORT.contains(j)) {
        return Some(format!("the daemon's job {job} runs"));
    }
    let db = state.open_db(host).ok()?;
    if crate::restore::verify::settling(host, &db).is_some() {
        return Some("the server is still starting".into());
    }
    let jobs = crate::mcp::store::Store::new(&db).running().unwrap_or_default();
    (!jobs.is_empty()).then(|| "a command of a chat's runs".into())
}

/// Nothing else of moi's changes the server while this is held.
struct Quiet {
    _change: Option<crate::mcp::lock::Held>,
    _others: Vec<Box<dyn std::any::Any + Send>>,
}

fn quiet(host: &dyn Host, state: &StateDir) -> Result<Quiet, String> {
    if let Some(why) = at_work(host, state) {
        return Err(why);
    }
    let change = crate::mcp::lock::take_for_job(host, "moi update").map_err(|e| e.to_string())?;
    let mut others = Vec::new();
    for (lock, what) in
        [(crate::backup::run::LOCK, "a backup runs"), (crate::updates::LOCK, "an update of your containers runs")]
    {
        match host.lock(Path::new(lock)) {
            Ok(Some(held)) => others.push(held),
            Ok(None) => return Err(what.into()),
            // where the lock cannot be made there is nothing to wait for
            Err(_) => {}
        }
    }
    Ok(Quiet { _change: change, _others: others })
}

/// Update moi, or say why not. Everything but a dry run is kept as the last update, and told to the monitor.
///
/// # Errors
/// When it was not done: what was asked for could not be, or was put back.
pub fn run(host: &Arc<dyn Host>, loaded: &Loaded, ask: &Ask) -> Result<Report, Error> {
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let nightly = host.env(WAIT).is_some_and(|v| !v.is_empty());
    let refused = last(host.as_ref(), &state).and_then(|r| r.refused);
    let mut report = Report {
        at: 0,
        from: RUNNING.into(),
        to: None,
        outcome: Outcome::Failed,
        message: String::new(),
        refused: refused.clone(),
    };
    let went = go(host, loaded, &state, ask, nightly, &mut report);
    let declined = matches!(went, Ok(false));
    if let Err(why) = went {
        report.message = why;
    }
    report.at = crate::host::unix_seconds(host.now());
    if !ask.dry_run && !declined && (nightly || report.outcome != Outcome::Failed) {
        keep_report(host.as_ref(), &state, &report);
        tell(host, loaded, &report);
    }
    Ok(report)
}

/// `Ok(false)`: the user said no.
fn go(
    host: &Arc<dyn Host>,
    loaded: &Loaded,
    state: &StateDir,
    ask: &Ask,
    nightly: bool,
    report: &mut Report,
) -> Result<bool, String> {
    let binary = place(host.as_ref())?;
    let from = releases(host.as_ref());
    let to = match &ask.release {
        Some(named) => {
            let version = named.trim_start_matches('v');
            if numbers(version).is_none() {
                return Err(format!("{named} is not a release of moi, such as 2.1.0. Nothing was changed"));
            }
            version.to_string()
        }
        None => match newest_of(host, &from, Duration::from_secs(20)).filter(|v| numbers(v).is_some()) {
            Some(version) => version,
            None => {
                report.outcome = Outcome::Unknown;
                return Err(format!(
                    "which release of moi is the newest could not be found out ({from}/latest did not say). Nothing was changed"
                ));
            }
        },
    };
    report.to = Some(to.clone());
    if to == RUNNING || (ask.release.is_none() && !later(&to, RUNNING)) {
        report.outcome = Outcome::UpToDate;
        report.message = format!("moi {RUNNING} is the newest release");
        if to == RUNNING && ask.release.is_some() {
            report.message = format!("moi {RUNNING} runs already");
        }
        if !ask.dry_run {
            sweep(host.as_ref(), state);
        }
        return Ok(true);
    }
    if nightly && report.refused.as_deref() == Some(to.as_str()) {
        report.outcome = Outcome::UpToDate;
        report.message = format!(
            "moi {to} was put back before, so the nights leave it alone: `moi update` tries it again; {RUNNING} runs"
        );
        return Ok(true);
    }
    if ask.dry_run {
        report.outcome = Outcome::Planned;
        report.message = format!(
            "moi {RUNNING} would be updated to {to} ({}): downloaded, checked against its SHA256SUMS, put at {binary}, and the daemon and the app started again on it; if they are not well, {RUNNING} comes back with moi.db as it was",
            notes(&to)
        );
        return Ok(true);
    }
    if !nightly && !ask.yes {
        let newer = later(&to, RUNNING);
        let question = Question::yes_no(
            if newer { "Update moi" } else { "Go back to the release you named" },
            format!("Install moi {to}?"),
            format!("moi {RUNNING} goes on"),
        )
        .now(format!("moi {RUNNING} runs here; what {to} is: {}", notes(&to)))
        .yes("moi downloads and checks it, then starts again on it: the daemon, the app and the connector are away for some seconds, your apps are not. If it is not well, the release before comes back by itself")
        .undo(format!("`moi update --release {RUNNING}`; a release that cannot read what a later one kept is put back, and this says so"));
        match talk::ask_yes_no(host.as_ref(), &question, true) {
            Some(true) => {}
            Some(false) => {
                report.outcome = Outcome::Planned;
                report.message = format!("moi {RUNNING} goes on: nothing was changed");
                return Ok(false);
            }
            None => {
                return Err("nothing was changed: `moi update` at a terminal asks first, or `moi update --yes`".into());
            }
        }
    }
    let staged = Path::new(crate::pinned::DIR).join(format!("moi-{to}")).join("moi");
    // a night has the time to try a download again; a person sees that it failed
    let mut tries = if nightly { 3 } else { 1 };
    let got = loop {
        tries -= 1;
        match download(host, &from, &to, &staged) {
            Err(_) if tries > 0 => host.sleep(LOOK_EVERY),
            got => break got,
        }
    };
    let result = got.and_then(|()| tried(host.as_ref(), loaded, &to, &staged)).and_then(|()| {
        let _quiet = match settled(host, state, nightly) {
            Ok(quiet) => quiet,
            Err(why) if nightly => {
                report.outcome = Outcome::Waiting;
                report.message = format!("moi {to} waits until nothing of moi's is at work ({why}); {RUNNING} runs");
                return Ok(());
            }
            Err(why) => {
                return Err(format!("not now: {why}. Nothing was changed; run `moi update` again when it is done"));
            }
        };
        match swap(host, loaded, state, binary, &to, &staged) {
            Ok(()) => {
                report.outcome = Outcome::Updated;
                report.message = format!("moi updated from {RUNNING} to {to}");
                report.refused = None;
                Ok(())
            }
            Err(Swap::PutBack(why)) => {
                report.outcome = Outcome::PutBack;
                report.message = format!("moi {to} was put back, and {RUNNING} runs again: {why}");
                report.refused = Some(to.clone());
                Ok(())
            }
            Err(Swap::Broken(why)) => {
                report.outcome = Outcome::PutBack;
                report.message = why;
                report.refused = Some(to.clone());
                Ok(())
            }
        }
    });
    let _ = host.remove_file(&staged);
    if let Some(dir) = staged.parent() {
        let _ = host.remove_dir(dir);
    }
    result.map(|()| true)
}

/// Where the copy of moi.db is that an update keeps until it is well.
fn copy_of(state: &StateDir) -> PathBuf {
    state.root().join("moi.db.before-update")
}

/// What an update left that was cut off, by a power cut say, once a later look finds the newest one running:
/// the program it had fetched and its copy of moi.db. Never while one is at work, and never the copy that the
/// last report sent somebody to.
fn sweep(host: &dyn Host, state: &StateDir) {
    let Ok(_quiet) = quiet(host, state) else { return };
    let dir = Path::new(crate::pinned::DIR);
    for name in host.read_dir(dir).unwrap_or_default() {
        if name.strip_prefix("moi-").is_some_and(|version| numbers(version).is_some()) {
            let _ = host.remove_file(&dir.join(&name).join("moi"));
            let _ = host.remove_dir(&dir.join(&name));
        }
    }
    let copy = copy_of(state);
    let told = last(host, state).is_some_and(|r| r.message.contains(&copy.display().to_string()));
    if !told && host.exists(&copy) {
        let _ = host.remove_file(&copy);
    }
}

/// The moment nothing of moi's is at work, with everything held that could begin. A night's update waits for
/// it until before the next night.
fn settled(host: &Arc<dyn Host>, state: &StateDir, nightly: bool) -> Result<Quiet, String> {
    let began = host.monotonic();
    loop {
        match quiet(host.as_ref(), state) {
            Err(_) if nightly && host.monotonic().saturating_sub(began) < WAIT_AT_MOST => host.sleep(LOOK_EVERY),
            answer => return answer,
        }
    }
}

/// The release's program for this machine, checked, at `staged`.
fn download(host: &Arc<dyn Host>, from: &str, to: &str, staged: &Path) -> Result<(), String> {
    let machine = host.run(&Cmd::new("uname").arg("-m")).ok().filter(crate::host::CmdOutput::success);
    let cpu = match machine.map(|o| o.stdout_str().trim().to_string()).unwrap_or_default().as_str() {
        "x86_64" | "amd64" => "x86_64",
        "aarch64" | "arm64" => "aarch64",
        other => return Err(format!("there is no build of moi for this CPU ({other}). Nothing was changed")),
    };
    let name = format!("moi-{to}-{cpu}-unknown-linux-musl");
    let base = format!("{from}/download/v{to}");
    let mut sums = Vec::new();
    let status = Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(60))
        .download(&format!("{base}/SHA256SUMS"), &mut sums)
        .map_err(|e| format!("the checksums of moi {to} cannot be downloaded: {e}. Nothing was changed"))?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "there is no release {to} of moi ({base}/SHA256SUMS answered HTTP {status}). Nothing was changed"
        ));
    }
    let sums = String::from_utf8_lossy(&sums).into_owned();
    let file = format!("{name}.tar.gz");
    let sum = sums.lines().find_map(|line| {
        let (sum, of) = line.split_once(char::is_whitespace)?;
        (of.trim().trim_start_matches('*') == file).then(|| sum.to_ascii_lowercase())
    });
    let Some(sum) = sum else {
        return Err(format!("the SHA256SUMS of moi {to} do not list {file}. Nothing was changed"));
    };
    crate::pinned::fetch(host, &format!("{base}/{file}"), &sum, Some(&format!("{name}/moi")), staged)
        .map_err(|why| format!("moi {to} was not installed: {why}. Nothing was changed"))
}

/// Before anything of the server is touched: the program runs on this machine, is the release it is said to
/// be, and reads this server's configuration.
fn tried(host: &dyn Host, loaded: &Loaded, to: &str, staged: &Path) -> Result<(), String> {
    let program = staged.display().to_string();
    let run = |args: &[&str]| {
        host.run(&Cmd::new(program.as_str()).args(args.iter().copied()).timeout(Duration::from_secs(60)))
            .map_err(|e| format!("moi {to} does not run on this server: {e}. Nothing was changed"))
    };
    let said = run(&["--version"])?.stdout_str().trim().to_string();
    if said.split(' ').nth(1) != Some(to) {
        return Err(format!("the release {to} says it is `{said}`. Nothing was changed"));
    }
    let (config, secrets) = (loaded.paths.config.display().to_string(), loaded.paths.secrets.display().to_string());
    let checked = run(&["--config", &config, "--secrets", &secrets, "config", "check"])?;
    if checked.status == 2 {
        let why = checked.stderr_str().trim().lines().next().unwrap_or("it did not say why").to_string();
        return Err(format!("moi {to} does not take this server's configuration: {why}. Nothing was changed"));
    }
    Ok(())
}

enum Swap {
    /// The release before runs again.
    PutBack(String),
    /// Neither runs.
    Broken(String),
}

/// `to` in the place of the one that runs, with the daemon and the app on it; or everything as it was.
fn swap(
    host: &Arc<dyn Host>,
    loaded: &Loaded,
    state: &StateDir,
    binary: &str,
    to: &str,
    staged: &Path,
) -> Result<(), Swap> {
    let h = host.as_ref();
    let binary = Path::new(binary);
    let active =
        |unit: &str| h.run(&Cmd::new("systemctl").args(["is-active", "--quiet", unit])).is_ok_and(|o| o.success());
    let daemon = active("moi.service");
    // what was not well before is not this update's to answer for
    let app = daemon && loaded.config.app.enabled && app_runs(host, loaded);
    let (db, copy) = (state.db(), copy_of(state));
    let not_begun = |why: String| Swap::PutBack(format!("{why}; nothing of it was installed"));
    let old = h.read(binary).map_err(|e| not_begun(format!("cannot read {}: {e}", binary.display())))?;
    let new = h.read(staged).map_err(|e| not_begun(format!("cannot read {}: {e}", staged.display())))?;
    if daemon && let Err(why) = systemctl(h, &["stop", "moi.service"]) {
        let _ = systemctl(h, &["start", "moi.service"]);
        return Err(not_begun(why));
    }
    // copied with nobody writing it, and whole: what a write-ahead log still held is in it
    let kept = h.exists(&db)
        && match crate::state::db::copy(h, &db, &copy) {
            Ok(()) => true,
            Err(e) => {
                if daemon {
                    let _ = systemctl(h, &["start", "moi.service"]);
                }
                return Err(not_begun(format!("moi.db could not be copied: {e}")));
            }
        };
    let began = crate::host::unix_seconds(h.now());
    let went = h.write(binary, &new, 0o755).map_err(|e| format!("cannot write {}: {e}", binary.display()));
    let result = match went.and_then(|()| {
        if daemon {
            systemctl(h, &["start", "moi.service"])?;
            well(host, loaded, to, app)?;
        }
        Ok(())
    }) {
        Ok(()) => Ok(()),
        Err(why) => {
            let why = if daemon { with_the_journal(h, why, began) } else { why };
            let _ = systemctl(h, &["stop", "moi.service"]);
            let back = h.write(binary, &old, 0o755).map_err(|e| format!("cannot write {}: {e}", binary.display()));
            let back = back.and_then(|()| {
                if !kept {
                    return Ok(());
                }
                let bytes = h.read(&copy).map_err(|e| format!("cannot read {}: {e}", copy.display()))?;
                for log in ["moi.db-wal", "moi.db-shm"] {
                    let _ = h.remove_file(&state.root().join(log));
                }
                h.write(&db, &bytes, 0o600).map_err(|e| format!("cannot write {}: {e}", db.display()))
            });
            // a unit that failed too often is not started again until it is told to forget it
            let _ = systemctl(h, &["reset-failed", "moi.service"]);
            // the app runs the program that was just replaced, whichever it is, and the daemon cannot tell: by
            // its own records nothing changed
            let again = back.and_then(|()| {
                if daemon {
                    systemctl(h, &["start", "moi.service"])?;
                    systemctl(h, &["try-restart", crate::init::app::UNIT, crate::init::app::SHELL])?;
                    well(host, loaded, RUNNING, app)?;
                }
                Ok(())
            });
            match again {
                Ok(()) => Err(Swap::PutBack(why)),
                Err(again) => {
                    return Err(Swap::Broken(format!(
                        "moi {to} was not well ({why}), and {RUNNING}, put back, is not either: {again}. moi.db as it was is {}: `journalctl -u moi.service` says more",
                        copy.display()
                    )));
                }
            }
        }
    };
    let _ = h.remove_file(&copy);
    result
}

/// The daemon says it is `version`; the app, where there is one, runs from the same file and answers.
fn well(host: &Arc<dyn Host>, loaded: &Loaded, version: &str, app: bool) -> Result<(), String> {
    let began = host.monotonic();
    let task = crate::ui::current()
        .task(&format!("waiting for moi {version} to be well…"))
        .explain("the daemon answers, and the app and the connector with it")
        .expect(Duration::from_secs(8));
    loop {
        let why = match crate::daemon::ask(host.as_ref(), &serde_json::json!({ "cmd": "status" })) {
            None => "its daemon does not answer",
            Some(status) if status["version"] != version => "its daemon says it is another release",
            Some(_) if app && !app_runs(host, loaded) => "the app does not answer",
            Some(_) => {
                task.end(true, "");
                return Ok(());
            }
        };
        if host.monotonic().saturating_sub(began) >= WELL_WITHIN {
            task.end(false, why);
            return Err(format!("{why} within {} seconds", WELL_WITHIN.as_secs()));
        }
        host.sleep(Duration::from_secs(1));
    }
}

/// moi-app was started from the file that is there now (the daemon starts it again on a new release), and
/// answers.
fn app_runs(host: &Arc<dyn Host>, loaded: &Loaded) -> bool {
    let shown = host.run(&Cmd::new("systemctl").args(["show", "-p", "MainPID", "--value", crate::init::app::UNIT]));
    let pid = shown.map(|o| o.stdout_str().trim().to_string()).unwrap_or_default();
    let file = host.read_link(&Path::new("/proc").join(&pid).join("exe"));
    if pid.is_empty() || pid == "0" || file.map_or(true, |f| f.to_string_lossy().ends_with(" (deleted)")) {
        return false;
    }
    let url = format!("http://{}/health", loaded.config.app.listen);
    let client = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(5));
    client.send("GET", &url, &[], None).is_ok_and(|a| a.is_success())
}

/// `why`, with the last thing the daemon said since `began`, where it said something.
fn with_the_journal(host: &dyn Host, why: String, began: i64) -> String {
    let since = format!("@{began}");
    let asked = ["-u", "moi.service", "-t", "moi", "--since", &since, "-n", "1", "-o", "cat", "--no-pager", "-q"];
    let said = host.run(&Cmd::new("journalctl").args(asked)).map(|o| o.stdout_str().trim().to_string());
    match said.unwrap_or_default().as_str() {
        "" => why,
        line => format!("{why}; the last it said is `{line}`"),
    }
}

// ------------------------------------------------------------------------------------ who is told

/// Tell the monitor how it went. The release that is there now does it: only that one reads `moi.db`.
fn tell(host: &Arc<dyn Host>, loaded: &Loaded, report: &Report) {
    if report.outcome != Outcome::Updated {
        return push(host, loaded);
    }
    let Ok(binary) = place(host.as_ref()) else { return };
    let (config, secrets) = (loaded.paths.config.display().to_string(), loaded.paths.secrets.display().to_string());
    let _ = host.run(
        &Cmd::new(binary)
            .args(["--config", &config, "--secrets", &secrets, "update", "--report"])
            .timeout(Duration::from_secs(120)),
    );
}

/// `moi update --report`: the last update's report, to the monitor "Moi Updates".
pub fn push(host: &Arc<dyn Host>, loaded: &Loaded) {
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let Some(report) = last(host.as_ref(), &state) else { return };
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let status = if report.ok() { "up" } else { "down" };
    let _ = crate::monitors::push(host, &loaded.config, &db, MONITOR, status, &report.message);
}

/// What waits for the user: a release that was put back, until a later one is in.
pub fn waiting(host: &dyn Host, state: &StateDir) -> Option<(String, String)> {
    let refused = last(host, state)?.refused.filter(|v| later(v, RUNNING))?;
    Some((format!("moi {refused} was put back and {RUNNING} runs: try it again with"), "moi update".into()))
}
