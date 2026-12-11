//! A public name for an app: the record, the applications of Cloudflare Access and the tunnel's rules
//! at Cloudflare, and last the route in the proxy; taken away in the reverse order. [`plan`] asks and
//! checks and changes nothing; [`apply`] makes, and undoes what it made when a step fails; [`remove`]
//! takes a name away (ARCHITECTURE.md § Routes, Public names).
//!
//! The order is the protection: the application that asks for the sign-in is in force before
//! anything leads to the app, and the route in the proxy goes first when the name goes.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Value, json};

use super::{Book, Cx, Entry, Opened, Who, below, only_paths_of, paths_of, unix};
use crate::cloudflare::pieces::{self, Account, Domain, Foreign, Open, Pieces, Was};
use crate::cloudflare::{Api, ApiError, Zone, token, tunnel};
use crate::config::Secret;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::Host;
use crate::proxy::{Owner, To};
use crate::ssh::{Saying, gone};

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
    /// The entry that is being changed: its values are the defaults, and that it exists is no error.
    pub editing: Option<Entry>,
}

/// Everything `apply` needs, found and agreed.
#[derive(Debug, Clone)]
pub struct Plan {
    pub entry: Entry,
    pub zone: Zone,
    pub token: Secret,
    /// The owner's address, for "Only me".
    pub email: String,
    /// What sits on the name at Cloudflare and goes, after a yes.
    pub replace: Vec<Foreign>,
    /// Whose route in the proxy moi's answers in place of, after a yes.
    pub over: Option<String>,
    /// Where the tunnel's connector reaches the proxy.
    pub service: String,
    /// What will be made, for a person to read.
    pub lines: Vec<String>,
}

/// How planning ended.
#[derive(Debug, Clone)]
pub enum Planned {
    Go(Box<Plan>),
    /// Nothing is made, and why; the bool says whether that is what the owner chose.
    Stop(String, bool),
}

fn stop<T>(why: impl Into<String>) -> Result<Planned, T> {
    Ok(Planned::Stop(why.into(), false))
}

/// A question with a default: Enter takes it. Nobody to ask: the default.
fn ask(host: &dyn Host, asked: &Asked, question: &str, default: &str) -> String {
    if asked.yes || !host.at_terminal() {
        return default.to_string();
    }
    let shown = if default.is_empty() { "none" } else { default };
    let answer = host.ask(&format!("{question} [{shown}]: "), Duration::from_secs(600)).ok().flatten();
    match answer.as_deref().map(str::trim) {
        Some("") | None => default.to_string(),
        Some(answer) => answer.to_string(),
    }
}

/// A question only a person answers: `--yes` does not, and without a terminal it is a no.
/// A question about what is another's, put only to a person: `None` when nobody is there to ask.
fn agreed(host: &dyn Host, question: &str) -> Option<bool> {
    if !host.at_terminal() {
        return None;
    }
    let answer = host.ask(question, Duration::from_secs(600)).ok().flatten()?;
    Some(answer.trim().starts_with(['y', 'Y']))
}

