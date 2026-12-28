//! `services`: containers, swarm services, each app over HTTP, each database, and the edge (reverse
//! proxy routing on the LAN and from the Internet, proxy errors, firewall rules), with the heal rules
//! these results trigger. The message is a contract (`tests/check-cases/services/`).
//!
//! The HTTP checks, the database checks and the public probes each run side by side (plain threads: a few dozen blocking requests), because the moment
//! they matter most — the network is down and every one of them runs into its timeout — is the moment
//! a sequential run would take longer than the check may. Results are reported in configured order.

use std::collections::{BTreeMap, BTreeSet};
use std::thread;
use std::time::Duration;

use super::{Check, Cx, Memory, Mode, Outcome};
use crate::config::{Action, Config, EdgeCheck, ExecCheck, HealCheck, HealRule, HttpCheck, PublicUrls, When};
use crate::docker::{ExecOptions, LogOptions};
use crate::heal::{Fired, Heal, Healer, Settled, on_network as address};
use crate::host::{self, Cmd, Host};
use crate::log::Logger;
use crate::net::{self, Client, Url};

const HTTP_TIMEOUT: Duration = Duration::from_secs(10);
const EXEC_TIMEOUT: Duration = Duration::from_secs(15);
const PROBE_TIMEOUT: Duration = Duration::from_secs(15);
const DNS_TIMEOUT: Duration = Duration::from_secs(5);

/// Which sections a check covers: all of them, unless `[checks.edge]` reports to a monitor of its own.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Part {
    All,
    Internal,
    Edge,
}

pub(crate) struct Services {
    pub part: Part,
}

/// What is failing, in report order: the name a heal rule can refer to, and the text for the message.
#[derive(Default)]
struct Failing(Vec<(String, String)>, Vec<String>);

impl Failing {
    fn add(&mut self, name: &str, text: String) {
        self.0.push((name.to_string(), text));
    }

    /// `{name} ({reason}) `
    fn entry(&mut self, name: &str, reason: &str) {
        self.add(name, format!("{name} ({reason}) "));
    }

    /// A heal rule's bracketed report.
    fn report(&mut self, report: Option<String>) {
        if let Some(report) = report {
            self.add("", format!("{report} "));
        }
    }

    /// Said only because it restarted: Docker restarts it already, so no heal rule fires for it.
    fn restarted(&mut self, name: &str, reason: &str) {
        self.entry(name, reason);
        self.1.push(name.to_string());
    }

    /// The first of `names` that is failing, for a heal rule.
    fn any(&self, names: &[String]) -> Option<&str> {
        self.0
            .iter()
            .map(|(name, _)| name.as_str())
            .filter(|name| !self.1.iter().any(|only| only == name))
            .find(|name| names.iter().any(|n| n == name))
    }

    /// What is said of these names: "vpn (running, unhealthy)".
    fn said(&self, names: &[String]) -> String {
        let said: Vec<&str> =
            self.0.iter().filter(|(name, _)| names.contains(name)).map(|(_, text)| text.trim()).collect();
        said.join(", ")
    }

    /// Forget what is said of these names.
    fn forget(&mut self, names: &[String]) {
        self.0.retain(|(name, _)| !names.contains(name));
    }
}

/// How many looks in a row something may fail while it is being deployed before it is told: a deploy
/// that is not over by the third look is one that did not work.
const DEPLOY_LOOKS: u32 = 3;
/// What the memory calls a failure held back for a deploy: this and the entry's name.
const DEPLOYING: &str = "deploying:";

/// Take out of `bad` what fails while it is being deployed (`fresh`: the entries' names), until it has
/// failed for [`DEPLOY_LOOKS`] looks in a row; returns the names held back, for the message's note.
/// Being replaced, a second task beside the first and a proxy with nothing behind it yet are what a
/// deploy looks like, and it is over by the next look.
fn hold(bad: &mut Failing, memory: &mut Memory, fresh: &BTreeSet<String>) -> Option<String> {
    let failing: BTreeSet<String> =
        bad.0.iter().map(|(name, _)| name).filter(|n| fresh.contains(*n)).cloned().collect();
    memory.sustained.retain(|key, _| key.strip_prefix(DEPLOYING).is_none_or(|name| failing.contains(name)));
    let held: Vec<String> =
        failing.into_iter().filter(|name| !memory.sustain(&format!("{DEPLOYING}{name}"), true, DEPLOY_LOOKS)).collect();
    bad.forget(&held);
    (!held.is_empty()).then(|| format!("being deployed: {}", held.join(", ")))
}

