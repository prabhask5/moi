//! devbox (ARCHITECTURE.md § devbox): moi embeds devbox's library `devbox-core` and offers its host
//! commands as `moi devbox …`, run through moi's own [`Host`], firewall and records — and observes
//! devbox like any other workload (the submodules).
//!
//! Everything devbox prints here is rendered by `devbox_core::render`, so `moi devbox` says what
//! `devbox` says, byte for byte. What moi adds is around it: the system access, the prompts, the
//! firewall rules in moi's own rules file, the monitors, and the records afterwards.

pub mod records;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::firewall::file::DEVBOX;
use crate::firewall::ports::{Port, Ports, Proto};
use crate::state::db::Db;
pub use devbox_core::commands::Done;
use devbox_core::commands::{self, Failed, Front, Shown, UpExtras, UpFlags, UpdateExtras};
use devbox_core::firewall::{self as dfw, Change, Manager, Rule};
use devbox_core::render;
use devbox_core::setup::{self, DownOptions, Paths, StatusOptions, UpOptions, Yes};
use devbox_core::system::{self as dsys, System};

use crate::config::Config;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::house::Gateway;
use crate::state::StateDir;
use crate::talk::Question;

/// What DevRex and devbox's editor are called among moi's names.
pub fn app(which: Gateway) -> &'static str {
    match which {
        Gateway::Dev => "DevRex",
        Gateway::Code => "devbox",
    }
}

/// Where devbox keeps its host configuration.
pub const CONFIG: &str = "/etc/devbox/devbox.toml";

/// The server's time zone ([`crate::daemon::zone::load`]: devbox's reader), for what devbox's types
/// say with a time (when it sleeps).
pub fn zone(host: &dyn crate::host::Host) -> devbox_core::zone::Zone {
    crate::daemon::zone::load(host)
}

/// Whether the devbox integration is on: `[devbox] enabled`, or by itself where devbox is set up.
pub fn enabled(host: &dyn Host, config: &Config) -> bool {
    config.devbox.enabled.unwrap_or_else(|| host.exists(Path::new(CONFIG)))
}

/// devbox's host configuration, when the integration is on and the file reads.
pub fn host_config(host: &dyn Host, config: &Config) -> Option<toml::Table> {
    if !enabled(host, config) {
        return None;
    }
    host.read_to_string(Path::new(CONFIG)).ok()?.parse().ok()
}

/// devbox reports its updates to the address `devbox.toml` holds (`[monitor] updates_url`), written
/// at `moi devbox up`. Where moi gave it and Uptime Kuma is at another address now (its container
/// was made again, or it got its port on the server), the report goes nowhere: what to say, and
/// the command that gives devbox the address of now.
pub fn reports_elsewhere(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<(String, String)> {
    let found = host_config(host.as_ref(), config)?;
    let held = found.get("monitor")?.get("updates_url")?.as_str()?;
    let now = crate::monitors::bound_push_url(host, config, db, crate::monitors::DEVBOX_UPDATES)?;
    // the same monitor at another address; another monitor is one the user named
    let (at, token) = held.rsplit_once("/api/push/")?;
    let (at_now, token_now) = now.rsplit_once("/api/push/")?;
    (token == token_now && at != at_now).then(|| {
        (
            format!(
                "devbox reports its updates to {at}, where Uptime Kuma no longer answers (it is at {at_now}): devbox gets the address it has now with"
            ),
            "moi devbox up".to_string(),
        )
    })
}

/// Whether devbox's VM is awake, from [`sleeps`]: what Incus says, as `devbox status` asks it, which
/// never wakes the VM (ARCHITECTURE.md § The whole). `None` without devbox, `Some(None)` when Incus
/// says neither.
pub fn awake(host: &Arc<dyn Host>, config: &Config, _db: &Db) -> Option<Option<bool>> {
    Some(match sleeps(host, config)? {
        Vm::Awake => Some(true),
        Vm::Asleep { .. } => Some(false),
        Vm::Other(_) => None,
    })
}

/// How the VM is, as `devbox status` says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Vm {
    /// It sleeps: stopped, with its memory saved or not.
    Asleep { memory_saved: bool },
    /// It runs.
    Awake,
    /// Anything else Incus says (`Frozen`, `Error`, a VM that is missing), or why Incus could not be
    /// asked: the words of the answer.
    Other(String),
}

/// Whether the VM sleeps: the instance as Incus has it, asked through devbox's own client exactly as
/// `devbox status` asks it (`devbox_core::incus::Incus::instance`), so that moi and devbox cannot
/// disagree (docs/sources.md). Incus answers from what it knows and wakes no VM. `None` without devbox.
pub fn sleeps(host: &Arc<dyn Host>, config: &Config) -> Option<Vm> {
    let found = host_config(host.as_ref(), config)?;
    let name = found.get("instance").and_then(toml::Value::as_str).unwrap_or("devbox");
    let paths = Paths::default();
    let asked = devbox_core::incus::Incus::new(&DevboxHost(host.as_ref()), &paths.incus_socket).instance(name);
    Some(match asked {
        Ok(Some(instance)) => match instance.status.as_str() {
            "Stopped" => Vm::Asleep { memory_saved: instance.stateful },
            "Running" => Vm::Awake,
            other => Vm::Other(format!("Incus says the VM {name} is {}", other.to_lowercase())),
        },
        Ok(None) => Vm::Other(format!("Incus has no VM {name}")),
        Err(e) => Vm::Other(format!("Incus could not be asked ({e})")),
    })
}

/// Where DevRex and the editor are on this server (`dev.json`, which `moi devbox up` writes): `None`
/// without devbox, and where devbox has not said it yet.
pub fn places(host: &dyn Host, config: &Config) -> Option<setup::passcode::DevRex> {
    host_config(host, config)?;
    let system = DevboxHost(host);
    setup::passcode::devrex(&system, &Paths::from_env(&system))
}

/// Where devbox's gateway says how it is, at DevRex's address: asleep counts as healthy there.
pub fn health_url(host: &dyn Host, config: &Config) -> Option<String> {
    Some(format!("https://{}{DEV_HEALTH}", places(host, config)?.host))
}

/// DevRex's health address, and the one the gateway has at every name.
const DEV_HEALTH: &str = "/api/v1/health";
const HEALTH: &str = "/__devbox/health";

/// What of DevRex's public name is open to everybody, with no sign-in of Cloudflare's in front: its
/// API, which has a sign-in of its own (an app on a phone calls it, and
/// cannot sign in at Cloudflare), and the demo, which holds nothing of the user's.
pub const OPEN: &str = "/api /demo";

/// Whether a public name of moi's leads to devbox's gateway: a port of the server itself, the one the
/// gateway listens on.
pub fn is_gateways(entry: &crate::routes::Entry, port: Option<u16>) -> bool {
    entry.public && entry.container.is_empty() && port == Some(entry.port())
}

/// How long the gateway has to say how it is: it listens on this host and answers from what it knows.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// What devbox's gateway says is wrong, in its own stable sentences (a storage pool that is nearly
/// full among them), for the screen and `moi status`. Asked where the gateway listens on this host,
/// with a time limit; the gateway wakes no VM for it. `None` without devbox and when the gateway
/// gives no answer, which is the "Devbox" monitor's to report.
pub fn problems(host: &Arc<dyn Host>, config: &Config) -> Option<Vec<String>> {
    let health = health(host, config)?;
    Some(health["problems"].as_array()?.iter().filter_map(|p| p.as_str().map(str::to_string)).collect())
}

/// The VM's own disk in devbox's words (`devbox_core::sessions::disk_line`): used of its size and what
/// is free, from 85% with what to do; from the gateway's status, which the VM keeps it in. `None`
/// where the gateway does not answer or the VM has not said yet. This is how moi says that the
/// VM's disk is full.
pub fn vm_disk(host: &Arc<dyn Host>, config: &Config) -> Option<String> {
    let status = gateway_json(host, config, "/__devbox/status")?;
    let disk = &status["vmDisk"];
    Some(devbox_core::sessions::disk_line(disk["total"].as_u64()?, disk["free"].as_u64()?))
}

/// The newest release of devbox, as GitHub last said, and when it was asked.
const NEWEST: &str = "devbox.newest";
/// How long that answer stands.
const NEWEST_FOR: i64 = 6 * 3600;

