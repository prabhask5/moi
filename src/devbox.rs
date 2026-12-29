//! devbox (ARCHITECTURE.md § devbox): moi embeds devbox's library `devbox-core` and offers its host
//! commands as `moi devbox …`, run through moi's own [`Host`], firewall and records — and observes
//! devbox like any other workload (the submodules).
//!
//! Everything devbox prints here is rendered by `devbox_core::render`, so `moi devbox` says what
//! `devbox` says, byte for byte. What moi adds is around it: the system access, the prompts, the
//! firewall rules in moi's own rules file, the monitors, and the records afterwards.

pub mod dns;
pub mod records;
pub mod router;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::firewall::file::DEVBOX;
use crate::firewall::ports::{Port, Ports, Proto};
use crate::state::db::Db;
use devbox_core::commands::{self, Failed, Front, Shown, UpExtras, UpFlags, UpdateExtras};
pub use devbox_core::commands::{Done, Keys};
use devbox_core::firewall::{self as dfw, Change, Manager, Rule};
use devbox_core::render;
use devbox_core::setup::{self, DownOptions, Paths, StatusOptions, UpOptions, Yes};
use devbox_core::system::{self as dsys, System};

use crate::config::Config;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::house::Gateway;
use crate::state::StateDir;
use crate::talk::{Question, Steps};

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
/// say with a time (a ban, a rate limit).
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
pub fn places(host: &dyn Host, config: &Config) -> Option<setup::passkey::DevRex> {
    host_config(host, config)?;
    let system = DevboxHost(host);
    setup::passkey::devrex(&system, &Paths::from_env(&system))
}

/// Where devbox's gateway says how it is, at DevRex's address: asleep counts as healthy there.
pub fn health_url(host: &dyn Host, config: &Config) -> Option<String> {
    Some(format!("https://{}{DEV_HEALTH}", places(host, config)?.host))
}

/// DevRex's health address, and the one the gateway has at every name.
const DEV_HEALTH: &str = "/api/v1/health";
const HEALTH: &str = "/__devbox/health";

/// What of DevRex's public name is open to everybody, with no sign-in of Cloudflare's in front: its
/// API, which has a sign-in of its own (computers that are set up call it, and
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

/// What the gateway says of the VM, its sleep and its SSH server (`/__devbox/status`, the answer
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

/// The setting in `moi.db` that holds devbox's keys as last listed, and of which key files.
const KEYS_KEPT: &str = "devbox.keys";

/// From how many weeks without a login a key waits for the user on the screen: as devbox's own list
/// of keys (`moi devbox ssh keys`) begins to say it.
const UNUSED_WEEKS: i64 = 2;

/// The keys let in to the devbox: each one's name and when it last logged in (Unix seconds), where
/// it ever did. devbox lists them (`devbox_core::setup::ssh::keys`), which runs `ssh-keygen` for each:
/// the list is kept in `moi.db` and made again when one of the files it is read from changed.
fn keys_kept(host: &dyn Host, config: &Config, db: &Db) -> Vec<(String, Option<i64>)> {
    if !enabled(host, config) {
        return Vec::new();
    }
    let system = DevboxHost(host);
    let paths = Paths::from_env(&system);
    let of: Vec<String> = [paths.authorized_keys(), paths.gateway_ssh().join("keys-used.json")]
        .iter()
        .map(|path| host.read_to_string(path).unwrap_or_default())
        .collect();
    if let Some(kept) = db.setting(KEYS_KEPT)
        && let Ok(kept) = serde_json::from_str::<serde_json::Value>(&kept)
        && kept["of"] == serde_json::json!(of)
        && let Ok(keys) = serde_json::from_value(kept["keys"].clone())
    {
        return keys;
    }
    let options = setup::ssh::SshOptions { paths };
    let Ok(listed) = setup::ssh::keys(&system, &options) else { return Vec::new() };
    let keys: Vec<(String, Option<i64>)> =
        listed.keys.into_iter().map(|key| (key.name, key.last_used.map(|ms| ms / 1000))).collect();
    db.set_setting(KEYS_KEPT, &serde_json::json!({ "of": of, "keys": keys }).to_string());
    keys
}

/// The keys let in to the devbox that were not used for weeks, each with how many: what the screen
/// asks about. One that never logged in is not said, as devbox's own list says nothing of it, and
/// neither is one the user keeps (`moi keep key:<name>`). Nothing takes a key away but the user.
pub fn unused_keys(host: &dyn Host, config: &Config, db: &Db) -> Vec<(String, i64)> {
    let now = crate::host::unix_seconds(host.now());
    keys_kept(host, config, db)
        .into_iter()
        .filter_map(|(name, used)| Some((name, (now - used?) / (7 * 86_400))))
        .filter(|(name, weeks)| *weeks >= UNUSED_WEEKS && !crate::clean::is_kept(db, &format!("key:{name}")))
        .collect()
}