/// The names under which what was deployed lately can be failing: containers, swarm services, and the
/// apps and databases that run in one.
fn deployed_lately(cx: &Cx) -> BTreeSet<String> {
    let now = host::unix_seconds(cx.host.now());
    let mut fresh: BTreeSet<String> = cx
        .docker
        .containers(true)
        .unwrap_or_default()
        .iter()
        .filter(|c| !crate::docker::is_task(c) && crate::docker::container_deployed_lately(c, now))
        .filter_map(|c| Some(c["Names"][0].as_str()?.trim_start_matches('/').to_string()))
        .collect();
    fresh.extend(
        cx.docker
            .services()
            .unwrap_or_default()
            .iter()
            .filter(|s| crate::docker::service_deployed_lately(s, now))
            .filter_map(|s| s["Spec"]["Name"].as_str().map(str::to_string)),
    );
    let settings = &cx.config.checks.services;
    let http = settings.http.iter().map(|check| (&check.target, &check.name));
    let exec = settings.exec.iter().map(|check| (&check.container, &check.name));
    let apps: Vec<String> = http.chain(exec).filter(|(on, _)| fresh.contains(*on)).map(|(_, n)| n.clone()).collect();
    fresh.extend(apps);
    fresh
}

/// What a rule that fired adds to the message (ARCHITECTURE.md § Daemon (Heal rules)): a repair that
/// worked adds nothing, and is kept for `moi status` and the screen instead.
fn told(healer: &Healer, rule: &HealRule, heal: Heal) -> Option<String> {
    if heal.fired == Fired::Ran {
        healer.settle(&rule.name, Settled::Fixed);
        return None;
    }
    heal.report
}

/// What the memory calls a heal rule whose names are failing: this and the rule's name.
const REPAIRING: &str = "repairing:";

/// The names that can be failing until a rule's repair is over: the ones it watches, the containers it
/// restarts, and the apps and databases that run in one of those.
fn repairs(config: &Config, rule: &HealRule, names: &[String]) -> Vec<String> {
    let mut all = names.to_vec();
    if let Action::Restart { restart, then_restart, .. } = &rule.action {
        let on: Vec<&String> = restart.iter().chain(then_restart).collect();
        let settings = &config.checks.services;
        let http = settings.http.iter().map(|check| (&check.target, &check.name));
        let exec = settings.exec.iter().map(|check| (&check.container, &check.name));
        all.extend(http.chain(exec).filter(|(target, _)| on.contains(target)).map(|(_, name)| name.clone()));
        all.extend(on.into_iter().cloned());
    }
    all
}

/// Why a rule fired, for `moi log`: what the check found, and for how long it has: "the services check
/// found vpn (running, unhealthy); at 01:57 (06:57 UTC) it found it well".
fn found(cx: &Cx, check: &str, said: &str) -> String {
    let host = cx.host.as_ref();
    let found = format!("the {check} check found {said}");
    let Ok(db) = cx.state.open_db(host) else { return found };
    // a look that left something to its repair did not find it well
    let runs: Vec<(i64, bool)> = db
        .conn()
        .prepare("SELECT at, status = 'up' AND message NOT LIKE '%; being repaired: %' FROM check_results WHERE check_name = ?1 ORDER BY id DESC LIMIT 500")
        .and_then(|mut stmt| {
            stmt.query_map([check], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<rusqlite::Result<Vec<_>>>()
        })
        .unwrap_or_default();
    let zone = crate::daemon::zone::load(host);
    match runs.first() {
        None => found,
        Some((at, true)) => {
            format!("{found}; at {} it found it well", crate::monitors::clock(&zone, *at))
        }
        Some(_) => {
            let since = runs.iter().take_while(|(_, well)| !well).last().map_or(0, |(at, _)| *at);
            format!("{found}; it has found something failing since {}", crate::monitors::clock(&zone, since))
        }
    }
}

/// Run a job per item on its own thread; results in item order.
fn side_by_side<T: Sync, R: Send>(items: &[T], job: impl Fn(&T) -> R + Sync) -> Vec<R> {
    thread::scope(|scope| {
        let handles: Vec<_> = items.iter().map(|item| scope.spawn(|| job(item))).collect();
        // a job that panicked takes the whole check down with it, which the engine reports
        handles.into_iter().map(|h| h.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))).collect()
    })
}

/// Whether a status is one of `ok_status` (`2xx` classes or exact codes).
fn status_ok(ok: &[String], code: &str) -> bool {
    ok.iter().any(|want| match want.strip_suffix("xx") {
        Some(class) => code.len() == 3 && code.starts_with(class),
        None => want == code,
    })
}

