//! What moi brings up after a boot, and what it leaves as the owner left it (ARCHITECTURE.md § Daemon,
//! "Boot").
//!
//! `boot.compose_up` lists the Compose projects the daemon's boot job brings up once Docker runs. A
//! stack on that list that the owner stopped stays stopped across a reboot: the daemon records which
//! stacks of the list run (`record`, after every snapshot and in the daily job), and the boot job
//! brings up only those that ran before the boot. Seen on a real server: a DDNS container the owner had
//! stopped more than once came back at every boot, because the boot job brought up every stack of the
//! list, and `docker update --restart=no` cannot stop that (`compose up` makes the container again).
//!
//! A stack the owner stopped is said by `moi status` and asked about once by `moi doctor` at a
//! terminal: whether to take it off the list. `moi boot` lists the stacks and takes one off or puts one
//! back, each as a change.

use std::collections::BTreeSet;
use std::sync::Arc;

use serde_json::{Value, json};

use crate::config::{Config, Paths};
use crate::host::Host;
use crate::state::db::Db;

/// Where the daemon keeps which stacks of the list ran when it last looked.
const RECORD: &str = "boot.stacks";
/// Where a no to taking a stopped stack off the list is kept, by its directory.
const KEPT: &str = "boot.kept_on_list";
/// The record as it was when the machine booted, for `moi verify` after it.
const BEFORE: &str = "boot.before";
/// What came back with the last boot, as it stood when the boot job was done.
const CAME_BACK: &str = "boot.came_back";
/// The restart policies moi set to `no` when it stopped a stack (`moi boot remove`), by container, to be
/// put back by `moi boot add`.
const POLICIES: &str = "boot.policies";

/// The Compose project directories `boot.compose_up` names, in its order, but those of `boot.leave`.
#[must_use]
pub fn stacks(host: &dyn Host, config: &Config) -> Vec<String> {
    let mut seen = BTreeSet::new();
    config
        .boot
        .compose_up
        .iter()
        .flat_map(|entry| crate::daemon::compose_dirs(host, entry))
        .filter(|dir| !config.boot.leave.contains(dir) && seen.insert(dir.clone()))
        .collect()
}

/// The Compose project directories with a container running now; `None` when Docker does not answer.
#[must_use]
pub fn running(host: &Arc<dyn Host>) -> Option<BTreeSet<String>> {
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let containers = docker.containers(false).ok()?;
    Some(
        containers
            .iter()
            .filter_map(|c| c["Labels"]["com.docker.compose.project.working_dir"].as_str().map(str::to_string))
            .collect(),
    )
}

/// Which stacks of the list run now, kept for the next boot. Nothing is kept when Docker does not answer
/// (a Docker that is stopping says nothing about what the owner wants).
pub fn record(host: &Arc<dyn Host>, config: &Config, db: &Db) {
    let list = stacks(host.as_ref(), config);
    if list.is_empty() {
        db.unset_setting(RECORD);
        return;
    }
    let Some(up) = running(host) else { return };
    let (running, stopped): (Vec<String>, Vec<String>) = list.into_iter().partition(|dir| up.contains(dir));
    let at = crate::host::unix_seconds(host.now());
    db.set_setting(RECORD, &json!({"at": at, "running": running, "stopped": stopped}).to_string());
}

/// Whether the machine is on its way down (`systemctl is-system-running` says `stopping`): the
/// containers that stop then are stopped by the shutdown, not by the owner.
fn going_down(host: &dyn Host) -> bool {
    host.run(&crate::host::Cmd::new("systemctl").args(["is-system-running"]))
        .is_ok_and(|out| out.stdout_str().trim() == "stopping")
}

