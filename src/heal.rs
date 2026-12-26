//! Heal rules (`[[heal]]`, ARCHITECTURE.md § Daemon (Heal rules)): what a rule does, its cooldown and
//! the report it adds to the services message. The services check runs the rules it triggers itself
//! (a container off its network, named results failing); the daemon runs the event-triggered ones.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::config::{Action, HealCheck, HealRule, Tell, When};
use crate::daemon::zone::Zone;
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

/// What became of a rule that fired.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fired {
    /// A manual `moi check`: nothing was done.
    Manual,
    /// It ran within its cooldown, so it did not run again.
    Cooldown,
    /// Its action failed.
    Failed,
    /// Its action ran and finished.
    Ran,
}

/// A rule that fired: what became of it, and what it adds to the services message.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Heal {
    pub fired: Fired,
    pub report: Option<String>,
    /// What it did, in words: "restarted vpn with downloader and indexer".
    pub did: String,
}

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
    /// A rule's trigger fired because `failed` failed (the names of the services check, a container,
    /// a network card): act, record what changed with why, and keep the repair ([`Repair`]) so that the
    /// user is told of it as the rule says ([`crate::config::Tell`]).
    pub fn heal(&self, rule: &HealRule, why: &str, failed: &str) -> Heal {
        let name = &rule.name;
        let did = did(&rule.action);
        let heal = |fired, report| Heal { fired, report, did: did.clone() };
        if !self.act {
            return heal(Fired::Manual, Some(format!("[{name}: not healed by a manual check]")));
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
                // a repair that ran and did not fix it needs a look
                self.update_repairs(|repairs| {
                    if let Some(open) = repairs.iter_mut().rev().find(|r| r.rule == *name && r.fixed.is_none()) {
                        open.needs_look = true;
                    }
                });
                return heal(
                    Fired::Cooldown,
                    Some(
                        rule.report_cooldown
                            .clone()
                            .unwrap_or_else(|| format!("[{name}: already tried in the last {cooldown}, needs a look]")),
                    ),
                );
            }
            Err(e) => return heal(Fired::Failed, Some(self.failed(rule, &format!("cannot record the run: {e}")))),
        }
        log.info(&format!("heal {name}: {why}"), &[("rule", name)]);
        let because = format!("{why}; the heal rule {name} {}", what_it_does(&rule.action));
        let before = self.states(&rule.action);
        let done = self.run(&rule.action, &because);
        if done.is_ok() {
            self.record(&rule.action, &because, &before);
            let repair = Repair {
                rule: name.clone(),
                at: now,
                failed: failed.to_string(),
                did: did.clone(),
                told: false,
                needs_look: false,
                fixed: None,
                seen: false,
            };
            self.update_repairs(|repairs| repairs.push(repair));
        }
        match done {
            Ok(stdout) if rule.report_stdout => {
                let said = stdout.trim();
                heal(Fired::Ran, (!said.is_empty()).then(|| format!("[{said}; next check confirms]")))
            }
            Ok(_) => heal(
                Fired::Ran,
                Some(rule.report.clone().unwrap_or_else(|| format!("[{name}: healed; next check confirms]"))),
            ),
            Err(e) => {
                log.warn(&format!("heal {name} failed: {e}"), &[("rule", name)]);
                heal(Fired::Failed, Some(self.failed(rule, &e)))
            }
        }
    }

    /// What became of the newest repair of a rule that is still open.
    pub fn settle(&self, rule: &str, settled: Settled) {
        let now = host::unix_seconds(self.host.now());
        self.update_repairs(|repairs| {
            let Some(open) = repairs.iter_mut().rev().find(|r| r.rule == rule && r.fixed.is_none()) else { return };
            match settled {
                Settled::Fixed => open.fixed = Some(now),
                Settled::Told => open.told = true,
                Settled::NeedsLook => {
                    open.told = true;
                    open.needs_look = true;
                }
            }
        });
    }

    /// The "up" of the repairs a "down" told of, now that the check passes: each is fixed, and says what
    /// fixed it.
    pub fn healthy_again(&self) -> Vec<String> {
        let now = host::unix_seconds(self.host.now());
        let zone = crate::daemon::zone::load(self.host.as_ref());
        let mut said = Vec::new();
        self.update_repairs(|repairs| {
            for open in repairs.iter_mut().filter(|r| r.told && r.fixed.is_none()) {
                said.push(open.healthy_again(&zone, now));
                open.fixed = Some(now);
            }
        });
        said
    }

    /// Change the repairs kept in `moi.db`.
    pub fn update_repairs(&self, change: impl FnOnce(&mut Vec<Repair>)) {
        if let Ok(db) = self.state.open_db(self.host.as_ref()) {
            change_repairs(&db, change);
        }
    }

    /// How each container an action restarts is before it: "running, unhealthy".
    fn states(&self, action: &Action) -> Vec<(String, String)> {
        match action {
            Action::Restart { restart, then_restart, .. } => {
                restart.iter().chain(then_restart).map(|c| (c.clone(), self.state_of(c))).collect()
            }
            _ => Vec::new(),
        }
    }

    /// A container's state in words: "running, unhealthy", "running", "exited", "gone".
    fn state_of(&self, container: &str) -> String {
        let Ok(c) = self.docker.container(container) else { return "gone".to_string() };
        let status = c["State"]["Status"].as_str().unwrap_or("unknown");
        match c["State"]["Health"]["Status"].as_str() {
            Some(health) if !health.is_empty() => format!("{status}, {health}"),
            _ => status.to_string(),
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

    /// What an action that worked changed, for the summary and `moi log` (`compose_up` records its own):
    /// a restart, each container from how it was (`before`) to how it is.
    fn record(&self, action: &Action, why: &str, before: &[(String, String)]) {
        if let Action::Restart { .. } = action {
            for (container, was) in before {
                let now = self.state_of(container);
                talk::changed(
                    self.host.as_ref(),
                    Change::new(Place::Server, format!("the container {container}"), why)
                        .before(was.clone())
                        .after(format!("restarted, {now}"))
                        .undo("none needed: a restart keeps its data and settings"),
                );
            }
            return;
        }
        let change = match action {
            Action::NetworkConnect { network_connect: target } => {
                Change::new(Place::Server, format!("the container {}", target.container), why)
                    .before(format!("not on the network {}", target.network))
                    .after(format!("connected to {}", target.network))
                    .undo(crate::undo::command(crate::undo::Action::Joined {
                        network: target.network.clone(),
                        container: target.container.clone(),
                        joined: false,
                    }))
            }
            Action::Restart { .. } => return,
            Action::Run { run } => Change::new(Place::Server, format!("`{run}`"), why)
                .after("ran, and finished without an error")
                .undo("none from moi: what the command did is the heal rule's own (heal in moi.toml), and moi knows no way back from it"),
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
                // an app the user stopped stays off
                let off = self
                    .state
                    .open_db(self.host.as_ref())
                    .map(|db| crate::app::apps::stopped_containers(&db))
                    .unwrap_or_default();
                let restart = restart.iter().filter(|c| !off.contains(*c));
                let then_restart: Vec<&String> = then_restart.iter().filter(|c| !off.contains(*c)).collect();
                for container in restart {
                    self.docker.restart(container).map_err(|e| e.to_string())?;
                }
                let mut waited = Duration::ZERO;
                if let Some(wait) = wait_healthy {
                    // the dependants are restarted even if it never gets healthy
                    while !self.healthy(&wait.container) && waited < wait.timeout.as_duration() {
                        self.host.sleep(HEALTH_POLL);
                        waited += HEALTH_POLL;
                    }
                }
                for container in &then_restart {
                    self.docker.restart(container).map_err(|e| e.to_string())?;
                }
                // and in what is left of the time, they get healthy too: what the check finds after the
                // repair is how it ends, not a container still starting
                if let Some(wait) = wait_healthy {
                    while !then_restart.iter().all(|c| self.healthy(c)) && waited < wait.timeout.as_duration() {
                        self.host.sleep(HEALTH_POLL);
                        waited += HEALTH_POLL;
                    }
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
            Action::ComposeUp { compose_up: dir } => {
                let undo = crate::undo::command(crate::undo::Action::ComposeStopped { dir: dir.clone() });
                self.compose_up(dir, why, &undo).map(|()| String::new())
            }
            Action::ResetNetwork { reset_network: interface } => self.reset_network(interface).map(|()| String::new()),
        }
    }

    /// `docker compose up -d` in a project directory. Compose has no API of its own: the `docker compose`
    /// plugin is the interface.
    pub fn compose_up(&self, dir: &str, why: &str, undo: &str) -> Result<(), String> {
        // an app the user stopped stays off
        let off = self.state.open_db(self.host.as_ref()).ok();
        let Some(only) = off.map_or(Some(Vec::new()), |db| crate::app::apps::to_bring_up(&self.docker, &db, dir))
        else {
            return Ok(());
        };
        let cmd = Cmd::new("docker")
            .args(["compose", "--project-directory", dir, "up", "-d"])
            .args(only)
            .timeout(RUN_TIMEOUT);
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
                .undo(undo),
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
            let out = host.run(&cmd).map_err(|e| format!("cannot run ethtool (`moi doctor` installs it): {e}"))?;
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
        let heal = self.heal(rule, why, &subject(rule));
        let report = heal.report?;
        // a repair that worked, of a rule that tells only of what it does not fix, makes no "down": the
        // services check finds whether it holds
        let report = if heal.fired == Fired::Ran && rule.tells() == Tell::Unfixed {
            // a rule with a precondition holds when it holds no more (the container is on its network);
            // the other actions say themselves whether they worked (a card that sends again)
            if rule.check.is_none() || !self.needed(rule) {
                self.settle(&rule.name, Settled::Fixed);
                return Some(report);
            }
            self.settle(&rule.name, Settled::NeedsLook);
            format!("[{}: {}; it did not hold, needs a look]", rule.name, heal.did)
        } else {
            if heal.fired == Fired::Ran {
                self.settle(&rule.name, Settled::Told);
            }
            report
        };
        if let Ok(db) = self.state.open_db(self.host.as_ref()) {
            // a fault that lasts is reported once per message, however often its rule fired; two rules
            // that fire at once each add their own (`Db::change_json`)
            db.change_json(PENDING, |waiting: &mut Vec<String>| {
                if !waiting.contains(&report) {
                    waiting.push(report.clone());
                }
            });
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

/// What became of a repair.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Settled {
    /// It fixed what failed.
    Fixed,
    /// A "down" told of it: the "up" says what fixed it.
    Told,
    /// What failed still fails after it: the "down" says so.
    NeedsLook,
}

/// A repair a heal rule made by itself, kept until the user was told of it as the rule says: when
/// it failed, the "down" that went out with it and the "up" that says what fixed it; when it fixed
/// it at once, the screen's lately list and `moi status` until `moi log` showed it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Repair {
    pub rule: String,
    /// When it ran, Unix seconds.
    pub at: i64,
    /// What was failing: "vpn".
    pub failed: String,
    /// What moi did: "restarted vpn with downloader and indexer".
    pub did: String,
    /// A "down" went out with it: its "up" says what fixed it.
    pub told: bool,
    /// What failed still failed after it.
    pub needs_look: bool,
    /// When a check found it fixed, Unix seconds.
    pub fixed: Option<i64>,
    /// `moi log` showed it.
    pub seen: bool,
}

impl Repair {
    /// What the "up" after a "down" says: "vpn healthy again, 1 min after moi restarted vpn
    /// with downloader and indexer at 02:02 (07:02 UTC)"; after a repair that did not fix it, that it
    /// did not.
    pub fn healthy_again(&self, zone: &Zone, now: i64) -> String {
        let at = crate::monitors::clock(zone, self.at);
        if self.needs_look {
            format!("{} healthy again; moi {} at {at} and that did not fix it", self.failed, self.did)
        } else {
            format!("{} healthy again, {} after moi {} at {at}", self.failed, minutes(now - self.at), self.did)
        }
    }

    /// "vpn at 02:02 (07:02 UTC): moi restarted vpn with downloader and indexer".
    pub fn repaired(&self, zone: &Zone) -> String {
        format!("{} at {}: moi {}", self.failed, crate::monitors::clock(zone, self.at), self.did)
    }
}

/// The repairs kept, oldest first.
const REPAIRS: &str = "heal.repairs";
/// How many are kept.
const REPAIRS_KEPT: usize = 20;

/// The repairs kept in `moi.db`, oldest first.
pub fn repairs(db: &crate::state::db::Db) -> Vec<Repair> {
    db.setting(REPAIRS).and_then(|json| serde_json::from_str(&json).ok()).unwrap_or_default()
}

/// Change the repairs kept, of which the latest [`REPAIRS_KEPT`] stay. Each rule's job, the services
/// check and `moi log` change them, each on its own thread or in its own process: read and written
/// in one transaction, so that none writes over another's repair (`Db::change_json`).
pub fn change_repairs(db: &crate::state::db::Db, change: impl FnOnce(&mut Vec<Repair>)) {
    db.change_json(REPAIRS, |kept: &mut Vec<Repair>| {
        change(kept);
        let extra = kept.len().saturating_sub(REPAIRS_KEPT);
        kept.drain(..extra);
    });
}

/// The repairs that fixed it at once and that `moi log` has not shown yet: for `moi status`.
pub fn unseen(db: &crate::state::db::Db) -> Vec<Repair> {
    repairs(db).into_iter().filter(|r| r.fixed.is_some() && !r.told && !r.seen).collect()
}

/// `moi log` showed them.
pub fn seen(db: &crate::state::db::Db) {
    if repairs(db).iter().any(|r| !r.seen) {
        change_repairs(db, |kept| kept.iter_mut().for_each(|r| r.seen = true));
    }
}

/// The repairs that need a look: what failed still failed after them.
pub fn needing_a_look(db: &crate::state::db::Db) -> Vec<Repair> {
    repairs(db).into_iter().filter(|r| r.needs_look && r.fixed.is_none()).collect()
}

/// What an action does, in words, with moi as the subject: "restarted vpn with downloader and indexer".
pub fn did(action: &Action) -> String {
    match action {
        Action::Restart { restart, then_restart, .. } if then_restart.is_empty() => {
            format!("restarted {}", and(restart))
        }
        Action::Restart { restart, then_restart, .. } => {
            format!("restarted {} with {}", and(restart), and(then_restart))
        }
        Action::NetworkConnect { network_connect: t } => {
            format!("connected {} to the network {}", t.container, t.network)
        }
        Action::Run { run } => format!("ran `{run}`"),
        Action::ComposeUp { compose_up: dir } => format!("brought up the Compose project in {dir}"),
        Action::ResetNetwork { reset_network: interface } => format!("reset the network card {interface}"),
    }
}

/// What a rule does, for the reason a change gives: "restarts vpn, then downloader and indexer".
fn what_it_does(action: &Action) -> String {
    match action {
        Action::Restart { restart, then_restart, .. } if then_restart.is_empty() => {
            format!("restarts {}", and(restart))
        }
        Action::Restart { restart, then_restart, .. } => {
            format!("restarts {}, then {}", and(restart), and(then_restart))
        }
        Action::NetworkConnect { network_connect: t } => {
            format!("connects {} to the network {}", t.container, t.network)
        }
        Action::Run { run } => format!("runs `{run}`"),
        Action::ComposeUp { compose_up: dir } => format!("brings up the Compose project in {dir}"),
        Action::ResetNetwork { reset_network: interface } => format!("resets the network card {interface}"),
    }
}

/// What a rule repairs, when nothing says more: its container, card or path.
pub fn subject(rule: &HealRule) -> String {
    match (&rule.when, &rule.check) {
        (_, Some(HealCheck::ContainerOnNetwork(want))) => want.container.clone(),
        (When::NetworkHang(interface), _) => interface.clone(),
        (When::DockerEvent { container, .. }, _) => container.clone(),
        (When::PathChanged(path), _) => path.clone(),
        (When::Failing(names), _) => and(names),
    }
}

/// "a", "a and b", "a, b and c".
fn and(items: &[String]) -> String {
    match items {
        [] => String::new(),
        [one] => one.clone(),
        [rest @ .., last] => format!("{} and {last}", rest.join(", ")),
    }
}

/// "1 min", "12 min", "2 h".
fn minutes(seconds: i64) -> String {
    let minutes = (seconds.max(0) + 30) / 60;
    match minutes {
        0 | 1 => "1 min".to_string(),
        m if m < 120 => format!("{m} min"),
        m => format!("{} h", m / 60),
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

/// The waiting reports, taken: they go into a services message. Read and forgotten in one
/// transaction, so that a report a rule adds at that moment is either taken or still waits.
pub fn take_pending(db: &crate::state::db::Db) -> Vec<String> {
    let mut taken = Vec::new();
    db.change_setting(PENDING, |text| {
        taken = text.and_then(|json| serde_json::from_str(json).ok()).unwrap_or_default();
        None
    });
    taken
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
