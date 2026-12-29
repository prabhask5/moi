//! A public name for an app: the record, the applications of Cloudflare Access and the tunnel's rules
//! at Cloudflare, and last the route in the proxy; taken away in the reverse order. [`plan`] asks and
//! checks and changes nothing; [`apply`] makes, and undoes what it made when a step fails; [`remove`]
//! takes a name away (ARCHITECTURE.md § Routes, Public names).
//!
//! The order is the protection: the application that asks for the sign-in is in force before
//! anything leads to the app, and the route in the proxy goes first when the name goes.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};

use super::{Book, Cx, Entry, Opened, Who, below, only_paths_of, paths_of, unix};
use crate::cloudflare::leave::{Saying, gone};
use crate::cloudflare::pieces::{self, Account, Domain, Foreign, Open, Pieces, Was};
use crate::cloudflare::{Api, ApiError, Zone, token, tunnel};
use crate::config::Secret;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::Host;
use crate::proxy::{Owner, To};
use crate::talk::{Change, Place, Question, Steps};

/// What a person answers about an app that serves video.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Video {
    /// A public name all the same.
    Public,
    /// No public name: the app stays on the LAN.
    Home,
}

/// What the command line said. Whatever it did not say is asked at a terminal, and is the default
/// where nobody is there to answer or `yes` is set.
#[derive(Debug, Clone, Default)]
pub struct Asked {
    pub container: Option<String>,
    pub name: Option<String>,
    pub port: Option<u16>,
    pub who: Option<Who>,
    pub email: Option<String>,
    pub health: Option<String>,
    pub open: Option<String>,
    pub blocked: Option<String>,
    pub only: Option<String>,
    pub keyword: Option<String>,
    pub video: Option<Video>,
    /// Whether AdGuard Home answers the name with this server's own address at home.
    pub at_home: Option<bool>,
    pub domain: Option<String>,
    pub yes: bool,
    /// For what runs on the server itself and not in a container (devbox's gateway): its port here
    /// and its name for people.
    pub on_host: Option<(u16, String)>,
    /// The tunnel leads the name straight to `on_host`, at this address (`http://127.0.0.1:8471`), and not
    /// through the reverse proxy.
    pub direct: Option<String>,
    /// The entry that is being changed: its values are the defaults, and that it exists is no error.
    pub editing: Option<Entry>,
    /// Whether the monitor sends the key the app publishes (`--health-key publishable|none`).
    pub key: Option<bool>,
    /// Why a name that is there is changed, where it is not the user who changes it.
    pub why: Option<String>,
}

impl Asked {
    /// Whether the command line said anything about the name's settings.
    pub fn said_anything(&self) -> bool {
        self.name.is_some()
            || self.port.is_some()
            || self.who.is_some()
            || self.email.is_some()
            || self.health.is_some()
            || self.open.is_some()
            || self.blocked.is_some()
            || self.only.is_some()
            || self.keyword.is_some()
            || self.at_home.is_some()
            || self.key.is_some()
    }

    /// Nothing is asked: `--yes`, or an edit whose flags say what changes (the rest stays as it is).
    pub fn answers_itself(&self) -> bool {
        self.yes || (self.editing.is_some() && self.said_anything())
    }

    /// Whether what the flags say differs from `entry` as it is.
    pub fn changes(&self, entry: &Entry) -> bool {
        let first = entry.name.split('.').next().unwrap_or_default();
        let paths = |flag: &Option<String>, now: &[String]| {
            flag.as_deref().is_some_and(|text| paths_of(text).map_or(true, |p| p != now))
        };
        let health = self.health.as_deref().map(|h| match h.trim() {
            "none" | "-" | "" => String::new(),
            h => h.to_string(),
        });
        let keyword = self.keyword.as_deref().map(|k| match k.trim() {
            "none" | "" => None,
            k => Some(k.to_string()),
        });
        self.name.as_deref().is_some_and(|n| n != entry.name && n != first)
            || self.port.is_some_and(|p| p != entry.port())
            || self.who.is_some_and(|w| w != entry.who)
            || self.email.is_some()
            || health.is_some_and(|h| h != entry.health)
            || paths(&self.open, &entry.open)
            || paths(&self.blocked, &entry.blocked)
            || self.only.as_deref().is_some_and(|text| only_paths_of(text).map_or(true, |p| p != entry.only))
            || keyword.is_some_and(|k| k != entry.keyword)
            || self.at_home.is_some_and(|h| Some(h) != entry.home && (h || entry.home.is_some()))
            || self.key.is_some_and(|k| k != entry.key)
            || (self.direct.is_some() && !entry.direct)
    }
}

/// Everything `apply` needs, found and agreed.
#[derive(Debug, Clone)]
pub struct Plan {
    pub entry: Entry,
    pub zone: Zone,
    pub token: Secret,
    /// The user's address, for "Only me".
    pub email: String,
    /// What sits on the name at Cloudflare and goes, after a yes.
    pub replace: Vec<Foreign>,
    /// Whose route in the proxy moi's answers in place of, after a yes.
    pub over: Option<String>,
    /// Where the tunnel's connector reaches the proxy.
    pub service: String,
    /// What will be made, for a person to read.
    pub lines: Vec<String>,
    /// The name as it was, when it is being changed.
    pub was: Option<Entry>,
    /// Why its settings change, for the record.
    pub why: String,
}

/// How planning ended.
#[derive(Debug, Clone)]
pub enum Planned {
    Go(Box<Plan>),
    /// Nothing is made, and why; the bool says whether that is what the user chose.
    Stop(String, bool),
}

fn stop<T>(why: impl Into<String>) -> Result<Planned, T> {
    Ok(Planned::Stop(why.into(), false))
}

/// A question with a default: Enter takes it. Nobody to ask: the default.
fn typed(host: &dyn Host, asked: &Asked, question: &Question, default: &str) -> String {
    if asked.answers_itself() || !host.at_terminal() {
        return default.to_string();
    }
    match crate::talk::ask_line(host, question).as_deref() {
        Some("") | None => default.to_string(),
        Some(answer) => answer.to_string(),
    }
}

/// A question about what is another's, put only to a person (`--yes` does not answer it): `None`
/// when nobody is there to ask.
fn agreed(host: &dyn Host, question: &Question) -> Option<bool> {
    crate::talk::ask_yes_no(host, question, false)
}

/// What Enter alone keeps, in words: `it stays /health`, `none`.
fn keeps(default: &str, none: &str) -> String {
    if default.is_empty() { none.to_string() } else { format!("it is {default}.") }
}

/// The user said no.
fn left_alone() -> Result<Planned, Error> {
    Ok(Planned::Stop(
        "Nothing was changed: what is there stays as it is, and no public name was made.".to_string(),
        true,
    ))
}

/// A name another tool's route answers (rule B: the tool that deploys the app behind it): moi takes
/// nothing off another tool. It says which route it found and whose, shows the two ways on (take the
/// domain off in that tool, or choose another name), and goes on once the name is free. `Some`: why
/// nothing is made.
fn left_to_tool(
    opened: &Opened,
    host: &dyn Host,
    name: &str,
    who: &str,
    source: &str,
) -> Result<Option<String>, Error> {
    let refused = format!(
        "{name} is answered by a route of {who} ({source}), and moi takes nothing off another tool: nothing was changed. Take the domain off the app in that tool, or give this app another name with `moi route add --name`"
    );
    if !host.at_terminal() {
        return Ok(Some(refused));
    }
    let steps = Steps::new(
        format!("{name}, answered by another tool"),
        format!("moi reads the reverse proxy again and goes on once {name} is free"),
        format!("{name} stays the other tool's, and moi makes nothing"),
    )
    .why(format!(
        "{who} deploys the app behind {name} and wrote its route ({source}); while it is there, a route of moi's for the same name would never be answered"
    ))
    .step(format!("In that tool's page, open the app that has {name} among its domains."))
    .step(format!("Take {name} off it, and deploy the app again if the tool asks for it, so that the reverse proxy forgets the name."))
    .step("Or choose another name: answer `later` here, then `moi route add --name` with the name you want.");
    let done = Question::text(
        "Once the name is free",
        format!("{}Enter when it is done, or type later:", steps.render(crate::talk::width())),
        steps.fails.clone(),
    );
    if crate::talk::ask_line(host, &done).is_none_or(|said| !said.is_empty()) {
        return Ok(Some(refused));
    }
    // the proxy, read again: the name must be free now
    for _ in 0..6 {
        let names = opened.proxy.list().map_err(|e| Error::Usage(e.to_string()))?;
        if !names.iter().any(|n| n.host == name && matches!(n.owner, Owner::Tool(_))) {
            return Ok(None);
        }
        host.sleep(std::time::Duration::from_secs(5));
    }
    Ok(Some(format!(
        "{name} is still answered by a route of {who} ({source}): once that tool has deployed the app without it, `moi route add` again"
    )))
}

fn host_label(l: &str) -> bool {
    !l.is_empty() && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
}