/// Why an app's HTTP check fails, if it does.
fn http_check(cx: &Cx, check: &HttpCheck) -> Option<String> {
    let address = if check.target == "localhost" {
        "127.0.0.1".to_string()
    } else {
        match address(&cx.docker, &check.target, cx.config.checks.services.network.as_deref()) {
            Some(address) => address,
            None => return Some("no IP".to_string()),
        }
    };
    let headers: Vec<(String, String)> =
        check.api_key.iter().map(|key| ("X-Api-Key".to_string(), key.expose().to_string())).collect();
    let client = Client::new(cx.host.clone()).with_timeout(HTTP_TIMEOUT);
    let response =
        match client.send_as("GET", &format!("http://{address}:{}", check.path), check.host.as_deref(), &headers, None)
        {
            Ok(response) if response.status < 500 => response,
            _ => return Some("no response".to_string()),
        };
    if check.api_key.is_some() && response.status != 200 {
        return Some(format!("HTTP {}, check API key", response.status));
    }
    check
        .trouble
        .as_ref()
        .filter(|trouble| response.text().contains(trouble.as_str()))
        .map(|_| "reports problem".to_string())
}

/// Whether a database answers: its command exits 0 and prints what is expected.
fn exec_check(cx: &Cx, check: &ExecCheck) -> bool {
    let words: Vec<&str> = check.cmd.split_whitespace().collect();
    let docker = cx.docker.clone().with_timeout(EXEC_TIMEOUT);
    match docker.exec(&check.container, &words, &ExecOptions::default()) {
        Ok(out) => {
            let said = format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
            out.success() && check.expect.as_ref().is_none_or(|expect| said.contains(expect.as_str()))
        }
        Err(_) => false,
    }
}

/// What a proxy answers when nothing (yet) takes the request behind it.
fn nothing_behind(code: &str) -> bool {
    matches!(code, "502" | "503" | "504")
}

/// One public URL: probe it, and if that fails say where, try once more and note what DNS says now.
/// Returns the entry for the log and, where it counts as failing (the retry failed too), the last status
/// (`000`: no answer).
fn public_check(host: &std::sync::Arc<dyn Host>, edge: &EdgeCheck, url: &str) -> Option<(String, Option<String>)> {
    let ok = |probe: &net::Probe| probe.status.is_some_and(|code| status_ok(&edge.ok_status, &code.to_string()));
    let first = net::probe(host, url, PROBE_TIMEOUT);
    if ok(&first) {
        return None;
    }
    host.sleep(edge.public_retry_after.as_duration());
    let second = net::probe(host, url, PROBE_TIMEOUT);
    let again = if ok(&second) {
        format!("retry OK in {}s", net::seconds(second.total))
    } else {
        format!("retry failed: {}", second.message())
    };
    let name = Url::parse(url).map(|u| u.host).unwrap_or_default();
    let now = host.resolve(&name, DNS_TIMEOUT).ok().and_then(|found| found.into_iter().find(std::net::IpAddr::is_ipv4));
    let now = now.map_or_else(|| "NOT RESOLVING".to_string(), |ip| ip.to_string());
    let shown = url.strip_prefix("https://").or_else(|| url.strip_prefix("http://")).unwrap_or(url);
    let failing = (!ok(&second)).then(|| second.status.map_or_else(|| "000".to_string(), |code| code.to_string()));
    Some((format!("public:{shown} ({}; {again}; DNS now: {now})", first.message()), failing))
}

/// A container that is in trouble, as opposed to one that is not running because someone stopped it.
/// Trouble: unhealthy, restarting (a crash loop), dead, or exited on its own: killed for memory, or with an
/// exit code other than a clean stop's (0, or 130/137/143 from SIGINT/SIGKILL/SIGTERM). Docker restarts an
/// `always` or `unless-stopped` container that dies, so one that stays exited after a clean stop was
/// stopped by a person (`docker stop`, `compose stop`), and that, like `created` or `paused`, is expected
/// (ARCHITECTURE.md § Checks, deviation 10).
fn failing(container: &serde_json::Value) -> bool {
    let state = &container["State"];
    let status = state["Status"].as_str().unwrap_or_default();
    let crashed = status == "exited"
        && (state["OOMKilled"].as_bool() == Some(true)
            || !matches!(state["ExitCode"].as_i64().unwrap_or(0), 0 | 130 | 137 | 143));
    // a health result is about a container that runs: one stopped cleanly keeps its last one, which
    // says nothing now (a container its user stopped is not "exited, unhealthy")
    (status == "running" && state["Health"]["Status"] == "unhealthy")
        || matches!(status, "restarting" | "dead")
        || crashed
}

/// The value of the check's memory that holds the previews that do not start: name → the app it is a preview of, and since when.
const PREVIEWS: &str = "previews";

