//! Removing what is not moi's, the system's or a workload's, with the owner's approval in the
//! terminal (ARCHITECTURE.md § Init, Removing). One group at a time, then one summary and one
//! last question; `--yes` approves nothing here, and without a terminal nothing is removed.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::inventory::{Foreign, Group, Removal};
use super::questions::Person;
use crate::config::{Config, Paths};
use crate::docker::Docker;
use crate::host::{self, Cmd, Host};
use crate::log::Logger;
use crate::state::StateDir;

/// What the owner decided.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Choice {
    pub remove: Vec<Foreign>,
    /// Looked at and not marked: kept, and written to `[server] keep`.
    pub keep: Vec<String>,
    /// Somebody answered: without a terminal nothing is decided.
    pub answered: bool,
}

/// One line for an item: its key, what starts it, its size, when it last ran, what goes with it.
fn line(item: &Foreign) -> String {
    let mut text = format!("{}   {}", item.key, item.starts);
    if item.size > 0 {
        let _ = write!(text, "   {}", crate::audit::human(item.size));
    }
    if let Some(last) = &item.last_run {
        let _ = write!(text, "   last run {last}");
    }
    let with: Vec<&str> = item.files().into_iter().filter(|file| *file != item.key).collect();
    if !with.is_empty() {
        let _ = write!(text, "\n         with {}", with.join(", "));
    }
    text
}

/// The whole list, as it is printed when nobody is there to answer and by `--dry-run`.
pub fn list(items: &[Foreign], data: bool) -> String {
    let mut out = String::new();
    for group in Group::ALL {
        let of: Vec<&Foreign> = items.iter().filter(|item| item.group == group).collect();
        if of.is_empty() {
            continue;
        }
        let how = match (group.data(), group.remove_by_default(), data) {
            (true, _, false) => "data: not offered while there is no backup",
            (true, _, true) => "data: kept unless its group's name is typed",
            (false, true, _) => "removed unless you say otherwise",
            (false, false, _) => "kept unless you say otherwise",
        };
        let _ = writeln!(out, "{} ({}): {how}", group.name(), of.len());
        for item in of {
            let _ = writeln!(out, "  {}", line(item));
        }
    }
    out
}

fn show(group: Group, of: &[&Foreign], marked: &BTreeSet<usize>) -> String {
    let mut text = format!("\n{} ({})\n  {}\n", group.name(), of.len(), group.about());
    for (index, item) in of.iter().enumerate() {
        let mark = if marked.contains(&index) { "x" } else { " " };
        let _ = writeln!(text, "  {:>2}. [{mark}] {}", index + 1, line(item));
    }
    let _ = write!(
        text,
        "  [x] is removed, [ ] is kept and not asked about again.\n  Enter accepts this. A number changes one. \"v 2\" shows what item 2 holds. \"all\" or \"none\" marks them so.\n  > "
    );
    text
}