/// The newest release of devbox (`1.16.0`) and since when moi knows it, asked at most every six hours;
/// `None` where GitHub did not say.
fn newest(host: &Arc<dyn Host>, db: &Db) -> Option<(String, i64)> {
    let now = crate::host::unix_seconds(host.now());
    let kept: serde_json::Value = db.setting(NEWEST).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
    let of = |v: &serde_json::Value| Some((v["version"].as_str()?.to_string(), v["since"].as_i64()?));
    if kept["at"].as_i64().is_some_and(|at| (0..NEWEST_FOR).contains(&(now - at))) {
        return of(&kept);
    }
    let releases = format!("https://github.com/{}/releases", devbox_core::setup::update::REPOSITORY);
    let version = crate::update::newest_of(host, &releases, HEALTH_TIMEOUT);
    let version = version.or_else(|| of(&kept).map(|(v, _)| v));
    let same = version.is_some() && version.as_deref() == kept["version"].as_str();
    let since = if same { kept["since"].as_i64().unwrap_or(now) } else { now };
    let new = serde_json::json!({ "at": now, "version": version, "since": since });
    db.set_setting(NEWEST, &new.to_string());
    of(&new)
}

/// The devbox as the app's page has it: how it is and since when, its release and a newer one, its
/// memory and disk, its names. It is asked of the gateway and of Incus, and wakes no VM.
pub fn for_app(host: &Arc<dyn Host>, config: &Config, db: &Db) -> serde_json::Value {
    let system = DevboxHost(host.as_ref());
    let paths = Paths::default();
    let found = host_config(host.as_ref(), config).unwrap_or_default();
    let name = found.get("instance").and_then(toml::Value::as_str).unwrap_or("devbox").to_string();
    let vm = sleeps(host, config);
    let gateway = gateway_json(host, config, "/__devbox/status").unwrap_or_default();
    let version = devbox_core::setup::update::installed(&system, &Paths::from_env(&system))
        .map(|v| v.trim_start_matches('v').to_string());
    let waking = gateway["state"] == "waking" || waking(None);
    let state = match &vm {
        _ if waking && vm != Some(Vm::Awake) => "waking",
        Some(Vm::Awake) => "awake",
        Some(Vm::Asleep { .. }) => "asleep",
        _ => "down",
    };
    let millis = |v: &serde_json::Value| v.as_i64().map(|ms| ms / 1000);
    let since = match state {
        "asleep" => millis(&gateway["lastStop"]["at"]),
        "awake" => millis(&gateway["wake"]["endedAt"]).or_else(|| millis(&gateway["wake"]["at"])),
        _ => None,
    };
    let incus = devbox_core::incus::Incus::new(&system, &paths.incus_socket);
    let size = |key: &str| -> Option<u64> {
        let instance = incus.instance(&name).ok()??;
        let text = if key == "disk" {
            instance.expanded_devices.get("root")?.get("size")?.clone()
        } else {
            instance.expanded_config.get("limits.memory")?.clone()
        };
        text.parse::<crate::config::Size>().ok().map(crate::config::Size::bytes)
    };
    let used = (state == "awake")
        .then(|| {
            let out = host
                .run(
                    &Cmd::new("incus")
                        .args(["query", &format!("/1.0/instances/{name}/state")])
                        .timeout(Duration::from_secs(5)),
                )
                .ok()
                .filter(host::CmdOutput::success)?;
            serde_json::from_slice::<serde_json::Value>(&out.stdout).ok()?["memory"]["usage"].as_u64()
        })
        .flatten();
    let disk = &gateway["vmDisk"];
    let disk = disk["total"].as_u64().zip(disk["free"].as_u64()).map(|(t, f)| (t.saturating_sub(f), t));
    let newer = newest(host, db).filter(|(v, _)| {
        version.as_deref().is_some_and(|have| {
            let parts = |t: &str| t.split('.').map(|p| p.parse::<u32>().unwrap_or(0)).collect::<Vec<_>>();
            parts(v) > parts(have)
        })
    });
    let names = hosts(host.as_ref(), config);
    let kept = crate::house::kept(db);
    let home: Vec<String> = [kept.code, kept.dev].into_iter().flatten().collect();
    let why = match &vm {
        Some(Vm::Other(words)) => Some(words.clone()),
        _ => None,
    };
    serde_json::json!({
        "state": state,
        "since": since,
        "why": why,
        "version": version,
        "next": newer.as_ref().map(|(v, _)| v),
        "next_since": newer.as_ref().map(|(_, at)| at),
        "updating": updating(None),
        "memory": [used.unwrap_or(0), size("memory").unwrap_or(0)],
        "disk": [disk.map_or(0, |d| d.0), disk.map(|d| d.1).or_else(|| size("disk")).unwrap_or(0)],
        "names": names,
        "home": home,
    })
}

/// The public names its gateway answers: the editor's, and the device's.
pub fn hosts(host: &dyn Host, config: &Config) -> Vec<String> {
    let found = host_config(host, config).unwrap_or_default();
    let code = found.get("hosts").and_then(|h| h.get("code")).and_then(toml::Value::as_str).map(str::to_string);
    [code, places(host, config).map(|p| p.host)].into_iter().flatten().collect()
}

/// Whether this process wakes the devbox now; `Some` says so.
pub fn waking(now: Option<bool>) -> bool {
    static NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    flag(&NOW, now)
}

/// Whether this process updates devbox now; `Some` says so.
pub fn updating(now: Option<bool>) -> bool {
    static NOW: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    flag(&NOW, now)
}

fn flag(kept: &std::sync::atomic::AtomicBool, now: Option<bool>) -> bool {
    if let Some(now) = now {
        kept.store(now, std::sync::atomic::Ordering::SeqCst);
        crate::app::live::stir_all();
    }
    kept.load(std::sync::atomic::Ordering::SeqCst)
}

/// `moi devbox wake`: the VM started, from its saved memory where there is one, as its gateway does when
/// somebody opens it.
///
/// # Errors
/// When there is no devbox, or Incus does not start it.
pub fn wake(host: &Arc<dyn Host>, config: &Config) -> Result<String, Error> {
    let found = host_config(host.as_ref(), config)
        .ok_or_else(|| Error::Usage("there is no devbox on this server: `moi devbox up` makes one".into()))?;
    let name = found.get("instance").and_then(toml::Value::as_str).unwrap_or("devbox");
    let mut saved = false;
    match sleeps(host, config) {
        Some(Vm::Asleep { memory_saved }) => saved = memory_saved,
        Some(Vm::Awake) => return Ok("The devbox is awake already: nothing was changed.".into()),
        Some(Vm::Other(why)) => return Err(Error::Usage(why)),
        _ => {}
    }
    waking(Some(true));
    let system = DevboxHost(host.as_ref());
    let paths = Paths::default();
    let started = devbox_core::incus::Incus::new(&system, &paths.incus_socket).change_state(
        name,
        "start",
        saved,
        Duration::from_secs(180),
    );
    waking(Some(false));
    started.map_err(|e| Error::Usage(format!("Incus did not start the devbox: {e}")))?;
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(crate::talk::Place::Devbox, "the devbox", "you asked for it")
            .before("asleep")
            .after("awake")
            .undo("`moi devbox sleep`"),
    );
    Ok("The devbox is awake. It sleeps by itself again when nothing uses it.".into())
}

/// The setting in `moi.db` that holds the gateway's last answer and when it was asked.
const HEALTH_KEPT: &str = "devbox.health";
/// How long the gateway's answer stands for the daemon's jobs and the screen: the job `metrics` and every
/// write of the screen share one request a minute.
const HEALTH_FOR: i64 = 60;

