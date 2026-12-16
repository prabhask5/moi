//! The groups of questions `moi init` asks, in their order (ARCHITECTURE.md § Init (The groups and their order)).
//!
//! Every group is two functions of one shape: [`Group::look`] says what is set and what is missing,
//! [`Group::ask`] asks and writes what it was told with [`Session::set`]. A step that brings a new
//! group adds an entry to [`GROUPS`] and touches no other group. The first run asks every group; a
//! later run shows what is set and asks only the groups that miss something, or that the owner names.

use std::io::Write;
use std::sync::Arc;

use super::{Found, edit};
use crate::config::{Loaded, Paths};
use crate::docker::Docker;
use crate::error::Error;
use crate::host::Host;
use crate::network;
use crate::state::StateDir;
use crate::talk::Question;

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
    /// Ask again whether moi's catch-all record takes the place of one the owner said stays theirs.
    pub ask_catch_all: bool,
    /// The answers of the group "notifications and Uptime Kuma".
    pub alerts_flags: super::monitors::Answers,
    /// The answers of the group "Homepage".
    pub homepage_flags: super::homepage::Answers,
    /// The answers of the group "Beszel".
    pub beszel_flags: super::beszel::Answers,
    /// The answers of the group "AdGuard Home".
    pub adguard: super::adguard::Answers,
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
    /// What it is, in a few words, for the owner who chooses which group to change.
    pub what: &'static str,
    /// Why it stands where it stands: what it needs of the groups before it.
    pub needs: &'static str,
    pub stage: Stage,
    /// What it needs of another group before it can be asked, when that is missing.
    pub first: Option<First>,
    /// `None`: the step of 1.0 that brings the group has not landed; its place is kept.
    pub look: Option<Look>,
    pub ask: Option<Ask>,
}