/// The previews of pull requests that do not start, each with the app it is a preview of and when the
/// check first saw a task of it fail; one that runs again since is not among them.
pub(crate) fn previews_failed(db: &crate::state::db::Db) -> BTreeMap<String, (String, i64)> {
    Memory::load(db, "services")
        .ok()
        .and_then(|memory| serde_json::from_str(memory.values.get(PREVIEWS)?).ok())
        .unwrap_or_default()
}

/// Containers and Swarm services that restarted since the last look, with what is said of each.
/// Docker resets its restart back-off for a container that ran more than 10 s, so
/// one that crashes every 20 s is `running` at almost every look, and only its `RestartCount` tells.
/// A container is counted against the count the last recorded run saw; one not seen then counts when
/// it has restarted and started less than a look ago. A Swarm service counts its tasks that failed or
/// were rejected since the last look. `memory` takes this look's counts, kept by a recorded run.
///
/// A preview a deployer makes for a pull request is not among them: that its tasks failed is kept in
/// `memory` for the screen's "lately" ([`previews_failed`]), and no more.
fn restarted(cx: &Cx, memory: &mut Memory, previews: &BTreeMap<String, String>) -> BTreeMap<String, String> {
    let settings = &cx.config.checks.services;
    let mut said = BTreeMap::new();
    let Ok(containers) = cx.docker.containers_inspect() else { return said };
    let now = host::unix_seconds(cx.host.now());
    let every = i64::try_from(settings.common.interval.as_secs()).unwrap_or(i64::MAX);
    let looked = memory.values.get("looked").and_then(|v| v.parse::<i64>().ok());
    let before = memory.values.get("restarts").and_then(|v| serde_json::from_str::<BTreeMap<String, u64>>(v).ok());
    let seconds =
        |at: &serde_json::Value| at.as_str().and_then(host::parse_rfc3339).map_or(i64::MIN, host::unix_seconds);
    let mut counts = BTreeMap::new();
    for container in &containers {
        if crate::docker::is_task(container) {
            continue;
        }
        let name = container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
        let count = container["RestartCount"].as_u64().unwrap_or(0);
        counts.insert(name.clone(), count);
        if settings.ignore.contains(&name) {
            continue;
        }
        let grew = match before.as_ref().and_then(|b| b.get(&name)) {
            Some(old) => count.saturating_sub(*old),
            // new since the last look: its restarts count when it started within one
            None if count > 0 && now - seconds(&container["State"]["StartedAt"]) < every => count,
            None => 0,
        };
        if grew > 0 {
            let times = if grew == 1 { "once".to_string() } else { format!("{grew} times") };
            said.insert(name, format!("restarted {times} since the last look"));
        }
    }
    let since = looked.unwrap_or(now - every);
    let mut failed: BTreeMap<String, u64> = BTreeMap::new();
    let services = cx.docker.services_status().unwrap_or_default();
    let names: BTreeMap<String, String> = services
        .iter()
        .filter_map(|s| Some((s["ID"].as_str()?.to_string(), s["Spec"]["Name"].as_str()?.to_string())))
        .collect();
    for task in cx.docker.tasks().unwrap_or_default() {
        let state = task["Status"]["State"].as_str().unwrap_or_default();
        if matches!(state, "failed" | "rejected")
            && seconds(&task["Status"]["Timestamp"]) > since
            && let Some(service) = task["ServiceID"].as_str().and_then(|id| names.get(id))
            && !settings.ignore.contains(service)
        {
            *failed.entry(service.clone()).or_default() += 1;
        }
    }
    let mut kept: BTreeMap<String, (String, i64)> =
        memory.values.get(PREVIEWS).and_then(|v| serde_json::from_str(v).ok()).unwrap_or_default();
    // one that runs since is well again
    let runs = |name: &str| {
        services.iter().any(|s| {
            s["Spec"]["Name"] == name
                && s["ServiceStatus"]["RunningTasks"].as_u64() >= s["ServiceStatus"]["DesiredTasks"].as_u64()
        })
    };
    kept.retain(|name, (_, at)| now - *at < crate::screen::LATELY && (failed.contains_key(name) || !runs(name)));
    for (name, app) in previews {
        if failed.remove(name).is_some() {
            kept.entry(name.clone()).or_insert_with(|| (app.clone(), now));
        }
    }
    memory.values.insert(PREVIEWS.to_string(), serde_json::to_string(&kept).unwrap_or_default());
    for (service, n) in failed {
        let tasks = if n == 1 { "1 task".to_string() } else { format!("{n} tasks") };
        said.insert(service, format!("{tasks} failed since the last look"));
    }
    memory.values.insert("restarts".to_string(), serde_json::to_string(&counts).unwrap_or_default());
    memory.values.insert("looked".to_string(), now.to_string());
    said
}

