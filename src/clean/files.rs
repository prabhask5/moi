//! What is left over outside Docker: cron jobs, timers and units and the scripts only they start,
//! services somebody wrote, packages nothing needs, large logs, and directories nothing owns
//! (ARCHITECTURE.md § Cleanup (Whose it is)).

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use super::works::{Every, Job, Known, cron_every, paths_in, timer_every};
use super::{Action, Class, Item, Survey, Use};
use crate::backup::under;
use crate::config::Config;
use crate::host::{self, Cmd, FileKind, Host};
use crate::snapshot::run_tool;
use crate::state::StateDir;
use crate::state::db::Db;
use crate::system::packages::{Aliases, Owned, Read, nobodys};

/// A log from this size on is shown.
const LARGE_LOG: u64 = 100 << 20;
/// A journal without a limit is shown from this size on, and limited to [`JOURNAL_LIMIT`].
const LARGE_JOURNAL: u64 = 1 << 30;
const JOURNAL_LIMIT: u64 = 500 << 20;
const JOURNAL_DROP_IN: &str = "/etc/systemd/journald.conf.d/moi.conf";
/// A directory in `/var/lib` that changed within this time is somebody's who is still at work.
const QUIET: i64 = 90 * 86_400;
const UNITS: &str = "/etc/systemd/system";
/// How far below an entry of `/opt`, `/srv` or `/var/lib` the look for directories nothing owns goes.
const DEEPEST: usize = 4;
/// How many directories that look reads below those entries, on one server: a directory that would
/// take it past this counts as in use, as a whole.
const MOST: usize = 1000;

/// What a job does to the machine, as far as it decides whether it may ever be offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Role {
    Plain,
    /// Loads the firewall's rules.
    Firewall,
    /// Starts containers or virtual machines.
    Workloads,
    /// Sets up the network, a mount or swap: the system's.
    System,
}

/// Whose a starter is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Whose {
    Moi,
    System,
    Nobody,
}

/// Something that starts programs: a cron file, a crontab, a unit.
#[derive(Debug, Clone)]
struct Starter {
    path: String,
    text: String,
    whose: Whose,
}

fn read(host: &dyn Host, path: &str) -> Option<String> {
    let meta = host.metadata(Path::new(path)).ok()?;
    (meta.kind == FileKind::File && meta.size <= 1 << 20).then(|| host.read_to_string(Path::new(path)).ok())?
}

fn files_in(host: &dyn Host, dir: &str) -> Vec<String> {
    let mut names = host.read_dir(Path::new(dir)).unwrap_or_default();
    names.sort();
    names
        .into_iter()
        .map(|name| format!("{dir}/{name}"))
        .filter(|path| host.symlink_metadata(Path::new(path)).is_ok_and(|m| m.kind == FileKind::File))
        .collect()
}

fn role(text: &str) -> Role {
    let has = |words: &[&str]| words.iter().any(|w| text.contains(w));
    if crate::audit::loads_rules(text) || has(&["nft ", "ufw ", "firewall-cmd"]) {
        Role::Firewall
    } else if has(&[
        "mount ",
        "swapon",
        "sysctl",
        "ip link",
        "ip addr",
        "ip route",
        "ip rule",
        "ethtool",
        "modprobe",
        "nmcli",
        "netplan",
        "hdparm",
        "cryptsetup",
        "zpool",
        "mdadm",
        "wg-quick",
        "fstrim",
        "ifup",
        "dhclient",
    ]) {
        Role::System
    } else if has(&["docker ", "docker-compose", "podman ", "incus ", "virsh ", "lxc "]) {
        Role::Workloads
    } else {
        Role::Plain
    }
}

/// A unit file's settings, by section: every value of a key, in order.
fn unit_values<'a>(text: &'a str, section: &str, key: &str) -> Vec<&'a str> {
    let mut inside = false;
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.starts_with('[') {
            inside = line == format!("[{section}]");
        } else if inside
            && let Some((k, v)) = line.split_once('=')
            && k.trim() == key
        {
            out.push(v.trim());
        }
    }
    out
}

/// What systemd says about units: one map of properties for each.
fn shown(host: &dyn Host, units: &[String]) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    if units.is_empty() {
        return out;
    }
    let mut args = vec!["show".to_string()];
    args.extend(units.iter().cloned());
    args.push("--property=Id,Type,ActiveState,SubState,UnitFileState,MemoryCurrent,CPUUsageNSec,ActiveEnterTimestampMonotonic,ExecMainStartTimestampMonotonic,LastTriggerUSecMonotonic".to_string());
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let Some(text) = run_tool(host, "systemctl", &args) else { return out };
    for block in text.split("\n\n") {
        let map: BTreeMap<String, String> =
            block.lines().filter_map(|l| l.split_once('=')).map(|(k, v)| (k.to_string(), v.to_string())).collect();
        if let Some(id) = map.get("Id").cloned() {
            out.insert(id, map);
        }
    }
    out
}

/// How each unit among these runs now: what the undo of their removal does after the files are back.
pub fn as_they_ran(host: &dyn Host, items: &[&super::Item]) -> Vec<crate::undo::Action> {
    let units: Vec<String> = items
        .iter()
        .filter_map(|item| match &item.action {
            super::Action::Files { units, .. } => Some(units.iter().cloned()),
            _ => None,
        })
        .flatten()
        .collect();
    let states = shown(host, &units);
    units
        .into_iter()
        .filter_map(|unit| {
            let is = |key: &str, value: &str| states.get(&unit)?.get(key).filter(|v| *v == value).map(|_| true);
            let (active, enabled) = (is("ActiveState", "active"), is("UnitFileState", "enabled"));
            (active.is_some() || enabled.is_some()).then_some(crate::undo::Action::Unit { unit, active, enabled })
        })
        .collect()
}