/// What a group needs of another before it can be asked
/// (ARCHITECTURE.md § Init (A group named on the command line)): when `moi init <group>` names it and this is missing, the other group is a
/// step of the run too, and asks only this.
#[derive(Debug, Clone, Copy)]
pub struct First {
    /// The other group.
    pub group: &'static str,
    /// What is missing of it, `None` when nothing is.
    pub missing: fn(&Session<'_>) -> Option<String>,
    /// Its question that settles it, without the rest of that group.
    pub ask: Ask,
}

/// The shared network, which what moi installs joins.
const NETWORK_FIRST: First = First { group: "network", missing: network_missing, ask: network_first };

/// Every group, in the order it is asked: what everything else needs comes first.
pub const GROUPS: &[Group] = &[
    Group {
        key: "system",
        title: "the system",
        what: "which parts of moi work on this machine, and what they need installed",
        needs: "nothing; every other group needs to know which parts of moi work here",
        stage: Stage::Configuration,
        first: None,
        look: None,
        ask: None,
    },
    Group {
        key: "server",
        title: "the server",
        what: "what moi checks on this machine: its disks, mounts and containers",
        needs: "the system: what the machine shows is what the other groups propose from",
        stage: Stage::Configuration,
        first: None,
        look: Some(server_look),
        ask: Some(server_ask),
    },
    Group {
        key: "network",
        title: "the shared network",
        what: "the Docker network your proxy and your apps share, so the proxy reaches each app by name",
        needs: "the server's containers; the proxy and everything moi installs later join it",
        stage: Stage::Configuration,
        first: None,
        look: Some(network_look),
        ask: Some(network_ask),
    },
    Group {
        key: "domain",
        title: "the names of your apps",
        what: "what names at home end in (like jellyfin.home), and your public domain for names reached from outside",
        needs: "the shared network, on which the proxy reaches what gets a name",
        stage: Stage::Configuration,
        first: None,
        look: Some(domain_look),
        ask: Some(domain_ask),
    },
    Group {
        key: "cloudflare",
        title: "Cloudflare",
        what: "moi's key to your Cloudflare account (an API token)",
        needs: "the domain, whose zone the token is for",
        stage: Stage::Configuration,
        first: None,
        look: None,
        ask: None,
    },
    Group {
        key: "r2",
        title: "the copy off this server",
        what: "a copy of the backups at Cloudflare R2, so they survive this server",
        needs: "Cloudflare's token, which makes the bucket",
        stage: Stage::Configuration,
        first: None,
        look: Some(r2_look),
        ask: Some(r2_ask),
    },
    Group {
        key: "backup",
        title: "backups",
        what: "the nightly backup: what is kept, and on which disk",
        needs: "the server's paths, and the off-site repository that a full backup ends in",
        stage: Stage::Configuration,
        first: None,
        look: Some(backup_look),
        ask: Some(backup_ask),
    },
    Group {
        key: "monitors",
        title: "notifications and Uptime Kuma",
        what: "Uptime Kuma's monitors of this server, and where alerts go (email, phone)",
        needs: "the checks and backups that get monitors",
        stage: Stage::Configuration,
        first: None,
        look: Some(super::monitors::look),
        ask: Some(super::monitors::ask),
    },
    Group {
        key: "adguard",
        title: "AdGuard Home",
        what: "the DNS server that gives every device at home the names of your apps",
        needs: "the shared network, the ending of names, and monitors for what it installs",
        stage: Stage::Configuration,
        first: Some(NETWORK_FIRST),
        look: Some(super::adguard::look),
        ask: Some(super::adguard::ask),
    },
    Group {
        key: "homepage",
        title: "Homepage",
        what: "a dashboard with a card for every app",
        needs: "the names, which its cards link to",
        stage: Stage::Configuration,
        first: None,
        look: Some(super::homepage::look),
        ask: Some(super::homepage::ask),
    },
    Group {
        key: "beszel",
        title: "Beszel",
        what: "graphs of this server's processor, memory, disks and network",
        needs: "the shared network, a name and a card",
        stage: Stage::Configuration,
        first: Some(NETWORK_FIRST),
        look: Some(super::beszel::look),
        ask: Some(super::beszel::ask),
    },
    Group {
        key: "login",
        title: "the screen at login",
        what: "whether moi's screen greets you when you log in",
        needs: "the service, whose facts the screen shows",
        stage: Stage::Running,
        first: None,
        look: Some(login_look),
        ask: Some(login_ask),
    },
    Group {
        key: "cleanup",
        title: "the cleanup",
        what: "what is left over on this server, and whether Docker's leftovers are cleared every week",
        needs: "everything before it: moi's own tools proven, and a full backup in this run",
        stage: Stage::Running,
        first: None,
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
    /// Why the cleanup at the end offered nothing for removal, when it did not: one sentence at the
    /// end of the run, never a skip without a word.
    pub cleanup: Option<String>,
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

    /// Like [`Session::say`], each line wrapped to the terminal's width (`crate::talk::width`).
    pub fn tell(&mut self, text: &str) {
        if !self.flags.json {
            let _ = write!(self.out, "{}", wrapped(text, crate::talk::width()));
        }
    }

    /// Something stays undecided: said at the end, with the command that goes on.
    pub fn leave_open(&mut self, what: impl Into<String>) {
        self.open.push(what.into());
    }

    /// A question answered with a line of text (ARCHITECTURE.md § How moi talks).
    pub fn answer(&mut self, question: &Question) -> Reply {
        if self.flags.yes {
            return Reply::Default;
        }
        if self.flags.json || !self.host.at_terminal() {
            return Reply::Nobody;
        }
        match crate::talk::ask_line(self.host.as_ref(), question) {
            Some(answer) => Reply::Said(answer),
            None => Reply::Nobody,
        }
    }

    /// Somebody answers: the owner at a terminal, or `--yes` with the defaults.
    pub fn answered(&self) -> bool {
        self.flags.yes || (!self.flags.json && self.host.at_terminal())
    }

    /// A question with yes or no for an answer; `--yes` takes `default`; `None` when nobody is there.
    pub fn confirm(&mut self, question: &Question, default: bool) -> Option<bool> {
        if self.flags.yes {
            return Some(default);
        }
        if self.flags.json {
            return None;
        }
        crate::talk::ask_yes_no(self.host.as_ref(), question, default)
    }

    /// A question about removing what moi did not make: `--yes` never answers it, and neither does a
    /// run without a terminal.
    pub fn remove(&mut self, question: &Question, default: bool) -> Option<bool> {
        if self.flags.yes || self.flags.json || !self.host.at_terminal() {
            return None;
        }
        crate::talk::ask_yes_no(self.host.as_ref(), question, default)
    }

    /// Record a change this group made (ARCHITECTURE.md § How moi talks).
    pub fn changed(&mut self, change: crate::talk::Change) {
        crate::talk::changed(self.host.as_ref(), change);
    }

    /// Put `key = value` into `[section]` of `moi.toml` (`value` is TOML).
    pub fn set(&mut self, section: &str, key: &str, value: &str) -> Result<(), Error> {
        edit::apply(self.host.as_ref(), self.paths, |text| edit::set(text, section, key, value))
    }

    fn text(&self) -> String {
        self.host.read_to_string(&self.paths.config).unwrap_or_default()
    }

    pub(super) fn state(&self) -> Result<(Loaded, StateDir, crate::state::db::Db), Error> {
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

/// Why a question was answered as it was, for the record of the change it made.
fn because(s: &Session<'_>, flag: Option<&str>) -> String {
    match flag {
        Some(flag) => format!("you said so on the command line ({flag})"),
        None if s.flags.yes => "`--yes` takes what moi proposes".to_string(),
        None => "you said so in `moi init`".to_string(),
    }
}

/// The main file of the configuration, as a change names it.
fn in_config(s: &Session<'_>, key: &str) -> String {
    format!("{key} in {}", s.paths.config.display())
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
        s.tell(&format!(
            "The copy at Cloudflare R2 was not set up ({e}). The rest of `moi init` goes on; `moi cloudflare r2` tries again."
        ));
    }
    // the copy off the server is a part of the backups, which the next group switches on
    let loaded = s.loaded()?;
    if !loaded.config.backup.enabled && crate::cloudflare::token::stored(s.host.as_ref(), &loaded).is_some() {
        s.leave_open(
            "no copy of the backups off this server: once backups are on (`moi init backup`), `moi cloudflare r2` keeps one at Cloudflare R2",
        );
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------- server

fn server_look(s: &Session<'_>) -> Standing {
    let Ok(loaded) = s.loaded() else { return Standing::default() };
    let config = &loaded.config;
    let checks = [
        (config.checks.resources.common.enabled, "processor, memory and temperature"),
        (config.checks.storage.common.enabled, "disks"),
        (config.checks.services.common.enabled, "containers"),
        (config.checks.edge.enabled, "public sites"),
    ];
    let on: Vec<&str> = checks.iter().filter(|(on, _)| *on).map(|(_, name)| *name).collect();
    let probes = config.checks.services.http.len() + config.checks.services.exec.len();
    Standing {
        set: vec![format!(
            "{}: moi checks {}; {} and {} asked whether they are well",
            config.server.name,
            if on.is_empty() { "nothing".to_string() } else { on.join(", ") },
            super::count(config.checks.storage.mounts.len(), "mount watched for space", "mounts watched for space"),
            super::count(probes, "app", "apps")
        )],
        missing: super::additions(s.found, config)
            .into_iter()
            .map(|(text, _)| text)
            // asked only of somebody at a terminal: unchosen works as the default, which `--yes` takes
            .chain(
                untold(&config.heal)
                    .filter(|_| s.answered() && !s.flags.yes)
                    .map(|rule| format!("how you hear of the repairs of the rule {}", rule.name)),
            )
            .collect(),
    }
}

/// The heal rules whose owner has not said how they hear of their repairs.
fn untold(rules: &[crate::config::HealRule]) -> impl Iterator<Item = &crate::config::HealRule> {
    rules.iter().filter(|rule| rule.tell.is_none())
}

/// Whether the owner hears of every repair a heal rule makes by itself, or only of those that do not
/// fix it (ARCHITECTURE.md § Daemon (Heal rules)).
pub fn tell_question(rule: &crate::config::HealRule) -> Question {
    let when = match &rule.when {
        crate::config::When::Failing(names) => format!("when {} fails", names.join(" or ")),
        _ => format!("when {} needs it", crate::heal::subject(rule)),
    };
    Question::yes_no(
        format!("The repairs of the rule {}", rule.name),
        "Tell you of every one?",
        "moi repairs first and checks again, and your phone hears only when that did not fix it, with what moi tried. A repair that worked is in `moi log` with why, and `moi status` says so until you have looked there.",
    )
    .now(format!(
        "{when}, moi {} by itself; nothing is chosen yet, so you hear only of a repair that does not fix it",
        crate::heal::did(&rule.action)
    ))
    .yes("your phone hears of every repair: a \"down\" when it fails, with what moi did, and an \"up\" once it is well that says what fixed it.")
    .undo("`moi init server` asks again.")
}

/// The command that asks how the owner hears of a heal rule's repairs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AskedIn {
    Init,
    Doctor,
}

impl AskedIn {
    fn command(self) -> &'static str {
        match self {
            Self::Init => "moi init",
            Self::Doctor => "moi doctor",
        }
    }
}

/// Ask, for each heal rule whose owner has not chosen, how they hear of its repairs, and write the
/// answer under the rule (`tell`); returns the rules nobody answered for. `--yes` writes nothing (unchosen works as "only when it does not
/// fix it", which `--yes` would take); nobody at a terminal leaves it open. Used by `moi init` and by
/// `moi doctor` at a terminal.
pub fn ask_tell<'a>(
    host: &Arc<dyn Host>,
    paths: &crate::config::Paths,
    rules: &'a [crate::config::HealRule],
    yes: bool,
    asked_in: AskedIn,
) -> Result<Vec<&'a crate::config::HealRule>, Error> {
    let mut open = Vec::new();
    for rule in untold(rules) {
        let question = tell_question(rule);
        if yes {
            continue;
        }
        let Some(every) = crate::talk::ask_yes_no(host.as_ref(), &question, false) else {
            open.push(rule);
            continue;
        };
        let tell = if every { crate::config::Tell::Always } else { crate::config::Tell::Unfixed };
        edit::apply(host.as_ref(), paths, |text| {
            edit::set_in_entry(text, "heal", &rule.name, "tell", &format!("\"{}\"", tell.word()))
                .unwrap_or_else(|| text.to_string())
        })?;
        crate::talk::changed(
            host.as_ref(),
            crate::talk::Change::new(
                crate::talk::Place::Server,
                format!("how you hear of the repairs of the rule {}", rule.name),
                format!("you said so in `{}`", asked_in.command()),
            )
            .before("not chosen: only of a repair that does not fix it")
            .after(if every {
                "of every repair, with an \"up\" that says what fixed it"
            } else {
                "only of a repair that does not fix it"
            })
            .undo("`moi init server` asks again"),
        );
    }
    Ok(open)
}

/// What the machine shows and the file lacks is taken after a yes; nothing that is there is changed.
fn server_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let loaded = s.loaded()?;
    if !s.flags.json {
        let host = Arc::clone(s.host);
        for rule in ask_tell(&host, s.paths, &loaded.config.heal, s.flags.yes, AskedIn::Init)? {
            s.leave_open(format!(
                "how you hear of the repairs of the rule {}: `moi init server` at a terminal asks",
                rule.name
            ));
        }
    }
    let additions = super::additions(s.found, &loaded.config);
    if additions.is_empty() {
        return Ok(());
    }
    let listed: Vec<String> = additions.iter().map(|(text, _)| text.clone()).collect();
    if !s.answered() {
        s.leave_open(format!(
            "{} of this server not checked yet ({}): `moi init server` at a terminal asks",
            super::count(additions.len(), "thing", "things"),
            listed.join("; ")
        ));
        return Ok(());
    }
    let config = s.paths.config.display().to_string();
    let question = Question::yes_no(
        "What this server has that moi does not check yet",
        "Check them?",
        "nothing changes, and these stay unchecked: a disk that fails or fills up, or a container that stops, is not noticed. The next `moi init` asks again.",
    )
    .now(listed.join("\n"))
    .yes(format!(
        "moi adds them to {config}, and checks them from its next round on (every few minutes): a problem shows on `moi`'s screen, and in Uptime Kuma once its monitors are made."
    ))
    .undo(crate::undo::LISTED);
    match s.confirm(&question, true) {
        Some(true) => {
            let host = Arc::clone(s.host);
            let undo =
                crate::undo::keep_copy(host.as_ref(), &crate::undo::archive(host.as_ref(), s.paths), &s.paths.config);
            edit::apply(host.as_ref(), s.paths, |text| {
                additions.iter().fold(text.to_string(), |text, (_, change)| change.apply(&text))
            })?;
            let why = because(s, None);
            s.changed(
                crate::talk::Change::new(crate::talk::Place::Server, format!("the checks in {config}"), why)
                    .before(format!("not checked: {}", listed.join("; ")))
                    .after("checked")
                    .undo(undo),
            );
        }
        Some(false) => {}
        None => s.leave_open(format!(
            "{} of this server not checked yet ({}): `moi init server` at a terminal asks",
            super::count(additions.len(), "thing", "things"),
            listed.join("; ")
        )),
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------- domain

/// The word for no public domain, as an answer and as `--domain`'s value.
const NO_DOMAIN: &str = "none";
/// The owner said there is no public domain: not asked again (the `settings` table).
const NO_DOMAIN_CHOSEN: &str = "init.no_domain";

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
        if db.setting(NO_DOMAIN_CHOSEN).is_some() {
            standing.set.push("no public domain, as you chose: your apps are reached at home only".to_string());
        } else if s.flags.domain.is_none() {
            standing
                .missing
                .push("whether you have a domain for names reached from outside your home (none is set)".to_string());
        }
        return standing;
    };
    standing.set.push(format!("public names are made in {domain}, one for each app you choose"));
    let wildcard = crate::routes::wildcard::name(domain);
    let pieces = crate::cloudflare::pieces::Pieces::load(&db);
    // the connector first: every public name goes through it, and this group puts it right
    if pieces.tunnel.is_some()
        && let crate::cloudflare::tunnel::Standing::NotConnected(why) = crate::cloudflare::tunnel::standing(s.host)
    {
        standing.missing.insert(
            0,
            format!(
                "moi's tunnel connector ({}) is not connected to Cloudflare, so no public name reaches this server: {why}",
                crate::cloudflare::tunnel::SERVICE
            ),
        );
    }
    match pieces.wildcards.iter().find(|w| w.domain == *domain) {
        Some(crate::cloudflare::pieces::Wildcard { theirs: true, said: Some(said), .. }) => {
            let zone = crate::daemon::zone::load(s.host.as_ref());
            standing.set.push(format!(
                "{wildcard} is yours, as you said on {}; moi leaves it. `moi init domain --ask-catch-all` asks again",
                crate::monitors::day(&zone, *said)
            ));
        }
        Some(w) if w.theirs => {
            standing.set.push(format!("the catch-all record {wildcard} is not moi's, and stays as it is"));
        }
        Some(w) if w.record.is_some() => {
            standing.set.push(format!("the catch-all record {wildcard} leads to this server"));
        }
        _ => standing.missing.push(format!("the catch-all record {wildcard} does not lead to this server")),
    }
    standing
}

