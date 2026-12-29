//! The screen `moi` shows without a command, and at login (ARCHITECTURE.md § The screen).
//!
//! Two halves. The daemon [`write`]s the [`Facts`] only root can know to [`FACTS`] after each job; [`show`]
//! reads them as any user, adds what changes by the second (CPU, memory, temperature, uptime) and draws
//! for the width there is. Drawing asks nobody and waits for nothing, so a login is never held up.

pub mod draw;
pub mod login;
pub mod turns;

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::checks;
use crate::config::Config;
use crate::daemon::zone::Zone;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{self, Host};
use crate::redact::Masker;
use crate::restore::verify;
use crate::state::StateDir;
use crate::state::db::Db;

/// What the daemon knows, for everyone on the server to read: no secrets (masked), gone with a reboot.
pub const FACTS: &str = "/run/moi/screen.json";

const DAY: i64 = 86_400;
/// How far back "lately" looks, and how much of it is shown.
pub(crate) const LATELY: i64 = 2 * DAY;
const EVENTS: usize = 5;
/// Hours in a graph, one column each.
const HOURS: usize = 24;
/// A disk that hangs must not hold up the rest.
const DISK_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    /// When this was written.
    pub at: i64,
    /// From when on nothing new means that something is wrong with moi itself.
    pub stale_at: i64,
    /// The daemon's process.
    pub pid: Option<u32>,
    /// When that process started (unix seconds): written at its start, before it has looked at
    /// anything, so that a service taking its first look is not taken for one that does no work.
    #[serde(skip_serializing_if = "is_zero")]
    pub started: i64,
    pub server: String,
    pub address: Option<String>,
    /// The kernel's CPU counters at `at`: the difference to now is the true average since.
    pub cpu: Option<(u64, u64)>,
    /// Where each vital becomes a problem.
    pub limits: BTreeMap<String, u64>,
    /// Vitals over their limit that are no problem now: a full swap that nobody reads back.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub calm: Vec<String>,
    /// The last 24 hours of each vital, one average per hour, the latest last; `None` where nothing ran.
    pub graphs: BTreeMap<String, Vec<Option<u64>>>,
    /// How many checks are on, and how many of them have not run yet.
    pub checks: usize,
    pub unchecked: usize,
    pub problems: Vec<Problem>,
    pub disks: Vec<Disk>,
    pub services: Vec<Service>,
    pub lately: Vec<Event>,
    pub waiting: Vec<Waiting>,
    /// A boot that still settles: said first, and never "All is well".
    #[serde(skip_serializing_if = "Option::is_none")]
    pub starting: Option<Starting>,
}

#[allow(clippy::trivially_copy_pass_by_ref)]
fn is_zero(seconds: &i64) -> bool {
    *seconds == 0
}

/// A boot that still settles: until its limit, what is not back yet is starting, not broken.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Starting {
    /// When the daemon first started after the boot.
    pub since: i64,
    /// What the last look found: how much is back, of how much, and what is not yet. No look yet: 0 of 0.
    pub back: usize,
    pub total: usize,
    pub still: Vec<String>,
}

/// Something that wants the user.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Problem {
    pub what: String,
    pub since: Option<i64>,
    /// The command to go on with.
    pub command: String,
}

/// Something that is not broken, and the user's to do or decide.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Waiting {
    /// Reads on into the command where there is one: `1 gap in` `moi audit`.
    pub what: String,
    /// The command to go on with; empty where moi has none.
    pub command: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Disk {
    pub mount: String,
    /// In percent, as `df` counts; `None` when the file system did not answer.
    pub used: Option<u64>,
    pub bytes: u64,
    pub limit: u64,
    /// What the storage check last said about the disk under it (`31C`, `asleep`).
    pub note: String,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    Good,
    Bad,
    /// Off, asleep: as it should be, and not running.
    Resting,
    /// moi could not find out. Never shown as good.
    #[default]
    Unknown,
}

/// One thing that works, or does not. A part of moi that has something to say here adds one in
/// [`services`]; the screen lays them out by itself.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Service {
    pub name: String,
    pub state: State,
    pub says: String,
    /// A moment that belongs to it (the last backup), shown before what it says.
    pub at: Option<i64>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Event {
    pub at: i64,
    pub what: String,
}

/// What changes by the second, read by whoever looks.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Live {
    pub now: i64,
    pub system: String,
    pub uptime: Option<u64>,
    /// Processor, memory, swap (percent) and heat (°C), as far as the machine has them.
    pub vitals: BTreeMap<String, u64>,
    /// Whether the daemon that wrote the facts still runs.
    pub running: bool,
}

/// One recorded run of a check.
struct Run {
    at: i64,
    up: bool,
    message: String,
}

fn runs(db: &Db, check: &str) -> Vec<Run> {
    let read = || -> rusqlite::Result<Vec<Run>> {
        db.conn()
            .prepare("SELECT at, status, message FROM check_results WHERE check_name = ?1 ORDER BY id")?
            .query_map([check], |r| Ok(Run { at: r.get(0)?, up: r.get::<_, String>(1)? == "up", message: r.get(2)? }))?
            .collect()
    };
    read().unwrap_or_default()
}

/// A check's message without the words that only say that it is one.
fn complaint(message: &str) -> String {
    let message = message.split(" | ").next().unwrap_or(message);
    let message = ["Failing: ", "Problem: "].iter().find_map(|p| message.strip_prefix(p)).unwrap_or(message);
    message.trim().to_string()
}

/// `CPU 24%, RAM 29%, swap 39%, CPU 65C`, the numbers of the resources message (a contract).
fn vitals_in(message: &str) -> Vec<(&'static str, u64)> {
    let numbers = message.rsplit(" | ").next().unwrap_or(message);
    let numbers = numbers.strip_prefix("OK: ").unwrap_or(numbers);
    numbers
        .split(", ")
        .filter_map(|part| {
            let (name, value) = part.split_once(' ')?;
            let name = match (name, value.ends_with('C')) {
                ("CPU", true) => "heat",
                ("CPU", false) => "processor",
                ("RAM", _) => "memory",
                ("swap", _) => "swap",
                _ => return None,
            };
            // `90% idle` is a swap that is full and nobody reads back
            let value = value.trim_end_matches(" idle");
            Some((name, value.trim_end_matches(['%', 'C']).parse().ok()?))
        })
        .collect()
}

