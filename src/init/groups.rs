//! The groups of questions `moi init` asks, in their order (ARCHITECTURE.md § Init (The groups and their order)).
//!
//! Every group is two functions of one shape: [`Group::look`] says what is set and what is missing,
//! [`Group::ask`] asks and writes what it was told with [`Session::set`]. A step that brings a new
//! group adds an entry to [`GROUPS`] and touches no other group. The first run asks every group; a
//! later run shows what is set and asks only the groups that miss something, or that the owner names.

use std::io::Write;
use std::sync::Arc;
use std::time::Duration;

use super::{Found, edit};
use crate::config::{Loaded, Paths};
use crate::docker::Docker;
use crate::error::Error;
use crate::host::Host;
use crate::network;
use crate::state::StateDir;

const WAIT: Duration = Duration::from_secs(300);

/// What `moi init` was told on its command line.
#[derive(Debug, Clone, Default)]
pub struct Flags {
    /// Ask nothing: every question takes its default, and what has none is left open.
    pub yes: bool,
    /// Say nothing but the one JSON document at the end; ask nothing and change nothing that needs an answer.
    pub json: bool,
    /// The shared network to use, or to make.
    pub network: Option<String>,
    /// Switch backups on, with the archive in this directory.
    pub backup_dir: Option<String>,
    /// Let the daemon clear Docker's leftovers every week.
    pub weekly_clean: bool,
    /// Show moi's screen at login.
    pub login_screen: bool,
    /// What names on the home network end in.
    pub ending: Option<String>,
    /// The public domain; `none` for no public names.
    pub domain: Option<String>,
}

/// What a group has, and what it lacks.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Standing {
    pub set: Vec<String>,
    pub missing: Vec<String>,
}

/// When a group is asked: before `moi.service` runs with the configuration, or after.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stage {
    Configuration,
    Running,
}

/// What a group has and lacks.
pub type Look = fn(&Session<'_>) -> Standing;
/// Ask the group's questions and write the answers.
pub type Ask = fn(&mut Session<'_>) -> Result<(), Error>;

/// One group of questions.
#[derive(Debug, Clone, Copy)]
pub struct Group {
    /// The name the owner types to change it.
    pub key: &'static str,
    pub title: &'static str,
    /// Why it stands where it stands: what it needs of the groups before it.
    pub needs: &'static str,
    pub stage: Stage,
    /// `None`: the step of 1.0 that brings the group has not landed; its place is kept.
    pub look: Option<Look>,
    pub ask: Option<Ask>,
}

/// Every group, in the order it is asked: what everything else needs comes first.
pub const GROUPS: &[Group] = &[
    Group {
        key: "system",
        title: "the system",
        needs: "nothing; every other group needs to know which parts of moi work here",
        stage: Stage::Configuration,
        look: None,
        ask: None,
    },
    Group {
        key: "server",
        title: "the server",
        needs: "the system: what the machine shows is what the other groups propose from",
        stage: Stage::Configuration,
        look: Some(server_look),
        ask: Some(server_ask),
    },
    Group {
        key: "network",
        title: "the shared network",
        needs: "the server's containers; the proxy and everything moi installs later join it",
        stage: Stage::Configuration,
        look: Some(network_look),
        ask: Some(network_ask),
    },
    Group {
        key: "domain",
        title: "the public domain and the ending of names in the house",
        needs: "the shared network, on which the proxy reaches what gets a name",
        stage: Stage::Configuration,
        look: Some(domain_look),
        ask: Some(domain_ask),
    },
    Group {
        key: "cloudflare",
        title: "Cloudflare",
        needs: "the domain, whose zone the token is for",
        stage: Stage::Configuration,
        look: None,
        ask: None,
    },
    Group {
        key: "r2",
        title: "the off-site repository",
        needs: "Cloudflare's token, which makes the bucket",
        stage: Stage::Configuration,
        look: Some(r2_look),
        ask: Some(r2_ask),
    },
    Group {
        key: "backup",
        title: "backups",
        needs: "the server's paths, and the off-site repository that a full backup ends in",
        stage: Stage::Configuration,
        look: Some(backup_look),
        ask: Some(backup_ask),
    },
    Group {
        key: "monitors",
        title: "notifications and Uptime Kuma",
        needs: "the checks and backups that get monitors",
        stage: Stage::Configuration,
        look: Some(monitors_look),
        ask: Some(monitors_ask),
    },
    Group {
        key: "adguard",
        title: "AdGuard Home",
        needs: "the shared network, the ending of names, and monitors for what it installs",
        stage: Stage::Configuration,
        look: None,
        ask: None,
    },
    Group {
        key: "homepage",
        title: "Homepage",
        needs: "the names, which its cards link to",
        stage: Stage::Configuration,
        look: None,
        ask: None,
    },
    Group {
        key: "beszel",
        title: "Beszel",
        needs: "the shared network, a name and a card",
        stage: Stage::Configuration,
        look: None,
        ask: None,
    },
    Group {
        key: "login",
        title: "the screen at login",
        needs: "the service, whose facts the screen shows",
        stage: Stage::Running,
        look: Some(login_look),
        ask: Some(login_ask),
    },
    Group {
        key: "cleanup",
        title: "the cleanup",
        needs: "everything before it: moi's own tools proven, and a full backup in this run",
        stage: Stage::Running,
        look: Some(cleanup_look),
        ask: Some(cleanup_ask),
    },
];

/// How a question ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Reply {
    Said(String),
    /// `--yes`: the default.
    Default,
    /// Nobody is there: nothing changes.
    Nobody,
}

/// One run of `moi init`, as the groups see it.
pub struct Session<'a> {
    pub host: &'a Arc<dyn Host>,
    pub paths: &'a Paths,
    pub flags: &'a Flags,
    pub found: &'a Found,
    /// The owner named this group to change it: ask also for what is set.
    pub change: bool,
    /// The first configuration was written in this run.
    pub first: bool,
    pub out: &'a mut dyn Write,
    /// What no default and no answer settled, for the end of the run.
    pub open: Vec<String>,
}

