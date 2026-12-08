//! The sections of `moi init` (ARCHITECTURE.md § Init, Sections): what moi proposes for each from
//! what it found, the questions that change it, and the one line that says how it stands. A first
//! run goes through all of them in order; a later run shows the lines and changes the one picked.

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use toml::{Table, Value};

use super::Found;
use super::draft::{Draft, strings, table};
use super::firewall::{self, Seen};
use super::questions::{Answer, Person, Question};
use crate::config::Paths;
use crate::host::Host;

/// What a section's questions returned to the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Flow {
    Next,
    /// `back` at a section's first question: the section before is asked again.
    Back,
    /// The section had nothing to ask and only said how it stands: `back` passes over it.
    Said,
}

/// Everything a section works with.
pub struct Cx<'a> {
    pub host: &'a Arc<dyn Host>,
    pub paths: &'a Paths,
    pub person: Person<'a>,
    pub found: &'a Found,
    pub seen: &'a Seen,
    pub draft: Draft,
    /// Files that go with the configuration: the rules files, hooks. `(path, content, mode)`.
    pub files: Vec<(PathBuf, Vec<u8>, u32)>,
    /// What is off because a question was skipped, in the owner's words.
    pub off: Vec<String>,
    /// Set up as steps of the same run, once the configuration is in place.
    pub ssh: bool,
    pub devbox: bool,
    pub share: bool,
    /// Nothing is tried or stored (`--dry-run`).
    pub dry: bool,
    /// `(3, 8)` while a first run goes through the sections.
    pub step: Option<(usize, usize)>,
    /// A section before this one exists: `back` is an answer to its first question.
    pub back: bool,
    pub out: &'a mut dyn Write,
}

impl std::fmt::Debug for Cx<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Cx").field("draft", &self.draft).finish_non_exhaustive()
    }
}

impl Cx<'_> {
    fn say(&mut self, text: &str) {
        let _ = writeln!(self.out, "{text}");
    }

    /// The section's first question: it carries the step and takes `back`.
    fn first<'q>(&self, question: Question<'q>) -> Question<'q> {
        Question { step: self.step, back: self.back, ..question }
    }

    /// A rules file as it will be: the one being written in this run, else the one on disk.
    fn rules(&self, path: &str) -> String {
        self.files
            .iter()
            .find(|(file, _, _)| file == Path::new(path))
            .map(|(_, content, _)| String::from_utf8_lossy(content).into_owned())
            .or_else(|| self.host.read_to_string(Path::new(path)).ok())
            .unwrap_or_default()
    }

    fn put_file(&mut self, path: &str, content: String, mode: u32) {
        self.files.retain(|(file, _, _)| file != Path::new(path));
        self.files.push((PathBuf::from(path), content.into_bytes(), mode));
    }
}

/// One section.
#[derive(Clone, Copy)]
pub struct Section {
    pub title: &'static str,
    /// Put what moi proposes into the draft, where nothing is set yet.
    pub propose: fn(&mut Cx<'_>),
    /// Ask what only the owner can say.
    pub walk: fn(&mut Cx<'_>) -> Flow,
    /// How it stands, in one line.
    pub line: fn(&Cx<'_>) -> String,
    /// The tables of `moi.toml` whose other settings its "advanced" question offers.
    pub tables: &'static [&'static str],
}

impl std::fmt::Debug for Section {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.title)
    }
}

pub const SECTIONS: [Section; 8] = [
    Section {
        title: "Apps to check",
        propose: propose_checks,
        walk: walk_checks,
        line: line_checks,
        tables: &["checks", "checks.resources", "checks.storage", "checks.services", "checks.edge", "checks.backup"],
    },
    Section { title: "Heal rules", propose: propose_heal, walk: walk_heal, line: line_heal, tables: &[] },
    Section {
        title: "Firewall",
        propose: propose_firewall,
        walk: walk_firewall,
        line: line_firewall,
        tables: &["firewall"],
    },
    Section {
        title: "Backup",
        propose: propose_backup,
        walk: walk_backup,
        line: line_backup,
        tables: &["backup", "backup.offsite", "backup.offsite.keep", "backup.offsite.r2_guard", "data", "restore"],
    },
    Section {
        title: "Monitors",
        propose: propose_monitors,
        walk: walk_monitors,
        line: line_monitors,
        tables: &["monitors", "monitors.kuma"],
    },
    Section { title: "Boot order", propose: propose_boot, walk: walk_boot, line: line_boot, tables: &["boot"] },
    Section {
        title: "From anywhere",
        propose: propose_reach,
        walk: walk_reach,
        line: line_reach,
        tables: &["ssh", "devbox", "context", "context.share"],
    },
    Section {
        title: "This server",
        propose: propose_server,
        walk: walk_server,
        line: line_server,
        tables: &["server", "state", "capture", "audit.placement"],
    },
];

fn plural(count: usize, one: &str) -> String {
    if count == 1 { format!("1 {one}") } else { format!("{count} {one}s") }
}

fn names(tables: &[Table]) -> Vec<String> {
    tables.iter().filter_map(|t| t.get("name").and_then(Value::as_str).map(str::to_string)).collect()
}

// ------------------------------------------------------------------------------------------ checks

fn app_entry(app: &super::App) -> (&'static str, Value) {
    if app.kind == "http" {
        (
            "http",
            table(&[
                ("name", app.name.clone().into()),
                ("target", app.name.clone().into()),
                ("path", app.probe.clone().into()),
            ]),
        )
    } else {
        let mut pairs: Vec<(&str, Value)> = vec![
            ("name", app.name.clone().into()),
            ("container", app.name.clone().into()),
            ("cmd", app.probe.clone().into()),
        ];
        if let Some(expect) = &app.expect {
            pairs.push(("expect", expect.clone().into()));
        }
        ("exec", table(&pairs))
    }
}

/// The apps found that have no check yet.
fn unchecked(cx: &Cx<'_>) -> Vec<super::App> {
    let mut have = names(&cx.draft.tables("checks.services.http"));
    have.extend(names(&cx.draft.tables("checks.services.exec")));
    cx.found.apps.iter().filter(|app| !have.contains(&app.name)).cloned().collect()
}

fn add_apps(draft: &mut Draft, apps: &[super::App]) {
    for kind in ["http", "exec"] {
        let path = format!("checks.services.{kind}");
        let mut list: Vec<Value> = draft.get(&path).and_then(Value::as_array).cloned().unwrap_or_default();
        list.extend(apps.iter().map(app_entry).filter(|(k, _)| *k == kind).map(|(_, entry)| entry));
        draft.set(&path, Value::Array(list));
    }
}

fn propose_checks(cx: &mut Cx<'_>) {
    let first = !cx.draft.has("checks");
    cx.draft.section("checks.resources");
    cx.draft.propose("checks.storage.mounts", strings(&cx.found.mounts));
    if !cx.found.writable.is_empty() {
        cx.draft.propose("checks.storage.writable", strings(&cx.found.writable));
    }
    if !cx.found.disks.is_empty() {
        let disks: Vec<Value> = cx
            .found
            .disks
            .iter()
            .map(|(device, kind)| {
                let mut pairs: Vec<(&str, Value)> =
                    vec![("device", device.clone().into()), ("type", kind.clone().into())];
                match kind.as_str() {
                    "nvme" => pairs.push(("temp_max", 70.into())),
                    "sat" => pairs.push(("temp_max", 55.into())),
                    _ => {}
                }
                table(&pairs)
            })
            .collect();
        cx.draft.propose("checks.storage.disks", Value::Array(disks));
    }
    if cx.found.docker && first {
        cx.draft.section("checks.services");
        let apps = cx.found.apps.clone();
        add_apps(&mut cx.draft, &apps);
    }
    if let Some(proxy) = &cx.found.proxy {
        cx.draft.propose("checks.edge.public_urls", "traefik");
        cx.draft.propose("checks.edge.proxy_container", proxy.clone());
    }
}