fn graphs(runs: &[Run], now: i64) -> BTreeMap<String, Vec<Option<u64>>> {
    let mut sums: BTreeMap<String, Vec<(u64, u64)>> = BTreeMap::new();
    for run in runs {
        let hours_ago = (now - run.at).div_euclid(3600);
        let Some(slot) = usize::try_from(hours_ago).ok().filter(|h| *h < HOURS).map(|h| HOURS - 1 - h) else {
            continue;
        };
        for (name, value) in vitals_in(&run.message) {
            let sum = &mut sums.entry(name.to_string()).or_insert_with(|| vec![(0, 0); HOURS])[slot];
            *sum = (sum.0 + value, sum.1 + 1);
        }
    }
    sums.into_iter()
        .map(|(name, slots)| (name, slots.into_iter().map(|(sum, count)| sum.checked_div(count)).collect()))
        .collect()
}

/// The server's address on its own network: the one on the interface the default route leaves by.
fn address(host: &dyn Host) -> Option<String> {
    let hex = |s: &str| u32::from_str_radix(s, 16).ok().map(u32::swap_bytes);
    let routes = host.read_to_string(Path::new("/proc/net/route")).ok()?;
    let rows: Vec<Vec<&str>> = routes.lines().skip(1).map(|l| l.split_whitespace().collect()).collect();
    let out = rows.iter().find(|r| r.get(1) == Some(&"00000000") && r.get(7) == Some(&"00000000"))?.first()?;
    let networks: Vec<(u32, u32)> = rows
        .iter()
        .filter(|r| r.first() == Some(out))
        .filter_map(|r| Some((hex(r.get(1)?)?, hex(r.get(7)?)?)))
        .filter(|(_, mask)| *mask != 0 && *mask != u32::MAX)
        .collect();
    let trie = host.read_to_string(Path::new("/proc/net/fib_trie")).ok()?;
    let mut last = None;
    for line in trie.lines() {
        if let Some(found) = line.trim().strip_prefix("|-- ") {
            last = found.parse::<std::net::Ipv4Addr>().ok();
        } else if line.trim() == "/32 host LOCAL"
            && let Some(ip) = last
            && networks.iter().any(|(network, mask)| u32::from(ip) & mask == *network)
        {
            return Some(ip.to_string());
        }
    }
    None
}

fn disks(host: &Arc<dyn Host>, config: &Config, storage: Option<&Run>) -> Vec<Disk> {
    let mut mounts = config.checks.storage.mounts.clone();
    if !mounts.iter().any(|m| m == "/") {
        mounts.insert(0, "/".to_string());
    }
    let mounted = crate::snapshot::mounts(host.as_ref());
    mounts
        .into_iter()
        .map(|mount| {
            let path = PathBuf::from(&mount);
            let usage = turns::ask(host, &mount, DISK_TIMEOUT, move |h| h.statvfs(&path)).and_then(Result::ok);
            // df's numbers: used / (used + available to users), rounded up
            let used = usage.as_ref().and_then(|u| {
                let used = u.blocks.saturating_sub(u.blocks_free);
                let total = used + u.blocks_available;
                (total > 0).then(|| (used * 100).div_ceil(total))
            });
            let note = mounted
                .iter()
                .rfind(|m| m.target == mount)
                .and_then(|m| m.source.strip_prefix("/dev/"))
                .and_then(|device| {
                    // `OK: nvme0n1 34C, sda asleep, …`; a partition's name starts with its disk's
                    let message = storage.filter(|run| run.up)?.message.strip_prefix("OK: ")?;
                    message.split(", ").filter_map(|part| part.split_once(' ')).find(|(disk, says)| {
                        !disk.starts_with('/') && device.starts_with(disk) && !says.ends_with("worn")
                    })
                })
                .map(|(_, says)| says.to_string())
                .unwrap_or_default();
            Disk {
                mount,
                used,
                bytes: usage.map_or(0, |u| u.blocks.saturating_mul(u.block_size)),
                limit: u64::from(config.checks.storage.disk_limit),
                note,
            }
        })
        .collect()
}

/// `17 app, 10 edge checks OK` → 10.
fn edge_count(message: &str) -> Option<u64> {
    let before = message.split(" edge").next().filter(|b| b.len() < message.len())?;
    before.rsplit(' ').next()?.parse().ok()
}

/// How many entries of a failing check's message are sites.
fn sites_failing(message: &str) -> usize {
    message.split_whitespace().filter(|w| w.starts_with("public:") || w.starts_with("traefik-lan:")).count()
}

/// Whether a failing services message names anything besides the sites and the firewall, which have lines
/// of their own.
fn apps_failing(message: &str) -> bool {
    let elsewhere = ["public:", "traefik-lan:", "firewall (", ";"];
    complaint(message)
        .split(") ")
        .any(|entry| !entry.trim().is_empty() && !elsewhere.iter().any(|e| entry.trim_start().starts_with(e)))
}