impl Services {
    fn internal(
        cx: &Cx,
        bad: &mut Failing,
        healer: &Healer,
        restarts: &BTreeMap<String, String>,
        previews: &BTreeMap<String, String>,
    ) -> String {
        let settings = &cx.config.checks.services;
        // 1. containers in trouble (`failing`; one stopped on purpose is not; swarm tasks are counted by their
        // service, below; a running task that says it is unhealthy is named by its service here: a
        // swarm service scaled to 0 has no task and is not missed, one that is sick is)
        let mut total = 0;
        for container in cx.docker.containers_inspect().unwrap_or_default() {
            if crate::docker::is_task(&container) {
                let running = container["State"]["Status"] == "running";
                if running && container["State"]["Health"]["Status"] == "unhealthy" {
                    let service = crate::docker::service_of(&container);
                    if !settings.ignore.iter().any(|ignored| ignored == service) && !previews.contains_key(service) {
                        bad.entry(service, "unhealthy");
                    }
                }
                continue;
            }
            total += 1;
            let name = container["Name"].as_str().unwrap_or_default().trim_start_matches('/');
            if settings.ignore.iter().any(|ignored| ignored == name) {
                continue;
            }
            let state = container["State"]["Status"].as_str().unwrap_or_default();
            let health = container["State"]["Health"]["Status"].as_str().unwrap_or_default();
            let again = restarts.get(name);
            if failing(&container) {
                let health = if health.is_empty() { String::new() } else { format!(", {health}") };
                let again = again.map(|said| format!(", {said}")).unwrap_or_default();
                bad.entry(name, &format!("{state}{health}{again}"));
            } else if let Some(said) = again {
                bad.restarted(name, said);
            }
        }
        // 1b. swarm services: every replica running; a pull request's preview is the pull request's
        // business, neither counted nor judged
        let mut services: Vec<(String, Option<(u64, u64)>)> = cx
            .docker
            .services_status()
            .unwrap_or_default()
            .iter()
            .map(|s| {
                let status = &s["ServiceStatus"];
                (
                    s["Spec"]["Name"].as_str().unwrap_or_default().to_string(),
                    status["RunningTasks"].as_u64().zip(status["DesiredTasks"].as_u64()),
                )
            })
            .filter(|(name, _)| !previews.contains_key(name))
            .collect();
        services.sort();
        for (name, counts) in &services {
            let short = counts.filter(|(running, wanted)| running != wanted);
            let again = restarts.get(name);
            match (short, again) {
                (Some((running, wanted)), Some(said)) => bad.entry(name, &format!("swarm {running}/{wanted}, {said}")),
                (Some((running, wanted)), None) => bad.entry(name, &format!("swarm {running}/{wanted}")),
                (None, Some(said)) => bad.restarted(name, said),
                (None, None) => {}
            }
        }
        // what moi is replacing with its own at this moment is not there to answer, and that is no
        // failure (ARCHITECTURE.md § An app that was there)
        let replacing = {
            let state = crate::state::StateDir::new(std::path::PathBuf::from(&cx.config.state.dir));
            match cx.host.exists(&state.db()).then(|| state.open_db(cx.host.as_ref())) {
                // and an app the user stopped is meant to be off
                Some(Ok(db)) => {
                    let mut away = crate::fit::replacing(cx.host.as_ref(), &db);
                    away.extend(crate::app::apps::stopped_containers(&db));
                    away
                }
                _ => Vec::new(),
            }
        };
        // 2. does each app answer, and does it report problems
        for (check, failure) in settings.http.iter().zip(side_by_side(&settings.http, |check| http_check(cx, check))) {
            if let Some(reason) = failure
                && !replacing.contains(&check.target)
            {
                bad.entry(&check.name, &reason);
            }
        }
        // 3. does each database accept connections
        for (check, ok) in settings.exec.iter().zip(side_by_side(&settings.exec, |check| exec_check(cx, check))) {
            if !ok && !replacing.contains(&check.container) {
                bad.entry(&check.name, "not accepting connections");
            }
        }
        // 3b. Beszel: the agent on the server, the hub, and the relay to the devbox's agent
        if cx.config.beszel.enabled {
            let host = cx.host.as_ref();
            if !crate::beszel::agent::running(host) {
                bad.entry(crate::beszel::agent::SERVICE, "not running");
            }
            let container = cx.config.beszel.container.as_deref().unwrap_or_default();
            // a container that does not run is named above already
            let answers = match crate::beszel::place(&cx.host, &cx.config) {
                _ if replacing.iter().any(|name| name == container) => Ok(()),
                Ok(found) => crate::beszel::hub::healthy(&cx.host, found.url.as_deref().unwrap_or_default()),
                Err(_) if bad.0.iter().any(|(name, _)| name == container) => Ok(()),
                Err(why) => Err(why),
            };
            if answers.is_err() {
                bad.entry(container, "Beszel's hub does not answer");
            }
            if crate::beszel::relay::there(host) && !crate::beszel::relay::listening(host) {
                bad.entry(crate::beszel::relay::SOCKET_UNIT, "not listening");
            }
            // the hub's own word, from the daemon's look of the last minutes: a system without a
            // reading, the devbox's down while it sleeps or paused while it is awake
            let state = crate::state::StateDir::new(std::path::PathBuf::from(&cx.config.state.dir));
            if host.exists(&state.db())
                && let Ok(db) = state.open_db(host)
                && let Some(standing) = crate::beszel::standing(&db)
            {
                let now = crate::host::unix_seconds(host.now());
                for (name, reason) in standing.unread(&cx.config.server.name, now) {
                    bad.entry(&name, &reason);
                }
            }
        }
        // 4a. containers that must be on a network (a proxy that lost it answers 502 for everything)
        for rule in &cx.config.heal {
            if let Some(HealCheck::ContainerOnNetwork(want)) = &rule.check
                && address(&cx.docker, &want.container, Some(&want.network)).is_none()
            {
                let why = format!("{} is not on the {} network", want.container, want.network);
                let heal = healer.heal(rule, &why, &want.container);
                // a repair that worked is one that holds: the container is on the network now
                let holds = address(&cx.docker, &want.container, Some(&want.network)).is_some();
                if heal.fired == Fired::Ran && !holds {
                    healer.settle(&rule.name, Settled::NeedsLook);
                    bad.report(Some(format!(
                        "[{}: {}; {} is still not on {}, needs a look]",
                        rule.name, heal.did, want.container, want.network
                    )));
                } else {
                    bad.report(told(healer, rule, heal));
                }
            }
        }
        format!(
            "{total} containers + {} swarm services running, {} app, {} database",
            services.len(),
            settings.http.len(),
            settings.exec.len()
        )
    }

