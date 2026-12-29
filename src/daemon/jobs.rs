//! What the daemon's jobs do.

use std::sync::Arc;
use std::time::Instant;

use super::{Core, Outcome, Work};
use crate::checks::{self, Mode, Status};
use crate::error::Error;
use crate::log::Logger;
use crate::monitors;

/// Run a job to its end. Never fails: a job that could not do its work says so in its outcome. What it
/// changed is written to the journal and kept for `moi log` under the job's name, with what the
/// daemon's other threads changed since the last job (ARCHITECTURE.md § How moi talks).
pub(crate) fn run(core: &Arc<Core>, work: &Work) -> Outcome {
    let by = format!("the daemon's job {}", work.label());
    let outcome = {
        let _by = crate::talk::by(by.clone());
        run_job(core, work)
    };
    keep_changes(core, &by);
    outcome
}

/// Take away what the terminal at `https://ssh.<domain>/` left on this server (ARCHITECTURE.md § SSH).
pub(crate) fn browser_terminal_gone(core: &Core) -> Result<(), String> {
    use crate::ssh;
    if !ssh::terminal_was_here(core.host.as_ref()) {
        return Ok(());
    }
    let loaded = crate::config::load(core.host.as_ref(), &core.paths).map_err(|e| e.to_string())?;
    let db = core.state.open_db(core.host.as_ref()).map_err(|e| e.to_string())?;
    let cx = ssh::Cx { host: &core.host, loaded: &loaded, state: &core.state, db: &db };
    let mut said = ssh::Saying { dry_run: false, said: Vec::new() };
    ssh::terminal_gone(&cx, "a shell in a browser is Terminal in moi's app, and nothing uses this any more", &mut said)
}

/// Write what the run `by` changed to the journal, and keep it for `moi log`.
pub(crate) fn keep_changes(core: &Core, by: &str) {
    let changes = crate::undo::taken(core.host.as_ref(), by);
    if changes.is_empty() {
        return;
    }
    let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
    for change in &changes {
        log.info(&change.line(), &[("job", &change.by), ("place", change.place.key())]);
    }
    let kept = core.state.open_db(core.host.as_ref()).and_then(|db| crate::talk::store(&db, core.host.now(), &changes));
    if let Err(e) = kept {
        log.warn(&format!("the changes above could not be kept for `moi log`: {e}"), &[]);
    }
}

/// Whether a job puts names, monitors and what stands behind them right by moi's records: it takes its
/// turn with the commands that change those (ARCHITECTURE.md § The connector, One change at a time).
fn puts_right(work: &Work) -> bool {
    matches!(
        work,
        Work::DevboxDns(_)
            | Work::Cloudflare(_)
            | Work::Records(_)
            | Work::Routes(_)
            | Work::House(_)
            | Work::Monitors
            | Work::Metrics
            | Work::Network
    )
}