/// Everything that works or does not, in the order it is shown.
fn services(
    host: &Arc<dyn Host>,
    config: &Config,
    db: &Db,
    latest: &BTreeMap<String, Run>,
    wrong: usize,
) -> Vec<Service> {
    let mut out: Vec<Service> = Vec::new();
    let mut add = |name: &str, state: State, says: String, at: Option<i64>| {
        out.push(Service { name: name.to_string(), state, says, at });
    };
    let good = |ok: bool| if ok { State::Good } else { State::Bad };
    // a run during a boot's settling: neither good nor bad yet
    let starting = |run: &Run| run.message.starts_with("starting after a reboot");
    if config.checks.services.common.enabled {
        let containers = Docker::new(Arc::clone(host)).with_timeout(DISK_TIMEOUT).containers(false);
        let checked = latest.get("services");
        match containers {
            Err(_) => add("containers", State::Bad, "Docker does not answer".to_string(), None),
            Ok(running) => {
                // the sites have a line of their own below
                let state = checked.map_or(State::Unknown, |run| {
                    if starting(run) { State::Unknown } else { good(run.up || !apps_failing(&run.message)) }
                });
                // never a ✗ without its reason: the check's own word comes with the count
                let says = match (state, checked) {
                    (State::Bad, Some(run)) => format!("{} running; {}", running.len(), complaint(&run.message)),
                    (State::Unknown, Some(run)) if starting(run) => {
                        format!("{} running; {}", running.len(), run.message.split(": ").next().unwrap_or_default())
                    }
                    _ => format!("{} running", running.len()),
                };
                add("containers", state, says, None);
            }
        }
    }
    // the DNS server of the house, as the daemon's last look found it: everybody at home depends on it
    let house = crate::house::kept(db);
    if house.in_use {
        match &house.dns {
            Some(dns) if dns.ok => add("dns", State::Good, "AdGuard answers".to_string(), None),
            Some(_) => add("dns", State::Bad, "AdGuard does not answer".to_string(), None),
            None => add("dns", State::Unknown, "not looked at yet".to_string(), None),
        }
    }
    // moi's own names, as the daemon's last look at them left them; and what the edge check found of
    // every site the proxy serves
    let names = crate::routes::Book::load(db).names;
    let own = (!names.is_empty()).then(|| {
        let (public, home) = names.iter().fold((0, 0), |(p, h), e| if e.public { (p + 1, h) } else { (p, h + 1) });
        let broken = names.iter().filter(|e| e.problem.is_some()).count();
        let mut says = format!("{home} at home, {public} public");
        if broken > 0 {
            says.push_str(&format!(", {broken} not working"));
        }
        (broken, says)
    });
    if config.checks.edge.enabled {
        let run = latest.get("edge").or_else(|| latest.get("services"));
        let failing = run.map_or(0, |run| sites_failing(&run.message));
        let (state, says) = match (run, &own) {
            (Some(_), _) if failing > 0 => (State::Bad, format!("{failing} not answering")),
            (_, Some((broken, says))) => (good(*broken == 0), says.clone()),
            (None, None) => (State::Unknown, "not checked yet".to_string()),
            (Some(run), None) => (
                State::Good,
                edge_count(&run.message).map_or_else(|| "answering".to_string(), |n| format!("{n} answering")),
            ),
        };
        add("sites", state, says, None);
    } else if let Some((broken, says)) = own {
        add("sites", good(broken == 0), says, None);
    }
    if config.backup.enabled {
        let last: Option<(i64, String)> = db
            .conn()
            .query_row("SELECT at, status FROM backup_runs ORDER BY id DESC LIMIT 1", [], |r| {
                Ok((r.get(0)?, r.get(1)?))
            })
            .ok();
        match last {
            Some((at, status)) if status == "ok" => add("backup", State::Good, String::new(), Some(at)),
            Some((at, _)) => add("backup", State::Bad, "failed".to_string(), Some(at)),
            None => add("backup", State::Unknown, "none yet".to_string(), None),
        }
        if config.backup.drill.is_some() {
            match job(db, "drill") {
                Some((at, status)) if status == "ok" => add("drill", State::Good, "restored".to_string(), Some(at)),
                Some((at, _)) => add("drill", State::Bad, "failed".to_string(), Some(at)),
                None => add("drill", State::Unknown, "none yet".to_string(), None),
            }
        }
    }
    if config.monitors.kuma.enabled {
        // what the last look at Uptime Kuma left behind: the screen never asks Kuma itself
        let made = crate::monitors::bindings(db).unwrap_or_default();
        let paused = made.iter().filter(|b| b.paused_by_moi).count();
        let kept =
            if paused > 0 { format!("{} kept, {paused} paused", made.len()) } else { format!("{} kept", made.len()) };
        match crate::monitors::standing(db) {
            _ if made.is_empty() => add("monitors", State::Unknown, "none yet".to_string(), None),
            None => add("monitors", State::Unknown, "not looked at yet".to_string(), None),
            Some(last) if !last.reached => {
                add("monitors", State::Unknown, "Uptime Kuma does not answer".to_string(), None)
            }
            Some(last) if last.failed > 0 => add("monitors", State::Bad, format!("{} not changed", last.failed), None),
            Some(_) => add("monitors", State::Good, kept, None),
        }
    }
    // where alerts go, as the last look at Uptime Kuma stored it; without Kuma nobody is told at all
    let told = crate::monitors::who_is_told(config, db);
    if !told.unknown {
        let state = if told.places.is_empty() { State::Unknown } else { State::Good };
        let says = if told.places.is_empty() { format!("{} is told", told.sentence()) } else { told.sentence() };
        add("alerts", state, says, None);
    }
    if let Some(elapsed) = verify::settling(host.as_ref(), db) {
        add("last boot", State::Unknown, verify::starting(elapsed), None);
    } else if let Some(boot) = verify::last(db) {
        let says = format!("{} of {} checks", boot.total - boot.failed.len().min(boot.total), boot.total);
        // the time beside it is the boot's: the verdict can be of a look long after it
        let at = crate::boot::booted(host.as_ref()).unwrap_or(boot.at);
        add("last boot", good(boot.failed.is_empty()), says, Some(at));
    }
    // a firewall of the system's own: what the last look at it stored (the daily job, the boot, and
    // every port moi opens or closes); the screen asks no firewall itself
    let theirs = crate::firewall::ports::standing(db).filter(|standing| standing.in_charge.theirs());
    if let Some(standing) = theirs {
        match &standing.problem {
            Some(_) => add("firewall", State::Unknown, format!("{} does not answer", standing.in_charge.name()), None),
            None => add("firewall", State::Good, standing.phrase(), None),
        }
    } else if !config.checks.edge.firewall_required.is_empty()
        && let Some(run) = latest.get("edge").or_else(|| latest.get("services"))
    {
        let missing = run.message.contains("firewall (missing");
        add("firewall", good(!missing), if missing { "rules missing" } else { "in place" }.to_string(), None);
    }
    if let Some(running) = crate::devbox::awake(host, config, db) {
        // what its gateway says is wrong counts awake and asleep: each problem is among the problems.
        // Asleep or awake is Incus's word, as `devbox status` has it; the gateway says since when, or
        // why it is up, in the few words one line holds: `moi devbox status` has the rest.
        let seen = crate::devbox::seen(host, config, db);
        let how = match running {
            Some(true) => seen.how.as_deref().and_then(crate::devbox::brief).unwrap_or_else(|| "awake".into()),
            // always with since when: devbox's own line where it has the time, else the gateway's
            // record of the stop in the server's zone, and said too where nothing has it
            Some(false) => {
                let devboxs = seen.how.as_deref().filter(|how| how.starts_with("asleep since"));
                devboxs.and_then(crate::devbox::brief).unwrap_or_else(|| match seen.asleep_since {
                    Some(at) => format!("asleep since {}", crate::devbox::zone(host.as_ref()).clock(at)),
                    None => "asleep, since when is not known".into(),
                })
            }
            None => "unknown".to_string(),
        };
        // each problem is a line of its own among the problems, in its own words: this line says how
        // the devbox is, asleep being as fine as awake, and a count of problems is never a failure
        // that nothing names
        let wrong = wrong + seen.bans.len();
        let how = match wrong {
            0 => how,
            n => format!("{how}; {} below", draw::count(n, "problem", "problems")),
        };
        match running {
            Some(true) => add("devbox", State::Good, how, None),
            Some(false) => add("devbox", State::Resting, how, None),
            None => add("devbox", State::Unknown, how, None),
        }
    }
    // Beszel, as the daemon's last look found it: the hub, the agent and the relay in one line; a
    // devbox that sleeps is paused there, which is not a problem
    if config.beszel.enabled {
        match crate::beszel::standing(db) {
            Some(standing) => match standing.problem() {
                Some(problem) => add("metrics", State::Bad, problem, None),
                None => add("metrics", State::Good, standing.parts(), None),
            },
            None => add("metrics", State::Unknown, "not looked at yet".to_string(), None),
        }
    }
    // the tunnel and the user's own checks; the built-in ones are the lines above, the vitals and the disks
    for check in checks::enabled(config) {
        let name = check.name();
        if ["resources", "storage", "services", "edge"].contains(&name.as_str()) {
            continue;
        }
        // one line for the tunnel: SSH comes in through it, and whatever else it carries
        let shown = if name == "ssh" { "tunnel" } else { name.as_str() };
        match latest.get(&name) {
            Some(run) if starting(run) => {
                add(shown, State::Unknown, run.message.split(": ").next().unwrap_or_default().to_string(), None);
            }
            Some(run) => {
                add(shown, good(run.up), if run.up { "ok".to_string() } else { complaint(&run.message) }, None);
            }
            None => add(shown, State::Unknown, "not checked yet".to_string(), None),
        }
    }
    // until the start's limit, what does not answer may still be starting: no ✗ beside "starting",
    // and no "not answering" counted from a check's message that begins with "starting after a reboot"
    if let Some(elapsed) = verify::settling(host.as_ref(), db) {
        for service in out.iter_mut().filter(|s| s.state == State::Bad && MAY_START.contains(&s.name.as_str())) {
            service.state = State::Unknown;
            service.says = format!("{}; {}", service.says, verify::starting(elapsed));
        }
    }
    out
}