/// How long the machine has been up, in seconds: the one reader of `/proc/uptime` for a decision
/// (`moi`'s screen shows the file as it is).
pub fn uptime(host: &dyn Host) -> Option<i64> {
    let uptime: f64 = host.read_to_string(Path::new("/proc/uptime")).ok()?.split_whitespace().next()?.parse().ok()?;
    #[allow(clippy::cast_possible_truncation)]
    Some(uptime as i64)
}

/// The moment a count of microseconds since the machine started stands for.
fn since_boot(host: &dyn Host, micros: Option<&String>) -> Option<i64> {
    let micros: i64 = micros?.parse().ok().filter(|m| *m > 0)?;
    Some(host::unix_seconds(host.now()) - uptime(host)? + micros / 1_000_000)
}

/// When cron ran each command, from the journal of the last ten weeks (`CMD (…)` lines): long enough
/// to see a monthly job miss two turns.
fn cron_runs(host: &dyn Host) -> Vec<(i64, String)> {
    let args = ["-t", "CRON", "-t", "crond", "--since", "-70d", "-o", "short-unix", "--no-pager", "-q"];
    run_tool(host, "journalctl", &args)
        .unwrap_or_default()
        .lines()
        .filter_map(|line| {
            let at: f64 = line.split_whitespace().next()?.parse().ok()?;
            let command = line.split_once("CMD (")?.1.trim_end().trim_end_matches(')');
            #[allow(clippy::cast_possible_truncation)]
            Some((at as i64, command.to_string()))
        })
        .collect()
}

/// An entry of a crontab.
struct Entry {
    line: String,
    schedule: String,
    user: Option<String>,
    command: String,
}

/// The entries of a crontab. `with_user`: the files in `/etc` name the user between the schedule and
/// the command.
fn cron_entries(text: &str, with_user: bool) -> Vec<Entry> {
    let mut out = Vec::new();
    for line in text.lines().map(str::trim) {
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let words: Vec<&str> = line.split_whitespace().collect();
        let fields = if line.starts_with('@') { 1 } else { 5 };
        let skip = fields + usize::from(with_user);
        // `NAME=value` and anything too short to be a job
        if words.len() <= skip || (fields == 5 && words[0].contains('=')) {
            continue;
        }
        out.push(Entry {
            line: line.to_string(),
            schedule: words[..fields].join(" "),
            user: with_user.then(|| words[fields].to_string()),
            command: words[skip..].join(" "),
        });
    }
    out
}

struct Look<'a> {
    host: &'a dyn Host,
    owned: &'a Owned,
    starters: Vec<Starter>,
    /// Every path any starter names, with the starters that name it.
    named: BTreeMap<String, BTreeSet<String>>,
}

impl Look<'_> {
    fn whose(&self, path: &str, text: &str) -> Whose {
        let first = text.lines().next().unwrap_or_default();
        let name = path.rsplit('/').next().unwrap_or_default();
        let devbox = name.starts_with("devbox-") && self.host.exists(Path::new(crate::devbox::CONFIG));
        const UNITS: [&str; 7] = [
            crate::init::UNIT_PATH,
            crate::init::app::UNIT_FILE,
            crate::init::app::SHELL_SOCKET_FILE,
            crate::init::app::SHELL_FILE,
            crate::cloudflare::tunnel::UNIT,
            crate::update::SERVICE_FILE,
            crate::update::TIMER_FILE,
        ];
        if UNITS.contains(&path)
            || first.starts_with("# Installed by `moi")
            || first.starts_with("# Written by moi")
            || devbox
        {
            Whose::Moi
        } else if nobodys(Some(self.owned), self.host, path) {
            Whose::Nobody
        } else {
            Whose::System
        }
    }

    fn add(&mut self, path: String) {
        let Some(text) = read(self.host, &path) else { return };
        let whose = self.whose(&path, &text);
        for named in paths_in(&text) {
            self.named.entry(named).or_default().insert(path.clone());
        }
        self.starters.push(Starter { path, text, whose });
    }

    /// The scripts among what a text names that go with it: files nobody owns, that are programs, and
    /// that nothing else starts. `own` are the files of the item itself.
    fn scripts(&self, text: &str, own: &[String]) -> Vec<(String, u64)> {
        let mut out = Vec::new();
        for path in paths_in(text) {
            let Ok(meta) = self.host.symlink_metadata(Path::new(&path)) else { continue };
            let apart = [
                "/home",
                "/root",
                "/etc/moi",
                "/dev",
                "/proc",
                "/sys",
                "/run",
                "/tmp",
                "/var/log",
                "/usr/bin",
                "/usr/sbin",
                "/bin",
                "/sbin",
            ]
            .iter()
            .any(|dir| under(&path, dir));
            let program =
                meta.mode & 0o111 != 0 || self.host.read(Path::new(&path)).is_ok_and(|data| data.starts_with(b"#!"));
            let others = self.named.get(&path).is_some_and(|by| by.iter().any(|starter| !own.contains(starter)));
            if meta.kind == FileKind::File
                && !apart
                && program
                && !others
                && !own.contains(&path)
                && nobodys(Some(self.owned), self.host, &path)
            {
                out.push((path, meta.size));
            }
        }
        out
    }

    /// The text of a job with that of the scripts it starts: what it does.
    fn does(&self, text: &str) -> String {
        let mut all = text.to_string();
        for path in paths_in(text) {
            if !under(&path, "/usr/bin")
                && !under(&path, "/bin")
                && let Some(script) = read(self.host, &path)
            {
                all.push('\n');
                all.push_str(&script);
            }
        }
        all
    }

    fn size(&self, files: &[String]) -> u64 {
        files.iter().filter_map(|f| self.host.symlink_metadata(Path::new(f)).ok()).map(|m| m.size).sum()
    }
}

