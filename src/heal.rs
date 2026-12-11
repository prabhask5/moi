//! Heal rules (`[[heal]]`, ARCHITECTURE.md § Daemon (Heal rules)): what a rule does, its cooldown and
//! the report it adds to the services message. The services check runs the rules it triggers itself
//! (a container off its network, named results failing); the daemon runs the event-triggered ones.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::config::{Action, HealCheck, HealRule, When};
use crate::docker::Docker;
use crate::host::{self, Cmd, Host};
use crate::log::Logger;
use crate::state::StateDir;
use crate::talk::{self, Change, Place};

/// How often a container's health is looked at while waiting for it.
const HEALTH_POLL: Duration = Duration::from_secs(5);
/// Longest a `run` action may take.
const RUN_TIMEOUT: Duration = Duration::from_secs(120);
/// How often a hung network card is reset before the action gives up.
const RESETS: u32 = 3;
/// How long a card that was reset has to send something: the link takes seconds to come up, and a
/// server that asks for its address by DHCP a few more.
const RESET_WAIT: Duration = Duration::from_secs(30);
/// How far back the kernel must have said that a card hangs (it repeats it every few seconds).
const HANG_WINDOW: Duration = Duration::from_secs(60);

/// What a rule needs to act.
#[derive(Debug, Clone)]
pub struct Healer {
    pub host: Arc<dyn Host>,
    pub docker: Docker,
    pub state: StateDir,
    /// `false` for a manual `moi check`: say what would be done, do nothing.
    pub act: bool,
}

impl Healer {
    /// A rule's trigger fired. Returns what to add to the services message, if anything.
    pub fn fire(&self, rule: &HealRule, why: &str) -> Option<String> {
        let name = &rule.name;
        if !self.act {
            return Some(format!("[{name}: not healed by a manual check]"));
        }
        let now = host::unix_seconds(self.host.now());
        // The run is noted before acting: a heal that takes the check past its timeout must still count.
        let log = Logger::new(Arc::clone(&self.host), "moi");
        match self.note_run(name, now, rule.cooldown.map(|c| c.as_secs())) {
            Ok(true) => {}
            Ok(false) => {
                let cooldown = rule.cooldown.map(|c| c.to_string()).unwrap_or_default();
                // said in the journal too, where the heals are: a heal that did not happen must not
                // look like one that was never needed
                log.warn(
                    &format!(
                        "heal {name} not run: {why}, but it ran less than {cooldown} ago (its cooldown); needs a look"
                    ),
                    &[("rule", name)],
                );
                return Some(
                    rule.report_cooldown
                        .clone()
                        .unwrap_or_else(|| format!("[{name}: already tried in the last {cooldown}, needs a look]")),
                );
            }
            Err(e) => return Some(self.failed(rule, &format!("cannot record the run: {e}"))),
        }
        log.info(&format!("heal {name}: {why}"), &[("rule", name)]);
        let because = format!("the heal rule {name}: {why}");
        let done = self.run(&rule.action, &because);
        if done.is_ok() {
            self.record(&rule.action, &because);
        }
        match done {
            Ok(stdout) if rule.report_stdout => {
                let said = stdout.trim();
                (!said.is_empty()).then(|| format!("[{said}; next check confirms]"))
            }
            Ok(_) => Some(rule.report.clone().unwrap_or_else(|| format!("[{name}: healed; next check confirms]"))),
            Err(e) => {
                log.warn(&format!("heal {name} failed: {e}"), &[("rule", name)]);
                Some(self.failed(rule, &e))
            }
        }
    }

    fn failed(&self, rule: &HealRule, error: &str) -> String {
        rule.report_failed.clone().unwrap_or_else(|| format!("[{}: heal failed: {error}]", rule.name))
    }

    /// Record that the rule runs now — unless it ran within its cooldown, in which case nothing is
    /// recorded and `false` comes back.
    fn note_run(&self, rule: &str, now: i64, cooldown: Option<u64>) -> Result<bool, String> {
        let db = self.state.open_db(self.host.as_ref()).map_err(|e| e.to_string())?;
        let last: Option<i64> =
            db.conn().query_row("SELECT last_run FROM heal_cooldowns WHERE rule = ?1", [rule], |r| r.get(0)).ok();
        if let (Some(last), Some(cooldown)) = (last, cooldown)
            && now.saturating_sub(last) < i64::try_from(cooldown).unwrap_or(i64::MAX)
        {
            return Ok(false);
        }
        db.conn()
            .execute("INSERT INTO heal_cooldowns (rule, last_run) VALUES (?1, ?2) ON CONFLICT(rule) DO UPDATE SET last_run = excluded.last_run", (rule, now))
            .map_err(|e| e.to_string())?;
        Ok(true)
    }