/// A key's name as one word of a command, quoted only where the shell needs it.
pub(crate) fn key_word(name: &str) -> String {
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "-_.@:".contains(c));
    if plain { name.to_string() } else { crate::ssh::quoted(name) }
}

/// Whether a key let in to the devbox has this name.
pub fn has_key(host: &dyn Host, config: &Config, db: &Db, name: &str) -> bool {
    keys_kept(host, config, db).iter().any(|(key, _)| key == name)
}

/// How the devbox stands on the screen, in devbox's words: asleep since when, or awake and why
/// (what runs, or when it sleeps and what last kept it up); and the addresses the gateway's SSH server has banned that could be the user's.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Seen {
    /// devbox's own line ([`now_kept`]): `asleep since 22:14 UTC, its memory saved`, `awake, running:
    /// cargo; it sleeps 5m after that stops`.
    pub how: Option<String>,
    /// The bans of addresses that could be the user's (`yours`, or the house's); a stranger's is left out.
    pub bans: Vec<devbox_core::setup::ssh::Ban>,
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
    if let Some(status) = status {
        let bans: Vec<devbox_core::setup::ssh::Ban> =
            serde_json::from_value(status["ssh"]["bannedAddresses"].clone()).unwrap_or_default();
        // a stranger's ban is the guard working, as devbox's doctor says: only an address that could
        // be the user's (a let-in key came from it, or it is the house's) shuts a device out, so a
        // scanner's ban is no ✗ and does not count in "I need you"
        seen.bans = bans.into_iter().filter(|ban| ban.yours || ban.house).collect();
    }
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
/// method the moi method of the same name (the embedding contract in devbox's own documentation). Only the types differ,
/// a command with a working directory becomes `env -C <dir> …`, because moi's commands have none, and
/// the file `/dev/stdin` is read through [`Host::stdin_line`].
#[derive(Debug)]
pub struct DevboxHost<'a>(pub &'a dyn Host);

/// The file devbox reads standard input from: here, the host's standard input, line by line.
const STDIN: &str = "/dev/stdin";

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
        // devbox reads standard input as this file (`devbox ssh keys add -`); moi's is the host's
        if path == Path::new(STDIN) {
            let mut text = String::new();
            while let Some(line) = self.0.stdin_line()? {
                text.push_str(&line);
                text.push('\n');
            }
            return Ok(text.into_bytes());
        }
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
// run as `moi devbox`; what is here is moi's part around it: the firewall manager, the SSH host's
// DNS record, the "Devbox updates" monitor, and the errors in moi's terms.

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

/// What moi itself changed in its `moi devbox` commands (the DNS record, the firewall, the monitor), for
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

/// What `moi devbox up` takes: devbox's own options and flags, and moi's DNS settings.
#[derive(Debug, Clone, Default)]
pub struct UpArgs {
    pub options: UpOptions,
    pub flags: UpFlags,
    /// The Cloudflare API token moi keeps the SSH host's record with ([`dns::token`]).
    pub dns_token: Option<crate::config::Secret>,
    /// `--router-port` / `--no-router-port`: whether moi opens the router's port through UPnP.
    pub router_port: Option<bool>,
}

/// devbox's own words for the port it leaves to the user (`devbox_core::router::FORWARD_BEGINS`, after
/// the plan's "left to you: "); moi's UPnP step stands in their place where the router offers that.
/// The line goes on with this server's address or a word on where to find it, and names the
/// gateway's port last: `… to 192.168.1.20 port 2222 (…)`.
fn left_to_you_router(line: &str) -> bool {
    line.trim_start()
        .strip_prefix("left to you: ")
        .is_some_and(|rest| rest.starts_with(devbox_core::router::FORWARD_BEGINS))
}