/// Renew the record from what Docker says now, and say as a change what was started outside moi since
/// the last one. Called whenever something may have changed which stacks run: by the daemon as it
/// starts and at every `start`, `die` and `destroy` of a Compose container (its job `stacks`), and by
/// every snapshot, the daemon's and a command's (`snapshot::capture`). 6U of QA pass 6: the record was renewed
/// only after the daemon's own snapshot, which waits until changes have been quiet for two minutes, and
/// a reboot inside that wait brought up a stack the owner had just stopped.
///
/// Nothing is renewed, and why is returned, while the record cannot be trusted to say what the owner
/// wants: until the boot job has dealt with this boot (it reads the record of before the boot, and
/// what has not started yet is not stopped), and while the machine goes down.
pub fn renew(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<&'static str> {
    if stacks(host.as_ref(), config).is_empty() {
        db.unset_setting(RECORD);
        return None;
    }
    if !crate::daemon::boot_dealt_with(host.as_ref(), db) {
        return Some("this boot's stacks are not brought up yet");
    }
    if going_down(host.as_ref()) {
        return Some("the machine is going down");
    }
    started_outside(host, config, db);
    record(host, config, db);
    None
}

/// The stacks of the list that were stopped when the daemon last looked, and when it looked; `None`
/// when it never did (a server from before this record: then every stack of the list is brought up).
#[must_use]
pub fn stopped_before(db: &Db) -> Option<(Vec<String>, i64)> {
    let value: Value = serde_json::from_str(&db.setting(RECORD)?).ok()?;
    let stopped = value["stopped"].as_array()?.iter().filter_map(|d| d.as_str().map(str::to_string)).collect();
    Some((stopped, value["at"].as_i64().unwrap_or(0)))
}

/// At a boot, before anything is brought up: keep the record as it was before the boot, for `moi verify`.
pub fn keep_before(db: &Db) {
    db.unset_setting(CAME_BACK);
    match db.setting(RECORD) {
        Some(record) => db.set_setting(BEFORE, &record),
        None => db.unset_setting(BEFORE),
    }
}

/// The stacks that were stopped before the boot and came back with it: their restart policy, or
/// something else than moi, started them while the boot settled (`moi verify` names them). Decided by
/// each container's own start time (`State.StartedAt`), read from Docker: a stack came back with the
/// boot only when a container of it started between the boot and the end of its settling
/// ([`crate::restore::verify::SETTLE`]). What started later is the owner's start, not the boot's (4AM
/// of QA pass 4), and with no record of the boot to go by nothing is blamed on it (5D of QA pass 5:
/// Dozzle, started by hand two days after a boot that froze no list, "came back with the reboot", and
/// `moi verify` failed on it). The list frozen when the boot job was done is a cache of this answer.
#[must_use]
pub fn came_back(host: &Arc<dyn Host>, db: &Db) -> Vec<String> {
    match db.setting(CAME_BACK).and_then(|v| serde_json::from_str::<Value>(&v).ok()) {
        // frozen by this way of judging
        Some(Value::Object(frozen)) => {
            return frozen["dirs"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|d| d.as_str().map(str::to_string))
                .collect();
        }
        // a bare list is an older release's, which judged otherwise: looked at again with today's way,
        // once (6B of QA pass 6: such a list named a stack the owner had started by hand, for days).
        // What no longer runs from its start with the boot is dropped
        Some(Value::Array(old)) => {
            let again: Vec<String> = old
                .iter()
                .filter_map(Value::as_str)
                .filter(|dir| started_with_boot(host, dir))
                .map(str::to_string)
                .collect();
            freeze(db, &again);
            return again;
        }
        _ => {}
    }
    came_back_now(host, db)
}

/// When the machine booted, from its uptime; `None` when it cannot be read.
fn booted(host: &dyn Host) -> Option<i64> {
    Some(crate::host::unix_seconds(host.now()) - crate::clean::files::uptime(host)?)
}

/// Whether a container of the stack in `dir` started with the boot: between the boot and the end of
/// its settling. `false` when no start time or boot time can be read: no record is no verdict.
fn started_with_boot(host: &Arc<dyn Host>, dir: &str) -> bool {
    let Some(booted) = booted(host.as_ref()) else { return false };
    let settled = booted + crate::restore::verify::SETTLE;
    let docker = crate::docker::Docker::new(Arc::clone(host));
    docker.containers_inspect().unwrap_or_default().iter().any(|c| {
        c["Config"]["Labels"]["com.docker.compose.project.working_dir"].as_str() == Some(dir)
            && c["State"]["Running"] == true
            && c["State"]["StartedAt"]
                .as_str()
                .and_then(crate::host::parse_rfc3339)
                .map(crate::host::unix_seconds)
                .is_some_and(|started| (booted..=settled).contains(&started))
    })
}