/// What names at home end in, whether there is a public domain, and with one its wildcard record.
fn domain_ask(s: &mut Session<'_>) -> Result<(), Error> {
    use crate::config::{HOME, lan_ending};
    let (loaded, _, db) = s.state()?;
    let ending = crate::routes::ending(&loaded.config).to_string();
    let had = loaded.config.cloudflare.domain.clone();
    let chose_none = db.setting(NO_DOMAIN_CHOSEN).is_some();
    let clean = |answer: &str| answer.trim().trim_start_matches('.').to_lowercase();
    // the ending: asked the first time, and when the owner names the group
    let typed = match &s.flags.ending {
        Some(flag) => Some(clean(flag)),
        None if s.first || s.change => {
            let question = Question::text(
                "What the names of your apps at home end in",
                format!("Ending [{ending}]:"),
                format!("they end in .{ending}"),
            )
            .now(format!(
                "every app with a web page gets a name that works on your home network only, like jellyfin.{ending}. Today they end in .{ending}."
            ))
            .yes(format!(
                "they end in what you type: {HOME}, lan, internal or a word of yours (letters and digits, not an ending of the public internet like com). moi gives every app the new name within a few minutes; the old names stop working, so bookmarks need the new one."
            ))
            .undo("`moi init domain` asks again.");
            match s.answer(&question) {
                Reply::Said(answer) => Some(clean(&answer)).filter(|a| !a.is_empty()),
                _ => None,
            }
        }
        None => None,
    };
    if let Some(typed) = typed.filter(|t| *t != ending) {
        lan_ending(&typed).map_err(|why| {
            Error::Usage(format!(
                "the ending `{typed}` {why}: nothing was changed. Choose another, like {HOME} or lan: `moi init domain`"
            ))
        })?;
        s.set("routes", "ending", &quoted(&typed))?;
        let why = because(s, s.flags.ending.as_ref().map(|_| "--ending"));
        s.changed(
            crate::talk::Change::new(
                crate::talk::Place::Server,
                format!("the ending of names at home ({})", in_config(s, "routes.ending")),
                why,
            )
            .before(format!(".{ending}"))
            .after(format!(".{typed}: like jellyfin.{typed}"))
            .undo(format!("`moi init domain` and type {ending}")),
        );
    }
    // the domain: asked the first time, when the owner names the group, and while it was never answered
    let typed = match &s.flags.domain {
        Some(flag) => Some(clean(flag)),
        None if s.first || s.change || (had.is_none() && !chose_none) => {
            let question = Question::text(
                "A domain for names reached from outside your home",
                "Your domain:",
                match &had {
                    Some(d) => format!("{d} stays the public domain"),
                    None => "no public domain: your apps are reached at home only, and this is not asked again (`moi init domain` asks)".to_string(),
                },
            )
            .now(match &had {
                Some(d) => format!("public names are made in {d}."),
                None => format!(
                    "there is no public domain: your apps have names at home only (like jellyfin.{ending})."
                ),
            })
            .yes(format!(
                "a domain of yours whose DNS is at Cloudflare, like example.com. Nothing becomes public now: an app gets a public name (like jellyfin.example.com) only when you give it one with `moi route add`, which asks which app and who may open it. moi then offers the catch-all record of the domain, in a question of its own. `{NO_DOMAIN}` for no public domain."
            ))
            .undo("`moi init domain` and type another domain, or `none`.");
            match s.answer(&question) {
                Reply::Said(answer) if answer.is_empty() && had.is_none() => Some(NO_DOMAIN.to_string()),
                Reply::Said(answer) if matches!(answer.to_lowercase().as_str(), "n" | "no") => {
                    Some(NO_DOMAIN.to_string())
                }
                Reply::Said(answer) => Some(clean(&answer)).filter(|a| !a.is_empty()),
                _ => {
                    if had.is_none() && !chose_none {
                        s.leave_open(
                            "whether you have a domain for names reached from outside: `moi init domain` at a terminal, or `--domain example.com` (`--domain none` for none)",
                        );
                    }
                    None
                }
            }
        }
        None => None,
    };
    let mut domain = had.clone();
    match typed.as_deref() {
        None => {}
        Some(NO_DOMAIN) => {
            domain = None;
            db.set_setting(NO_DOMAIN_CHOSEN, "1");
        }
        Some(typed) => {
            let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
            if !typed.contains('.') || !typed.split('.').all(label) {
                return Err(Error::Usage(format!(
                    "`{typed}` is not a domain name, so nothing was changed: type it as it is at Cloudflare, like example.com (`moi init domain`)"
                )));
            }
            domain = Some(typed.to_string());
            db.unset_setting(NO_DOMAIN_CHOSEN);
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
                "{} public in {old}, so the domain was not changed: people reach {} there. Take {} away first, on this server: {}",
                if names.len() == 1 { format!("{} is", names[0]) } else { format!("{} are", self::names(&names)) },
                if names.len() == 1 { "it" } else { "them" },
                if names.len() == 1 { "it" } else { "them" },
                names.iter().map(|n| format!("moi route remove {n}")).collect::<Vec<_>>().join("; ")
            )));
        }
        let cx = crate::routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
        for line in crate::routes::wildcard::remove(&cx, old).map_err(Error::Usage)? {
            s.say(&line);
        }
    }
    if domain != had {
        let why = because(s, s.flags.domain.as_ref().map(|_| "--domain"));
        let what = format!("the public domain ({})", in_config(s, "cloudflare.domain"));
        match &domain {
            Some(domain) => {
                s.set("cloudflare", "domain", &quoted(domain))?;
                let mut change = crate::talk::Change::new(crate::talk::Place::Server, what, why)
                    .after(format!("{domain}: public names are made in it"))
                    .undo("`moi init domain` and type `none`, or another domain");
                if let Some(had) = &had {
                    change = change.before(had.clone());
                }
                s.changed(change);
                s.tell(&format!(
                    "Nothing of yours is public because of this: no app has a public name in {domain} yet, and no record at Cloudflare was made for one. `moi route add` gives one app a public name, after asking which app and who may open it."
                ));
            }
            None => {
                let host = Arc::clone(s.host);
                edit::apply(host.as_ref(), s.paths, |text| edit::unset(text, "cloudflare", "domain"))?;
                let mut change = crate::talk::Change::new(crate::talk::Place::Server, what, why)
                    .after("none: your apps are reached at home only")
                    .undo("`moi init domain` and type the domain");
                if let Some(had) = &had {
                    change = change.before(had.clone());
                }
                s.changed(change);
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
    match crate::routes::wildcard::make(&cx, &docker, &domain, person, s.flags.ask_catch_all)? {
        // said in the group's overview just above, with the day and how to be asked again
        crate::routes::wildcard::Outcome::Yours(_) => {}
        crate::routes::wildcard::Outcome::Stands(done) => {
            for line in done {
                s.say(&line);
            }
        }
        crate::routes::wildcard::Outcome::Theirs(what) => {
            s.tell(&format!(
                "Kept as it is: the catch-all record {wildcard} at Cloudflare is not moi's ({what}). Every name in {domain} without a record of its own goes where that record says, not to this server."
            ));
            if !person {
                s.leave_open(format!(
                    "the catch-all record {wildcard} is not moi's: `moi init domain` on this server, at a terminal, asks whether moi's takes its place"
                ));
            }
        }
        crate::routes::wildcard::Outcome::Open(why) => {
            s.leave_open(format!(
                "the catch-all record {wildcard} is not made yet ({why}): `moi init domain` on this server, at a terminal, makes it"
            ));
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
        None => standing.missing.push("no Docker network is chosen for your proxy and apps to share".to_string()),
        Some(name) => {
            let on = survey.members.iter().filter(|m| m.networks.contains(name));
            let pages = on.clone().filter(|m| m.page.is_some()).count();
            let proxies: Vec<String> = on.filter(|m| m.proxy).map(|m| m.name.clone()).collect();
            standing.set.push(format!(
                "{name}: {} on it{}",
                super::count(pages, "container with a web page", "containers with a web page"),
                if proxies.is_empty() { String::new() } else { format!(", and the reverse proxy {}", names(&proxies)) }
            ));
            let connect = &loaded.config.network.connect;
            let declined = s.state().map(|(_, _, db)| not_connected(&db)).unwrap_or_default();
            let (left, off): (Vec<String>, Vec<String>) = survey
                .off(name)
                .into_iter()
                .filter(|m| !connect.contains(&m.name))
                .map(|m| m.name.clone())
                .partition(|n| declined.contains(n));
            if !left.is_empty() {
                standing.set.push(format!("not connected: {}, as you chose", names(&left)));
            }
            if !off.is_empty() {
                standing.missing.push(format!(
                    "{} {} a web page and {} not on {name}, so the proxy does not reach {}",
                    names(&off),
                    if off.len() == 1 { "has" } else { "have" },
                    if off.len() == 1 { "is" } else { "are" },
                    if off.len() == 1 { "it" } else { "them" },
                ));
            }
        }
    }
    standing
}

/// A candidate's containers, for the owner: the proxy first, then what is on it.
fn listed(c: &network::Candidate) -> String {
    let mut on: Vec<String> = c.pages.clone();
    on.extend(c.others.iter().cloned());
    format!("{}{}", if c.proxy { "the reverse proxy, " } else { "" }, names(&on))
}

/// The shared network is not chosen yet (with Docker there).
fn network_missing(s: &Session<'_>) -> Option<String> {
    let loaded = s.loaded().ok()?;
    let docker = Docker::new(Arc::clone(s.host));
    (loaded.config.network.shared.is_none() && docker.ping())
        .then(|| "no Docker network is chosen for your proxy and apps to share".to_string())
}

/// Only the choice of the shared network: what a group named on the command line needs of this one.
fn network_first(s: &mut Session<'_>) -> Result<(), Error> {
    network_choose(s).map(|_| ())
}

/// The containers the owner said no to connecting to the shared network: kept in moi's database
/// (the `settings` table), asked about again only when the group `network` is named. This is the one
/// place it is kept, and the one function that reads it (docs/sources.md).
pub fn not_connected(db: &crate::state::db::Db) -> Vec<String> {
    db.setting(NOT_CONNECTED).map(|text| serde_json::from_str(&text).unwrap_or_default()).unwrap_or_default()
}

fn keep_not_connected(db: &crate::state::db::Db, names: &[String]) {
    if names.is_empty() {
        db.unset_setting(NOT_CONNECTED);
    } else {
        db.set_setting(NOT_CONNECTED, &serde_json::to_string(names).unwrap_or_default());
    }
}

/// The containers the owner said no to connecting (the `settings` table of moi.db).
const NOT_CONNECTED: &str = "init.not_connected";

fn network_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let Some(shared) = network_choose(s)? else { return Ok(()) };
    network_connect(s, &shared)
}

/// The shared network: the one there is, or the one chosen now. `None`: none (said as left open).
fn network_choose(s: &mut Session<'_>) -> Result<Option<String>, Error> {
    let docker = Docker::new(Arc::clone(s.host));
    if !docker.ping() {
        return Ok(None);
    }
    let (loaded, _, db) = s.state()?;
    let survey = network::survey(s.host, &docker);
    let had = loaded.config.network.shared.clone();
    let mut shared = had.clone().filter(|_| !s.change);
    // the group named: the network that is shared is asked about first, and Enter keeps it
    if shared.is_none()
        && s.flags.network.is_none()
        && let Some(name) = had.clone().filter(|name| survey.networks.contains_key(name))
    {
        let question = Question::yes_no(
            format!("The Docker network your apps share: {name}"),
            format!("Keep {name}?"),
            "moi shows the networks that could be the one instead, and you choose",
        )
        .now(format!("{name} is the Docker network your apps share: the reverse proxy reaches them on it, and what moi installs joins it."))
        .yes(format!("{name} stays the shared network; nothing changes."))
        .undo("`moi init network` chooses again.");
        match s.confirm(&question, true) {
            Some(true) | None => shared = Some(name),
            Some(false) => {}
        }
    }
    if shared.is_none() {
        let chosen: Option<(String, bool)> = if let Some(name) = &s.flags.network {
            // the owner named it: used where it is there, made where it is not
            Some((name.clone(), !survey.networks.contains_key(name)))
        } else {
            match survey.proposal() {
                network::Proposal::Use(candidate) => {
                    let question = Question::yes_no(
                        format!("The Docker network your apps share: {}", candidate.name),
                        format!("Use {}?", candidate.name),
                        format!(
                            "moi offers to make a network of its own, called {}, instead",
                            network::OWN
                        ),
                    )
                    .now(format!("{} are on the Docker network {}.", listed(&candidate), candidate.name))
                    .yes(format!(
                        "moi uses {}: the reverse proxy reaches every app on it by name, the apps with a web page get a name at home through it, and what moi installs later (AdGuard Home, Homepage, Beszel) joins it. Nothing on it changes now.",
                        candidate.name
                    ))
                    .undo("`moi init network` chooses again.");
                    match s.confirm(&question, true) {
                        Some(true) => Some((candidate.name, false)),
                        Some(false) => create_question(s, &survey),
                        None => None,
                    }
                }
                network::Proposal::Choose(candidates) => {
                    let mut now = String::from("several Docker networks could be the one your apps share:");
                    for (n, candidate) in candidates.iter().enumerate() {
                        now.push_str(&format!("\n{} {}: {}", n + 1, candidate.name, listed(candidate)));
                    }
                    let first = candidates.first().map(|c| c.name.clone()).unwrap_or_default();
                    let question = Question::text(
                        "Which Docker network your apps share",
                        "Its number or name [1]:",
                        format!("{first}, the first, is the one"),
                    )
                    .now(now)
                    .yes("the network you choose is the shared one: the reverse proxy reaches every app on it by name, and what moi installs later joins it. Nothing on any network changes now.")
                    .undo("`moi init network` chooses again.");
                    match s.answer(&question) {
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
                let why = because(s, s.flags.network.as_ref().map(|_| "--network"));
                if make {
                    network::create(&docker, &db, &name, &why).map_err(Error::Usage)?;
                } else if survey.networks.get(&name).is_some_and(|(driver, _)| driver != "bridge") {
                    return Err(Error::Usage(format!(
                        "{name} is not a bridge network: this server cannot reach containers on it, so it cannot be the one your apps share. `moi init network` chooses another"
                    )));
                }
                if had.as_ref() != Some(&name) {
                    s.set("network", "shared", &quoted(&name))?;
                    let mut change = crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("the shared network ({})", in_config(s, "network.shared")),
                        why,
                    )
                    .after(name.clone())
                    .undo("`moi init network` chooses again");
                    if let Some(had) = &had {
                        change = change.before(had.clone());
                    }
                    s.changed(change);
                }
                shared = Some(name);
            }
            None => {
                s.leave_open(
                    "no Docker network is chosen for your proxy and apps to share, so no app gets a name at home: `moi init network` at a terminal asks which",
                );
                return Ok(None);
            }
        }
    }
    Ok(shared)
}

/// The proxy and the containers with a web page on the shared network.
fn network_connect(s: &mut Session<'_>, shared: &str) -> Result<(), Error> {
    let shared = shared.to_string();
    let docker = Docker::new(Arc::clone(s.host));
    let (_, _, db) = s.state()?;
    // the proxy joins at once; the daemon keeps it there
    let loaded = s.loaded()?;
    if let Some(kept) = network::keep(s.host, &docker, &loaded.config, &db, true) {
        for problem in &kept.standing.problems {
            s.tell(problem);
        }
    }
    // the containers with a web page that are not on it
    let survey = network::survey(s.host, &docker);
    let connect = &loaded.config.network.connect;
    // a container the owner said no to is asked about again only when the group is named
    let declined = not_connected(&db);
    let off: Vec<&network::Member> = survey
        .off(&shared)
        .into_iter()
        .filter(|m| !connect.contains(&m.name) && (s.change || !declined.contains(&m.name)))
        .collect();
    let apart: Vec<String> = survey.kept_apart(&shared).into_iter().map(|m| m.name.clone()).collect();
    if !apart.is_empty() {
        s.tell(&format!(
            "Left alone, because whoever set them up kept them private (they publish no port, and share a network only with their own compose project): {}. `moi route list` shows them, and how to give one a name at home.",
            names(&apart)
        ));
    }
    if off.is_empty() {
        return Ok(());
    }
    let listed: Vec<String> = off.iter().map(|m| m.name.clone()).collect();
    let ending = crate::routes::ending(&loaded.config).to_string();
    let now: Vec<String> = off
        .iter()
        .map(|m| {
            let networks = if m.networks.is_empty() { "no network".to_string() } else { m.networks.join(", ") };
            format!(
                "{} ({}): a web page on port {}; on {networks}",
                m.name,
                m.what,
                m.page.map(|p| p.to_string()).unwrap_or_default()
            )
        })
        .collect();
    let example = off.first().map(|m| m.name.clone()).unwrap_or_default();
    let question = Question::yes_no(
        format!("Apps with a web page that are not on {shared}"),
        format!("Connect {} to {shared}?", if off.len() == 1 { "it" } else { "them" }),
        "they stay as they are: the reverse proxy does not reach them, and they get no name at home. Say no for a container that serves only other programs (an API, an admin port), or that you keep private on purpose. `moi init network` asks again.",
    )
    .now(now.join("\n"))
    .yes(format!(
        "moi connects each to {shared} as well; the networks it is on stay, and nothing in it restarts. The reverse proxy then reaches it, and it gets a name at home, like {example}.{ending}. moi connects it again whenever it is made again (an update of its compose project, a new image): its name goes into network.connect in {}.",
        s.paths.config.display()
    ))
    .undo(crate::undo::LISTED);
    match s.confirm(&question, true) {
        Some(true) => {
            let why = format!("{}: it has a web page, and the proxy reaches apps through {shared}", because(s, None));
            let mut done = Vec::new();
            for member in &off {
                match network::connect(&docker, &shared, &member.name, &why) {
                    Ok(()) => done.push(member.name.clone()),
                    Err(e) => s.tell(&format!(
                        "{} could not be connected to {shared} ({e}): the proxy does not reach it. `moi init network` tries again.",
                        member.name
                    )),
                }
            }
            let host = Arc::clone(s.host);
            edit::apply(host.as_ref(), s.paths, |text| {
                done.iter()
                    .fold(text.to_string(), |text, name| edit::append(&text, "network", "connect", &quoted(name)))
            })?;
            if !done.is_empty() {
                let mut all = connect.clone();
                all.extend(done.iter().cloned());
                let mut change = crate::talk::Change::new(
                    crate::talk::Place::Server,
                    format!("the containers moi keeps on {shared} ({})", in_config(s, "network.connect")),
                    "so that they are connected again when they are made again",
                )
                .after(names(&all))
                .undo(crate::undo::command(crate::undo::Action::All(
                    done.iter()
                        .map(|name| crate::undo::Action::ConfigRemove {
                            section: "network".into(),
                            key: "connect".into(),
                            item: quoted(name),
                        })
                        .collect(),
                )));
                if !connect.is_empty() {
                    change = change.before(names(connect));
                }
                s.changed(change);
            }
            let still: Vec<String> = declined.iter().filter(|n| !done.contains(n)).cloned().collect();
            if still.len() != declined.len() {
                keep_not_connected(&db, &still);
            }
            s.tell("moi keeps them connected. To have Docker do it without moi, add these lines to each one's compose file:");
            for member in &off {
                s.tell(&format!("  {}", network::compose_lines(member, &shared).replace('\n', "\n  ").trim_end()));
            }
        }
        Some(false) => {
            // remembered: not asked again until the owner names the group
            let mut kept = declined.clone();
            kept.extend(listed.iter().filter(|n| !declined.contains(n)).cloned());
            if kept != declined {
                keep_not_connected(&db, &kept);
                let database = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir)).db();
                let mut change = crate::talk::Change::new(
                    crate::talk::Place::Server,
                    format!("the containers moi leaves off {shared}, as you chose (in moi's database {})", database.display()),
                    "you said no to connecting them",
                )
                .after(names(&kept))
                .undo("`moi init network` asks about them again");
                if !declined.is_empty() {
                    change = change.before(names(&declined));
                }
                s.changed(change);
            }
        }
        None => s.leave_open(format!(
            "{} {} a web page and {} not on {shared}, so the proxy does not reach {} and {} no name at home: `moi init network` at a terminal asks to connect {}",
            names(&listed),
            if listed.len() == 1 { "has" } else { "have" },
            if listed.len() == 1 { "is" } else { "are" },
            if listed.len() == 1 { "it" } else { "them" },
            if listed.len() == 1 { "it has" } else { "they have" },
            if listed.len() == 1 { "it" } else { "them" },
        )),
    }
    Ok(())
}

/// Offer to make moi's own network. `None`: nobody said yes.
fn create_question(s: &mut Session<'_>, survey: &network::Survey) -> Option<(String, bool)> {
    let mut why = String::from("no Docker bridge network is shared by your containers");
    for (name, reason) in &survey.unfit {
        why.push_str(&format!(" ({name} is {reason})"));
    }
    let own = network::OWN;
    let no = "no network is shared: the reverse proxy reaches no app by name, and no app gets a name at home. `moi init network` asks again.";
    if survey.networks.contains_key(own) {
        // one of that name is there: moi's from an earlier run, or to be used as it is
        let question = Question::yes_no(format!("The Docker network {own}, which is there"), format!("Use {own}?"), no)
            .now(format!("{why}; a network called {own} is there."))
            .yes(format!(
                "moi uses {own} as the network your apps share: the reverse proxy joins it, and the apps with a web page are offered next. Nothing on it changes now."
            ))
            .undo("`moi init network` chooses again.");
        return s.confirm(&question, true)?.then(|| (own.to_string(), false));
    }
    let question = Question::yes_no("A Docker network for your apps to share", format!("Make {own}?"), no)
        .now(format!("{why}."))
        .yes(format!(
            "moi makes a Docker bridge network called {own}; the reverse proxy joins it, and the apps with a web page are offered next. No container restarts, and the networks they are on stay."
        ))
        .undo(crate::undo::LISTED);
    s.confirm(&question, true)?.then(|| (own.to_string(), true))
}

// ------------------------------------------------------------------------------------------- backup

fn backup_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok(loaded) = s.loaded() else { return standing };
    let backup = &loaded.config.backup;
    if backup.enabled {
        standing.set.push(format!(
            "every night at {} to {}: {} and every database",
            backup.schedule,
            backup.local_dir.clone().unwrap_or_default(),
            super::count(backup.paths.len(), "path", "paths")
        ));
    } else if !s.found.backup_paths.is_empty() {
        standing.missing.push("nothing on this server is backed up".to_string());
    }
    standing
}