impl std::fmt::Debug for Session<'_> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Session").field("flags", self.flags).field("open", &self.open).finish_non_exhaustive()
    }
}

impl Session<'_> {
    /// The configuration as it is now: an earlier group may just have written to it.
    pub fn loaded(&self) -> Result<Loaded, Error> {
        crate::config::load(self.host.as_ref(), self.paths)
    }

    pub fn say(&mut self, text: &str) {
        if !self.flags.json {
            let _ = writeln!(self.out, "{text}");
        }
    }

    /// Something stays undecided: said at the end, with the command that goes on.
    pub fn leave_open(&mut self, what: impl Into<String>) {
        self.open.push(what.into());
    }

    pub fn ask(&mut self, prompt: &str) -> Reply {
        if self.flags.yes {
            return Reply::Default;
        }
        if self.flags.json || !self.host.at_terminal() {
            return Reply::Nobody;
        }
        match self.host.ask(prompt, WAIT) {
            Ok(Some(answer)) => Reply::Said(answer.trim().to_string()),
            _ => Reply::Nobody,
        }
    }

    /// Somebody answers: the owner at a terminal, or `--yes` with the defaults.
    pub fn answered(&self) -> bool {
        self.flags.yes || (!self.flags.json && self.host.at_terminal())
    }

    /// A question with yes or no for an answer; `None` when nobody is there.
    pub fn yes_no(&mut self, question: &str, default: bool) -> Option<bool> {
        let hint = if default { "[Y/n]" } else { "[y/N]" };
        for _ in 0..3 {
            match self.ask(&format!("{question} {hint} ")) {
                Reply::Default => return Some(default),
                Reply::Nobody => return None,
                Reply::Said(answer) => match answer.to_lowercase().as_str() {
                    "" => return Some(default),
                    "y" | "yes" => return Some(true),
                    "n" | "no" => return Some(false),
                    _ => {}
                },
            }
        }
        None
    }

    /// A question about removing what moi did not make: `--yes` never answers it, and neither does a
    /// run without a terminal.
    pub fn removal(&mut self, question: &str, default: bool) -> Option<bool> {
        if self.flags.yes || self.flags.json || !self.host.at_terminal() {
            return None;
        }
        self.yes_no(question, default)
    }

    /// Put `key = value` into `[section]` of `moi.toml` (`value` is TOML).
    pub fn set(&mut self, section: &str, key: &str, value: &str) -> Result<(), Error> {
        edit::apply(self.host.as_ref(), self.paths, |text| edit::set(text, section, key, value))
    }

    fn text(&self) -> String {
        self.host.read_to_string(&self.paths.config).unwrap_or_default()
    }

    fn state(&self) -> Result<(Loaded, StateDir, crate::state::db::Db), Error> {
        let loaded = self.loaded()?;
        let state = StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
        state.ensure(self.host.as_ref())?;
        let db = state.open_db(self.host.as_ref())?;
        Ok((loaded, state, db))
    }
}

fn quoted(text: &str) -> String {
    crate::secret::quote(text)
}

fn names(items: &[String]) -> String {
    items.join(", ")
}

// ----------------------------------------------------------------------------------------------- r2

fn r2_look(s: &Session<'_>) -> Standing {
    let (set, missing) = crate::cloudflare::r2::setup::standing(s.host.as_ref(), s.paths);
    Standing { set, missing }
}