    /// The edge's entries; returns how many it checked and the note naming the hosts whose backends are
    /// paused (with `public_urls = "traefik"`) or gone.
    /// The entries that lead to something being deployed go into `fresh`.
    fn edge(cx: &Cx, bad: &mut Failing, fresh: &mut BTreeSet<String>, tag: &str) -> (usize, usize, Option<String>) {
        let edge = &cx.config.checks.edge;
        let mut lan: Vec<(String, String)> = edge.lan_hosts.iter().map(|h| (h.clone(), "/".to_string())).collect();
        let mut deploying = BTreeSet::new();
        let (public_urls, mut paused) = match &edge.public_urls {
            PublicUrls::List(urls) => (urls.clone(), Vec::new()),
            PublicUrls::Traefik => {
                let derived = crate::traefik::derive(&cx.host, &cx.docker, edge, &cx.config.routes.ending);
                lan.extend(
                    derived.lan.into_iter().filter(|(h, _)| !edge.lan_hosts.iter().any(|l| l.eq_ignore_ascii_case(h))),
                );
                deploying = derived.deploying;
                (derived.urls, derived.paused)
            }
        };
        let host = cx.host.as_ref();
        // a name with a monitor of its own is that monitor's: one problem, one alert
        let own = if host.exists(&cx.state.db())
            && let Ok(db) = cx.state.open_db(host)
        {
            crate::monitors::own_hosts(host, &cx.config, &db)
        } else {
            Vec::new()
        };
        let before = public_urls.len();
        let public_urls: Vec<String> = public_urls
            .into_iter()
            .filter(|url| Url::parse(url).map_or(true, |u| !own.contains(&u.host.to_lowercase())))
            .collect();
        let at_home = lan.len();
        lan.retain(|(site, _)| !own.contains(&site.to_lowercase()));
        let owned = before - public_urls.len() + at_home - lan.len();
        // a name of moi's at home whose container is gone is not failing: it is gone, as its monitor is,
        // and the daemon takes it away after ten minutes (ARCHITECTURE.md § Routes)
        let gone = gone_names(cx);
        lan.retain(|(site, _)| match gone.iter().find(|(name, _)| name.eq_ignore_ascii_case(site)) {
            Some((name, container)) => {
                paused.push((name.clone(), format!("its container {container} is gone")));
                false
            }
            None => true,
        });
        let paused = crate::traefik::paused_note(&paused);
        // 4b. LAN routing through the proxy
        let client = Client::new(cx.host.clone()).with_timeout(HTTP_TIMEOUT);
        let codes = side_by_side(&lan, |(site, path)| {
            client
                .send_as("GET", &format!("http://127.0.0.1{path}"), Some(site), &[], None)
                .map_or_else(|_| "000".to_string(), |r| r.status.to_string())
        });
        for ((site, _), code) in lan.iter().zip(codes) {
            if !status_ok(&edge.ok_status, &code) {
                // an app that refuses a name it was not given says 400: the check names that reason
                let why = (code == "400" && host.exists(&cx.state.db()))
                    .then(|| {
                        cx.state.open_db(host).ok().and_then(|db| crate::routes::lan::refused(&db, &cx.docker, site))
                    })
                    .flatten();
                let said = why.map_or_else(|| format!("HTTP {code}"), |why| format!("HTTP 400: {why}"));
                let name = format!("traefik-lan:{site}");
                bad.entry(&name, &said);
                if nothing_behind(&code) && deploying.contains(&site.to_lowercase()) {
                    fresh.insert(name);
                }
            }
        }
        // 4c. public routing end to end
        let entries: Vec<_> = side_by_side(&public_urls, |url| public_check(&cx.host, edge, url));
        // every probe that failed first is in the journal, also when the retry worked
        let log = Logger::new(cx.host.clone(), &super::journal_tag(tag));
        for (url, found) in public_urls.iter().zip(&entries) {
            let Some((entry, failing)) = found else { continue };
            log.warn(entry, &[("check", tag)]);
            if let Some(code) = failing {
                let name = entry.split(" (").next().unwrap_or(entry);
                bad.add(name, format!("{entry} "));
                if nothing_behind(code) && Url::parse(url).is_ok_and(|u| deploying.contains(&u.host.to_lowercase())) {
                    fresh.insert(name.to_string());
                }
            }
        }
        // 4d. errors the proxy logged lately
        if let Some(proxy) = &edge.proxy_container {
            let since = host::unix_seconds(host.now()) - i64::try_from(edge.proxy_error_window.as_secs()).unwrap_or(0);
            let (stdout, stderr) =
                cx.docker.logs(proxy, &LogOptions { since: Some(since), tail: None }).unwrap_or_default();
            let said =
                format!("{}{}", String::from_utf8_lossy(&stdout), String::from_utf8_lossy(&stderr)).to_lowercase();
            let errors = said.lines().filter(|l| l.contains(" err ") || l.contains("level=error")).count();
            if errors > 0 {
                bad.entry("traefik", &format!("{errors} errors in {}: docker logs {proxy}", edge.proxy_error_window));
            }
        }
        // 4e. firewall rules that must exist
        if !edge.firewall_required.is_empty() {
            let rules = host
                .run(&Cmd::new("iptables").args(["-S", "DOCKER-USER"]).timeout(Duration::from_secs(20)))
                .map(|out| out.stdout_str().into_owned())
                .unwrap_or_default();
            for want in &edge.firewall_required {
                if !rules.contains(want.as_str()) {
                    bad.add("firewall", format!("firewall (missing: {want}) "));
                }
            }
        }
        (lan.len() + public_urls.len(), owned, paused)
    }
}