/// The applications that let everybody through to an entry's open paths: the health path alone in
/// one, the others in as many as their number needs.
pub fn open_apps(entry: &Entry) -> Vec<Open> {
    if entry.who != Who::Me {
        return Vec::new();
    }
    let address = |path: &String| format!("{}{}", entry.name, path.trim_end_matches('/'));
    let mut apps = Vec::new();
    if !entry.health.is_empty() && !entry.open.iter().any(|open| below(&entry.health, open)) {
        apps.push(Open {
            name: format!("{} Healthcheck (moi)", entry.app),
            addresses: vec![address(&entry.health)],
            id: None,
        });
    }
    for (n, chunk) in entry.open.chunks(pieces::DESTINATIONS).enumerate() {
        let name =
            if n == 0 { format!("{} API (moi)", entry.app) } else { format!("{} API {} (moi)", entry.app, n + 1) };
        apps.push(Open { name, addresses: chunk.iter().map(address).collect(), id: None });
    }
    apps
}

/// Ask what the command line left open, look at the proxy and at Cloudflare, and say what would be
/// made. Nothing is changed, except that a token or a login that was asked for is stored.
pub fn plan(cx: &Cx<'_>, docker: &Docker, asked: &Asked) -> Result<Planned, Error> {
    let host = cx.host;
    let config = &cx.loaded.config;
    let server = config.server.name.as_str();
    let mut book = Book::load(cx.db);
    let editing = asked.editing.as_ref();
    if let Some(entry) = editing
        && asked.said_anything()
        && !asked.changes(entry)
    {
        return Ok(Planned::Stop(
            format!("{} is already as you said: nothing to change, and nothing was changed.", entry.name),
            true,
        ));
    }

    if let Some(entry) = editing.filter(|e| e.direct)
        && (asked.name.is_some()
            || asked.port.is_some()
            || asked.at_home == Some(true)
            || [&asked.blocked, &asked.only].into_iter().flatten().any(|paths| paths.trim() != "none"))
    {
        return stop(format!(
            "{} is {}, which Cloudflare's tunnel leads straight to its service on this server: its name, port and paths are the app's own, and nothing was changed. `moi init app` gives it another name",
            entry.name, entry.app
        ));
    }
    let direct = asked.direct.is_some() || editing.is_some_and(|e| e.direct);

    // what the name is for: a container with a page, or a port of the server itself
    let opened = match super::open(cx, docker, true) {
        Ok(opened) => opened,
        Err(why) => return stop(why),
    };
    let (container, target, app, table_health, table) = if let Some(entry) = editing {
        let table = docker
            .container(&entry.container)
            .ok()
            .and_then(|c| crate::apps::lookup(c["Config"]["Image"].as_str().unwrap_or_default()));
        (entry.container.clone(), entry.to.clone(), entry.app.clone(), entry.health.clone(), table)
    } else if let Some((port, app)) = &asked.on_host {
        (String::new(), To::Host { port: *port }, app.clone(), String::new(), None)
    } else {
        let mut seen = match super::lan::look(cx, docker, &mut book, Some(&opened)) {
            Ok(seen) => seen,
            Err(why) => return stop(why),
        };
        // a port the user names is where the page is, also where no page was found by asking: it
        // is written down, and the name on the LAN follows it
        // a swarm task's name stands for its service, whose tasks the user may name instead
        let task_of = |s: &super::lan::Seen, wanted: &str| {
            s.task
                && (super::lan::container_matches(wanted, &s.container, &s.service)
                    || s.service == wanted.split('.').next().unwrap_or_default())
        };
        if let (Some(wanted), Some(port)) = (&asked.container, asked.port)
            && let Some(one) = seen.iter().find(|s| (s.container == *wanted || task_of(s, wanted)) && s.to.is_none())
        {
            book.ports.insert(one.container.clone(), port);
            seen = match super::lan::look(cx, docker, &mut book, Some(&opened)) {
                Ok(seen) => seen,
                Err(why) => return stop(why),
            };
        }
        let with_page: Vec<&super::lan::Seen> = seen.iter().filter(|s| s.to.is_some()).collect();
        let wanted = match &asked.container {
            Some(container) => container.clone(),
            None if asked.yes || !host.at_terminal() => {
                // each command whole, for the containers with a page: never a `<container>` to fill in
                let commands: Vec<String> =
                    with_page.iter().map(|s| format!("`moi route add {}`", s.container)).collect();
                return stop(if commands.is_empty() {
                    "which container gets the name? None here has a web page moi found: `moi route list` says why for each".to_string()
                } else {
                    format!("which container gets the name? {}", commands.join(", "))
                });
            }
            None => {
                let list: Vec<&str> = with_page.iter().map(|s| s.container.as_str()).collect();
                let question = Question::text(
                    "Which app gets a public name (a name on the internet, under your domain at Cloudflare)",
                    "Its container:",
                    "nothing is made, and the command stops here.",
                )
                .now(format!("these containers on this server have a web page: {}.", list.join(", ")))
                .yes("moi plans the public name of that container and shows the plan before anything changes.");
                crate::talk::ask_line(host.as_ref(), &question).unwrap_or_default()
            }
        };
        // a swarm task's name (`app.1.…`) stands for its service, which the route goes to
        let service = wanted.split('.').next().unwrap_or_default();
        let found = seen.iter().find(|s| {
            s.container == wanted
                || s.name.as_deref() == Some(wanted.as_str())
                || s.name.as_deref().and_then(|n| n.split('.').next()) == Some(wanted.as_str())
        });
        let found = found.or_else(|| seen.iter().find(|s| task_of(s, service)));
        let Some(one) = found else {
            return stop(format!(
                "there is no container called {wanted} on this server: `moi route list --all` shows every container and why one has no name"
            ));
        };
        // what another tool deploys gets no name from moi by itself; a name the user asks for is his
        // choice (`deployers`): looked at again as one he chose
        let again;
        let one = if one.to.is_none()
            && one
                .why_not
                .as_deref()
                .is_some_and(|why| why.starts_with("deployed by ") || why.starts_with("deployed in the Swarm by "))
        {
            let mut chosen = book.clone();
            chosen.on.push(one.container.clone());
            again = match super::lan::look(cx, docker, &mut chosen, Some(&opened)) {
                Ok(seen) => seen,
                Err(why) => return stop(why),
            };
            // a swarm task's route goes to its service, by whose name it is seen once it has one
            again.iter().find(|s| s.container == one.container || (one.task && s.service == one.service)).unwrap_or(one)
        } else {
            one
        };
        let Some(to) = one.to.clone() else {
            let why = one.why_not.clone().unwrap_or_else(|| "no web page was found on its ports".into());
            // never the flag the user gave as the way out
            return stop(match asked.port {
                Some(port) => {
                    format!("{} cannot get a name, though you said its page is on port {port}: {why}", one.container)
                }
                None => format!(
                    "{} cannot get a name: {why}. If its page is on a port moi did not try, `moi route add {}` with `--port` and that port names it",
                    one.container, one.container
                ),
            });
        };
        let app = one.app.map_or_else(|| crate::monitors::capital_case(&one.container), |app| app.name.to_string());
        (one.container.clone(), to, app, one.health.unwrap_or_default().to_string(), one.app)
    };
    book.save(cx.db);

    // a container with a public name already: the command for it is `edit`; a second name only when
    // the user names one
    if editing.is_none()
        && asked.name.is_none()
        && !container.is_empty()
        && let Some(has) = book.names.iter().find(|e| e.public && e.container == container)
    {
        return Ok(Planned::Stop(
            format!(
                "{app} has a public name already, {}, and nothing was changed: `moi route edit {}` changes it, `moi route add {container} --name NAME` gives it a second one",
                has.name, has.name
            ),
            true,
        ));
    }

    // the domain and the token that may work in it
    let domain = asked.domain.clone().or_else(|| config.cloudflare.domain.clone()).or_else(|| {
        (!asked.yes && host.at_terminal())
            .then(|| {
                let question = Question::text(
                    "Your domain at Cloudflare",
                    "Domain (like example.com):",
                    "nothing is made: an app gets a public name only under a domain of yours at Cloudflare.",
                )
                .now("this server has no public domain yet, so no app has a name on the internet through moi.")
                .yes("the name is made under that domain, after moi has checked that its Cloudflare API token sees it. `moi init domain` makes it this server's domain for good.");
                crate::talk::ask_line(host.as_ref(), &question)
            })
            .flatten()
            .map(|a| a.trim().to_lowercase())
            .filter(|a| !a.is_empty())
    });
    let Some(domain) = domain else {
        return stop(
            "this server has no public domain, so nothing can get a public name, and nothing was changed: `moi init domain` on this server, at a terminal, asks for your domain at Cloudflare and tries it",
        );
    };
    let mut found = match token::stored(host.as_ref(), cx.loaded) {
        Some(secret) => match token::try_it(host, &Api::new(host, secret.clone()), &secret, Some(&domain)) {
            Ok(trial) => Ok((secret, trial)),
            Err(ApiError::Unauthorized) => Err(format!(
                "Cloudflare does not accept the API token moi has (the secret {}): it was deleted, rolled or has expired",
                token::SECRET
            )),
            Err(e) => return stop(format!("Cloudflare could not be asked, and nothing was changed: {e}")),
        },
        None => Err("a public name is made at Cloudflare with an API token, and moi has none yet".to_string()),
    };
    if let Ok((_, trial)) = &found
        && let Some(why) = trial.why_not(Some(&domain))
    {
        found = Err(why);
    }
    let (secret, trial) = match found {
        Ok(found) => found,
        Err(why) => {
            let typed = if asked.yes {
                None
            } else {
                token::request_for(host, &cx.loaded.paths, server, Some(&domain), &why, &[token::Scope::Route])?
            };
            match typed {
                Some(found) => found,
                None => {
                    return stop(format!(
                        "{why}. Nothing was changed. `moi route add` at a terminal on this server asks for the token, shows how to make or fix it at Cloudflare and tries it; it needs these permissions:\n{}",
                        token::permissions()
                    ));
                }
            }
        }
    };
    let Some(zone) = trial.zone.clone() else {
        return stop(format!(
            "the API token sees no zone for {domain}, and nothing was changed. Either {domain} is not at Cloudflare yet (dash.cloudflare.com → Domains → Onboard a domain), or the token's Zone Resources leave it out ({} → ⋯ next to the token → Edit)",
            token::TOKENS_PAGE
        ));
    };
    let api = Api::new(host, secret.clone());
    let pieces = Pieces::load(cx.db);
    if !pieces.account.is_empty() && pieces.account != zone.account {
        return stop(format!(
            "{} is in another Cloudflare account than this server's tunnel (all of moi's public names go through one tunnel, in one account), and nothing was changed: choose a name under a domain in that account",
            zone.name
        ));
    }

    // the name
    let short = match (&target, editing) {
        (_, Some(entry)) => entry.name.clone(),
        (To::Host { .. }, None) if container.is_empty() => super::label(&app),
        _ => {
            let label = book.labels.get(&container).cloned();
            let known = table.and_then(|app| app.lan).map(str::to_string);
            label.or(known).unwrap_or_else(|| super::label(&container))
        }
    };
    let default = if short.contains('.') { short } else { format!("{short}.{}", zone.name) };
    let name = asked.name.clone().unwrap_or_else(|| {
        let question =
            Question::text(format!("The public name of {app}"), "Its public name:", format!("it is {default}."))
                .now(match editing {
                    Some(entry) => format!("{} is {app}'s public name through moi.", entry.name),
                    None => format!("{app} has no name on the internet through moi."),
                })
                .yes(format!("that name, under {}; a word alone gets .{} added.", zone.name, zone.name));
        typed(host.as_ref(), asked, &question, &default)
    });
    let name = name.trim().to_lowercase();
    let name = if name.contains('.') { name } else { format!("{name}.{}", zone.name) };
    if !name.split('.').all(host_label) {
        return stop(format!(
            "`{name}` is not a host name: use letters, digits and - between the dots, like photos.{}",
            zone.name
        ));
    }
    if name != zone.name && !name.ends_with(&format!(".{}", zone.name)) {
        return stop(format!(
            "{name} is not under {}, the domain the API token works in: end the name in .{}",
            zone.name, zone.name
        ));
    }
    if editing.is_none() && book.entry(&name).is_some_and(|e| e.public) {
        return stop(format!(
            "{name} is a public name of moi's already, and nothing was changed: `moi route edit {name}` changes it"
        ));
    }

    // what answers for the name in the proxy already: asked before anything else, so that a no costs
    // nothing (a name another tool serves is the usual case)
    let own_key = format!("public:{name}");
    let mut over_other = editing.is_some_and(|e| e.over);
    let mut over = None;
    let names = match opened.proxy.list() {
        Ok(names) => names,
        Err(e) => return stop(e.to_string()),
    };
    for other in names.iter().filter(|n| n.host == name) {
        match &other.owner {
            Owner::Moi(key) if *key == own_key => {}
            Owner::Moi(key) => {
                return stop(format!(
                    "{name} is answered in the reverse proxy by another route of moi's ({}), and nothing was changed: `moi route list` shows what has it",
                    super::lan::for_what(key)
                ));
            }
            Owner::Tool(who) => {
                if let Some(why) = left_to_tool(&opened, host.as_ref(), &name, who, &other.source)? {
                    return stop(why);
                }
            }
            Owner::Other if over_other => {}
            Owner::Other => {
                let what = format!("{} → {} ({})", other.host, other.to, other.source);
                let question = Question::yes_no(
                    format!("{name} in the reverse proxy {}", opened.found.container),
                    "Let moi's route answer in its place?",
                    format!("nothing changes, and {name} gets no public name."),
                )
                .now(format!("{name} is answered by a route moi did not make: {what}."))
                .yes(format!(
                    "moi's route answers {name} instead, to {}. Where the proxy holds only one entry for a name, the other one is deleted after a copy goes into {}; where two can stand, moi's comes first and the other stays, unanswered.",
                    app,
                    cx.state.archive().join("routes").display()
                ))
                .undo(format!("`moi route remove {name}` takes moi's route away; the copy of the other is in that directory, to be put back by hand."));
                match agreed(host.as_ref(), &question) {
                    Some(true) => {}
                    Some(false) => return left_alone(),
                    None => {
                        return stop(format!(
                            "{name} is answered in the reverse proxy by a route moi did not make ({what}), and nothing was changed: `moi route add` at a terminal on this server asks whether moi's replaces it"
                        ));
                    }
                }
                over_other = true;
                over = Some(what);
            }
        }
    }

    // the port
    let to = match (&target, asked.port) {
        (To::Container { name, .. }, Some(port)) => To::Container { name: name.clone(), port },
        (To::Host { .. }, Some(port)) => To::Host { port },
        (To::Container { name: at, port }, None)
            if !asked.answers_itself() && host.at_terminal() && asked.on_host.is_none() =>
        {
            let question = Question::text(
                format!("The port of {app}'s page"),
                "Port:",
                format!("it is {port}, where moi found a web page."),
            )
            .now(format!("moi found {app}'s web page on port {port} of the container {at}."))
            .yes(format!("the reverse proxy sends visitors of {name} to that port of {at} instead."));
            let typed = typed(host.as_ref(), asked, &question, &port.to_string());
            match typed.parse::<u16>().ok().filter(|p| *p != 0) {
                Some(port) => To::Container { name: at.clone(), port },
                None => {
                    return stop(format!(
                        "`{typed}` is not a port (a number from 1 to 65535), and nothing was changed"
                    ));
                }
            }
        }
        (to, _) => to.clone(),
    };

    // the health path, settled before anything else is asked: what the monitor checks, seen to work
    // through moi's route, which passes a path on as it is (no other proxy's rewrites, no key but the one
    // the app publishes, after a question). A refusal here costs no other question
    let behind = super::Behind::of(docker, &container);
    let keys = behind.app.and_then(|a| a.keys);
    let mut key = asked.key.unwrap_or_else(|| editing.is_some_and(|e| e.key));
    if asked.key == Some(true) && keys.is_none() {
        return stop(format!(
            "{app} publishes no key moi knows of, so its monitor can send none, and nothing was changed"
        ));
    }
    let table_health = if container.is_empty() {
        table_health
    } else {
        behind.healths().first().map(ToString::to_string).unwrap_or_default()
    };
    let default_health = match (asked.key, editing) {
        (Some(true), _) => keys.map(|k| k.health.to_string()).unwrap_or_default(),
        (_, Some(e)) => e.health.clone(),
        (_, None) => table_health,
    };
    let health = asked.health.clone().unwrap_or_else(|| {
        let question = Question::text(
            format!("The path that says whether {app} is well"),
            "Path (`none` for none):",
            keeps(&default_health, "none: the monitor opens the first page."),
        )
        .now(match editing {
            Some(e) if !e.health.is_empty() => format!("the monitor of {name} asks {}.", e.health),
            Some(_) => format!("{name} has no health path."),
            None if default_health.is_empty() => format!("moi knows no path that says whether {app} is well."),
            None => format!("{default_health} is {app}'s own health path, and leads to a part of it that runs here."),
        })
        .yes(format!(
            "Uptime Kuma's monitor opens that path on https://{name}; with only you let in, that one path is open to everybody, so that the monitor reaches it."
        ));
        typed(host.as_ref(), asked, &question, &default_health)
    });
    let mut health = match health.trim() {
        "" | "none" | "-" => String::new(),
        path if path.starts_with('/') => path.to_string(),
        other => return stop(format!("`{other}` is not a path, and nothing was changed: write it like /health")),
    };
    // `none`, as for the paths, is no word at all
    let mut keyword = match asked.keyword.as_deref().map(str::trim) {
        Some("none" | "") => None,
        Some(word) => Some(word.to_string()),
        None => match (editing, keys) {
            (Some(e), _) if e.health == health && e.key == key => e.keyword.clone(),
            (_, Some(k)) if key && k.health == health => k.answer.map(str::to_string),
            _ => behind.app.or(table).filter(|app| app.health == health).and_then(|app| app.answer).map(str::to_string),
        },
    };
    let read_key = |key: bool| -> Result<Option<(&'static str, String)>, String> {
        if !key {
            return Ok(None);
        }
        match behind.key() {
            Ok(Some(found)) => Ok(Some(found)),
            Ok(None) => Err(format!(
                "{app} publishes no key now ({} is set in none of its containers), so its monitor can send none, and nothing was changed",
                keys.map(|k| k.publishable.join(", ")).unwrap_or_default()
            )),
            Err(why) => Err(format!("{why}, and nothing was changed")),
        }
    };
    let mut header = match read_key(key) {
        Ok(header) => header,
        Err(why) => return stop(why),
    };
    let draft = |health: &str, key: bool, keyword: &Option<String>| Entry {
        name: name.clone(),
        public: true,
        container: container.clone(),
        to: to.clone(),
        app: app.clone(),
        who: editing.map_or(Who::Me, |e| e.who),
        health: health.to_string(),
        open: Vec::new(),
        blocked: Vec::new(),
        only: Vec::new(),
        keyword: keyword.clone(),
        over: false,
        problem: None,
        task: false,
        home: None,
        key,
        direct,
    };
    let shared = config.network.shared.as_deref();
    let probe = |health: &str, keyword: &Option<String>, header: &Option<(&'static str, String)>| {
        super::health_answers(
            host,
            docker,
            shared,
            &to,
            &name,
            &app,
            health,
            keyword.as_deref(),
            header.as_ref().map(|(h, k)| (*h, k.as_str())),
        )
    };
    let tried = if health.is_empty() { Ok(String::new()) } else { probe(&health, &keyword, &header) };
    // nothing to judge the path by where this server cannot ask the app: it is kept, and said
    let untried = match &tried {
        Err(super::Health::Unreached(why)) => Some(why.clone()),
        _ => None,
    };
    let mut warnings = Vec::new();
    match tried {
        Ok(_) if !health.is_empty() => {
            if let Some(parent) = super::like_any_path(
                host,
                docker,
                shared,
                &to,
                &name,
                &health,
                header.as_ref().map(|(h, k)| (*h, k.as_str())),
            ) {
                let real = behind.healths().into_iter().find(|p| *p != health && !below(p, &parent));
                warnings.push(format!(
                    "{health} answers like any address under {parent}, so a monitor there cannot tell whether {app} works{}",
                    real.map_or_else(String::new, |p| format!(": {app}'s own health path is {p} (`--health {p}`)"))
                ));
            }
        }
        Err(super::Health::Wrong(why)) => {
            let offer = super::offer(host, docker, shared, &draft(&health, key, &keyword), &why);
            let keyed = why.contains("HTTP 401") || why.contains("HTTP 403");
            let because = if keyed {
                String::new()
            } else {
                " moi's route passes a path on as it is, without another proxy's rewrites, and a monitor that asks it could only be down.".to_string()
            };
            let prompt = match (offer.key, offer.value.as_str()) {
                (true, _) => format!("Send {app}'s publishable key?"),
                (false, "none") => "Do without a health path?".to_string(),
                (false, path) => format!("Use {path} instead?"),
            };
            let question = Question::yes_no(
                format!("The health path of {name}"),
                prompt,
                "nothing is saved, and the command stops here.",
            )
            .now(format!("{health} does not work through moi's route: {why}.{because}"))
            .yes(format!("{}.", offer.says))
            .undo(match editing {
                Some(e) if e.key => format!("`moi route edit {name} --health-key publishable --health {}`", e.health),
                Some(e) if !e.health.is_empty() && !offer.key => {
                    format!("`moi route edit {name} --health {}`", e.health)
                }
                _ if offer.key => format!("`moi route edit {name} --health-key none`"),
                Some(_) => format!("`moi route edit {name} --health none`"),
                // a new name: nothing is saved before the yes
                None => format!(
                    "none needed: nothing is saved before your yes, and `moi route remove {name}` takes the name away"
                ),
            });
            let agreed = !asked.yes
                && host.at_terminal()
                && crate::talk::ask_yes_no(host.as_ref(), &question, true) == Some(true);
            if !agreed {
                let verb = match editing {
                    Some(_) => format!("moi route edit {name}"),
                    None => format!("moi route add {container} --name {name}"),
                };
                return stop(format!(
                    "the health path {health} does not work through moi's route, so nothing was saved: {why}.{because} What works here: `{verb} {} {}`: {}",
                    offer.flag, offer.value, offer.says
                ));
            }
            (health, key, keyword) = (offer.health, offer.key, offer.keyword);
            header = match read_key(key) {
                Ok(header) => header,
                Err(why) => return stop(why),
            };
        }
        _ => {}
    }

    // who may open it
    let was = editing.map(|e| e.who);
    let who = match asked.who {
        Some(who) => who,
        None => {
            let default = usize::from(was == Some(Who::Anyone));
            let question = crate::talk::Choice::new(
                format!("Who may open {name}"),
                [
                    (
                        "Me",
                        format!("only you, after Cloudflare's sign-in (a code e-mailed to you): nobody but you even reaches {app}"),
                    ),
                    (
                        "Anyone",
                        format!("everybody on the internet: {app}'s own login is all that stands in the way"),
                    ),
                ],
                default,
            )
            .now(match was {
                Some(who) => format!("{name} is open to {}.", who.words()),
                None => format!("{name} is new: nobody reaches {app} through it yet."),
            })
            .undo(format!("`moi route edit {name} --who me` or `--who anyone` changes it afterwards"));
            let chosen = if asked.answers_itself() || !host.at_terminal() {
                Some(default)
            } else {
                crate::talk::ask_choice(host.as_ref(), &question)
            };
            match chosen {
                Some(1) => Who::Anyone,
                Some(_) => Who::Me,
                None => return stop("nobody chose who may open it, and nothing was changed"),
            }
        }
    };
    let account = Account { api: &api, id: &zone.account, server };
    let mut email = String::new();
    if who == Who::Me {
        if let Err(e) = api.organization(account.id) {
            if !matches!(e, ApiError::NotFound | ApiError::Other(_)) {
                return stop(format!(
                    "Cloudflare's Zero Trust (where the sign-in in front of a name lives) cannot be looked at, and nothing was changed: {e}"
                ));
            }
            return stop(crate::cloudflare::leave::organisation_steps(
                server,
                "`moi route add` (or with `--who anyone`, for a name without a sign-in)",
            ));
        }
        let known = match pieces.email.clone() {
            Some(known) => Some(known),
            None => account.only_me_email(pieces.only_me.as_deref()).map_err(Error::Usage)?,
        };
        email = match asked.email.clone().or(known) {
            Some(email) => email,
            None => {
                let question = Question::text(
                    "Your e-mail address, for the sign-in in front of the name",
                    "E-mail:",
                    "nothing is made: with only you let in, moi must know whose address passes the sign-in.",
                )
                .now(format!("only you are to open {name}, and moi does not know your address yet."))
                .yes(format!(
                    "Cloudflare Access lets only this address through to {name}: at each sign-in (once a month) it e-mails a one-time code there."
                ));
                typed(host.as_ref(), asked, &question, "")
            }
        };
        if !email.contains('@') {
            return stop(
                "only you may open it, and moi does not know your e-mail address yet, so nothing was changed: give it with --email you@example.com, or run the same command at a terminal on this server, which asks for it",
            );
        }
    }

    // the paths
    let list = |flag: &Option<String>, question: Question, default: &[String]| -> Result<Vec<String>, String> {
        match flag {
            Some(text) => paths_of(text),
            None => {
                let default = default.join(" ");
                let question = Question { no: keeps(&default, "none."), ..question };
                paths_of(&typed(host.as_ref(), asked, &question, &default))
            }
        }
    };
    let strings = |paths: &[&str]| paths.iter().map(ToString::to_string).collect::<Vec<String>>();
    let defaults = |of: fn(&Entry) -> &Vec<String>, table: Vec<String>| editing.map_or(table, |e| of(e).clone());
    // a path that leads to a service that does not run here is not opened by default
    let table_open: Vec<String> = table
        .filter(|_| asked.on_host.is_none())
        .map(|app| strings(app.public))
        .unwrap_or_default()
        .into_iter()
        .filter(|p| behind.serves(p))
        .collect();
    let table_blocked = table.map(|app| strings(app.blocked)).unwrap_or_default();
    let open = if who == Who::Me {
        let question = Question::text(
            "Paths that other programs reach without the sign-in",
            "Paths (a space between them, `none` for none):",
            "none.",
        )
        .now(format!(
            "every path of {name} is behind Cloudflare's sign-in: a phone app or another server that calls {app}'s API cannot pass it."
        ))
        .yes("each path typed, and everything below it, is open to everybody: no sign-in in front of it, and no line in Access's log.");
        match list(&asked.open, question, &defaults(|e| &e.open, table_open)) {
            Ok(open) => open,
            Err(why) => return stop(why),
        }
    } else {
        Vec::new()
    };
    let question = Question::text(
        format!("Paths nobody reaches through {name}"),
        "Paths (a space between them, `none` for none):",
        "none.",
    )
    .yes(format!(
        "the reverse proxy refuses each of them, and everything below it, on {name}, however it is spelled; at home they still work through the app's name on your network."
    ));
    let blocked = match list(&asked.blocked, question, &defaults(|e| &e.blocked, table_blocked)) {
        Ok(blocked) => blocked,
        Err(why) => return stop(why),
    };
    let only_default = defaults(|e| &e.only, Vec::new()).join(" ");
    let only = match &asked.only {
        Some(text) => only_paths_of(text),
        None => {
            let question = Question::text(
                format!("Only these paths through {name}, and nothing else"),
                "Paths (`none`: every path):",
                keeps(&only_default, "every path goes through."),
            )
            .yes(format!("every other path is refused on {name}; `/` alone is the first page and nothing below it."));
            only_paths_of(&typed(host.as_ref(), asked, &question, &only_default))
        }
    };
    let only = match only {
        Ok(only) => only,
        Err(why) => return stop(why),
    };
    if !only.is_empty() && !blocked.is_empty() {
        return stop(
            "a name lets only some paths through or refuses some, not both, and nothing was changed: with `--only`, every other path is refused already, so leave out `--block`",
        );
    }
    if !only.is_empty() {
        // `/` in the list is the first page and nothing below it
        let outside = |path: &String| !only.iter().any(|o| if o == "/" { path == "/" } else { below(path, o) });
        if !health.is_empty() && outside(&health) {
            return stop(format!(
                "the health path {health} is not among the only paths let through ({}): the monitor could not reach it",
                only.join(" ")
            ));
        }
        if let Some(path) = open.iter().find(|p| outside(p)) {
            return stop(format!(
                "{path} is open to everybody and not among the only paths let through ({})",
                only.join(" ")
            ));
        }
    }
    if let Some(path) = open.iter().find(|p| blocked.iter().any(|b| below(p, b) || below(b, p))) {
        return stop(format!("{path} cannot be open to everybody and refused at once"));
    }

    // video: what Cloudflare's terms say, once
    if table.is_some_and(|app| app.large) && editing.is_none() {
        let said = format!(
            "{app} serves video or other large files. Cloudflare's terms let plans below Enterprise serve those through its network only from its own paid services for them (Stream, Images, R2), and an account that streams through a tunnel can be limited or closed."
        );
        let answer = match asked.video {
            Some(video) => video,
            None if asked.yes || !host.at_terminal() => Video::Home,
            None => {
                let question = crate::talk::Choice::new(
                    format!("A public name for {app}, which serves video"),
                    [
                        (
                            "Home only",
                            format!("{app} is reached only at home: no public name is made, and nothing changes"),
                        ),
                        (
                            "Public name all the same",
                            format!("{app} gets a public name through Cloudflare, at your own risk"),
                        ),
                    ],
                    0,
                )
                .now(said.clone())
                .undo(format!("`moi route remove {name}` takes the public name away again"));
                if crate::talk::ask_choice(host.as_ref(), &question) == Some(1) { Video::Public } else { Video::Home }
            }
        };
        if answer == Video::Home {
            return Ok(Planned::Stop(
                format!(
                    "{said}\n{app} stays at home only: no public name was made (`--video public` makes one all the same)"
                ),
                true,
            ));
        }
    }

    // at home: AdGuard Home can answer the name with this server, so that nothing goes through
    // Cloudflare there. Offered for what serves video; a flag says it for any name
    let in_use = crate::house::kept(cx.db).in_use;
    let home = match (asked.at_home, editing.and_then(|e| e.home)) {
        (Some(said), _) => Some(said),
        (None, Some(was)) => Some(was),
        (None, None) if table.is_some_and(|app| app.large) && in_use => {
            let question = Question::yes_no(
                format!("{name} at home"),
                "Answer it at home with this server?",
                format!("at home {name} goes out to Cloudflare and back, as it does from anywhere else."),
            )
            .now(format!("AdGuard Home answers the names on your home network; {name} is not among them."))
            .yes(format!(
                "AdGuard Home answers {name} with this server's own address at home, and the reverse proxy gets a certificate from Let's Encrypt for it: watching at home never leaves your home network."
            ))
            .undo(format!("`moi route edit {name} --at-home cloudflare` (also for a TV that does not accept the certificate)."));
            Some(if asked.yes || !host.at_terminal() {
                true
            } else {
                crate::talk::ask_yes_no(host.as_ref(), &question, true) != Some(false)
            })
        }
        (None, None) => None,
    };
    if home == Some(true) && !in_use {
        return stop(format!(
            "{name} can be answered at home with this server's address only where AdGuard Home answers the names of your home network, and it does not here, so nothing was changed: `moi init adguard` on this server sets it up"
        ));
    }

    let entry = Entry {
        name: name.clone(),
        public: true,
        container,
        to,
        app,
        who,
        health,
        open,
        blocked,
        only,
        keyword,
        over: over_other,
        problem: None,
        task: false,
        home,
        key,
        direct,
    };
    let nowhere: Vec<&String> = entry.open.iter().filter(|p| !behind.serves(p)).collect();
    if let Err(e) = entry.route().check() {
        return stop(e.to_string());
    }
    // another program that keeps the same DNS record would undo moi's: asked about first
    if editing.is_none()
        && let Err(why) = crate::cloudflare::rivals::settle(
            host,
            docker,
            &cx.state.archive(),
            &name,
            !asked.yes && host.at_terminal(),
        )
    {
        return stop(why);
    }

    // what sits on the name at Cloudflare
    let foreign = account.on_the_name(&pieces, &zone.id, &name).map_err(Error::Usage)?;
    let leads_to_a_tunnel = |f: &Foreign| match f {
        Foreign::Record(r) => {
            r["type"] == "CNAME" && r["content"].as_str().is_some_and(|c| c.ends_with(".cfargotunnel.com"))
        }
        _ => true,
    };
    if let Some(record) = foreign.iter().find(|f| !leads_to_a_tunnel(f)) {
        return stop(format!(
            "{name} has a DNS record of its own that leads somewhere else: {}. moi makes no name over it, and nothing was changed: choose another name (--name), or, if nothing uses that record, delete it at Cloudflare (dash.cloudflare.com → your domain → DNS → Records → Edit next to it → Delete) and run this again",
            record.describe()
        ));
    }
    if !foreign.is_empty() {
        let list: Vec<String> = foreign.iter().map(|f| format!("    {}", f.describe())).collect();
        let question = Question::yes_no(
            format!("{name} at Cloudflare"),
            "Replace them with moi's?",
            format!("nothing changes, and {name} keeps going where these say."),
        )
        .now(format!(
            "{name} is set up at Cloudflare already, and not by moi: {}.",
            foreign.iter().map(Foreign::describe).collect::<Vec<_>>().join("; ")
        ))
        .yes(format!(
            "moi's pieces take their place: moi's sign-in is in force before the old ones go, and a record that leads to another tunnel becomes moi's in place, so {name} keeps answering. A copy of each goes into {} first.",
            cx.state.archive().join("routes").display()
        ))
        .undo(format!(
            "`moi route remove {name}` takes moi's away; the old ones are not made again by it: their copies (JSON) are what to add again at Cloudflare."
        ));
        match agreed(host.as_ref(), &question) {
            Some(true) => {}
            Some(false) => return left_alone(),
            None => {
                return stop(format!(
                    "{name} is set up at Cloudflare already, and not by moi:\n{}\nNothing was changed: `moi route add` at a terminal on this server asks whether moi's replaces it",
                    list.join("\n")
                ));
            }
        }
    }

    let straight = asked
        .direct
        .clone()
        .or_else(|| pieces.route(&name).filter(|r| direct && !r.through_proxy).map(|r| r.service.clone()));
    let service = if let Some(service) = straight {
        service
    } else if let Some((address, port)) = crate::proxy::https_door(docker, &opened.found) {
        format!("https://{address}:{port}")
    } else {
        return stop(format!(
            "the reverse proxy {} publishes no HTTPS port (443) on this server, so the tunnel cannot hand it visitors, and nothing was changed: publish its port 443 (ports: - \"443:443\" in its compose file) and run this again",
            opened.found.container
        ));
    };

    let mut lines = vec![format!(
        "{name} → {}",
        match &entry.to {
            To::Container { name, port } => format!("{name}:{port}"),
            To::Host { port } => format!("port {port} of this server"),
            To::Redirect(to) => to.clone(),
        }
    )];
    match who {
        Who::Me => lines.push(format!("only {email} opens it, after a sign-in at Cloudflare with a code e-mailed there (Cloudflare Access: the application \"{}\", policy \"{}\")", pieces::app_name(&name), pieces::ONLY_ME)),
        Who::Anyone => lines.push("anyone on the internet opens it: nothing stands in front of the app but its own login".to_string()),
    }
    for app in open_apps(&entry) {
        lines.push(format!(
            "open to everybody, with no sign-in in front and no line in Cloudflare Access's log (the application \"{}\"): {}",
            app.name,
            app.addresses.iter().map(|a| format!("https://{a}")).collect::<Vec<_>>().join(" ")
        ));
    }
    if !entry.blocked.is_empty() {
        lines.push(format!("refused through this name: {}", entry.blocked.join(" ")));
    }
    if !entry.only.is_empty() {
        lines.push(format!("only these paths are let through: {}", entry.only.join(" ")));
    }
    if direct {
        lines.push(format!(
            "at Cloudflare: the DNS record {name} to this server's tunnel {}, which sends this name straight to {} here ({service})",
            pieces::tunnel_name(server),
            entry.app
        ));
    } else {
        lines.push(format!(
        "at Cloudflare: the DNS record {name} to this server's tunnel {}, which sends every name in {} (and *.{}) to the reverse proxy here ({service})",
        pieces::tunnel_name(server),
        zone.name,
        zone.name
    ));
    }
    if config.monitors.kuma.enabled {
        let not_tried = untried.map_or_else(String::new, |why| {
            format!(" (not tried from this server, which cannot ask {}: {why})", entry.app)
        });
        lines.push(format!("{}{not_tried}", super::monitor_words(&entry, header.as_ref().map(|(h, _)| *h))));
    }
    if !nowhere.is_empty() {
        lines.push(format!(
            "open to everybody and leading nowhere, because no part of {} that answers them runs here: {}",
            entry.app,
            nowhere.iter().map(|p| p.as_str()).collect::<Vec<_>>().join(" ")
        ));
    }
    for warning in &warnings {
        lines.push(format!("careful: {warning}"));
    }
    if entry.home == Some(true) {
        lines.push("at home AdGuard Home answers it with this server's own address, and the proxy gets a certificate from Let's Encrypt for it: nothing goes through Cloudflare at home".to_string());
        lines.push(format!(
            "then try {} on the TV at home, at https://{name}: a TV whose app does not accept that certificate shows an error or a blank page, and `moi route edit {name} --at-home cloudflare` switches it back to going through Cloudflare",
            entry.app
        ));
    }
    for f in &foreign {
        lines.push(format!("replaced: {}", f.describe()));
    }
    if let Some(what) = &over {
        lines.push(format!("moi's route in the reverse proxy answers in place of {what}"));
    }
    Ok(Planned::Go(Box::new(Plan {
        entry,
        zone,
        token: secret,
        email,
        replace: foreign,
        over,
        service,
        lines,
        was: editing.cloned(),
        why: asked.why.clone().unwrap_or_else(|| "you changed it with `moi route edit`".to_string()),
    })))
}