/// Where a job stands by what it does: its class and group, or why it is never offered.
fn placed(
    what: Role,
    manage: bool,
    long_running: bool,
    cron: bool,
) -> Result<(Class, &'static str, &'static str), &'static str> {
    match what {
        Role::System => Err("the system's: it sets up the network, a mount or swap"),
        // a service that runs all day is somebody's work, whatever it touches: shown, never proposed
        Role::Firewall if manage && long_running => {
            Ok((Class::Shown, "services somebody wrote", "it loads firewall rules, which moi applies now"))
        }
        Role::Firewall if manage => {
            Ok((Class::Marked, "firewall tools moi replaces", "it loads firewall rules, which moi applies now"))
        }
        Role::Firewall => Err("it loads the firewall's rules, and moi does not manage the firewall here"),
        Role::Workloads if !cron => {
            Ok((Class::Shown, "services somebody wrote", "it starts containers or virtual machines"))
        }
        _ if long_running => Ok((Class::Shown, "services somebody wrote", "")),
        // marked here, and shown instead by `survey` where the job can still work
        _ if cron => Ok((Class::Marked, "cron jobs", "")),
        _ => Ok((Class::Marked, "timers and units", "")),
    }
}

/// A job that is nobody's is marked only when it can no longer work, and says why; one that can is
/// shown. What moi replaces (the firewall's tools) stays marked whether it works or not.
fn settle(class: Class, group: &str, note: &str, broken: Option<String>) -> (Class, String) {
    match broken {
        _ if class != Class::Marked || group == "firewall tools moi replaces" => (class, note.to_string()),
        Some(why) => (Class::Marked, why),
        None => (Class::Shown, note.to_string()),
    }
}

/// What a unit needs to be there: its commands, the paths it says must exist, its user.
fn unit_job(text: &str, all: String) -> Job {
    let values = |section: &str, keys: &[&str]| -> Vec<String> {
        keys.iter().flat_map(|key| unit_values(text, section, key)).map(str::to_string).collect()
    };
    let commands = values("Service", &["ExecStartPre", "ExecStart"])
        .iter()
        .map(|line| line.trim_start_matches(['-', '@', ':', '+', '!']).to_string())
        .collect();
    // a leading `-` says the file may be missing, a leading `!` that it must be
    let mut paths = values("Service", &["WorkingDirectory", "EnvironmentFile"]);
    paths.extend(values("Unit", &["ConditionPathExists", "AssertPathExists"]));
    paths.retain(|path| path.starts_with('/'));
    Job { commands, paths, users: values("Service", &["User"]), all }
}

fn days(seconds: i64) -> String {
    super::count(usize::try_from(seconds / 86_400).unwrap_or(0), "day", "days")
}

/// The paths that are somebody's because something that runs, or the user, names them. The paths of
/// the backup are the user's too, and are not among these: one says to keep a copy of what is below
/// it, and not that each directory there is used ([`super::stacks::only_backed_up`]).
fn claimed(
    host: &dyn Host,
    config: &Config,
    state: &StateDir,
    containers: &[Value],
    look: &Look<'_>,
) -> BTreeSet<String> {
    let mut out: BTreeSet<String> = look.named.keys().cloned().collect();
    for container in containers {
        for mount in container["Mounts"].as_array().into_iter().flatten() {
            if let Some(source) = mount["Source"].as_str() {
                out.insert(source.to_string());
            }
        }
        let labels = &container["Config"]["Labels"];
        if let Some(dir) = labels["com.docker.compose.project.working_dir"].as_str() {
            out.insert(dir.to_string());
        }
        for file in labels["com.docker.compose.project.config_files"].as_str().unwrap_or_default().split(',') {
            out.insert(file.to_string());
        }
    }
    out.extend(config.boot.leave.iter().cloned());
    out.extend(config.backup.local_dir.iter().cloned());
    out.extend(config.data.fungible.iter().cloned());
    out.extend(config.boot.compose_up.iter().map(|p| p.trim_end_matches("/**").to_string()));
    out.extend(config.capture.extra.iter().cloned());
    out.insert(config.state.dir.clone());
    out.insert(state.root().to_string_lossy().into_owned());
    out.extend(crate::snapshot::mounts(host).into_iter().map(|m| m.target));
    // every user's home
    for line in host.read_to_string(Path::new("/etc/passwd")).unwrap_or_default().lines() {
        if let Some(home) = line.split(':').nth(5).filter(|h| h.len() > 1) {
            out.insert(home.to_string());
        }
    }
    out.retain(|p| p.starts_with('/') && p.len() > 1);
    out
}

/// The names that explain a directory in `/var/lib`: the users and groups there are.
fn accounts(host: &dyn Host) -> BTreeSet<String> {
    ["/etc/passwd", "/etc/group"]
        .iter()
        .flat_map(|file| {
            host.read_to_string(Path::new(file))
                .unwrap_or_default()
                .lines()
                .filter_map(|l| l.split(':').next().map(str::to_string))
                .collect::<Vec<_>>()
        })
        .collect()
}