fn backup_ask(s: &mut Session<'_>) -> Result<(), Error> {
    let loaded = s.loaded()?;
    let on = loaded.config.backup.enabled;
    if (on && !s.change) || s.found.backup_paths.is_empty() {
        return Ok(());
    }
    let open = "nothing on this server is backed up: `moi init backup` at a terminal asks where the backups go";
    if s.flags.backup_dir.is_none() && (s.flags.yes || !s.answered()) {
        // where archives go has no default that is right on any server
        if !on {
            s.leave_open(open);
        }
        return Ok(());
    }
    let proposed = loaded.config.backup.local_dir.clone().unwrap_or_else(|| super::backup_dir(s.found));
    let schedule = loaded.config.backup.schedule.clone();
    let dir = match &s.flags.backup_dir {
        Some(dir) => Some(dir.clone()),
        // where archives go has no default that is right on any server: `--yes` leaves it open
        None if s.flags.yes => None,
        None => {
            let question = Question::text(
                "Nightly backups of this server",
                format!("Where does the archive go? [{proposed}]:"),
                format!("the archive goes to {proposed}. Type `no` for no backups: nothing is kept if this server's disk fails."),
            )
            .now(format!(
                "{} What makes this server yours: {}, and a dump of every database. Media and downloads are never backed up.",
                if on {
                    format!("backups run every night to {}.", loaded.config.backup.local_dir.clone().unwrap_or_default())
                } else {
                    "nothing is backed up.".to_string()
                },
                names(&s.found.backup_paths)
            ))
            .yes(format!(
                "a directory from the root, like /mnt/backup/moi: every night at {schedule} moi puts these into an archive there. Best on another disk than the one they are on; when that disk is not mounted, the backup waits for it rather than fill this one. With R2 (next), a copy goes off this server too."
            ))
            .undo("`moi init backup` and type another directory, or `no` to stop them.");
            match s.answer(&question) {
                Reply::Said(answer) if answer.is_empty() => Some(proposed),
                Reply::Said(answer) if matches!(answer.to_lowercase().as_str(), "n" | "no") => {
                    if on {
                        s.set("backup", "enabled", "false")?;
                        s.changed(
                            crate::talk::Change::new(
                                crate::talk::Place::Server,
                                format!("backups ({})", in_config(s, "backup.enabled")),
                                because(s, None),
                            )
                            .before(format!("every night at {schedule}"))
                            .after("off: nothing is backed up; the archives made so far stay where they are")
                            .undo("`moi init backup` and type a directory"),
                        );
                    }
                    return Ok(());
                }
                Reply::Said(answer) => Some(answer),
                _ => None,
            }
        }
    };
    let Some(dir) = dir else {
        if !on {
            s.leave_open(open);
        }
        return Ok(());
    };
    // the directory backups go to already: nothing to change
    if on
        && loaded.config.backup.local_dir.as_deref().map(|d| d.trim_end_matches('/')) == Some(dir.trim_end_matches('/'))
    {
        s.say(&format!("Backups stay as they are: every night at {schedule} to {dir}."));
        return Ok(());
    }
    if !dir.starts_with('/') {
        return Err(Error::Usage(format!(
            "{dir} is not a directory from the root, so backups were not changed: type it like /mnt/backup/moi (`moi init backup`)"
        )));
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
        if edit::has(&text, "backup", "enabled").is_some() {
            text = edit::set(&text, "backup", "enabled", "true");
        }
        if edit::has(&text, "backup", "paths").is_none() {
            let paths: Vec<String> = found.backup_paths.iter().map(|p| quoted(p)).collect();
            text = edit::set(&text, "backup", "paths", &format!("[{}]", paths.join(", ")));
        }
        if let Some(mount) = &mount {
            text = edit::set(&text, "backup", "require_mount", &quoted(mount));
        }
        text
    })?;
    let why = because(s, s.flags.backup_dir.as_ref().map(|_| "--backup-dir"));
    let mut change = crate::talk::Change::new(
        crate::talk::Place::Server,
        format!("backups ([backup] in {})", s.paths.config.display()),
        why,
    )
    .after(format!(
        "every night at {schedule} to {dir}{}: {} and every database",
        mount.as_ref().map(|m| format!(" (waits for {m} to be mounted)")).unwrap_or_default(),
        names(&s.found.backup_paths)
    ))
    .undo("`moi init backup` and type `no`");
    if on {
        change =
            change.before(format!("every night to {}", loaded.config.backup.local_dir.clone().unwrap_or_default()));
    }
    s.changed(change);
    Ok(())
}