/// Go through the groups with the owner. `data`: a backup exists, so the data groups are offered.
pub fn choose(person: &Person<'_>, items: &[Foreign], data: bool, out: &mut dyn Write) -> Choice {
    let ask = person.approval();
    let mut choice = Choice::default();
    for group in Group::ALL {
        let of: Vec<&Foreign> = items.iter().filter(|item| item.group == group).collect();
        if of.is_empty() {
            continue;
        }
        if group.data() && !data {
            let _ = writeln!(
                out,
                "{} ({}): not offered. There is no backup, so there would be no copy of what they hold.",
                group.name(),
                of.len()
            );
            continue;
        }
        let mut marked: BTreeSet<usize> =
            if group.remove_by_default() { (0..of.len()).collect() } else { BTreeSet::new() };
        let mut tries = 0;
        let decided = loop {
            tries += 1;
            let Some(answer) = ask(&show(group, &of, &marked), false).filter(|_| tries <= 50) else { break false };
            let answer = answer.trim();
            if answer.is_empty() {
                break true;
            } else if answer == "all" {
                marked = (0..of.len()).collect();
            } else if answer == "none" {
                marked.clear();
            } else if let Some(number) = answer.strip_prefix('v').map(str::trim).and_then(|n| n.parse::<usize>().ok()) {
                if let Some(item) = number.checked_sub(1).and_then(|i| of.get(i)) {
                    let _ = write!(out, "{}", contents(person.host, item));
                }
            } else if let Some(index) =
                answer.parse::<usize>().ok().and_then(|n| n.checked_sub(1)).filter(|i| *i < of.len())
            {
                if !marked.remove(&index) {
                    marked.insert(index);
                }
            } else {
                let _ = writeln!(
                    out,
                    "  \"{answer}\" is not Enter, a number from 1 to {}, \"v <number>\", \"all\" or \"none\".",
                    of.len()
                );
            }
        };
        if !decided {
            // nobody there: nothing of this group or the ones after it is decided
            return choice;
        }
        choice.answered = true;
        // data goes only for someone who types what they are deleting
        if group.data() && !marked.is_empty() {
            let question = format!(
                "  Nothing is kept of these {}: no copy goes to the archive.\n  Type the group's name ({}) to remove them; anything else keeps them for now.\n  > ",
                marked.len(),
                group.name()
            );
            if ask(&question, false).as_deref().map(str::trim) != Some(group.name()) {
                let _ = writeln!(out, "  kept for now: {} is asked about again next time", group.name());
                marked.clear();
                continue;
            }
        }
        for (index, item) in of.iter().enumerate() {
            if marked.contains(&index) {
                choice.remove.push((*item).clone());
            } else {
                choice.keep.push(item.key.clone());
            }
        }
    }
    if choice.remove.is_empty() {
        return choice;
    }
    let mut summary = String::from("\nmoi will now remove:\n");
    for item in &choice.remove {
        let _ = writeln!(summary, "  {} ({})", item.key, item.group.name());
    }
    let size: u64 = choice.remove.iter().map(|item| item.size).sum();
    let _ = write!(
        summary,
        "{} in all. Files go into one archive first, except data. There is no undo command.\nRemove them? Type yes: ",
        crate::audit::human(size)
    );
    if ask(&summary, false).as_deref().map(str::trim) != Some("yes") {
        let _ = writeln!(out, "nothing was removed");
        choice.remove.clear();
    }
    choice
}

/// What an item holds: its files' text, up to a screen each.
fn contents(host: &dyn Host, item: &Foreign) -> String {
    let mut text = String::new();
    for file in item.files() {
        let _ = writeln!(text, "  ---- {file}");
        match host.read(Path::new(file)) {
            Ok(bytes) if bytes.contains(&0) => {
                let _ = writeln!(text, "  (not text, {})", crate::audit::human(bytes.len() as u64));
            }
            Ok(bytes) => {
                let all = String::from_utf8_lossy(&bytes);
                for line in all.lines().take(40) {
                    let _ = writeln!(text, "  {line}");
                }
                if all.lines().count() > 40 {
                    let _ = writeln!(text, "  … {} more lines", all.lines().count() - 40);
                }
            }
            Err(e) => {
                let _ = writeln!(text, "  (cannot read: {e})");
            }
        }
    }
    if text.is_empty() {
        let _ = writeln!(text, "  {}: {} (nothing to show)", item.key, item.starts);
    }
    text
}

/// What removing did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Outcome {
    pub removed: Vec<String>,
    pub failed: Vec<(String, String)>,
    pub archive: Option<PathBuf>,
    pub freed: u64,
}

