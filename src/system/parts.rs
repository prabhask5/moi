//! Which parts of moi work on this machine: one table of what each part needs, read by `moi doctor`,
//! `moi init`, `moi status`, `moi audit` and `moi restore`'s preflight (ARCHITECTURE.md § The system,
//! Parts).

use std::io::Write;
use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use serde_json::json;

use super::names::{self, Tool};
use super::{Kind, System, has};
use crate::config::Config;
use crate::host::{Cmd, Host};
use crate::talk::{self, Change, Place, Question};

/// The four words a part is described with.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum State {
    #[serde(rename = "works")]
    Works,
    /// The user does not use it.
    #[serde(rename = "off")]
    Off,
    /// A program is not installed; the finding says which package has it.
    #[serde(rename = "missing")]
    Missing,
    /// It cannot work on this machine; the finding says why.
    #[serde(rename = "not here")]
    NotHere,
    /// moi's own service, installed and not running.
    #[serde(rename = "stopped")]
    Stopped,
}

impl State {
    pub fn word(self) -> &'static str {
        match self {
            State::Works => "works",
            State::Off => "off",
            State::Missing => "missing",
            State::NotHere => "not here",
            State::Stopped => "stopped",
        }
    }
}

/// What a part needs of the machine.
#[derive(Debug, Clone, Copy)]
enum Need {
    Program(Tool),
    Systemd,
    Virtualization,
    /// A package manager moi knows.
    Packages,
    /// A system that keeps changes made from outside it.
    Changes,
}

/// Who says that a part is in use.
#[derive(Debug, Clone, Copy)]
enum Use {
    Always,
    /// A capability of the machine, shown with its state. Nobody turns it on, so it never counts as a
    /// part in use that does not work.
    Shown,
    /// The configuration; before there is one, the user is about to decide, and it is looked at as if
    /// in use when `before` says so.
    Config {
        on: fn(&dyn Host, &Config) -> bool,
        before: bool,
    },
    /// The Docker engine's socket is there.
    Docker,
    /// devbox is set up here, or the configuration says so.
    Devbox,
}

struct Part {
    key: &'static str,
    title: &'static str,
    needs: &'static [Need],
    used: Use,
}

/// What each part of moi needs. The order is the order of `moi doctor`.
const PARTS: [Part; 16] = [
    Part { key: "record", title: "Record, checks, context", needs: &[], used: Use::Always },
    Part { key: "service", title: "The service", needs: &[Need::Systemd], used: Use::Always },
    Part { key: "software", title: "Installed software", needs: &[Need::Packages], used: Use::Shown },
    Part {
        key: "kuma",
        title: "Uptime Kuma",
        needs: &[],
        used: Use::Config { on: |_, config| config.monitors.kuma.enabled, before: true },
    },
    Part {
        key: "disk-health",
        title: "Disk health",
        needs: &[Need::Program(Tool::Smartctl)],
        used: Use::Config {
            on: |host, config| {
                let storage = &config.checks.storage;
                storage.common.enabled && !crate::checks::storage::disks(host, storage).is_empty()
            },
            before: true,
        },
    },
    Part {
        key: "backup",
        title: "Off-site backup",
        needs: &[Need::Program(Tool::Restic)],
        used: Use::Config { on: |_, config| config.backup.enabled && config.backup.offsite.enabled, before: true },
    },
    Part { key: "docker", title: "Docker", needs: &[Need::Program(Tool::Docker)], used: Use::Docker },
    Part { key: "names", title: "Names of the apps", needs: &[Need::Program(Tool::Docker)], used: Use::Docker },
    Part {
        key: "adguard",
        title: "AdGuard Home",
        needs: &[Need::Program(Tool::Docker)],
        used: Use::Config { on: |_, config| config.adguard.username.is_some(), before: false },
    },
    Part {
        key: "terminal",
        title: "Terminal in moi's app",
        needs: &[Need::Systemd, Need::Program(Tool::Tmux)],
        used: Use::Config {
            on: |_, config| config.app.enabled && config.app.pages == crate::config::Pages::All,
            before: false,
        },
    },
    Part {
        key: "homepage",
        title: "Homepage",
        needs: &[Need::Program(Tool::Docker)],
        used: Use::Config { on: |_, config| config.homepage.on(), before: false },
    },
    Part {
        key: "beszel",
        title: "Beszel",
        needs: &[Need::Systemd, Need::Program(Tool::Docker)],
        used: Use::Config { on: |_, config| config.beszel.enabled, before: false },
    },
    Part {
        key: "firewall",
        title: "Firewall",
        needs: &[Need::Program(Tool::Iptables)],
        used: Use::Config { on: |_, config| config.firewall.manage, before: false },
    },
    Part {
        key: "tunnel",
        title: "Cloudflare Tunnel",
        needs: &[Need::Systemd],
        used: Use::Config { on: |_, config| config.ssh.enabled || config.cloudflare.domain.is_some(), before: false },
    },
    Part { key: "devbox", title: "devbox", needs: &[Need::Virtualization], used: Use::Devbox },
    Part {
        key: "restore",
        title: "Rebuild on new hardware",
        needs: &[Need::Packages, Need::Changes],
        used: Use::Shown,
    },
];