/// "Back up off this server to Cloudflare R2?" and "Share context through R2?" (ARCHITECTURE.md
/// § Buckets). Neither has a default, so `--yes` asks nothing, like a run with nobody there; without
/// the Cloudflare token it is one sentence that says the token comes first. What goes wrong here is
/// said and does not undo the rest of `moi init`.
fn r2_ask(s: &mut Session<'_>) -> Result<(), Error> {
    use crate::cloudflare::r2::setup;
    if s.flags.yes || !s.answered() {
        return Ok(());
    }
    let answers = setup::Answers { from_init: true, ..setup::Answers::default() };
    if let Err(e) = setup::group(s.host, s.paths, &mut *s.out, &answers) {
        s.say(&format!("R2 was not set up: {e}\n`moi cloudflare r2` takes it up again."));
    }
    // the copy off the server is a part of the backups, which the next group switches on
    let loaded = s.loaded()?;
    if !loaded.config.backup.enabled && crate::cloudflare::token::stored(s.host.as_ref(), &loaded).is_some() {
        s.leave_open("the copy of the backups off this server: `moi cloudflare r2`, once backups are on");
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------- server

fn server_look(s: &Session<'_>) -> Standing {
    let Ok(loaded) = s.loaded() else { return Standing::default() };
    let config = &loaded.config;
    let checks = [
        (config.checks.resources.common.enabled, "resources"),
        (config.checks.storage.common.enabled, "storage"),
        (config.checks.services.common.enabled, "services"),
        (config.checks.edge.enabled, "edge"),
    ];
    let on: Vec<&str> = checks.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
    let probes = config.checks.services.http.len() + config.checks.services.exec.len();
    Standing {
        set: vec![format!(
            "{}: checks {}; {} mounts and {} probes watched",
            config.server.name,
            if on.is_empty() { "none".to_string() } else { on.join(", ") },
            config.checks.storage.mounts.len(),
            probes
        )],
        missing: super::additions(s.found, config).into_iter().map(|(text, _)| text).collect(),
    }
}

/// What the machine shows and the file lacks is taken after a yes; nothing that is there is changed.
fn server_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let loaded = s.loaded()?;
    let additions = super::additions(s.found, &loaded.config);
    if additions.is_empty() {
        return Ok(());
    }
    if !s.answered() {
        s.leave_open(format!(
            "{} of this server are not in moi.toml: `moi init` at a terminal shows them and asks",
            super::count(additions.len(), "thing", "things")
        ));
        return Ok(());
    }
    s.say("This server has, and moi.toml does not:");
    for (text, _) in &additions {
        s.say(&format!("  {text}"));
    }
    match s.yes_no("Take them into moi.toml?", true) {
        Some(true) => {
            let host = Arc::clone(s.host);
            edit::apply(host.as_ref(), s.paths, |text| {
                additions.iter().fold(text.to_string(), |text, (_, change)| change.apply(&text))
            })?;
            s.say(&format!("{} added", super::count(additions.len(), "setting", "settings")));
        }
        Some(false) => {}
        None => s.leave_open(format!(
            "{} of this server are not in moi.toml: `moi init` shows them",
            super::count(additions.len(), "thing", "things")
        )),
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------- domain

/// The word for no public domain, as an answer and as `--domain`'s value.
const NO_DOMAIN: &str = "none";

fn domain_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok((loaded, _, db)) = s.state() else { return standing };
    let ending = crate::routes::ending(&loaded.config);
    standing.set.push(format!("names at home end in .{ending}"));
    // what the command line says and the file does not is this group's to do, in a later run too
    let told = |flag: &Option<String>| flag.as_ref().map(|f| f.trim().trim_start_matches('.').to_lowercase());
    if let Some(wanted) = told(&s.flags.ending).filter(|wanted| wanted != ending) {
        standing.missing.push(format!("names at home are to end in .{wanted}"));
    }
    let has = loaded.config.cloudflare.domain.clone().unwrap_or_else(|| NO_DOMAIN.to_string());
    if let Some(wanted) = told(&s.flags.domain).filter(|wanted| *wanted != has) {
        standing.missing.push(format!("the public domain is to be {wanted}"));
    }
    let Some(domain) = &loaded.config.cloudflare.domain else {
        standing.set.push("no public domain".to_string());
        return standing;
    };
    standing.set.push(format!("public names are made in {domain}"));
    let wildcard = crate::routes::wildcard::name(domain);
    let pieces = crate::cloudflare::pieces::Pieces::load(&db);
    match pieces.wildcards.iter().find(|w| w.domain == *domain) {
        Some(w) if w.theirs => standing.set.push(format!("{wildcard} is a record of somebody else's, kept")),
        Some(w) if w.record.is_some() => standing.set.push(format!("{wildcard} leads to this server")),
        _ => standing.missing.push(format!("{wildcard} has no record that leads to this server")),
    }
    standing
}

/// What names at home end in, whether there is a public domain, and with one its wildcard record.
fn domain_ask(s: &mut Session<'_>) -> Result<(), Error> {
    use crate::config::{HOME, lan_ending};
    let loaded = s.loaded()?;
    let ending = crate::routes::ending(&loaded.config).to_string();
    let had = loaded.config.cloudflare.domain.clone();
    let clean = |answer: &str| answer.trim().trim_start_matches('.').to_lowercase();
    // the ending: asked the first time, and when the owner names the group
    let typed = match &s.flags.ending {
        Some(flag) => Some(clean(flag)),
        None if s.first || s.change => match s.ask(&format!(
            "Every app with a web page gets a name on your home network, like jellyfin.{ending}. What should these names end in ({HOME}, lan, internal or a word of yours)? [{ending}]: "
        )) {
            Reply::Said(answer) => Some(clean(&answer)).filter(|a| !a.is_empty()),
            _ => None,
        },
        None => None,
    };
    if let Some(typed) = typed.filter(|t| *t != ending) {
        lan_ending(&typed).map_err(|why| Error::Usage(format!("the ending `{typed}` {why}")))?;
        s.set("routes", "ending", &quoted(&typed))?;
        s.say(&format!("names at home end in .{typed}"));
    }
    // the domain
    let typed = match &s.flags.domain {
        Some(flag) => Some(clean(flag)),
        None if (s.first && had.is_none()) || s.change => {
            let now = had
                .as_deref()
                .map_or_else(|| "Enter for none".to_string(), |d| format!("Enter keeps {d}, `{NO_DOMAIN}` for none"));
            match s.ask(&format!(
                "Is there a domain of yours at Cloudflare for names that are reached from outside? Type it (like example.org; {now}): "
            )) {
                Reply::Said(answer) => Some(clean(&answer)).filter(|a| !a.is_empty()),
                _ => None,
            }
        }
        None => None,
    };
    let mut domain = had.clone();
    match typed.as_deref() {
        None => {}
        Some(NO_DOMAIN) => domain = None,
        Some(typed) => {
            let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            if !typed.contains('.') || !typed.split('.').all(label) {
                return Err(Error::Usage(format!("`{typed}` is not a domain: write it like example.org")));
            }
            domain = Some(typed.to_string());
        }
    }
    // a domain that goes: its wildcard record with it, which moi made
    if let Some(old) = had.as_ref().filter(|old| domain.as_ref() != Some(old)) {
        let (loaded, state, db) = s.state()?;
        let pieces = crate::cloudflare::pieces::Pieces::load(&db);
        let names: Vec<String> = pieces
            .routes
            .iter()
            .filter(|r| r.through_proxy && (r.hostname == *old || r.hostname.ends_with(&format!(".{old}"))))
            .map(|r| r.hostname.clone())
            .collect();
        if !names.is_empty() {
            return Err(Error::Usage(format!(
                "{} public in {old}: `moi route remove <name>` takes each away first",
                if names.len() == 1 { format!("{} is", names[0]) } else { format!("{} are", self::names(&names)) }
            )));
        }
        let cx = crate::routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
        for line in crate::routes::wildcard::remove(&cx, old).map_err(Error::Usage)? {
            s.say(&line);
        }
    }
    if domain != had {
        match &domain {
            Some(domain) => {
                s.set("cloudflare", "domain", &quoted(domain))?;
                s.say(&format!("public names are made in {domain}: `moi route add <container>` gives an app one"));
            }
            None => {
                let host = Arc::clone(s.host);
                edit::apply(host.as_ref(), s.paths, |text| edit::unset(text, "cloudflare", "domain"))?;
                s.say("no public domain: nothing gets a public name");
            }
        }
    }
    let Some(domain) = domain else { return Ok(()) };
    // the wildcard record: the way to every name the proxy answers for without a record of its own
    let (loaded, state, db) = s.state()?;
    let cx = crate::routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(Arc::clone(s.host));
    let wildcard = crate::routes::wildcard::name(&domain);
    let person = !s.flags.yes && !s.flags.json && s.host.at_terminal();
    match crate::routes::wildcard::make(&cx, &docker, &domain, person)? {
        crate::routes::wildcard::Outcome::Stands(done) => {
            for line in done {
                s.say(&line);
            }
        }
        crate::routes::wildcard::Outcome::Theirs(what) => {
            s.say(&format!("kept: {wildcard} has a record that is not moi's ({what}). Names in {domain} without a record of their own go where it says, not to this server"));
            if !person {
                s.leave_open(format!("{wildcard} is not moi's: `moi init` at a terminal, with `domain` named, asks whether moi's record replaces it"));
            }
        }
        crate::routes::wildcard::Outcome::Open(why) => {
            s.leave_open(format!("{wildcard} has no record yet ({why}): `moi init` at a terminal makes it"));
        }
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ network

fn network_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok(loaded) = s.loaded() else { return standing };
    let docker = Docker::new(Arc::clone(s.host));
    if !docker.ping() {
        return standing;
    }
    let survey = network::survey(s.host, &docker);
    match &loaded.config.network.shared {
        None => standing.missing.push("no shared network is chosen".to_string()),
        Some(name) => {
            let on = survey.members.iter().filter(|m| m.networks.contains(name));
            let pages = on.clone().filter(|m| m.page.is_some()).count();
            let proxies: Vec<String> = on.filter(|m| m.proxy).map(|m| m.name.clone()).collect();
            standing.set.push(format!(
                "{name}: {} on it{}",
                super::count(pages, "container with a web page", "containers with a web page"),
                if proxies.is_empty() { String::new() } else { format!(", and the proxy {}", names(&proxies)) }
            ));
            let connect = &loaded.config.network.connect;
            let off: Vec<String> =
                survey.off(name).into_iter().filter(|m| !connect.contains(&m.name)).map(|m| m.name.clone()).collect();
            if !off.is_empty() {
                standing.missing.push(format!("not on {name}, with a web page: {}", names(&off)));
            }
        }
    }
    standing
}

fn network_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let docker = Docker::new(Arc::clone(s.host));
    if !docker.ping() {
        return Ok(());
    }
    let (loaded, _, db) = s.state()?;
    let survey = network::survey(s.host, &docker);
    let mut shared = loaded.config.network.shared.clone().filter(|_| !s.change);
    if shared.is_none() {
        let listed = |c: &network::Candidate| {
            let mut on: Vec<String> = c.pages.clone();
            on.extend(c.others.iter().cloned());
            format!("{}{}", if c.proxy { "the proxy, " } else { "" }, names(&on))
        };
        let chosen: Option<(String, bool)> = if let Some(name) = &s.flags.network {
            // the owner named it: used where it is there, made where it is not
            Some((name.clone(), !survey.networks.contains_key(name)))
        } else {
            match survey.proposal() {
                network::Proposal::Use(candidate) => {
                    let question =
                        format!("Your containers share `{}` ({}). Use it?", candidate.name, listed(&candidate));
                    match s.yes_no(&question, true) {
                        Some(true) => Some((candidate.name, false)),
                        Some(false) => create_question(s, &survey),
                        None => None,
                    }
                }
                network::Proposal::Choose(candidates) => {
                    s.say("Several networks could be the one your containers share:");
                    for (n, candidate) in candidates.iter().enumerate() {
                        s.say(&format!("  {} {}: {}", n + 1, candidate.name, listed(candidate)));
                    }
                    match s.ask("Which one? Its number or name [1]: ") {
                        // with nobody to choose, none is taken: the owner decides between them
                        Reply::Default | Reply::Nobody => None,
                        Reply::Said(answer) => {
                            let by_number =
                                answer.parse::<usize>().ok().and_then(|n| candidates.get(n.wrapping_sub(1)));
                            let picked = if answer.is_empty() {
                                candidates.first()
                            } else {
                                by_number.or_else(|| candidates.iter().find(|c| c.name == answer))
                            };
                            picked.map(|c| (c.name.clone(), false))
                        }
                    }
                }
                network::Proposal::Create => create_question(s, &survey),
            }
        };
        match chosen {
            Some((name, make)) => {
                if make {
                    network::create(&docker, &db, &name).map_err(Error::Usage)?;
                    s.say(&format!("made the network {name}"));
                } else if survey.networks.get(&name).is_some_and(|(driver, _)| driver != "bridge") {
                    return Err(Error::Usage(format!(
                        "{name} is not a bridge network: the server cannot reach containers on it, so it cannot be the shared one"
                    )));
                }
                s.set("network", "shared", &quoted(&name))?;
                shared = Some(name);
            }
            None => {
                s.leave_open("no shared network is chosen: `moi init` asks which");
                return Ok(());
            }
        }
    }
    let Some(shared) = shared else { return Ok(()) };
    // the proxy joins at once; the daemon keeps it there
    let loaded = s.loaded()?;
    if let Some(kept) = network::keep(s.host, &docker, &loaded.config, &db, true) {
        for name in &kept.connected {
            s.say(&format!("put {name} on {shared}"));
        }
        for problem in &kept.standing.problems {
            s.say(problem);
        }
    }
    // the containers with a web page that are not on it
    let survey = network::survey(s.host, &docker);
    let connect = &loaded.config.network.connect;
    let off: Vec<&network::Member> = survey.off(&shared).into_iter().filter(|m| !connect.contains(&m.name)).collect();
    let apart: Vec<String> = survey.kept_apart(&shared).into_iter().map(|m| m.name.clone()).collect();
    if !apart.is_empty() {
        s.say(&format!(
            "Left as they are (they publish no port and are on their own project's network only): {}",
            names(&apart)
        ));
    }
    if off.is_empty() {
        return Ok(());
    }
    let listed: Vec<String> = off.iter().map(|m| m.name.clone()).collect();
    s.say(&format!("These have a web page and are not on {shared}: {}", names(&listed)));
    let question = format!("Connect them to {shared}? moi connects them again whenever they are recreated.");
    match s.yes_no(&question, true) {
        Some(true) => {
            let mut done = Vec::new();
            for member in &off {
                match docker.network_connect(&shared, &member.name) {
                    Ok(()) => done.push(member.name.clone()),
                    Err(e) => s.say(&format!("{} could not be connected: {e}", member.name)),
                }
            }
            let host = Arc::clone(s.host);
            edit::apply(host.as_ref(), s.paths, |text| {
                done.iter()
                    .fold(text.to_string(), |text, name| edit::append(&text, "network", "connect", &quoted(name)))
            })?;
            s.say(&format!("connected: {}", names(&done)));
            s.say("To make it permanent without moi, add to each one's compose file:");
            for member in &off {
                s.say(&format!("  {}", network::compose_lines(member, &shared).replace('\n', "\n  ").trim_end()));
            }
        }
        Some(false) => {}
        None => s.leave_open(format!("not on {shared}, with a web page: {}: `moi init` connects them", names(&listed))),
    }
    Ok(())
}

/// Offer to make moi's own network. `None`: nobody said yes.
fn create_question(s: &mut Session<'_>, survey: &network::Survey) -> Option<(String, bool)> {
    let mut why = String::from("No bridge network is shared by your containers");
    for (name, reason) in &survey.unfit {
        why.push_str(&format!(" ({name} is {reason})"));
    }
    if survey.networks.contains_key(network::OWN) {
        // one of that name is there: moi's from an earlier run, or to be used as it is
        return s
            .yes_no(&format!("{why}. Use the network `{}` that is there?", network::OWN), true)?
            .then(|| (network::OWN.to_string(), false));
    }
    s.yes_no(&format!("{why}. Create one named `{}`?", network::OWN), true)?.then(|| (network::OWN.to_string(), true))
}

// ------------------------------------------------------------------------------------------- backup

fn backup_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok(loaded) = s.loaded() else { return standing };
    let backup = &loaded.config.backup;
    if backup.enabled {
        standing.set.push(format!(
            "every night at {} to {}: {}",
            backup.schedule,
            backup.local_dir.clone().unwrap_or_default(),
            super::count(backup.paths.len(), "path", "paths")
        ));
    } else if !s.found.backup_paths.is_empty() {
        standing.missing.push("backups are not switched on".to_string());
    }
    standing
}

fn backup_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let loaded = s.loaded()?;
    if (loaded.config.backup.enabled && !s.change) || s.found.backup_paths.is_empty() {
        return Ok(());
    }
    if s.flags.backup_dir.is_none() && (s.flags.yes || !s.answered()) {
        // where archives go has no default that is right on any server
        s.leave_open("backups are not switched on: `moi init --backup-dir <directory>`, or `moi init` at a terminal");
        return Ok(());
    }
    let proposed = loaded.config.backup.local_dir.clone().unwrap_or_else(|| super::backup_dir(s.found));
    s.say("What makes this server this server, to be kept every night:");
    for path in &s.found.backup_paths {
        s.say(&format!("  {path}"));
    }
    s.say("and a dump of every database. Media and downloads are never backed up.");
    let dir = match &s.flags.backup_dir {
        Some(dir) => Some(dir.clone()),
        // where archives go has no default that is right on any server: `--yes` leaves it open
        None if s.flags.yes => None,
        None => match s.ask(&format!("Where does the nightly archive go? Enter for {proposed}, `no` for no backups: "))
        {
            Reply::Said(answer) if answer.is_empty() => Some(proposed),
            Reply::Said(answer) if matches!(answer.to_lowercase().as_str(), "n" | "no") => {
                return Ok(());
            }
            Reply::Said(answer) => Some(answer),
            _ => None,
        },
    };
    let Some(dir) = dir else {
        s.leave_open("backups are not switched on: `moi init --backup-dir <directory>`, or `moi init` at a terminal");
        return Ok(());
    };
    if !dir.starts_with('/') {
        return Err(Error::Usage(format!("{dir} is not a path from the root: backups were not switched on")));
    }
    // never onto the system disk by accident: the archive waits for the mount it is on
    let mount = crate::snapshot::mounts(s.host.as_ref())
        .into_iter()
        .map(|m| m.target)
        .filter(|target| target != "/" && crate::backup::under(&dir, target))
        .max_by_key(String::len);
    let found = s.found.clone();
    let host = Arc::clone(s.host);
    edit::apply(host.as_ref(), s.paths, |text| {
        let mut text = edit::uncomment(text, "backup").unwrap_or_else(|| text.to_string());
        text = edit::set(&text, "backup", "local_dir", &quoted(&dir));
        if edit::has(&text, "backup", "paths").is_none() {
            let paths: Vec<String> = found.backup_paths.iter().map(|p| quoted(p)).collect();
            text = edit::set(&text, "backup", "paths", &format!("[{}]", paths.join(", ")));
        }
        if let Some(mount) = &mount {
            text = edit::set(&text, "backup", "require_mount", &quoted(mount));
        }
        text
    })?;
    s.say(&format!("backups are on: every night to {dir}"));
    Ok(())
}

