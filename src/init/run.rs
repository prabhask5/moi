//! `moi init` from start to end (ARCHITECTURE.md § Init): look, ask, set up moi's tools, prove
//! them, remove what is not moi's with the owner's approval, verify and report. Run again, it is
//! the same command: it shows how each section stands, changes what is picked, and goes on from
//! wherever the run before it stopped. There is no progress file: what is on the machine is the
//! progress.

use std::fmt::Write as _;
use std::io::Write;
use std::sync::Arc;

use serde_json::json;

use super::draft::{Draft, strings};
use super::inventory::{self, Foreign, Group, Removal};
use super::questions::{Answer, Person, Question};
use super::sections::{self, Cx, Flow, SECTIONS};
use super::{prove, remove, repair};
use crate::config::Paths;
use crate::error::Error;
use crate::host::Host;
use crate::log::{Logger, Target};
use crate::restore::verify::Expect;
use crate::state::StateDir;

/// The flags of `moi init`.
#[derive(Debug, Clone, Copy, Default)]
pub struct Options {
    pub dry_run: bool,
    /// Every setup question takes what moi proposes. Never approves a removal.
    pub yes: bool,
    pub json: bool,
}

/// Run a command of moi's as a step of this one.
fn step(host: &Arc<dyn Host>, paths: &Paths, title: &str, args: &[&str], out: &mut dyn Write) -> Result<(), String> {
    let task = crate::ui::current().task(title);
    let mut said = Vec::new();
    match crate::cli::sub(host, paths, args, &mut said) {
        Ok(()) => {
            task.done(None);
            Ok(())
        }
        Err(e) => {
            task.fail(&e.to_string());
            let _ = out.write_all(&said);
            Err(format!("{title}: {e}"))
        }
    }
}

/// The lines of all sections, numbered.
fn summary(cx: &Cx<'_>) -> String {
    let mut text = String::new();
    for (index, section) in SECTIONS.iter().enumerate() {
        let _ = writeln!(text, "  {}. {:<14} {}", index + 1, section.title, (section.line)(cx));
    }
    text
}

/// A first run: every section in order.
fn walkthrough(cx: &mut Cx<'_>) {
    let total = SECTIONS.len();
    let mut at = 0;
    let mut back = false;
    while at < total {
        cx.step = Some((at + 1, total));
        cx.back = at > 0;
        match (SECTIONS[at].walk)(cx) {
            Flow::Back if at > 0 => {
                back = true;
                at -= 1;
            }
            // on the way back, a section that only says something is passed over
            Flow::Said if back && at > 0 => at -= 1,
            _ => {
                back = false;
                at += 1;
            }
        }
    }
    cx.step = None;
}

/// A later run: how each section stands, and the one to change.
fn revisit(cx: &mut Cx<'_>) {
    loop {
        let about = format!("This is how moi runs this server:\n{}Type a section's number to change it.", summary(cx));
        let total = SECTIONS.len();
        let answer = cx.person.ask(
            &Question {
                title: "moi on this server",
                about: &about,
                skipped: Some("nothing changes, and moi goes on to check that all of it works"),
                ..Question::default()
            },
            &mut |value| match value.parse::<usize>() {
                Ok(n) if n >= 1 && n <= total => Ok(value.to_string()),
                _ => Err(format!("\"{value}\" is not a number from 1 to {total}")),
            },
        );
        let Answer::Given(number) = answer else { return };
        let section = SECTIONS[number.parse::<usize>().unwrap_or(1) - 1];
        cx.step = None;
        cx.back = false;
        (section.walk)(cx);
        if !section.tables.is_empty()
            && cx.person.yes_to("Change one of this section's less common settings? [y/N] ", false)
        {
            sections::advanced(cx, &section);
        }
    }
}

/// Write the configuration and the files that go with it. The file as it was is kept in the archive.
fn write(
    host: &dyn Host,
    paths: &Paths,
    draft: &Draft,
    files: &[(std::path::PathBuf, Vec<u8>, u32)],
) -> Result<bool, Error> {
    for (path, content, mode) in files {
        if host.read(path).ok().as_deref() == Some(content.as_slice()) {
            continue;
        }
        if let Some(dir) = path.parent() {
            host.create_dir_all(dir, 0o755).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
        }
        host.write(path, content, *mode).map_err(|e| Error::host(format!("cannot write {}", path.display()), e))?;
    }
    let text = draft.text();
    if host.read_to_string(&paths.config).ok().as_deref() == Some(text.as_str()) {
        return Ok(false);
    }
    repair::keep_old(host, paths, draft.str("state.dir").unwrap_or("/var/lib/moi"))?;
    if let Some(dir) = paths.config.parent() {
        host.create_dir_all(dir, 0o755).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
    }
    host.write(&paths.config, text.as_bytes(), 0o644)
        .map_err(|e| Error::host(format!("cannot write {}", paths.config.display()), e))?;
    Ok(true)
}