fn run_job(core: &Arc<Core>, work: &Work) -> Outcome {
    let started = Instant::now();
    let _turn = if puts_right(work) {
        match crate::mcp::lock::take_for_job(core.host.as_ref(), &format!("the daemon's job {}", work.label())) {
            Ok(held) => held,
            // its next turn comes by itself
            Err(busy) => {
                return Outcome {
                    status: "ok".to_string(),
                    message: format!("not this time: {busy}"),
                    duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
                };
            }
        }
    } else {
        None
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| match work {
        Work::Check(check) => self::check(core, check),
        Work::Daily => daily(core).map(|message| ("ok".to_string(), message)),
        Work::Snapshot => snapshot(core).map(|message| ("ok".to_string(), message)),
        Work::Backup => {
            let db = core.state.open_db(core.host.as_ref())?;
            let report = crate::backup::run::run(
                &core.host,
                &core.config,
                &core.paths,
                &core.state,
                &db,
                &core.masker,
                &mut |_| {},
            )?;
            let message = report.error.clone().or(report.dir.clone()).unwrap_or_default();
            Ok((if report.ok { "ok" } else { "failed" }.to_string(), message))
        }
        Work::Drill => {
            let db = core.state.open_db(core.host.as_ref())?;
            let report = crate::backup::drill::run(&core.host, &core.config, &core.state, &db)?;
            let failed = report.lines.iter().find(|l| l.contains("FAILED")).cloned();
            Ok((
                if report.ok { "ok" } else { "failed" }.to_string(),
                failed.unwrap_or_else(|| format!("{} checks on {}", report.lines.len(), report.dir)),
            ))
        }
        Work::Boot => boot(core),
        Work::SelfTest(kind) => Ok(checks::self_test(core.host.as_ref(), &core.config, kind)),
        Work::DevboxDns(token) => {
            let db = core.state.open_db(core.host.as_ref())?;
            let api = crate::cloudflare::Api::new(&core.host, token.clone());
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            let kept = crate::devbox::dns::keep_current(&core.host, &api, &db);
            // the monitor exists only while moi keeps a record: without one this push goes nowhere
            let (status, said) = match &kept {
                Ok(message) => ("up", message),
                Err(why) => ("down", why),
            };
            let _ = monitors::push(&core.host, &core.config, &db, monitors::DEVBOX_DNS, status, said);
            Ok(match kept {
                Ok(message) => {
                    if message.starts_with("devbox dns: ") {
                        log.info(&message, &[("job", "devbox:dns")]);
                    }
                    ("ok".to_string(), message)
                }
                Err(why) => {
                    log.error(&why, &[("job", "devbox:dns")]);
                    ("failed".to_string(), why)
                }
            })
        }
        Work::Cloudflare(paths) => {
            let db = core.state.open_db(core.host.as_ref())?;
            let loaded = crate::config::load(core.host.as_ref(), paths)?;
            let report = crate::cloudflare::keep(&core.host, &loaded, &db, true);
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            for line in &report.fixed {
                log.info(&format!("cloudflare: {line}"), &[("job", "cloudflare")]);
            }
            for line in &report.problems {
                log.error(&format!("cloudflare: {line}"), &[("job", "cloudflare")]);
            }
            Ok(match report.problems.first() {
                Some(first) => (
                    "failed".to_string(),
                    format!(
                        "{first}{}",
                        if report.problems.len() > 1 { " (and more: `moi cloudflare status`)" } else { "" }
                    ),
                ),
                None if report.fixed.is_empty() => {
                    ("ok".to_string(), format!("{} pieces as they should be", report.pieces.len()))
                }
                None => ("ok".to_string(), format!("put right: {}", report.fixed.join("; "))),
            })
        }
        Work::Records(paths) => {
            let db = core.state.open_db(core.host.as_ref())?;
            let loaded = crate::config::load(core.host.as_ref(), paths)?;
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            let kept = crate::cloudflare::keep_records(&core.host, &loaded, &db);
            for line in &kept.put_back {
                log.warn(&format!("dns: {line}"), &[("job", "dns-records")]);
            }
            Ok(match kept.problem {
                Some(why) => {
                    log.error(&format!("dns: {why}"), &[("job", "dns-records")]);
                    ("failed".to_string(), why)
                }
                None if kept.put_back.is_empty() => {
                    ("ok".to_string(), format!("{} records as moi made them", kept.looked))
                }
                None => ("ok".to_string(), format!("put back: {}", kept.put_back.join("; "))),
            })
        }
        Work::Routes(paths) => {
            let db = core.state.open_db(core.host.as_ref())?;
            let loaded = crate::config::load(core.host.as_ref(), paths)?;
            let cx = crate::routes::Cx { host: &core.host, loaded: &loaded, state: &core.state, db: &db };
            let docker = crate::docker::Docker::new(Arc::clone(&core.host));
            let straight = crate::init::app::keep_name(&cx);
            let kept = crate::routes::lan::keep(&cx, &docker, false);
            crate::proxy::own::look(core.host.as_ref(), &docker, &db);
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            let job = [("job", "routes")];
            if let Err(why) = straight {
                log.warn(&format!("moi's app is not reached through its public name: {why}"), &job);
            }
            // the names saved, asked as they are served: a wrong one is said once, and stays on the screen
            let before = crate::routes::recheck::kept(&db);
            let book = crate::routes::Book::load(&db);
            // a public name behind the sign-in with no health path: its monitor hears from this job
            for entry in
                book.names.iter().filter(|e| e.public && e.health.is_empty() && e.who == crate::routes::Who::Me)
            {
                let (status, said) = match &entry.problem {
                    None => ("up", "the proxy answers for it".to_string()),
                    Some(why) => ("down", why.clone()),
                };
                let _ = crate::monitors::push(&core.host, &loaded.config, &db, &entry.monitor(), status, &said);
            }
            for wrong in
                crate::routes::recheck::look(&core.host, &docker, loaded.config.network.shared.as_deref(), &book, &db)
            {
                if !before.contains(&wrong) {
                    log.warn(&format!("routes: {} (`{}`)", wrong.line(), wrong.command()), &job);
                }
            }
            for name in &kept.added {
                log.info(&format!("routes: {name} added"), &job);
            }
            for name in &kept.removed {
                log.info(&format!("routes: {name} removed"), &job);
            }
            for file in &kept.repaired {
                log.warn(&format!("routes: put right, because it stopped every reload of Traefik: {file}"), &job);
            }
            for line in &kept.problems {
                log.error(&format!("routes: {line}"), &job);
            }
            // what waits for the user is said once, when it is new, and is no failure
            let said_before: Vec<String> = db
                .setting(crate::routes::lan::WAITING)
                .and_then(|text| serde_json::from_str(&text).ok())
                .unwrap_or_default();
            for line in kept.waiting.iter().filter(|line| !said_before.contains(line)) {
                log.info(&format!("routes: waiting for you: {line}"), &job);
            }
            db.set_setting(crate::routes::lan::WAITING, &serde_json::to_string(&kept.waiting).unwrap_or_default());
            if let Some(line) = &kept.homepage {
                log.info(&format!("routes: {line}"), &job);
            }
            // an app of the user's that does not fit moi waits for its one question
            crate::fit::look(&core.host, &core.config, &db);
            // the cards in Homepage follow the names this look left
            let cards = crate::homepage::cards::keep(&cx, &docker);
            let said = cards.as_ref().and_then(crate::homepage::cards::Synced::summary);
            let cards_failed = cards.as_ref().is_some_and(|synced| synced.problem.is_some());
            if let Some(line) = &said {
                if cards_failed {
                    log.error(&format!("routes: {line}"), &job);
                } else {
                    log.info(&format!("routes: {line}"), &job);
                }
            }
            let with_cards = |summary: String| match &said {
                Some(line) => format!("{summary}; {line}"),
                None => summary,
            };
            Ok(match (&kept.stopped, kept.problems.is_empty() && !cards_failed) {
                // a server without a proxy has no names, and that is no failure
                (Some(why), true) => ("ok".to_string(), with_cards(format!("no names: {why}"))),
                (Some(why), false) => ("failed".to_string(), with_cards(format!("no names: {why}"))),
                (None, true) => ("ok".to_string(), with_cards(kept.summary())),
                (None, false) => ("failed".to_string(), with_cards(kept.summary())),
            })
        }
        Work::House(paths) => {
            let db = core.state.open_db(core.host.as_ref())?;
            let loaded = crate::config::load(core.host.as_ref(), paths)?;
            let cx = crate::routes::Cx { host: &core.host, loaded: &loaded, state: &core.state, db: &db };
            let docker = crate::docker::Docker::new(Arc::clone(&core.host));
            let looked = crate::house::look(&cx, &docker);
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            let job = [("job", "house")];
            for line in &looked.problems {
                log.error(&format!("house: {line}"), &job);
            }
            Ok(match (looked.problems.first(), looked.said.is_empty()) {
                (Some(first), _) => ("failed".to_string(), first.clone()),
                (None, true) => ("ok".to_string(), "nothing to keep".to_string()),
                (None, false) => ("ok".to_string(), looked.said.join("; ")),
            })
        }
        Work::Monitors => {
            let db = core.state.open_db(core.host.as_ref())?;
            Ok(("ok".to_string(), keep_monitors(core, &db, false).0))
        }
        Work::Metrics => {
            let db = core.state.open_db(core.host.as_ref())?;
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            let kept = crate::beszel::keep(&core.host, &core.config, &db);
            for line in &kept.done {
                log.info(&format!("metrics: {line}"), &[("job", "metrics")]);
            }
            Ok(match kept.standing.problem() {
                Some(problem) => ("failed".to_string(), problem),
                None => ("ok".to_string(), kept.standing.parts()),
            })
        }
        Work::Updates(paths) => {
            let db = core.state.open_db(core.host.as_ref())?;
            let loaded = crate::config::load(core.host.as_ref(), paths)?;
            let cx = crate::routes::Cx { host: &core.host, loaded: &loaded, state: &core.state, db: &db };
            let docker = crate::docker::Docker::new(Arc::clone(&core.host));
            let report = match crate::updates::run(&cx, &docker, None) {
                Ok(report) => report,
                Err(why) => return Ok(("failed".to_string(), why)),
            };
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            for line in &report.unknown {
                log.warn(&format!("updates: {line}"), &[("job", "updates")]);
            }
            for line in &report.failed {
                log.error(&format!("updates: {line}"), &[("job", "updates")]);
            }
            // told once: the same image is not tried again, and the next night's run says up
            let status = if report.failed.is_empty() { "up" } else { "down" };
            if let Err(why) =
                crate::monitors::push(&core.host, &loaded.config, &db, crate::updates::MONITOR, status, &report.line())
            {
                log.warn(&format!("updates: {why}"), &[("job", "updates")]);
            }
            Ok((if report.failed.is_empty() { "ok" } else { "failed" }.to_string(), report.line()))
        }
        Work::Network => {
            let db = core.state.open_db(core.host.as_ref())?;
            let docker = crate::docker::Docker::new(Arc::clone(&core.host));
            let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
            Ok(match crate::network::keep(&core.host, &docker, &core.config, &db, true) {
                None => ("ok".to_string(), "no shared network".to_string()),
                Some(kept) => {
                    for name in &kept.connected {
                        log.info(
                            &format!("network: put {name} back on {}", kept.standing.network),
                            &[("job", "network")],
                        );
                    }
                    for problem in &kept.standing.problems {
                        log.error(&format!("network: {problem}"), &[("job", "network")]);
                    }
                    match kept.standing.problems.first() {
                        Some(first) => ("failed".to_string(), first.clone()),
                        None if kept.connected.is_empty() => ("ok".to_string(), "everything is on it".to_string()),
                        None => ("ok".to_string(), format!("put back: {}", kept.connected.join(", "))),
                    }
                }
            })
        }
        Work::Stacks => {
            let db = core.state.open_db(core.host.as_ref())?;
            Ok(match crate::boot::renew(&core.host, &core.config, &db) {
                Some(why) => ("ok".to_string(), format!("which stacks run is not recorded for now: {why}")),
                None => {
                    let stopped = crate::boot::stopped_before(&db).map(|(stopped, _)| stopped).unwrap_or_default();
                    let message = if stopped.is_empty() {
                        "every stack of the boot list runs".to_string()
                    } else {
                        format!("stopped, and left stopped after a boot: {}", stopped.join(", "))
                    };
                    ("ok".to_string(), message)
                }
            })
        }
        Work::Verify => verify(core),
        Work::Firewall => firewall(
            core,
            &core.config.firewall.chains,
            "Docker started again, which rebuilds its own firewall rules: moi puts its chains back next to them",
        )
        .map(|message| ("ok".to_string(), message)),
        Work::Heal(rule, why) => {
            let healer = crate::heal::Healer {
                host: Arc::clone(&core.host),
                docker: crate::docker::Docker::new(Arc::clone(&core.host)),
                state: core.state.clone(),
                act: true,
            };
            // a rule with a precondition acts only when it does not hold (the proxy is still on its network: nothing to do)
            let report = if healer.needed(rule) { healer.fire_and_queue(rule, why) } else { None };
            Ok(("ok".to_string(), report.unwrap_or_else(|| "nothing to do".to_string())))
        }
    }));
    let (status, message) = match result {
        Ok(Ok(done)) => done,
        Ok(Err(e)) => ("failed".to_string(), e.to_string()),
        Err(_) => ("failed".to_string(), "the job crashed".to_string()),
    };
    Outcome { status, message, duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX) }
}