/// Where a route leads, in words.
fn to_words(to: &To) -> String {
    match to {
        To::Container { name, port } => format!("the container {name}, port {port}"),
        To::Host { port } => format!("port {port} of this server"),
        To::Redirect(to) => format!("a redirect to {to}"),
    }
}

/// What a step made, so that it can be unmade.
#[derive(Debug)]
enum Made {
    Route,
    App(String),
    ForeignApp(Value),
    Domain(String),
    Rule,
    Record { id: String, was: Option<Value> },
    ForeignRule { tunnel: String, rule: Value },
    Proxy,
}

/// A new directory in the archive for what a change replaces.
fn archive(cx: &Cx<'_>, name: &str) -> PathBuf {
    cx.state.archive().join("routes").join(format!("{}-{name}", crate::archive::stamp_at(unix(cx.host.as_ref()))))
}

fn keep_copy(host: &dyn Host, dir: &Path, file: &str, what: &Value) -> Result<(), String> {
    host.create_dir_all(dir, 0o700).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    let text = serde_json::to_vec_pretty(what).unwrap_or_default();
    host.write(&dir.join(file), &text, 0o600).map_err(|e| format!("cannot write into {}: {e}", dir.display()))
}

/// Make the name. Protection first, the route in the proxy last; when a step fails, what this run
/// made is unmade in reverse order and what it replaced is put back. Returns what was done.
pub fn apply(cx: &Cx<'_>, opened: &Opened, plan: &Plan) -> Result<Vec<String>, String> {
    let host = cx.host;
    let server = cx.loaded.config.server.name.as_str();
    let api = Api::new(host, plan.token.clone());
    let account = Account { api: &api, id: &plan.zone.account, server };
    let mut pieces = Pieces::load(cx.db);
    let mut made: Vec<Made> = Vec::new();
    let mut done = Vec::new();
    let result = {
        let _because = pieces::because(format!("you said yes to the public name {}", plan.entry.name));
        make(cx, opened, plan, &account, &mut pieces, &mut made, &mut done)
    };
    let Err(why) = result else {
        let mut book = Book::load(cx.db);
        let new = book.entry(&plan.entry.name).is_none();
        // what the user's settings were is a change of its own, also where nothing at Cloudflare moved
        if let Some(change) = plan.was.as_ref().and_then(|was| super::settings_changed(was, &plan.entry, &plan.why)) {
            crate::talk::changed(host.as_ref(), change);
        }
        book.put(plan.entry.clone());
        if new {
            book.note(unix(host.as_ref()), &plan.entry.name, true);
        }
        book.save(cx.db);
        return Ok(done);
    };
    // back, in reverse: the route in the proxy first, the sign-in last
    let _because =
        pieces::because(format!("a later step of making {} failed ({why}), so it is taken back", plan.entry.name));
    let mut undone = Vec::new();
    let name = plan.entry.name.as_str();
    // a step whose answer was lost may have made its piece all the same: it is taken back too
    if let Some(noted) = pieces.route(name).cloned() {
        let mut route = noted.clone();
        if account.find_unnoted(&mut route).is_ok() {
            let apps = route.app.iter().chain(route.open.iter().filter_map(|o| o.id.as_ref()));
            let known =
                |id: &String| noted.app.as_ref() == Some(id) || noted.open.iter().any(|o| o.id.as_ref() == Some(id));
            made.extend(apps.filter(|id| !known(id)).cloned().map(Made::App));
            if noted.record.is_none() {
                made.extend(route.record.map(|id| Made::Record { id, was: None }));
            }
        }
    }
    for step in made.into_iter().rev() {
        let (what, back): (String, Result<(), String>) = match step {
            Made::Proxy => (
                "the route in the proxy taken away".to_string(),
                opened.proxy.remove(name).map(|_| ()).map_err(|e| e.to_string()),
            ),
            Made::ForeignRule { tunnel, rule } => (
                format!("the rule of {name} put back in the other tunnel"),
                account.put_back_rule(host.as_ref(), &tunnel, &rule),
            ),
            Made::Record { id, was: Some(was) } => {
                let change = json!({ "type": was["type"], "name": was["name"], "content": was["content"], "proxied": was["proxied"], "ttl": was["ttl"], "comment": was["comment"] });
                pieces.route_mut(name).record = None;
                (
                    format!("the DNS record of {name} as it was"),
                    api.patch_record(&plan.zone.id, &id, &change).map(|_| ()).map_err(|e| e.to_string()),
                )
            }
            Made::Record { id, was: None } => {
                pieces.route_mut(name).record = None;
                (format!("the DNS record of {name} deleted"), gone(api.delete_record(&plan.zone.id, &id)))
            }
            Made::Domain(domain) => {
                pieces.domains.retain(|d| d.name != domain);
                let tunnel = pieces.tunnel.clone().unwrap_or_default();
                (
                    format!("the tunnel's rules for {domain} removed"),
                    account.remove_domain(host.as_ref(), &tunnel, &domain, true).map(|_| ()),
                )
            }
            Made::Rule => {
                let tunnel = pieces.tunnel.clone().unwrap_or_default();
                (
                    format!("the tunnel's rule for {name} removed"),
                    account.remove_rule(host.as_ref(), &tunnel, name, true).map(|_| ()),
                )
            }
            // what was there before is back before moi's own goes
            Made::ForeignApp(app) => (
                format!("the Access application \"{}\" made again", app["name"].as_str().unwrap_or_default()),
                api.create_access(account.id, "apps", &pieces::app_to_send(&app))
                    .map(|_| ())
                    .map_err(|e| e.to_string()),
            ),
            Made::App(id) => {
                let route = pieces.route_mut(name);
                if route.app.as_deref() == Some(id.as_str()) {
                    route.app = None;
                }
                route.open.retain(|o| o.id.as_deref() != Some(id.as_str()));
                ("an Access application of moi's deleted".to_string(), gone(api.delete_access(account.id, "apps", &id)))
            }
            Made::Route => {
                pieces.routes.retain(|r| r.hostname != name);
                pieces.save(cx.db);
                let mut say = Saying { dry_run: false, said: Vec::new() };
                let left = crate::cloudflare::leave::leave_tunnel(cx, &account, &mut pieces, &mut say);
                undone.extend(say.said);
                ("the name forgotten".to_string(), left)
            }
        };
        match back {
            Ok(()) => {
                crate::talk::changed(
                    host.as_ref(),
                    Change::new(
                        if what.contains("proxy") { Place::Proxy } else { Place::Cloudflare },
                        what.clone(),
                        format!("a later step of making {name} failed ({why}), so it is taken back"),
                    )
                    .before("made in this run")
                    .after("as before the run")
                    .undo(format!("none needed: it is as before; `moi route add --name {name}` tries again")),
                );
                undone.push(what);
            }
            Err(e) => undone.push(format!("NOT undone ({what}): {e}")),
        }
        pieces.save(cx.db);
    }
    Err(format!(
        "{why}\nWhat this run had made was undone:\n{}",
        undone.iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
    ))
}