/// Where everything that is deleted (except data) is kept, and what it holds.
fn archive(host: &dyn Host, state: &StateDir, items: &[Foreign]) -> Result<Option<PathBuf>, String> {
    let mut files: Vec<&str> = items.iter().filter(|item| !item.group.data()).flat_map(Foreign::files).collect();
    files.sort_unstable();
    files.dedup();
    let others: Vec<String> = items
        .iter()
        .filter(|item| item.files().is_empty())
        .map(|item| format!("{} ({})\n", item.key, item.starts))
        .collect();
    if files.is_empty() && others.is_empty() {
        return Ok(None);
    }
    let path = state.archive().join(format!("removed-{}.tar.gz", host::unix_seconds(host.now())));
    let io = |what: &str, e: std::io::Error| format!("{what} {}: {e}", path.display());
    host.create_dir_all(&state.archive(), 0o700).map_err(|e| io("cannot create the directory of", e))?;
    let file = host.create(&path, 0o600).map_err(|e| io("cannot create", e))?;
    let mut tar = tar::Builder::new(flate2::write::GzEncoder::new(file, flate2::Compression::default()));
    let mut add = |name: &str, data: &[u8], mode: u32, mtime: u64| -> std::io::Result<()> {
        let mut header = tar::Header::new_gnu();
        header.set_size(data.len() as u64);
        header.set_mode(mode);
        header.set_mtime(mtime);
        header.set_cksum();
        tar.append_data(&mut header, name.trim_start_matches('/'), data)
    };
    for name in files {
        let data = host.read(Path::new(name)).map_err(|e| format!("cannot read {name}: {e}"))?;
        let meta = host.metadata(Path::new(name)).map_err(|e| format!("cannot read {name}: {e}"))?;
        add(name, &data, meta.mode & 0o7777, host::unix_seconds(host.now()).unsigned_abs())
            .map_err(|e| io("cannot write", e))?;
    }
    if !others.is_empty() {
        add("removed.txt", others.concat().as_bytes(), 0o600, host::unix_seconds(host.now()).unsigned_abs())
            .map_err(|e| io("cannot write", e))?;
    }
    let done = tar.into_inner().and_then(flate2::write::GzEncoder::finish).and_then(|mut file| file.flush());
    done.map_err(|e| io("cannot write", e))?;
    Ok(Some(path))
}

fn systemctl(host: &dyn Host, args: &[&str]) -> Result<(), String> {
    match host.run(&Cmd::new("systemctl").args(args.iter().copied())) {
        Ok(out) if out.status == 0 => Ok(()),
        Ok(out) => Err(format!("systemctl {}: {}", args.join(" "), out.stderr_str().trim())),
        Err(e) => Err(format!("cannot run systemctl: {e}")),
    }
}