/// Keep the answer, with the way it was judged by: each container's own start time.
fn freeze(db: &Db, dirs: &[String]) {
    db.set_setting(CAME_BACK, &json!({ "by": "StartedAt", "dirs": dirs }).to_string());
}

/// The boot job is done: what came back with the boot is what runs now, and stays so.
pub fn boot_done(host: &Arc<dyn Host>, db: &Db) {
    freeze(db, &came_back_now(host, db));
}

/// A stack of the list that was stopped at the daemon's last look and runs now, after the boot was
/// done: started outside moi, which is said as a change (4AM). Called before the record is renewed.
pub fn started_outside(host: &Arc<dyn Host>, config: &Config, db: &Db) {
    let Some((stopped, _)) = stopped_before(db) else { return };
    let Some(up) = running(host) else { return };
    let back = came_back(host, db);
    for dir in stacks(host.as_ref(), config).iter().filter(|dir| stopped.contains(dir) && up.contains(*dir)) {
        if back.contains(dir) {
            continue;
        }
        crate::talk::changed(
            host.as_ref(),
            crate::talk::Change::new(
                crate::talk::Place::Server,
                format!("the stack {dir}"),
                "started outside moi: by you, or by a program of yours",
            )
            .before("stopped")
            .after("running; it is brought up after a boot again")
            .undo(format!("`moi boot remove {dir}` keeps it stopped after a boot, and asks whether to stop it now")),
        );
    }
}