/// The gateway's port in devbox's router line: the number after its last " port ".
fn router_line_port(line: &str) -> Option<u16> {
    let (_, after) = line.rsplit_once(" port ")?;
    after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// This server's address in devbox's router line, where it names one: an address right after " to ".
fn router_line_address(line: &str) -> Option<String> {
    line.split(" to ")
        .skip(1)
        .filter_map(|after| after.split_whitespace().next())
        .find(|word| word.parse::<std::net::IpAddr>().is_ok())
        .map(str::to_string)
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

/// What moi does about the router's port, as the plan shows it.
#[derive(Debug)]
struct RouterPlan {
    lines: Vec<String>,
    /// The port is to be opened once the plan is agreed to: what the look found, and the gateway's port.
    open: Option<(router::Looked, u16)>,
}

/// How devbox's plan begins its line about the routes of DevRex and the editor on a host where `moi
/// devbox up` ran (devbox reads that from `ssh-host.json`): moi's lines about its public names stand
/// in its place.
const ROUTES_LINE: &str = "moi's routes: ";

/// How devbox's plan begins its line about the SSH host's DNS record under moi; moi's DNS step stands
/// in its place.
const DNS_LINE: &str = "moi's: the DNS record of ";

/// The SSH host's record where moi does not keep it, in devbox's words for it when devbox runs alone
/// (`devbox_core`'s `record_words` is not public): the address asked of api.ipify.org.
fn record_left(host: &dyn Host, name: &str) -> String {
    match dns::public(host).v4 {
        Some(address) => format!(
            "at your DNS provider: an A record for {name} with the address {address}, DNS only (not proxied); if that address changes, a DDNS updater keeps the record current"
        ),
        None => format!(
            "at your DNS provider: an A record for {name} with this server's public address (https://api.ipify.org, opened on the server's network, shows it), DNS only (not proxied)"
        ),
    }
}

/// devbox's plan text with moi's steps in place of its "moi's: the DNS record of …" and
/// "left to you: on your router's port forwarding page …", and the count of changes with moi's added.
fn with_moi(
    text: &str,
    (devbox_changes, ours): (usize, usize),
    dns: Option<&dns::Plan>,
    router: Option<&RouterPlan>,
) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let replaced = match (dns, router) {
            (Some(dns), _) if line.trim_start().starts_with(DNS_LINE) => Some(&dns.lines),
            (_, Some(router)) if left_to_you_router(line) => Some(&router.lines),
            _ => None,
        };
        match replaced {
            Some(lines) => {
                for said in lines {
                    out.push_str("    ");
                    out.push_str(said);
                    out.push('\n');
                }
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    let added = ours + dns.map_or(0, |dns| dns.changes.len()) + usize::from(router.is_some_and(|r| r.open.is_some()));
    let total = devbox_changes + added;
    if total == devbox_changes {
        return if dns.is_none() && router.is_none() { text.to_string() } else { out };
    }
    let count = |n: usize| match n {
        0 => "\nEverything is already up to date.\n".to_string(),
        1 => "\n1 change.\n".to_string(),
        n => format!("\n{n} changes.\n"),
    };
    let (before, after) = (count(devbox_changes), count(total));
    match out.rfind(&before) {
        Some(at) => format!("{}{after}{}", &out[..at], &out[at + before.len()..]),
        None => out,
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
    /// and their cards. Before the first passkey is waited for.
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
            dns: None,
            replace: None,
            router: None,
            router_asked: None,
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

    /// What moi would do about the SSH host's DNS record; `None` where moi has no part in it
    /// (`[devbox] dns = "off"`, or devbox's plan has no record to leave: SSH turned off). A token that is
    /// missing or cannot edit the zone is asked for here, where the plan needs it (not in a dry run, nor
    /// with `--yes`). Left unanswered, `"auto"` leaves the record to the user and says why. Here too,
    /// before the plan is shown, the user is asked whether moi may replace a record that is not its
    /// own; `replace` remembers the answer for this run, so that planning again does not ask again.
    fn dns_plan(
        &self,
        args: &UpArgs,
        planned: &setup::UpReport,
        db: &crate::state::db::Db,
        replace: &mut Option<bool>,
    ) -> Result<Option<(crate::cloudflare::Api, dns::Plan)>, Error> {
        use crate::cloudflare::Api;
        use crate::config::DevboxDns;
        let name = planned.ssh_host.as_str();
        let text = render::human(planned);
        let said = text.lines().map(str::trim_start).find(|l| l.starts_with(DNS_LINE));
        let Some(_) = said.filter(|_| self.config.devbox.dns != DevboxDns::Off && !name.is_empty()) else {
            return Ok(None);
        };
        let explicit = self.config.devbox.dns == DevboxDns::Cloudflare;
        let refused = |token: &crate::config::Secret| Api::new(self.host, token.clone()).lacks_dns(name);
        let mut token = args.dns_token.clone();
        let mut why = match &token {
            None => Some("there is no Cloudflare API token yet".to_string()),
            // Cloudflare not reached: the plan says so, and another token would not help
            Some(token) => refused(token).unwrap_or_default(),
        };
        if let Some(reason) = why.clone().filter(|_| !args.flags.dry_run && !args.flags.yes) {
            let key = crate::cloudflare::token::secret_name(self.host.as_ref(), self.paths);
            let check = |token: &crate::config::Secret| refused(token).unwrap_or_else(|e| Some(e.to_string()));
            let server = &self.config.server.name;
            let typed = match &token {
                // the token moi has: the permission added to it keeps its value, so it is tried again
                Some(stored) => self.retry_token(name, &reason, stored, &key, &check)?,
                None => crate::secret::ask_until_it_works(
                    self.host.as_ref(),
                    self.paths,
                    &key,
                    &dns_token_question(server, name, &reason, None),
                    &check,
                )?,
            };
            if let Some(typed) = typed {
                crate::cloudflare::token::kept(self.host.as_ref(), self.paths)?;
                token = Some(typed);
                why = None;
            }
        }
        let api = Api::new(self.host, token.clone().unwrap_or_else(|| crate::config::Secret::new(String::new())));
        if let Some(why) = why {
            let mut plan = dns::Plan { host: name.to_string(), ..dns::Plan::default() };
            if explicit {
                let why = format!(
                    "[devbox] dns = \"cloudflare\" needs a Cloudflare API token with Zone → DNS → Edit: {why}. `moi devbox up` at a terminal asks for one"
                );
                plan.lines.push(format!("STOP: {why}"));
                plan.stop = Some(why);
            } else {
                plan.lines.push(format!("left to you: {}", record_left(self.host.as_ref(), name)));
                plan.lines.push(format!("  moi does this for you with a Cloudflare API token: {why}. `moi devbox up` at a terminal asks for one, and Enter there leaves the record to you"));
            }
            return Ok(Some((api, plan)));
        }
        let task = crate::ui::current().task("Asking for this server's public address").explain("from api.ipify.org");
        let public = dns::public(self.host.as_ref());
        task.end(public.v4.is_some() || public.v6.is_some(), "no answer");
        let mut writers = dns::ddns_containers(self.host, name);
        // another program that keeps the same record would undo moi's: asked first whether it goes
        if !writers.is_empty() && !args.flags.dry_run && !args.flags.yes {
            let docker = crate::docker::Docker::new(Arc::clone(self.host));
            if crate::cloudflare::rivals::settle(self.host, &docker, &self.state.archive(), name, true).is_ok() {
                writers = dns::ddns_containers(self.host, name);
            }
        }
        // never agreed to by a flag: `--yes`, a dry run and nobody at a terminal leave the record alone
        let mut may = |question: &Question| {
            *replace.get_or_insert_with(|| {
                !args.flags.dry_run
                    && !args.flags.yes
                    && crate::talk::ask_yes_no(self.host.as_ref(), question, false) == Some(true)
            })
        };
        let plan = dns::plan(&api, name, &public, (explicit, &writers), db, &mut may);
        Ok(Some((api, plan)))
    }

    /// What moi does about the router's port: nothing where devbox's plan has no such step or the
    /// user said no; devbox's own step, with what is in the way, where the router offers no UPnP or
    /// forwards the port elsewhere; else moi's step. Asked once, the first time the port is free.
    fn router_plan(
        &self,
        args: &UpArgs,
        planned: &setup::UpReport,
        db: &crate::state::db::Db,
        asked: &mut Option<bool>,
    ) -> Option<RouterPlan> {
        use router::Standing;
        let text = render::human(planned);
        let left = text.lines().map(str::trim_start).find(|l| left_to_you_router(l))?;
        let port = router_line_port(left)?;
        let agreed = args.router_port.or(router::kept(db).agreed);
        if agreed == Some(false) {
            return None;
        }
        let task = crate::ui::current()
            .task("Asking the router whether programs may open its ports (UPnP)")
            .expect(Duration::from_secs(3));
        let looked = router::look(self.host, db, port);
        task.end(true, "");
        let external = router::EXTERNAL;
        let said = |line: String| Some(RouterPlan { lines: vec![line], open: None });
        let by_hand = |note: &str| {
            let mut lines = vec![format!("{left}{note}")];
            lines.extend(
                router_steps(self.host.as_ref(), router_line_address(left).as_deref(), port)
                    .render(crate::talk::width().saturating_sub(4))
                    .lines()
                    .filter(|line| !line.is_empty())
                    .map(str::to_string),
            );
            Some(RouterPlan { lines, open: None })
        };
        match &looked.standing {
            Standing::NoUpnp => by_hand(""),
            Standing::Unknown(why) => by_hand(&format!("\n      (moi could not ask the router over UPnP: {why})")),
            Standing::Ours(_) => said(format!(
                "the router forwards port {external} to this server's port {port}: opened by moi through UPnP; {}",
                match router::kept(db).proof.map(|p| p.reached) {
                    Some(Some(true)) => "reached from outside at the last try",
                    _ => "not yet proven from outside",
                }
            )),
            Standing::Already(_) => said(format!("the router forwards port {external} to this server's port {port}")),
            Standing::Theirs(mapping) => by_hand(&format!(
                "\n      (the router forwards port {external} to {} today: moi changes no forwarding it did not make; change that one on the router)",
                router::theirs(mapping)
            )),
            Standing::Free => {
                let address = looked.router.as_ref().map(|r| r.address.clone()).unwrap_or_default();
                let question = Question::yes_no(
                    format!("Port {external} on your router ({address}), for devbox's SSH"),
                    "Open it, and keep it open?",
                    format!(
                        "the router stays as it is, and moi does not ask again: `ssh devbox` from outside your home works once you forward TCP port {external} to {}:{port} yourself.",
                        looked.client
                    ),
                )
                .now(format!(
                    "your router lets programs on the home network open ports (UPnP), and nothing is forwarded on its port {external}: from outside, `ssh devbox` does not reach this server."
                ))
                .yes(format!(
                    "moi asks the router to forward its port {external} to this server ({}) port {port}, where devbox's gateway answers SSH, named \"{}\" on the router's page. moi's daemon looks every 10 minutes and opens it again when the router dropped it.",
                    looked.client,
                    router::DESCRIPTION
                ))
                .undo("`moi devbox up --no-router-port` closes it and stops keeping it; `moi devbox down` closes it too.");
                let yes = agreed == Some(true)
                    || *asked.get_or_insert_with(|| {
                        args.flags.yes
                            || (!args.flags.dry_run
                                && crate::talk::ask_yes_no(self.host.as_ref(), &question, true) == Some(true))
                    });
                if !yes {
                    if !args.flags.dry_run {
                        router::answer(db, false);
                    }
                    return None;
                }
                Some(RouterPlan {
                    lines: vec![format!(
                        "moi opens port {external} on the router ({address}, through UPnP) to this server's port {port}, then tries it from outside your home"
                    )],
                    open: Some((looked, port)),
                })
            }
        }
    }

    /// The firewall that lets devbox's ports in; `ask`: whether `INPUT` may be asked for (`up`).
    fn manager(&self, ask: bool) -> Result<Arc<dyn Manager>, Error> {
        use crate::firewall::ports::{self, Charge};
        match ports::in_charge(self.host.as_ref(), Some(self.config)) {
            Charge::Nobody => {
                return Err(Error::Usage(
                    "no firewall is in charge of this server: neither firewalld nor ufw runs, and moi does not manage one (firewall.manage is off), so there is nowhere to let devbox's ports (SSH, DevRex and the editor) in.\nStart the firewall this system ships, letting SSH in first (`sudo ufw allow OpenSSH`, then `sudo ufw enable`; or `sudo systemctl enable --now firewalld`), then `moi devbox up` again.".to_string(),
                ));
            }
            // asked at a terminal, for `up` only: `down` has nothing of devbox's in moi's file to take out
            Charge::Moi if crate::firewall::input::missing(self.host.as_ref(), self.config) => {
                let what = ("devbox's ports (SSH, DevRex and the editor)", ", then `moi devbox up` again");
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

/// The question for a Cloudflare API token that may edit the DNS record of devbox's SSH host `name`:
/// `why` says what is wrong with the one there is, `steps` how to fix it at Cloudflare (by default,
/// how to make a token for moi).
pub fn dns_token_question(server: &str, name: &str, why: &str, steps: Option<Steps>) -> Question {
    Question::secret(
        format!("A Cloudflare API token, for the DNS record {name}"),
        "Cloudflare API token (Enter: keep the record yourself)",
        format!(
            "moi leaves the record {name} to you, and devbox is set up all the same: the plan says what it should be. `moi devbox up` asks again."
        ),
    )
    .after_steps(steps.unwrap_or_else(|| crate::cloudflare::token::new_token_for(server, &[crate::cloudflare::token::Scope::Devbox])))
    .now(format!(
        "computers reach devbox's SSH as {name}, which must lead to this server's public address. moi can make that DNS record and keep it current, with a token: {why}."
    ))
    .yes(format!(
        "moi tries the token on {name}'s domain; when it may edit DNS there, moi keeps it (secret {} in secrets.toml) and makes the record, DNS only, which its daemon keeps on this server's address.",
        crate::cloudflare::token::SECRET
    ))
    .undo(format!(
        "`moi devbox down` deletes the record, and `moi secret unset {}` forgets the token",
        crate::cloudflare::token::SECRET
    ))
}

/// The steps on the router when moi cannot open its port: forwarding TCP port 22 to the gateway's
/// `port` on this server (at `client`, where it is known) by hand, on whatever router it is.
pub fn router_steps(host: &dyn Host, client: Option<&str>, port: u16) -> Steps {
    let lan = crate::lan::look(host);
    let client = client
        .map(str::to_string)
        .or_else(|| lan.as_ref().map(|l| l.address.to_string()))
        .unwrap_or_else(|| "this server's address (`hostname -I` shows it)".to_string());
    let page = lan
        .as_ref()
        .and_then(|l| l.gateway)
        .map_or_else(|| "http://192.168.1.1".to_string(), |g| format!("http://{g}"));
    let external = router::EXTERNAL;
    Steps::new(
        format!("On your router: forward TCP port {external} to this server's port {port}"),
        "from a phone on mobile data (not your Wi-Fi), `ssh devbox` reaches devbox; moi cannot look at a router without UPnP itself.",
        format!(
            "check the rule's internal address ({client}) and port ({port}), and that it is switched on; some routers need a restart. If the router's own internet (WAN) address differs from your public address, your provider shares one address among customers (CGNAT) and no forwarding can work: ask the provider for a public address."
        ),
    )
    .why(format!(
        "devbox's SSH (`ssh devbox`) comes in at your home address on port {external}; the router must pass it on to this server, where devbox's gateway listens on port {port}. Your router does not let programs open ports (UPnP), so this is done once by hand."
    ))
    .at("On a computer or phone at home, open the router's page and sign in (its address and login are often on a sticker on the router):", page)
    .step("Find the page for port forwarding. Routers call it Port Forwarding, Virtual Server, NAT or Port Mapping, often under Advanced, Firewall or Security.")
    .careful(
        format!(
            "Add a rule: protocol TCP; external (public, WAN) port {external}; internal (private, LAN) address {client}; internal port {port}; name, if asked: devbox SSH. Save it (some routers need Apply too)."
        ),
        "the internal address must be this server's: a port forwarded elsewhere opens that device to the internet.",
    )
    .step(format!(
        "So that this server keeps {client}, reserve it in the router's DHCP settings (DHCP Reservation, Address Reservation or Static Lease)."
    ))
}

impl Cx<'_> {
    /// The stored token cannot edit the record: the steps that give it the permission (its value
    /// stays), then a choice: try it again, type another, or leave the record to the user.
    fn retry_token(
        &self,
        name: &str,
        reason: &str,
        stored: &crate::config::Secret,
        key: &str,
        check: &dyn Fn(&crate::config::Secret) -> Option<String>,
    ) -> Result<Option<crate::config::Secret>, Error> {
        use crate::cloudflare::{Api, token};
        let server = &self.config.server.name;
        let api = Api::new(self.host, stored.clone());
        let which = match (token::identity(&api), token::try_it(self.host, &api, stored, Some(name))) {
            (Ok(identity), Ok(trial)) => token::recognise(&identity, &trial, server),
            _ => format!("moi's token (made from moi's link it is called “moi ({server})”)"),
        };
        let zone = name.split_once('.').map(|(_, zone)| zone);
        let steps = token::add_permissions_for(server, &which, &[token::DNS.name], zone, &[token::Scope::Devbox]);
        let mut why = reason.to_string();
        for _ in 0..crate::secret::TRIES {
            let choice = crate::talk::Choice::new(
                format!("The Cloudflare API token moi has, for the DNS record {name}"),
                [
                    (
                        "Try the token again",
                        "after the edit at Cloudflare the token keeps its value: moi tries the one it has again"
                            .to_string(),
                    ),
                    ("Type another token", "moi asks for it, tries it and keeps it".to_string()),
                    (
                        "Leave the record to me",
                        format!("moi leaves the record {name} to you, and devbox is set up all the same"),
                    ),
                ],
                0,
            )
            .now(format!(
                "moi has {which}, and it cannot edit {name}: {why}.\n{}",
                steps.render(crate::talk::width().saturating_sub(12)).trim_end()
            ))
            .undo(format!("`moi devbox down` deletes the record; `moi secret unset {key}` forgets the token."));
            match crate::talk::ask_choice(self.host.as_ref(), &choice) {
                Some(0) => match check(stored) {
                    None => return Ok(Some(stored.clone())),
                    Some(still) => why = format!("it still cannot: {still}"),
                },
                Some(1) => {
                    let question = dns_token_question(
                        server,
                        name,
                        &why,
                        Some(token::new_token_for(server, &[token::Scope::Devbox])),
                    );
                    return crate::secret::ask_until_it_works(self.host.as_ref(), self.paths, key, &question, check);
                }
                _ => return Ok(None),
            }
        }
        Ok(None)
    }
}

/// moi's part of `up`, around devbox's: the "Devbox updates" monitor's URL, and the SSH host's DNS
/// record in place of the one devbox leaves to the user.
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
    dns: Option<(crate::cloudflare::Api, dns::Plan)>,
    /// What the user answered when asked whether moi may replace a record that is not its own.
    replace: Option<bool>,
    router: Option<RouterPlan>,
    /// What the user answered about the router's port, for planning again.
    router_asked: Option<bool>,
}

impl MoiUp<'_, '_> {
    /// Try the router's port from outside the home, and say what was found: until a try from
    /// outside reached it, the port is "opened on the router, not yet proven".
    fn prove(&self, port: u16, out: &mut dyn Write) {
        let task = crate::ui::current()
            .task("Trying devbox's SSH port from outside your home")
            .explain("through a small Worker at Cloudflare: a try from inside proves nothing");
        let now = crate::host::unix_seconds(self.cx.host.now());
        let Some(proved) = router::prove(self.cx.host, self.cx.config, self.cx.paths, &self.db, port, now) else {
            task.end(true, "");
            return;
        };
        task.end(!matches!(proved, router::Proved::Removed { .. } | router::Proved::Unreached(_)), "nothing answers");
        let _ = writeln!(out, "Router: {}", proved.line());
        if let router::Proved::Removed { client, port, .. } = &proved {
            let _ = write!(
                out,
                "{}",
                router_steps(self.cx.host.as_ref(), Some(client), *port).render(crate::talk::width())
            );
        }
    }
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
        self.dns = self.cx.dns_plan(self.args, planned, &self.db, &mut self.replace).map_err(|e| e.to_string())?;
        self.router = self.cx.router_plan(self.args, planned, &self.db, &mut self.router_asked);
        let plan = self.dns.as_ref().map(|(_, plan)| plan);
        let opens = usize::from(self.router.as_ref().is_some_and(|r| r.open.is_some()));
        let book = crate::routes::Book::load(&self.db);
        let token = self.args.dns_token.is_some();
        let route = |name: &str| if book.entry(name).is_some() { Some(true) } else { token.then_some(false) };
        let monitor = self.mine && self.cx.config.monitors.kuma.enabled;
        // moi's own lines that change something: the public names, the push monitor
        let ours = under_moi(&text, &route, monitor)
            .lines()
            .filter(|line| {
                let line = line.trim_start();
                line.starts_with("+ moi: make https://") || line.starts_with("+ moi: an Uptime Kuma push monitor")
            })
            .count();
        let mut text =
            under_moi(&with_moi(&text, (planned.changes, ours), plan, self.router.as_ref()), &route, monitor);
        if self.dns.is_none() {
            // devbox says the record is moi's to keep; with `[devbox] dns = "off"` it is the user's
            text = text
                .lines()
                .map(|line| match line.trim_start().strip_prefix(DNS_LINE) {
                    Some(_) => format!("    left to you: {}", record_left(self.cx.host.as_ref(), &planned.ssh_host)),
                    None => line.to_string(),
                })
                .collect::<Vec<_>>()
                .join("\n")
                + if text.ends_with('\n') { "\n" } else { "" };
        }
        Ok(Shown {
            text,
            changes: plan.map_or(0, |plan| plan.changes.len()) + opens + ours,
            stop: plan.and_then(|plan| plan.stop.clone()),
        })
    }

    /// devbox is in place: now what leads to it, and the rest of moi's part. All of it comes before
    /// the first passkey is waited for, whose link opens at DevRex's address.
    fn applied(&mut self, _: &setup::UpReport, out: &mut dyn Write) -> Result<bool, String> {
        let changed = self.reached(out)?;
        let routed = self.cx.routes(self.args.flags.yes, out);
        self.around.after(out);
        Ok(changed || routed)
    }
}

impl MoiUp<'_, '_> {
    /// The router's port and the SSH host's record. Whether something changed.
    fn reached(&mut self, out: &mut dyn Write) -> Result<bool, String> {
        // a forwarding that was there already is tried from outside too
        let opening = self.router.as_ref().is_some_and(|r| r.open.is_some());
        if !opening && self.args.router_port != Some(false) && !self.args.flags.dry_run {
            let record = router::kept(&self.db);
            let port = record.made.as_ref().map(|m| m.port).or(record.proof.as_ref().map(|p| p.port));
            if let Some(port) = port.filter(|p| *p > 0) {
                self.prove(port, out);
            }
        }
        let mut changed = false;
        if self.args.router_port == Some(false) {
            // the user forwards it: what moi opened goes, and the question is not asked again
            for line in router::close(self.cx.host, &self.db, false) {
                let _ = writeln!(out, "Router: {line}");
            }
            router::answer(&self.db, false);
        }
        if let Some((looked, port)) = self.router.as_ref().and_then(|r| r.open.as_ref()) {
            router::answer(&self.db, true);
            // a router that refuses leaves devbox as it is: the step is the user's again, and said
            let task = crate::ui::current()
                .task("Asking the router to open its port")
                .explain("over UPnP, on the home network");
            let why = if self.args.router_port == Some(true) {
                "you passed --router-port"
            } else {
                "you said yes to opening it, at `moi devbox up`"
            };
            match router::open(self.cx.host.as_ref(), &self.db, looked, *port, Some(why)) {
                Ok(_) => {
                    task.end(true, "");
                    changed = true;
                    self.prove(*port, out);
                }
                Err(why) => {
                    task.end(false, "the router refused");
                    let _ = writeln!(out, "Router: it refused to open the port ({why}).");
                    let _ = write!(
                        out,
                        "{}",
                        router_steps(self.cx.host.as_ref(), Some(&looked.client), *port).render(crate::talk::width())
                    );
                }
            }
        }
        let Some((api, plan)) = &self.dns else { return Ok(changed) };
        if plan.changes.is_empty() {
            return Ok(changed);
        }
        let task = crate::ui::current().task(&format!("Writing the DNS record of {} at Cloudflare", plan.host));
        let done = dns::apply(api, plan, &self.db);
        task.end(done.is_ok(), "Cloudflare refused");
        for line in done? {
            let _ = writeln!(out, "{line}");
        }
        Ok(true)
    }
}

/// `moi devbox up`: devbox's `up`, with moi's part ([`MoiUp`]): the firewall manager, the push URL of
/// moi's "Devbox updates" monitor where moi keeps one, the SSH host's DNS record, the router's port, and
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
    let args =
        UpArgs { dns_token: crate::cloudflare::token::of(cx.host.as_ref(), cx.config, cx.paths), ..UpArgs::default() };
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

/// `moi devbox ssh keys …`.
///
/// # Errors
/// devbox's reason why it stopped.
pub fn ssh_keys(cx: &Cx<'_>, keys: Keys<'_>, json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    run(cx.host.as_ref(), |front| commands::ssh_keys(front, keys, json, out))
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
        // `up` has asked for the token already where it had none; a second question for it here would
        // be the same one again
        if crate::cloudflare::token::stored(host.as_ref(), &loaded).is_none() {
            return Err("that takes the Cloudflare API token `moi devbox up` asks for at a terminal".to_string());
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
/// devbox's question, answered by typing its name; `--yes` and no terminal keep it. moi's record of
/// the SSH host goes with the rest: deleted, and nothing put back.
pub fn down(
    cx: &Cx<'_>,
    (dry_run, yes): (bool, bool),
    dns_token: Option<crate::config::Secret>,
    out: &mut dyn Write,
) -> Result<Done, Error> {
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
    for line in router::close(cx.host, &db, dry_run) {
        let _ = writeln!(out, "Router: {line}");
    }
    if let Some(kept) = dns::kept(&db) {
        let Some(token) = dns_token else {
            return Err(failed(
                "down",
                format!(
                    "moi keeps the DNS record of {} and has no Cloudflare API token to delete it with (the secret {}): `moi devbox down` at a terminal asks for it",
                    kept.host,
                    crate::cloudflare::token::SECRET
                ),
            ));
        };
        let api = crate::cloudflare::Api::new(cx.host, token);
        for line in dns::undo(&api, &db, dry_run).map_err(|why| failed("down", why))? {
            let _ = writeln!(out, "DNS: {line}");
        }
    }
    Ok(done)
}

fn failed(command: &str, why: impl std::fmt::Display) -> Error {
    Error::Usage(format!("devbox {command}: {why}"))
}

/// SSH to the VM as data, for the parts of moi that describe the server: the host, the gateway's
/// host key (fingerprint), whether the VM lets the gateway in, and the keys let in by name and
/// fingerprint — never a key, and not when each was last used, which changes by the hour.
pub fn ssh_value(host: &dyn Host) -> Option<serde_json::Value> {
    let system = DevboxHost(host);
    let options = setup::ssh::SshOptions { paths: Paths::from_env(&system) };
    let status = setup::ssh::status(&system, &options).ok()?;
    if status.host.is_empty() {
        return None;
    }
    let keys: Vec<serde_json::Value> = setup::ssh::keys(&system, &options)
        .map(|report| report.keys)
        .unwrap_or_default()
        .into_iter()
        .map(|key| {
            serde_json::json!({ "name": key.name, "kind": key.kind, "fingerprint": key.fingerprint, "paired": key.paired })
        })
        .collect();
    Some(serde_json::json!({
        "host": status.host,
        "host_key": status.host_key,
        "vm_accepts_gateway": status.vm_accepts_gateway,
        "vm_host_key_recorded": status.vm_host_key_recorded,
        "keys": keys,
    }))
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