/// How one part stands on this machine.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Finding {
    pub key: &'static str,
    pub title: &'static str,
    pub state: State,
    /// What would help (`missing`), or why not (`not here`).
    pub why: Option<String>,
    /// The user uses this part (or, before there is a configuration, is about to).
    pub in_use: bool,
    /// What moi can install to make it work.
    #[serde(skip)]
    pub install: Vec<Tool>,
}

impl Finding {
    /// A part in use that does not work here.
    pub fn broken(&self) -> bool {
        self.in_use && matches!(self.state, State::Missing | State::NotHere)
    }

    /// The one line `moi status` and `moi audit` have for a part in use that does not work.
    pub fn line(&self) -> String {
        format!(
            "{} does not work here: {} ({})",
            self.title,
            self.why.as_deref().unwrap_or(""),
            if self.install.is_empty() {
                "`moi doctor` says why"
            } else {
                "`moi doctor --fix` on this server installs it"
            }
        )
    }
}

/// Whether the CPU can run virtual machines, as far as the machine shows.
fn virtualization(host: &dyn Host) -> bool {
    host.exists(Path::new("/dev/kvm"))
        || host
            .read_to_string(Path::new("/proc/cpuinfo"))
            .unwrap_or_default()
            .lines()
            .filter(|line| line.starts_with("flags") || line.starts_with("Features"))
            .any(|line| line.split_whitespace().any(|flag| flag == "vmx" || flag == "svm"))
}

/// Look at every part. Without a configuration (before `moi init`) the parts the user is about to
/// decide on are looked at as if in use, and none counts as broken.
pub fn survey(host: &dyn Host, system: &System, config: Option<&Config>) -> Vec<Finding> {
    survey_knowing(host, system, config, None)
}