fn came_back_now(host: &Arc<dyn Host>, db: &Db) -> Vec<String> {
    let Some(value) = db.setting(BEFORE).and_then(|v| serde_json::from_str::<Value>(&v).ok()) else {
        return Vec::new();
    };
    let Some(up) = running(host) else { return Vec::new() };
    value["stopped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|dir| up.contains(*dir) && started_with_boot(host, dir))
        .map(str::to_string)
        .collect()
}

/// The stacks of the list that are stopped now and were when the daemon last looked: stopped by the
/// owner, and still brought up at boot unless taken off the list.
#[must_use]
pub fn stopped_by_owner(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Vec<String> {
    let Some((stopped, _)) = stopped_before(db) else { return Vec::new() };
    let Some(up) = running(host) else { return Vec::new() };
    stacks(host.as_ref(), config).into_iter().filter(|dir| stopped.contains(dir) && !up.contains(dir)).collect()
}

/// Whether the owner said no to taking `dir` off the list (asked once).
#[must_use]
pub fn kept_on_list(db: &Db, dir: &str) -> bool {
    db.setting(KEPT)
        .and_then(|v| serde_json::from_str::<Vec<String>>(&v).ok())
        .is_some_and(|kept| kept.iter().any(|k| k == dir))
}

/// Remember the owner's no to taking `dir` off the list.
pub fn keep_on_list(db: &Db, dir: &str) {
    let mut kept: Vec<String> = db.setting(KEPT).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default();
    if !kept.iter().any(|k| k == dir) {
        kept.push(dir.to_string());
    }
    db.set_setting(KEPT, &json!(kept).to_string());
}

/// The containers of the Compose project in `dir`, with their restart policy, whether they run or not.
fn containers_of(host: &Arc<dyn Host>, dir: &str) -> Vec<(String, String, bool)> {
    let docker = crate::docker::Docker::new(Arc::clone(host));
    docker
        .containers_inspect()
        .unwrap_or_default()
        .iter()
        .filter(|c| c["Config"]["Labels"]["com.docker.compose.project.working_dir"].as_str() == Some(dir))
        .map(|c| {
            (
                c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string(),
                c["HostConfig"]["RestartPolicy"]["Name"].as_str().unwrap_or_default().to_string(),
                c["State"]["Running"] == true,
            )
        })
        .collect()
}

fn policies(db: &Db) -> std::collections::BTreeMap<String, String> {
    db.setting(POLICIES).and_then(|v| serde_json::from_str(&v).ok()).unwrap_or_default()
}

/// Set each container's restart policy in `dir` to `no` (Docker starts a container whose policy is
/// `always` again when it starts, stopped or not), keeping the policy it had for [`start`]. What was
/// done, in words.
fn policies_off(host: &Arc<dyn Host>, db: Option<&Db>, dir: &str) -> Result<Vec<String>, String> {
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let mut kept = db.map(policies).unwrap_or_default();
    let mut done = Vec::new();
    for (name, policy, _) in containers_of(host, dir) {
        if !policy.is_empty() && policy != "no" {
            docker
                .set_restart_policy(&name, "no")
                .map_err(|e| format!("{name}'s restart policy could not be changed: {e}"))?;
            kept.insert(name.clone(), policy.clone());
            done.push(format!("{name}: restart policy {policy} → no"));
        }
    }
    if let Some(db) = db {
        db.set_setting(POLICIES, &json!(kept).to_string());
    }
    Ok(done)
}

/// Stop what runs of the stack in `dir`. What was done, in words.
fn stop_running(host: &Arc<dyn Host>, dir: &str) -> Result<Vec<String>, String> {
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let mut done = Vec::new();
    for (name, _, running) in containers_of(host, dir) {
        if running {
            docker.stop(&name).map_err(|e| format!("{name} could not be stopped: {e}"))?;
            done.push(format!("{name}: stopped"));
        }
    }
    Ok(done)
}

/// What else happens to a stack taken off the boot list: `Some` when the caller decided it, `None` to
/// ask at a terminal (no terminal: nothing more). 4O of QA pass 4: `moi boot remove` also stopped the
/// stack and changed its restart policy, without saying it would.
#[derive(Debug, Clone, Copy, Default)]
pub struct Also {
    /// Set its containers' restart policy to `no`, so that Docker does not start them at boot either.
    pub policy: Option<bool>,
    /// Stop what of it runs now.
    pub stop: Option<bool>,
}

fn policy_question(dir: &str, set: &[(String, String, bool)]) -> crate::talk::Question {
    let names: Vec<String> = set.iter().map(|(name, policy, _)| format!("{name} ({policy})")).collect();
    crate::talk::Question::yes_no(
        format!("The stack in {dir}"),
        "Set its restart policy to no, so that Docker does not start it at boot either?",
        "Docker still starts it when it starts, at every boot, whatever moi's list says; `moi boot remove` asks again.",
    )
    .now(format!("{}: Docker starts these when it starts.", names.join(", ")))
    .yes("their restart policy becomes no; moi keeps the one each had.")
    .undo(format!("`moi boot add {dir}` puts their policies back"))
}

fn stop_question(dir: &str, running: &[String]) -> crate::talk::Question {
    crate::talk::Question::yes_no(
        format!("The stack in {dir}"),
        "Stop it now too?",
        "it keeps running now; only the next boot is changed.",
    )
    .now(format!("{} run now.", running.join(", ")))
    .yes("moi stops them now.")
    .undo(format!("`moi boot add {dir}` brings it up again"))
}

/// Put back the restart policies [`policies_off`] changed, and bring the stack in `dir` up.
fn start(host: &Arc<dyn Host>, db: Option<&Db>, dir: &str) -> Result<Vec<String>, String> {
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let mut kept = db.map(policies).unwrap_or_default();
    let mut done = Vec::new();
    let containers = containers_of(host, dir);
    for (name, ..) in &containers {
        if let Some(policy) = kept.remove(name) {
            docker
                .set_restart_policy(name, &policy)
                .map_err(|e| format!("{name}'s restart policy could not be changed: {e}"))?;
            done.push(format!("{name}: restart policy no → {policy}"));
        }
    }
    if let Some(db) = db {
        db.set_setting(POLICIES, &json!(kept).to_string());
    }
    if containers.is_empty() || containers.iter().any(|(_, _, running)| !running) {
        let cmd = crate::host::Cmd::new("docker")
            .args(["compose", "--project-directory", dir, "up", "-d"])
            .timeout(std::time::Duration::from_secs(120));
        let out = host.run(&cmd).map_err(|e| format!("cannot run docker compose: {e}"))?;
        if out.timed_out || out.status != 0 {
            let said = out.stderr_str();
            return Err(format!(
                "docker compose up in {dir} failed: {}",
                said.lines().last().unwrap_or("no output").trim()
            ));
        }
        done.push("brought up (`docker compose up -d`)".to_string());
    }
    Ok(done)
}

/// Take `dir` off what moi brings up at boot, as a change: out of `boot.compose_up` where it is listed
/// itself, else into `boot.leave` (it is under a `/**` entry). Whether its containers' restart policies
/// are set to `no` (kept, so that `moi boot add` puts them back) and whether it is stopped now is
/// `also`'s: decided by the caller, or asked.
///
/// # Errors
///
/// When it is not among the stacks, or `moi.toml` cannot be written, or Docker refuses.
pub fn take_off(
    host: &Arc<dyn Host>,
    config: &Config,
    paths: &Paths,
    db: Option<&Db>,
    dir: &str,
    why: &str,
    also: Also,
) -> Result<(), String> {
    let dir = dir.trim_end_matches('/');
    let on_list = stacks(host.as_ref(), config).iter().any(|d| d == dir);
    // off the list already, but running (a restart policy brought it back): it is only stopped
    if !on_list && containers_of(host, dir).is_empty() {
        return Err(format!("{dir} is not among the stacks moi brings up at boot (`moi boot` lists them)"));
    }
    if on_list {
        let item = toml::Value::String(dir.to_string()).to_string();
        let listed = config.boot.compose_up.iter().any(|entry| entry == dir);
        crate::init::edit::apply(host.as_ref(), paths, |text| {
            if listed {
                crate::init::edit::remove(text, "boot", "compose_up", &item)
            } else {
                crate::init::edit::append(text, "boot", "leave", &item)
            }
        })
        .map_err(|e| e.to_string())?;
    }
    let containers = containers_of(host, dir);
    let set: Vec<(String, String, bool)> =
        containers.iter().filter(|(_, policy, _)| !policy.is_empty() && policy != "no").cloned().collect();
    let running: Vec<String> = containers.iter().filter(|(_, _, running)| *running).map(|(n, ..)| n.clone()).collect();
    let ask = |question: crate::talk::Question| crate::talk::ask_yes_no(host.as_ref(), &question, false) == Some(true);
    let policy = !set.is_empty() && also.policy.unwrap_or_else(|| ask(policy_question(dir, &set)));
    let stop = !running.is_empty() && also.stop.unwrap_or_else(|| ask(stop_question(dir, &running)));
    let mut stopped = if policy { policies_off(host, db, dir)? } else { Vec::new() };
    if stop {
        stopped.extend(stop_running(host, dir)?);
    }
    if !set.is_empty() && !policy {
        stopped.push(format!(
            "Docker still starts {} at boot (its restart policy)",
            set.iter().map(|(name, ..)| name.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !on_list && stopped.is_empty() {
        return Ok(());
    }
    let after = if stopped.is_empty() {
        "left as it is after a boot".to_string()
    } else {
        format!("left as it is after a boot; {}", stopped.join("; "))
    };
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(crate::talk::Place::Server, format!("what moi brings up at boot: {dir}"), why)
            .before(if on_list { "brought up after a boot" } else { "running, off the list" })
            .after(after)
            .undo(format!("`moi boot add {dir}`")),
    );
    Ok(())
}

/// Put `dir` back on what moi brings up at boot, put back the restart policies `moi boot remove` changed,
/// and bring it up, as a change: out of `boot.leave` where it is there, else into `boot.compose_up`.
/// Whether it was off the list.
///
/// # Errors
///
/// When it has no compose file, `moi.toml` cannot be written, or Compose fails.
pub fn put_on(
    host: &Arc<dyn Host>,
    config: &Config,
    paths: &Paths,
    db: Option<&Db>,
    dir: &str,
) -> Result<bool, String> {
    let dir = dir.trim_end_matches('/');
    if stacks(host.as_ref(), config).iter().any(|d| d == dir) {
        return Ok(false);
    }
    if crate::daemon::compose_dirs(host.as_ref(), dir).is_empty() {
        return Err(format!("{dir} has no compose file (compose.yaml, docker-compose.yml): nothing to bring up there"));
    }
    let item = toml::Value::String(dir.to_string()).to_string();
    let left = config.boot.leave.iter().any(|d| d == dir);
    crate::init::edit::apply(host.as_ref(), paths, |text| {
        if left {
            crate::init::edit::remove(text, "boot", "leave", &item)
        } else {
            crate::init::edit::append(text, "boot", "compose_up", &item)
        }
    })
    .map_err(|e| e.to_string())?;
    let started = start(host, db, dir)?;
    let after = if started.is_empty() {
        "brought up after a boot it ran before".to_string()
    } else {
        format!("brought up after a boot it ran before; {}", started.join("; "))
    };
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("what moi brings up at boot: {dir}"),
            "you asked for it with `moi boot add`",
        )
        .before("left as it is after a boot")
        .after(after)
        .undo(format!("`moi boot remove {dir}`")),
    );
    Ok(true)
}

/// The question about a stack of the list the owner stopped.
#[must_use]
pub fn question(dir: &str) -> crate::talk::Question {
    crate::talk::Question::yes_no(
        format!("The stack in {dir}"),
        "Take it out of what moi brings up at boot?",
        "it stays on the list: it stays stopped across a reboot while it is stopped when moi last looked, and is brought up when it ran before the boot.",
    )
    .now("it is stopped, and was when moi last looked: you stopped it. moi brings up the stacks of boot.compose_up after a boot, but only those that ran before it.")
    .yes("it is taken off the list in moi.toml: moi never brings it up, whatever ran before a boot.")
    .undo(format!("`moi boot add {dir}`"))
}

/// At a terminal (`moi doctor`): for each stack of the list the owner stopped and was not asked about,
/// whether to take it off the list. A no is kept: it is asked once.
pub fn ask_about_stopped(host: &Arc<dyn Host>, config: &Config, paths: &Paths, db: &Db, out: &mut dyn std::io::Write) {
    if !host.at_terminal() {
        return;
    }
    for dir in stopped_by_owner(host, config, db) {
        if kept_on_list(db, &dir) {
            continue;
        }
        match crate::talk::ask_yes_no(host.as_ref(), &question(&dir), false) {
            Some(true) => {
                if let Err(why) = take_off(
                    host,
                    config,
                    paths,
                    Some(db),
                    &dir,
                    "you stopped it, and said yes to taking it off the list in `moi doctor`",
                    Also { policy: None, stop: Some(false) },
                ) {
                    let _ = writeln!(out, "{why}");
                }
            }
            Some(false) => keep_on_list(db, &dir),
            None => {}
        }
    }
}

/// `moi status`'s line for each stack of the list that was stopped when the daemon last looked and the
/// owner was not asked about yet: it stays stopped after a boot, and `moi doctor` asks whether to take
/// it off the list.
#[must_use]
pub fn reminders(host: &dyn Host, config: &Config, db: &Db) -> Vec<String> {
    let Some((stopped, _)) = stopped_before(db) else { return Vec::new() };
    let listed = stacks(host, config);
    stopped
        .into_iter()
        .filter(|dir| listed.contains(dir) && !kept_on_list(db, dir))
        .map(|dir| {
            format!("boot: the stack in {dir} is stopped, so moi leaves it stopped after a boot; `moi doctor` asks whether to take it off what moi brings up")
        })
        .collect()
}

/// The images moi runs itself, as the configuration names them: `moi verify`'s probes of
/// `[[boot.reach]]`, which `docker run --rm` pulls again whenever they are gone. They are moi's, so
/// the cleanup never offers them (5AB of QA pass 5).
#[must_use]
pub fn own_images(config: &crate::config::Config) -> Vec<String> {
    let mut images: Vec<String> = config.boot.reach.iter().map(|r| r.image.clone()).collect();
    images.sort();
    images.dedup();
    images
}

/// Whether the image reference `have` (`busybox:latest`, `docker.io/library/busybox:1.36`) is the
/// one `want` names (`busybox`: its `latest` tag, from Docker Hub).
#[must_use]
pub fn same_image(have: &str, want: &str) -> bool {
    let full = |r: &str| {
        let r = r.split('@').next().unwrap_or(r);
        let last = r.rsplit('/').next().unwrap_or(r);
        let tagged = if last.contains(':') { r.to_string() } else { format!("{r}:latest") };
        let parts = tagged.split('/').count();
        match parts {
            1 => format!("docker.io/library/{tagged}"),
            2 if !tagged.split('/').next().is_some_and(|h| h.contains('.') || h.contains(':')) => {
                format!("docker.io/{tagged}")
            }
            _ => tagged,
        }
    };
    full(have) == full(want)
}