/// What was expected before, without what was removed on purpose.
fn without_removed(mut frozen: Expect, now: &Expect, removed: &[&Foreign]) -> Expect {
    let mut names: Vec<String> = Vec::new();
    let mut crontabs: Vec<String> = Vec::new();
    for item in removed {
        names.extend(item.files().iter().map(|file| (*file).to_string()));
        names.extend(item.files().iter().filter_map(|file| file.rsplit('/').next().map(str::to_string)));
        if let Removal::CronLine { file, .. } = &item.removal {
            crontabs.extend(file.rsplit('/').next().map(|user| format!("crontab of {user}")));
        }
    }
    frozen.units.retain(|unit| !names.contains(unit));
    frozen.timers.retain(|timer| !names.contains(timer));
    frozen.cron.retain(|entry| !names.contains(entry) && (!crontabs.contains(entry) || now.cron.contains(entry)));
    if removed.iter().any(|item| item.group == Group::Services) {
        frozen.ports.retain(|port| now.ports.contains(port));
    }
    frozen
}

/// `moi init`.
#[allow(clippy::too_many_lines)]
pub fn run(host: &Arc<dyn Host>, paths: &Paths, options: &Options, out: &mut dyn Write) -> Result<(), Error> {
    let h = host.as_ref();
    let person = Person { host: h, yes: options.yes };
    let log = Logger::new(Arc::clone(host), "moi").with_target(Target::Journal);
    let journal = |item: &str, result: &str| {
        if !options.dry_run {
            log.info(&format!("init: {item}: {result}"), &[("job", "init"), ("item", item), ("result", result)]);
        }
    };
    if !options.dry_run {
        super::binary(h)?;
    }

    // ---- a configuration that does not load is put right first
    let first = !h.exists(&paths.config);
    if !first && crate::config::load(h, paths).is_err() {
        if options.dry_run {
            let mut draft = Draft::read(h, &paths.config).unwrap_or_default();
            let (changes, left) = repair::mend(&Person { host: h, yes: true }, h, paths, &mut draft);
            let _ = writeln!(out, "{} does not load as it is. `moi init` would put it right:", paths.config.display());
            for change in changes {
                let _ = writeln!(out, "  {change}");
            }
            for problem in left {
                let _ = writeln!(out, "  {}: {} (asked for)", problem.key, problem.message);
            }
            return Ok(());
        }
        if !repair::repair(&person, h, paths, out)? {
            return Err(Error::Usage(format!(
                "{} still does not load: run `moi init` again to go through it",
                paths.config.display()
            )));
        }
        journal("moi.toml", "repaired");
    }

    // ---- look: nothing is changed
    let task = crate::ui::current()
        .task("Looking at this server")
        .explain("Reading Docker, the disks, the firewall and systemd");
    let found = super::discover(host);
    let seen = super::firewall::look(h);
    task.done(None);
    let draft = if first { Draft::default() } else { Draft::read(h, &paths.config).map_err(Error::Usage)? };
    let before = draft.clone();
    let mut cx = Cx {
        host,
        paths,
        person,
        found: &found,
        seen: &seen,
        draft,
        files: Vec::new(),
        off: Vec::new(),
        ssh: false,
        devbox: false,
        share: false,
        dry: options.dry_run,
        step: None,
        back: false,
        out,
    };
    for section in &SECTIONS {
        (section.propose)(&mut cx);
    }

    // ---- ask
    if first {
        let _ = writeln!(
            cx.out,
            "moi runs this server's checks, monitors, backups, firewall and boot. It looked at what runs here and\nproposes a setup in {} steps. Enter takes what is proposed; nothing changes until you have seen all of it.",
            SECTIONS.len()
        );
        walkthrough(&mut cx);
        let _ = writeln!(cx.out, "\nThis is what moi will set up:\n{}", summary(&cx));
    } else {
        revisit(&mut cx);
    }
    if options.dry_run {
        return dry_run(&mut cx, options.json);
    }
    if (first || cx.draft != before) && !cx.person.yes_to("Set this up now? [Y/n] ", true) {
        let _ = writeln!(cx.out, "Nothing was changed. `moi init` starts again from here.");
        return Ok(());
    }
    let Cx { draft, files, mut off, ssh, devbox, share, out, .. } = cx;
    let mut failed: Vec<String> = Vec::new();

    // ---- set up moi's tools
    if let Err(problems) = draft.check(h, paths) {
        let all: Vec<String> = problems.iter().map(|p| format!("{}: {}", p.key, p.message)).collect();
        return Err(Error::Usage(format!(
            "the configuration would not load ({}): nothing was written",
            all.join("; ")
        )));
    }
    if write(h, paths, &draft, &files)? {
        journal("moi.toml", "written");
        let _ = writeln!(out, "wrote {}", paths.config.display());
    }
    let loaded = crate::config::load(h, paths)?;
    let state = StateDir::new(loaded.config.state.dir.clone());
    state.ensure(h)?;
    // what runs now is what must still run at the end
    let frozen = match step(host, paths, "Recording the server as it is", &["snapshot"], out) {
        Ok(()) => Expect::load(h, &state),
        Err(why) => {
            failed.push(why);
            None
        }
    };
    // this boot goes on record first: the daemon's first start is not a boot, so it neither loads
    // the firewall (that is the guarded apply below) nor starts the compose projects
    if let Err(e) = state.open_db(h).and_then(|db| crate::daemon::record_boot(h, &db)) {
        failed.push(format!("moi.db: {e}"));
    }
    let task = crate::ui::current().task("Starting moi's service");
    match super::install_service(h).and_then(|binary| {
        // a daemon that was running reads the configuration it was started with
        h.run(&crate::host::Cmd::new("systemctl").args(["restart", "moi.service"]))
            .map(|_| binary)
            .map_err(|e| Error::host("cannot restart moi.service", e))
    }) {
        Ok(_) => {
            task.done(None);
            journal("moi.service", "started");
        }
        Err(e) => {
            task.fail(&e.to_string());
            failed.push(format!("moi.service: {e}"));
        }
    }
    if loaded.config.firewall.manage {
        let in_force = state.open_db(h).is_ok_and(|db| {
            crate::firewall::Family::ALL.into_iter().all(|family| {
                matches!(
                    crate::firewall::state(h, &loaded.config, &db, family),
                    Ok(crate::firewall::State::InSync | crate::firewall::State::Unavailable)
                )
            })
        });
        if !in_force {
            // the guarded apply: it asks whether the server is still reachable and takes the rules back if not
            let mut said = Vec::new();
            match crate::cli::sub(host, paths, &["firewall", "apply"], &mut said) {
                Ok(()) => journal("firewall", "applied"),
                Err(e) => failed.push(format!("firewall: {e}")),
            }
            let _ = out.write_all(&said);
        }
    }
    if loaded.config.monitors.kuma.enabled && loaded.config.monitors.kuma.username.is_some() {
        match step(host, paths, "Making the monitors in Uptime Kuma", &["monitors", "sync"], out) {
            Ok(()) => journal("monitors", "in sync"),
            Err(why) => failed.push(why),
        }
    }
    for (wanted, name, args) in [
        (ssh, "SSH from anywhere", &["ssh", "up"][..]),
        (devbox, "devbox", &["devbox", "up"][..]),
        (share, "the context share", &["context", "share"][..]),
    ] {
        if !wanted {
            continue;
        }
        let _ = writeln!(out, "\n{name}:");
        match crate::cli::sub(host, paths, args, out) {
            Ok(()) => journal(name, "set up"),
            Err(e) => {
                let _ = writeln!(out, "{name} is not set up: {e}\n`moi init` offers it again.");
                off.push(format!("{name} is not set up ({e})"));
            }
        }
    }

    // ---- what is here that is none of moi's, the system's or a workload's
    let loaded = crate::config::load(h, paths)?;
    let items = inventory::inventory(host, &loaded.config, &state);

    // ---- prove moi's tools; the backup when something may be removed, or none has ever run
    let backup = !items.is_empty() || first;
    let proof = prove::prove(host, paths, &loaded.config, backup, out);
    for line in &proof.works {
        journal("proof", line);
    }
    for line in &proof.blocks {
        journal("proof", &format!("FAILED: {line}"));
    }

    // ---- remove, with approval
    let mut outcome = remove::Outcome::default();
    let mut kept: Vec<String> = Vec::new();
    let mut removed: Vec<&Foreign> = Vec::new();
    if items.is_empty() {
        let _ = writeln!(out, "\nNothing on this server is left over from another way of running it.");
    } else if !proof.blocks.is_empty() || !failed.is_empty() {
        let _ = writeln!(
            out,
            "\nNothing is removed, because not all of moi works yet:\n{}Put that right and run `moi init` again. This is what it will offer to remove:\n{}",
            proof.blocks.iter().chain(&failed).map(|line| format!("  {line}\n")).collect::<String>(),
            remove::list(&items, proof.backup)
        );
    } else {
        if !proof.backup {
            let _ = writeln!(
                out,
                "\nThere is no backup, so there is no copy of anything on this server. moi offers only what holds no data."
            );
        }
        let _ = writeln!(
            out,
            "\nmoi found {} that nothing of moi's, the system's or a running app uses. Each group is shown with what moi\nwould do; nothing is removed before the last question.",
            if items.len() == 1 { "1 thing".to_string() } else { format!("{} things", items.len()) }
        );
        let choice = remove::choose(&person, &items, proof.backup, out);
        if choice.answered {
            kept = choice.keep.clone();
            if !kept.is_empty() {
                let mut draft = Draft::read(h, &paths.config).map_err(Error::Usage)?;
                let mut all = draft.list("server.keep");
                all.extend(kept.iter().cloned());
                all.sort();
                all.dedup();
                draft.set("server.keep", strings(&all));
                write(h, paths, &draft, &[])?;
                for key in &kept {
                    journal(key, "kept");
                }
            }
            if !choice.remove.is_empty() {
                // the record: `moi diff` between these two snapshots is exactly what was removed
                if let Err(why) = step(host, paths, "Recording the server before removing", &["snapshot"], out) {
                    failed.push(why);
                }
                match remove::execute(host, &loaded.config, paths, &state, &choice.remove, &log) {
                    Ok(done) => outcome = done,
                    Err(why) => {
                        let _ = writeln!(out, "Nothing was removed: {why}");
                        failed.push(format!("removing: {why}"));
                    }
                }
                if let Err(why) = step(host, paths, "Recording the server after removing", &["snapshot"], out) {
                    failed.push(why);
                }
                removed = items.iter().filter(|item| outcome.removed.contains(&item.key)).collect();
            }
        } else {
            let _ = writeln!(
                out,
                "Nobody is at a terminal to approve, so nothing is removed. This is what `moi init` offers:\n{}",
                remove::list(&items, proof.backup)
            );
        }
    }

    // ---- verify against what ran before, and report
    if let Some(frozen) = frozen {
        let now = Expect::from_state(h, &state);
        let _ = without_removed(frozen, &now, &removed).save(h, &state);
    }
    let mut verified = Vec::new();
    if let Err(e) = crate::cli::sub(host, paths, &["verify"], &mut verified)
        && !matches!(e, Error::ProblemsFound)
    {
        failed.push(format!("verify: {e}"));
    }
    // a check that fails is a problem the server has (the proof showed it); anything else that is
    // not back is this run's
    let verified = String::from_utf8_lossy(&verified).into_owned();
    let verify_ok = !verified.lines().any(|line| line.starts_with('✗') && !line.starts_with("✗ check "));
    let mut report = String::from("\nmoi init: report\n");
    let _ = writeln!(report, "moi now runs:");
    for line in &proof.works {
        let _ = writeln!(report, "  {line}");
    }
    if !outcome.removed.is_empty() {
        let _ = writeln!(report, "removed ({}, {} freed):", outcome.removed.len(), crate::audit::human(outcome.freed));
        for key in &outcome.removed {
            let _ = writeln!(report, "  {key}");
        }
        if let Some(archive) = &outcome.archive {
            let _ = writeln!(report, "  a copy of everything but data: {}", archive.display());
        }
    }
    if !kept.is_empty() {
        let _ = writeln!(report, "kept, and not asked about again:");
        for key in &kept {
            let _ = writeln!(report, "  {key}");
        }
    }
    if !off.is_empty() {
        let _ = writeln!(report, "off, because a question was skipped (`moi init` asks again):");
        for line in &off {
            let _ = writeln!(report, "  {line}");
        }
    }
    let failures: Vec<String> = outcome
        .failed
        .iter()
        .map(|(key, why)| format!("{key}: {why}"))
        .chain(failed.iter().cloned())
        .chain(proof.blocks.iter().cloned())
        .collect();
    if !failures.is_empty() {
        let _ = writeln!(report, "failed:");
        for line in &failures {
            let _ = writeln!(report, "  {line}");
        }
    }
    let _ = writeln!(
        report,
        "the server against what ran before{}:",
        if removed.is_empty() { "" } else { ", without what was removed" }
    );
    for line in verified.lines() {
        let _ = writeln!(report, "  {line}");
    }
    let _ = writeln!(
        report,
        "The proof that all of this survives a boot is a reboot: afterwards the daemon checks by itself that\neverything is back, and `moi verify` shows it."
    );
    let report = loaded.masker.mask(&report);
    let _ = write!(out, "{report}");
    let _ = h.write(&state.root().join("init-report.txt"), report.trim_start().as_bytes(), 0o600);
    journal("init", if failures.is_empty() && verify_ok { "done" } else { "done with problems" });
    if failures.is_empty() && verify_ok { Ok(()) } else { Err(Error::ProblemsFound) }
}