// -------------------------------------------------------------------------------------------- login

/// The owner said no to moi's screen at login: not asked again (the `settings` table).
const LOGIN_DECLINED: &str = "init.login_declined";

fn login_look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let declined = s.state().is_ok_and(|(_, _, db)| db.setting(LOGIN_DECLINED).is_some());
    if crate::screen::login::installed(s.host.as_ref()) {
        standing.set.push("moi's screen greets you at login".to_string());
    } else if declined {
        standing.set.push("the system's own text at login, as you chose".to_string());
    } else {
        standing.missing.push("whether moi's screen greets you when you log in".to_string());
    }
    standing
}

/// The question about moi's screen at login, with what it turns off on this system.
fn login_question(host: &dyn Host) -> Question {
    crate::screen::login::question(host)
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
        let question = login_question(host.as_ref());
        // Enter keeps what was decided: a no stays a no
        let declined = s.state().is_ok_and(|(_, _, db)| db.setting(LOGIN_DECLINED).is_some());
        s.confirm(&question, !declined || login::installed(host.as_ref()))
    };
    match wanted {
        Some(true) => {
            let was = login::installed(host.as_ref());
            login::install(host.as_ref(), binary)?;
            if let Ok((_, _, db)) = s.state() {
                db.unset_setting(LOGIN_DECLINED);
            }
            if !was {
                let why = because(s, s.flags.login_screen.then_some("--login-screen"));
                s.changed(
                    crate::talk::Change::new(crate::talk::Place::Server, login::SCRIPT, why)
                        .before("the system's own text at login")
                        .after("moi's screen at every login")
                        .undo("`moi init login` and answer no"),
                );
            }
        }
        Some(false) => {
            if login::installed(host.as_ref()) {
                match login::remove(host.as_ref()) {
                    Ok(_) => s.changed(
                        crate::talk::Change::new(crate::talk::Place::Server, login::SCRIPT, because(s, None))
                            .before("moi's screen at every login")
                            .after("the system's own text again")
                            .undo("`moi init login` and answer yes"),
                    ),
                    Err(problem) => s.tell(&format!("not put back as it was: {problem}")),
                }
            }
            if let Ok((_, _, db)) = s.state() {
                db.set_setting(LOGIN_DECLINED, "1");
            }
        }
        None => s.leave_open(
            "whether moi's screen greets you at login: `moi init --login-screen`, or `moi init login` at a terminal",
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
        standing.missing.push("whether moi may clear Docker's leftovers every week".to_string());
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
                s.tell(&format!(
                    "moi's check {} does not run yet ({e}), so nothing left over on this server is offered for removal now.",
                    check.name()
                ));
                proven = false;
            }
        }
        if !proven {
            s.cleanup = Some(
                "a check of moi's does not run yet, so nothing left over on this server was offered for removal: `moi clean` once `moi check` runs".to_string(),
            );
        } else {
            let backed_up = backup_now(s, &loaded, &state, &db);
            if !backed_up {
                s.cleanup = Some(if loaded.config.backup.enabled {
                    "the full backup in this run failed, so nothing left over that holds data was offered for removal: `moi clean` once `moi backup` works".to_string()
                } else {
                    "backups are off, so nothing left over that holds data was offered for removal: `moi clean` shows it all".to_string()
                });
            }
            // one question for each thing nobody uses, as `moi doctor` asks (4M, 4H of QA pass 4): each
            // unused secret, then each leftover that is not data
            crate::secret::offer_unused(host.as_ref(), &loaded.paths, &state.archive(), &db);
            let done = crate::clean::offer_each(&host, &config, &state, &db, "moi init", s.out);
            // data goes only after a whole backup and its group's name typed, which is `moi clean`'s
            let data: Vec<u64> = crate::clean::survey(&host, &config, &state, Some(&db))
                .items
                .iter()
                .filter(|i| i.class == crate::clean::Class::Data)
                .map(crate::clean::Item::bytes)
                .collect();
            if !data.is_empty() {
                s.leave_open(format!(
                    "{} of data left over ({}): `moi clean` at a terminal asks, {}with the name of its group typed",
                    super::count(data.len(), "directory", "directories"),
                    crate::audit::human(data.iter().sum()),
                    if backed_up { "" } else { "after a whole backup, " }
                ));
            }
            if !done.failed.is_empty() {
                s.leave_open(format!(
                    "{} could not be removed: `moi clean` says why and asks again",
                    super::count(done.failed.len(), "thing", "things")
                ));
            }
        }
    } else {
        // nobody to ask: nothing that moi did not make is removed
        let found = crate::clean::survey(&host, &config, &state, Some(&db));
        let marked = found.items.iter().filter(|i| i.class == crate::clean::Class::Marked).count();
        if marked == 0 {
            s.cleanup = Some(
                "nobody was at a terminal to ask, so nothing was offered for removal: `moi clean` at a terminal shows what is left over"
                    .to_string(),
            );
        } else {
            s.leave_open(format!(
                "{} left over on this server, nobody's ({}); nothing was removed: `moi clean` at a terminal shows them and asks",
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
    let was = loaded.config.clean.weekly;
    let schedule = loaded.config.clean.schedule.clone();
    let question = Question::yes_no(
        "Docker's leftovers, every week",
        "Clear them every week?",
        "nothing is cleared without you; `moi clean` shows what is left over, with its size, and asks.",
    )
    .now(match (decided, was) {
        (true, true) => format!("moi clears Docker's leftovers every week ({schedule}): its build cache, images no tag names any more, and the stopped containers of finished one-off tasks."),
        (true, false) => "Docker's leftovers are cleared only when you say so: its build cache, images no tag names any more, and the stopped containers of finished one-off tasks. They only take disk space.".to_string(),
        _ => "Docker keeps what builds leave behind (its build cache), images that no tag names any more, and the stopped containers of finished one-off tasks. They only take disk space.".to_string(),
    })
    .yes(format!(
        "moi removes them every week ({schedule}). Never an image a container could go back to (one with a tag, or one a container uses), never a volume, never a running container."
    ))
    .undo("`moi init cleanup` and answer no. What was removed is not kept: an image is pulled again when it is needed.");
    // Enter keeps what was decided
    let answer = if s.flags.weekly_clean { Some(true) } else { s.remove(&question, !decided || was) };
    match answer {
        Some(weekly) => {
            s.set("clean", "weekly", if weekly { "true" } else { "false" })?;
            if weekly != was || !decided {
                let why = because(s, s.flags.weekly_clean.then_some("--weekly-clean"));
                let state = |on: bool| if on { format!("cleared every week ({schedule})") } else { "cleared only when you say so".to_string() };
                let mut change = crate::talk::Change::new(
                    crate::talk::Place::Server,
                    format!("Docker's leftovers ({})", in_config(s, "clean.weekly")),
                    why,
                )
                .after(state(weekly))
                .undo(format!("`moi init cleanup` and answer {}", if weekly { "no" } else { "yes" }));
                if decided {
                    change = change.before(state(was));
                }
                s.changed(change);
            }
        }
        None => s.leave_open(
            "whether moi may clear Docker's leftovers every week: `moi init --weekly-clean`, or `moi init cleanup` at a terminal",
        ),
    }
    Ok(())
}

/// A full backup, now. Whether it succeeded.
fn backup_now(s: &mut Session<'_>, loaded: &Loaded, state: &StateDir, db: &crate::state::db::Db) -> bool {
    if !loaded.config.backup.enabled {
        s.tell("Backups are off, so nothing left over that holds data is offered for removal: only what a backup has a copy of is.");
        return false;
    }
    s.tell("A full backup first: only what a backup has a copy of is offered for removal.");
    let config = Arc::new(loaded.config.clone());
    let task = crate::ui::current()
        .task("backup")
        .explain("everything that makes this server this server is copied before anything is offered for removal");
    let report = crate::backup::run::run(s.host, &config, &loaded.paths, state, db, &loaded.masker, &mut |_| {});
    let ok = report.as_ref().is_ok_and(|r| r.ok);
    let why = match &report {
        Ok(r) => r.error.clone(),
        Err(e) => Some(e.to_string()),
    };
    task.end(ok, why.as_deref().unwrap_or_default());
    if ok {
        s.tell("The backup finished.");
    } else {
        s.tell(&format!(
            "The backup did not succeed ({}), so nothing left over that holds data is offered for removal. `moi backup` tries again and says more.",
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

/// The groups the owner may name, each with what it is: the body of the question at the start of a
/// later run.
pub fn menu() -> String {
    GROUPS.iter().filter(|g| g.ask.is_some()).map(|g| format!("{}: {}", g.key, g.what)).collect::<Vec<_>>().join("\n")
}

/// One step of the run: a group, asked whole or (`only`) for what a group named on the command line
/// needs of it.
#[derive(Debug, Clone, Copy)]
pub struct Planned {
    pub group: &'static Group,
    /// The named group that needs this one first: then only that is asked.
    pub only: Option<&'static Group>,
}

/// The groups this run asks, in their order, decided before the first is asked. Groups named on the
/// command line (`named`): those and nothing else, with what one of them needs of another first. Else
/// on a first run every one, later those that miss something and those the owner named at the start.
pub fn planned(session: &Session<'_>, chosen: &[String], named: bool) -> Vec<Planned> {
    let wanted = |g: &Group| chosen.iter().any(|c| c == g.key);
    let mut plan = Vec::new();
    for g in GROUPS.iter().filter(|g| g.ask.is_some()) {
        let Some(look) = g.look else { continue };
        if named {
            if wanted(g) {
                plan.push(Planned { group: g, only: None });
                continue;
            }
            // a group named needs this one first, and it lacks that
            let needs = GROUPS
                .iter()
                .filter(|n| wanted(n))
                .find(|n| n.first.is_some_and(|f| f.group == g.key && (f.missing)(session).is_some()));
            if let Some(by) = needs {
                plan.push(Planned { group: g, only: Some(by) });
            }
        } else if session.first || wanted(g) || !look(session).missing.is_empty() {
            plan.push(Planned { group: g, only: None });
        }
    }
    plan
}

/// The groups that still miss something and this run did not ask: said at the end, with the command.
pub fn still_missing(session: &Session<'_>, plan: &[Planned]) -> Vec<(&'static Group, Vec<String>)> {
    GROUPS
        .iter()
        .filter(|g| g.ask.is_some() && !plan.iter().any(|p| p.only.is_none() && p.group.key == g.key))
        .filter_map(|g| Some((g, g.look?(session).missing)).filter(|(_, missing)| !missing.is_empty()))
        .collect()
}

/// What a run that named its groups left missing, in words: each group by its name with the command
/// that asks it, and what it misses. One on the line itself, more one to a line.
pub fn still_missing_text(still: &[(&Group, Vec<String>)]) -> String {
    let lines: Vec<String> = still
        .iter()
        .map(|(group, missing)| format!("{} (moi init {}): {}", heading(group), group.key, missing.join("; ")))
        .collect();
    match lines.as_slice() {
        [] => String::new(),
        [one] => format!("still missing: {one}"),
        more => format!("still missing:\n{}", more.iter().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")),
    }
}

/// A group's title as a heading: its first letter capital.
pub fn heading(group: &Group) -> String {
    let mut chars = group.title.chars();
    chars.next().map(|first| first.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// One group as a step of the run (ARCHITECTURE.md § Init): its header, what it holds now, its
/// questions, and one line that closes it with what changed.
pub fn step(session: &mut Session<'_>, planned: &Planned, n: usize, of: usize, chosen: &[String]) -> Result<(), Error> {
    let group = planned.group;
    let (Some(look), Some(mut ask)) = (group.look, group.ask) else { return Ok(()) };
    session.change = chosen.iter().any(|c| c == group.key);
    let title = heading(group);
    if !session.flags.json {
        let _ = write!(session.out, "{}", crate::talk::step_header(n, of, &title));
    }
    fresh(session, group.key);
    let before = look(session);
    if !session.flags.json {
        for line in &before.set {
            session.tell(&format!("  {line}"));
        }
        for line in &before.missing {
            session.tell(&format!("  to do: {line}"));
        }
    }
    if let Some(by) = planned.only
        && let Some(first) = by.first
    {
        let what = (first.missing)(session).unwrap_or_default();
        session.tell(&format!(
            "{} needs this first ({what}): moi asks only that, and nothing else of this group (`moi init {}` asks all of it).",
            heading(by),
            group.key
        ));
        ask = first.ask;
    }
    let kept = session.host.changes().len();
    ask(session)?;
    if !session.flags.json {
        let changed = session.host.changes().since(kept);
        let after = look(session);
        let new: Vec<&str> = after.set.iter().filter(|l| !before.set.contains(l)).map(String::as_str).collect();
        let done: Vec<&str> =
            before.missing.iter().filter(|l| !after.missing.contains(l)).map(String::as_str).collect();
        let what = if !new.is_empty() {
            Some(new.join("; "))
        } else if !done.is_empty() {
            Some(format!("done: {}", done.join("; ")))
        } else if !changed.is_empty() {
            // what the step did shows nowhere in what is set: a removal, say
            let whats: Vec<String> = changed
                .iter()
                .map(|c| match &c.after {
                    Some(after) => format!("{}: {after}", c.what),
                    None => format!("{} removed", c.what),
                })
                .collect();
            Some(whats.join("; "))
        } else {
            None
        };
        let _ = write!(session.out, "{}", crate::talk::step_done(&title, what.as_deref()));
    }
    Ok(())
}

/// A group judged from what is there now, not from the daemon's last look (which may be old, or
/// never come while the daemon is stopped): the group's own sync runs first, AdGuard Home's rewrites,
/// Homepage's cards and Beszel's systems, and what it changed is shown as it happens.
fn fresh(session: &mut Session<'_>, key: &str) {
    let Ok((loaded, state, db)) = session.state() else { return };
    let cx = crate::routes::Cx { host: session.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(Arc::clone(session.host));
    // what does not work is judged by the group's look right after, and asked about by the group itself
    let lines: Vec<String> = match key {
        "adguard" if session.found.docker && crate::house::kept(&db).in_use => {
            crate::house::sync(&cx, &docker, None).lines
        }
        "homepage" if session.found.docker => crate::homepage::cards::keep(&cx, &docker)
            .filter(|synced| synced.problem.is_none())
            .and_then(|synced| synced.summary())
            .into_iter()
            .collect(),
        "beszel" if loaded.config.beszel.enabled => crate::beszel::keep(session.host, &loaded.config, &db).done,
        _ => return,
    };
    for line in &lines {
        session.tell(&format!("  {line}"));
    }
}

/// The overview at the start of a later run: one line for each group, `✓` where it is set and `•`
/// where something is to do, with a few words, cut to the width. With `verbose`, every line each
/// group holds. `only`: the groups named on the command line, the only ones shown; none, every one.
pub fn overview(session: &Session<'_>, verbose: bool, only: &[String]) -> Vec<String> {
    let width = crate::talk::width();
    let cut = |text: String| -> String {
        // two columns of indent and two of the mark go before it
        let room = width.saturating_sub(4).max(12);
        if text.chars().count() <= room {
            return text;
        }
        let mut short: String = text.chars().take(room - 1).collect();
        short.push('…');
        short
    };
    let mut lines = Vec::new();
    for (group, standing) in standings(session) {
        if (standing.set.is_empty() && standing.missing.is_empty())
            || (!only.is_empty() && !only.iter().any(|g| g == group.key))
        {
            continue;
        }
        let title = heading(group);
        if verbose {
            let mark = if standing.missing.is_empty() { crate::talk::tick() } else { "•".to_string() };
            lines.push(format!("{mark} {title} [{}]", group.key));
            lines.extend(standing.set.iter().map(|l| format!("    {l}")));
            lines.extend(standing.missing.iter().map(|l| format!("    to do: {l}")));
        } else if let Some(todo) = standing.missing.first() {
            lines.push(format!("• {}", cut(format!("{title} [{}]: {todo}", group.key))));
        } else {
            let said = standing.set.first().cloned().unwrap_or_default();
            lines.push(format!("{} {}", crate::talk::tick(), cut(format!("{title} [{}]: {said}", group.key))));
        }
    }
    lines
}

/// `text` with each line wrapped to `width` columns: a paragraph goes on at the margin, an indented
/// line (one of a list) two columns further in; every line ends with a line break.
pub fn wrapped(text: &str, width: usize) -> String {
    let mut out = String::new();
    for line in text.split('\n') {
        if line.trim().is_empty() {
            out.push('\n');
            continue;
        }
        let indent = line.len() - line.trim_start_matches(' ').len();
        let room = width.saturating_sub(if indent == 0 { 0 } else { indent + 2 }).max(12);
        for (n, part) in crate::talk::wrap(line.trim_start_matches(' '), room).into_iter().enumerate() {
            // a paragraph goes on at its margin; a line of a list under its first word
            let pad = if n == 0 || indent == 0 { indent } else { indent + 2 };
            out.push_str(&" ".repeat(pad));
            out.push_str(&part);
            out.push('\n');
        }
    }
    out
}