// ----------------------------------------------------------------------------------------- monitors

fn monitors_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok(loaded) = s.loaded() else { return standing };
    let kuma = &loaded.config.monitors.kuma;
    match (&kuma.url, kuma.enabled) {
        (Some(url), true) => {
            match &kuma.username {
                Some(user) => standing.set.push(format!("Uptime Kuma at {url}, signed in as {user}")),
                None => {
                    standing.set.push(format!("Uptime Kuma at {url}"));
                    standing.missing.push("no Uptime Kuma login: moi cannot make its monitors".to_string());
                }
            };
        }
        _ if s.found.kuma_url.is_some() => standing.missing.push("Uptime Kuma runs here and is not set up".to_string()),
        _ => {}
    }
    standing
}

fn monitors_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let loaded = s.loaded()?;
    let kuma = &loaded.config.monitors.kuma;
    let url = match (&kuma.url, &s.found.kuma_url) {
        (Some(url), _) if kuma.enabled => url.clone(),
        (_, Some(url)) => {
            let url = url.clone();
            match s.yes_no(&format!("Uptime Kuma runs here ({url}). May moi make its monitors there?"), true) {
                Some(true) => s.set("monitors.kuma", "url", &quoted(&url))?,
                Some(false) => return Ok(()),
                None => {
                    s.leave_open("Uptime Kuma runs here and is not set up: `moi init` at a terminal asks");
                    return Ok(());
                }
            }
            url
        }
        _ => return Ok(()),
    };
    if kuma.username.is_some() && kuma.password.is_some() && !s.change {
        return Ok(());
    }
    // a secret has no default: `--yes` and a run without a terminal leave it to `moi monitors sync`
    if s.flags.yes || s.flags.json {
        s.leave_open("no Uptime Kuma login: `moi monitors sync` asks for it");
        return Ok(());
    }
    match super::ask_kuma_login(s.host, &url) {
        Some((username, password)) => {
            crate::secret::keep_kuma_login(s.host.as_ref(), s.paths, &username, &password)?;
            s.say("Uptime Kuma login kept: the username in moi.toml, the password in secrets.toml");
        }
        None => s.leave_open("no Uptime Kuma login: `moi monitors sync` asks for it"),
    }
    Ok(())
}

