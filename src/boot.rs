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

/// The stacks of the list that were stopped when the daemon last looked, and when it looked; `None`
/// when it never did (a server from before this record: then every stack of the list is brought up).
#[must_use]
pub fn stopped_before(db: &Db) -> Option<(Vec<String>, i64)> {
    let value: Value = serde_json::from_str(&db.setting(RECORD)?).ok()?;
    let stopped = value["stopped"].as_array()?.iter().filter_map(|d| d.as_str().map(str::to_string)).collect();
    Some((stopped, value["at"].as_i64().unwrap_or(0)))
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

/// Take `dir` off what moi brings up at boot, as a change: out of `boot.compose_up` where it is listed
/// itself, else into `boot.leave` (it is under a `/**` entry).
///
/// # Errors
///
/// When it is not among the stacks, or `moi.toml` cannot be written.
pub fn take_off(host: &dyn Host, config: &Config, paths: &Paths, dir: &str, why: &str) -> Result<(), String> {
    let dir = dir.trim_end_matches('/');
    if !stacks(host, config).iter().any(|d| d == dir) {
        return Err(format!("{dir} is not among the stacks moi brings up at boot (`moi boot` lists them)"));
    }
    let item = toml::Value::String(dir.to_string()).to_string();
    let listed = config.boot.compose_up.iter().any(|entry| entry == dir);
    crate::init::edit::apply(host, paths, |text| {
        if listed {
            crate::init::edit::remove(text, "boot", "compose_up", &item)
        } else {
            crate::init::edit::append(text, "boot", "leave", &item)
        }
    })
    .map_err(|e| e.to_string())?;
    crate::talk::changed(
        host,
        crate::talk::Change::new(crate::talk::Place::Server, format!("what moi brings up at boot: {dir}"), why)
            .before("brought up after a boot")
            .after("left as it is after a boot")
            .undo(format!("`moi boot add {dir}`")),
    );
    Ok(())
}

/// Put `dir` back on what moi brings up at boot, as a change: out of `boot.leave` where it is there,
/// else into `boot.compose_up`. Whether anything changed.
///
/// # Errors
///
/// When it has no compose file, or `moi.toml` cannot be written.
pub fn put_on(host: &dyn Host, config: &Config, paths: &Paths, dir: &str) -> Result<bool, String> {
    let dir = dir.trim_end_matches('/');
    if stacks(host, config).iter().any(|d| d == dir) {
        return Ok(false);
    }
    if crate::daemon::compose_dirs(host, dir).is_empty() {
        return Err(format!("{dir} has no compose file (compose.yaml, docker-compose.yml): nothing to bring up there"));
    }
    let item = toml::Value::String(dir.to_string()).to_string();
    let left = config.boot.leave.iter().any(|d| d == dir);
    crate::init::edit::apply(host, paths, |text| {
        if left {
            crate::init::edit::remove(text, "boot", "leave", &item)
        } else {
            crate::init::edit::append(text, "boot", "compose_up", &item)
        }
    })
    .map_err(|e| e.to_string())?;
    crate::talk::changed(
        host,
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("what moi brings up at boot: {dir}"),
            "you asked for it with `moi boot add`",
        )
        .before("left as it is after a boot")
        .after("brought up after a boot it ran before")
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
                    host.as_ref(),
                    config,
                    paths,
                    &dir,
                    "you stopped it, and said yes to taking it off the list in `moi doctor`",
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