/// The lines whose ✗ may be something that still starts after a boot: what runs in containers or
/// answers through them. A backup or a drill that failed did so before the boot.
const MAY_START: [&str; 7] = ["containers", "dns", "sites", "monitors", "firewall", "metrics", "tunnel"];

/// When a job last ran, and how it ended.
fn job(db: &Db, name: &str) -> Option<(i64, String)> {
    db.conn()
        .query_row("SELECT last_run, last_status FROM schedule_runs WHERE job = ?1", [name], |r| {
            Ok((r.get(0)?, r.get::<_, Option<String>>(1)?.unwrap_or_default()))
        })
        .ok()
}

/// `### 2026-11-26 17:02 — changed: /etc/hosts`, a line of the history.
/// A line of the history's [`crate::state::history::CHANGES`]: `<RFC 3339 time>\t<subject>`.
fn change(line: &str) -> Option<Event> {
    let (when, what) = line.split_once('\t')?;
    let at = host::parse_rfc3339(when)?;
    Some(Event { at: host::unix_seconds(at), what: what.to_string() })
}

/// What happened in the last days, the latest first.
fn lately(host: &dyn Host, state: &StateDir, db: &Db, checked: &BTreeMap<String, Vec<Run>>, now: i64) -> Vec<Event> {
    let mut events: Vec<Event> = Vec::new();
    for (name, runs) in checked {
        for pair in runs.windows(2) {
            let what = match (pair[0].up, pair[1].up) {
                (true, false) => format!("{name}: {}", complaint(&pair[1].message)),
                (false, true) => format!("{name}: fine again"),
                _ => continue,
            };
            events.push(Event { at: pair[1].at, what });
        }
    }
    let mut query = |sql: &str, say: &dyn Fn(String, i64) -> String| {
        let rows = || -> rusqlite::Result<Vec<Event>> {
            db.conn()
                .prepare(sql)?
                .query_map([now - LATELY], |r| Ok(Event { at: r.get(0)?, what: say(r.get(1)?, r.get(2)?) }))?
                .collect()
        };
        events.extend(rows().unwrap_or_default());
    };
    query("SELECT at, status, duration_s FROM backup_runs WHERE at > ?1", &|status, seconds| {
        if status == "ok" {
            let took = crate::ui::duration(Duration::from_secs(u64::try_from(seconds).unwrap_or(0)));
            format!("backup finished in {took}")
        } else {
            "backup failed".to_string()
        }
    });
    for (at, what) in crate::updates::lately(db, now - LATELY) {
        events.push(Event { at, what });
    }
    // the repairs heal rules made by themselves, and how each ended
    for repair in crate::heal::repairs(db) {
        let what = match (repair.fixed, repair.needs_look) {
            (Some(_), false) if !repair.told => format!("{} repaired by itself: moi {}", repair.failed, repair.did),
            (_, true) => format!("{}: moi {}, and it did not fix it", repair.failed, repair.did),
            _ => format!("healed: {}", repair.rule),
        };
        events.push(Event { at: repair.at, what });
    }
    // a pull request's preview that does not start: worth a line, never a problem (the pull request is
    // where its author looks)
    let previews = crate::checks::services::previews_failed(db);
    for (app, at) in previews.into_values().filter(|(_, at)| *at > now - LATELY) {
        events.push(Event { at, what: format!("a preview of {app} does not start") });
    }
    // names that came and went, as the look that made or removed them wrote down; many at one moment
    // (the first look, a proxy that came back) are one line
    let mut names: BTreeMap<(i64, bool), Vec<String>> = BTreeMap::new();
    for event in crate::routes::Book::load(db).lately {
        names.entry((event.at, event.came)).or_default().push(event.name);
    }
    for ((at, came), names) in names {
        let what = match (names.as_slice(), came) {
            ([one], true) => format!("{one} answers now"),
            ([one], false) => format!("{one} is gone"),
            (many, true) => format!("{} names answer now", many.len()),
            (many, false) => format!("{} names are gone", many.len()),
        };
        events.push(Event { at, what });
    }
    // the cleanup of the daily job: what it removed, or why it did not run
    if let Some(daily) = crate::clean::last_daily(db) {
        if !daily.skipped.is_empty() {
            events.push(Event {
                at: daily.at,
                what: format!(
                    "the cleanup did not run: {}; it runs after the next backup that succeeds",
                    daily.skipped
                ),
            });
        } else if daily.removed > 0 {
            events.push(Event {
                at: daily.at,
                what: format!(
                    "cleaned up: {} {}, {}; `moi log clean` lists them",
                    daily.removed,
                    if daily.removed == 1 { "thing" } else { "things" },
                    crate::audit::human(daily.freed)
                ),
            });
        }
    }
    let log = host.read_to_string(&state.volatile().join(crate::state::history::CHANGES)).unwrap_or_default();
    events.extend(log.lines().filter_map(change));
    // devbox's updates, from its own record of them
    for update in crate::devbox::updates(host) {
        if let Some(at) = host::parse_rfc3339(&update.time) {
            events.push(Event { at: host::unix_seconds(at), what: crate::devbox::updated(&update) });
        }
    }
    events.retain(|e| e.at > now - LATELY && e.at <= now);
    events.sort_by(|a, b| b.at.cmp(&a.at).then_with(|| a.what.cmp(&b.what)));
    events.truncate(EVENTS);
    events
}