/// Run the services check as the draft has it, and return what fails: `name → why`. `only`: one app.
fn try_apps(
    host: &Arc<dyn Host>,
    paths: &Paths,
    from: &Draft,
    only: Option<&str>,
) -> Result<BTreeMap<String, String>, String> {
    let mut draft = Draft::default();
    for key in ["state", "checks.services"] {
        if let Some(value) = from.get(key) {
            draft.set(key, value.clone());
        }
    }
    if let Some(only) = only {
        for kind in ["http", "exec"] {
            let path = format!("checks.services.{kind}");
            let kept: Vec<Value> = draft
                .tables(&path)
                .into_iter()
                .filter(|t| t.get("name").and_then(Value::as_str) == Some(only))
                .map(Value::Table)
                .collect();
            draft.set(&path, Value::Array(kept));
        }
    }
    let loaded = draft.check(host.as_ref(), paths).map_err(|problems| {
        problems.iter().map(|p| format!("{}: {}", p.key, p.message)).collect::<Vec<_>>().join("; ")
    })?;
    let state = crate::state::StateDir::new(loaded.config.state.dir.clone());
    state.ensure(host.as_ref()).map_err(|e| e.to_string())?;
    let db = state.open_db(host.as_ref()).map_err(|e| e.to_string())?;
    let config = Arc::new(loaded.config);
    let Some(check) = crate::checks::enabled(&config).into_iter().find(|c| c.name() == "services") else {
        return Ok(BTreeMap::new());
    };
    let result = crate::checks::run(host, &config, &db, &check, crate::checks::Mode::Dry).map_err(|e| e.to_string())?;
    let mut failing = BTreeMap::new();
    if let Some(list) = result.message.split("Failing: ").nth(1) {
        let mut rest = list.lines().next().unwrap_or_default().trim();
        while !rest.is_empty() {
            let (name, after) = rest.split_once(' ').unwrap_or((rest, ""));
            let (why, after) = match after.strip_prefix('(').and_then(|a| a.split_once(')')) {
                Some((why, after)) => (why.to_string(), after),
                None => (String::new(), after),
            };
            failing.insert(name.to_string(), why);
            rest = after.trim_start();
        }
    }
    // The check takes any answer for a sign of life. An app that turns a stranger away is alive and
    // says nothing about how it is, so here that counts as wanting a key.
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let client = crate::net::Client::new(Arc::clone(host)).with_timeout(std::time::Duration::from_secs(10));
    let network = config.checks.services.network.as_deref();
    for app in config.checks.services.http.iter().filter(|app| app.api_key.is_none()) {
        if failing.contains_key(&app.name) {
            continue;
        }
        let address = if app.target == "localhost" {
            Some("127.0.0.1".to_string())
        } else {
            crate::heal::on_network(&docker, &app.target, network)
        };
        let status = address
            .and_then(|address| client.send("GET", &format!("http://{address}:{}", app.path), &[], None).ok())
            .map(|response| response.status);
        if let Some(status @ (401 | 403)) = status {
            failing.insert(app.name.clone(), format!("HTTP {status}"));
        }
    }
    Ok(failing)
}

/// Change one entry of an app list by name.
fn edit_app(draft: &mut Draft, name: &str, change: impl Fn(&mut Table) -> bool) {
    for kind in ["http", "exec"] {
        let path = format!("checks.services.{kind}");
        let mut list = draft.tables(&path);
        list.retain_mut(|entry| entry.get("name").and_then(Value::as_str) != Some(name) || change(entry));
        draft.set(&path, Value::Array(list.into_iter().map(Value::Table).collect()));
    }
}

fn walk_checks(cx: &mut Cx<'_>) -> Flow {
    let new = unchecked(cx);
    let http = cx.draft.tables("checks.services.http");
    let exec = cx.draft.tables("checks.services.exec");
    let mut about = String::from(
        "moi watches the machine (CPU, memory, disks and their health) without being told how.\nFor each app it asks the app itself whether it is well. This is what it would ask:\n",
    );
    for entry in &http {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
        let _ = writeln!(about, "  {:<24} answers on port and path {}", text("name"), text("path"));
    }
    for entry in &exec {
        let text = |key: &str| entry.get(key).and_then(Value::as_str).unwrap_or_default();
        let _ = writeln!(about, "  {:<24} `{}` works inside it", text("name"), text("cmd"));
    }
    if http.is_empty() && exec.is_empty() {
        about.push_str("  (no container that can be asked was found)\n");
    }
    if !new.is_empty() && (!http.is_empty() || !exec.is_empty()) {
        let _ = writeln!(
            about,
            "New since last time, without a check: {}.",
            new.iter().map(|a| a.name.as_str()).collect::<Vec<_>>().join(", ")
        );
    }
    about.push_str(
        "Type an app's name to change or drop its check, \"add\" for the new ones, or Enter to try them all.",
    );
    if http.is_empty() && exec.is_empty() && new.is_empty() {
        // nothing to choose: said, not asked
        let title =
            cx.step.map_or_else(|| "Apps to check".to_string(), |(at, of)| format!("Step {at} of {of}: Apps to check"));
        cx.say(&format!(
            "\n{title}\n  moi watches the machine (CPU, memory, disks and their health) without being told how.\n  It found no container it could ask whether it is well. Once apps run here, `moi init` proposes a check for each."
        ));
        return Flow::Said;
    }
    loop {
        let question = cx.first(Question {
            title: "Apps to check",
            about: &about,
            skipped: Some("the checks stay as listed"),
            ..Question::default()
        });
        let known: Vec<String> = names(&cx.draft.tables("checks.services.http"))
            .into_iter()
            .chain(names(&cx.draft.tables("checks.services.exec")))
            .collect();
        let answer = cx.person.ask(&question, &mut |value| {
            if value == "add" || known.iter().any(|name| name == value) {
                Ok(value.to_string())
            } else {
                Err(format!("\"{value}\" is not one of the apps above, and not \"add\""))
            }
        });
        match answer {
            Answer::Back => return Flow::Back,
            Answer::Given(word) if word == "add" => add_apps(&mut cx.draft, &new),
            Answer::Given(name) => change_app(cx, &name),
            _ => break,
        }
        cx.step = None;
        cx.back = false;
        about = "Another app's name, or Enter to try them all.".to_string();
    }
    if cx.dry || !cx.found.docker {
        return Flow::Next;
    }
    // try them, and put right what can be put right by answering
    let task = crate::ui::current().task("Asking every app how it is");
    let failing = try_apps(cx.host, cx.paths, &cx.draft, None);
    task.done(None);
    match failing {
        Err(why) => cx.say(&format!("The apps could not be asked now ({why}); the checks are kept as listed.")),
        Ok(failing) => {
            let known: Vec<String> = names(&cx.draft.tables("checks.services.http"));
            let (mine, others): (Vec<_>, Vec<_>) = failing.into_iter().partition(|(name, _)| known.contains(name));
            if mine.is_empty() {
                cx.say("Every app answers.");
            }
            for (name, why) in mine {
                // an app that refuses a stranger wants a key; so does one whose key no longer works
                if ["API key", "HTTP 401", "HTTP 403"].iter().any(|sign| why.contains(sign)) {
                    api_key(cx, &name, &why);
                } else {
                    cx.say(&format!("{name} does not answer well ({why})."));
                    change_app(cx, &name);
                }
            }
            if !others.is_empty() {
                let list: Vec<String> = others.iter().map(|(name, why)| format!("{name} ({why})")).collect();
                cx.say(&format!("Failing now, which the check will report: {}.", list.join(", ")));
            }
        }
    }
    Flow::Next
}