/// `--dry-run`: the configuration, the steps and the removal list. Nothing is written.
fn dry_run(cx: &mut Cx<'_>, json: bool) -> Result<(), Error> {
    let text = cx.draft.text();
    let items = match cx.draft.check(cx.host.as_ref(), cx.paths) {
        Ok(loaded) => {
            let state = StateDir::new(loaded.config.state.dir.clone());
            inventory::inventory(cx.host, &loaded.config, &state)
        }
        Err(_) => Vec::new(),
    };
    let steps = steps(&cx.draft, &cx.files, (cx.ssh, cx.devbox, cx.share));
    if json {
        let all = json!({ "ok": true, "config": text, "steps": steps, "remove": items });
        let _ = writeln!(cx.out, "{}", serde_json::to_string_pretty(&all).unwrap_or_default());
        return Ok(());
    }
    let _ = writeln!(cx.out, "# {} as `moi init` would write it\n{text}", cx.paths.config.display());
    for (path, content, _) in &cx.files {
        let _ = writeln!(cx.out, "# {}\n{}", path.display(), String::from_utf8_lossy(content));
    }
    let _ = writeln!(cx.out, "Then `moi init` would:");
    for (index, step) in steps.iter().enumerate() {
        let _ = writeln!(cx.out, "  {}. {step}", index + 1);
    }
    if items.is_empty() {
        let _ = writeln!(cx.out, "\nNothing on this server is left over from another way of running it.");
    } else {
        let _ = write!(cx.out, "\nIt would offer to remove:\n{}", remove::list(&items, true));
    }
    let _ = writeln!(cx.out, "\nNothing was written.");
    Ok(())
}