// -------------------------------------------------------------------------------------------- login

/// The owner said no to moi's screen at login: not asked again (the `settings` table).
const LOGIN_DECLINED: &str = "init.login_declined";

fn login_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let declined = s.state().is_ok_and(|(_, _, db)| db.setting(LOGIN_DECLINED).is_some());
    if crate::screen::login::installed(s.host.as_ref()) {
        standing.set.push("moi's screen".to_string());
    } else if declined {
        standing.set.push("the system's own text, as you chose".to_string());
    } else {
        standing.missing.push("whether moi's screen is shown at login".to_string());
    }
    standing
}

fn login_ask(s: &mut Session<'_>) -> Result<(), Error> {
    use crate::screen::login;
    let host = Arc::clone(s.host);
    let Ok(binary) = super::binary(host.as_ref()) else { return Ok(()) };
    if login::installed(host.as_ref()) && !s.change {
        // kept as it is, with this binary
        return login::install(host.as_ref(), binary);
    }
    let wanted = if s.flags.login_screen {
        Some(true)
    } else if s.flags.yes || s.flags.json {
        // what the owner sees at every login changes only after their own yes
        None
    } else {
        s.host
            .ask(&login::question(host.as_ref()), WAIT)
            .ok()
            .flatten()
            .map(|answer| matches!(answer.trim().to_lowercase().as_str(), "" | "y" | "yes"))
    };
    match wanted {
        Some(true) => {
            login::install(host.as_ref(), binary)?;
            if let Ok((_, _, db)) = s.state() {
                db.unset_setting(LOGIN_DECLINED);
            }
            s.say("moi greets you at the next login; `moi` shows the same screen at any time");
        }
        Some(false) => {
            if login::installed(host.as_ref()) {
                for line in login::remove(host.as_ref()) {
                    s.say(&line);
                }
            }
            if let Ok((_, _, db)) = s.state() {
                db.set_setting(LOGIN_DECLINED, "1");
            }
        }
        None => s.leave_open(
            "whether moi's screen is shown at login: `moi init --login-screen`, or `moi init` at a terminal",
        ),
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------ cleanup

fn cleanup_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok(loaded) = s.loaded() else { return standing };
    let docker = Docker::new(Arc::clone(s.host)).ping();
    if loaded.config.clean.weekly {
        standing.set.push(format!("Docker's leftovers are cleared every week ({})", loaded.config.clean.schedule));
    } else if edit::has(&s.text(), "clean", "weekly").is_some() {
        standing.set.push("nothing is cleared without you, as you chose".to_string());
    } else if docker {
        standing.missing.push("whether the daemon may clear Docker's leftovers every week".to_string());
    }
    standing
}

/// The end of `moi init`: moi's own tools are proven, a full backup is taken, and only then is what
/// is left over shown and offered. Afterwards the one question about the weekly cleanup.
fn cleanup_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let (loaded, state, db) = s.state()?;
    let host = Arc::clone(s.host);
    let config = Arc::new(loaded.config.clone());
    let asking = !s.flags.yes && !s.flags.json && host.at_terminal();
    if asking {
        // proven: every check that is on ran to its end, and the backup succeeded just now
        let mut proven = true;
        for check in crate::checks::enabled(&config) {
            if let Err(e) = crate::checks::run(&host, &config, &db, &check, crate::checks::Mode::Dry) {
                s.say(&format!("the check {} does not run: {e}", check.name()));
                proven = false;
            }
        }
        if !proven {
            s.leave_open("the cleanup was not offered, because a check of moi's does not run yet: `moi clean` later");
        } else {
            let backed_up = backup_now(s, &loaded, &state, &db);
            let (_, done) = crate::clean::run(&host, &config, &state, &db, backed_up, s.out);
            if !done.failed.is_empty() {
                s.leave_open(format!(
                    "{} could not be removed: `moi clean` says why",
                    super::count(done.failed.len(), "thing", "things")
                ));
            }
        }
    } else {
        // nobody to ask: nothing that moi did not make is removed
        let found = crate::clean::survey(&host, &config, &state, Some(&db));
        let marked = found.items.iter().filter(|i| i.class == crate::clean::Class::Marked).count();
        if marked > 0 {
            s.leave_open(format!(
                "{} left over ({}): `moi clean` shows them and asks",
                super::count(marked, "thing is", "things are"),
                crate::audit::human(found.marked_bytes())
            ));
        }
    }
    // once: may the daemon clear what Docker leaves behind
    let decided = edit::has(&s.text(), "clean", "weekly").is_some();
    if (decided && !s.change) || !Docker::new(Arc::clone(s.host)).ping() {
        return Ok(());
    }
    let question = "May the daemon clear Docker's build cache, untagged images and finished task containers every week? It never touches an image an app could go back to.";
    let answer = if s.flags.weekly_clean { Some(true) } else { s.removal(question, true) };
    match answer {
        Some(weekly) => s.set("clean", "weekly", if weekly { "true" } else { "false" })?,
        None => s.leave_open("whether the daemon may clear Docker's leftovers every week: `moi init --weekly-clean`, or `moi init` at a terminal"),
    }
    Ok(())
}