/// The owner said no.
fn left_alone() -> Result<Planned, Error> {
    Ok(Planned::Stop("nothing was changed".to_string(), true))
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
        // a port the owner names is where the page is, also where no page was found by asking: it
        // is written down, and the name on the LAN follows it
        if let (Some(wanted), Some(port)) = (&asked.container, asked.port)
            && let Some(one) = seen.iter().find(|s| s.container == *wanted && s.to.is_none() && s.quiet)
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
                return stop(
                    "which container gets the name? `moi route add <container>` (`moi route list` shows them)",
                );
            }
            None => {
                let list: Vec<String> = with_page.iter().map(|s| format!("  {}", s.container)).collect();
                let question =
                    format!("Containers with a web page:\n{}\nWhich one gets a public name? ", list.join("\n"));
                host.ask(&question, Duration::from_secs(600)).ok().flatten().unwrap_or_default().trim().to_string()
            }
        };
        let found = seen.iter().find(|s| {
            s.container == wanted
                || s.name.as_deref() == Some(wanted.as_str())
                || s.name.as_deref().and_then(|n| n.split('.').next()) == Some(wanted.as_str())
        });
        let Some(one) = found else {
            return stop(format!("there is no container {wanted} (`moi route list --all` shows every one)"));
        };
        let Some(to) = one.to.clone() else {
            let why = one.why_not.clone().unwrap_or_else(|| "no web page was found on its ports".into());
            return stop(format!("{} cannot get a name: {why}", one.container));
        };
        let app = one.app.map_or_else(|| crate::monitors::capital_case(&one.container), |app| app.name.to_string());
        (one.container.clone(), to, app, one.health.unwrap_or_default().to_string(), one.app)
    };
    book.save(cx.db);

    // the domain and the token that may work in it
    let domain = asked.domain.clone().or_else(|| config.cloudflare.domain.clone()).or_else(|| {
        (!asked.yes && host.at_terminal())
            .then(|| {
                let question = "A public name needs a domain of yours at Cloudflare. Which domain (Enter to stop)? ";
                host.ask(question, Duration::from_secs(600)).ok().flatten()
            })
            .flatten()
            .map(|a| a.trim().to_lowercase())
            .filter(|a| !a.is_empty())
    });
    let Some(domain) = domain else {
        return stop(
            "this server has no public domain, so nothing gets a public name: on this server, at a terminal, sudo moi init domain asks for it and tries it",
        );
    };
    let mut found = match token::stored(host.as_ref(), cx.loaded) {
        Some(secret) => match token::try_it(host, &Api::new(host, secret.clone()), &secret, Some(&domain)) {
            Ok(trial) => Ok((secret, trial)),
            Err(ApiError::Unauthorized) => {
                Err(format!("Cloudflare does not accept the API token (secret {})", token::SECRET))
            }
            Err(e) => return stop(e.to_string()),
        },
        None => Err("a public name needs a Cloudflare API token".to_string()),
    };
    if let Ok((_, trial)) = &found
        && let Some(why) = trial.why_not(Some(&domain))
    {
        found = Err(why);
    }
    let (secret, trial) = match found {
        Ok(found) => found,
        Err(why) => {
            let typed = if asked.yes { None } else { token::ask(host, &cx.loaded.paths, server, Some(&domain), &why)? };
            match typed {
                Some(found) => found,
                None => {
                    return stop(format!(
                        "{why}. `moi route add` at a terminal asks for the token and shows where it is made, with these permissions:\n{}",
                        token::permissions()
                    ));
                }
            }
        }
    };
    let Some(zone) = trial.zone.clone() else {
        return stop(format!("the token sees no zone for {domain}: add the domain to Cloudflare first"));
    };
    let api = Api::new(host, secret.clone());
    let pieces = Pieces::load(cx.db);
    if !pieces.account.is_empty() && pieces.account != zone.account {
        return stop(format!(
            "{} is in another Cloudflare account than the one moi's tunnel is in: use a name in that account",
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
    let name = asked.name.clone().unwrap_or_else(|| ask(host.as_ref(), asked, "Its public name", &default));
    let name = name.trim().to_lowercase();
    let name = if name.contains('.') { name } else { format!("{name}.{}", zone.name) };
    if !name.split('.').all(host_label) {
        return stop(format!("`{name}` is not a host name"));
    }
    if name != zone.name && !name.ends_with(&format!(".{}", zone.name)) {
        return stop(format!("{name} is not in {}, the domain the token works in", zone.name));
    }
    if editing.is_none() && book.entry(&name).is_some_and(|e| e.public) {
        return stop(format!("{name} is a name of moi's already: `moi route edit {name}` changes it"));
    }

    // the port
    let to = match (&target, asked.port) {
        (To::Container { name, .. }, Some(port)) => To::Container { name: name.clone(), port },
        (To::Host { .. }, Some(port)) => To::Host { port },
        (To::Container { name: at, port }, None) if !asked.yes && host.at_terminal() && asked.on_host.is_none() => {
            let typed = ask(host.as_ref(), asked, "The port of its page", &port.to_string());
            match typed.parse::<u16>().ok().filter(|p| *p != 0) {
                Some(port) => To::Container { name: at.clone(), port },
                None => return stop(format!("`{typed}` is not a port")),
            }
        }
        (to, _) => to.clone(),
    };

    // who may open it
    let was = editing.map(|e| e.who);
    let who = match asked.who {
        Some(who) => who,
        None => {
            let default = if was == Some(Who::Anyone) { "anyone" } else { "me" };
            match ask(
                host.as_ref(),
                asked,
                "Who may open it: only me (a sign-in at Cloudflare first), or anyone? me/anyone",
                default,
            )
            .to_lowercase()
            .as_str()
            {
                "anyone" | "a" => Who::Anyone,
                "me" | "m" | "only me" => Who::Me,
                other => return stop(format!("`{other}` is neither `me` nor `anyone`")),
            }
        }
    };
    let account = Account { api: &api, id: &zone.account, server };
    let mut email = String::new();
    if who == Who::Me {
        if let Err(e) = api.organization(account.id) {
            if !matches!(e, ApiError::NotFound | ApiError::Other(_)) {
                return stop(format!("the Zero Trust organisation cannot be looked at: {e}"));
            }
            return stop(format!(
                "{}Then `moi route add` again (or `--who anyone` for a name without a sign-in)",
                crate::ssh::organisation_steps(server)
            ));
        }
        let known = match pieces.email.clone() {
            Some(known) => Some(known),
            None => account.only_me_email(pieces.only_me.as_deref()).map_err(Error::Usage)?,
        };
        email = match asked.email.clone().or(known) {
            Some(email) => email,
            None => {
                let question =
                    "Your e-mail address (Cloudflare sends the sign-in code there; it is the only one let in)";
                ask(host.as_ref(), asked, question, "")
            }
        };
        if !email.contains('@') {
            return stop(
                "only you may open it, and moi does not know your e-mail address yet: run the same command again at a terminal on this server, and it asks for it",
            );
        }
    }

    // health and paths
    let list = |flag: &Option<String>, question: &str, default: &[String]| -> Result<Vec<String>, String> {
        match flag {
            Some(text) => paths_of(text),
            None => paths_of(&ask(host.as_ref(), asked, question, &default.join(" "))),
        }
    };
    let strings = |paths: &[&str]| paths.iter().map(ToString::to_string).collect::<Vec<String>>();
    let default_health = editing.map_or(table_health, |e| e.health.clone());
    let health = asked.health.clone().unwrap_or_else(|| {
        ask(host.as_ref(), asked, "The path that says whether it is well (`none` for none)", &default_health)
    });
    let health = match health.trim() {
        "" | "none" | "-" => String::new(),
        path if path.starts_with('/') => path.to_string(),
        other => return stop(format!("`{other}` is not a path: write it like /health")),
    };
    let defaults = |of: fn(&Entry) -> &Vec<String>, table: Vec<String>| editing.map_or(table, |e| of(e).clone());
    let table_open = table.filter(|_| asked.on_host.is_none()).map(|app| strings(app.public)).unwrap_or_default();
    let table_blocked = table.map(|app| strings(app.blocked)).unwrap_or_default();
    let open = if who == Who::Me {
        let question = "Paths other programs reach without the sign-in (they get no protection from Access and no line in its log)";
        match list(&asked.open, question, &defaults(|e| &e.open, table_open)) {
            Ok(open) => open,
            Err(why) => return stop(why),
        }
    } else {
        Vec::new()
    };
    let blocked = match list(
        &asked.blocked,
        "Paths nobody reaches through this name",
        &defaults(|e| &e.blocked, table_blocked),
    ) {
        Ok(blocked) => blocked,
        Err(why) => return stop(why),
    };
    let only_default = defaults(|e| &e.only, Vec::new()).join(" ");
    let only = match &asked.only {
        Some(text) => only_paths_of(text),
        None => only_paths_of(&ask(
            host.as_ref(),
            asked,
            "Only these paths and nothing else (`none`: every path; `/` alone is the first page)",
            &only_default,
        )),
    };
    let only = match only {
        Ok(only) => only,
        Err(why) => return stop(why),
    };
    if !only.is_empty() && !blocked.is_empty() {
        return stop(
            "a name lets only some paths through or refuses some, not both: with `--only`, every other path is refused already",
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
    let keyword = asked.keyword.clone().or_else(|| match editing {
        Some(entry) => entry.keyword.clone(),
        None => table.filter(|app| app.health == health).and_then(|app| app.answer).map(str::to_string),
    });

    // video: what Cloudflare's terms say, once
    if table.is_some_and(|app| app.large) && editing.is_none() {
        let said = format!(
            "{app} serves video or other large files. Cloudflare's terms let plans below Enterprise serve those through its network only from its own paid services for them (Stream, Images, R2), and an account that streams through a tunnel can be limited or closed."
        );
        let answer = match asked.video {
            Some(video) => video,
            None if asked.yes || !host.at_terminal() => Video::Home,
            None => {
                let typed = host
                    .ask(
                        &format!("{said}\nGive it a public name all the same, or keep it at home only? [p/H] "),
                        Duration::from_secs(600),
                    )
                    .ok()
                    .flatten()
                    .unwrap_or_default();
                if typed.trim().starts_with(['p', 'P']) { Video::Public } else { Video::Home }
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
            let question = format!(
                "At home, shall AdGuard Home answer {name} with this server's own address, so that watching at home does not go through Cloudflare?\nThe name gets a certificate from Let's Encrypt for that. For a TV that does not accept it: `moi route edit {name} --at-home cloudflare`"
            );
            Some(!ask(host.as_ref(), asked, &question, "yes").to_lowercase().starts_with('n'))
        }
        (None, None) => None,
    };
    if home == Some(true) && !in_use {
        return stop(format!(
            "{name} can stay in the house on the way only where AdGuard Home answers for the house: `sudo moi init adguard` on this server sets it up"
        ));
    }

    let mut entry = Entry {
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
        over: editing.is_some_and(|e| e.over),
        problem: None,
        task: false,
        home,
    };
    if let Err(e) = entry.route().check() {
        return stop(e.to_string());
    }

    // what answers for the name in the proxy already
    let mut over = None;
    let names = match opened.proxy.list() {
        Ok(names) => names,
        Err(e) => return stop(e.to_string()),
    };
    for other in names.iter().filter(|n| n.host == name) {
        match &other.owner {
            Owner::Moi(key) if *key == entry.key() => {}
            Owner::Moi(key) => return stop(format!("{name} is moi's route {key} already")),
            Owner::Dokploy(application) => {
                return stop(format!(
                    "{name} is served by Dokploy's application {application} ({}): the name is Dokploy's. Take the domain off the application there, or give this app another name",
                    other.source
                ));
            }
            Owner::Other if entry.over => {}
            Owner::Other => {
                let what = format!("{} → {} ({})", other.host, other.to, other.source);
                let question = format!(
                    "{name} is answered in the proxy by a route moi did not make:\n    {what}\nShall moi's route answer in its place? [y/N] "
                );
                match agreed(host.as_ref(), &question) {
                    Some(true) => {}
                    Some(false) => return left_alone(),
                    None => {
                        return stop(format!(
                            "{name} is answered in the proxy by a route moi did not make ({what}); nothing was changed. `moi route add` at a terminal asks whether moi's replaces it"
                        ));
                    }
                }
                entry.over = true;
                over = Some(what);
            }
        }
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
            "{name} has a DNS record of its own for something else: {}. moi makes no name over it; choose another name, or delete the record at Cloudflare if nothing uses it",
            record.describe()
        ));
    }
    if !foreign.is_empty() {
        let list: Vec<String> = foreign.iter().map(|f| format!("    {}", f.describe())).collect();
        let question = format!(
            "{name} is set up at Cloudflare already, and not by moi:\n{}\nReplace it with moi's? (A copy is kept; moi's sign-in is in force before the old one goes.) [y/N] ",
            list.join("\n")
        );
        match agreed(host.as_ref(), &question) {
            Some(true) => {}
            Some(false) => return left_alone(),
            None => {
                return stop(format!(
                    "{name} is set up at Cloudflare already, and not by moi:\n{}\nNothing was changed. `moi route add` at a terminal asks whether moi's replaces it",
                    list.join("\n")
                ));
            }
        }
    }

    let Some((address, port)) = crate::proxy::https_door(docker, &opened.found) else {
        return stop(format!(
            "the HTTPS port of {} is not published on this server, so the tunnel's connector cannot reach it",
            opened.found.container
        ));
    };
    let service = format!("https://{address}:{port}");

    let mut lines = vec![format!(
        "{name} → {}",
        match &entry.to {
            To::Container { name, port } => format!("{name}:{port}"),
            To::Host { port } => format!("port {port} of this server"),
            To::Redirect(to) => to.clone(),
        }
    )];
    match who {
        Who::Me => lines.push(format!("only {email} opens it, after a one-time PIN from Cloudflare Access (the application \"{}\", policy \"{}\")", pieces::app_name(&name), pieces::ONLY_ME)),
        Who::Anyone => lines.push("anyone opens it: nothing stands in front of the app but its own sign-in".to_string()),
    }
    for app in open_apps(&entry) {
        lines.push(format!(
            "open to everybody, without Access in front and without a line in its log (the application \"{}\"): {}",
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
    lines.push(format!(
        "at Cloudflare: the record {name} to the tunnel {}, whose rules for {} and *.{} lead to the proxy ({service})",
        pieces::tunnel_name(server),
        zone.name,
        zone.name
    ));
    if config.monitors.kuma.enabled {
        lines.push(format!(
            "a monitor in Uptime Kuma on https://{name}{}",
            if entry.health.is_empty() { "/" } else { &entry.health }
        ));
    }
    if entry.home == Some(true) {
        lines.push("at home AdGuard Home answers it with this server's own address, with a certificate from Let's Encrypt: nothing goes through Cloudflare there".to_string());
    }
    for f in &foreign {
        lines.push(format!("replaced: {}", f.describe()));
    }
    if let Some(what) = &over {
        lines.push(format!("moi's route answers in place of {what}"));
    }
    Ok(Planned::Go(Box::new(Plan { entry, zone, token: secret, email, replace: foreign, over, service, lines })))
}

/// What a step made, so that it can be unmade.
#[derive(Debug)]
enum Made {
    Route,
    App(String),
    ForeignApp(Value),
    Domain(String),
    Record { id: String, was: Option<Value> },
    ForeignRule { tunnel: String, rule: Value },
    Proxy,
}

/// A new directory in the archive for what a change replaces.
fn archive(cx: &Cx<'_>, name: &str) -> PathBuf {
    cx.state.archive().join("routes").join(format!("{}-{name}", unix(cx.host.as_ref())))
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
    let result = make(cx, opened, plan, &account, &mut pieces, &mut made, &mut done);
    let Err(why) = result else {
        let mut book = Book::load(cx.db);
        let new = book.entry(&plan.entry.name).is_none();
        book.put(plan.entry.clone());
        if new {
            book.note(unix(host.as_ref()), &plan.entry.name, true);
        }
        book.save(cx.db);
        return Ok(done);
    };
    // back, in reverse: the route in the proxy first, the sign-in last
    let mut undone = Vec::new();
    let name = plan.entry.name.as_str();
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
                let left = crate::ssh::leave_tunnel(cx, &account, &mut pieces, &mut say);
                undone.extend(say.said);
                ("the name forgotten".to_string(), left)
            }
        };
        match back {
            Ok(()) => undone.push(what),
            Err(e) => undone.push(format!("NOT undone ({what}): {e}")),
        }
        pieces.save(cx.db);
    }
    Err(format!(
        "{why}\nWhat this run had made was undone:\n{}",
        undone.iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
    ))
}

/// Take the name out of the tunnels of others that the owner agreed to replace: from then on they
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
            done.push(format!("{} removed", foreign.describe()));
        }
    }
    Ok(())
}