/// The app wants a key: ask for it, try it, keep it as a secret.
fn api_key(cx: &mut Cx<'_>, name: &str, why: &str) {
    let secret = format!("{}_api_key", name.replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
    let about = format!(
        "{name} answers {why}: it wants an API key before it says how it is.\nIt is in the app's own settings page, usually under Settings → General → API key.\nmoi keeps it in secrets.toml, readable by root only, and sends it as the X-Api-Key header."
    );
    let skipped = format!("{name} is checked only for running, not for being well");
    let question =
        Question { title: "API key", about: &about, skipped: Some(&skipped), secret: true, ..Question::default() };
    let (host, paths) = (Arc::clone(cx.host), cx.paths.clone());
    let reference = format!("secret:{secret}");
    let mut tried = cx.draft.clone();
    edit_app(&mut tried, name, |entry| {
        entry.insert("api_key".to_string(), reference.clone().into());
        true
    });
    let answer = cx.person.ask(&question, &mut |value| {
        crate::secret::set(host.as_ref(), &paths, &secret, value).map_err(|e| e.to_string())?;
        match try_apps(&host, &paths, &tried, Some(name)) {
            Ok(failing) => match failing.get(name) {
                Some(why) => Err(format!("{name} still says {why}")),
                None => Ok(String::new()),
            },
            Err(why) => Err(why),
        }
    });
    if matches!(answer, Answer::Given(_)) {
        cx.draft = tried;
        cx.say(&format!("{name} answers with the key."));
    } else {
        let _ = crate::secret::unset(cx.host.as_ref(), cx.paths, &secret);
        edit_app(&mut cx.draft, name, |_| false);
        cx.off.push(skipped);
    }
}

/// Change the port and path an app is asked on, or drop its check.
fn change_app(cx: &mut Cx<'_>, name: &str) {
    let about = format!(
        "Where does {name} say it is well? Type the port and path inside the container, like 8080/health,\nor \"drop\" to leave it without a check of its own (moi still reports when the container stops)."
    );
    let question =
        Question { title: "Check", about: &about, skipped: Some("the check stays as it is"), ..Question::default() };
    let answer = cx.person.ask(&question, &mut |value| {
        let port = value.split('/').next().unwrap_or_default();
        if value == "drop" || (port.parse::<u16>().is_ok() && value.contains('/')) {
            Ok(value.to_string())
        } else {
            Err(format!("\"{value}\" is not a port and a path like 8080/health, and not \"drop\""))
        }
    });
    if let Answer::Given(value) = answer {
        edit_app(&mut cx.draft, name, |entry| {
            if value == "drop" {
                return false;
            }
            if entry.contains_key("path") {
                entry.insert("path".to_string(), value.clone().into());
            }
            true
        });
    }
}

fn line_checks(cx: &Cx<'_>) -> String {
    let apps = cx.draft.tables("checks.services.http").len() + cx.draft.tables("checks.services.exec").len();
    let mut parts = vec!["CPU, memory and disks".to_string(), plural(apps, "app")];
    if cx.draft.str("checks.edge.public_urls") == Some("traefik") {
        parts.push("every site Traefik serves".to_string());
    }
    parts.join(", ")
}

// -------------------------------------------------------------------------------------------- heal

fn heal_rules(draft: &Draft) -> Vec<Table> {
    draft.tables("heal")
}

fn propose_heal(cx: &mut Cx<'_>) {
    if cx.draft.has("heal") {
        return;
    }
    // containers that live in another's network lose it when that one restarts: Docker's own rule
    let mut by_parent: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for (container, parent) in &cx.found.in_netns {
        by_parent.entry(parent).or_default().push(container);
    }
    let rules: Vec<Value> = by_parent
        .into_iter()
        .map(|(parent, children)| {
            table(&[
                ("name", format!("{parent}-network").into()),
                (
                    "when",
                    table(&[("docker_event", table(&[("container", parent.into()), ("action", "start".into())]))]),
                ),
                ("action", table(&[("restart", strings(&children))])),
                ("report", format!("[{parent} restarted: {} restarted after it]", children.join(", ")).into()),
            ])
        })
        .collect();
    if !rules.is_empty() {
        cx.draft.set("heal", Value::Array(rules));
    }
}

fn describe_rule(rule: &Table) -> String {
    let name = rule.get("name").and_then(Value::as_str).unwrap_or("?");
    let list = |value: Option<&Value>| match value {
        Some(Value::Array(items)) => items.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(", "),
        Some(other) => other.as_str().map_or_else(|| other.to_string(), str::to_string),
        None => String::new(),
    };
    let empty = Table::new();
    let when = rule.get("when").and_then(Value::as_table).unwrap_or(&empty);
    let action = rule.get("action").and_then(Value::as_table).unwrap_or(&empty);
    let inner = |table: &Table, key: &str, field: &str| list(table.get(key).and_then(|v| v.get(field)));
    let when = if when.contains_key("docker_event") {
        format!(
            "{} gets the Docker event \"{}\"",
            inner(when, "docker_event", "container"),
            inner(when, "docker_event", "action")
        )
    } else if when.contains_key("path_changed") {
        format!("{} changes", list(when.get("path_changed")))
    } else {
        format!("{} fails its check", list(when.get("failing")))
    };
    let does = if action.contains_key("restart") {
        let then = action.get("then_restart").map(|v| format!(", then {}", list(Some(v)))).unwrap_or_default();
        format!("restart {}{then}", list(action.get("restart")))
    } else if action.contains_key("network_connect") {
        format!(
            "connect {} to the network {}",
            inner(action, "network_connect", "container"),
            inner(action, "network_connect", "network")
        )
    } else if action.contains_key("compose_up") {
        format!("docker compose up in {}", list(action.get("compose_up")))
    } else {
        format!("run {}", list(action.get("run")))
    };
    format!("{name}: when {when}, {does}")
}

/// Build one rule by choosing: when this happens, do this.
fn build_rule(cx: &mut Cx<'_>) -> Option<Value> {
    let person = cx.person;
    let text = |title: &str, about: &str| match person.text(&Question { title, about, ..Question::default() }) {
        Answer::Given(value) => Some(value),
        _ => None,
    };
    let words = |value: &str| -> Vec<String> {
        value.split([' ', ',']).filter(|w| !w.is_empty()).map(str::to_string).collect()
    };
    let ask = person.setup();
    let when = super::questions::choose(
        &ask,
        "\nWhen should moi act?\n  start    a container starts (or \"die\", \"stop\": any Docker event)\n  file     a file changes\n  failing  apps fail their check\n  Which one, or Enter to add no rule? ",
        &["start", "file", "failing"],
    )?;
    let when = match when {
        0 => {
            let container = text("Container", "The container whose event starts the rule.")?;
            let action = text("Event", "The Docker event: start, die, stop, restart, health_status.")?;
            table(&[("docker_event", table(&[("container", container.into()), ("action", action.into())]))])
        }
        1 => table(&[("path_changed", text("File", "The full path of the file to watch.")?.into())]),
        _ => table(&[(
            "failing",
            strings(&words(&text(
                "Apps",
                "The names of the app checks, separated by spaces: the rule runs when any of them fails.",
            )?)),
        )]),
    };
    let ask = person.setup();
    let action = super::questions::choose(
        &ask,
        "\nWhat should moi do then?\n  restart  restart containers\n  connect  connect a container to a Docker network\n  compose  run docker compose up in a directory\n  run      run a script of yours\n  Which one? ",
        &["restart", "connect", "compose", "run"],
    )?;
    let name = text("Name", "A short name for the rule, as it will show in messages: vpn-stack.")?;
    let action = match action {
        0 => {
            let first = words(&text("Restart", "The containers to restart, separated by spaces.")?);
            let mut pairs: Vec<(&str, Value)> = vec![("restart", strings(&first))];
            let then = cx.person.text(&Question {
                title: "Then restart",
                about: "Containers to restart after the first is healthy again, separated by spaces.",
                skipped: Some("nothing else is restarted"),
                ..Question::default()
            });
            if let Answer::Given(then) = then {
                pairs.push((
                    "wait_healthy",
                    table(&[
                        ("container", first.first().cloned().unwrap_or_default().into()),
                        ("timeout", "2m".into()),
                    ]),
                ));
                pairs.push(("then_restart", strings(&words(&then))));
            }
            table(&pairs)
        }
        1 => {
            let container = text("Container", "The container to connect.")?;
            let network = text("Network", "The Docker network to connect it to.")?;
            table(&[("network_connect", table(&[("container", container.into()), ("network", network.into())]))])
        }
        2 => table(&[("compose_up", text("Directory", "The directory of the compose project.")?.into())]),
        _ => {
            let host = Arc::clone(cx.host);
            let answer = cx.person.ask(
                &Question {
                    title: "Script",
                    about: "The full path of the script. moi copies it to /etc/moi/hooks and runs the copy, so the\noriginal can go. It runs as root; what it prints can become the message.",
                    ..Question::default()
                },
                &mut |value| {
                    if host.metadata(Path::new(value)).is_ok_and(|m| m.kind == crate::host::FileKind::File) {
                        Ok(value.to_string())
                    } else {
                        Err(format!("there is no file at {value}"))
                    }
                },
            );
            let Answer::Given(script) = answer else { return None };
            let hook = format!("/etc/moi/hooks/{}", Path::new(&script).file_name()?.to_string_lossy());
            let content = cx.host.read(Path::new(&script)).ok()?;
            cx.files.push((PathBuf::from(&hook), content, 0o700));
            table(&[("run", hook.into())])
        }
    };
    let mut rule = vec![("name", Value::from(name)), ("when", when), ("action", action)];
    if cx.person.yes_to("Wait between two runs of this rule (30 minutes), so that it cannot loop? [Y/n] ", true) {
        rule.push(("cooldown", "30m".into()));
    }
    Some(table(&rule))
}

fn walk_heal(cx: &mut Cx<'_>) -> Flow {
    loop {
        let rules = heal_rules(&cx.draft);
        let mut about = String::from(
            "A heal rule is something moi repairs by itself and tells you about: when this happens, do that.\nmoi proposes only what follows from Docker itself.\n",
        );
        if rules.is_empty() {
            about.push_str("There is no rule now.\n");
        }
        for (index, rule) in rules.iter().enumerate() {
            let _ = writeln!(about, "  {}. {}", index + 1, describe_rule(rule));
        }
        about.push_str("Type \"add\" to build another, or a rule's number to take it out.");
        let count = rules.len();
        let question = cx.first(Question {
            title: "Heal rules",
            about: &about,
            skipped: Some("the rules stay as listed"),
            ..Question::default()
        });
        let answer = cx.person.ask(&question, &mut |value| {
            if value == "add" || value.parse::<usize>().is_ok_and(|n| n >= 1 && n <= count) {
                Ok(value.to_string())
            } else {
                Err(format!("\"{value}\" is not \"add\" and not the number of a rule"))
            }
        });
        cx.step = None;
        match answer {
            Answer::Back => return Flow::Back,
            Answer::Given(word) if word == "add" => {
                if let Some(rule) = build_rule(cx) {
                    let mut tried = cx.draft.clone();
                    let mut all: Vec<Value> = heal_rules(&tried).into_iter().map(Value::Table).collect();
                    all.push(rule);
                    tried.set("heal", Value::Array(all));
                    match tried.check(cx.host.as_ref(), cx.paths) {
                        Err(problems) if problems.iter().any(|p| p.key.starts_with("heal")) => {
                            for problem in problems.iter().filter(|p| p.key.starts_with("heal")) {
                                cx.say(&format!("  That rule does not work: {}: {}", problem.key, problem.message));
                            }
                        }
                        _ => cx.draft = tried,
                    }
                }
            }
            Answer::Given(number) => {
                let index = number.parse::<usize>().unwrap_or(1) - 1;
                cx.draft.remove(&format!("heal[{index}]"));
            }
            _ => return Flow::Next,
        }
        cx.back = false;
    }
}

fn line_heal(cx: &Cx<'_>) -> String {
    let rules = names(&heal_rules(&cx.draft));
    if rules.is_empty() { "none".to_string() } else { rules.join(", ") }
}

// ---------------------------------------------------------------------------------------- firewall

const RULES4: &str = "/etc/moi/firewall/rules4.txt";
const RULES6: &str = "/etc/moi/firewall/rules6.txt";

fn propose_firewall(cx: &mut Cx<'_>) {
    if cx.draft.has("firewall") {
        return;
    }
    let Some(proposal) = firewall::propose(cx.seen, &[]) else { return };
    cx.draft.set("firewall.manage", true);
    cx.draft.set("firewall.chains", strings(&proposal.chains));
    cx.put_file(RULES4, proposal.v4, 0o644);
    cx.put_file(RULES6, proposal.v6, 0o644);
}

fn open_table(cx: &Cx<'_>) -> String {
    let rules = cx.rules(RULES4);
    let mut text = String::new();
    for open in firewall::open_ports(&rules, cx.seen) {
        let _ = writeln!(
            text,
            "  {:<9} open to {:<18} {}",
            format!("{}/{}", open.port, open.proto),
            open.from,
            open.uses.map_or_else(|| "nothing listens there now".to_string(), |uses| format!("used by {uses}"))
        );
    }
    let others = firewall::other_rules(&rules);
    if !others.is_empty() {
        let _ = writeln!(text, "  and {} not about one port, kept exactly as written:", plural(others.len(), "rule"));
        for rule in others {
            let _ = writeln!(text, "    {rule}");
        }
    }
    text
}

fn walk_firewall(cx: &mut Cx<'_>) -> Flow {
    if cx.seen.v4.is_none() {
        let title = cx.step.map_or_else(|| "Firewall".to_string(), |(at, of)| format!("Step {at} of {of}: Firewall"));
        cx.say(&format!("\n{title}\n  This server has no iptables, so moi manages no firewall here."));
        let off = "the firewall is not managed (no iptables on this server)".to_string();
        if !cx.off.contains(&off) {
            cx.off.push(off);
        }
        return Flow::Said;
    }
    let fresh = !cx.host.exists(Path::new(RULES4)) && cx.files.iter().any(|(file, _, _)| file == Path::new(RULES4));
    let kept = firewall::propose(cx.seen, &[]).is_some_and(|p| p.kept);
    if fresh && !kept {
        // the baseline: every other port that listens for the world is a question
        let mut also: Vec<(String, u16)> = Vec::new();
        let unsettled = firewall::unsettled(cx.seen);
        if !unsettled.is_empty() {
            let title =
                cx.step.map_or_else(|| "Firewall".to_string(), |(at, of)| format!("Step {at} of {of}: Firewall"));
            cx.say(&format!(
                "\n{title}\n  This server has no firewall rules of its own, so moi proposes a small set, shown next.\n  First, what listens here for anyone who asks:"
            ));
            cx.step = None;
        }
        for listener in unsettled {
            let question = format!(
                "  {} listens on port {}/{}. Keep it reachable from the internet? [y/N] ",
                listener.process, listener.port, listener.proto
            );
            if cx.person.yes_to(&question, false) {
                also.push((listener.proto.clone(), listener.port));
            }
        }
        if let Some(proposal) = firewall::propose(cx.seen, &also) {
            cx.put_file(RULES4, proposal.v4, 0o644);
            cx.put_file(RULES6, proposal.v6, 0o644);
        }
    }
    loop {
        let mut about = String::from(if fresh && kept {
            "This server has firewall rules. moi takes them as they are, rule for rule, and applies them at every boot.\n"
        } else if fresh {
            "moi proposes a small set of rules for a server that had none: loopback, answers to what the server\nasked, ping, SSH, your local network, containers and VMs to the host, and the web ports if served.\nEverything else from outside is dropped.\n"
        } else {
            "moi applies these rules at every boot.\n"
        });
        about.push_str(&open_table(cx));
        about.push_str("Type \"open 8080\", \"open 51820/udp\", \"open 9000 from 192.168.1.0/24\" or \"close 8080\".\nNothing changes now: the rules are applied at the end, and taken back by themselves if they lock you out.");
        let question = cx.first(Question {
            title: "Firewall",
            about: &about,
            skipped: Some("the rules stay as shown"),
            ..Question::default()
        });
        let parse = |value: &str| -> Result<(bool, String, u16, Option<String>), String> {
            let words: Vec<&str> = value.split_whitespace().collect();
            let wrong = || {
                format!(
                    "\"{value}\" is not \"open <port>\", \"open <port>/udp\", \"open <port> from <network>\" or \"close <port>\""
                )
            };
            let (Some(verb), Some(port)) = (words.first(), words.get(1)) else { return Err(wrong()) };
            let (port, proto) = port.split_once('/').unwrap_or((port, "tcp"));
            let port: u16 = port.parse().map_err(|_| wrong())?;
            let from = match (words.get(2), words.get(3)) {
                (Some(&"from"), Some(network)) => Some((*network).to_string()),
                (None, _) => None,
                _ => return Err(wrong()),
            };
            match (*verb, proto) {
                ("open" | "close", "tcp" | "udp") => Ok((*verb == "open", proto.to_string(), port, from)),
                _ => Err(wrong()),
            }
        };
        let ssh = cx.seen.ssh_port;
        let answer = cx.person.ask(&question, &mut |value| {
            let (open, proto, port, _) = parse(value)?;
            if !open && proto == "tcp" && port == ssh {
                return Err(format!("{port} is the port SSH listens on: closing it would lock you out"));
            }
            Ok(value.to_string())
        });
        cx.step = None;
        match answer {
            Answer::Back => return Flow::Back,
            Answer::Given(value) => {
                if let Ok((open, proto, port, from)) = parse(&value) {
                    for path in [RULES4, RULES6] {
                        // a source network is an IPv4 one: the IPv6 file is left alone for it
                        if path == RULES6 && from.is_some() {
                            continue;
                        }
                        let mut rules = cx.rules(path);
                        if open {
                            firewall::open(&mut rules, &proto, port, from.as_deref());
                        } else {
                            firewall::close(&mut rules, &proto, port);
                        }
                        cx.put_file(path, rules, 0o644);
                    }
                }
            }
            _ => return Flow::Next,
        }
        cx.back = false;
    }
}

fn line_firewall(cx: &Cx<'_>) -> String {
    if cx.draft.get("firewall.manage").and_then(Value::as_bool) != Some(true) {
        return "not managed".to_string();
    }
    let open: Vec<String> =
        firewall::open_ports(&cx.rules(RULES4), cx.seen).iter().map(|o| format!("{}/{}", o.port, o.proto)).collect();
    format!("open: {}", if open.is_empty() { "what its rules say".to_string() } else { open.join(", ") })
}

// ------------------------------------------------------------------------------------------ backup

fn propose_backup(cx: &mut Cx<'_>) {
    if !cx.found.fungible.is_empty() {
        cx.draft.propose("data.fungible", strings(&cx.found.fungible));
    }
    if cx.found.devbox
        && cx.found.fungible.iter().any(|p| p == "/var/lib/incus")
        && !cx.draft.has("data.fungible_reason")
    {
        cx.draft
            .set("data.fungible_reason", table(&[("/var/lib/incus", "devbox VM, rebuilt by `moi devbox up`".into())]));
    }
    if cx.draft.has("backup") {
        return;
    }
    let local = cx
        .found
        .writable
        .first()
        .or_else(|| cx.found.data_roots.iter().find(|root| !["/opt", "/srv", "/home"].contains(&root.as_str())));
    cx.draft.set(
        "backup.local_dir",
        local.map_or_else(|| "/var/backups/moi".to_string(), |root| format!("{root}/backups")),
    );
    let mut paths = cx.found.backup_paths.clone();
    paths.push("/etc/moi".to_string());
    cx.draft.set("backup.paths", strings(&paths));
}

/// Add to or take from a list of paths by answering `+ /path` and `- /path`.
fn edit_paths(cx: &mut Cx<'_>, key: &str, title: &str, about: &str) {
    loop {
        let now = cx.draft.list(key);
        let mut text = format!("{about}\n");
        for path in &now {
            let _ = writeln!(text, "  {path}");
        }
        text.push_str("Type \"+ /a/path\" to add one, \"- /a/path\" to take one out.");
        let host = Arc::clone(cx.host);
        let answer = cx.person.ask(
            &Question { title, about: &text, skipped: Some("the list stays as shown"), ..Question::default() },
            &mut |value| match value.split_once(' ') {
                Some(("+", path)) if host.exists(Path::new(path.trim())) => Ok(value.to_string()),
                Some(("+", path)) => Err(format!("there is nothing at {}", path.trim())),
                Some(("-", path)) if now.iter().any(|p| p == path.trim()) => Ok(value.to_string()),
                Some(("-", path)) => Err(format!("{} is not in the list", path.trim())),
                _ => Err(format!("\"{value}\" is not \"+ /a/path\" or \"- /a/path\"")),
            },
        );
        let Answer::Given(value) = answer else { return };
        let mut list = cx.draft.list(key);
        match value.split_once(' ') {
            Some(("+", path)) => list.push(path.trim().to_string()),
            Some((_, path)) => list.retain(|p| p != path.trim()),
            None => {}
        }
        cx.draft.set(key, strings(&list));
    }
}

fn walk_backup(cx: &mut Cx<'_>) -> Flow {
    let off = cx.draft.get("backup.enabled").and_then(Value::as_bool) == Some(false);
    let local = if off {
        "off".to_string()
    } else {
        cx.draft.str("backup.local_dir").unwrap_or("/var/backups/moi").to_string()
    };
    let question = cx.first(Question {
        title: "Backup",
        about: "Every night moi dumps the databases it finds and archives the directories that make this server\nwhat it is, so that `moi restore` can rebuild it on a new machine. Where should the archives be kept?\nA directory on another disk than the system's is best. \"off\" means no backups: moi then has no copy of\nanything, and removes nothing that holds data.",
        current: Some(&local),
        ..Question::default()
    });
    let host = Arc::clone(cx.host);
    let answer = cx.person.ask(&question, &mut |value| {
        if value == "off" {
            return Ok(value.to_string());
        }
        if !value.starts_with('/') {
            return Err(format!("\"{value}\" is not a full path (it starts with /), and not \"off\""));
        }
        let parent = Path::new(value).parent().unwrap_or(Path::new("/"));
        if host.exists(Path::new(value)) || host.exists(parent) {
            Ok(value.to_string())
        } else {
            Err(format!("{} does not exist, so {value} cannot be made in it", parent.display()))
        }
    });
    cx.step = None;
    match answer {
        Answer::Back => return Flow::Back,
        Answer::Given(dir) if dir == "off" => cx.draft.set("backup.enabled", false),
        Answer::Given(dir) => {
            cx.draft.remove("backup.enabled");
            cx.draft.set("backup.local_dir", dir);
        }
        _ => {}
    }
    if cx.draft.get("backup.enabled").and_then(Value::as_bool) == Some(false) {
        cx.off.push("no backups: there is no copy of anything on this server".to_string());
        return Flow::Next;
    }
    let when = cx.draft.str("backup.schedule").unwrap_or("03:30").to_string();
    let answer = cx.person.ask(
        &Question {
            title: "When",
            about: "The time of day the backup runs, in the server's own time zone.",
            current: Some(&when),
            ..Question::default()
        },
        &mut |value| match value.split_once(':').map(|(h, m)| (h.parse::<u8>(), m.parse::<u8>())) {
            Some((Ok(hour), Ok(minute))) if hour < 24 && minute < 60 => Ok(format!("{hour:02}:{minute:02}")),
            _ => Err(format!("\"{value}\" is not a time of day like 03:30")),
        },
    );
    if let Answer::Given(time) = answer {
        cx.draft.set("backup.schedule", time);
    }
    edit_paths(
        cx,
        "backup.paths",
        "What is backed up",
        "These directories are archived (databases are dumped besides, whatever is listed here):",
    );
    edit_paths(
        cx,
        "data.fungible",
        "What is replaceable",
        "These hold what could be downloaded or built again (media, downloads, a VM's disk): they are never\nbacked up, and never reported as unprotected.",
    );
    offsite(cx);
    Flow::Next
}

/// The off-site copy: a restic repository of the owner's, used as it is when it exists.
fn offsite(cx: &mut Cx<'_>) {
    if cx.draft.has("backup.offsite.repository") {
        if !cx.person.yes_to("\nThe off-site copy is set up. Change where it goes? [y/N] ", false) {
            return;
        }
    }
    let (host, paths) = (Arc::clone(cx.host), cx.paths.clone());
    let repository = cx.person.text(&Question {
        title: "Off-site copy",
        about: "A second copy of every backup somewhere else, encrypted, with restic. Type the repository as restic\nwrites it: s3:https://<account>.r2.cloudflarestorage.com/<bucket> for Cloudflare R2 or any S3,\nb2:<bucket>:<path> for Backblaze, sftp:user@host:/path for another machine.\nOne that exists already is used as it is and never initialised over.",
        skipped: Some("there is no copy of the backups outside this server"),
        ..Question::default()
    });
    let Answer::Given(repository) = repository else {
        if !cx.draft.has("backup.offsite.repository") {
            cx.off.push(
                "no off-site copy of the backups: a fire or a theft takes the backups with the server".to_string(),
            );
        }
        return;
    };
    if cx.dry {
        return;
    }
    let mut env: Vec<(String, String)> = Vec::new();
    if repository.starts_with("s3:") || repository.starts_with("b2:") {
        let (id, key) = if repository.starts_with("s3:") {
            ("AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY")
        } else {
            ("B2_ACCOUNT_ID", "B2_ACCOUNT_KEY")
        };
        for (name, about) in [
            (
                id,
                "The access key ID of a key that may read and write that bucket. For R2: dashboard → R2 → Manage API\nTokens → Create API token, permission \"Object Read & Write\", limited to the bucket.",
            ),
            (key, "The secret access key that was shown with it, once."),
        ] {
            let answer = cx.person.text(&Question { title: name, about, secret: true, ..Question::default() });
            let Answer::Given(value) = answer else { return };
            env.push((name.to_string(), value));
        }
    }
    let mut tried = env.clone();
    tried.push(("RESTIC_REPOSITORY".to_string(), repository.clone()));
    let exists = std::cell::Cell::new(false);
    let password = cx.person.ask(
        &Question {
            title: "Repository password",
            about: "The password that encrypts the repository. For an existing repository: its password.\nFor a new one: choose a long one and keep a copy somewhere that is not this server, because\nwithout it the backup cannot be read by anyone.",
            secret: true,
            ..Question::default()
        },
        &mut |value| {
            let mut env = tried.clone();
            env.push(("RESTIC_PASSWORD".to_string(), value.to_string()));
            let restic = crate::backup::offsite::Restic::with_env(&host, env);
            match restic.run(&["cat", "config"], Some(std::time::Duration::from_secs(60))) {
                Ok(out) if out.status == 0 => {
                    exists.set(true);
                    Ok(value.to_string())
                }
                Ok(out) if out.stderr_str().contains("wrong password") => {
                    Err("the repository is there, and this is not its password".to_string())
                }
                Ok(out) if out.stderr_str().contains("Is there a repository") || out.stderr_str().contains("does not exist") => {
                    Ok(value.to_string())
                }
                Ok(out) => Err(format!("restic cannot reach it: {}", out.stderr_str().trim().lines().last().unwrap_or("no reason given"))),
                Err(e) => Err(format!("restic could not be run ({e}): it has to be installed for the off-site copy")),
            }
        },
    );
    let Answer::Given(password) = password else { return };
    if exists.get() {
        cx.say("That repository exists: moi uses it as it is.");
    } else {
        if !cx.person.yes_to("There is no repository there yet. Make it now? [Y/n] ", true) {
            return;
        }
        let mut env = tried.clone();
        env.push(("RESTIC_PASSWORD".to_string(), password.clone()));
        let made = crate::backup::offsite::Restic::with_env(&host, env).run(&["init"], None);
        if !made.is_ok_and(|out| out.status == 0) {
            cx.say("restic could not make the repository there; the off-site copy stays off.");
            return;
        }
    }
    let store = |name: &str, value: &str| crate::secret::set(host.as_ref(), &paths, name, value).is_ok();
    if !store("offsite_repository", &repository) || !store("offsite_password", &password) {
        cx.say("The secrets could not be stored; the off-site copy stays off.");
        return;
    }
    cx.draft.set("backup.offsite.repository", "secret:offsite_repository");
    cx.draft.set("backup.offsite.password", "secret:offsite_password");
    for (name, value) in env {
        let secret = format!("offsite_{}", name.to_lowercase());
        if store(&secret, &value) {
            cx.draft.set(&format!("backup.offsite.env.{name}"), format!("secret:{secret}"));
        }
    }
}

fn line_backup(cx: &Cx<'_>) -> String {
    if !cx.draft.has("backup") || cx.draft.get("backup.enabled").and_then(Value::as_bool) == Some(false) {
        return "off".to_string();
    }
    format!(
        "{} to {}, {}, off-site {}",
        cx.draft.str("backup.schedule").unwrap_or("03:30"),
        cx.draft.str("backup.local_dir").unwrap_or("?"),
        plural(cx.draft.list("backup.paths").len(), "path"),
        if cx.draft.has("backup.offsite.repository") { "on" } else { "off" }
    )
}

// ---------------------------------------------------------------------------------------- monitors

fn propose_monitors(cx: &mut Cx<'_>) {
    if let Some(url) = &cx.found.kuma_url {
        cx.draft.propose("monitors.kuma.url", url.clone());
    }
}

fn walk_monitors(cx: &mut Cx<'_>) -> Flow {
    let now = cx.draft.str("monitors.kuma.url").map(str::to_string);
    let question = cx.first(Question {
        title: "Monitors",
        about: "moi reports every check to Uptime Kuma, which is what tells your phone. It makes the monitors itself\nand keeps them as they should be. Where is your Uptime Kuma? Its address as this server reaches it,\nlike http://127.0.0.1:3001.",
        current: now.as_deref(),
        skipped: Some("moi runs its checks and nobody is told when one fails"),
        ..Question::default()
    });
    let host = Arc::clone(cx.host);
    let answer = cx.person.ask(&question, &mut |value| {
        if !value.starts_with("http://") && !value.starts_with("https://") {
            return Err(format!("\"{value}\" is not an address: it starts with http:// or https://"));
        }
        crate::monitors::kuma::Kuma::connect(&host, value).map(|_| value.trim_end_matches('/').to_string())
    });
    cx.step = None;
    match answer {
        Answer::Back => return Flow::Back,
        Answer::Given(url) => cx.draft.set("monitors.kuma.url", url),
        Answer::Kept => {}
        _ => {
            cx.off.push("no monitors: nobody is told when a check fails".to_string());
            return Flow::Next;
        }
    }
    let Some(url) = cx.draft.str("monitors.kuma.url").map(str::to_string) else { return Flow::Next };
    if cx.dry {
        return Flow::Next;
    }
    if cx.draft.has("monitors.kuma.username")
        && !cx.person.yes_to("moi has a login for Uptime Kuma. Change it? [y/N] ", false)
    {
        return Flow::Next;
    }
    let user = cx.person.text(&Question {
        title: "Uptime Kuma login",
        about: "The user name you sign in to Uptime Kuma's page with. moi signs in by itself, so it must be a user\nwithout two-factor sign-in.",
        skipped: Some("moi cannot make or change monitors, only report to the ones that exist"),
        ..Question::default()
    });
    let Answer::Given(user) = user else {
        cx.off.push("moi cannot make monitors in Uptime Kuma (no login)".to_string());
        return Flow::Next;
    };
    let name = user.clone();
    let password = cx.person.ask(
        &Question {
            title: "Password",
            about: "That user's password. It is tried now and kept in secrets.toml.",
            secret: true,
            ..Question::default()
        },
        &mut |value| {
            crate::monitors::kuma::Kuma::connect(&host, &url).and_then(|mut kuma| kuma.login(&name, value))?;
            Ok(value.to_string())
        },
    );
    if let Answer::Given(password) = password
        && crate::secret::set(cx.host.as_ref(), cx.paths, "kuma_password", &password).is_ok()
    {
        cx.draft.set("monitors.kuma.username", user);
        cx.draft.set("monitors.kuma.password", "secret:kuma_password");
    } else {
        cx.off.push("moi cannot make monitors in Uptime Kuma (no login)".to_string());
    }
    Flow::Next
}

fn line_monitors(cx: &Cx<'_>) -> String {
    match cx.draft.str("monitors.kuma.url") {
        None => "off".to_string(),
        Some(url) => format!(
            "Uptime Kuma at {url}, {}",
            if cx.draft.has("monitors.kuma.username") { "with a login" } else { "without a login" }
        ),
    }
}

// -------------------------------------------------------------------------------------------- boot

fn propose_boot(cx: &mut Cx<'_>) {
    if cx.draft.has("boot") || cx.found.stacks.is_empty() {
        return;
    }
    cx.draft.set("boot.compose_up", strings(&cx.found.stacks));
    let mounts: Vec<&String> = cx
        .found
        .mounts
        .iter()
        .filter(|mount| {
            *mount != "/"
                && cx.found.backup_paths.iter().chain(&cx.found.fungible).any(|p| crate::backup::under(p, mount))
        })
        .collect();
    if !mounts.is_empty() {
        cx.draft.set("boot.wait_for_mounts", strings(&mounts));
    }
}

fn walk_boot(cx: &mut Cx<'_>) -> Flow {
    let now = cx.draft.list("boot.compose_up");
    let mut about = String::from(
        "After a boot moi applies the firewall, waits for the data disks, starts the compose projects in this\norder, and a few minutes later checks that everything that ran before is running again.\n",
    );
    for (index, dir) in now.iter().enumerate() {
        let _ = writeln!(about, "  {}. {dir}", index + 1);
    }
    if now.is_empty() {
        about.push_str("  (no compose project runs here: Docker starts its own containers)\n");
    }
    about.push_str("To change the order, type the numbers in the order to start them, like 2 1 3.");
    let count = now.len();
    let question = cx.first(Question {
        title: "Boot order",
        about: &about,
        skipped: Some("the order stays as shown"),
        ..Question::default()
    });
    let answer = cx.person.ask(&question, &mut |value| {
        let order: Vec<usize> = value.split_whitespace().filter_map(|n| n.parse().ok()).collect();
        let mut sorted = order.clone();
        sorted.sort_unstable();
        if sorted == (1..=count).collect::<Vec<_>>() {
            Ok(value.to_string())
        } else {
            Err(format!("type each number from 1 to {count} once, in the order to start them"))
        }
    });
    cx.step = None;
    match answer {
        Answer::Back => Flow::Back,
        Answer::Given(order) => {
            let dirs: Vec<String> =
                order.split_whitespace().filter_map(|n| n.parse::<usize>().ok()).map(|n| now[n - 1].clone()).collect();
            cx.draft.set("boot.compose_up", strings(&dirs));
            Flow::Next
        }
        _ => Flow::Next,
    }
}

fn line_boot(cx: &Cx<'_>) -> String {
    let stacks = cx.draft.list("boot.compose_up").len();
    if stacks == 0 {
        "nothing to start".to_string()
    } else {
        format!("{} started in order", plural(stacks, "compose project"))
    }
}

// ------------------------------------------------------------------------------------ from anywhere

fn propose_reach(cx: &mut Cx<'_>) {
    if cx.found.devbox {
        cx.draft.propose("devbox.enabled", "auto");
    }
}

fn walk_reach(cx: &mut Cx<'_>) -> Flow {
    let question = cx.first(Question {
        title: "From anywhere",
        about: "Three things moi can set up now or later, each with its own questions:\n  ssh     SSH to this server from anywhere, through a Cloudflare Tunnel of its own (needs a domain on\n          Cloudflare and an API token; no port is opened)\n  devbox  a development VM that sleeps when idle, with an editor in the browser\n  share   an expiring link to this server's description, for pasting into an AI chat (needs an R2 bucket)\nType the ones you want, separated by spaces.",
        skipped: Some("none is set up now; `moi init` offers them again"),
        ..Question::default()
    });
    let answer = cx.person.ask(&question, &mut |value| match value
        .split_whitespace()
        .find(|word| !["ssh", "devbox", "share"].contains(word))
    {
        Some(word) => Err(format!("\"{word}\" is not ssh, devbox or share")),
        None => Ok(value.to_string()),
    });
    cx.step = None;
    match answer {
        Answer::Back => return Flow::Back,
        Answer::Given(wanted) => {
            cx.ssh = wanted.split_whitespace().any(|w| w == "ssh");
            cx.devbox = wanted.split_whitespace().any(|w| w == "devbox");
            cx.share = wanted.split_whitespace().any(|w| w == "share");
        }
        _ => {}
    }
    Flow::Next
}

fn line_reach(cx: &Cx<'_>) -> String {
    let on = |there: bool| if there { "on" } else { "off" };
    format!(
        "SSH {} · devbox {} · context share {}",
        on(cx.draft.has("ssh.hostname") || cx.ssh),
        on(cx.found.devbox || cx.devbox),
        on(cx.draft.has("context.share") || cx.share)
    )
}

// ------------------------------------------------------------------------------------- this server

fn propose_server(cx: &mut Cx<'_>) {
    cx.draft.propose("server.name", cx.found.server.clone());
    if !cx.found.data_roots.is_empty() {
        cx.draft.propose("capture.data_roots", strings(&cx.found.data_roots));
    }
}

fn walk_server(cx: &mut Cx<'_>) -> Flow {
    let name = cx.draft.str("server.name").unwrap_or_default().to_string();
    let question = cx.first(Question {
        title: "This server",
        about: "The server's name, as it shows in monitor names and backups.",
        current: Some(&name),
        ..Question::default()
    });
    let answer = cx.person.ask(&question, &mut |value| {
        if value.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '.') {
            Ok(value.to_string())
        } else {
            Err(format!("\"{value}\" has characters a name cannot have: letters, digits, - and . only"))
        }
    });
    cx.step = None;
    match answer {
        Answer::Back => return Flow::Back,
        Answer::Given(name) => cx.draft.set("server.name", name),
        _ => {}
    }
    // what was found here and kept: taking one off the list has it offered for removal again
    loop {
        let kept = cx.draft.list("server.keep");
        if kept.is_empty() {
            return Flow::Next;
        }
        let mut about = String::from(
            "You chose to keep these when moi offered to remove them, so it does not ask about them again:\n",
        );
        for (index, key) in kept.iter().enumerate() {
            let _ = writeln!(about, "  {}. {key}", index + 1);
        }
        about.push_str("Type a number to take one off this list: moi then offers it for removal again.");
        let count = kept.len();
        let answer = cx.person.ask(
            &Question { title: "Kept", about: &about, skipped: Some("the list stays as shown"), ..Question::default() },
            &mut |value| match value.parse::<usize>() {
                Ok(n) if n >= 1 && n <= count => Ok(value.to_string()),
                _ => Err(format!("\"{value}\" is not a number from 1 to {count}")),
            },
        );
        let Answer::Given(number) = answer else { return Flow::Next };
        let mut list = kept;
        list.remove(number.parse::<usize>().unwrap_or(1) - 1);
        cx.draft.set("server.keep", strings(&list));
    }
}