/// Take the name out of the tunnels of others that the user agreed to replace: from then on they
/// lead nowhere for it.
fn off_the_air(
    host: &dyn Host,
    account: &Account<'_>,
    plan: &Plan,
    kept: &Path,
    made: &mut Vec<Made>,
    done: &mut Vec<String>,
) -> Result<(), String> {
    for foreign in &plan.replace {
        if let Foreign::Rule { tunnel: other, rule, .. } = foreign {
            keep_copy(host, kept, &format!("tunnel-rule-{other}.json"), rule)?;
            account.remove_rule(host, other, &plan.entry.name, true)?;
            made.push(Made::ForeignRule { tunnel: other.clone(), rule: rule.clone() });
            done.push(format!("the copy of {} is in {}", foreign.describe(), kept.display()));
        }
    }
    Ok(())
}

/// Delete the Access applications of others on the name that the user agreed to replace, with a
/// copy of each in the archive.
fn foreign_apps(
    host: &dyn Host,
    account: &Account<'_>,
    plan: &Plan,
    kept: &Path,
    made: &mut Vec<Made>,
) -> Result<(), String> {
    for foreign in &plan.replace {
        if let Foreign::App(app) = foreign {
            let id = app["id"].as_str().unwrap_or_default();
            keep_copy(host, kept, &format!("access-application-{id}.json"), app)?;
            gone(account.api.delete_access(account.id, "apps", id))?;
            made.push(Made::ForeignApp(app.clone()));
            crate::talk::changed(
                host,
                Change::new(
                    Place::Cloudflare,
                    format!("Access application \"{}\"", app["name"].as_str().unwrap_or_default()),
                    format!("you said yes to moi's sign-in replacing it on {}", plan.entry.name),
                )
                .before(foreign.describe())
                .copy(kept.join(format!("access-application-{id}.json")).display().to_string())
                .undo(crate::undo::command(crate::undo::Action::CloudflareAccess {
                    kind: "apps".into(),
                    copy: kept.join(format!("access-application-{id}.json")).display().to_string(),
                })),
            );
        }
    }
    Ok(())
}