pub(super) fn survey(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    (containers, services): (&[Value], Option<&[Value]>),
    db: Option<&Db>,
    survey: &mut Survey,
) {
    let h = host.as_ref();
    let system = crate::system::detect(h);
    let scratch = state.root().join("tmp");
    let cx = Read { host: h, scratch: Some(&scratch) };
    let roots = ["/etc", "/usr/local", "/opt", "/srv", "/var/lib", "/var/log", "/var/spool"];
    let wanted = |path: &str| roots.iter().any(|root| under(path, root));
    let owned = system.manager().and_then(|m| m.owned(&cx, Aliases::read(h), &wanted)).filter(|o| !o.is_empty());
    let Some(owned) = owned else {
        survey.ownership_unknown = true;
        return;
    };
    let mut look = Look { host: h, owned: &owned, starters: Vec::new(), named: BTreeMap::new() };
    // ---- everything that starts programs, whoever it belongs to
    look.add("/etc/crontab".to_string());
    for dir in ["/etc/cron.d", "/etc/cron.hourly", "/etc/cron.daily", "/etc/cron.weekly", "/etc/cron.monthly"] {
        for path in files_in(h, dir) {
            look.add(path);
        }
    }
    let spools: Vec<String> =
        ["/var/spool/cron/crontabs", "/var/spool/cron"].iter().flat_map(|dir| files_in(h, dir)).collect();
    for path in &spools {
        look.add(path.clone());
    }
    for path in files_in(h, UNITS) {
        if [".service", ".timer", ".path"].iter().any(|kind| path.ends_with(kind)) {
            look.add(path);
        }
    }
    let never = |survey: &mut Survey, what: &str, why: &str| survey.never.push((what.to_string(), why.to_string()));
    let manage = config.firewall.manage;
    let runs = cron_runs(h);
    let last_run = |command: &str| runs.iter().filter(|(_, c)| c == command).map(|(at, _)| *at).max();
    let known = Known::read(h, containers);
    let now = host::unix_seconds(h.now());
    let written = |path: &str| h.symlink_metadata(Path::new(path)).map_or(now, |m| host::unix_seconds(m.mtime));
    // cron's lines in the journal say that a job did not run only as far back as they go
    let journal_from = runs.iter().map(|(at, _)| *at).min();
    let cron_late = |schedule: &str, command: &str, file: &str| -> Option<String> {
        let every = cron_every(schedule);
        let limit = every.limit()?;
        let from = journal_from.filter(|from| now - from > limit && now - written(file) > limit)?;
        match last_run(command) {
            Some(at) if now - at <= limit => None,
            Some(at) => Some(format!("{}last ran {} ago", every.due(), days(now - at))),
            None => Some(format!("{}has not run in the {} the journal goes back", every.due(), days(now - from))),
        }
    };
    let cron_broken = |look: &Look<'_>, schedule: &str, command: &str, user: Option<&str>, file: &str| {
        let job = Job {
            commands: vec![command.to_string()],
            paths: Vec::new(),
            users: user.map(str::to_string).into_iter().collect(),
            all: look.does(command),
        };
        known.gone(&job).or_else(|| cron_late(schedule, command, file))
    };

    // ---- cron
    for starter in look.starters.clone() {
        let path = &starter.path;
        let in_etc = path.starts_with("/etc/cron");
        let spool = path.starts_with("/var/spool/cron");
        if !in_etc && !spool || path == "/etc/crontab" {
            continue;
        }
        if spool {
            let user = path.rsplit('/').next().unwrap_or_default();
            if user != "root" {
                never(survey, path, "a user's own crontab");
                continue;
            }
            for Entry { line, schedule, command, .. } in cron_entries(&starter.text, false) {
                let does = look.does(&command);
                match placed(role(&does), manage, false, true) {
                    Err(why) => never(survey, &format!("{path}: {command}"), why),
                    Ok((class, group, note)) => {
                        let (class, note) =
                            settle(class, group, note, cron_broken(&look, &schedule, &command, None, path));
                        let mut item = Item::new(
                            format!("cron:{path}:{command}"),
                            class,
                            group,
                            format!("root's crontab: {command}"),
                            Action::CronLine { file: path.clone(), line: line.clone() },
                        );
                        item.size = Some(line.len() as u64 + 1);
                        item.starts = format!("cron runs it: {schedule}");
                        item.last_ran = last_run(&command);
                        item.note = note;
                        // a script another line of the same crontab starts too stays
                        let elsewhere =
                            starter.text.lines().filter(|l| l.trim() != line).collect::<Vec<_>>().join("\n");
                        let also = paths_in(&elsewhere);
                        item.with = look
                            .scripts(&command, std::slice::from_ref(path))
                            .into_iter()
                            .filter(|(p, _)| !also.contains(p))
                            .collect();
                        survey.items.push(item);
                    }
                }
            }
            continue;
        }
        match starter.whose {
            Whose::Moi => never(survey, path, "moi's own"),
            Whose::System => never(survey, path, "the system's: a package owns it"),
            Whose::Nobody => {
                let dated = path.starts_with("/etc/cron.d/");
                let entries = if dated { cron_entries(&starter.text, true) } else { Vec::new() };
                let does = look.does(&starter.text);
                match placed(role(&does), manage, false, true) {
                    Err(why) => never(survey, path, why),
                    Ok((class, group, note)) => {
                        // a file goes as one: it is marked where none of its lines can work. What
                        // `run-parts` starts leaves no line in the journal, so no time says it is late
                        let mut broken: Vec<Option<String>> = entries
                            .iter()
                            .map(|e| cron_broken(&look, &e.schedule, &e.command, e.user.as_deref(), path))
                            .collect();
                        if entries.is_empty() {
                            broken.push(known.gone(&Job { all: does.clone(), ..Job::default() }));
                        }
                        let broken = if broken.iter().all(Option::is_some) { broken.swap_remove(0) } else { None };
                        let (class, note) = settle(class, group, note, broken);
                        let own = vec![path.clone()];
                        let mut item = Item::new(
                            format!("cron:{path}"),
                            class,
                            group,
                            format!("cron job {path}"),
                            Action::Files { files: own.clone(), units: Vec::new() },
                        );
                        item.size = Some(look.size(&own));
                        item.starts = match entries.first() {
                            Some(entry) => format!("cron runs it: {}", entry.schedule),
                            None => format!(
                                "cron runs it: {}",
                                path.split('/').nth(2).unwrap_or_default().trim_start_matches("cron.")
                            ),
                        };
                        item.last_ran = entries.iter().filter_map(|e| last_run(&e.command)).max();
                        item.note = note;
                        item.with = look.scripts(&starter.text, &own);
                        survey.items.push(item);
                    }
                }
            }
        }
    }

    // ---- timers, path units and services
    let units: Vec<Starter> = look.starters.iter().filter(|s| s.path.starts_with(UNITS)).cloned().collect();
    let name = |path: &str| path.rsplit('/').next().unwrap_or_default().to_string();
    let states = shown(h, &units.iter().map(|u| name(&u.path)).collect::<Vec<_>>());
    let mut taken: BTreeSet<String> = BTreeSet::new();
    // what systemd says; where it was not asked or does not know the unit, the links in the targets' directories
    let linked: BTreeSet<String> = h
        .read_dir(Path::new(UNITS))
        .unwrap_or_default()
        .into_iter()
        .filter(|dir| dir.ends_with(".wants") || dir.ends_with(".requires"))
        .flat_map(|dir| h.read_dir(&Path::new(UNITS).join(dir)).unwrap_or_default())
        .collect();
    let enabled = |unit: &str| match states.get(unit).and_then(|s| s.get("UnitFileState")) {
        Some(state) => state == "enabled" || state == "static",
        None => linked.contains(unit),
    };
    let not_started = if states.is_empty() { "no target's directory links to it" } else { "it is not enabled" };
    let uptime = uptime(h);
    // systemd counts from when the machine started: a unit it knows and has no time for has not run since
    let unit_late = |every: Every, last: Option<i64>, unit: &str, file: &str| -> Option<String> {
        let limit = every.limit()?;
        if !states.contains_key(unit) || now - written(file) <= limit {
            return None;
        }
        match (last, uptime) {
            (Some(at), _) if now - at > limit => Some(format!("{}last ran {} ago", every.due(), days(now - at))),
            (None, Some(up)) if up > limit => {
                Some(format!("{}has not run since the machine started {} ago", every.due(), days(up)))
            }
            _ => None,
        }
    };
    for trigger in units.iter().filter(|u| !u.path.ends_with(".service")) {
        let unit = name(&trigger.path);
        let section = if unit.ends_with(".timer") { "Timer" } else { "Path" };
        let stem = unit.rsplit_once('.').map_or(unit.as_str(), |(stem, _)| stem);
        let service = unit_values(&trigger.text, section, "Unit")
            .first()
            .map_or_else(|| format!("{stem}.service"), ToString::to_string);
        let service_path = format!("{UNITS}/{service}");
        let started = units.iter().find(|u| u.path == service_path);
        // the service goes with its timer where it is nobody's too
        if started.is_some() {
            taken.insert(service_path.clone());
        }
        match trigger.whose {
            Whose::Moi => {
                never(survey, &trigger.path, "moi's own");
                continue;
            }
            Whose::System => {
                never(survey, &trigger.path, "the system's: a package owns it");
                continue;
            }
            Whose::Nobody => {}
        }
        let mut files = vec![trigger.path.clone()];
        let mut text = trigger.text.clone();
        if let Some(started) = started.filter(|s| s.whose == Whose::Nobody) {
            files.push(started.path.clone());
            text.push('\n');
            text.push_str(&started.text);
        }
        match placed(role(&look.does(&text)), manage, false, false) {
            Err(why) => never(survey, &trigger.path, why),
            Ok((class, group, note)) => {
                let last =
                    since_boot(h, states.get(&unit).and_then(|s| s.get("LastTriggerUSecMonotonic"))).or_else(|| {
                        since_boot(h, states.get(&service).and_then(|s| s.get("ExecMainStartTimestampMonotonic")))
                    });
                let every = timer_every(&|key: &str| {
                    unit_values(&trigger.text, section, key).into_iter().map(str::to_string).collect()
                });
                let broken = if started.is_none() && known.unit_gone(&service) {
                    Some(format!("it starts {service}, which is gone"))
                } else {
                    let job = unit_job(started.map_or("", |s| s.text.as_str()), look.does(&text));
                    known.gone(&job).or_else(|| unit_late(every, last, &unit, &trigger.path))
                };
                let (class, note) = settle(class, group, note, broken);
                let mut item = Item::new(
                    format!("unit:{unit}"),
                    class,
                    group,
                    format!("{} {unit}", if section == "Timer" { "timer" } else { "path unit" }),
                    Action::Files { files: files.clone(), units: files.iter().map(|f| name(f)).collect() },
                );
                item.size = Some(look.size(&files));
                let schedule: Vec<String> = [
                    "OnCalendar",
                    "OnBootSec",
                    "OnUnitActiveSec",
                    "OnStartupSec",
                    "PathChanged",
                    "PathModified",
                    "PathExists",
                ]
                .iter()
                .flat_map(|key| unit_values(&trigger.text, section, key).into_iter().map(move |v| format!("{key}={v}")))
                .collect();
                item.starts = if enabled(&unit) {
                    format!("systemd starts {service}: {}", schedule.join(", "))
                } else {
                    format!("nothing starts it: {not_started}")
                };
                item.last_ran = last;
                item.note = note;
                item.with = look.scripts(&text, &files);
                survey.items.push(item);
            }
        }
    }
    for service in units.iter().filter(|u| u.path.ends_with(".service") && !taken.contains(&u.path)) {
        let unit = name(&service.path);
        match service.whose {
            Whose::Moi => {
                never(survey, &service.path, "moi's own");
                continue;
            }
            Whose::System => {
                never(survey, &service.path, "the system's: a package owns it");
                continue;
            }
            Whose::Nobody => {}
        }
        let state = states.get(&unit);
        let prop = |key: &str| state.and_then(|s| s.get(key)).map(String::as_str);
        let kind = unit_values(&service.text, "Service", "Type").first().copied().unwrap_or("simple").to_string();
        let running = prop("ActiveState") == Some("active") && prop("SubState") == Some("running");
        let long_running = kind != "oneshot" || running;
        match placed(role(&look.does(&service.text)), manage, long_running, false) {
            Err(why) => never(survey, &service.path, why),
            Ok((class, group, note)) => {
                let files = vec![service.path.clone()];
                let last = since_boot(h, state.and_then(|s| s.get("ExecMainStartTimestampMonotonic")));
                // a unit the machine's start runs is due at each start; one nothing starts has no interval
                let every = if enabled(&unit) && last.is_some() { Every::Event } else { Every::Unknown };
                let job = unit_job(&service.text, look.does(&service.text));
                let broken = known.gone(&job).or_else(|| unit_late(every, last, &unit, &service.path));
                let (class, note) = settle(class, group, note, broken);
                let mut item = Item::new(
                    format!("unit:{unit}"),
                    class,
                    group,
                    format!("{} {unit}", if group == "services somebody wrote" { "service" } else { "unit" }),
                    Action::Files { files: files.clone(), units: vec![unit.clone()] },
                );
                item.size = Some(look.size(&files));
                item.starts = if enabled(&unit) {
                    "systemd starts it at boot".to_string()
                } else {
                    format!("nothing starts it: {not_started}")
                };
                let started = since_boot(h, state.and_then(|s| s.get("ActiveEnterTimestampMonotonic")));
                if running && let Some(since) = started {
                    let number = |key: &str| prop(key).and_then(|v| v.parse::<u64>().ok()).unwrap_or(0);
                    let ran = u64::try_from(host::unix_seconds(h.now()) - since).unwrap_or(0).max(1);
                    item.running = Some(Use {
                        since,
                        memory: number("MemoryCurrent"),
                        processor: number("CPUUsageNSec") / 1_000_000 / ran,
                    });
                } else {
                    item.last_ran = last;
                }
                item.note = note;
                item.with = look.scripts(&service.text, &files);
                survey.items.push(item);
            }
        }
    }

    // ---- packages nothing needs, but for those of the programs moi runs or installs, devbox's Incus
    // among them, which only another package brought
    let needs = needed(&system);
    let unneeded = system.manager().and_then(|m| m.unneeded(h)).map(|all| {
        let (kept, rest): (Vec<String>, Vec<String>) =
            all.into_iter().partition(|p| needs.iter().any(|(package, _)| package == p));
        for package in kept {
            let program = needs.iter().find(|(p, _)| *p == package).map_or("", |(_, program)| *program);
            never(
                survey,
                &format!("the package {package}"),
                &format!("moi's: it gives {program}, which moi or devbox runs"),
            );
        }
        rest
    });
    if let Some(packages) = unneeded.filter(|p| !p.is_empty()) {
        let mut item = Item::new(
            "packages".to_string(),
            Class::Shown,
            "packages nothing needs",
            format!(
                "{} that came with others and that nothing needs now",
                super::count(packages.len(), "package", "packages")
            ),
            Action::Packages(packages.clone()),
        );
        item.note = packages.join(" ");
        survey.items.push(item);
    }

    // ---- large logs, and a journal without a limit
    let mut logs: Vec<String> = vec!["/var/log".to_string()];
    let mut depth = 0;
    while depth < 3 && !logs.is_empty() {
        let mut below = Vec::new();
        for dir in &logs {
            let mut names = h.read_dir(Path::new(dir)).unwrap_or_default();
            names.sort();
            for entry in names {
                let path = format!("{dir}/{entry}");
                let Ok(meta) = h.symlink_metadata(Path::new(&path)) else { continue };
                match meta.kind {
                    FileKind::Dir if path != "/var/log/journal" => below.push(path),
                    // records of logins, not logs: fixed in size or sparse
                    FileKind::File
                        if !["wtmp", "btmp", "lastlog", "faillog"].contains(&entry.as_str())
                            && meta.size >= LARGE_LOG =>
                    {
                        let older = entry.rsplit('.').next().is_some_and(|end| {
                            end.chars().all(|c| c.is_ascii_digit()) || ["gz", "xz", "zst", "bz2", "old"].contains(&end)
                        }) && entry.contains('.');
                        let mut item = Item::new(
                            format!("log:{path}"),
                            Class::Shown,
                            "large logs",
                            path.clone(),
                            Action::Log { path: path.clone(), live: !older },
                        );
                        item.size = Some(meta.size);
                        item.note = if older {
                            "an older generation: deleted".to_string()
                        } else {
                            "still written to: emptied, not deleted".to_string()
                        };
                        survey.items.push(item);
                    }
                    _ => {}
                }
            }
        }
        logs = below;
        depth += 1;
    }
    let limited = ["/etc/systemd/journald.conf".to_string()]
        .into_iter()
        .chain(files_in(h, "/etc/systemd/journald.conf.d"))
        .chain(files_in(h, "/usr/lib/systemd/journald.conf.d"))
        .filter_map(|file| read(h, &file))
        .any(|text| !unit_values(&text, "Journal", "SystemMaxUse").is_empty());
    let journal = crate::backup::run::tree_size(h, Path::new("/var/log/journal"));
    if !limited && journal >= LARGE_JOURNAL {
        let mut item = Item::new(
            "journal".to_string(),
            Class::Shown,
            "the journal",
            "/var/log/journal".to_string(),
            Action::Journal,
        );
        item.size = Some(journal - JOURNAL_LIMIT);
        item.note = format!(
            "no limit is set, so systemd lets it grow to a tenth of the disk (4 GB at most): limited to {}, and the older entries are deleted, not archived",
            crate::audit::human(JOURNAL_LIMIT)
        );
        survey.items.push(item);
    }

    // ---- copies somebody left in /etc that nothing reads: one a starter or its script names stays
    let read: BTreeSet<String> = look.starters.iter().flat_map(|starter| paths_in(&look.does(&starter.text))).collect();
    for path in crate::audit::config::stale_copies(h, config, &owned, containers, &|path| read.contains(path)) {
        let own = vec![path.clone()];
        let mut item = Item::new(
            format!("copy:{path}"),
            Class::Marked,
            "copies left in /etc",
            format!("copy {path}"),
            Action::Files { files: own.clone(), units: Vec::new() },
        );
        item.size = Some(look.size(&own));
        item.starts = "nothing reads it".to_string();
        item.note = "a copy left next to a file that was changed; no package owns it".to_string();
        survey.items.push(item);
    }

    virtual_machines(h, survey);

    // ---- directories nothing owns: not where Docker is on this server and did not answer, since then
    // nothing says what its containers use
    if services.is_none() && h.exists(Path::new("/var/lib/docker")) {
        never(
            survey,
            "the directories of /opt, /srv and /var/lib",
            "in doubt: Docker did not answer, and only it says what its containers use",
        );
        return;
    }
    let mut firm = claimed(h, config, state, containers, &look);
    let mut names = accounts(h);
    let installed: Option<BTreeSet<String>> =
        system.manager().and_then(|m| m.installed(&cx)).map(|packages| packages.into_iter().map(|p| p.name).collect());
    names.extend(installed.iter().flatten().cloned());
    let made = crate::system::made::Made::read(h, installed);
    // moi's and devbox's own, whatever uses them now
    let stacks = crate::uninstall::own_stacks(h);
    let devbox = devbox_core::setup::Paths::from_env(&crate::devbox::DevboxHost(h));
    let devboxs = [devbox.state.to_string_lossy().into_owned(), devbox.lib.to_string_lossy().into_owned()];
    let own = |path: &str| -> Option<String> {
        if let Some(stack) = stacks.iter().find(|stack| under(stack, path) || under(path, stack)) {
            Some(format!("moi's own: it holds {stack}, an app moi installed"))
        } else {
            devboxs.iter().any(|dir| under(dir, path) || under(path, dir)).then(|| "devbox's own".to_string())
        }
    };
    let replaced = db.map(super::replaced::all).unwrap_or_default();
    // Compose projects without a container are only told apart where Docker said what it has
    let mut projects =
        services.map(|s| super::stacks::without_containers(h, config, containers, s)).unwrap_or_default();
    projects.retain(|p| super::replaced::of_path(&replaced, &p.dir).is_none());
    for project in &mut projects {
        if read.iter().any(|path| under(path, &project.dir)) {
            project.used = Some("in use: a job, a unit or a script one of them starts names it");
        }
        if let Some(why) = project.used {
            never(survey, &project.dir, why);
            firm.insert(project.dir.clone());
        }
    }
    projects.retain(|p| p.used.is_none());
    let left = |path: &str, survey: &Survey| -> Item {
        let mut item = match projects.iter().find(|p| under(&p.dir, path)) {
            Some(project) => {
                let mut item = Item::new(
                    format!("stack:{path}"),
                    Class::Shown,
                    super::stacks::GROUP,
                    path.to_string(),
                    Action::Stack(path.to_string()),
                );
                item.note =
                    format!("no container of {} is there, running or stopped, and nothing starts it; ", project.file);
                item
            }
            None => Item::new(
                format!("dir:{path}"),
                Class::Data,
                "directories nothing owns",
                path.to_string(),
                Action::Tree(path.to_string()),
            ),
        };
        item.size = Some(crate::backup::run::tree_size(h, Path::new(path)));
        item.note = format!("{}last changed {}", item.note, super::when(survey.zone.as_ref(), latest_change(h, path)));
        if let Some((container, one)) = super::replaced::of_path(&replaced, path) {
            item.note = format!("{}; {}", super::left_by(survey.zone.as_ref(), container, one), item.note);
        }
        item
    };
    // Below a path of the backup nothing is left over by that alone, since the user said to keep it.
    // But a Compose project there that nobody runs, and what an app moi's own replaced left, are.
    let mut below: Vec<String> = projects.iter().map(|p| p.dir.clone()).collect();
    below.extend(replaced.values().flat_map(|one| one.paths.iter().map(|p| p.trim_end_matches('/').to_string())));
    below.sort();
    below.dedup();
    for path in below {
        if !super::stacks::only_backed_up(config, &path)
            || !super::stacks::is_dir(h, &path)
            || survey.items.iter().any(|i| matches!(&i.action, Action::Stack(d) | Action::Tree(d) if under(&path, d)))
            || firm.iter().any(|c| under(c, &path) || under(&path, c))
            || config.backup.paths.iter().any(|p| under(p, &path))
            || own(&path).is_some()
            || made.why(&path).is_some()
            || !nobodys(Some(&owned), h, &path)
            || owned.owns_below(&path)
        {
            continue;
        }
        let item = left(&path, survey);
        survey.items.push(item);
    }
    let mut claims = firm.clone();
    claims.extend(config.backup.paths.iter().map(|p| p.trim_end_matches('/').to_string()));
    // a directory that is itself somebody's, or inside what is: in use as a whole
    let whole = |path: &str| {
        stacks.iter().any(|dir| under(path, dir))
            || devboxs.iter().any(|dir| under(path, dir))
            || claims.iter().any(|claim| under(path, claim))
    };
    let mut looked = 0;
    for root in ["/opt", "/srv", "/var/lib"] {
        // a directory, with how far below the root's own entries it is
        let mut walk: VecDeque<(String, usize)> = VecDeque::from([(root.to_string(), 0)]);
        while let Some((dir, depth)) = walk.pop_front() {
            let mut entries = h.read_dir(Path::new(&dir)).unwrap_or_default();
            entries.sort();
            for entry in entries {
                let path = format!("{dir}/{entry}");
                let Ok(meta) = h.symlink_metadata(Path::new(&path)) else { continue };
                if meta.kind != FileKind::Dir {
                    continue;
                }
                let made = made.why(&path);
                let own = own(&path);
                let system = !nobodys(Some(&owned), h, &path) || owned.owns_below(&path);
                let named = claims.iter().any(|c| under(c, &path) || under(&path, c));
                let called = root == "/var/lib"
                    && (names.contains(&entry) || h.exists(Path::new(&format!("{UNITS}/{entry}.service"))));
                let fresh = root == "/var/lib" && now - latest_change(h, &path) < QUIET;
                let why = if system {
                    Some("the system's: a package owns it or something in it")
                } else if let Some(own) = &own {
                    Some(own.as_str())
                } else if let Some(made) = &made {
                    Some(made.as_str())
                } else if named {
                    Some("in use: a container, a job, a mount, a user or moi's configuration names it")
                } else if called {
                    Some("the system's: a package, user, group or service is called like it")
                } else if fresh {
                    Some("in use: something in it changed in the last 90 days")
                } else {
                    None
                };
                if let Some(why) = why {
                    never(survey, &path, why);
                    // only something below it is somebody's: the rest of it is looked at, each
                    // directory by the same rules, as far down as that stays so
                    let below = !system && (own.is_some() || named) && !whole(&path);
                    if below && made.is_none() && !called && !fresh && depth < DEEPEST {
                        let holds = h.read_dir(Path::new(&path)).map_or(0, |entries| entries.len());
                        if looked + holds <= MOST {
                            looked += holds;
                            walk.push_back((path, depth + 1));
                        }
                    }
                    continue;
                }
                let item = left(&path, survey);
                survey.items.push(item);
            }
        }
    }
    // what a replaced app kept its data in and something names again, or that is gone, is nothing
    // moi replaced
    if let Some(db) = db {
        super::replaced::settle(
            db,
            &|path| {
                h.exists(Path::new(path))
                    && !firm.iter().any(|c| under(c, path) || under(path, c))
                    && !config.backup.paths.iter().any(|p| under(p, path))
            },
            &|_| true,
        );
    }
}