/// Delete the Access applications of others on the name that the owner agreed to replace, with a
/// copy of each in the archive.
fn foreign_apps(
    host: &dyn Host,
    account: &Account<'_>,
    plan: &Plan,
    kept: &Path,
    made: &mut Vec<Made>,
    done: &mut Vec<String>,
) -> Result<(), String> {
    for foreign in &plan.replace {
        if let Foreign::App(app) = foreign {
            let id = app["id"].as_str().unwrap_or_default();
            keep_copy(host, kept, &format!("access-application-{id}.json"), app)?;
            gone(account.api.delete_access(account.id, "apps", id))?;
            made.push(Made::ForeignApp(app.clone()));
            done.push(format!("{} deleted (as it was: {})", foreign.describe(), kept.display()));
        }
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
    let server = account.server;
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
        route.through_proxy = true;
        if entry.who == Who::Me {
            route.app_kind = "self_hosted".to_string();
        }
    }
    pieces.save(cx.db);

    if account.ensure_tunnel(pieces, true)? == Was::Missing {
        done.push(format!("tunnel {} created", pieces::tunnel_name(server)));
    }
    pieces.save(cx.db);
    let tunnel_id = pieces.tunnel.clone().unwrap_or_default();
    let tunnel_secret =
        api.tunnel_token(account.id, &tunnel_id).map_err(|e| format!("the tunnel's secret cannot be read: {e}"))?;
    done.extend(tunnel::up(host, &cx.loaded.config.cloudflare.metrics, &tunnel_secret)?);

    // the sign-in and the applications: in force before anything leads to the app
    let wanted = open_apps(entry);
    if entry.who == Who::Me {
        let (pin, method) = account.ensure_otp(pieces, true)?;
        if method != Was::Right {
            done.push("the one-time PIN is a way to sign in to this account now".to_string());
        }
        pieces.save(cx.db);
        if account.ensure_only_me(pieces, true)? != Was::Right {
            done.push(format!("policy \"{}\": {}", pieces::ONLY_ME, plan.email));
        }
        pieces.save(cx.db);
        let only_me = pieces.only_me.clone().unwrap_or_default();
        let mut app = pieces.route(name).and_then(|r| r.app.clone());
        let mut was = account.ensure_app(name, "self_hosted", &mut app, &only_me, &pin, true);
        // Cloudflare may take one application for a name only. Then moi's cannot stand next to
        // somebody else's, and the name goes off the air instead: the other tunnel's rule first, so
        // that nothing leads to the app, then the old application, then moi's
        let others = plan.replace.iter().any(|f| matches!(f, Foreign::App(_)));
        if let (Err(refused), true, None) = (&was, others, &app) {
            done.push(format!(
                "Cloudflare takes no second application for {name} ({refused}): the name is off the air until moi's stands"
            ));
            off_the_air(host.as_ref(), account, plan, &kept, made, done)?;
            off = true;
            foreign_apps(host.as_ref(), account, plan, &kept, made, done)?;
            was = account.ensure_app(name, "self_hosted", &mut app, &only_me, &pin, true);
        }
        pieces.route_mut(name).app.clone_from(&app);
        pieces.save(cx.db);
        match was? {
            Was::Right => {}
            Was::Missing => {
                made.extend(app.map(Made::App));
                done.push(format!("Access application \"{}\" in front of the name", pieces::app_name(name)));
            }
            Was::Wrong(how) => {
                done.push(format!("Access application \"{}\" put right ({how})", pieces::app_name(name)))
            }
        }
        if !wanted.is_empty() {
            if account.ensure_public_api(pieces, true)? != Was::Right {
                done.push(format!("policy \"{}\": everybody, for single paths", pieces::PUBLIC_API));
            }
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
            match was? {
                Was::Right => {}
                Was::Missing => {
                    made.extend(open.id.clone().map(Made::App));
                    done.push(format!(
                        "Access application \"{}\": {} open to everybody",
                        open.name,
                        open.addresses.join(" ")
                    ));
                }
                Was::Wrong(how) => done.push(format!("Access application \"{}\" put right ({how})", open.name)),
            }
        }
    }
    // somebody else's applications on the name go now that moi's stands
    if !off {
        foreign_apps(host.as_ref(), account, plan, &kept, made, done)?;
    }

    // the tunnel leads the domain's names to the proxy
    let domain = Domain { name: plan.zone.name.clone(), service: plan.service.clone() };
    let known = pieces.domains.iter().any(|d| d.name == domain.name);
    pieces.domains.retain(|d| d.name != domain.name);
    pieces.domains.push(domain.clone());
    if !known {
        made.push(Made::Domain(domain.name.clone()));
    }
    pieces.save(cx.db);
    if account.put_domain(host.as_ref(), &tunnel_id, &domain, true)? {
        done.push(format!(
            "rules {0} and *.{0} → {1} (the visitor's name in the handshake)",
            domain.name, domain.service
        ));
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
            } else {
                gone(api.delete_record(&route.zone, id))?;
            }
            done.push(format!("{} replaced (as it was: {})", foreign.describe(), kept.display()));
        }
    }
    let record = account.ensure_record(&mut route, &tunnel_id, true);
    pieces.route_mut(name).record.clone_from(&route.record);
    pieces.save(cx.db);
    if record? != Was::Right {
        if let (Some(id), true) = (route.record.clone(), had.is_none()) {
            made.push(Made::Record { id, was });
        }
        done.push(format!("CNAME {name} → {}", pieces::tunnel_name(server)));
    }
    // the old way stays until the name is answered by the new one
    if !off {
        off_the_air(host.as_ref(), account, plan, &kept, made, done)?;
    }

    // last: the route in the proxy
    let route = entry.route();
    let applied = if plan.over.is_some() { opened.proxy.put_over(&route, &kept) } else { opened.proxy.put(&route) };
    let applied = applied.map_err(|e| format!("the route in the proxy could not be written: {e}"))?;
    if applied.changed {
        made.push(Made::Proxy);
    }
    if !applied.in_force {
        return Err(format!(
            "the proxy does not answer for {name}: {}",
            applied.why_not.unwrap_or_else(|| "no reason was found".to_string())
        ));
    }
    done.push(format!("route {name} in the proxy, over HTTPS only"));

    // an entry that was changed: what it no longer needs goes, after everything else stands
    let route = pieces.route(name).cloned().unwrap_or_default();
    for old in route.open.iter().filter(|o| !wanted.iter().any(|w| w.name == o.name)) {
        if let Some(id) = &old.id {
            gone(api.delete_access(account.id, "apps", id))?;
            done.push(format!("Access application \"{}\" deleted: its paths are behind the sign-in again", old.name));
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
        done.push(format!("Access application \"{}\" deleted: anyone opens the name now", pieces::app_name(name)));
    }
    pieces.save(cx.db);
    Ok(())
}