/// What the gateway said of itself, asked at most once a minute by the daemon's jobs and the screen
/// together: an answer (or no answer) younger than [`HEALTH_FOR`] is read from `moi.db`.
pub fn health_kept(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<serde_json::Value> {
    let now = crate::host::unix_seconds(host.now());
    if let Some(kept) = db.setting(HEALTH_KEPT)
        && let Ok(kept) = serde_json::from_str::<serde_json::Value>(&kept)
        && let Some(at) = kept["at"].as_i64()
        && (0..HEALTH_FOR).contains(&(now - at))
    {
        return Some(kept["answer"].clone()).filter(|answer| !answer.is_null());
    }
    health_asked(host, config, db)
}

/// The gateway asked now, and its answer kept for [`health_kept`]: the `metrics` job, which must see
/// the VM fall asleep when it does, asks this way every minute, and the screen written after it reads
/// what it kept.
pub fn health_asked(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<serde_json::Value> {
    let now = crate::host::unix_seconds(host.now());
    let answer = health(host, config);
    let stored = serde_json::json!({ "at": now, "answer": answer });
    db.set_setting(HEALTH_KEPT, &stored.to_string());
    answer
}

/// [`problems`] from the answer [`health_kept`] gives.
pub fn problems_kept(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<Vec<String>> {
    let health = health_kept(host, config, db)?;
    Some(health["problems"].as_array()?.iter().filter_map(|p| p.as_str().map(str::to_string)).collect())
}

/// How the VM is (`running` or `stopped`, and its phase), from the gateway asked now ([`health_asked`]).
pub fn vm_now(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<(String, String)> {
    let health = health_asked(host, config, db)?;
    Some((health["vm"].as_str()?.to_string(), health["phase"].as_str().unwrap_or("idle").to_string()))
}

/// The setting in `moi.db` that holds the gateway's last `/__devbox/status` and when it was asked.
const STATUS_KEPT: &str = "devbox.status";

/// What the gateway says of the VM, and its sleep (`/__devbox/status`, the answer
/// `devbox status` reads), asked where it listens on this host with a time limit, at most once a
/// minute: a younger answer is read from `moi.db`. It wakes no VM.
pub fn status_kept(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<serde_json::Value> {
    let now = crate::host::unix_seconds(host.now());
    if let Some(kept) = db.setting(STATUS_KEPT)
        && let Ok(kept) = serde_json::from_str::<serde_json::Value>(&kept)
        && let Some(at) = kept["at"].as_i64()
        && (0..HEALTH_FOR).contains(&(now - at))
    {
        return Some(kept["answer"].clone()).filter(|answer| !answer.is_null());
    }
    let answer = gateway_json(host, config, "/__devbox/status");
    db.set_setting(STATUS_KEPT, &serde_json::json!({ "at": now, "answer": answer }).to_string());
    answer
}

/// The setting in `moi.db` that holds devbox's line for how the VM is now, and when it was read.
const NOW_KEPT: &str = "devbox.now";

/// How the VM is now, in devbox's own line (`devbox_core::setup::sleep::why`, the "Now:" of `moi
/// devbox status --why` and its Awake line): `awake, running: cargo; it sleeps 5m after that
/// stops`, `asleep since 22:14 UTC, its memory saved`. The screen's devbox line and `moi status`'s
/// read it here, at most once a minute (a younger one is read from `moi.db`). It wakes no VM.
pub fn now_kept(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<String> {
    if !enabled(host.as_ref(), config) {
        return None;
    }
    let now = crate::host::unix_seconds(host.now());
    if let Some(kept) = db.setting(NOW_KEPT)
        && let Ok(kept) = serde_json::from_str::<serde_json::Value>(&kept)
        && let Some(at) = kept["at"].as_i64()
        && (0..HEALTH_FOR).contains(&(now - at))
    {
        return kept["line"].as_str().map(str::to_string);
    }
    let system = DevboxHost(host.as_ref());
    let why = setup::sleep::why(&system, &Paths::from_env(&system));
    let line = why["now"].as_str().map(|line| render::retyped(line, "moi devbox"));
    db.set_setting(NOW_KEPT, &serde_json::json!({ "at": now, "line": line }).to_string());
    line
}

/// The setting in `moi.db` that holds devbox's warning about what its sleeps wrote in a day.
const SLEEPS_WARNING: &str = "devbox.sleeps_warning";

/// Look at devbox's Sleeps line (`moi devbox status`): past what devbox thinks a day may write to the
/// disk (its `SLEEP_WRITES_WARN`), its warning, in its words, is kept for the screen's problems; none
/// is kept otherwise. The daily job looks.
pub fn look_at_sleeps(host: &dyn Host, db: &Db) {
    let mut said = Vec::new();
    let looked = run(host, |front| commands::status(front, false, &mut said));
    if looked.is_err() {
        return;
    }
    let said = String::from_utf8_lossy(&said);
    let warning = said
        .lines()
        .find_map(|line| line.trim_start().strip_prefix("Sleeps")?.split_once("⚠ ").map(|(_, w)| w.trim().to_string()));
    let day = said.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix("Sleeps")?;
        let (_, today) = rest.split_once("; ")?;
        Some(today.split(" — ").next()?.trim().to_string())
    });
    match warning {
        Some(warning) => db.set_setting(
            SLEEPS_WARNING,
            &format!("the devbox's sleeps wrote {}: {warning}", day.unwrap_or_else(|| "much".to_string())),
        ),
        None => db.unset_setting(SLEEPS_WARNING),
    }
}

/// devbox's warning about its sleeps, as the daily job last found it ([`look_at_sleeps`]), with the
/// command that makes the VM sleep less often: twice the idle time it has now.
pub fn sleeps_warning(host: &dyn Host, config: &Config, db: &Db) -> Option<(String, String)> {
    let warning = db.setting(SLEEPS_WARNING)?;
    let idle = host_config(host, config)
        .and_then(|found| found.get("sleep")?.get("idle")?.as_str().map(str::to_string))
        .unwrap_or_else(|| devbox_core::config::SLEEP_IDLE.to_string());
    let minutes = match idle.split_at(idle.len().saturating_sub(1)) {
        (n, "m") => n.parse::<u64>().ok(),
        (n, "h") => n.parse::<u64>().ok().map(|h| h * 60),
        _ => None,
    }
    .unwrap_or(5);
    Some((warning, format!("moi devbox up --idle {}m", minutes * 2)))
}

/// How the devbox stands on the screen, in devbox's words: asleep since when, or awake and why
/// (what runs, or when it sleeps and what last kept it up).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// devbox's own line ([`now_kept`]): `asleep since 22:14 UTC, its memory saved`, `awake, running:
    /// cargo; it sleeps 5m after that stops`.
    pub how: Option<String>,
    /// When the devbox went to sleep, Unix seconds: the gateway's record of its last stop, which
    /// `moi devbox status` reads too; the one it last gave where it does not answer.
    pub asleep_since: Option<i64>,
}

/// The setting in `moi.db` that holds when the devbox went to sleep, as the gateway last said.
const ASLEEP_SINCE: &str = "devbox.asleep_since";

/// devbox's own line ([`now_kept`]) in the few words the screen has room for: how the devbox is,
/// what keeps it awake, and when it sleeps. `None` for a line that says none of that.
pub fn brief(line: &str) -> Option<String> {
    // what is in brackets explains; the time until the sleep is the one that stays
    let plain = |text: &str| -> String {
        let mut depth = 0_usize;
        let kept: String = text
            .chars()
            .filter(|c| match c {
                '(' => {
                    depth += 1;
                    false
                }
                ')' => {
                    depth = depth.saturating_sub(1);
                    false
                }
                _ => depth == 0,
            })
            .collect();
        kept.split_whitespace().collect::<Vec<_>>().join(" ").replace(" ,", ",").replace(" ;", ";")
    };
    if let Some(when) = line.strip_prefix("warning: goes to sleep ") {
        return Some(format!("awake, goes to sleep {}", plain(when.split(" unless ").next()?)));
    }
    if line.starts_with("going to sleep now") {
        return Some("going to sleep now".to_string());
    }
    if line.starts_with("asleep") || line.starts_with("stopped") || line.starts_with("waking") {
        return line.split([',', ';']).next().map(|how| how.trim().to_string());
    }
    let how = line.strip_prefix("awake")?.trim_start_matches([',', ' ']);
    if let Some((_, rest)) = how.split_once("it sleeps at ") {
        let at = rest.split_once(')').map_or(rest, |(at, _)| at);
        let close = if at.contains('(') { ")" } else { "" };
        return Some(format!("awake, idle: sleeps at {at}{close}"));
    }
    if let Some(running) = how.strip_prefix("running: ") {
        let running = plain(running);
        let mut parts = running.split("; ");
        let names: Vec<&str> = parts.next()?.split(", ").collect();
        let more = match names.len() {
            0 | 1 => String::new(),
            n => format!(" and {} more", n - 1),
        };
        let then = parts.find_map(|part| part.strip_prefix("it sleeps ")?.strip_suffix(" that stops"));
        let then = then.map_or(String::new(), |after| format!("; sleeps {after} it"));
        return Some(format!("awake, running: {}{more}{then}", names[0]));
    }
    if let Some(silent) = how.strip_prefix("✗ the devbox ") {
        return Some(format!("awake: it {}", silent.split(';').next()?));
    }
    // `nothing runs; sleeps in about 5m`, `nothing runs; sleeping is turned off`
    let how = plain(how);
    Some(match how.split("; ").take(2).collect::<Vec<_>>().join("; ") {
        how if how.is_empty() => "awake".to_string(),
        how => format!("awake, {how}"),
    })
}

/// [`Seen`], from the gateway's status kept a minute ([`status_kept`]).
pub fn seen(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Seen {
    let mut seen = Seen { how: now_kept(host, config, db), ..Seen::default() };
    let status = status_kept(host, config, db);
    seen.asleep_since = match &status {
        // an answer that names no state is no status (an older gateway, an error page)
        Some(status) if status["state"].is_string() => {
            let at = status["lastStop"]["at"].as_i64().map(|ms| ms / 1000);
            match at {
                Some(at) => db.set_setting(ASLEEP_SINCE, &at.to_string()),
                None => db.unset_setting(ASLEEP_SINCE),
            }
            at
        }
        _ => db.setting(ASLEEP_SINCE).and_then(|at| at.parse().ok()),
    };
    seen
}

/// What the gateway answers at `path` where it listens on this host, with a time limit.
fn gateway_json(host: &Arc<dyn Host>, config: &Config, path: &str) -> Option<serde_json::Value> {
    let found = host_config(host.as_ref(), config)?;
    let (address, port) = found.get("gateway")?.get("listen")?.as_str()?.rsplit_once(':')?;
    let address = if matches!(address, "" | "0.0.0.0" | "[::]") { "127.0.0.1" } else { address };
    let url = format!("http://{address}:{port}{path}");
    let answer = crate::net::Client::new(Arc::clone(host)).with_timeout(HEALTH_TIMEOUT).send("GET", &url, &[], None);
    serde_json::from_str(&answer.ok()?.text()).ok()
}

/// What the gateway says of itself, asked where it listens on this host; it answers from what it
/// knows and wakes no VM.
fn health(host: &Arc<dyn Host>, config: &Config) -> Option<serde_json::Value> {
    // unhealthy may come with another status than 200: the body says what is wrong either way
    gateway_json(host, config, HEALTH)
}

// ------------------------------------------------------------------------------------------------ the adapter

/// devbox's view of the machine a moi host stands for: `devbox_core::system::System`, method for
/// method the moi method of the same name (the embedding contract in devbox's own documentation). Only the types differ, and
/// a command with a working directory becomes `env -C <dir> …`, because moi's commands have none.
#[derive(Debug)]
pub struct DevboxHost<'a>(pub &'a dyn Host);

#[derive(Debug)]
struct Connection(Box<dyn host::Conn>);

impl Read for Connection {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for Connection {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl dsys::Conn for Connection {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_timeout(timeout)
    }
}

impl System for DevboxHost<'_> {
    fn run(&self, command: &dsys::Command) -> io::Result<dsys::Output> {
        let mut cmd = match &command.cwd {
            Some(dir) => Cmd::new("env").arg("-C").arg(dir.to_string_lossy().into_owned()).arg(command.program.clone()),
            None => Cmd::new(command.program.clone()),
        };
        cmd = cmd.args(command.args.iter().cloned());
        for (name, value) in &command.env {
            cmd = cmd.env(name.clone(), value.clone());
        }
        if let Some(input) = &command.stdin {
            cmd = cmd.stdin(input.clone());
        }
        if let Some(limit) = command.timeout {
            cmd = cmd.timeout(limit);
        }
        let output = self.0.run(&cmd)?;
        Ok(dsys::Output {
            code: Some(output.status),
            timed_out: output.timed_out,
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.0.read(path)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<String>> {
        self.0.read_dir(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.0.exists(path)
    }

    fn metadata(&self, path: &Path) -> io::Result<dsys::Metadata> {
        let meta = self.0.metadata(path)?;
        Ok(dsys::Metadata {
            kind: match meta.kind {
                host::FileKind::File => dsys::FileKind::File,
                host::FileKind::Dir => dsys::FileKind::Dir,
                host::FileKind::Symlink => dsys::FileKind::Symlink,
                host::FileKind::Other => dsys::FileKind::Other,
            },
            size: meta.size,
            mode: meta.mode,
            uid: meta.uid,
            gid: meta.gid,
            mtime: meta.mtime,
        })
    }

    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        self.0.read_link(path)
    }

    fn write(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        // moi's write does not create directories; devbox's does
        if let Some(dir) = path.parent() {
            self.0.create_dir_all(dir, 0o755)?;
        }
        self.0.write(path, data, mode)
    }

    fn append(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            self.0.create_dir_all(dir, 0o755)?;
        }
        self.0.append(path, data, mode)
    }

    fn create_dir_all(&self, path: &Path, mode: u32) -> io::Result<()> {
        // the mode is that directory's alone: one that is private under a new /var/lib/devbox would shut the
        // gateway, which is another user, out of its own state
        if let Some(parent) = path.parent() {
            self.0.create_dir_all(parent, 0o755)?;
        }
        self.0.create_dir_all(path, mode)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        // devbox's contract: a file that is not there is removed
        match self.0.remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn symlink(&self, target: &Path, path: &Path) -> io::Result<()> {
        self.0.symlink(target, path)
    }

    fn set_mode(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.0.set_mode(path, mode)
    }

    fn set_owner(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        self.0.set_owner(path, uid, gid)
    }

    fn connect_unix(&self, path: &Path) -> io::Result<Box<dyn dsys::Conn>> {
        Ok(Box::new(Connection(self.0.connect_unix(path)?)))
    }

    fn env(&self, name: &str) -> Option<String> {
        self.0.env(name)
    }

    fn now(&self) -> SystemTime {
        self.0.now()
    }

    fn monotonic(&self) -> Duration {
        self.0.monotonic()
    }

    fn sleep(&self, duration: Duration) {
        self.0.sleep(duration);
    }

    fn random_bytes(&self, count: usize) -> io::Result<Vec<u8>> {
        self.0.random_bytes(count)
    }
}

// ------------------------------------------------------------------------------------------------ the firewall

/// devbox's ports as moi's.
fn ports_of(rule: &Rule) -> Vec<Port> {
    rule.allow
        .iter()
        .map(|allow| Port {
            port: allow.port,
            proto: Proto::Tcp,
            from: allow.source.clone(),
            to: allow.address.clone(),
        })
        .collect()
}

/// A rules file with devbox's rules in it (`Some`, with something to let in) or without them, exactly
/// as devbox writes them itself (`firewall::file::with_ports` for the user `devbox`).
pub fn rules_with(existing: &str, rule: Option<&Rule>) -> String {
    crate::firewall::file::with_ports(existing, DEVBOX, &rule.map(ports_of).unwrap_or_default())
}

/// moi's firewall manager for devbox: the gateway's ports are let in by whichever firewall is in
/// charge of the server (`firewall::ports`) — moi's rules file, applied the way `moi firewall apply`
/// applies everything, or the firewalld or ufw that runs there.
#[derive(Debug)]
pub struct MoiFirewall {
    pub ports: Box<dyn Ports>,
}

impl MoiFirewall {
    fn put(&self, wanted: &[Port], apply: bool) -> Result<Change, dfw::Error> {
        match self.ports.set(DEVBOX, wanted, apply) {
            Ok(change) => Ok(Change { changed: change.changed, summary: change.summary }),
            Err(crate::firewall::ports::Error::Io { path, source }) => Err(dfw::Error::Io { path, source }),
            Err(crate::firewall::ports::Error::Command { line, why }) => Err(dfw::Error::Command { line, why }),
        }
    }
}

impl Manager for MoiFirewall {
    /// What devbox writes into `devbox.toml` as its firewall manager, and asks again in `doctor`:
    /// `moi` and `ufw` are managers devbox has itself and checks the same rules with; `firewalld` it
    /// does not know, and says so instead of checking.
    fn describe(&self) -> &str {
        self.ports.name()
    }

    fn check(&self, _system: &dyn System, rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(&ports_of(rule), false)
    }

    fn ensure(&self, _system: &dyn System, rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(&ports_of(rule), true)
    }

    fn remove(&self, _system: &dyn System, _rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(&[], true)
    }
}

// ------------------------------------------------------------------------------------------------ the commands
//
// Each command's flow (its questions, live steps and text) is devbox's own, `devbox_core::commands`,
// run as `moi devbox`; what is here is moi's part around it: the firewall manager, the "Devbox updates" monitor, and the errors in moi's terms.

/// The changes devbox itself made on this server and kept in its own file (`devbox_core::kept`, the
/// daily update among them; what `moi devbox` changes is moi's run's and kept with moi's): `moi log`
/// shows them beside moi's own, read from there, never copied into moi's.
/// devbox's own record of its changes, with each command in it as it is typed here: devbox's daily update
/// runs as `devbox` and says `` `devbox update --release v1.2.0` ``, which is `moi devbox …` on a server
/// of moi's.
pub fn kept_changes(host: &dyn Host) -> Vec<crate::talk::Kept> {
    let system = DevboxHost(host);
    let file = devbox_core::kept::file(&Paths::from_env(&system));
    let mut kept = devbox_core::kept::read(&system, &file);
    for entry in &mut kept {
        let change = &mut entry.change;
        for text in [&mut change.undo, &mut change.before, &mut change.after].into_iter().flatten() {
            *text = render::retyped(text, "moi devbox");
        }
        change.why = render::retyped(&change.why, "moi devbox");
    }
    kept
}

/// Whether two records hold the same change: the same words, within a minute.
pub fn same_change(a: &crate::talk::Kept, b: &crate::talk::Kept) -> bool {
    let seconds = |time: &str| crate::host::parse_rfc3339(time).map_or(0, crate::host::unix_seconds);
    a.change.what == b.change.what
        && a.change.before == b.change.before
        && a.change.after == b.change.after
        && seconds(&a.time).abs_diff(seconds(&b.time)) <= 60
}

/// What moi itself changed in its `moi devbox` commands (the firewall, the monitor), for
/// `moi devbox log`, where devbox's own record has the rest. One that both records hold is devbox's.
///
/// # Errors
/// When moi's database cannot be read.
pub fn made_by_moi(db: &Db, host: &dyn Host) -> Result<Vec<crate::talk::Kept>, Error> {
    let theirs = kept_changes(host);
    let mut mine = crate::talk::stored(db, Some("moi devbox"), usize::MAX)?;
    mine.retain(|kept| kept.change.by.contains("moi devbox") && !theirs.iter().any(|other| same_change(other, kept)));
    Ok(mine)
}

/// Of the changes `devbox log --json` printed, the ones that say `word`, as the list for people has them.
pub fn that_say(printed: &[u8], word: &str) -> Vec<crate::talk::Kept> {
    let word = word.to_lowercase();
    let mut all: Vec<crate::talk::Kept> = serde_json::from_slice(printed).unwrap_or_default();
    all.retain(|kept| kept.change.line().to_lowercase().contains(&word));
    all
}

/// The updates of devbox, from its own record of them (`devbox_core::kept::updates`), oldest first.
pub fn updates(host: &dyn Host) -> Vec<devbox_core::kept::Update> {
    let system = DevboxHost(host);
    devbox_core::kept::updates(&devbox_core::kept::read(&system, &devbox_core::kept::file(&Paths::from_env(&system))))
}

/// The last update of devbox moi's daily job has seen ([`updates_since`]).
const UPDATE_SEEN: &str = "devbox.update_seen";

/// The updates of devbox since the daily job last looked; the latest is then the one seen. The first
/// look sees them all as known: it is not an update since.
pub fn updates_since(host: &dyn Host, db: &Db) -> Vec<devbox_core::kept::Update> {
    let all = updates(host);
    let seen = db.setting(UPDATE_SEEN);
    // none yet is a look too: the first update after it is one since
    db.set_setting(UPDATE_SEEN, all.last().map_or("", |update| update.time.as_str()));
    match seen {
        Some(seen) => all.into_iter().filter(|update| update.time > seen).collect(),
        None => Vec::new(),
    }
}

/// An update of devbox in words: "devbox updated from v1.2.0 to v1.3.0".
pub fn updated(update: &devbox_core::kept::Update) -> String {
    if update.from.is_empty() {
        format!("devbox {} installed", update.to)
    } else {
        format!("devbox updated from {} to {}", update.from, update.to)
    }
}

/// Where devbox keeps its own changes, for `moi log` to say.
pub fn kept_file(host: &dyn Host) -> PathBuf {
    devbox_core::kept::file(&Paths::from_env(&DevboxHost(host)))
}

/// Runs one of devbox's commands as `moi devbox`, on moi's host.
///
/// # Errors
///
/// [`Error::Usage`] with devbox's message when the command stopped.
pub fn run<T>(host: &dyn Host, command: impl FnOnce(&Front<'_>) -> Result<T, Failed>) -> Result<T, Error> {
    run_as(host, "moi devbox", command)
}

/// [`run`], as `program` is typed: `devbox` itself, for the test that holds the two the same.
///
/// moi's host is devbox's terminal: devbox's questions are asked through it, and what devbox changes
/// goes into its record, moi's run's, shown as it happens, summed up at the end and kept for `moi log`.
pub fn run_as<T>(
    host: &dyn Host,
    program: &str,
    command: impl FnOnce(&Front<'_>) -> Result<T, Failed>,
) -> Result<T, Error> {
    let system = DevboxHost(host);
    let front = Front { system: &system, program, terminal: host };
    let done = command(&front);
    // what devbox says went wrong names the command typed here, as its plan does
    done.map_err(|failed| {
        Error::Usage(if program.starts_with("moi") { commands_here(&failed.message) } else { failed.message })
    })
}

/// What `moi devbox up` takes: devbox's own options and flags.
#[derive(Debug, Clone, Default)]
pub struct UpArgs {
    pub options: UpOptions,
    pub flags: UpFlags,
}

/// devbox's plan as it reads under moi: no line says that what moi does is left to the user, and
/// every command it names is the one typed here (`moi devbox …`, never with `sudo`).
/// `route`: of DevRex's name and the editor's, whether it is a public name of moi's already
/// (`Some(true)`), is made after the plan (`Some(false)`), or cannot be made without a Cloudflare API
/// token (`None`); `monitor`: moi makes the "Devbox Updates" push monitor.
pub fn under_moi(text: &str, route: &dyn Fn(&str) -> Option<bool>, monitor: bool) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let indent = &line[..line.len() - line.trim_start().len()];
        let said = line.trim_start();
        let line = if let Some(rest) = said.strip_prefix(ROUTES_LINE) {
            // `https://dev.example.com and https://code.example.com to http://172.18.0.1:8080`
            let (names, to) = rest.split_once(" to ").unwrap_or((rest, ""));
            let named = names.split(" and ").map(|url| match route(url.trim_start_matches("https://")) {
                Some(true) => format!(
                    "{indent}moi: {url} is a public name of moi's, only for you, to {to} (`moi route test {}`)",
                    url.trim_start_matches("https://")
                ),
                Some(false) => {
                    format!("{indent}+ moi: make {url} a public name of its own, only for you, to {to}")
                }
                None => format!(
                    "{indent}moi: {url} becomes a public name of moi's, only for you, to {to}, once moi has a Cloudflare API token: `moi devbox up` at a terminal asks for one"
                ),
            });
            named.collect::<Vec<_>>().join("\n")
        } else if said.starts_with("left to you: an Uptime Kuma push monitor \"Devbox updates\"") && monitor {
            format!(
                "{indent}+ moi: an Uptime Kuma push monitor \"Devbox Updates\" (heartbeat interval 26 h), which every update reports to"
            )
        } else {
            line.to_string()
        };
        out.push_str(&commands_here(&line));
        out.push('\n');
    }
    if !text.ends_with('\n') {
        out.pop();
    }
    out
}

/// `devbox <command>` (with or without `sudo`) as `moi devbox <command>`, where it is a command.
fn commands_here(line: &str) -> String {
    let mut out = String::with_capacity(line.len() + 16);
    let mut rest = line;
    while let Some(at) = rest.find("devbox ") {
        let (before, from) = rest.split_at(at);
        let after = &from["devbox ".len()..];
        let word = after.split(|c: char| !c.is_ascii_alphabetic()).next().unwrap_or_default();
        let is_command = commands::HOST_COMMANDS.iter().any(|command| command.name == word)
            && !before.ends_with("moi ")
            && (before.is_empty() || before.ends_with(['`', ' ', '(']));
        if is_command {
            out.push_str(before.strip_suffix("sudo ").unwrap_or(before));
            out.push_str("moi devbox ");
        } else {
            out.push_str(before);
            out.push_str("devbox ");
        }
        rest = after;
    }
    out.push_str(rest);
    out.replace(concat!("`sudo", " moi "), "`moi ")
}

/// How devbox's plan begins its line about the routes of DevRex and the editor on a host where `moi
/// devbox up` ran (devbox reads that from `dev.json`): moi's lines about its public names stand
/// in its place.
const ROUTES_LINE: &str = "moi's routes: ";

/// devbox's plan text with moi's own changes in the count at its end.
fn counted(text: &str, devbox: usize, ours: usize) -> String {
    let count = |n: usize| match n {
        0 => "\nEverything is already up to date.\n".to_string(),
        1 => "\n1 change.\n".to_string(),
        n => format!("\n{n} changes.\n"),
    };
    let (before, after) = (count(devbox), count(devbox + ours));
    match text.rfind(&before) {
        Some(at) => format!("{}{after}{}", &text[..at], &text[at + before.len()..]),
        None => text.to_string(),
    }
}

/// What the command line gives an `up` under moi, whichever command runs it.
pub trait Around {
    /// Where `devbox update` reports, when moi keeps the "Devbox updates" monitor: asked before the
    /// plan with `create` false (only what is known without changing Uptime Kuma), and once more after
    /// the plan is agreed to with it true (the monitor is made when it is missing). `None`: no such
    /// monitor.
    fn updates_url(&mut self, create: bool, out: &mut dyn Write) -> Option<String>;

    /// moi's part once devbox stands and its public names do: the monitors, Beszel, the names at home
    /// and their cards. Before the first passcode is waited for.
    fn after(&mut self, out: &mut dyn Write);
}

/// What the commands need of moi.
#[derive(Debug)]
pub struct Cx<'a> {
    pub host: &'a Arc<dyn Host>,
    pub config: &'a Config,
    pub paths: &'a crate::config::Paths,
    pub state: &'a StateDir,
}

impl Cx<'_> {
    /// moi's part of an `up` ([`MoiUp`]). Fails where no firewall can let devbox's ports in.
    fn moi_up<'a, 'u>(&'a self, args: &'a UpArgs, around: &'u mut dyn Around) -> Result<MoiUp<'a, 'u>, Error> {
        Ok(MoiUp {
            cx: self,
            args,
            around,
            manager: self.manager(!args.flags.dry_run)?,
            mine: false,
            db: self.state.open_db(self.host.as_ref())?,
        })
    }

    /// What moi decides in an `up` where the user did not: devbox's paths on this server; the
    /// public names of DevRex and the editor are routes of moi's like any other, so devbox routes nothing; the gateway
    /// listens where the proxy reaches the server, on the network moi's route to it goes over; with
    /// Beszel on, the VM's agent lets in the hub moi keeps the devbox in.
    fn moi_options(&self, options: &mut UpOptions, out: &mut dyn Write) {
        use devbox_core::metrics::Setting;
        let host = self.host;
        options.paths = Paths::from_env(&DevboxHost(host.as_ref()));
        options.routing = Some(setup::Routing::None);
        // moi makes both public names once the plan is agreed to ([`Cx::routes`])
        options.routes_follow = true;
        if options.traefik_network.is_none() {
            options.traefik_network = (|| {
                let docker = crate::docker::Docker::new(Arc::clone(host));
                let found = crate::proxy::find(host, &docker).into_iter().next()?;
                let container = docker.container(&found.container).ok()?;
                crate::proxy::host_network(&docker, &container).ok().flatten().map(|(network, _)| network)
            })();
        }
        // neither flag: as it is, so that an `up` for something else keeps the agent that is there
        if matches!(options.metrics, Setting::Keep) && self.config.beszel.enabled {
            options.metrics = match crate::beszel::hub_key(host, self.config) {
                Ok(key) => Setting::On(key),
                Err(why) => {
                    let _ = writeln!(
                        out,
                        "moi: Beszel's hub could not be asked for its key ({why}): Beszel's agent in the devbox stays as it is"
                    );
                    Setting::Keep
                }
            };
        }
    }

    /// The firewall that lets devbox's ports in; `ask`: whether `INPUT` may be asked for (`up`).
    fn manager(&self, ask: bool) -> Result<Arc<dyn Manager>, Error> {
        use crate::firewall::ports::{self, Charge};
        match ports::in_charge(self.host.as_ref(), Some(self.config)) {
            Charge::Nobody => {
                return Err(Error::Usage(
                    "no firewall is in charge of this server: neither firewalld nor ufw runs, and moi does not manage one (firewall.manage is off), so there is nowhere to let devbox's port (DevRex and the editor) in.\nStart the firewall this system ships, letting SSH in first (`sudo ufw allow OpenSSH`, then `sudo ufw enable`; or `sudo systemctl enable --now firewalld`), then `moi devbox up` again.".to_string(),
                ));
            }
            // asked at a terminal, for `up` only: `down` has nothing of devbox's in moi's file to take out
            Charge::Moi if crate::firewall::input::missing(self.host.as_ref(), self.config) => {
                let what = ("devbox's port (DevRex and the editor)", ", then `moi devbox up` again");
                if !ask {
                    return Err(Error::Usage(crate::firewall::input::refusal(what.0, what.1)));
                }
                let taken = crate::firewall::input::ensure(self.host, self.paths, self.config, self.state, what)?;
                return Ok(Arc::new(MoiFirewall { ports: ports::ports(self.host, &taken, self.state, true)? }));
            }
            _ => {}
        }
        Ok(Arc::new(MoiFirewall { ports: ports::ports(self.host, self.config, self.state, true)? }))
    }
}

/// moi's part of `up`, around devbox's: the "Devbox updates" monitor's URL, and the public names.
struct MoiUp<'a, 'u> {
    cx: &'a Cx<'a>,
    args: &'a UpArgs,
    around: &'u mut dyn Around,
    /// The firewall that lets devbox's ports in ([`Cx::manager`]).
    manager: Arc<dyn Manager>,
    /// Whether moi gives the monitor's URL (the user did not pass `--kuma-updates-url`): set when
    /// `up` begins ([`UpExtras::prepare`]).
    mine: bool,
    db: crate::state::db::Db,
}

impl UpExtras for MoiUp<'_, '_> {
    /// moi's part of every `up` under moi, whichever command runs it (`moi devbox up`, a fix of
    /// `doctor --fix`): what the user did not set is moi's.
    fn prepare(&mut self, options: &mut UpOptions, agreed: bool, out: &mut dyn Write) {
        if !agreed {
            self.mine = options.kuma_updates_url.is_none();
            self.cx.moi_options(options, out);
        }
        options.firewall_manager = Some(Arc::clone(&self.manager));
        options.firewall = None;
        if self.mine {
            options.kuma_updates_url = self.around.updates_url(agreed, out);
        }
    }

    fn plan(&mut self, planned: &setup::UpReport, text: String) -> Result<Shown, String> {
        let book = crate::routes::Book::load(&self.db);
        let host = self.cx.host.as_ref();
        let token = crate::cloudflare::token::of(host, self.cx.config, self.cx.paths).is_some();
        let route = |name: &str| if book.entry(name).is_some() { Some(true) } else { token.then_some(false) };
        let monitor = self.mine && self.cx.config.monitors.kuma.enabled;
        let text = under_moi(&text, &route, monitor);
        // moi's own lines that change something: the public names, the push monitor
        let ours = text
            .lines()
            .filter(|line| {
                let line = line.trim_start();
                line.starts_with("+ moi: make https://") || line.starts_with("+ moi: an Uptime Kuma push monitor")
            })
            .count();
        Ok(Shown { text: counted(&text, planned.changes, ours), changes: ours, stop: None })
    }

    /// devbox is in place: now what leads to it, and the rest of moi's part. All of it comes before
    /// the first passcode is waited for, whose link opens at DevRex's address.
    fn applied(&mut self, _: &setup::UpReport, out: &mut dyn Write) -> Result<bool, String> {
        let routed = self.cx.routes(self.args.flags.yes, out);
        self.around.after(out);
        Ok(routed)
    }
}

/// `moi devbox up`: devbox's `up`, with moi's part ([`MoiUp`]): the firewall manager, the push URL of
/// moi's "Devbox updates" monitor where moi keeps one, and
/// the public names of DevRex and the editor.
///
/// # Errors
/// Why it stopped, in devbox's words or moi's.
pub fn up(cx: &Cx<'_>, args: &UpArgs, around: &mut dyn Around, out: &mut dyn Write) -> Result<Done, Error> {
    let options = args.options.clone();
    let mut extras = cx.moi_up(args, around)?;
    run(cx.host.as_ref(), |front| commands::up(front, options, &args.flags, &mut extras, out))
}

/// `moi devbox doctor --fix`: devbox's checks and fixes; a fix that runs `up` runs moi's ([`MoiUp`]),
/// the same `up` that `moi devbox up` runs, never devbox's own `NoExtras`.
///
/// # Errors
/// When the server runs a devbox of an earlier major than moi carries, or a fix stopped.
pub fn doctor_fix(cx: &Cx<'_>, around: &mut dyn Around, out: &mut dyn Write) -> Result<Done, Error> {
    if let Some(tag) = behind(cx.host.as_ref()) {
        return Err(Error::Usage(format!(
            "devbox {tag} is installed on this server, and this moi sets up devbox {}: `moi devbox update` installs it. Nothing was changed.",
            devbox_core::CORE_VERSION
        )));
    }
    let args = UpArgs::default();
    let mut extras = cx.moi_up(&args, around)?;
    run(cx.host.as_ref(), |front| commands::doctor_fix_with(front, &mut extras, out))
}

/// The release of devbox on this server, where it is of an earlier major than the one moi carries:
/// `moi devbox update` installs the newest before anything of moi's sets it up.
pub fn behind(host: &dyn Host) -> Option<String> {
    let system = DevboxHost(host);
    setup::update::behind(&system, &Paths::from_env(&system))
}

/// `moi devbox update`: devbox's `update`. Where the new release is the one that brings DevRex, moi
/// gives DevRex's address its public name first, once the update is agreed to: devbox leaves the
/// server as it is until that name leads to its gateway.
///
/// # Errors
/// Why it stopped: the public name could not be made (nothing is installed then), or devbox's reason.
pub fn update(
    cx: &Cx<'_>,
    options: &setup::update::UpdateOptions,
    (yes, json): (bool, bool),
    around: &mut dyn Around,
    out: &mut dyn Write,
) -> Result<Done, Error> {
    let mut extras = MoiUpdate { cx, yes, around };
    run(cx.host.as_ref(), |front| commands::update_with(front, options, (yes, json), &mut extras, out))
}

/// moi's part of an update ([`update`]).
struct MoiUpdate<'a, 'r> {
    cx: &'a Cx<'a>,
    yes: bool,
    around: &'r mut dyn Around,
}

impl MoiUpdate<'_, '_> {
    /// DevRex's address, where the server has none yet and it has no public name of moi's.
    fn missing(&self, planned: &setup::update::UpdateReport) -> Option<String> {
        let brings = planned.to.trim_start_matches('v').split('.').next()?.parse::<u32>().ok()? >= 2;
        let host = self.cx.host.as_ref();
        if !brings || places(host, self.cx.config).is_some() {
            return None;
        }
        let dev = format!("dev.{}", host_config(host, self.cx.config)?.get("domain")?.as_str()?);
        let db = self.cx.state.open_db(host).ok()?;
        crate::routes::Book::load(&db).entry(&dev).is_none().then_some(dev)
    }
}

impl UpdateExtras for MoiUpdate<'_, '_> {
    fn before_said(&mut self, planned: &setup::update::UpdateReport) -> Option<String> {
        let dev = self.missing(planned)?;
        Some(format!(
            "moi makes https://{dev} a public name, for DevRex, the app devbox 2 brings, behind the sign-in that lets only you in ({} stay open: DevRex's API has a sign-in of its own, and its demo shows nothing of yours)",
            OPEN.replace(' ', " and ")
        ))
    }

    fn before(&mut self, planned: &setup::update::UpdateReport, out: &mut dyn Write) -> Result<(), String> {
        let Some(dev) = self.missing(planned) else { return Ok(()) };
        // devbox 1 does not know DevRex's health address: the monitor's comes once devbox 2 runs
        self.cx
            .route(Gateway::Dev, &dev, None, self.yes, out)
            .map(|_| ())
            .map_err(|why| format!("https://{dev} could not be made, and devbox stays as it is: {why}"))
    }

    fn after(&mut self, _: &setup::update::UpdateReport, out: &mut dyn Write) {
        self.cx.routes(self.yes, out);
        self.around.after(out);
    }
}

impl Cx<'_> {
    /// The public names of devbox's gateway, routes of moi's like any other: only the user gets in,
    /// but for what [`OPEN`] says of DevRex's. Each is made once; afterwards `moi route edit` and
    /// `remove` are how it changes, and moi puts right only what it made for an earlier devbox. A
    /// failure is said and is not `up`'s: devbox stands, and `up` again tries again.
    /// Whether one was made or changed.
    pub fn routes(&self, yes: bool, out: &mut dyn Write) -> bool {
        let host = self.host.as_ref();
        let mut changed = false;
        let Some(places) = places(host, self.config) else { return changed };
        for (which, name, health) in [(Gateway::Dev, &places.host, DEV_HEALTH), (Gateway::Code, &places.code, HEALTH)] {
            match self.route(which, name, Some(health), yes, out) {
                Ok(made) => changed |= made,
                Err(why) => {
                    let _ = writeln!(out, "moi: {name} has no route yet: {why}\n     `moi devbox up` again makes it");
                }
            }
        }
        changed
    }

    /// One of them, made where it is missing; whether something changed. `health`: its health address,
    /// `None` while nothing answers there yet.
    fn route(
        &self,
        which: Gateway,
        name: &str,
        health: Option<&str>,
        yes: bool,
        out: &mut dyn Write,
    ) -> Result<bool, String> {
        use crate::routes::{self, public};
        let host = self.host;
        let loaded = crate::config::load(host.as_ref(), self.paths).map_err(|e| e.to_string())?;
        let found = host_config(host.as_ref(), &loaded.config).ok_or("devbox is not set up on this server")?;
        let port = gateway_port(&found).ok_or("devbox does not say where its gateway listens")?;
        let db = self.state.open_db(host.as_ref()).map_err(|e| e.to_string())?;
        let there = routes::Book::load(&db).entry(name).cloned();
        // what moi made of it for a devbox before this one: a health address left out, and paths of
        // the pairing page, which is gone
        let gone: Vec<&String> = there.iter().flat_map(|e| &e.open).filter(|p| p.starts_with("/__devbox/")).collect();
        let behind = there.as_ref().is_some_and(|e| {
            is_gateways(e, Some(port)) && (!gone.is_empty() || (health.is_some() && e.health.is_empty()))
        });
        if there.is_some() && !behind {
            return Ok(false);
        }
        let cx = routes::Cx { host, loaded: &loaded, state: self.state, db: &db };
        let docker = crate::docker::Docker::new(Arc::clone(host));
        let none = || Some("none".to_string());
        let health = health.map_or_else(none, |path| Some(path.to_string()));
        let asked = match &there {
            Some(entry) => public::Asked {
                open: Some(entry.open.iter().filter(|p| !gone.contains(p)).cloned().collect::<Vec<_>>().join(" ")),
                health,
                editing: Some(entry.clone()),
                why: Some(format!("devbox's gateway answers {name} this way now")),
                yes: true,
                ..public::Asked::default()
            },
            None => public::Asked {
                name: Some(name.to_string()),
                on_host: Some((port, app(which).to_string())),
                who: Some(routes::Who::Me),
                health,
                open: if which == Gateway::Dev { Some(OPEN.to_string()) } else { none() },
                blocked: none(),
                only: none(),
                keyword: none(),
                domain: name.split_once('.').map(|(_, domain)| domain.to_string()),
                yes,
                ..public::Asked::default()
            },
        };
        let made = match public::plan(&cx, &docker, &asked) {
            Ok(public::Planned::Go(plan)) => {
                routes::open(&cx, &docker, !yes).and_then(|opened| public::apply(&cx, &opened, &plan)).map(|_| ())
            }
            Ok(public::Planned::Stop(_, true)) => return Ok(false),
            Ok(public::Planned::Stop(why, false)) => Err(why),
            Err(e) => Err(e.to_string()),
        };
        made.map_err(|why| loaded.masker.mask(&why))?;
        let _ = match there {
            Some(_) => writeln!(out, "moi: {name} is as this devbox needs it"),
            None => writeln!(out, "moi: {name} is a public name of moi's now, only for you (`moi route test {name}`)"),
        };
        Ok(true)
    }
}

/// `moi devbox down`: devbox's `down`, with the rules out of moi's file. Whether the VM goes too is
/// devbox's question, answered by typing its name; `--yes` and no terminal keep it.
pub fn down(cx: &Cx<'_>, (dry_run, yes): (bool, bool), out: &mut dyn Write) -> Result<Done, Error> {
    let options = DownOptions {
        paths: Paths::from_env(&DevboxHost(cx.host.as_ref())),
        delete_vm: false,
        dry_run,
        firewall_manager: Some(cx.manager(false)?),
    };
    // said before devbox's question: what moi has of the devbox in Beszel goes with it
    let metrics = crate::beszel::with_devbox(cx.host, cx.config);
    if let Some(what) = &metrics {
        let goes = if dry_run { "would go too" } else { "goes too" };
        let _ = writeln!(out, "moi: {goes}: {what}");
    }
    let done = run(cx.host.as_ref(), |front| commands::down(front, &options, yes, out))?;
    if !done.changed && !dry_run {
        // not agreed to: nothing was undone, so the record stays too
        return Ok(done);
    }
    let db = cx.state.open_db(cx.host.as_ref())?;
    if metrics.is_some() && !dry_run {
        match crate::beszel::without_devbox(cx.host, cx.config, &db) {
            Ok(lines) => {
                for line in lines {
                    let _ = writeln!(out, "moi: {line}");
                }
            }
            Err(why) => {
                let _ = writeln!(out, "moi: {why}");
            }
        }
    }
    Ok(done)
}

/// The devbox status as data, for the parts of moi that describe the server. `None` when devbox
/// is not set up or cannot be asked.
pub fn status_value(host: &dyn Host) -> Option<serde_json::Value> {
    let system = DevboxHost(host);
    setup::status(&system, &StatusOptions { paths: Paths::from_env(&system) }).ok().map(|report| report.0)
}

/// What a rebuild does (ARCHITECTURE.md § devbox): `up` from the restored `/etc/devbox`, with no question asked
/// — the configuration says what the VM is, the secrets hold the password hashes. The instance that
/// `devbox.toml` names is devbox's: used when it is there, created when it is not. An instance that
/// is not devbox's is never set aside here. Returns devbox's own account of it, and its health afterwards.
pub fn rebuild(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    dry_run: bool,
) -> Result<(String, Option<String>), String> {
    let system = DevboxHost(host.as_ref());
    // moi's rules file is only written here (the firewall phase applies it once); a firewalld or ufw
    // that runs on the new machine is asked at once, as on any other day
    let manager: Option<Arc<dyn Manager>> = crate::firewall::ports::ports(host, config, state, false)
        .ok()
        .map(|ports| Arc::new(MoiFirewall { ports }) as Arc<dyn Manager>);
    let options =
        UpOptions { paths: Paths::from_env(&system), firewall_manager: manager, dry_run, ..UpOptions::default() };
    let report = setup::up(&system, &options, &mut Yes).map_err(|e| e.to_string())?;
    let text = if dry_run { render::human(&report) } else { render::outcome(&report) };
    let health = if dry_run {
        None
    } else {
        status_value(host.as_ref()).and_then(|s| s["gateway"]["health"].as_str().map(str::to_string))
    };
    Ok((text, health))
}

// ------------------------------------------------------------------------------ routes made by hand

/// Where a no to moving a hand-made route file is remembered, one file a line.
const HAND_MADE_KEPT: &str = "devbox.hand_made_kept";

/// The gateway's port: the number at the end of devbox's `routing.service_url`.
pub fn gateway_port(found: &toml::Table) -> Option<u16> {
    found.get("routing")?.get("service_url")?.as_str()?.trim_end_matches('/').rsplit(':').next()?.parse().ok()
}

/// After `moi devbox up`: a file of the user's in the proxy's folder whose every route leads to
/// devbox's gateway (its port, or one of `home`, the names moi gives DevRex and the editor at home), as
/// a route of moi's does now. `ask`: at a terminal without `--yes`, it is offered to go, into moi's
/// archive; otherwise it is said, with the command that asks. A no is remembered and not asked again.
/// Nothing moi did not make goes without a yes.
pub fn hand_made(
    cx: &crate::routes::Cx<'_>,
    opened: &crate::routes::Opened,
    home: &[String],
    port: u16,
    ask: bool,
) -> Vec<String> {
    use crate::proxy::Owner;
    use crate::talk::{Change, Place};
    let host = cx.host.as_ref();
    let Ok(names) = opened.proxy.list() else { return Vec::new() };
    let kept: Vec<String> =
        cx.db.setting(HAND_MADE_KEPT).map(|t| t.lines().map(str::to_string).collect()).unwrap_or_default();
    let mut sources: Vec<&str> = names
        .iter()
        .filter(|n| n.owner == Owner::Other && n.source.starts_with('/'))
        .map(|n| n.source.as_str())
        .collect();
    sources.sort_unstable();
    sources.dedup();
    let mut said = Vec::new();
    for source in sources {
        let routes: Vec<&crate::proxy::Name> = names.iter().filter(|n| n.source == source).collect();
        let to_gateway = |n: &&crate::proxy::Name| n.port == Some(port) || home.contains(&n.host);
        if !routes.iter().all(to_gateway)
            || kept.iter().any(|k| k == source)
            || host.metadata(Path::new(source)).is_err()
        {
            continue;
        }
        let what: Vec<String> = routes.iter().map(|n| format!("{} → {}", n.host, n.to)).collect();
        let what = what.join(", ");
        if !ask {
            said.push(format!(
                "{source}, a file moi did not make, leads {what} to devbox, which moi's own routes do now: `moi devbox up` at a terminal asks whether it goes"
            ));
            continue;
        }
        let now = crate::routes::unix(host);
        let file = Path::new(source);
        let archive = cx.state.archive().join("routes").join(format!("{}-devbox", crate::archive::stamp_at(now)));
        let copy = archive.join(file.file_name().unwrap_or_default());
        let question = Question::yes_no(
            format!("{source} in the reverse proxy {}", opened.found.container),
            "Move it out of the proxy's folder, into moi's archive?",
            "it stays as it is, and moi does not ask about it again.",
        )
        .now(format!("{source} is a file moi did not make. It leads {what} to devbox, which routes of moi's do now."))
        .yes(format!(
            "the file goes to {}, and the proxy stops answering what it named; moi's routes answer them.",
            copy.display()
        ))
        .undo(crate::undo::LISTED);
        match crate::talk::ask_yes_no(host, &question, false) {
            Some(true) => {
                let moved = host
                    .read(file)
                    .and_then(|text| {
                        host.create_dir_all(&archive, 0o700)?;
                        host.write(&copy, &text, 0o600)
                    })
                    .and_then(|()| host.remove_file(file));
                match moved {
                    Ok(()) => {
                        crate::talk::changed(
                            host,
                            Change::new(
                                Place::Proxy,
                                source.to_string(),
                                "you said yes to moving it: moi's routes answer devbox",
                            )
                            .before(what.clone())
                            .after("gone from the proxy's folder")
                            .copy(copy.display().to_string())
                            .undo(crate::undo::file(file, Some(&copy))),
                        );
                        said.push(format!("{source} is in moi's archive now: {}", copy.display()));
                    }
                    Err(e) => said.push(format!("{source} was NOT moved: {e}")),
                }
            }
            Some(false) => {
                let was = cx.db.setting(HAND_MADE_KEPT);
                let mut all = kept.clone();
                all.push(source.to_string());
                cx.db.set_setting(HAND_MADE_KEPT, &all.join("\n"));
                crate::talk::changed(
                    host,
                    Change::new(
                        Place::Server,
                        format!("what `moi devbox up` asks about {source}"),
                        "you said no to moving it",
                    )
                    .before("asked")
                    .after("kept as yours, not asked again")
                    .undo(crate::undo::command(crate::undo::Action::Setting {
                        key: HAND_MADE_KEPT.to_string(),
                        value: was,
                        means: format!("has `moi devbox up` ask about {source} again"),
                    })),
                );
            }
            None => {}
        }
    }
    said
}