/// How long a push that failed waits before each new try, in seconds.
const PUSH_AGAIN: [u64; 2] = [10, 30];

/// One scheduled run of a check: recorded, pushed to its monitor, written to the journal.
fn check(core: &Arc<Core>, check: &Arc<dyn checks::Check>) -> Result<(String, String), Error> {
    let db = core.state.open_db(core.host.as_ref())?;
    let mut result = checks::run(&core.host, &core.config, &db, check, Mode::Record)?;
    let log = Logger::new(Arc::clone(&core.host), &checks::journal_tag(&check.name())).with_masker(core.masker.clone());
    let line = format!("{}: {}", result.status.as_str(), result.message);
    match result.status {
        Status::Up => log.info(&line, &[("check", &result.name)]),
        Status::Down => log.warn(&line, &[("check", &result.name)]),
    }
    if result.monitor.is_some() {
        let mut pushed = checks::push(&core.host, &core.config, &db, &result);
        // Uptime Kuma not up yet (after a boot it answers 502): tried again, not lost
        for wait in PUSH_AGAIN {
            if !pushed.starts_with("push failed") {
                break;
            }
            core.host.sleep(std::time::Duration::from_secs(wait));
            pushed = checks::push(&core.host, &core.config, &db, &result);
        }
        // a monitor that cannot be reached is worth a line; "not bound yet" is a state
        if pushed.starts_with("push failed") {
            log.warn(&pushed, &[("check", &result.name)]);
        }
        result.pushed = Some(pushed);
    }
    Ok((result.status.as_str().to_string(), result.message))
}