/// [`survey`] for a caller that already knows who is in charge of the firewall (the screen: it
/// reads what the daemon stored and asks no firewall itself).
pub fn survey_knowing(
    host: &dyn Host,
    system: &System,
    config: Option<&Config>,
    firewall: Option<crate::firewall::ports::Charge>,
) -> Vec<Finding> {
    let installer = system.installer(host);
    PARTS
        .iter()
        .map(|part| {
            let (looked_at, in_use) = match part.used {
                Use::Always => (true, true),
                Use::Shown => (true, false),
                Use::Config { on, before } => match config {
                    Some(config) => (on(host, config), on(host, config)),
                    None => (before, false),
                },
                Use::Docker => {
                    let there = ["/var/run/docker.sock", "/run/docker.sock"].iter().any(|s| host.exists(Path::new(s)));
                    (there, there)
                }
                Use::Devbox => {
                    let there = config.map_or_else(
                        || host.exists(Path::new(crate::devbox::CONFIG)),
                        |config| crate::devbox::enabled(host, config),
                    );
                    (there, there)
                }
            };
            // `not here` for a reason of the machine holds whether the part is used or not; a program
            // nobody can install matters only for a part that is looked at
            let (mut not_here, mut no_package, mut missing, mut install) = (None, None, None, Vec::new());
            for need in part.needs {
                match need {
                    Need::Systemd if !system.systemd => {
                        not_here = Some(
                            "this system does not run systemd, which starts moi's service and keeps it running"
                                .to_string(),
                        );
                    }
                    Need::Virtualization if !virtualization(host) => {
                        not_here = Some("this CPU has no virtualization (or it is off in the BIOS)".to_string());
                    }
                    Need::Packages if system.family.is_none() => {
                        not_here =
                            Some("moi knows apt, dnf, pacman and zypper, and this system has none of them".to_string());
                    }
                    Need::Changes => {
                        if let Kind::Generated(what) = &system.kind {
                            not_here = Some(format!("{} is {what}", system.name));
                        }
                    }
                    Need::Program(tool) if !has(host, tool.program()) => {
                        let sentence = names::not_installed(system, *tool);
                        match (names::cell(system, *tool), &installer) {
                            (Some(_), Ok(_)) => {
                                install.push(*tool);
                                missing = Some(sentence);
                            }
                            (Some(_), Err(why)) => missing = Some(format!("{sentence}; {why}")),
                            (None, _) => no_package = Some(sentence),
                        }
                    }
                    _ => {}
                }
            }
            let (state, why) = match (not_here, no_package, missing) {
                (Some(why), _, _) => (State::NotHere, Some(why)),
                _ if !looked_at => (State::Off, None),
                (None, Some(why), _) => (State::NotHere, Some(why)),
                (None, None, Some(why)) => (State::Missing, Some(why)),
                (None, None, None) => (State::Works, None),
            };
            let install = if state == State::Missing { install } else { Vec::new() };
            // a firewall of the system's own that runs is the one in charge: moi uses it where it is,
            // and its own rules (and iptables) are not needed
            if part.key == "docker" && super::docker_is_podman(host) {
                return Finding {
                    key: part.key,
                    title: part.title,
                    state: State::NotHere,
                    why: Some(format!("{} ({})", super::PODMAN_DOCKER, names::not_installed(system, Tool::Docker))),
                    in_use,
                    install: Vec::new(),
                };
            }
            if part.key == "firewall" {
                let charge = firewall.unwrap_or_else(|| crate::firewall::ports::in_charge(host, config));
                if charge.theirs() {
                    let why = format!(
                        "{} is in charge: moi opens what it needs in it and applies no rules of its own",
                        charge.name()
                    );
                    return Finding {
                        key: part.key,
                        title: part.title,
                        state: State::Works,
                        why: Some(why),
                        in_use: true,
                        install: Vec::new(),
                    };
                }
            }
            // the service is there and works here: whether it runs is what the user needs to know
            if part.key == "service"
                && state == State::Works
                && let crate::init::Daemon::Stopped(since) = crate::init::daemon(host)
            {
                let since = since.map(|at| format!(" since {at}")).unwrap_or_default();
                let why = format!("moi's daemon is stopped{since}: {}", crate::init::STOPPED_MEANS);
                return Finding {
                    key: part.key,
                    title: part.title,
                    state: State::Stopped,
                    why: Some(why),
                    in_use,
                    install,
                };
            }
            Finding { key: part.key, title: part.title, state, why, in_use, install }
        })
        .collect()
}

/// The overview `moi doctor` and `moi init` print: what the system is, then every part.
/// The screen's lines that belong to each part: what fails there is the part's problem.
const LINES: [(&str, &[&str]); 7] = [
    ("names", &["sites", "dns"]),
    ("kuma", &["monitors", "alerts"]),
    ("backup", &["backup"]),
    ("firewall", &["firewall"]),
    ("devbox", &["devbox"]),
    ("beszel", &["metrics"]),
    ("docker", &["containers"]),
];

/// A part that works but whose checks fail says so, never a bare "works" while names of the apps
/// fail: from the daemon's last look, the screen's lines, which `moi verify` reads too, and `extra`
/// (the part's key and what fails, such as the links bucket).
pub fn with_problems(findings: &mut [Finding], facts: Option<&crate::screen::Facts>, extra: &[(&str, String)]) {
    for finding in findings.iter_mut().filter(|f| f.state == State::Works) {
        let mut problems: Vec<String> = LINES
            .iter()
            .filter(|(key, _)| *key == finding.key)
            .flat_map(|(_, names)| names.iter())
            .filter_map(|name| {
                facts?
                    .services
                    .iter()
                    .find(|s| s.name == *name && s.state == crate::screen::State::Bad)
                    .map(|s| format!("{name}: {}", s.says))
            })
            .collect();
        problems.extend(extra.iter().filter(|(key, _)| *key == finding.key).map(|(_, why)| why.clone()));
        if !problems.is_empty() {
            finding.why = Some(format!(
                "works, {}: {}",
                if problems.len() == 1 { "1 problem".to_string() } else { format!("{} problems", problems.len()) },
                problems.join("; ")
            ));
        }
    }
}