fn problems(
    host: &dyn Host,
    config: &Config,
    db: &Db,
    checked: &BTreeMap<String, Vec<Run>>,
    now: i64,
    starting: bool,
) -> Vec<Problem> {
    let mut out = Vec::new();
    for check in checks::enabled(config) {
        let name = check.name();
        let runs = checked.get(&name).map_or(&[][..], Vec::as_slice);
        if let Some(last) = runs.last().filter(|run| !run.up) {
            let since = runs.iter().rev().take_while(|run| !run.up).last().map(|run| run.at);
            out.push(Problem {
                what: format!("{name}: {}", complaint(&last.message)),
                since,
                command: format!("moi check {name}"),
            });
        }
    }
    // something else keeps changing what moi keeps: a DNS record, or the reports of a push monitor
    for what in crate::cloudflare::rivals::fights(db, now) {
        out.push(Problem { what, since: None, command: "moi status".to_string() });
    }
    for what in crate::monitors::foreign(db) {
        out.push(Problem { what, since: None, command: crate::monitors::FOREIGN_SEEN_WITH.to_string() });
    }
    // (a name that does not answer while a boot settles may be behind a proxy that is not up yet: 6V)
    for wrong in crate::routes::recheck::kept(db).into_iter().filter(|_| !starting) {
        out.push(Problem { what: wrong.line(), since: None, command: wrong.command() });
    }
    // the last boot's verdict, until the next boot is being judged
    if let Some(boot) = verify::last(db)
        && !boot.failed.is_empty()
        && !starting
    {
        out.push(Problem {
            what: format!("not back since the last boot: {}", boot.failed.join("; ")),
            since: Some(boot.at),
            command: "moi verify".to_string(),
        });
    }
    if config.backup.enabled {
        let failed: Option<(i64, String)> = db
            .conn()
            .query_row("SELECT at, message, status FROM backup_runs ORDER BY id DESC LIMIT 1", [], |r| {
                Ok((r.get::<_, String>(2)? != "ok").then_some((r.get(0)?, r.get(1)?)))
            })
            .ok()
            .flatten();
        if let Some((at, message)) = failed {
            out.push(Problem {
                what: format!("backup: {message}"),
                since: Some(at),
                command: "moi backup".to_string(),
            });
        }
        if let Some((at, last)) = crate::backup::progress::late(host, db) {
            let long = |seconds: i64| crate::ui::duration(Duration::from_secs(u64::try_from(seconds).unwrap_or(0)));
            let before = last.map_or_else(String::new, |last| format!(", and the last one took {}", long(last)));
            out.push(Problem {
                what: format!(
                    "a backup that does not end: it has been running for {}{before}; an update of moi waits for it",
                    long(now - at)
                ),
                since: Some(at),
                command: "systemctl restart moi".to_string(),
            });
        }
    }
    // what the last look at Cloudflare stored (the daemon's daily one, or `moi cloudflare status`): a
    // piece that is gone or wrong and could not be put right, a permission the token lacks
    if let Some(found) = crate::cloudflare::standing(db)
        && let Some(first) = found.problems.first()
    {
        let more = match found.problems.len() - 1 {
            0 => String::new(),
            n => format!(" (and {n} more)"),
        };
        out.push(Problem {
            what: format!("Cloudflare: {first}{more}"),
            since: found.since,
            command: "moi cloudflare status".to_string(),
        });
    }
    // an upload the R2 guard refused, as the backup that met it stored it
    if let Some((since, why)) = crate::cloudflare::r2::standing(db).and_then(|view| view.refused) {
        out.push(Problem {
            what: format!("the backup was not copied to R2: moi checks R2's usage before each upload to stay within the free plan, and that check stopped it: {why}"),
            since: Some(since),
            command: "moi cloudflare status".to_string(),
        });
    }
    // the cards in Homepage, where the last look could not write them (§ Homepage cards): Homepage
    // itself is a container, and has no line of its own
    let cards = crate::homepage::cards::Record::load(db);
    if let (true, Some(why)) = (config.homepage.on(), &cards.problem) {
        out.push(Problem {
            what: format!("Homepage: moi cannot write its cards: {why}"),
            since: (cards.since > 0).then_some(cards.since),
            command: "moi init homepage".to_string(),
        });
    }
    // a name of moi's that does not work, as the daemon's last look at the names found
    let book = crate::routes::Book::load(db);
    if let Some(why) = book.stopped.as_ref().filter(|_| !starting) {
        out.push(Problem { what: format!("names: {why}"), since: None, command: "moi route list".to_string() });
    }
    for entry in book.names.iter().filter(|_| !starting) {
        if let Some(why) = &entry.problem {
            out.push(Problem {
                what: format!("{}: {why}", entry.name),
                since: None,
                command: format!("moi route test {}", entry.name),
            });
        }
    }
    // the house: its DNS server, the certificate for the names answered at home, devbox's port
    let house = crate::house::kept(db);
    if let Some(dns) = house.dns.as_ref().filter(|dns| house.in_use && !dns.ok && !starting) {
        out.push(Problem { what: dns.said.clone(), since: Some(dns.since), command: "moi init adguard".to_string() });
    }
    if let Some((address, since)) = house.lease.as_ref().filter(|_| house.in_use) {
        out.push(Problem {
            what: format!("this server's address {address} is a lease from AdGuard Home, which runs on it: after a restart where AdGuard Home comes up late, nothing at home has an address"),
            since: Some(*since),
            command: "moi init adguard".to_string(),
        });
    }
    let certificate = crate::certificate::kept(db);
    if let Some(days) = certificate.days_left(now).filter(|days| *days <= crate::certificate::PROBLEM_DAYS) {
        out.push(Problem {
            what: format!(
                "the certificate for {} {} and was not renewed{}",
                certificate.names.join(", "),
                if days < 0 {
                    "has run out".to_string()
                } else {
                    format!("runs out in {}", draw::count(usize::try_from(days).unwrap_or(0), "day", "days"))
                },
                certificate.problem.as_ref().map(|why| format!(": {why}")).unwrap_or_default()
            ),
            since: Some(certificate.tried).filter(|tried| *tried > 0),
            command: "moi certificate renew".to_string(),
        });
    }
    if let Some((why, since)) = crate::devbox::router::kept(db).problem {
        out.push(Problem { what: why, since: Some(since), command: "moi devbox up".to_string() });
    }
    // the other jobs: the command that runs the job again, which says why it fails; the boot's
    // tasks are said in `moi status`
    for (name, what, command) in [
        ("drill", "the backup could not be restored in the drill", "moi backup --drill"),
        ("daily", "the daily snapshot failed", "moi snapshot"),
        ("snapshot", "the last snapshot failed", "moi snapshot"),
        ("boot", "the tasks after the boot failed", "moi status"),
        ("devbox:dns", "devbox's DNS record could not be kept current", "moi devbox up"),
    ] {
        let on = name != "drill" || (config.backup.enabled && config.backup.drill.is_some());
        if let Some((at, _)) = job(db, name).filter(|(_, status)| on && status == "failed") {
            out.push(Problem { what: what.to_string(), since: Some(at), command: command.to_string() });
        }
    }
    out
}