impl Check for Services {
    fn name(&self) -> String {
        if self.part == Part::Edge { "edge" } else { "services" }.to_string()
    }

    fn timeout(&self, config: &Config) -> Duration {
        config.checks.services.common.timeout.as_duration()
    }

    fn interval(&self, config: &Config) -> Duration {
        config.checks.services.common.interval.as_duration()
    }

    fn monitor(&self, config: &Config) -> Option<String> {
        if self.part == Part::Edge {
            config.checks.edge.monitor.clone()
        } else {
            crate::monitors::check_monitor(config, "services")
        }
    }

    fn run(&self, cx: &Cx, memory: &mut Memory) -> Outcome {
        let healer = Healer {
            host: cx.host.clone(),
            docker: cx.docker.clone(),
            state: cx.state.clone(),
            act: cx.mode == Mode::Record,
        };
        let edge = &cx.config.checks.edge;
        let mut bad = Failing::default();
        let mut counted = Vec::new();
        let mut restarts = BTreeMap::new();
        let mut previews = BTreeMap::new();
        let mut fresh = BTreeSet::new();
        if self.part != Part::Edge {
            fresh = deployed_lately(cx);
            previews = crate::deployers::previews(&cx.docker.services_status().unwrap_or_default());
            restarts = restarted(cx, memory, &previews);
            counted.push(Self::internal(cx, &mut bad, &healer, &restarts, &previews));
        }
        let mut paused = None;
        let mut repairing: Vec<String> = Vec::new();
        if self.part != Part::Internal && edge.enabled {
            let (checked, owned, note) = Self::edge(cx, &mut bad, &mut fresh, &self.name());
            counted.push(format!("{checked} edge"));
            paused = note;
            if owned > 0 {
                let note = if owned == 1 {
                    "1 has a monitor of its own".to_string()
                } else {
                    format!("{owned} have a monitor of their own")
                };
                paused = Some(paused.map_or(note.clone(), |p| format!("{p}; {note}")));
            }
        }
        if self.part != Part::Edge {
            // 4f. what rules that fired on their own since the last run have to report; a recorded run
            // takes them, a manual one only shows them
            if let Ok(db) = cx.state.open_db(cx.host.as_ref()) {
                let waiting =
                    if cx.mode == Mode::Record { crate::heal::take_pending(&db) } else { crate::heal::pending(&db) };
                for report in waiting {
                    bad.report(Some(report));
                }
            }
            // 5. rules for named things failing (restart the VPN stack, …), in configured order; a
            // repair that ran is checked again before anybody is told, and what it restarted has until the
            // next look to be well (a VPN is up before its forwarded port is)
            let mut again: Vec<(&HealRule, &[String], String)> = Vec::new();
            for rule in &cx.config.heal {
                let When::Failing(names) = &rule.when else { continue };
                let name = bad.any(names);
                // counted at every look, so that one that goes on failing is not taken for a new one
                memory.sustain(&format!("{REPAIRING}{}", rule.name), name.is_some(), 1);
                if let Some(name) = name {
                    let name = name.to_string();
                    let why = found(cx, &self.name(), &bad.said(names));
                    let heal = healer.heal(rule, &why, &name);
                    if heal.fired == Fired::Ran {
                        again.push((rule, names, heal.did));
                    } else {
                        bad.report(told(&healer, rule, heal));
                    }
                }
            }
            if !again.is_empty() {
                // the containers as they are now; nothing acts in this look
                let mut now = Failing::default();
                let looking = Healer { act: false, ..healer.clone() };
                Self::internal(cx, &mut now, &looking, &restarts, &previews);
                for (rule, names, did) in again {
                    match now.any(names) {
                        None => {
                            healer.settle(&rule.name, Settled::Fixed);
                            let well: Vec<String> = repairs(&cx.config, rule, names)
                                .into_iter()
                                .filter(|name| now.any(std::slice::from_ref(name)).is_none())
                                .collect();
                            bad.forget(&well);
                        }
                        Some(still) if memory.sustained.get(&format!("{REPAIRING}{}", rule.name)) == Some(&1) => {
                            repairing.push(still.to_string());
                            bad.forget(&repairs(&cx.config, rule, names));
                        }
                        Some(still) => {
                            healer.settle(&rule.name, Settled::NeedsLook);
                            let still = now.said(&[still.to_string()]);
                            bad.report(Some(format!("[{}: {did}; {still} still fails, needs a look]", rule.name)));
                        }
                    }
                }
            }
        }
        // 6. what fails only because it is being deployed waits for the next looks
        if let Some(note) = hold(&mut bad, memory, &fresh) {
            paused = Some(paused.map_or(note.clone(), |p| format!("{p}; {note}")));
        }
        if !repairing.is_empty() {
            let note = format!("being repaired: {}", repairing.join(", "));
            paused = Some(paused.map_or(note.clone(), |p| format!("{p}; {note}")));
        }
        if bad.0.is_empty() {
            // only with `public_urls = "traefik"`: with a list the message has no such part
            let paused = paused.map(|note| format!("; {note}")).unwrap_or_default();
            // the "up" that closes a "down" a repair went out with says what fixed it
            let again = if cx.mode == Mode::Record && self.part != Part::Edge && repairing.is_empty() {
                healer.healthy_again()
            } else {
                Vec::new()
            };
            let again: String = again.iter().map(|said| format!("; {said}")).collect();
            Outcome::up(format!("All {} checks OK{paused}{again}", counted.join(", ")))
        } else {
            let failing: String = bad.0.iter().map(|(_, text)| text.as_str()).collect();
            // every entry ends in a space, and the note is a sentence of its own after them: never a
            // bare "; "
            match paused {
                Some(note) => Outcome::down(format!("Failing: {}. {note}.", failing.trim_end())),
                None => Outcome::down(format!("Failing: {failing}")),
            }
        }
    }
}

/// moi's names at home whose container is not on this server any more: (name, container).
fn gone_names(cx: &Cx) -> Vec<(String, String)> {
    let host = cx.host.as_ref();
    if !host.exists(&cx.state.db()) {
        return Vec::new();
    }
    let Ok(db) = cx.state.open_db(host) else { return Vec::new() };
    let Ok(containers) = cx.docker.containers_inspect() else { return Vec::new() };
    let there = |name: &str| containers.iter().any(|c| crate::routes::lan::name_of(c) == name);
    crate::routes::Book::load(&db)
        .names
        .into_iter()
        .filter(|e| !e.public && !e.task && !e.container.is_empty() && !there(&e.container))
        .map(|e| (e.name, e.container))
        .collect()
}