/// The daily job: a full snapshot and audit whatever the watcher saw, housekeeping, and a word to the
/// freshness monitor that the server still describes itself.
fn daily(core: &Arc<Core>) -> Result<String, Error> {
    let host = &core.host;
    let db = core.state.open_db(host.as_ref())?;
    let log = Logger::new(Arc::clone(host), "moi").with_masker(core.masker.clone());
    // devbox updates itself by its own timer and keeps a record of it: after an update, moi's records
    // follow (its identity among the backup paths), and the snapshot below records the new release
    let devbox_updates = crate::devbox::updates_since(host.as_ref(), &db);
    for update in &devbox_updates {
        log.info(&crate::devbox::updated(update), &[("job", "daily")]);
    }
    if !devbox_updates.is_empty() {
        crate::devbox::records::extend_backup_paths(host.as_ref(), &core.config, &core.paths);
    }
    // the copies `moi pull` brought, past their days
    crate::bundle::prune_pulled(host.as_ref(), std::path::Path::new(&core.config.state.dir));
    // what the VM's sleeps wrote in the last day, which devbox warns about past what a disk should take
    if crate::devbox::enabled(host.as_ref(), &core.config) {
        crate::devbox::look_at_sleeps(host.as_ref(), &db);
    }
    let done = (|| -> Result<String, Error> {
        let (report, _) = crate::snapshot::capture(host, &core.config, &core.state, &db, &core.masker)?;
        let audit = crate::audit::run(host, &core.config, &core.state, &core.masker)?;
        crate::context::write(host.as_ref(), &core.config, &core.state, &core.masker)?;
        // what changed since yesterday's run: the commits of the last day
        let since = crate::host::unix_seconds(host.now()) - 86_400;
        let history = crate::state::history::History::open(host.as_ref(), &core.state)?;
        let changes = history
            .log(1000)?
            .iter()
            .filter(|e| crate::host::parse_rfc3339(&e.time).is_some_and(|t| crate::host::unix_seconds(t) > since))
            .count();
        // history older than the user wants to keep becomes one commit
        if let Some(keep) = core.config.state.history_keep {
            let cutoff = crate::host::unix_seconds(host.now()) - i64::try_from(keep.as_secs()).unwrap_or(i64::MAX);
            match history.squash_before(host.as_ref(), &core.state, cutoff) {
                Ok(0) => {}
                Ok(folded) => log.info(
                    &format!("history: {folded} snapshots older than state.history_keep folded into one"),
                    &[("job", "daily")],
                ),
                Err(e) => log.warn(&format!("history: could not fold old snapshots: {e}"), &[("job", "daily")]),
            }
        }
        // which firewall is in charge and what moi opened in it, for the screen, which asks nothing itself
        crate::firewall::ports::record(host, &core.config, &core.state);
        // the updates that wait, for the screen: from the package lists as they are, never fetched for this
        if let Some(manager) = crate::system::detect(host.as_ref()).manager() {
            match manager.updates_asked(host.as_ref()) {
                Some(updates) => db.set_setting(crate::system::packages::UPDATES, &updates.to_string()),
                None => db.unset_setting(crate::system::packages::UPDATES),
            }
        }
        // the cleanup: what is left over goes, after the night's backup succeeded (§ Cleanup, Every day)
        let turn = crate::mcp::lock::take_for_job(host.as_ref(), "the daemon's daily cleanup")?;
        let cleaned = crate::clean::daily(host, &core.config, &core.paths, &core.state, &db);
        drop(turn);
        if !cleaned.skipped.is_empty() {
            log.info(&format!("clean: skipped, {}", cleaned.skipped), &[("job", "daily")]);
        } else if cleaned.removed > 0 {
            log.info(
                &format!("clean: {} removed, {} freed", cleaned.removed, crate::audit::human(cleaned.freed)),
                &[("job", "daily")],
            );
        }
        let gone = crate::clean::names::tidy(host, &core.config, &core.paths, &db);
        if !gone.is_empty() {
            log.info(&format!("clean: names of containers that are gone: {}", gone.join(", ")), &[("job", "daily")]);
        }
        // what waits for an answer, for the screen
        crate::clean::look(host, &core.config, &core.state, &db);
        let stale: Vec<&str> = report.failed().map(|c| c.name.as_str()).collect();
        let mut message = format!("snapshot OK, {changes} changes today");
        if let Some(update) = devbox_updates.last() {
            message.push_str(&format!("; {}", crate::devbox::updated(update)));
        }
        if !stale.is_empty() {
            message.push_str(&format!(" (stale: {})", stale.join(", ")));
        }
        // the cleanup itself failing is the one thing of it that alerts: the job fails with what it said
        if !cleaned.problems.is_empty() {
            return Err(Error::Usage(format!("the cleanup could not remove: {}", cleaned.problems.join("; "))));
        }
        if audit.gaps() > 0 {
            log.warn(&format!("audit: {} gaps (moi audit)", audit.gaps()), &[("job", "daily")]);
        }
        Ok(message)
    })();
    // links that have expired are deleted even if their bucket rule did not
    if core.config.context.share.enabled
        && let Err(e) = crate::context::share::expire(host, &core.config, &db)
    {
        log.warn(&format!("cannot delete expired shares: {e}"), &[("job", "daily")]);
    }
    let (status, message) = match &done {
        Ok(message) => ("up", message.clone()),
        Err(e) => ("down", format!("snapshot failed: {e}")),
    };
    let _ = monitors::push(host, &core.config, &db, "freshness:snapshot", status, &message);
    done
}