/// Take a public name away, at once: the route in the proxy first, then the record, the
/// applications, and with the domain's last name its rules, with the tunnel's last name the tunnel.
pub fn remove(cx: &Cx<'_>, opened: &Opened, name: &str, may_ask: bool) -> Result<Vec<String>, Error> {
    let host = cx.host;
    let server = cx.loaded.config.server.name.as_str();
    let mut book = Book::load(cx.db);
    let mut pieces = Pieces::load(cx.db);
    let known = book.entry(name).is_some_and(|e| e.public) || pieces.route(name).is_some_and(|r| r.through_proxy);
    if !known {
        return Err(Error::Usage(format!("{name} is not a public name of moi's (`moi route list` shows them)")));
    }
    let mut done = Vec::new();
    // first: nothing leads to the app any more
    let applied = opened.proxy.remove(name).map_err(|e| Error::Usage(e.to_string()))?;
    if !applied.in_force {
        return Err(Error::Usage(format!(
            "the proxy still answers for {name} ({}): nothing else was taken away, so the name is as protected as it was",
            applied.why_not.unwrap_or_default()
        )));
    }
    if applied.changed {
        done.push(format!("route {name} taken out of the proxy"));
    }
    if let Some(route) = pieces.route(name).cloned() {
        let secret = match token::stored(host.as_ref(), cx.loaded) {
            Some(secret) => secret,
            None => {
                let why = format!("{name} has pieces at Cloudflare, and the API token is gone");
                let typed = if may_ask { token::ask(host, &cx.loaded.paths, server, None, &why)? } else { None };
                let Some((secret, _)) = typed else {
                    return Err(Error::Usage(format!(
                        "{why}: `moi route remove {name}` at a terminal asks for it. The route in the proxy is gone; the record and the applications are still there"
                    )));
                };
                secret
            }
        };
        let api = Api::new(host, secret);
        let account = Account { api: &api, id: &pieces.account.clone(), server };
        let mut say = Saying { dry_run: false, said: Vec::new() };
        let usage = Error::Usage;
        if let Some(id) = &route.record {
            say.act(format!("DNS record of {name} deleted"), || gone(api.delete_record(&route.zone, id)))
                .map_err(usage)?;
        }
        for open in &route.open {
            if let Some(id) = &open.id {
                say.act(format!("Access application \"{}\" deleted", open.name), || {
                    gone(api.delete_access(account.id, "apps", id))
                })
                .map_err(usage)?;
            }
        }
        if let Some(id) = &route.app {
            say.act(format!("Access application \"{}\" deleted", pieces::app_name(name)), || {
                gone(api.delete_access(account.id, "apps", id))
            })
            .map_err(usage)?;
        }
        pieces.routes.retain(|r| r.hostname != name);
        pieces.save(cx.db);
        // the domain's rules go with its last name, unless its wildcard record leads through them
        let still = |domain: &str| pieces.uses_domain(domain);
        let idle: Vec<String> = pieces.domains.iter().map(|d| d.name.clone()).filter(|d| !still(d)).collect();
        for domain in idle {
            if let Some(tunnel) = pieces.tunnel.clone() {
                say.act(format!("the tunnel's rules for {domain} and *.{domain} removed"), || {
                    account.remove_domain(host.as_ref(), &tunnel, &domain, true).map(|_| ())
                })
                .map_err(usage)?;
            }
            pieces.domains.retain(|d| d.name != domain);
            pieces.save(cx.db);
        }
        crate::ssh::leave_tunnel(cx, &account, &mut pieces, &mut say).map_err(usage)?;
        done.extend(say.said);
    }
    if book.take(name).is_some() {
        book.note(unix(host.as_ref()), name, false);
    }
    book.save(cx.db);
    Ok(done)
}