/// The route of the name in the proxy.
fn proxy_leads(cx: &Cx<'_>, opened: &Opened, plan: &Plan, kept: &Path, made: &mut Vec<Made>) -> Result<(), String> {
    let (host, entry) = (cx.host, &plan.entry);
    let name = entry.name.as_str();
    let route = entry.route();
    let applied = if plan.over.is_some() { opened.proxy.put_over(&route, kept) } else { opened.proxy.put(&route) };
    let applied = applied.map_err(|e| format!("the route in the proxy could not be written: {e}"))?;
    if applied.changed {
        made.push(Made::Proxy);
        let mut change = Change::new(
            Place::Proxy,
            format!("route {name} in the reverse proxy {}", opened.found.container),
            format!("you said yes to the public name {name}"),
        )
        .after(format!("{name} → {}, over HTTPS only", to_words(&entry.to)))
        .undo(format!("`moi route remove {name}`"));
        if let Some(what) = &plan.over {
            change = change.before(format!("{what} (not moi's)")).copy(kept.display().to_string());
        }
        crate::talk::changed(host.as_ref(), change);
    }
    if !applied.in_force {
        return Err(format!(
            "the reverse proxy does not answer for {name}: {}",
            applied.why_not.unwrap_or_else(|| "no reason was found".to_string())
        ));
    }
    Ok(())
}