/// The dry run's steps, in the order `init` takes them.
pub fn steps(draft: &Draft, files: &[(std::path::PathBuf, Vec<u8>, u32)], wanted: (bool, bool, bool)) -> Vec<String> {
    let mut steps = vec!["write /etc/moi/moi.toml (the file as it was goes to the archive)".to_string()];
    steps.extend(files.iter().map(|(path, _, _)| format!("write {}", path.display())));
    steps.push("record the server as it is (`moi snapshot`): what runs now must still run at the end".to_string());
    steps.push("install and start moi.service".to_string());
    if draft.get("firewall.manage").and_then(toml::Value::as_bool) == Some(true) {
        steps.push("apply the firewall (`moi firewall apply`: taken back by itself unless you confirm you can still reach the server)".to_string());
    }
    if draft.has("monitors.kuma.username") {
        steps.push("make the monitors in Uptime Kuma (`moi monitors sync`)".to_string());
    }
    for (on, what) in [(wanted.0, "`moi ssh up`"), (wanted.1, "`moi devbox up`"), (wanted.2, "`moi context share`")] {
        if on {
            steps.push(format!("{what}, with its own questions"));
        }
    }
    steps.push("prove it: the daemon answers, every check runs, the monitors take a push, the firewall is in force, one full backup".to_string());
    steps.push(
        "offer to remove what is listed below, group by group; nothing without your approval at a terminal".to_string(),
    );
    steps.push("`moi verify` against what ran before, and the report".to_string());
    steps
}