/// A full backup, now. Whether it succeeded.
fn backup_now(s: &mut Session<'_>, loaded: &Loaded, state: &StateDir, db: &crate::state::db::Db) -> bool {
    if !loaded.config.backup.enabled {
        s.say("Backups are not switched on, so nothing that holds data is offered for removal.");
        return false;
    }
    s.say("A full backup first: only what is backed up is offered for removal.");
    let config = Arc::new(loaded.config.clone());
    let task = crate::ui::current()
        .task("backup")
        .explain("everything that makes this server this server is copied before anything is offered for removal");
    let report = crate::backup::run::run(s.host, &config, state, db, &loaded.masker, &mut |_| {});
    let ok = report.as_ref().is_ok_and(|r| r.ok);
    let why = match &report {
        Ok(r) => r.error.clone(),
        Err(e) => Some(e.to_string()),
    };
    task.end(ok, why.as_deref().unwrap_or_default());
    if ok {
        s.say("backup finished");
    } else {
        s.say(&format!(
            "The backup did not succeed ({}), so nothing that holds data is offered for removal.",
            why.unwrap_or_default()
        ));
    }
    ok
}

/// What every group that is written has and lacks.
pub fn standings(session: &Session<'_>) -> Vec<(&'static Group, Standing)> {
    GROUPS.iter().filter_map(|group| Some((group, (group.look?)(session)))).collect()
}

/// The groups the owner may name.
pub fn askable() -> Vec<&'static str> {
    GROUPS.iter().filter(|g| g.ask.is_some()).map(|g| g.key).collect()
}