    /// What an action that worked changed, for the summary and `moi log` (`compose_up` records its own).
    fn record(&self, action: &Action, why: &str) {
        let change = match action {
            Action::NetworkConnect { network_connect: target } => {
                Change::new(Place::Server, format!("the container {}", target.container), why)
                    .before(format!("not on the network {}", target.network))
                    .after(format!("connected to {}", target.network))
                    .undo(format!("`docker network disconnect {} {}`", target.network, target.container))
            }
            Action::Restart { restart, then_restart, .. } => {
                let all: Vec<&str> = restart.iter().chain(then_restart).map(String::as_str).collect();
                Change::new(Place::Server, format!("the containers {}", all.join(", ")), why)
                    .before("running, with the fault")
                    .after("restarted")
                    .undo("none needed: a restart keeps their data and settings")
            }
            Action::Run { run } => Change::new(Place::Server, format!("`{run}`"), why)
                .after("ran, and finished without an error")
                .undo("what the command did is the heal rule's own: undo it by hand if needed"),
            Action::ComposeUp { .. } => return,
            Action::ResetNetwork { reset_network: interface } => {
                Change::new(Place::Server, format!("the network card {interface}"), why)
                    .before("hung: it sent nothing")
                    .after("reset (`ethtool -r`, like pulling its cable for a moment): it sends again")
                    .undo("none needed: its settings are as they were")
            }
        };
        talk::changed(self.host.as_ref(), change);
    }

    /// Do what the rule says. Returns the stdout of a `run` action.
    fn run(&self, action: &Action, why: &str) -> Result<String, String> {
        match action {
            Action::NetworkConnect { network_connect: target } => {
                self.docker.network_connect(&target.network, &target.container).map_err(|e| e.to_string())?;
                Ok(String::new())
            }
            Action::Restart { restart, wait_healthy, then_restart } => {
                for container in restart {
                    self.docker.restart(container).map_err(|e| e.to_string())?;
                }
                if let Some(wait) = wait_healthy {
                    // the dependants are restarted even if it never gets healthy
                    let mut waited = Duration::ZERO;
                    while !self.healthy(&wait.container) && waited < wait.timeout.as_duration() {
                        self.host.sleep(HEALTH_POLL);
                        waited += HEALTH_POLL;
                    }
                }
                for container in then_restart {
                    self.docker.restart(container).map_err(|e| e.to_string())?;
                }
                Ok(String::new())
            }
            Action::Run { run } => {
                let mut words = run.split_whitespace();
                let program = words.next().unwrap_or_default();
                let out = self
                    .host
                    .run(&Cmd::new(program).args(words).timeout(RUN_TIMEOUT))
                    .map_err(|e| format!("cannot run {program}: {e}"))?;
                if out.timed_out {
                    return Err(format!("{program} timed out after {}s", RUN_TIMEOUT.as_secs()));
                }
                if out.status != 0 {
                    return Err(format!("{program} exited with status {}", out.status));
                }
                Ok(out.stdout_str().into_owned())
            }
            Action::ComposeUp { compose_up: dir } => self.compose_up(dir, why).map(|()| String::new()),
            Action::ResetNetwork { reset_network: interface } => self.reset_network(interface).map(|()| String::new()),
        }
    }

    /// `docker compose up -d` in a project directory. Compose has no API of its own: the `docker compose`
    /// plugin is the interface.
    pub fn compose_up(&self, dir: &str, why: &str) -> Result<(), String> {
        let cmd = Cmd::new("docker").args(["compose", "--project-directory", dir, "up", "-d"]).timeout(RUN_TIMEOUT);
        let out = self.host.run(&cmd).map_err(|e| format!("cannot run docker compose: {e}"))?;
        if out.timed_out || out.status != 0 {
            let said = out.stderr_str();
            return Err(format!(
                "docker compose up in {dir} failed: {}",
                said.lines().last().unwrap_or("no output").trim()
            ));
        }
        talk::changed(
            self.host.as_ref(),
            Change::new(Place::Server, format!("the Compose project in {dir}"), why)
                .before("not all of its containers running")
                .after("brought up (`docker compose up -d`)")
                .undo(format!("`docker compose --project-directory {dir} stop`")),
        );
        Ok(())
    }

    /// Restart a network card the way pulling its cable does, until it sends again. `ethtool -r` and not
    /// `ip link set down`: the interface stays configured, and whoever manages it sees a link that was
    /// gone for a moment.
    fn reset_network(&self, interface: &str) -> Result<(), String> {
        let host = self.host.as_ref();
        for _ in 0..RESETS {
            let before = packets_sent(host, interface).ok_or_else(|| format!("there is no interface {interface}"))?;
            let cmd = Cmd::new("ethtool").args(["-r", interface]).timeout(RUN_TIMEOUT);
            let out = host.run(&cmd).map_err(|e| format!("cannot run ethtool (`sudo moi doctor` installs it): {e}"))?;
            if !out.success() {
                let said = out.stderr_str();
                return Err(format!(
                    "ethtool -r {interface} failed: {}",
                    said.lines().last().unwrap_or("no output").trim()
                ));
            }
            let mut waited = Duration::ZERO;
            while waited < RESET_WAIT {
                host.sleep(HEALTH_POLL);
                waited += HEALTH_POLL;
                // any other number: some drivers start counting again
                if packets_sent(host, interface).is_some_and(|now| now != before) {
                    return Ok(());
                }
            }
        }
        Err(format!("{interface} still sends nothing after {RESETS} resets"))
    }