pub fn overview(server: &str, system: &System, findings: &[Finding]) -> String {
    let mut text = format!("{server}: {}\n", system.headline());
    for sentence in [system.untested(), system.advice()].into_iter().flatten() {
        text.push_str(&sentence);
        text.push('\n');
    }
    text.push('\n');
    let width = findings.iter().map(|f| f.title.chars().count()).max().unwrap_or(0);
    let columns = crate::talk::width();
    for finding in findings {
        let line = match &finding.why {
            Some(why) => format!("  {:<9} {:<width$}  {why}", finding.state.word(), finding.title),
            None => format!("  {:<9} {}", finding.state.word(), finding.title),
        };
        if line.trim_end().chars().count() <= columns {
            text.push_str(line.trim_end());
            text.push('\n');
            continue;
        }
        // too wide for the terminal: the reason goes under the part, wrapped
        text.push_str(&format!("  {:<9} {}\n", finding.state.word(), finding.title));
        for part in crate::talk::wrap(finding.why.as_deref().unwrap_or_default(), columns.saturating_sub(12).max(16)) {
            text.push_str(&format!("            {part}\n"));
        }
    }
    text
}

/// The commands that install these tools on this system, in order: the lists first where the manager
/// fetches them by themselves, what the repositories need first, then the packages.
pub fn install_commands(host: &dyn Host, system: &System, tools: &[Tool]) -> Vec<Cmd> {
    let Ok(manager) = system.installer(host) else { return Vec::new() };
    let cells: Vec<names::Cell> = tools.iter().filter_map(|tool| names::cell(system, *tool)).collect();
    let unique = |lists: Vec<&[&'static str]>| {
        let mut out: Vec<&str> = Vec::new();
        for name in lists.into_iter().flatten() {
            if !out.contains(name) {
                out.push(name);
            }
        }
        out
    };
    let first = unique(cells.iter().map(|cell| cell.first).collect());
    let packages = unique(cells.iter().map(|cell| cell.packages).collect());
    if packages.is_empty() {
        return Vec::new();
    }
    let mut out: Vec<Cmd> = manager.refresh().into_iter().collect();
    if !first.is_empty() {
        out.push(manager.install(&first));
    }
    // a repository of the tool's own makers, fetched with curl (installed first where it is missing)
    let repos: Vec<names::Repo> = cells.iter().filter_map(|cell| cell.repo).collect();
    if !repos.is_empty() && !has(host, "curl") {
        out.push(manager.install(&["curl"]));
    }
    out.extend(repos.iter().map(names::Repo::fetch));
    out.push(manager.install(&packages));
    out
}

/// What `--json` says about the system: every part, and the whole names table as it reads here.
pub fn json(host: &dyn Host, system: &System, findings: &[Finding]) -> serde_json::Value {
    let lines = |commands: Vec<Cmd>| commands.iter().map(Cmd::line).collect::<Vec<_>>();
    let packages: serde_json::Map<String, serde_json::Value> = Tool::ALL
        .iter()
        .map(|tool| {
            let cell = names::cell(system, *tool).map(|cell| {
                json!({
                    "packages": cell.packages,
                    "first": cell.first,
                    "repo": cell.repo,
                    "installed": has(host, tool.program()),
                    "install": lines(install_commands(host, system, &[*tool])),
                })
            });
            (tool.key().to_string(), cell.unwrap_or(serde_json::Value::Null))
        })
        .collect();
    let wanted: Vec<Tool> = findings.iter().filter(|f| f.in_use).flat_map(|f| f.install.clone()).collect();
    json!({
        "system": system,
        "manager": system.family.map(super::Family::manager),
        "untested": system.untested(),
        "advice": system.advice(),
        "parts": findings,
        "packages": packages,
        "install": lines(install_commands(host, system, &wanted)),
    })
}