/// Keep moi's monitors as moi wants them, and say so in the journal when something was done or could
/// not be. `changed`: something on the server just changed. With what it came to: whether anything was
/// done or went wrong (the rest is only worth saying where the job itself is asked about).
fn keep_monitors(core: &Arc<Core>, db: &crate::state::db::Db, changed: bool) -> (String, bool) {
    let job = [("job", "monitors")];
    let log = Logger::new(Arc::clone(&core.host), "moi").with_masker(core.masker.clone());
    let _turn = match crate::mcp::lock::take_for_job(core.host.as_ref(), "the daemon's job monitors") {
        Ok(held) => held,
        Err(busy) => return (format!("not this time: {busy}"), false),
    };
    if db.setting(monitors::alerts::NTFY_LEAVES).is_some()
        && let Err(why) = monitors::alerts::ntfy_leaves(&core.host, &core.paths, &core.config, db)
    {
        log.warn(&format!("ntfy stays on moi's monitors for now: {why}"), &job);
    }
    match monitors::keep_in_sync(&core.host, &core.config, &core.state, db, changed) {
        Ok(kept) => {
            if let Some(report) = &kept.report {
                log.info(&format!("monitors: {}", report.summary()), &job);
                for failure in &report.failed {
                    log.warn(&format!("monitor {}: {}", failure.monitor, failure.error), &job);
                }
            }
            (kept.summary(), kept.report.is_some())
        }
        Err(e) => {
            log.warn(&format!("monitors not synced: {e}"), &job);
            (format!("not synced: {e}"), true)
        }
    }
}

/// Who changed what the snapshot job's monitor sync changed, as `moi log` says it.
pub(crate) const MONITORS_AFTER_SNAPSHOT: &str = "the daemon's job monitors (after a snapshot)";

/// The snapshot after a change, and the monitors that follow from it.
fn snapshot(core: &Arc<Core>) -> Result<String, Error> {
    let host = &core.host;
    let db = core.state.open_db(host.as_ref())?;
    let (report, commit) = crate::snapshot::capture(host, &core.config, &core.state, &db, &core.masker)?;
    let mut message = match &commit {
        Some(entry) => format!("{} files changed: {}", report.changed.len(), entry.subject),
        None => "nothing changed".to_string(),
    };
    if core.config.monitors.kuma.enabled {
        // said here only when something happened: the `monitors` job says the rest. What it changes
        // is the monitors job's in `moi log`, though this run keeps it
        let _by = crate::talk::by(MONITORS_AFTER_SNAPSHOT);
        let (said, acted) = keep_monitors(core, &db, true);
        if acted {
            message.push_str(&format!("; monitors: {said}"));
        }
    }
    // what changed is off-site within the hour (the nightly backup pushes it in any case)
    if commit.is_some()
        && crate::bundle::push_if_due(host, &core.config, &core.state, &db) == Some(crate::bundle::Pushed::Saved)
    {
        message.push_str("; state bundle pushed");
    }
    Ok(message)
}