/// No route of moi's in the proxy for a name the tunnel leads straight to its service.
fn proxy_lets_go(cx: &Cx<'_>, opened: &Opened, name: &str) -> Result<(), String> {
    let applied = opened.proxy.remove(name).map_err(|e| format!("the route in the proxy could not be removed: {e}"))?;
    if applied.changed {
        crate::talk::changed(
            cx.host.as_ref(),
            Change::new(
                Place::Proxy,
                format!("route {name} in the reverse proxy {}", opened.found.container),
                format!("the tunnel leads {name} straight to its service on this server"),
            )
            .before(format!("{name} → a port of this server"))
            .undo("none needed: the name works as before, one hop shorter"),
        );
    }
    Ok(())
}

fn make(
    cx: &Cx<'_>,
    opened: &Opened,
    plan: &Plan,
    account: &Account<'_>,
    pieces: &mut Pieces,
    made: &mut Vec<Made>,
    done: &mut Vec<String>,
) -> Result<(), String> {
    let host = cx.host;
    let api = account.api;
    let entry = &plan.entry;
    let name = entry.name.as_str();
    let kept = archive(cx, name);
    // whether somebody else's rules for the name are gone already
    let mut off = false;
    pieces.account.clone_from(&plan.zone.account);
    if entry.who == Who::Me {
        pieces.email = Some(plan.email.clone());
    }
    // the name first: whatever is made from here on, `remove` knows what it was for
    if pieces.route(name).is_none() {
        made.push(Made::Route);
    }
    {
        let route = pieces.route_mut(name);
        route.service.clone_from(&plan.service);
        route.zone.clone_from(&plan.zone.id);
        route.through_proxy = !entry.direct;
        if entry.who == Who::Me {
            route.app_kind = pieces::SIGN_IN.to_string();
        }
    }
    pieces.save(cx.db);

    account.ensure_tunnel(pieces, true)?;
    pieces.save(cx.db);
    let tunnel_id = pieces.tunnel.clone().unwrap_or_default();
    let tunnel_secret =
        api.tunnel_token(account.id, &tunnel_id).map_err(|e| format!("the tunnel's secret cannot be read: {e}"))?;
    done.extend(tunnel::connect(host, &tunnel_secret)?);
    // started is not connected: no sign-in, rule or record before it is
    tunnel::wait_connected(host)?;

    // the sign-in and the applications: in force before anything leads to the app
    let wanted = open_apps(entry);
    if entry.who == Who::Me {
        let (pin, _) = account.ensure_otp(pieces, true)?;
        pieces.save(cx.db);
        account.ensure_only_me(pieces, true)?;
        pieces.save(cx.db);
        let only_me = pieces.only_me.clone().unwrap_or_default();
        let mut app = pieces.route(name).and_then(|r| r.app.clone());
        let mut was = account.ensure_app(name, &mut app, &only_me, &pin, true);
        // Cloudflare may take one application for a name only. Then moi's cannot stand next to
        // somebody else's, and the name goes off the air instead: the other tunnel's rule first, so
        // that nothing leads to the app, then the old application, then moi's
        let others = plan.replace.iter().any(|f| matches!(f, Foreign::App(_)));
        if let (Err(refused), true, None) = (&was, others, &app) {
            done.push(format!(
                "Cloudflare takes no second Access application for {name} ({refused}): the name answers nobody for a moment, until moi's stands"
            ));
            off_the_air(host.as_ref(), account, plan, &kept, made, done)?;
            off = true;
            foreign_apps(host.as_ref(), account, plan, &kept, made)?;
            was = account.ensure_app(name, &mut app, &only_me, &pin, true);
        }
        pieces.route_mut(name).app.clone_from(&app);
        pieces.save(cx.db);
        if was? == Was::Missing {
            made.extend(app.map(Made::App));
        }
        if !wanted.is_empty() {
            account.ensure_public_api(pieces, true)?;
            pieces.save(cx.db);
        }
        let everybody = pieces.public_api.clone().unwrap_or_default();
        let before = pieces.route(name).map(|r| r.open.clone()).unwrap_or_default();
        for mut open in wanted.clone() {
            open.id = before.iter().find(|o| o.name == open.name).and_then(|o| o.id.clone());
            let was = account.ensure_open(&mut open, &everybody, true);
            let route = pieces.route_mut(name);
            route.open.retain(|o| o.name != open.name);
            route.open.push(open.clone());
            pieces.save(cx.db);
            if was? == Was::Missing {
                made.extend(open.id.clone().map(Made::App));
            }
        }
    }
    // somebody else's applications on the name go now that moi's stands
    if !off {
        foreign_apps(host.as_ref(), account, plan, &kept, made)?;
    }

    if entry.direct {
        // a rule of its own, before the domain's two
        if account.put_rule(host.as_ref(), &tunnel_id, name, &plan.service, true)? {
            made.push(Made::Rule);
        }
    } else {
        // the tunnel leads the domain's names to the proxy
        let domain = Domain { name: plan.zone.name.clone(), service: plan.service.clone() };
        let known = pieces.domains.iter().any(|d| d.name == domain.name);
        pieces.domains.retain(|d| d.name != domain.name);
        pieces.domains.push(domain.clone());
        if !known {
            made.push(Made::Domain(domain.name.clone()));
        }
        pieces.save(cx.db);
        account.put_domain(host.as_ref(), &tunnel_id, &domain, true)?;
    }

    // the record: a CNAME to somebody's tunnel becomes moi's in place, so the name never stops resolving
    let mut route = pieces.route(name).cloned().unwrap_or_default();
    let had = route.record.clone();
    let mut was = None;
    for foreign in &plan.replace {
        if let Foreign::Record(old) = foreign {
            let id = old["id"].as_str().unwrap_or_default();
            keep_copy(host.as_ref(), &kept, &format!("dns-record-{id}.json"), old)?;
            if was.is_none() {
                route.record = Some(id.to_string());
                was = Some(old.clone());
                done.push(format!("the copy of {} is in {}", foreign.describe(), kept.display()));
            } else {
                gone(api.delete_record(&route.zone, id))?;
                crate::talk::changed(
                    host.as_ref(),
                    Change::new(
                        Place::Cloudflare,
                        format!("DNS record {name}"),
                        format!("you said yes to moi's pieces replacing what was on {name}, and a CNAME stands alone on a name"),
                    )
                    .before(pieces::describe_record(old))
                    .copy(kept.join(format!("dns-record-{id}.json")).display().to_string())
                    .undo(crate::undo::command(crate::undo::Action::CloudflareRecord {
                        zone: route.zone.clone(),
                        made: None,
                        before: Some(old.clone()),
                    })),
                );
            }
        }
    }
    let record = account.ensure_record(&mut route, &tunnel_id, true);
    pieces.route_mut(name).record.clone_from(&route.record);
    pieces.save(cx.db);
    if record? != Was::Right
        && let (Some(id), true) = (route.record.clone(), had.is_none())
    {
        made.push(Made::Record { id, was });
    }
    // the old way stays until the name is answered by the new one
    if !off {
        off_the_air(host.as_ref(), account, plan, &kept, made, done)?;
    }

    // last: the route in the proxy, or, for a name that does not go through it, none
    if entry.direct {
        proxy_lets_go(cx, opened, name)?;
    } else {
        proxy_leads(cx, opened, plan, &kept, made)?;
    }

    // an entry that was changed: what it no longer needs goes, after everything else stands
    let route = pieces.route(name).cloned().unwrap_or_default();
    for old in route.open.iter().filter(|o| !wanted.iter().any(|w| w.name == o.name)) {
        if let Some(id) = &old.id {
            gone(api.delete_access(account.id, "apps", id))?;
            crate::talk::changed(
                host.as_ref(),
                Change::new(
                    Place::Cloudflare,
                    format!("Access application \"{}\"", old.name),
                    format!("its paths of {name} are no longer to be open to everybody"),
                )
                .before(format!("no sign-in for {}", old.addresses.join(", ")))
                .undo(format!(
                    "`moi route edit {name} --public {}` opens them again",
                    route
                        .open
                        .iter()
                        .flat_map(|open| open.addresses.iter())
                        .map(|address| address.split_once('/').map_or("/".to_string(), |(_, path)| format!("/{path}")))
                        .collect::<Vec<_>>()
                        .join(",")
                )),
            );
        }
    }
    pieces.route_mut(name).open.retain(|o| wanted.iter().any(|w| w.name == o.name));
    if entry.who == Who::Anyone
        && let Some(id) = route.app.clone()
    {
        gone(api.delete_access(account.id, "apps", &id))?;
        let route = pieces.route_mut(name);
        route.app = None;
        route.app_kind = String::new();
        crate::talk::changed(
            host.as_ref(),
            Change::new(
                Place::Cloudflare,
                format!("Access application \"{}\"", pieces::app_name(name)),
                format!("you said anyone may open {name}"),
            )
            .before(format!("a sign-in in front of {name}"))
            .undo(format!("`moi route edit {name} --who me`")),
        );
    }
    pieces.save(cx.db);
    Ok(())
}