/// What waits for the user, in the order it is shown.
fn waiting(host: &dyn Host, config: &Config, state: &StateDir, db: &Db) -> Vec<Waiting> {
    let mut out = Vec::new();
    // an app of the user's that does not fit moi, and whether moi's own replaces it: what the
    // daemon's last look stored
    out.extend(crate::fit::waiting(db).into_iter().map(|(what, command)| Waiting { what, command }));
    let mut add = |what: String, command: &str| out.push(Waiting { what, command: command.to_string() });
    let read = |path: &Path| host.read_to_string(path).unwrap_or_default();
    // Debian and Ubuntu leave the first two, zypper the third; dnf and pacman leave no file, and the
    // screen runs no command to ask
    if ["/run/reboot-required", "/var/run/reboot-required", "/run/reboot-needed"]
        .iter()
        .any(|path| host.exists(Path::new(path)))
    {
        add("a restart, with".to_string(), "sudo reboot");
    }
    // what the system counted by itself (Ubuntu, Debian with update-notifier), or what its package
    // manager told the daily job from the lists it had; moi refreshes no lists
    let system = crate::system::detect(host);
    let updates = system
        .manager()
        .and_then(|manager| manager.updates_counted(host))
        .or_else(|| db.setting(crate::system::packages::UPDATES)?.parse().ok())
        .unwrap_or(0);
    if updates > 0 {
        let upgrade = system.family.map(crate::system::Family::upgrade).unwrap_or_default();
        let what = draw::count(updates, "update", "updates");
        add(if upgrade.is_empty() { what } else { format!("{what}, with") }, upgrade);
    }
    // what the routes job found waiting for the user's word
    let names: Vec<String> =
        db.setting(crate::routes::lan::WAITING).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    if !names.is_empty() {
        add(format!("{} about names, asked by", draw::count(names.len(), "question", "questions")), "moi doctor");
    }
    let report = read(&state.audit());
    let gaps: Vec<&str> = report.lines().filter(|l| l.starts_with("- ✗")).collect();
    // one gap whose line names one command of moi's: that command closes it, and is the one to name
    let closes: Vec<&str> = match gaps.as_slice() {
        [one] => one.split('`').skip(1).step_by(2).filter(|c| c.starts_with("moi ") && *c != "moi audit").collect(),
        _ => Vec::new(),
    };
    match (gaps.len(), closes.as_slice()) {
        (0, _) => {}
        (1, [command]) => add("1 gap in moi audit, closed by".to_string(), command),
        (n, _) => add(format!("{} in", draw::count(n, "gap", "gaps")), "moi audit"),
    }
    // what the daemon's last look at the shared network found, and its daily look at what is left over
    if let Some(network) =
        crate::network::standing(db).filter(|n| config.network.shared.as_deref() == Some(n.network.as_str()))
        && !network.off.is_empty()
    {
        add(
            format!("{} off the shared network, see", draw::count(network.off.len(), "web page", "web pages")),
            "moi init network",
        );
    }
    // a certificate that should have been renewed by now, or was never made: the daemon tries again
    // twice a day, and from a week before the end it is a problem
    let certificate = crate::certificate::kept(db);
    let now = host::unix_seconds(host.now());
    match certificate.days_left(now) {
        Some(days) if days > crate::certificate::PROBLEM_DAYS && days <= crate::certificate::WAITING_DAYS => {
            let days = draw::count(usize::try_from(days).unwrap_or(0), "day", "days");
            add(format!("the certificate runs out in {days} and was not renewed, see"), "moi certificate status");
        }
        None if certificate.problem.is_some() => {
            add("the certificate for the names at home could not be made, see".to_string(), "moi certificate status");
        }
        _ => {}
    }
    // what is nobody's and still works waits for one answer each; the rest goes by itself
    if let Some(left) = crate::clean::standing(db).filter(|left| left.asked > 0) {
        add(
            format!(
                "{} left over, nobody's, that still {}: say whether {} with",
                left.asked,
                if left.asked == 1 { "works" } else { "work" },
                if left.asked == 1 { "it stays" } else { "each stays" }
            ),
            "moi doctor",
        );
    }
    if crate::monitors::who_is_told(config, db).nobody().is_some() {
        add(format!("{}: say who with", crate::monitors::NOBODY), "moi init monitors");
    }
    // the monitors moi may not decide about, as the last look at them found; and the ones it paused
    // while their target is gone, with the day each is deleted
    if config.monitors.kuma.enabled {
        for paused in crate::monitors::paused(host, db) {
            let it = &paused.it;
            match &paused.on {
                Some(day) => add(
                    format!("the monitor of {it} paused, deleted on {day} unless it is back, see"),
                    "moi monitors list",
                ),
                None => add(
                    format!("the monitor of {it} paused while {}: delete it with", paused.while_),
                    "moi monitors sync",
                ),
            }
        }
        for case in crate::monitors::standing(db).map(|last| last.undecided).unwrap_or_default() {
            add(case, "moi monitors sync");
        }
    }
    // Beszel: the devbox's agent that needs `moi devbox up`, a login the hub no longer takes
    if config.beszel.enabled {
        for (what, command) in crate::beszel::standing(db).map(|last| last.waiting).unwrap_or_default() {
            add(what, &command);
        }
    }
    // an app with something newer that moi does not take by itself
    for (what, command) in crate::updates::waiting(config, db) {
        add(what, &command);
    }
    // a release of moi that was put back
    if let Some((what, command)) = crate::update::waiting(host, state) {
        add(what, &command);
    }
    // a reverse proxy that came after moi's own: only one can have the ports
    if let Some(other) = crate::proxy::own::standing(db) {
        add(format!("two reverse proxies, moi's Traefik and {other}: say which carries the names with"), "moi doctor");
    }
    // devbox 2 waits for a public name that only moi can make: its nightly update leaves it alone
    if crate::devbox::enabled(host, config)
        && let Some(tag) = crate::devbox::behind(host)
    {
        add(
            format!("devbox {tag} is installed; the next one brings DevRex, whose public name moi makes with"),
            "moi devbox update",
        );
    }
    // a key into the devbox that nothing logged in with for weeks: a computer that is gone
    for (name, weeks) in crate::devbox::unused_keys(host, config, db) {
        add(
            format!(
                "the devbox key {name}, not used for {weeks} weeks (keep it, and say no more: `moi keep {}`): if its device is gone, take it away with",
                crate::devbox::key_word(&format!("key:{name}"))
            ),
            &format!("moi devbox ssh keys remove {}", crate::devbox::key_word(&name)),
        );
    }
    // Cloudflare's free limits, as the daily look and the last backup found them: never asked here
    if let Some(view) = crate::cloudflare::r2::standing(db) {
        for (what, left) in view.close() {
            add(format!("R2 close to the free limit: {left} of {what} left, see"), "moi cloudflare status");
        }
    }
    // the bucket the backups went to before, while nobody said what becomes of it
    if let Some(old) = crate::cloudflare::r2::Buckets::load(db).old.filter(|old| !old.kept) {
        add(format!("the old backup bucket {} is still there: decide with", old.bucket), "moi cloudflare r2");
    }
    out
}