/// Virtual machines that are stopped (devbox's own is moi's).
fn virtual_machines(h: &dyn Host, survey: &mut Survey) {
    let never = |survey: &mut Survey, what: &str, why: &str| survey.never.push((what.to_string(), why.to_string()));
    let devbox = h.read_to_string(Path::new(crate::devbox::CONFIG)).unwrap_or_default();
    if let Some(list) = run_tool(h, "incus", &["list", "--format", "json"])
        && let Ok(Value::Array(instances)) = serde_json::from_str::<Value>(&list)
    {
        for instance in instances {
            let name = instance["name"].as_str().unwrap_or_default().to_string();
            if name.is_empty() {
                continue;
            }
            if name == "devbox" || devbox.contains(&format!("\"{name}\"")) {
                never(survey, &format!("the virtual machine {name}"), "moi's own: devbox's");
            } else if instance["status"].as_str().is_some_and(|s| !s.eq_ignore_ascii_case("stopped")) {
                never(survey, &format!("the virtual machine {name}"), "a workload's: it runs");
            } else {
                let mut item =
                    Item::new(format!("vm:{name}"), Class::Data, "other VMs", name.clone(), Action::Vm(name));
                item.note = "stopped".to_string();
                item.last_ran = instance["last_used_at"]
                    .as_str()
                    .and_then(host::parse_rfc3339)
                    .map(host::unix_seconds)
                    .filter(|at| *at > 0);
                survey.items.push(item);
            }
        }
    }
}