fn line_server(cx: &Cx<'_>) -> String {
    let kept = cx.draft.list("server.keep").len();
    format!("{}, {} kept", cx.draft.str("server.name").unwrap_or("?"), plural(kept, "found item"))
}

// ---------------------------------------------------------------------------------------- advanced

/// The settings of a section that few people need: each with its value now, changed by typing
/// `key = value`. Every answer is checked against the whole configuration before it is taken.
pub fn advanced(cx: &mut Cx<'_>, section: &Section) {
    if section.tables.is_empty() {
        return;
    }
    let Ok(loaded) = cx.draft.check(cx.host.as_ref(), cx.paths) else { return };
    let effective = loaded.effective_json();
    let mut about = String::from("Every other setting of this section, with its value now:\n");
    for name in section.tables {
        let mut at = &effective;
        for part in name.split('.') {
            at = &at[part];
        }
        for (key, value) in at.as_object().into_iter().flatten().filter(|(_, v)| !v.is_object()) {
            let shown = value.to_string();
            let short: String = shown.chars().take(70).collect();
            let _ = writeln!(about, "  {name}.{key} = {short}{}", if shown.len() > 70 { " …" } else { "" });
        }
    }
    about.push_str("Type a setting and its new value, like checks.resources.cpu_limit = 95.");
    loop {
        let (host, paths) = (Arc::clone(cx.host), cx.paths.clone());
        let base = cx.draft.clone();
        let tables = section.tables;
        let answer = cx.person.ask(
            &Question {
                title: "Advanced",
                about: &about,
                skipped: Some("nothing else changes"),
                ..Question::default()
            },
            &mut |value| {
                let Some((key, new)) = value.split_once('=').map(|(k, v)| (k.trim(), v.trim())) else {
                    return Err(format!(
                        "\"{value}\" is not a setting and a value, like checks.resources.cpu_limit = 95"
                    ));
                };
                if !tables.iter().any(|table| key.strip_prefix(table).is_some_and(|rest| rest.starts_with('.'))) {
                    return Err(format!("{key} is not a setting of this section"));
                }
                let parsed = format!("v = {new}").parse::<Table>().ok().and_then(|mut t| t.remove("v"));
                let mut tried = base.clone();
                tried.set(key, parsed.unwrap_or_else(|| Value::String(new.to_string())));
                match tried.check(host.as_ref(), &paths) {
                    Err(problems) => {
                        Err(problems.iter().map(|p| format!("{}: {}", p.key, p.message)).collect::<Vec<_>>().join("; "))
                    }
                    Ok(_) => Ok(value.to_string()),
                }
            },
        );
        let Answer::Given(value) = answer else { return };
        if let Some((key, new)) = value.split_once('=').map(|(k, v)| (k.trim(), v.trim())) {
            let parsed = format!("v = {new}").parse::<Table>().ok().and_then(|mut t| t.remove("v"));
            cx.draft.set(key, parsed.unwrap_or_else(|| Value::String(new.to_string())));
        }
        about = "Another setting and its value, or Enter.".to_string();
    }
}