/// Take the approved items away: triggers stopped and disabled first, then the files, then one
/// `daemon-reload`. The archive is written before anything is deleted, and if it cannot be, nothing
/// is. One item that fails does not stop the rest.
pub fn execute(
    host: &Arc<dyn Host>,
    config: &Config,
    paths: &Paths,
    state: &StateDir,
    items: &[Foreign],
    log: &Logger,
) -> Result<Outcome, String> {
    let h = host.as_ref();
    let mut outcome = Outcome { archive: archive(h, state, items)?, ..Outcome::default() };
    let docker = Docker::new(Arc::clone(host));
    let mut reload = false;
    let mut monitors: Vec<&str> = Vec::new();
    let io = |e: std::io::Error| e.to_string();
    for item in items {
        let task = crate::ui::current().task(&format!("Removing {}", item.key));
        let done: Result<(), String> = match &item.removal {
            Removal::Files { units, paths } | Removal::Disable { units, paths } => {
                reload |= !units.is_empty();
                units
                    .iter()
                    // a unit that is not loaded or not enabled is as stopped as it gets
                    .for_each(|unit| drop(systemctl(h, &["disable", "--now", unit])));
                paths.iter().try_for_each(|path| match h.remove_file(Path::new(path)) {
                    Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot delete {path}: {e}")),
                    _ => Ok(()),
                })
            }
            Removal::CronLine { file, line } => h.read_to_string(Path::new(file)).map_err(io).and_then(|text| {
                let rest: String = text.lines().filter(|l| l != line).map(|l| format!("{l}\n")).collect();
                let mode = h.metadata(Path::new(file)).map_or(0o600, |m| m.mode & 0o7777);
                h.write(Path::new(file), rest.as_bytes(), mode).map_err(io)
            }),
            Removal::Monitor { name } => {
                monitors.push(name);
                Ok(())
            }
            Removal::Image { id } => docker.remove_image(id).map_err(|e| e.to_string()),
            Removal::Network { id } => docker.remove_network(id).map_err(|e| e.to_string()),
            Removal::BuildCache => docker.prune_build_cache().map_err(|e| e.to_string()),
            Removal::Container { id } => docker.remove_container(id).map_err(|e| e.to_string()),
            Removal::Volume { name } => docker.remove_volume(name).map_err(|e| e.to_string()),
            Removal::Instance { name } => match h.run(&Cmd::new("incus").args(["delete", name, "--force"])) {
                Ok(out) if out.status == 0 => Ok(()),
                Ok(out) => Err(out.stderr_str().trim().to_string()),
                Err(e) => Err(format!("cannot run incus: {e}")),
            },
            Removal::Tree { path } => super::remove_tree(h, Path::new(path)).map_err(io),
        };
        if matches!(item.removal, Removal::Monitor { .. }) {
            task.skip(Some("with the other monitors, below"));
            continue;
        }
        let result = done.as_ref().map_or_else(|why| format!("failed: {why}"), |()| "removed".to_string());
        log.info(
            &format!("init: {} {result}", item.key),
            &[("job", "init"), ("item", &item.key), ("result", if done.is_ok() { "removed" } else { "failed" })],
        );
        match done {
            Ok(()) => {
                task.done(None);
                outcome.freed += item.size;
                outcome.removed.push(item.key.clone());
            }
            Err(why) => {
                task.fail(&why);
                outcome.failed.push((item.key.clone(), why));
            }
        }
    }
    if reload {
        let _ = systemctl(h, &["daemon-reload"]);
    }
    // a script directory that is empty now was only ever theirs
    if h.read_dir(Path::new("/opt/scripts")).is_ok_and(|left| left.is_empty()) {
        let _ = h.remove_dir(Path::new("/opt/scripts"));
    }
    if !monitors.is_empty() {
        let done = prune_monitors(host, config, paths, state, &monitors);
        for name in &monitors {
            let key = format!("monitor:{name}");
            let result = if done.is_ok() { "removed" } else { "failed" };
            log.info(&format!("init: {key} {result}"), &[("job", "init"), ("item", &key), ("result", result)]);
            match &done {
                Ok(()) => outcome.removed.push(key),
                Err(why) => outcome.failed.push((key, why.clone())),
            }
        }
    }
    Ok(outcome)
}

/// Delete the named orphans from Uptime Kuma, each copied to the archive first, as
/// `moi monitors sync --prune-orphans` does.
fn prune_monitors(
    host: &Arc<dyn Host>,
    config: &Config,
    paths: &Paths,
    state: &StateDir,
    names: &[&str],
) -> Result<(), String> {
    use crate::monitors::{self, Action, Options, Orphans};
    let h = host.as_ref();
    let text = |e: crate::error::Error| e.to_string();
    let docker = Docker::new(Arc::clone(host));
    let db = state.open_db(h).map_err(text)?;
    let mut kuma = crate::secret::kuma_login(host, config, paths, true).map_err(text)?;
    let inventory = kuma.inventory()?;
    let options = Options { orphans: Orphans::Prune, ..Options::default() };
    let mut plan = monitors::plan_for(h, config, &docker, state, &db, &inventory, options).map_err(text)?;
    plan.steps.retain(|step| {
        !(step.owner.is_none() && step.action == Action::Delete) || names.contains(&step.monitor.as_str())
    });
    monitors::apply::export_once(h, state, &db, &mut kuma)?;
    let kuma_db = monitors::inventory::locate(h, &docker);
    let report = monitors::apply::prune_orphans(h, state, &mut kuma, &plan, kuma_db.as_deref());
    match report.failed.first() {
        None => Ok(()),
        Some(_) => Err(format!(
            "{} of {} monitors could not be deleted: {}",
            report.failed.len(),
            names.len(),
            report.summary()
        )),
    }
}