/// At a terminal, offer to install what the parts in use are missing (before there is a configuration:
/// the parts the user is about to decide on). The exact commands are shown first. Without a terminal,
/// or with nothing to install, nothing is asked. Returns whether something was installed.
///
/// With `fix` (`moi doctor --fix`), what a part in use lacks is installed without a question, at a
/// terminal or not: it loses nothing and decides nothing the user has not decided by using the part.
pub fn offer(
    host: &dyn Host,
    system: &System,
    findings: &[Finding],
    decided: bool,
    fix: bool,
    out: &mut dyn Write,
) -> bool {
    let wanted: Vec<Tool> = findings.iter().filter(|f| f.in_use || !decided).flat_map(|f| f.install.clone()).collect();
    let commands = install_commands(host, system, &wanted);
    if commands.is_empty() {
        return false;
    }
    let in_use: Vec<Tool> = findings.iter().filter(|f| f.in_use && decided).flat_map(|f| f.install.clone()).collect();
    if fix && !in_use.is_empty() && in_use.len() == wanted.len() {
        let _ = writeln!(out, "\nmoi runs, for the parts you use:");
        return install(host, system, &in_use, commands, "`moi doctor --fix`: the parts you use need them", out);
    }
    let names: Vec<&str> = wanted
        .iter()
        .filter_map(|tool| names::cell(system, *tool))
        .flat_map(|cell| cell.packages.iter().copied())
        .collect();
    if !host.at_terminal() {
        let _ = writeln!(
            out,
            "\nNothing was installed. To install what is missing, run this on this server: moi doctor --fix\n(it runs, as root:)"
        );
        for command in &commands {
            let _ = writeln!(out, "  {}", command.line());
        }
        return false;
    }
    let parts: Vec<&str> =
        findings.iter().filter(|f| (f.in_use || !decided) && !f.install.is_empty()).map(|f| f.title).collect();
    let lines: Vec<String> = commands.iter().map(Cmd::line).collect();
    let question = Question::yes_no(
        format!("Install {}", names.join(" and ")),
        "Install them now?",
        "nothing is installed; these parts say `missing` in `moi doctor` until they are, and `moi doctor --fix` installs them later.",
    )
    .now(format!("{} {} not installed, and {} need{} them.", names.join(", "), if names.len() == 1 { "is" } else { "are" }, parts.join(", "), if parts.len() == 1 { "s" } else { "" }))
    .yes(format!("moi runs, as root: {}", lines.join("; then ")))
    .undo(crate::undo::LISTED);
    if !talk::ask_yes_no(host, &question, true).unwrap_or(false) {
        return false;
    }
    install(host, system, &wanted, commands, "you said yes in `moi doctor`", out)
}

/// Install `tools` for a plan the user agreed to; `Err` names what the package manager said.
pub fn install_for(host: &dyn Host, tools: &[Tool], why: &str) -> Result<(), String> {
    let system = super::detect(host);
    let commands = install_commands(host, &system, tools);
    let mut said = Vec::new();
    if !commands.is_empty() && install(host, &system, tools, commands, why, &mut said) {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&said).to_string();
    Err(said.lines().find(|line| line.contains(" failed: ")).unwrap_or("it could not be installed").to_string())
}

/// Run the package manager's commands for `wanted`, saying each; whether all of them worked.
fn install(
    host: &dyn Host,
    system: &System,
    wanted: &[Tool],
    commands: Vec<Cmd>,
    why: &str,
    out: &mut dyn Write,
) -> bool {
    for command in &commands {
        let _ = writeln!(out, "  {}", command.line());
    }
    let names: Vec<&str> = wanted
        .iter()
        .filter_map(|tool| names::cell(system, *tool))
        .flat_map(|cell| cell.packages.iter().copied())
        .collect();
    let task = crate::ui::current()
        .task(&format!("Installing {}", names.join(", ")))
        .explain("the package manager downloads the packages and what they depend on");
    for command in commands {
        task.say(&command.line());
        let done = host.run(&command.clone().timeout(Duration::from_secs(1800)));
        let failure = match &done {
            Ok(result) if result.success() => continue,
            Ok(result) => result.stderr_str().trim().lines().last().unwrap_or("it failed").to_string(),
            Err(e) => e.to_string(),
        };
        task.end(false, &failure);
        let _ = writeln!(out, "`{}` failed: {failure}", command.line());
        if let Some(hint) = system.manager().and_then(|manager| manager.when_install_fails()) {
            let _ = writeln!(out, "{hint}.");
        }
        return false;
    }
    task.end(true, "");
    let manager = system.manager().map_or("the package manager", |m| m.program());
    talk::changed(
        host,
        Change::new(Place::Server, format!("the packages {}", names.join(", ")), why)
            .before("not installed")
            .after(format!("installed by {manager}"))
            .undo(crate::undo::command(crate::undo::Action::Packages {
                remove: names.iter().map(ToString::to_string).collect(),
            })),
    );
    true
}