/// The public names a route of moi's leads to an app, and moi has no record of.
pub(super) fn unrecorded(proxy: &dyn crate::proxy::Proxy, book: &Book) -> Vec<String> {
    let made = proxy.list().unwrap_or_default().into_iter().filter_map(|n| match n.owner {
        Owner::Moi(key) if key.starts_with("public:") => Some(n.host),
        _ => None,
    });
    made.filter(|name| book.entry(name).is_none()).collect()
}

/// Take a public name away, at once: the route in the proxy first, then the record, the
/// applications, and with the domain's last name its rules, with the tunnel's last name the tunnel.
pub fn remove(cx: &Cx<'_>, opened: &Opened, name: &str, may_ask: bool) -> Result<Vec<String>, Error> {
    let host = cx.host;
    let server = cx.loaded.config.server.name.as_str();
    let mut book = Book::load(cx.db);
    let mut pieces = Pieces::load(cx.db);
    let known = book.entry(name).is_some_and(|e| e.public)
        || pieces.route(name).is_some()
        || unrecorded(opened.proxy.as_ref(), &book).iter().any(|n| n == name);
    // what `moi route add` was given is the container: its one public name is meant
    let of_container: Vec<String> =
        book.names.iter().filter(|e| e.public && e.container == name).map(|e| e.name.clone()).collect();
    let name = match of_container.as_slice() {
        _ if known => name,
        [one] => one.as_str(),
        [] => {
            let meant = book.names.iter().find(|e| e.public && e.name.starts_with(&format!("{name}.")));
            return Err(Error::Usage(match meant {
                Some(entry) => format!(
                    "{name} is not a public name of moi's, and nothing was removed: did you mean {}? `moi route remove {}` takes it away",
                    entry.name, entry.name
                ),
                None => format!(
                    "{name} is not a public name of moi's, and the container {name} has none (`moi route list` shows them)"
                ),
            }));
        }
        several => {
            return Err(Error::Usage(format!(
                "the container {name} has {} public names, and nothing was removed: `moi route remove` with one of {}",
                several.len(),
                several.join(", ")
            )));
        }
    };
    let mut done = Vec::new();
    // the one command that makes it again as it is, read before anything goes
    let again = book
        .entry(name)
        .filter(|e| e.public)
        .map_or_else(|| format!("`moi route add --name {name}`"), super::Entry::add_command);
    // first: nothing leads to the app any more
    let applied = opened.proxy.remove(name).map_err(|e| Error::Usage(e.to_string()))?;
    if !applied.in_force {
        return Err(Error::Usage(format!(
            "the proxy still answers for {name} ({}): nothing else was taken away, so the name is as protected as it was",
            applied.why_not.unwrap_or_default()
        )));
    }
    let why = format!("you took the public name {name} away (`moi route remove`)");
    if applied.changed {
        crate::talk::changed(
            host.as_ref(),
            Change::new(
                Place::Proxy,
                format!("route {name} in the reverse proxy {}", opened.found.container),
                why.clone(),
            )
            .before(format!("{name} → the app, over HTTPS"))
            // one whole command, as the record's line has it
            .undo(format!("{} makes it again, with its sign-in and record", again.as_str())),
        );
    }
    // forgotten before its sign-in goes: whatever stops the rest, the daemon never leads the name to the
    // app again, and what is left at Cloudflare is still in the pieces, for this command to take away
    let forget = |book: &mut Book| {
        if book.take(name).is_some() {
            book.note(unix(host.as_ref()), name, false);
            book.save(cx.db);
        }
    };
    // where the tunnel leads straight to the service, the way in is its rule at Cloudflare, not the proxy
    let direct = pieces.route(name).is_some_and(|r| !r.through_proxy);
    if !direct {
        forget(&mut book);
    }
    if let Some(mut route) = pieces.route(name).cloned() {
        let secret = match token::stored(host.as_ref(), cx.loaded) {
            Some(secret) => secret,
            None => {
                let why = format!("{name} has pieces at Cloudflare, and the API token is gone");
                let typed = if may_ask {
                    token::request_for(host, &cx.loaded.paths, server, None, &why, &[token::Scope::Route])?
                } else {
                    None
                };
                let Some((secret, _)) = typed else {
                    if direct {
                        return Err(Error::Usage(format!(
                            "{why}, so nothing was taken away: `moi route remove {name}` at a terminal on this server asks for the token"
                        )));
                    }
                    return Err(Error::Usage(format!(
                        "{why}. The route in the reverse proxy is gone, so nothing reaches the app through {name}; its DNS record and sign-in at Cloudflare are still there: `moi route remove {name}` at a terminal on this server asks for the token and takes them away"
                    )));
                };
                token::kept(host.as_ref(), &cx.loaded.paths)?;
                secret
            }
        };
        let api = Api::new(host, secret);
        let account = Account { api: &api, id: &pieces.account.clone(), server };
        let mut say = Saying { dry_run: false, said: Vec::new() };
        let usage = Error::Usage;
        let _because = pieces::because(why.clone());
        let deleted = |what: String, before: String| {
            crate::talk::changed(
                host.as_ref(),
                Change::new(Place::Cloudflare, what, why.clone())
                    .before(before)
                    .undo(format!("{} makes the name again, with its sign-in and record", again.as_str())),
            );
        };
        if direct && let Some(tunnel) = pieces.tunnel.clone() {
            account.remove_rule(host.as_ref(), &tunnel, name, true).map_err(usage)?;
            forget(&mut book);
        }
        account.find_unnoted(&mut route).map_err(usage)?;
        if let Some(id) = &route.record {
            gone(api.delete_record(&route.zone, id)).map_err(usage)?;
            deleted(
                format!("DNS record {name}"),
                format!("CNAME → the tunnel {} (proxied)", pieces::tunnel_name(server)),
            );
        }
        for open in &route.open {
            if let Some(id) = &open.id {
                gone(api.delete_access(account.id, "apps", id)).map_err(usage)?;
                deleted(
                    format!("Access application \"{}\"", open.name),
                    format!("no sign-in for {}", open.addresses.join(", ")),
                );
            }
        }
        if let Some(id) = &route.app {
            gone(api.delete_access(account.id, "apps", id)).map_err(usage)?;
            deleted(
                format!("Access application \"{}\"", pieces::app_name(name)),
                format!("the sign-in in front of {name}"),
            );
        }
        pieces.routes.retain(|r| r.hostname != name);
        pieces.save(cx.db);
        // the domain's rules go with its last name, unless its wildcard record leads through them
        let still = |domain: &str| pieces.uses_domain(domain);
        let idle: Vec<String> = pieces.domains.iter().map(|d| d.name.clone()).filter(|d| !still(d)).collect();
        for domain in idle {
            if let Some(tunnel) = pieces.tunnel.clone() {
                account.remove_domain(host.as_ref(), &tunnel, &domain, true).map_err(usage)?;
            }
            pieces.domains.retain(|d| d.name != domain);
            pieces.save(cx.db);
        }
        crate::cloudflare::leave::leave_tunnel(cx, &account, &mut pieces, &mut say).map_err(usage)?;
        done.extend(say.said);
    }
    Ok(done)
}