/// When a directory, or something directly in it, last changed.
fn latest_change(host: &dyn Host, dir: &str) -> i64 {
    let at = |path: &str| host.symlink_metadata(Path::new(path)).map_or(0, |m| host::unix_seconds(m.mtime));
    host.read_dir(Path::new(dir))
        .unwrap_or_default()
        .iter()
        .map(|name| at(&format!("{dir}/{name}")))
        .chain([at(dir)])
        .max()
        .unwrap_or(0)
}

/// The packages of the programs moi runs or installs for the user on this system, with the program.
fn needed(system: &crate::system::System) -> Vec<(String, &'static str)> {
    crate::system::names::Tool::ALL
        .iter()
        .filter_map(|tool| crate::system::names::cell(system, *tool).map(|cell| (cell, tool.program())))
        .flat_map(|(cell, program)| cell.packages.iter().map(move |p| ((*p).to_string(), program)))
        .collect()
}

/// Remove the packages of the list that nothing needs still, with the system's own package manager:
/// those alone, never what the package manager would take with them.
pub(super) fn remove_packages(host: &dyn Host, listed: &[String]) -> Result<(), String> {
    let manager = crate::system::detect(host).installer(host)?;
    let packages: Vec<String> =
        manager.unneeded(host).unwrap_or_default().into_iter().filter(|p| listed.contains(p)).collect();
    if packages.is_empty() {
        return Ok(());
    }
    let cmd = manager.remove_unneeded(&packages).ok_or("this package manager has no command for it")?;
    let out = host
        .run(&cmd.timeout(Duration::from_secs(1800)))
        .map_err(|e| format!("cannot run the package manager: {e}"))?;
    if out.success() { Ok(()) } else { Err(out.stderr_str().trim().to_string()) }
}

/// Give the journal a limit, in a file of moi's own, and let it shrink to it.
pub(super) fn limit_journal(host: &dyn Host) -> Result<(), String> {
    let megabytes = JOURNAL_LIMIT >> 20;
    let text = format!(
        "# Written by moi (`moi clean`): the journal's limit. Remove the file to have none.\n[Journal]\nSystemMaxUse={megabytes}M\n"
    );
    host.create_dir_all(Path::new("/etc/systemd/journald.conf.d"), 0o755)
        .and_then(|()| host.write(Path::new(JOURNAL_DROP_IN), text.as_bytes(), 0o644))
        .map_err(|e| format!("cannot write {JOURNAL_DROP_IN}: {e}"))?;
    let run = |cmd: Cmd| host.run(&cmd.timeout(Duration::from_secs(300))).map_err(|e| e.to_string());
    run(Cmd::new("systemctl").args(["restart", "systemd-journald.service"]))?;
    let out = run(Cmd::new("journalctl").arg(format!("--vacuum-size={megabytes}M")))?;
    if out.success() { Ok(()) } else { Err(out.stderr_str().trim().to_string()) }
}