/// This boot's id, as the kernel gives it.
/// The boot the server is in counts as dealt with: what `moi init` does before it starts the
/// service, so that the daemon's first start (no boot of its own on record) does not take itself for a
/// boot and load the firewall or start the stacks again.
pub fn record_boot(host: &dyn crate::host::Host, db: &crate::state::db::Db) -> Result<(), Error> {
    let Some(id) = boot_id(host) else { return Ok(()) };
    db.conn()
        .execute("INSERT INTO settings (key, value) VALUES ('daemon.boot_id', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [id])
        .map(|_| ())
        .map_err(|e| Error::Db(e.to_string()))
}

/// Whether the boot job has dealt with the boot the machine is in. A machine that names no boot has
/// none to deal with.
pub(crate) fn boot_dealt_with(host: &dyn crate::host::Host, db: &crate::state::db::Db) -> bool {
    let Some(id) = boot_id(host) else { return true };
    let dealt: Option<String> =
        db.conn().query_row("SELECT value FROM settings WHERE key = 'daemon.boot_id'", [], |r| r.get(0)).ok();
    dealt.as_deref() == Some(id.as_str())
}

pub(crate) fn boot_id(host: &dyn crate::host::Host) -> Option<String> {
    host.read_to_string(std::path::Path::new("/proc/sys/kernel/random/boot_id"))
        .ok()
        .map(|id| id.trim().to_string())
        .filter(|id| !id.is_empty())
}

/// Replace these managed chains, for both address families.
fn firewall(core: &Arc<Core>, chains: &[String], why: &str) -> Result<String, Error> {
    use crate::firewall::{self, Family};
    // a firewall of the system's own that runs is in charge: moi's chains are not put next to it
    let charge = firewall::ports::in_charge(core.host.as_ref(), Some(&core.config));
    if charge.theirs() {
        return Ok(format!("firewall: {} is in charge, moi's own rules are not applied", charge.name()));
    }
    let db = core.state.open_db(core.host.as_ref())?;
    let before: usize = Family::ALL
        .iter()
        .filter_map(|family| firewall::live(core.host.as_ref(), &core.config, *family))
        .map(|live| live.lines().filter(|line| line.starts_with("-A ")).count())
        .sum();
    // chains that are what moi applied, from rules files that did not change, are put in force again
    // all the same (a boot may have emptied a chain moi does not read back), and that is no change
    let same = Family::ALL
        .iter()
        .all(|family| firewall::diff(core.host.as_ref(), &core.config, &db, *family).is_ok_and(|d| d.is_empty()));
    let mut rules = 0;
    for family in Family::ALL {
        rules += firewall::apply(core.host.as_ref(), &core.config, &db, family, chains)?.rules;
    }
    if same {
        return Ok(format!("firewall: {rules} rules in {}", chains.join(", ")));
    }
    crate::talk::changed(
        core.host.as_ref(),
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("the firewall chains {}", chains.join(", ")),
            why,
        )
        .before(format!("{before} rules in the chains"))
        .after(format!("{rules} rules, as configured"))
        .undo("none needed: these are the rules that were in force before the boot (`moi firewall status` shows them)"),
    );
    Ok(format!("firewall: {rules} rules in {}", chains.join(", ")))
}

/// Compose project directories a `boot.compose_up` entry names: the directory itself, or with `/**`
/// every directory below it (three levels) that has a compose file — in sorted order.
pub fn compose_dirs(host: &dyn crate::host::Host, entry: &str) -> Vec<String> {
    use std::path::{Path, PathBuf};
    let has_compose = |dir: &Path| {
        ["compose.yaml", "compose.yml", "docker-compose.yml", "docker-compose.yaml"]
            .iter()
            .any(|f| host.exists(&dir.join(f)))
    };
    let Some(top) = entry.strip_suffix("/**") else {
        return if has_compose(Path::new(entry)) { vec![entry.to_string()] } else { Vec::new() };
    };
    let mut found = Vec::new();
    let mut level: Vec<PathBuf> = vec![PathBuf::from(top)];
    for _ in 0..3 {
        let mut below = Vec::new();
        for dir in &level {
            for name in host.read_dir(dir).unwrap_or_default() {
                let child = dir.join(name);
                if host.metadata(&child).is_ok_and(|m| m.kind == crate::host::FileKind::Dir) {
                    if has_compose(&child) {
                        found.push(child.to_string_lossy().into_owned());
                    } else {
                        below.push(child);
                    }
                }
            }
        }
        level = below;
    }
    found.sort();
    found
}

/// Why the firewall's rules are applied at a boot.
const BOOT_FIREWALL: &str =
    "after a boot: the kernel keeps no firewall rules across a reboot, so moi applies its own again";