/// What the daemon knows now.
pub fn gather(host: &Arc<dyn Host>, config: &Config, state: &StateDir, db: &Db, masker: &Masker) -> Facts {
    let h = host.as_ref();
    let now = host::unix_seconds(h.now());
    let enabled = checks::enabled(config);
    let checked: BTreeMap<String, Vec<Run>> = enabled.iter().map(|c| (c.name(), runs(db, &c.name()))).collect();
    let mut latest: BTreeMap<String, Run> = BTreeMap::new();
    for (name, runs) in &checked {
        if let Some(run) = runs.last() {
            latest.insert(name.clone(), Run { at: run.at, up: run.up, message: run.message.clone() });
        }
    }
    let often = enabled.iter().map(|c| c.interval(config).as_secs()).min().unwrap_or(3600);
    let limits = &config.checks.resources;
    // asked once, with a time limit: the line among the services and the problems say the same
    let devbox = crate::devbox::problems_kept(host, config, db).unwrap_or_default();
    let swap_busy = latest.get("resources").is_some_and(|run| run.message.contains(checks::SWAP_READ_BACK));
    let mut facts = Facts {
        at: now,
        stale_at: now + i64::try_from(often * 3).unwrap_or(i64::MAX / 2).max(900),
        pid: None,
        started: 0,
        server: config.server.name.clone(),
        address: address(h),
        cpu: checks::cpu_counters(h),
        limits: [
            ("processor", limits.cpu_limit),
            ("memory", limits.mem_limit),
            ("swap", limits.swap_limit),
            ("heat", limits.temp_limit),
        ]
        .map(|(name, limit)| (name.to_string(), u64::from(limit)))
        .into(),
        calm: if swap_busy { Vec::new() } else { vec!["swap".to_string()] },
        graphs: graphs(checked.get("resources").map_or(&[][..], Vec::as_slice), now),
        checks: enabled.len(),
        unchecked: checked.values().filter(|runs| runs.is_empty()).count(),
        problems: {
            let mut all = problems(h, config, db, &checked, now, verify::settling(h, db).is_some());
            for problem in all.iter_mut().filter(|problem| problem.what.contains(checks::SWAP_READ_BACK)) {
                if let Some(helps) = checks::swappiness_helps(h) {
                    problem.what.push_str(&format!("; {helps}"));
                }
                problem.command = "moi doctor".to_string();
            }
            // a part in use that cannot work on this system (§ The system, Parts)
            let system = crate::system::detect(host.as_ref());
            // who is in charge of the firewall is what the daemon's last look stored
            let charge = crate::firewall::ports::standing(db).map(|standing| standing.in_charge);
            for part in crate::system::parts::survey_knowing(host.as_ref(), &system, Some(config), charge) {
                if part.broken() {
                    let why = part.why.as_deref().unwrap_or("it does not work here");
                    all.push(Problem {
                        what: format!("{}: {why}", part.title),
                        since: None,
                        // what moi can install, `--fix` installs; what cannot be here, doctor says why
                        command: if part.install.is_empty() { "moi doctor" } else { "moi doctor --fix" }.into(),
                    });
                }
            }
            // an address the gateway's SSH server has banned: devices behind it cannot get in
            if crate::devbox::enabled(host.as_ref(), config) {
                let zone = crate::devbox::zone(host.as_ref());
                for ban in crate::devbox::seen(host, config, db).bans {
                    all.push(Problem {
                        what: format!("devbox's SSH has banned {}", ban.sentence(&zone)),
                        since: None,
                        command: format!("moi devbox ssh unban {}", ban.address),
                    });
                }
                // the VM's sleeps write its memory to the disk: past what devbox thinks a day may
                // write, its warning, with the idle time that makes it sleep less often
                if let Some((what, command)) = crate::devbox::sleeps_warning(host.as_ref(), config, db) {
                    all.push(Problem { what: format!("devbox: {what}"), since: None, command });
                }
            }
            // what devbox's gateway says is wrong: a storage pool that is nearly full, a VM that does not answer
            for problem in &devbox {
                all.push(Problem {
                    what: format!("devbox: {problem}"),
                    since: None,
                    command: "moi devbox doctor".into(),
                });
            }
            all
        },
        disks: disks(host, config, latest.get("storage")),
        services: services(host, config, db, &latest, devbox.len()),
        lately: lately(h, state, db, &checked, now),
        waiting: waiting(h, config, state, db),
        starting: None,
    };
    if let Some((since, look)) = verify::starting_look(h, db) {
        let look = look.unwrap_or_default();
        // before the first look at the boot, the lines themselves say what still starts
        let still = if look.total == 0 {
            facts
                .services
                .iter()
                .filter(|s| {
                    s.state == State::Unknown && s.name != "last boot" && s.says.contains("starting after a reboot")
                })
                .map(|s| s.name.clone())
                .collect()
        } else {
            look.still.iter().map(|what| masker.mask(what)).collect()
        };
        facts.starting = Some(Starting { since, back: look.back, total: look.total, still });
    }
    for text in facts
        .problems
        .iter_mut()
        .map(|p| &mut p.what)
        .chain(facts.lately.iter_mut().map(|e| &mut e.what))
        .chain(facts.services.iter_mut().map(|s| &mut s.says))
        .chain(facts.waiting.iter_mut().map(|w| &mut w.what))
    {
        *text = masker.mask(text);
    }
    facts
}