    /// Whether a rule must act: its container is not on the network (or gone), its network card is one
    /// the kernel says hangs. A rule without such a condition always must.
    pub fn needed(&self, rule: &HealRule) -> bool {
        if let When::NetworkHang(interface) = &rule.when
            && !hangs(self.host.as_ref(), interface)
        {
            return false;
        }
        match &rule.check {
            Some(HealCheck::ContainerOnNetwork(want)) => {
                on_network(&self.docker, &want.container, Some(&want.network)).is_none()
            }
            None => true,
        }
    }

    /// A rule fired outside a services run (a Docker event, a changed file): act, and keep the report
    /// for the next services message.
    pub fn fire_and_queue(&self, rule: &HealRule, why: &str) -> Option<String> {
        let report = self.fire(rule, why)?;
        if let Ok(db) = self.state.open_db(self.host.as_ref()) {
            let mut waiting = pending(&db);
            // a fault that lasts is reported once per message, however often its rule fired
            if !waiting.contains(&report) {
                waiting.push(report.clone());
            }
            let _ = db.conn().execute(
                "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
                (PENDING, serde_json::to_string(&waiting).unwrap_or_default()),
            );
        }
        Some(report)
    }

    /// Healthy by its own health check; a container without one is healthy when it runs.
    fn healthy(&self, container: &str) -> bool {
        let Ok(c) = self.docker.container(container) else { return false };
        match c["State"]["Health"]["Status"].as_str() {
            Some(status) => status == "healthy",
            None => c["State"]["Running"].as_bool().unwrap_or(false),
        }
    }
}

const PENDING: &str = "heal.pending_reports";

/// Reports of rules that fired since the last services run.
pub fn pending(db: &crate::state::db::Db) -> Vec<String> {
    db.conn()
        .query_row("SELECT value FROM settings WHERE key = ?1", [PENDING], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|json| serde_json::from_str(&json).ok())
        .unwrap_or_default()
}

/// Forget the waiting reports (they went into a services message).
pub fn clear_pending(db: &crate::state::db::Db) {
    let _ = db.conn().execute("DELETE FROM settings WHERE key = ?1", [PENDING]);
}

/// Packets an interface has sent since it came up, as its driver counts them.
pub fn packets_sent(host: &dyn Host, interface: &str) -> Option<u64> {
    let path = format!("/sys/class/net/{interface}/statistics/tx_packets");
    host.read_to_string(Path::new(&path)).ok()?.trim().parse().ok()
}

/// Whether the kernel says now that this interface's card hangs.
fn hangs(host: &dyn Host, interface: &str) -> bool {
    let interface = interface.to_lowercase();
    crate::checks::kernel_log_matches(host, HANG_WINDOW, |line| says_hang(line, &interface)) > 0
}

/// A line (lower-cased) in which a driver or the kernel's transmit watchdog says that this interface is
/// stuck:
/// - `e1000e 0000:00:1f.6 eno1: Detected Hardware Unit Hang:` (Intel's other drivers: `Detected Tx Unit Hang`)
/// - `r8169 0000:03:00.0 enp3s0: NETDEV WATCHDOG: CPU: 2: transmit queue 0 timed out 5012 ms`
/// - `NETDEV WATCHDOG: eno1 (e1000e): transmit queue 0 timed out` (older kernels)
fn says_hang(line: &str, interface: &str) -> bool {
    let by_interface = line.split_once(&format!(" {interface}: ")).is_some_and(|(_, said)| {
        said.starts_with("netdev watchdog") || said.starts_with("detected ") && said.contains(" unit hang")
    });
    by_interface || line.contains(&format!("netdev watchdog: {interface} ("))
}

/// The address of a container on a network (any of its networks when none is named).
pub fn on_network(docker: &Docker, container: &str, network: Option<&str>) -> Option<String> {
    let inspected = docker.container(container).ok()?;
    let networks = inspected["NetworkSettings"]["Networks"].as_object()?;
    let ip = |n: &serde_json::Value| n["IPAddress"].as_str().filter(|ip| !ip.is_empty()).map(str::to_string);
    match network {
        Some(name) => networks.get(name).and_then(ip),
        None => networks.values().find_map(ip),
    }
}