/// What the first start after a boot does: the firewall's built-in chains at once, then wait for the
/// data mounts and for Docker, the rest of the firewall, and the compose stacks that are not up yet.
fn boot(core: &Arc<Core>) -> Result<(String, String), Error> {
    use std::time::Duration;
    let host = &core.host;
    let config = &core.config;
    let log = Logger::new(Arc::clone(host), "moi").with_masker(core.masker.clone());
    let (mut done, mut problems): (Vec<String>, Vec<String>) = (Vec::new(), Vec::new());
    crate::firewall::ports::record(host, config, &core.state);
    let wait = |ready: &dyn Fn() -> bool, limit: u64| -> bool {
        let mut waited = 0;
        while !ready() && waited < limit {
            host.sleep(Duration::from_secs(2));
            waited += 2;
        }
        ready()
    };
    // 1. the host's own firewall must not wait for anything
    let (own, later): (Vec<String>, Vec<String>) =
        config.firewall.chains.iter().cloned().partition(|chain| crate::firewall::builtin(chain));
    if config.firewall.manage && !own.is_empty() {
        match firewall(core, &own, BOOT_FIREWALL) {
            Ok(message) => done.push(message),
            Err(e) => problems.push(format!("firewall not applied: {e}")),
        }
    }
    // 2. data that stacks need
    let missing: Vec<&String> = config
        .boot
        .wait_for_mounts
        .iter()
        .filter(|mount| !wait(&|| crate::snapshot::mounts(host.as_ref()).iter().any(|m| m.target == **mount), 300))
        .collect();
    for mount in &missing {
        problems.push(format!("{mount} is not mounted after 5 minutes"));
    }
    // 3. Docker, and the chains it has to exist for
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let stacks = &config.boot.compose_up;
    let needs_docker = !later.is_empty() && config.firewall.manage || !stacks.is_empty();
    if needs_docker {
        if wait(&|| docker.ping(), 120) {
            if config.firewall.manage && !later.is_empty() {
                match firewall(core, &config.firewall.chains, BOOT_FIREWALL) {
                    Ok(message) => done.push(message),
                    Err(e) => problems.push(format!("firewall not applied: {e}")),
                }
            }
            // 4. stacks, in the configured order — unless what they keep their data on is missing. Only
            // those that ran before the boot: a stack the user stopped stays stopped
            if missing.is_empty() {
                let running: Vec<String> = docker
                    .containers(false)
                    .unwrap_or_default()
                    .iter()
                    .filter_map(|c| c["Labels"]["com.docker.compose.project.working_dir"].as_str().map(str::to_string))
                    .collect();
                let db = core.state.open_db(host.as_ref())?;
                crate::boot::keep_before(&db);
                let stopped = crate::boot::stopped_before(&db).map(|(stopped, _)| stopped).unwrap_or_default();
                let mut left = Vec::new();
                let healer = crate::heal::Healer {
                    host: Arc::clone(host),
                    docker: docker.clone(),
                    state: core.state.clone(),
                    act: true,
                };
                let mut started = 0;
                for dir in crate::boot::stacks(host.as_ref(), config) {
                    if running.contains(&dir) {
                        continue;
                    }
                    if stopped.contains(&dir) {
                        left.push(dir);
                        continue;
                    }
                    let undo = format!("`moi boot remove {dir}`");
                    match healer.compose_up(
                        &dir,
                        "after a boot, the stacks of `boot.compose_up` that ran before it are brought up once Docker runs",
                        &undo,
                    ) {
                        Ok(()) => started += 1,
                        Err(e) => problems.push(e),
                    }
                }
                done.push(format!("{started} stacks started"));
                if !left.is_empty() {
                    done.push(format!("left stopped, as they were before the boot: {}", left.join(", ")));
                }
            } else if !stacks.is_empty() {
                problems.push("stacks not started: their data is not mounted".to_string());
            }
        } else {
            problems.push("Docker did not come up within 2 minutes".to_string());
        }
    }
    // 5. containers Docker gave up on: a restart policy brings a container back when it stops, but a
    // container whose start fails at boot (a Swarm network not there yet: "network … not found")
    // is left exited for good, with every site behind it
    if wait(&|| docker.ping(), if needs_docker { 0 } else { 30 }) {
        let (started, failed) = start_what_docker_gave_up_on(&docker, &|| host.sleep(Duration::from_secs(30)));
        if !started.is_empty() {
            for name in &started {
                crate::talk::changed(
                    host.as_ref(),
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("the container {name}"),
                        "after a boot, Docker could not start it and does not try again (its restart policy says it runs)",
                    )
                    .before("exited, with a start error")
                    .after("started")
                    .undo(crate::undo::command(crate::undo::Action::Container { name: name.clone(), running: false })),
                );
            }
            done.push(format!("started what Docker gave up on at boot: {}", started.join(", ")));
        }
        problems.extend(failed);
    }
    // this boot is dealt with, whatever came of it: a restart of the service must not do it again
    if let Some(id) = boot_id(host.as_ref()) {
        let db = core.state.open_db(host.as_ref())?;
        crate::boot::boot_done(host, &db);
        // what the containers that started wrote in /etc as they did (`remade`)
        crate::remade::record(host.as_ref(), &docker.containers_inspect().unwrap_or_default(), &db);
        db.conn()
            .execute("INSERT INTO settings (key, value) VALUES ('daemon.boot_id', ?1) ON CONFLICT(key) DO UPDATE SET value = excluded.value", [id])
            .map_err(|e| Error::Db(e.to_string()))?;
    }
    for problem in &problems {
        log.warn(&format!("boot: {problem}"), &[("job", "boot")]);
    }
    let said: Vec<String> = done.into_iter().chain(problems.iter().cloned()).collect();
    let message = if said.is_empty() { "nothing to do".to_string() } else { said.join("; ") };
    Ok((if problems.is_empty() { "ok" } else { "failed" }.to_string(), message))
}