/// Write the facts for whoever looks next. `daemon`: written by the daemon, which says so; a command that
/// changed something keeps the daemon's mark as it is.
pub fn write(
    host: &Arc<dyn Host>,
    config: &Config,
    config_path: &Path,
    state: &StateDir,
    masker: &Masker,
    daemon: bool,
) -> Result<(), Error> {
    let db = state.open_db(host.as_ref())?;
    let mut facts = gather(host, config, state, &db, masker);
    // the recovery card's secrets, until the user says they are kept elsewhere
    if crate::bundle::reminder(host.as_ref(), config, config_path, &db).is_some() {
        facts.waiting.push(Waiting {
            what: "the recovery card's secrets to keep elsewhere, see".to_string(),
            command: "moi recovery-card".to_string(),
        });
    }
    let before = read(host.as_ref());
    facts.pid = if daemon { own_pid(host.as_ref()) } else { before.as_ref().and_then(|before| before.pid) };
    facts.started = before.map_or(0, |before| before.started);
    put(host.as_ref(), &facts)
}

fn own_pid(host: &dyn Host) -> Option<u32> {
    host.read_link(Path::new("/proc/self")).ok().and_then(|pid| pid.to_str()?.parse().ok())
}

fn put(host: &dyn Host, facts: &Facts) -> Result<(), Error> {
    let failed = |e| Error::host(format!("cannot write {FACTS}"), e);
    host.create_dir_all(Path::new("/run/moi"), 0o755).map_err(failed)?;
    host.write(Path::new(FACTS), &serde_json::to_vec(facts).unwrap_or_default(), 0o644).map_err(failed)
}

/// The daemon started at `now`: said at once, before its first job has ended and anything is known.
/// What an earlier daemon wrote stays as it is (it is as old as it says), under this process: until
/// the first job ends, the screen neither says that nothing does the work (right after a boot, when
/// `/run` is empty) nor that the service stopped (after a restart, when the old process is gone).
///
/// # Errors
/// When the facts cannot be written.
pub fn started(host: &Arc<dyn Host>, now: i64) -> Result<(), Error> {
    let h = host.as_ref();
    let mut facts = read(h).unwrap_or_else(|| Facts { server: host::short_hostname(h), ..Facts::default() });
    facts.pid = own_pid(h);
    facts.started = now;
    put(h, &facts)
}

pub fn read(host: &dyn Host) -> Option<Facts> {
    serde_json::from_str(&host.read_to_string(Path::new(FACTS)).ok()?).ok()
}

/// What can be read by anyone, at once.
pub fn live(host: &dyn Host, facts: Option<&Facts>) -> Live {
    let read = |path: &str| host.read_to_string(Path::new(path)).unwrap_or_default();
    let mut vitals = BTreeMap::new();
    let mut put = |name: &str, value: Option<u64>| {
        if let Some(value) = value {
            vitals.insert(name.to_string(), value);
        }
    };
    let last = |name: &str| facts.and_then(|f| f.graphs.get(name)?.iter().rev().find_map(|v| *v));
    let since = facts.and_then(|f| f.cpu).zip(checks::cpu_counters(host));
    put("processor", since.and_then(|(before, now)| checks::cpu_percent(before, now)).or_else(|| last("processor")));
    let (memory, swap) = checks::memory_percent(host);
    put("memory", memory);
    put("swap", swap);
    put("heat", checks::cpu_temperature(host).and_then(|t| u64::try_from(t).ok()));
    let system = read("/etc/os-release")
        .lines()
        .find_map(|l| l.strip_prefix("PRETTY_NAME="))
        .map(|name| name.trim_matches('"').to_string())
        .unwrap_or_default();
    // where other people's processes are hidden (`hidepid`), not seeing one says nothing: then init is hidden too
    let gone = |pid: u32| host.exists(Path::new("/proc/1")) && !host.exists(Path::new(&format!("/proc/{pid}")));
    Live {
        now: host::unix_seconds(host.now()),
        system,
        uptime: read("/proc/uptime").split('.').next().and_then(|s| s.parse().ok()),
        vitals,
        running: facts.is_some_and(|f| !f.pid.is_some_and(gone)),
    }
}

/// The screen, for this terminal.
pub fn show(host: &dyn Host, style: crate::ui::Style) -> String {
    let facts = read(host);
    let live = live(host, facts.as_ref());
    let facts = facts.unwrap_or_else(|| Facts { server: host::short_hostname(host), ..Facts::default() });
    draw::screen(&facts, &live, &crate::daemon::zone::load(host), style)
}

/// `19:40`, `yesterday 19:40`, `Dec 5 19:40`.
pub(crate) fn when(at: i64, now: i64, zone: &Zone) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let local = zone.to_local(at);
    let time = host::format_rfc3339(UNIX_EPOCH + Duration::from_secs(u64::try_from(local).unwrap_or(0)));
    let clock = time.get(11..16).unwrap_or_default();
    let day = local.div_euclid(DAY);
    match zone.to_local(now).div_euclid(DAY) - day {
        0 => clock.to_string(),
        1 => format!("yesterday {clock}"),
        _ => {
            let (_, month, day) = host::civil_from_days(day);
            let month = usize::try_from(month).ok().and_then(|m| MONTHS.get(m.checked_sub(1)?)).unwrap_or(&"");
            format!("{month} {day} {clock}")
        }
    }
}