/// Containers whose restart policy says they run (`always`, `unless-stopped`) but that Docker could
/// not start: exited with a start error (`State.Error`), which no restart policy retries. Each is
/// started again, up to ten times half a minute apart, while what it needs comes up. Returns the
/// names started and, for the rest, why not.
pub fn start_what_docker_gave_up_on(docker: &crate::docker::Docker, pause: &dyn Fn()) -> (Vec<String>, Vec<String>) {
    let gave_up_on = || -> Vec<(String, String)> {
        docker
            .containers_inspect()
            .unwrap_or_default()
            .iter()
            .filter(|c| {
                matches!(c["HostConfig"]["RestartPolicy"]["Name"].as_str(), Some("always" | "unless-stopped"))
                    && c["State"]["Status"] == "exited"
                    && c["State"]["Error"].as_str().is_some_and(|e| !e.is_empty())
            })
            .map(|c| {
                let name = c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
                (name, c["State"]["Error"].as_str().unwrap_or_default().to_string())
            })
            .collect()
    };
    let mut started = Vec::new();
    let mut left = gave_up_on();
    for attempt in 0..10 {
        if left.is_empty() {
            break;
        }
        if attempt > 0 {
            pause();
        }
        let mut still = Vec::new();
        for (name, error) in left {
            match docker.start(&name) {
                Ok(()) => started.push(name),
                Err(e) => still.push((name, if e.to_string().is_empty() { error } else { e.to_string() })),
            }
        }
        left = still;
    }
    let failed = left.into_iter().map(|(name, why)| format!("{name} did not start: {why}")).collect();
    (started, failed)
}

/// The verification after a boot: the checklist, to the journal, the login message and the monitor.
fn verify(core: &Arc<Core>) -> Result<(String, String), Error> {
    use crate::restore::verify;
    use crate::screen::login;
    let host = &core.host;
    let db = core.state.open_db(host.as_ref())?;
    // again, for what a container wrote a while after it started (`remade`)
    let docker = crate::docker::Docker::new(host.clone());
    crate::remade::record(host.as_ref(), &docker.containers_inspect().unwrap_or_default(), &db);
    let items = verify::verify(host, &core.config, &core.paths, &core.state, &db)?;
    // no boot to judge: a look again at what the last one left, taking off what is back
    if verify::pending(&db).is_none() {
        let before = verify::last(&db).map(|b| b.failed.len()).unwrap_or_default();
        verify::clear_what_holds_no_longer(host.as_ref(), &db, &items);
        let after = verify::last(&db).map(|b| b.failed.len()).unwrap_or_default();
        return Ok((
            "ok".to_string(),
            format!(
                "looked again: {after} of what was not back since the boot is still not, {} back since",
                before - after
            ),
        ));
    }
    let failed: Vec<&verify::Item> = items.iter().filter(|i| !i.ok).collect();
    let log = Logger::new(Arc::clone(host), "moi").with_masker(core.masker.clone());
    // still starting: nothing is recorded, nobody is alerted, and it is looked at again
    let settling = verify::settling(host.as_ref(), &db);
    if let Some(elapsed) = settling.filter(|_| !failed.is_empty()) {
        verify::looked(&db, &items);
        let back = items.len() - failed.len();
        let still: Vec<&str> = failed.iter().map(|i| i.what.as_str()).collect();
        return Ok((
            "settling".to_string(),
            format!(
                "{}: {back} of {} back; still starting: {}",
                verify::starting(elapsed),
                items.len(),
                still.join("; ")
            ),
        ));
    }
    for item in &failed {
        log.warn(&format!("verify: ✗ {} → {}", item.what, item.hint), &[("job", "verify")]);
    }
    let summary = if failed.is_empty() {
        match settling {
            Some(elapsed) => format!(
                "back after the reboot in {}: all {} checks passed",
                crate::screen::draw::took(u64::try_from(elapsed).unwrap_or(0) * 1000),
                items.len()
            ),
            None => format!("verify OK: all {} checks passed after boot", items.len()),
        }
    } else {
        format!("verify FAILED: {} of {} checks, first: {}", failed.len(), items.len(), failed[0].what)
    };
    log.info(&summary, &[("job", "verify")]);
    verify::record(host.as_ref(), &db, &items);
    // whoever logs in next sees how the last boot went: on moi's screen, or where that is not shown, here
    let motd = format!("moi: {summary}\n{}", failed.iter().map(|i| format!("  ✗ {}\n", i.what)).collect::<String>());
    if !login::installed(host.as_ref()) && host.create_dir_all(std::path::Path::new("/run/motd.d"), 0o755).is_ok() {
        let _ = host.write(std::path::Path::new(login::MESSAGE), core.masker.mask(&motd).as_bytes(), 0o644);
    }
    let message: String = summary.chars().take(180).collect();
    let _ =
        monitors::push(host, &core.config, &db, "boot:verify", if failed.is_empty() { "up" } else { "down" }, &message);
    // this boot has been judged: from now on snapshots say again what is expected
    verify::verified(&db);
    verify::refresh(host.as_ref(), &core.state, &db);
    Ok((if failed.is_empty() { "ok" } else { "failed" }.to_string(), summary))
}
