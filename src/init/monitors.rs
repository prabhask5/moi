//! `moi init`'s group "notifications and Uptime Kuma" (ARCHITECTURE.md § Alerts): Uptime Kuma
//! installed where none runs, its login, where alerts go, the watchdog, the first sync and the status
//! page. Every question has a flag in [`Answers`].
//!
//! Uptime Kuma drops a session that is silent for half a minute, and the user takes longer than that
//! over a question: every step signs in for itself.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::groups::{Reply, Session, Standing};
use crate::docker::Docker;
use crate::error::Error;
use crate::monitors::alerts::{self, Mail, Own, User};
use crate::monitors::kuma::Kuma;
use crate::monitors::{self, install, page};
use crate::talk::{Change, Place, Question, Steps};

/// The answers to this group's questions, given on the command line.
#[derive(Debug, Clone, Default, clap::Args)]
pub struct Answers {
    /// Do not install Uptime Kuma where none runs
    #[arg(long)]
    pub no_kuma: bool,
    /// The user moi makes in a new Uptime Kuma [default: admin]
    #[arg(long, value_name = "NAME")]
    pub kuma_user: Option<String>,
    /// How this server tells you when something is wrong: email, phone, both or none
    #[arg(long, value_name = "HOW", value_parser = ["email", "phone", "both", "none"])]
    pub alerts: Option<String>,
    /// A notification that is in Uptime Kuma already, to use as it is (may be given more than once)
    #[arg(long, value_name = "NAME")]
    pub notification: Vec<String>,
    /// The mail service: resend, brevo, smtp2go, mailjet, gmail, or other with --smtp-host
    #[arg(long, value_name = "SERVICE", value_parser = ["resend", "brevo", "smtp2go", "mailjet", "gmail", "other"])]
    pub email_provider: Option<String>,
    /// A file that holds the mail service's key or password and nothing else
    #[arg(long, value_name = "FILE")]
    pub email_key_file: Option<PathBuf>,
    /// The SMTP login, where the mail service gives each account its own
    #[arg(long, value_name = "LOGIN")]
    pub email_user: Option<String>,
    /// The address alerts are sent from
    #[arg(long, value_name = "ADDRESS")]
    pub email_from: Option<String>,
    /// The address alerts are sent to
    #[arg(long, value_name = "ADDRESS")]
    pub email_to: Option<String>,
    /// Another mail server's name
    #[arg(long, value_name = "HOST")]
    pub smtp_host: Option<String>,
    /// Another mail server's port [default: 465]
    #[arg(long, value_name = "PORT")]
    pub smtp_port: Option<u16>,
    /// Your own ntfy server, in place of https://ntfy.sh
    #[arg(long, value_name = "URL")]
    pub ntfy_server: Option<String>,
    /// A file that holds the access token of your own ntfy server and nothing else
    #[arg(long, value_name = "FILE")]
    pub ntfy_token_file: Option<PathBuf>,
    /// Give moi's notifications to every monitor made in Uptime Kuma from now on, also by other tools
    #[arg(long)]
    pub default_notifications: bool,
    /// A file that holds the ping address of a Healthchecks.io check and nothing else: the watchdog
    #[arg(long, value_name = "FILE", conflicts_with = "no_watchdog")]
    pub watchdog_url_file: Option<PathBuf>,
    /// No watchdog
    #[arg(long)]
    pub no_watchdog: bool,
    /// Make the status page without asking
    #[arg(long, conflicts_with = "no_status_page")]
    pub status_page: bool,
    /// No status page
    #[arg(long)]
    pub no_status_page: bool,
    /// The status page's title [default: the server's name and "status"]
    #[arg(long, value_name = "TEXT")]
    pub status_title: Option<String>,
    /// The line under the status page's title
    #[arg(long, value_name = "TEXT")]
    pub status_description: Option<String>,
    /// The line at the bottom of the status page
    #[arg(long, value_name = "TEXT")]
    pub status_footer: Option<String>,
    /// Give the status page this public name, open to anyone (a route of moi's; `none`: no public name)
    #[arg(long, value_name = "NAME")]
    pub status_name: Option<String>,
    /// Install moi's own Uptime Kuma in place of one of yours (asked at a terminal where yours does not fit moi)
    #[arg(long, conflicts_with = "no_kuma")]
    pub kuma_own: bool,
}

/// What the user decided that no key of `moi.toml` holds (the `settings` table): `declined`, or what
/// was done.
const KUMA: &str = "init.kuma";
const WATCHDOG: &str = "init.watchdog";
const STATUS_PAGE: &str = "init.status_page";
const DECLINED: &str = "declined";

/// The secret the watchdog's ping address is kept as.
const PING_SECRET: &str = "healthchecks_ping_url";

fn decided(s: &Session<'_>, key: &str) -> Option<String> {
    s.state().ok().and_then(|(_, _, db)| db.setting(key))
}

fn decide(s: &Session<'_>, key: &str, value: &str) {
    if let Ok((_, _, db)) = s.state() {
        db.set_setting(key, value);
    }
}

fn quoted(text: &str) -> String {
    crate::secret::quote(text)
}

/// Somebody types: questions may be asked again when an answer did not work.
fn typing(s: &Session<'_>) -> bool {
    !s.flags.yes && !s.flags.json && s.host.at_terminal()
}

/// A flag's value, else the answer to a question, else (Enter, `--yes`) the default.
fn value(s: &mut Session<'_>, flag: Option<&String>, question: &Question, default: Option<&str>) -> Option<String> {
    if let Some(given) = flag {
        return Some(given.clone());
    }
    match s.answer(question) {
        Reply::Said(answer) if !answer.is_empty() => Some(answer),
        Reply::Said(_) | Reply::Default => default.map(str::to_string),
        Reply::Nobody => None,
    }
}

/// A secret: from the file a flag names, else typed without echo. Never taken from `--yes`.
fn secret(s: &mut Session<'_>, file: Option<&PathBuf>, question: &Question) -> Result<Option<String>, Error> {
    if let Some(file) = file {
        let text =
            s.host.read_to_string(file).map_err(|e| Error::host(format!("cannot read {}", file.display()), e))?;
        return Ok(Some(text.trim().to_string()).filter(|t| !t.is_empty()));
    }
    if !typing(s) {
        return Ok(None);
    }
    Ok(crate::talk::ask_line(s.host.as_ref(), question).filter(|t| !t.is_empty()))
}

/// A line of `moi.toml` set by this group, as a change on this server.
fn config_change(s: &mut Session<'_>, key: &str, before: Option<String>, after: &str, why: &str) {
    let mut change = Change::new(Place::Server, format!("{} {key}", s.paths.config.display()), why)
        .after(after.to_string())
        .undo("`moi init monitors` asks again and changes it");
    if let Some(before) = before {
        change = change.before(before);
    }
    s.changed(change);
}

// --------------------------------------------------------------------------------------------- look

pub fn look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok(loaded) = s.loaded() else { return standing };
    let config = &loaded.config;
    let kuma = &config.monitors.kuma;
    if !kuma.enabled {
        if s.found.kuma_url.is_some() {
            standing.missing.push("Uptime Kuma runs here, and moi makes no monitors in it yet".to_string());
        } else if s.found.docker {
            standing.missing.push(format!("no Uptime Kuma: {}", monitors::NOBODY));
        }
        return standing;
    }
    // where Kuma is: its address as moi reaches it, or the container it runs in when that has none
    let place = monitors::url(s.host, config).filter(|url| !url.trim().is_empty()).map_or_else(
        || format!("in the container {}", kuma.container.clone().unwrap_or_default()),
        |url| format!("at {url}"),
    );
    match &kuma.username {
        Some(user) => standing.set.push(format!("Uptime Kuma {place}, signed in as {user}")),
        None => {
            standing.set.push(format!("Uptime Kuma {place}"));
            standing.missing.push("no Uptime Kuma login: moi cannot make or keep its monitors".to_string());
            return standing;
        }
    }
    let Ok((_, _, db)) = s.state() else { return standing };
    let told = monitors::who_is_told(config, &db);
    if !told.places.is_empty() {
        standing.set.push(format!("alerts go to {}", alerts::sentence(&told.places)));
    } else if !kuma.notifications.is_empty() {
        standing.set.push(format!("alerts go through {}", kuma.notifications.join(", ")));
    } else if !told.unknown {
        standing.missing.push(monitors::NOBODY.to_string());
    }
    let watchdog = db.setting(WATCHDOG);
    if told.watchdog || config.monitors.healthchecks.ping_url.is_some() {
        standing.set.push("a watchdog at healthchecks.io".to_string());
    } else if watchdog.as_deref() == Some(DECLINED) {
        standing.set.push("no watchdog, as you chose".to_string());
    } else {
        standing.missing.push("no watchdog: when this server or Uptime Kuma is down, nobody is told".to_string());
    }
    match db.setting(STATUS_PAGE).as_deref() {
        Some(DECLINED) => standing.set.push("no status page, as you chose".to_string()),
        Some(_) => standing.set.push(format!("the status page /status/{} in Uptime Kuma", page::SLUG)),
        None => standing.missing.push(
            "whether Uptime Kuma shows a status page (one page of how this server is, for whoever has its address)"
                .to_string(),
        ),
    }
    standing
}

// ---------------------------------------------------------------------------------------------- ask

pub fn ask(s: &mut Session<'_>) -> Result<(), Error> {
    if !place(s)? {
        return Ok(());
    }
    if !login(s)? {
        return Ok(());
    }
    let chosen = where_alerts_go(s)?;
    let watched = watchdog(s)?;
    sync(s, chosen || watched)?;
    status_page(s)
}

/// How long a session with Kuma may sit unused and still be used again. Kuma drops one that was
/// silent for about 45 seconds; a question to the user takes longer than this, a `--yes` run less.
const SESSION_KEEPS: Duration = Duration::from_secs(15);

thread_local! {
    /// The session the step before left: whose it is (the server, the address, the user), the
    /// session, and when it was last used.
    static SESSION: std::cell::RefCell<Option<(String, Kuma, std::time::Instant)>> = const { std::cell::RefCell::new(None) };
}

/// A session with Kuma that goes back to where the next step finds it.
struct Kept {
    whose: String,
    kuma: Option<Kuma>,
}

impl std::ops::Deref for Kept {
    type Target = Kuma;
    fn deref(&self) -> &Kuma {
        match &self.kuma {
            Some(kuma) => kuma,
            None => unreachable!("the session is there until the drop"),
        }
    }
}

impl std::ops::DerefMut for Kept {
    fn deref_mut(&mut self) -> &mut Kuma {
        match &mut self.kuma {
            Some(kuma) => kuma,
            None => unreachable!("the session is there until the drop"),
        }
    }
}

impl Drop for Kept {
    fn drop(&mut self) {
        if let Some(kuma) = self.kuma.take() {
            let whose = std::mem::take(&mut self.whose);
            SESSION.with(|kept| *kept.borrow_mut() = Some((whose, kuma, std::time::Instant::now())));
        }
    }
}

/// Sign in with what the configuration holds now, or go on with the session the step before used:
/// Kuma lets a user sign in only so often in a minute, and this group has many steps.
fn connect(s: &Session<'_>) -> Result<Kept, String> {
    let loaded = s.loaded().map_err(|e| e.to_string())?;
    let kuma = &loaded.config.monitors.kuma;
    let whose = format!(
        "{:p} {} {}",
        Arc::as_ptr(s.host),
        monitors::url(s.host, &loaded.config).unwrap_or_default(),
        kuma.username.as_deref().unwrap_or_default()
    );
    let kept = SESSION.with(|kept| kept.borrow_mut().take());
    if let Some((theirs, mut kuma, used)) = kept
        && theirs == whose
        && used.elapsed() < SESSION_KEEPS
        // one that broke in the step before does not answer this either
        && kuma.needs_setup().is_ok()
    {
        return Ok(Kept { whose, kuma: Some(kuma) });
    }
    let kuma = monitors::connect(s.host, &loaded.config).map_err(|e| e.to_string())?;
    Ok(Kept { whose, kuma: Some(kuma) })
}

/// What a yes to Uptime Kuma means for the user's server: the monitors moi makes there.
const MONITORS_MADE: &str = "a monitor for each of moi's checks (resources, storage, services), for the backups, and for each public name; each carries the tag `moi`, and moi keeps them right from then on";

/// Step one: an Uptime Kuma to use. One that is configured or runs here is used where it is; where
/// none runs, moi's own is installed after a yes. `false`: there is none to go on with.
fn place(s: &mut Session<'_>) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let kuma = &loaded.config.monitors.kuma;
    let docker = Docker::new(Arc::clone(s.host));
    let there = if s.found.docker { install::existing(&docker) } else { None };
    if kuma.enabled {
        // the one in use, where it is the user's and does not fit (or the flag asks for moi's own)
        let mine = install::installed(s.host.as_ref());
        let theirs = match (&kuma.container, &there) {
            (Some(container), _) if !(mine && container == install::CONTAINER) => Some(container.clone()),
            (None, Some((container, _))) if s.flags.alerts_flags.kuma_own && !mine => Some(container.clone()),
            _ => None,
        };
        if let Some(container) = theirs {
            replace(s, &docker, &container)?;
        }
        return Ok(true);
    }
    // moi's own, from a run that stopped before it answered (slow to start, or its image half
    // downloaded): installed again, which starts it and waits, never taken for somebody's
    let own = install::installed(s.host.as_ref())
        && there.as_ref().is_none_or(|(container, _)| container == install::CONTAINER);
    if let Some((container, false)) = there.as_ref().filter(|_| !own) {
        // one that is there is used, never installed a second time: stopped, it is the user's to start
        s.say(&format!(
            "Uptime Kuma is installed here (the container {container}) but is not running. moi uses the one you have and installs no second one."
        ));
        s.leave_open(format!(
            "Uptime Kuma (the container {container}) is stopped, so moi made no monitors: start it (`docker start {container}`), then `moi init monitors`"
        ));
        return Ok(false);
    }
    // one of the user's that runs and does not fit: the one question first
    if let Some((container, true)) = there.as_ref().filter(|_| !own) {
        match replace(s, &docker, container)? {
            Replaced::Yes => return Ok(true),
            Replaced::Failed => return Ok(false),
            Replaced::No => {}
        }
    }
    if let Some(url) = s.found.kuma_url.clone().filter(|_| !own) {
        let container = s.found.kuma_container.clone();
        let question = Question::yes_no(
            format!("Uptime Kuma at {url}"),
            "May moi make its monitors there?",
            "moi makes no monitors, so nobody is told when something on this server breaks; `moi status` and moi's screen say so. `moi init monitors` asks again",
        )
        .now(match &container {
            Some(container) => format!("Uptime Kuma runs on this server, in the container {container}, and has no monitors of moi's"),
            None => "Uptime Kuma runs on this server and has no monitors of moi's".to_string(),
        })
        .yes(format!(
            "moi signs in to it and makes {MONITORS_MADE}. Monitors that are there stay as they are; where one of yours watches the same thing, moi asks before it touches it"
        ))
        .undo("`moi uninstall` offers to delete every monitor moi makes (each carries the tag `moi`); `moi monitors list` names each, and `moi monitors manual` with its name makes one yours");
        match s.confirm(&question, true) {
            Some(true) => {
                // an address Docker does not keep is looked up each time, by the container
                match container.filter(|_| !s.found.kuma_url_stays) {
                    Some(container) => {
                        s.set("monitors.kuma", "container", &quoted(&container))?;
                        config_change(
                            s,
                            "[monitors.kuma] container",
                            None,
                            &container,
                            "you said yes to making monitors in the Uptime Kuma that runs here",
                        );
                    }
                    None => {
                        s.set("monitors.kuma", "url", &quoted(&url))?;
                        config_change(
                            s,
                            "[monitors.kuma] url",
                            None,
                            &url,
                            "you said yes to making monitors in the Uptime Kuma that runs here",
                        );
                    }
                }
                return Ok(true);
            }
            Some(false) => return Ok(false),
            None => {
                s.leave_open(
                    "Uptime Kuma runs here and moi makes no monitors in it yet: `moi init monitors` at a terminal asks",
                );
                return Ok(false);
            }
        }
    }
    if !s.found.docker || !docker.ping() {
        return Ok(false);
    }
    let nobody = format!("no Uptime Kuma: {}", monitors::NOBODY);
    if let Some((container, _)) = there.filter(|_| !own) {
        s.say(&format!(
            "Uptime Kuma runs here (the container {container}), but moi cannot reach it: it has no address on a network of this server's. moi installs no second one."
        ));
        let connect = match &loaded.config.network.shared {
            Some(network) => {
                format!("connect it to the shared network (`docker network connect {network} {container}`)")
            }
            None => "`moi init network` names the network your apps share; connect it to that".to_string(),
        };
        s.leave_open(format!(
            "the Uptime Kuma in the container {container} cannot be reached by moi: {connect}, then `moi init monitors`"
        ));
        return Ok(false);
    }
    let Some(network) = loaded.config.network.shared.clone() else {
        s.leave_open(format!(
            "{nobody}. It is installed on the network your apps share, which `moi init network` sets first"
        ));
        return Ok(false);
    };
    let declined = decided(s, KUMA).as_deref() == Some(DECLINED);
    if own {
        s.say(&format!(
            "moi's Uptime Kuma in {} did not answer the last time: it is started again and waited for",
            install::DIR
        ));
    } else if s.flags.alerts_flags.no_kuma || (declined && !typing(s)) {
        decide(s, KUMA, DECLINED);
        s.leave_open(format!("{nobody}: `moi init monitors` installs it"));
        return Ok(false);
    }
    let question = Question::yes_no(
        "Uptime Kuma, installed by moi",
        "Install it?",
        format!(
            "nothing is installed, and {}. `moi status`, `moi audit` and moi's screen say so; `moi init monitors` asks again",
            monitors::NOBODY
        ),
    )
    .now("no Uptime Kuma runs on this server: nothing watches its checks, containers or backups from outside them, and nobody is told when one fails")
    .yes(format!(
        "moi writes {dir}/compose.yaml and starts the container {container} ({image}:{version}) on the network {network}, with its data in {dir}/data (backed up with the rest each night). Then it makes Uptime Kuma's first user, and {MONITORS_MADE}",
        dir = install::DIR,
        container = install::CONTAINER,
        image = install::IMAGE,
        version = install::VERSION,
    ))
    .undo("`moi uninstall` asks whether to remove the apps moi installed, Uptime Kuma among them, with its data last");
    match if own { Some(true) } else { s.confirm(&question, true) } {
        Some(true) => {}
        Some(false) => {
            decide(s, KUMA, DECLINED);
            s.say(&format!(
                "No Uptime Kuma, so {}. `moi status`, `moi audit` and moi's screen say so until you run `moi init monitors` again.",
                monitors::NOBODY
            ));
            return Ok(false);
        }
        None => {
            s.leave_open(format!("{nobody}: `moi init monitors` at a terminal installs it"));
            return Ok(false);
        }
    }
    install_own(s, &docker, &network, "you said yes to installing Uptime Kuma")
}

/// moi's own Uptime Kuma, installed and named in the configuration, its data in the backup.
/// `false`: it could not be, and why is said and left open.
fn install_own(s: &mut Session<'_>, docker: &Docker, network: &str, why: &str) -> Result<bool, Error> {
    let nobody = format!("no Uptime Kuma: {}", monitors::NOBODY);
    let port = match s.state() {
        Ok((_, _, db)) => install::port(s.host.as_ref(), &db),
        Err(_) => install::PORT,
    };
    let task = crate::ui::current()
        .task("installing Uptime Kuma")
        .explain("its image is downloaded, its container started, and its database made")
        .expect(Duration::from_secs(90));
    let installed = install::install(s.host, docker, network, port);
    task.end(installed.is_ok(), installed.as_ref().err().map(String::as_str).unwrap_or_default());
    if let Err(why) = installed {
        s.say(&why);
        s.leave_open(format!("{nobody}: {why}"));
        return Ok(false);
    }
    s.set("monitors.kuma", "container", &quoted(install::CONTAINER))?;
    config_change(s, "[monitors.kuma] container", None, install::CONTAINER, why);
    decide(s, KUMA, "installed");
    // what makes this server this server now includes Kuma's data
    let loaded = s.loaded()?;
    let backup = &loaded.config.backup;
    if backup.enabled && !backup.paths.iter().any(|path| crate::backup::under(install::DIR, path)) {
        let host = Arc::clone(s.host);
        super::edit::apply(host.as_ref(), s.paths, |text| {
            super::edit::append(text, "backup", "paths", &quoted(install::DIR))
        })?;
        config_change(
            s,
            "[backup] paths",
            Some(backup.paths.join(", ")),
            &format!("{}, {}", backup.paths.join(", "), install::DIR),
            "Uptime Kuma's monitors and history are part of this server: they are backed up with the rest each night",
        );
    }
    Ok(true)
}

/// What replacing an Uptime Kuma of the user's with moi's own would be (ARCHITECTURE.md § An app that was there).
fn offer(docker: &Docker, container: &str) -> crate::fit::Offer {
    crate::fit::Offer {
        group: "monitors",
        app: "Uptime Kuma",
        container: container.to_string(),
        misfits: install::misfits(docker, container),
        own: format!(
            "its own Uptime Kuma {}:{} in {}, with a first user of its own and a password moi makes",
            install::IMAGE,
            install::VERSION,
            install::DIR
        ),
        moved: "moi's monitors, each with the address it reports to as before; where alerts go and the status page are asked about again, for the new one has none".to_string(),
        data: crate::fit::DATA_STAYS.to_string(),
        left: "the history of every monitor, and the monitors, notifications, status pages and users that are yours, not moi's".to_string(),
        no: "it stays as it is, and moi works with what it has.".to_string(),
        off: "--no-kuma",
        flag: "--kuma-own",
        also: &[],
    }
}

/// The Uptime Kuma in use, where it is the user's and does not fit.
pub fn unfit(
    host: &Arc<dyn crate::host::Host>,
    config: &crate::config::Config,
    docker: &Docker,
) -> Option<crate::fit::Offer> {
    let kuma = &config.monitors.kuma;
    let container = kuma.container.as_deref().filter(|_| kuma.enabled)?;
    let own = install::installed(host.as_ref()) && container == install::CONTAINER;
    (!own && !install::misfits(docker, container).is_empty()).then(|| offer(docker, container))
}

/// How the question about an Uptime Kuma of the user's ended.
enum Replaced {
    /// moi's own is installed and named in the configuration.
    Yes,
    /// It stays, or nobody could be asked: the run goes on with what is there.
    No,
    /// A yes that could not be done: said, and left open.
    Failed,
}

/// An Uptime Kuma of the user's that does not fit, or the flag: the one question, and after a yes
/// moi's own in its place. moi's container is called `uptime-kuma`: where the user's has that name
/// it goes first, which only a yes at a terminal allows. What moi knew of the old one (where alerts
/// go, the status page, the watchdog) is forgotten, so the steps after this one ask as for a new one.
fn replace(s: &mut Session<'_>, docker: &Docker, container: &str) -> Result<Replaced, Error> {
    let flagged = s.flags.alerts_flags.kuma_own;
    let offer = offer(docker, container);
    if !flagged && offer.misfits.is_empty() {
        return Ok(Replaced::No);
    }
    let (loaded, _, db) = s.state()?;
    let crate::fit::Said::Replace { remove } = crate::fit::ask(s, &db, &offer, flagged) else {
        return Ok(Replaced::No);
    };
    let Some(network) = loaded.config.network.shared.clone() else {
        s.leave_open(
            "moi installs its Uptime Kuma on the network your apps share, which `moi init network` sets first; then `moi init monitors`",
        );
        return Ok(Replaced::Failed);
    };
    let same_name = container == install::CONTAINER;
    if same_name && !remove {
        s.leave_open(format!(
            "moi's own Uptime Kuma takes the container name {}, which yours has, and moi removes nothing it did not make without a question: `moi init monitors` at a terminal asks",
            install::CONTAINER
        ));
        return Ok(Replaced::Failed);
    }
    // what is known to stand in the way is said before anything of the user's goes
    if let Some(why) = install::in_the_way(s.host.as_ref()) {
        s.tell(&why);
        s.leave_open(format!("moi's own Uptime Kuma is not installed: {why}"));
        return Ok(Replaced::Failed);
    }
    // the old one goes first, with what belongs to it: what leads to it then leads to moi's own
    let back = crate::fit::retire(s, docker, &offer, remove);
    let made = install_own(s, docker, &network, "moi's own Uptime Kuma replaces the one that did not fit")?;
    if let Some(back) = &back {
        let at = crate::proxy::To::Container { name: install::CONTAINER.to_string(), port: install::PORT };
        crate::fit::follow(s, docker, container, made.then_some(install::CONTAINER), Some(at));
        if !made {
            crate::fit::not_installed(s, &offer, back);
        }
    }
    if !made {
        return Ok(Replaced::Failed);
    }
    let host = Arc::clone(s.host);
    super::edit::apply(host.as_ref(), s.paths, |text| {
        let text = super::edit::unset(text, "monitors.kuma", "url");
        super::edit::unset(&text, "monitors.kuma", "notifications")
    })?;
    db.unset_setting(alerts::MADE);
    for key in [WATCHDOG, STATUS_PAGE] {
        if db.setting(key).is_some_and(|said| said != DECLINED) {
            db.unset_setting(key);
        }
    }
    Ok(Replaced::Yes)
}

/// Step two: a login. A new Kuma gets its first user here, with a password moi makes; one that has
/// users is asked for the user's. `false`: no login, so nothing more can be done.
fn login(s: &mut Session<'_>) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let config = &loaded.config;
    let Some(url) = monitors::url(s.host, config) else {
        s.leave_open(
            "Uptime Kuma's container has no address now (it is not running): `moi init monitors` once it runs",
        );
        return Ok(false);
    };
    let fresh = Kuma::connect(s.host, &url).and_then(|mut kuma| kuma.needs_setup());
    if fresh == Ok(true) {
        let question = Question::text(
            "Uptime Kuma's first user",
            "The user's name [admin]:",
            "the user is called admin",
        )
        .now(format!("Uptime Kuma at {url} is new and has no user yet: whoever opens its page first could make one"))
        .yes(format!(
            "moi makes the user with this name and a long random password, shows the password once, and keeps both (the name in {}, the password in {} as kuma_password, readable by root only). You sign in to Uptime Kuma's page with them",
            s.paths.config.display(),
            s.paths.secrets.display()
        ))
        .undo("none needed: the user is Uptime Kuma's first and yours; when you change its password there, `moi secret set kuma_password` gives moi the new one");
        let Some(user) = value(s, s.flags.alerts_flags.kuma_user.as_ref(), &question, Some("admin")) else {
            s.leave_open("Uptime Kuma has no user yet, and anyone who opens its page could make one: `moi init monitors` at a terminal makes it");
            return Ok(false);
        };
        let password = alerts::password(s.host.as_ref()).map_err(Error::Monitors)?;
        let task = crate::ui::current()
            .task("making Uptime Kuma's first user")
            .explain("Uptime Kuma stores the user and its password")
            .expect(Duration::from_secs(10));
        let made = Kuma::connect(s.host, &url).and_then(|mut kuma| kuma.setup(&user, &password));
        task.end(made.is_ok(), made.as_ref().err().map(String::as_str).unwrap_or_default());
        made.map_err(Error::Monitors)?;
        crate::secret::keep_kuma_login(s.host.as_ref(), s.paths, &user, &password)?;
        s.changed(
            Change::new(
                Place::Kuma,
                format!("the user {user}"),
                "Uptime Kuma was new and had no user: moi made the first",
            )
            .before("none: Uptime Kuma was new and had no user")
            .undo("none: Uptime Kuma cannot be without a user; `moi uninstall` removes Uptime Kuma with it where moi installed it")
            .after(format!(
                "signs in with the password shown below, kept in {} as kuma_password",
                s.paths.secrets.display()
            )),
        );
        s.say(&format!(
            "Uptime Kuma's user is {user}. Its password, shown this once (sign in at {url} with it; it is also kept in {} as kuma_password):\n  {password}",
            s.paths.secrets.display()
        ));
        return Ok(true);
    }
    let kuma = &config.monitors.kuma;
    let has = kuma.username.is_some() && kuma.password.is_some();
    // a Kuma that does not answer has refused nothing: the login moi has is not asked for again
    if let (true, Err(why)) = (has, &fresh) {
        s.leave_open(format!("Uptime Kuma at {url} does not answer ({why}): `moi init monitors` once it does"));
        return Ok(false);
    }
    let refused = if has { monitors::connect(s.host, config).err() } else { None };
    if has && refused.is_none() {
        return Ok(true);
    }
    // a secret has no default: `--yes` and a run without a terminal leave it to `moi monitors sync`
    if !typing(s) {
        s.leave_open(match &refused {
            Some(why) => format!(
                "Uptime Kuma refuses the login moi has ({why}), so moi's monitors are not kept right: `moi monitors sync` at a terminal asks for the new one"
            ),
            None => "moi has no Uptime Kuma login, so it made no monitors: `moi monitors sync` at a terminal asks for it".to_string(),
        });
        return Ok(false);
    }
    let container = kuma.container.clone().unwrap_or_else(|| "uptime-kuma".to_string());
    let refused = refused.map(|e| e.to_string());
    match monitors::sign_in(s.host, &url, &container, refused.as_deref()) {
        Some((username, password)) => {
            crate::secret::keep_kuma_login(s.host.as_ref(), s.paths, &username, &password)?;
            s.changed(
                Change::new(
                    Place::Server,
                    "Uptime Kuma's login, kept by moi",
                    "you typed it, and Uptime Kuma accepted it",
                )
                .before(match &refused {
                    Some(why) => format!("a login Uptime Kuma refused ({why})"),
                    None => "none: moi.toml had no Uptime Kuma login".to_string(),
                })
                .after(format!(
                    "user {username} in {}, its password in {} (kuma_password)",
                    s.paths.config.display(),
                    s.paths.secrets.display()
                ))
                .undo("`moi secret unset kuma_password`"),
            );
            Ok(true)
        }
        None => {
            s.leave_open(
                "moi has no Uptime Kuma login, so it made no monitors: `moi monitors sync` at a terminal asks for it",
            );
            Ok(false)
        }
    }
}

/// What the user chose in the first question.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct Choice {
    email: bool,
    phone: bool,
    /// Notifications that are in Kuma already, to be used as they are.
    existing: Vec<String>,
}

/// Step three: where alerts go. `true`: the choice changed.
fn where_alerts_go(s: &mut Session<'_>) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    if !loaded.config.monitors.kuma.notifications.is_empty() && !s.change {
        return Ok(false);
    }
    let flags = s.flags.alerts_flags.clone();
    let (_, _, db) = s.state()?;
    let made = alerts::made(&db);
    let there = match connect(s).and_then(|mut kuma| kuma.notifications()) {
        Ok(there) => there,
        Err(why) => {
            s.leave_open(format!(
                "{}: Uptime Kuma could not be asked which alerts it has ({why}): `moi init monitors` once it answers",
                monitors::NOBODY
            ));
            return Ok(false);
        }
    };
    // moi's own two are offered as "email" and "phone", the rest by name
    let others: Vec<(String, String)> = there
        .iter()
        .filter(|n| Some(n.id) != made.email && Some(n.id) != made.phone)
        .map(|n| (n.name.clone(), n.kind.clone()))
        .collect();
    let before = loaded.config.monitors.kuma.notifications.clone();
    // the notifications moi's monitors use now that Uptime Kuma still has
    let working: Vec<String> = before.iter().filter(|name| there.iter().any(|n| n.name == **name)).cloned().collect();
    let mut names: Vec<String> = Vec::new();
    let mut round = 0;
    let choice = loop {
        let choice = if round == 0 && (flags.alerts.is_some() || !flags.notification.is_empty()) {
            let how = flags.alerts.as_deref().unwrap_or("none");
            Some(Choice {
                email: matches!(how, "email" | "both"),
                phone: matches!(how, "phone" | "both"),
                existing: flags.notification.clone(),
            })
        } else if s.flags.yes {
            // who is told is the user's to say: no default is right on any server
            None
        } else {
            // what moi's monitors alert through now and still works is kept by Enter
            let keep = !working.is_empty();
            let mut offers: Vec<(String, String)> = Vec::new();
            if keep {
                offers.push((
                    "Keep them".to_string(),
                    format!("they keep going through {}, which work: nothing new is made", working.join(", ")),
                ));
            }
            offers.extend(
                [
                    ("Email", "moi sets up sending through a mail service you have (Resend, Brevo, SMTP2GO, Mailjet, Gmail or another), and tests it"),
                    ("Phone", "a push to the free ntfy app, on a topic moi makes for this server, tested too"),
                    ("Both", "email and the phone"),
                    ("Not now", "nobody is told for now, and `moi init monitors` asks again"),
                ]
                .iter()
                .map(|(name, does)| ((*name).to_string(), (*does).to_string())),
            );
            offers.extend(others.iter().map(|(name, kind)| {
                (
                    format!("\"{name}\""),
                    format!("the {kind} notification Uptime Kuma has already: moi's monitors use it as it is, and moi never changes it"),
                )
            }));
            let default = if keep { 0 } else { 2 };
            let question = crate::talk::Choice::new("Where this server's alerts go", offers, default)
                .now(if before.is_empty() {
                    format!("Uptime Kuma watches this server, and {}", monitors::NOBODY)
                } else {
                    format!("moi's monitors alert through {}", before.join(", "))
                })
                .undo("`moi init monitors` asks again; moi's own email and phone notifications stay in Uptime Kuma until you delete them there");
            let picked = if typing(s) { crate::talk::ask_choice(s.host.as_ref(), &question) } else { None };
            picked.map(|n| match (keep, n) {
                (true, 0) => Choice { existing: working.clone(), ..Choice::default() },
                (true, n) => pick(n - 1, &others),
                (false, n) => pick(n, &others),
            })
        };
        let Some(choice) = choice else {
            s.leave_open(format!(
                "{}: `moi init monitors --alerts email|phone|both|none`, or `moi init monitors` at a terminal",
                monitors::NOBODY
            ));
            return Ok(false);
        };
        if let Some(unknown) = choice.existing.iter().find(|name| !there.iter().any(|n| n.name == **name)) {
            let have: Vec<&str> = there.iter().map(|n| n.name.as_str()).collect();
            return Err(Error::Usage(format!(
                "Uptime Kuma has no notification named \"{unknown}\" (it has: {}). Give the name as Uptime Kuma shows it under Settings, Notifications",
                if have.is_empty() { "none".to_string() } else { have.join(", ") }
            )));
        }
        names.clear();
        let mut all = true;
        // an empty answer is "not now" for that way: said in one line, and what works is kept
        let not_now = |s: &mut Session<'_>, names: &mut Vec<String>, what: &str, own: &str| {
            let kept = working.iter().any(|n| n == own);
            if kept {
                names.push(own.to_string());
            }
            s.say(&format!(
                "Not now for {what}{}.",
                if kept { format!(": \"{own}\" stays as it is and goes on alerting") } else { String::new() }
            ));
        };
        if choice.email {
            match email(s, round == 0)? {
                Branch::Set(name) => names.push(name),
                Branch::NotNow => not_now(s, &mut names, "email", alerts::EMAIL),
                Branch::Failed => all = false,
            }
        }
        if choice.phone && all {
            match phone(s, round == 0)? {
                Branch::Set(name) => names.push(name),
                Branch::NotNow => not_now(s, &mut names, "the phone", alerts::PHONE),
                Branch::Failed => all = false,
            }
        }
        round += 1;
        if all || !typing(s) || round >= crate::secret::TRIES {
            if !all {
                s.leave_open(format!(
                    "an alert could not be set up, so {} that way: `moi init monitors` asks again",
                    monitors::NOBODY
                ));
            }
            break choice;
        }
        // back to the question: another way may work where this one did not
    };
    names.extend(choice.existing.iter().cloned());
    if names.is_empty() {
        if !choice.email && !choice.phone {
            s.say(&format!(
                "Not now: {}. `moi status`, `moi audit` and moi's screen say so until you choose: `moi init monitors`.",
                monitors::NOBODY
            ));
            if !before.is_empty() {
                s.set("monitors.kuma", "notifications", "[]")?;
                config_change(
                    s,
                    "[monitors.kuma] notifications",
                    Some(before.join(", ")),
                    "none: moi no longer sets them",
                    "you said not now",
                );
                s.say("moi's monitors keep the notifications they have in Uptime Kuma until you take them off there.");
            }
        }
        return Ok(false);
    }
    let list: Vec<String> = names.iter().map(|name| quoted(name)).collect();
    s.set("monitors.kuma", "notifications", &format!("[{}]", list.join(", ")))?;
    if names != before {
        config_change(
            s,
            "[monitors.kuma] notifications",
            (!before.is_empty()).then(|| before.join(", ")),
            &names.join(", "),
            "your answer to where alerts go: every monitor of moi's alerts through these",
        );
    }
    // what other tools' monitors get is not moi's to change without a yes that `--yes` does not give
    let mine = names.iter().any(|name| !choice.existing.contains(name));
    if mine {
        let default = if flags.default_notifications {
            Some(true)
        } else {
            let question = Question::yes_no(
                "Alerts on monitors made from now on",
                "Turn on \"Default enabled\" for them?",
                "a monitor you (or another tool) make in Uptime Kuma alerts nobody until you tick these notifications on it",
            )
            .now(format!(
                "moi's monitors alert through {}; monitors that others make get no notification unless it is ticked on them",
                names.join(", ")
            ))
            .yes(format!(
                "Uptime Kuma's \"Default enabled\" is turned on for {}: every monitor made from now on, by you or another tool, has them ticked. Monitors that are there keep what they have",
                names.iter().filter(|n| !choice.existing.contains(n)).cloned().collect::<Vec<_>>().join(" and ")
            ))
            .undo(crate::undo::LISTED);
            s.remove(&question, false)
        };
        if default == Some(true) {
            match connect(s).and_then(|mut kuma| alerts::make_default(&mut kuma, &db)) {
                Ok(done) => {
                    for name in done {
                        s.changed(
                            Change::new(
                                Place::Kuma,
                                format!("the notification \"{name}\""),
                                "you said yes to alerts on monitors made from now on",
                            )
                            .before("Default enabled: off")
                            .after("Default enabled: on")
                            .undo(crate::undo::command(crate::undo::Action::KumaDefault {
                                notification: name.clone(),
                                on: false,
                            })),
                        );
                    }
                }
                Err(why) => s.say(&format!("Uptime Kuma did not turn on \"Default enabled\": {why}. New monitors get no alerts until you tick them on each.")),
            }
        }
    }
    Ok(names != before)
}

/// The answer to where alerts go, by its number among email, phone, both, not now and the
/// notifications Uptime Kuma has.
fn pick(n: usize, others: &[(String, String)]) -> Choice {
    match n {
        0 => Choice { email: true, ..Choice::default() },
        1 => Choice { phone: true, ..Choice::default() },
        2 => Choice { email: true, phone: true, ..Choice::default() },
        3 => Choice::default(),
        n => Choice {
            existing: others.get(n - 4).map(|(name, _)| vec![name.clone()]).unwrap_or_default(),
            ..Choice::default()
        },
    }
}

/// Have Kuma send its test through these settings, and ask whether it arrived. `true`: it did.
fn tested(s: &mut Session<'_>, settings: &serde_json::Value, what: &str, to: &str, look: &str) -> bool {
    let task = crate::ui::current()
        .task(&format!("sending a test {what}"))
        .explain("Uptime Kuma sends it, the way it will send an alert")
        .expect(Duration::from_secs(10));
    let sent = connect(s).and_then(|mut kuma| kuma.test_notification(settings));
    task.end(sent.is_ok(), sent.as_ref().err().map(String::as_str).unwrap_or_default());
    if let Err(why) = sent {
        s.say(&format!("Uptime Kuma could not send the test {what}: {why}"));
        return false;
    }
    let question = Question::yes_no(
        format!("The test {what} to {to}"),
        "Did it arrive?",
        format!("nothing is saved, and moi asks again how alerts should go; {look}"),
    )
    .now(format!("Uptime Kuma just sent a test {what} to {to}, the way it will send an alert"))
    .yes("moi saves it in Uptime Kuma, and every monitor of moi's alerts through it");
    // `--yes` and a run without a terminal take Kuma's word for it
    s.confirm(&question, true).unwrap_or(true)
}

/// The first address in `text`, to stand on its own line.
fn address(text: &str) -> Option<&str> {
    text.split_whitespace().find(|w| w.starts_with("https://")).map(|w| w.trim_end_matches([',', '.', ')', ';']))
}

/// The steps at a mail service, before moi can send through it.
fn mail_steps(provider: &alerts::Provider) -> Steps {
    let mut steps = Steps::new(
        format!("At {}: what moi needs to send alerts by email", provider.name),
        format!(
            "moi has Uptime Kuma send a test email through {}:{}, and asks you whether it arrived",
            provider.host, provider.port
        ),
        format!(
            "look in the spam folder, and check at {} that the sender is verified; then answer no, and moi asks again",
            provider.name
        ),
    )
    .why(format!(
        "Uptime Kuma sends alerts through {}'s mail server. What it costs, and how much it sends for free: {}",
        provider.name, provider.plans
    ))
    .step(format!("Sign in at {} (make an account if you have none).", provider.name));
    steps = match address(provider.first) {
        Some(url) => steps.at(format!("First: {}.", provider.first), url),
        None => steps.step(format!("First: {}.", provider.first)),
    };
    let (url, how) = provider.made_at.split_once(' ').unwrap_or((provider.made_at, ""));
    steps.at(format!("Make the {} there {}:", provider.password, how.trim()), url).careful(
        "Copy it as soon as it is shown.",
        "it is shown once: copy it before you close the page. Paste it at the question below",
    )
}

/// Where a mail service's API key for its domains is made, and what it must be allowed.
fn domain_key_at(provider: &str) -> Option<&'static str> {
    match provider {
        "resend" => Some(
            "https://resend.com/api-keys (Create API Key, permission: Full access: a sending key cannot read domains)",
        ),
        "brevo" => {
            Some("https://app.brevo.com/settings/keys/api (Generate a new API key: the API key, not the SMTP key)")
        }
        "smtp2go" => {
            Some("https://app.smtp2go.com, under Settings → API Keys (Add API Key, with the Domains permissions)")
        }
        _ => None,
    }
}

/// The DNS records the mail service asks for on the sender's domain: read from its API, added at
/// Cloudflare after a question where the domain is there, else the steps by hand; then the service
/// is asked to check them. Only at a terminal; nothing of this stops the email from being set up.
fn sender_domain(
    s: &mut Session<'_>,
    provider: &alerts::Provider,
    from: &str,
    user: &str,
    password: &str,
) -> Result<(), Error> {
    use crate::monitors::sender::{self, Access};
    if !typing(s) {
        return Ok(());
    }
    let Some((_, domain)) = from.rsplit_once('@') else { return Ok(()) };
    let domain = domain.trim().to_lowercase();
    let name = provider.name;
    let access = match provider.key {
        "mailjet" => Access::Mailjet(user.to_string(), password.to_string()),
        key @ ("resend" | "brevo" | "smtp2go") => {
            let made = domain_key_at(key).unwrap_or_default();
            let question = Question::secret(
                format!("An API key of {name}'s, for the domain {domain}"),
                format!("Made at {made}\nPaste it:"),
                format!("moi asks {name} nothing about {domain}: add the records its page shows for it yourself"),
            )
            .now(format!(
                "{name} sends from {from} only once {domain} has the DNS records it asks for. With an API key moi reads them from {name}, adds them where {domain} is at Cloudflare, and asks {name} to check them; the {} cannot do that.",
                provider.password
            ))
            .yes("moi uses it in this run only and keeps it nowhere")
            .undo(format!("none from moi: the key is yours, made at {name}; deleted there, it stops working at once, and moi keeps it nowhere"));
            match crate::talk::ask_line(s.host.as_ref(), &question).filter(|k| !k.is_empty()) {
                Some(key_typed) => Access::Key(key, key_typed),
                None => return Ok(()),
            }
        }
        _ => return Ok(()),
    };
    let records = match sender::records(s.host, &access, &domain) {
        Ok(records) if !records.is_empty() => records,
        Ok(_) => {
            s.tell(&format!("{name} names no DNS records for {domain}."));
            return Ok(());
        }
        Err(why) => {
            s.tell(&format!(
                "{name} could not be asked for the records of {domain}: {why}. Add them as its page shows them."
            ));
            return Ok(());
        }
    };
    if records.iter().all(|r| r.seen) {
        s.tell(&format!("{name} sees every DNS record of {domain} already."));
        return Ok(());
    }
    let wanted: Vec<sender::Record> = records.into_iter().filter(|r| !r.seen).collect();
    // at Cloudflare, with the token moi keeps and DNS rights on the zone
    let loaded = s.loaded()?;
    let token = crate::cloudflare::token::of(s.host.as_ref(), &loaded.config, &loaded.paths);
    let cloudflare = token.as_ref().and_then(|token| {
        let api = crate::cloudflare::Api::new(s.host, token.clone());
        let zone = api.zone(&domain).ok().flatten()?;
        api.lacks_dns(&domain).ok().flatten().is_none().then_some((api, zone))
    });
    let by_hand = match cloudflare {
        Some((api, zone)) => !at_cloudflare(s, &api, &zone, name, &domain, &wanted)?,
        None => {
            let why = if token.is_none() {
                format!(
                    "moi has no Cloudflare token, so it cannot tell whether {domain} is at Cloudflare: add them where its DNS is kept"
                )
            } else {
                format!(
                    "{domain} is not among the zones moi's Cloudflare token may change: add them where its DNS is kept"
                )
            };
            s.tell(&format!("{why}."));
            true
        }
    };
    if by_hand {
        let mut steps = Steps::new(
            format!("At the DNS of {domain}: the records {name} asks for"),
            format!("moi asks {name} to check them, and says what it sees"),
            format!("{name} does not send from {from} yet: it checks again by itself, and its page shows each record's state"),
        )
        .why(format!("{name} sends from {domain} only once these records show that the domain lets it."));
        for record in &wanted {
            let priority = record.priority.map_or_else(String::new, |p| format!(", priority {p}"));
            steps = steps.at(
                format!("Add a {} record named {}{priority}, with the value:", record.kind, record.name),
                &record.value,
            );
        }
        s.tell(&steps.render(crate::talk::width()));
        let done = Question::text("Once they are added", "Enter when it is done, or type later:", steps.fails.clone());
        if !matches!(s.answer(&done), Reply::Said(answer) if answer.trim().is_empty()) {
            return Ok(());
        }
    }
    // the service looks, and moi reads what it sees
    if let Err(why) = sender::check(s.host, &access, &domain) {
        s.tell(&format!("{name} could not be asked to check {domain}: {why}."));
        return Ok(());
    }
    let mut seen = Vec::new();
    for attempt in 0..6 {
        if attempt > 0 {
            s.host.sleep(Duration::from_secs(10));
        }
        seen = sender::records(s.host, &access, &domain).unwrap_or_default();
        if !seen.is_empty() && seen.iter().all(|r| r.seen) {
            break;
        }
    }
    let missing: Vec<String> = seen.iter().filter(|r| !r.seen).map(sender::Record::line).collect();
    if missing.is_empty() {
        s.tell(&format!("{name} sees every DNS record of {domain}: it may send from {from}."));
    } else {
        s.tell(&format!(
            "{name} does not see these yet (DNS can take some minutes; it checks again by itself): {}.",
            missing.join("; ")
        ));
    }
    Ok(())
}

/// The records added in the zone at Cloudflare after a question; one already there is kept, an SPF
/// record gains the service's `include:`, and one in the way is said and left. `false`: not added.
fn at_cloudflare(
    s: &mut Session<'_>,
    api: &crate::cloudflare::Api,
    zone: &crate::cloudflare::Zone,
    name: &str,
    domain: &str,
    wanted: &[crate::monitors::sender::Record],
) -> Result<bool, Error> {
    use crate::monitors::sender;
    let content = |v: &serde_json::Value| v["content"].as_str().unwrap_or_default().trim_matches('"').to_string();
    // what to do with each: make it, add to an SPF record, nothing, or say what is in the way
    let mut make = Vec::new();
    let mut spf = Vec::new();
    let mut way = Vec::new();
    for record in wanted {
        let there = api.dns_records(&zone.id, &record.name).map_err(|e| Error::Usage(e.to_string()))?;
        if there.iter().any(|r| r["type"] == record.kind.as_str() && content(r) == record.value.trim_matches('"')) {
            continue;
        }
        if record.spf()
            && let Some(old) = there.iter().find(|r| r["type"] == "TXT" && content(r).starts_with("v=spf1"))
        {
            if let Some(merged) = sender::merged_spf(&content(old), &record.value) {
                spf.push((old["id"].as_str().unwrap_or_default().to_string(), content(old), merged));
            }
            continue;
        }
        let clash = there.iter().find(|r| record.kind == "CNAME" || r["type"] == "CNAME");
        match clash {
            Some(other) => {
                way.push(format!("{} {} → {}", other["type"].as_str().unwrap_or("?"), record.name, content(other)))
            }
            None => make.push(record.clone()),
        }
    }
    if !way.is_empty() {
        s.tell(&format!(
            "In the way at Cloudflare, left as they are (a name with a CNAME holds nothing else): {}.",
            way.join("; ")
        ));
    }
    if make.is_empty() && spf.is_empty() {
        return Ok(way.is_empty());
    }
    let mut lines: Vec<String> = make.iter().map(sender::Record::line).collect();
    lines.extend(spf.iter().map(|(_, old, new)| format!("TXT {domain}: \"{old}\" becomes \"{new}\"")));
    let question = Question::yes_no(
        format!("The domain {domain} at Cloudflare"),
        "Add them?",
        "moi shows the same records as steps, to add by hand",
    )
    .now(format!("{name} asks for these DNS records before it sends from {domain}:\n  {}", lines.join("\n  ")))
    .yes(format!(
        "moi adds them in {domain} at Cloudflare, each marked as moi's, and asks {name} to check them. An SPF record that is there keeps what it says and gains {name}'s part."
    ))
    .undo(crate::undo::LISTED);
    if s.confirm(&question, true) != Some(true) {
        return Ok(false);
    }
    let why = format!("you said yes, so that {name} sends alerts from {domain}");
    for record in &make {
        let mut body = serde_json::json!({
            "type": record.kind,
            "name": record.name,
            "content": record.value,
            "ttl": 1,
            "comment": format!("moi: {name} sends alerts from {domain}"),
        });
        if record.kind == "CNAME" {
            body["proxied"] = serde_json::json!(false);
        }
        if let Some(priority) = record.priority {
            body["priority"] = serde_json::json!(priority);
        }
        let made = api
            .create_record(&zone.id, &body)
            .map_err(|e| Error::Usage(format!("Cloudflare refused {}: {e}", record.line())))?;
        let undo = match made["id"].as_str() {
            Some(id) => crate::undo::command(crate::undo::Action::CloudflareRecord {
                zone: zone.id.clone(),
                made: Some(id.to_string()),
                before: None,
            }),
            None => format!("none from moi: Cloudflare did not say the record's id; `moi log` names it, at {domain}"),
        };
        s.changed(
            Change::new(Place::Cloudflare, format!("DNS record {} {}", record.kind, record.name), why.clone())
                .before("none: Cloudflare had none with this value")
                .after(record.value.clone())
                .undo(undo),
        );
    }
    for (id, old, new) in &spf {
        api.patch_record(&zone.id, id, &serde_json::json!({ "content": new }))
            .map_err(|e| Error::Usage(format!("Cloudflare refused the SPF record of {domain}: {e}")))?;
        s.changed(
            Change::new(Place::Cloudflare, format!("DNS record TXT {domain} (SPF)"), why.clone())
                .before(old.clone())
                .after(new.clone())
                .undo(crate::undo::command(crate::undo::Action::CloudflarePatch {
                    zone: zone.id.clone(),
                    id: id.clone(),
                    fields: serde_json::json!({ "content": old }),
                })),
        );
    }
    Ok(true)
}

/// Email: the service, its key, sender and recipient; tested, then saved as moi's own notification.
/// `None`: not set up.
/// How one way of alerting came out.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Branch {
    /// Set up and tested: the notification's name.
    Set(String),
    /// An empty answer, or nobody there: not now, which is no failure.
    NotNow,
    /// Tried, and it did not work.
    Failed,
}

fn email(s: &mut Session<'_>, first_round: bool) -> Result<Branch, Error> {
    let none = Answers::default();
    let flags = if first_round { s.flags.alerts_flags.clone() } else { none };
    let asking = typing(s);
    let chosen = match &flags.email_provider {
        Some(key) => Some(key.clone()),
        None if flags.smtp_host.is_some() => Some(alerts::OTHER.to_string()),
        None => {
            let mut offers: Vec<(String, String)> =
                alerts::PROVIDERS.iter().map(|p| (p.name.to_string(), p.host.to_string())).collect();
            offers.push(("Another mail server".to_string(), "you give its name, port and login".to_string()));
            let question = crate::talk::Choice::new("The mail service that sends alerts", offers, 0)
                .now("Uptime Kuma sends email through a mail service's server, with a key or password of yours from there. moi shows what to do at that service, then asks for the sender, the key and where alerts go")
                .undo("`moi init monitors` asks again and changes it");
            // a mail service needs a key: nothing to take by default without somebody there
            let picked = if asking { crate::talk::ask_choice(s.host.as_ref(), &question) } else { None };
            picked.map(|n| alerts::PROVIDERS.get(n).map_or(alerts::OTHER, |p| p.key).to_string())
        }
    };
    let Some(chosen) = chosen else { return Ok(Branch::NotNow) };
    let from_q = Question::text("The sender of alerts", "Send from:", "no email is set up")
        .now("the address alerts come from; the mail service sends only from an address (or domain) verified there")
        .yes("Uptime Kuma sends each alert from this address");
    let to_q = Question::text("Where alerts go", "Send to:", "no email is set up")
        .yes("Uptime Kuma sends each alert to this address: the one where you read mail");
    let mail = match alerts::provider(&chosen) {
        Some(provider) => {
            s.say(&mail_steps(provider).render(crate::talk::width()));
            let Some(from) = value(s, flags.email_from.as_ref(), &from_q, None) else {
                return Ok(Branch::NotNow);
            };
            let user = match provider.user {
                User::Fixed(user) => Some(user.to_string()),
                User::Sender => Some(from.clone()),
                User::Asked(what) => {
                    let question = Question::text(
                        format!("{}'s login for its mail server", provider.name),
                        format!("{what}:"),
                        "no email is set up",
                    )
                    .yes("Uptime Kuma signs in to the mail server with it");
                    value(s, flags.email_user.as_ref(), &question, None)
                }
            };
            let Some(user) = user else { return Ok(Branch::NotNow) };
            let question = Question::secret(
                format!("The {} from {}", provider.password, provider.name),
                "Paste it:",
                "no email is set up",
            )
            .now(format!("made at {}", provider.made_at))
            .yes(format!(
                "it is kept in Uptime Kuma's notification, where Uptime Kuma signs in to {} with it",
                provider.host
            ))
            .undo(format!("none from moi: the key is yours, made at {}; deleted there, it stops working at once, and moi keeps it nowhere", provider.name));
            let Some(password) = secret(s, flags.email_key_file.as_ref(), &question)? else {
                return Ok(Branch::NotNow);
            };
            let Some(to) = value(s, flags.email_to.as_ref(), &to_q, None) else {
                return Ok(Branch::NotNow);
            };
            sender_domain(s, provider, &from, &user, &password)?;
            Mail { host: provider.host.to_string(), port: provider.port, user, password, from, to }
        }
        None => {
            let host_q = Question::text("Your mail server", "Its name (smtp.example.com):", "no email is set up")
                .yes("Uptime Kuma sends alerts through this server");
            let Some(host) = value(s, flags.smtp_host.as_ref(), &host_q, None) else {
                return Ok(Branch::NotNow);
            };
            let port = match flags.smtp_port {
                Some(port) => port,
                None => {
                    let question = Question::text(format!("The port of {host}"), "Its port [465]:", "465")
                        .yes("465 for a server that speaks TLS from the start, 587 for one that starts plain and switches (STARTTLS); the mail server's own help says which");
                    value(s, None, &question, Some("465")).and_then(|port| port.parse().ok()).unwrap_or(465)
                }
            };
            let user_q = Question::text(format!("Your login at {host}"), "The login:", "no email is set up")
                .yes("Uptime Kuma signs in to the mail server with it");
            let Some(user) = value(s, flags.email_user.as_ref(), &user_q, None) else { return Ok(Branch::NotNow) };
            let pass_q =
                Question::secret(format!("The password for {user} at {host}"), "Paste it:", "no email is set up")
                    .yes("it is kept in Uptime Kuma's notification, which signs in with it");
            let Some(password) = secret(s, flags.email_key_file.as_ref(), &pass_q)? else {
                return Ok(Branch::NotNow);
            };
            let Some(from) = value(s, flags.email_from.as_ref(), &from_q, None) else {
                return Ok(Branch::NotNow);
            };
            let Some(to) = value(s, flags.email_to.as_ref(), &to_q, None) else {
                return Ok(Branch::NotNow);
            };
            Mail { host, port, user, password, from, to }
        }
    };
    if !mail.from.contains('@') || !mail.to.contains('@') {
        s.say("That is not an email address (it has no @): no email is set up.");
        return Ok(Branch::Failed);
    }
    let settings = alerts::email(alerts::EMAIL, &mail);
    let look = "look in the spam folder, and check that the sender is verified at the mail service";
    if !tested(s, &settings, "email", &mail.to, look) {
        if asking {
            s.say(&format!("No email set up: {look}."));
        }
        return Ok(Branch::Failed);
    }
    let (_, _, db) = s.state()?;
    let had = alerts::made(&db).email.is_some();
    let name =
        connect(s).and_then(|mut kuma| alerts::save(&mut kuma, &db, Own::Email, settings)).map_err(Error::Monitors)?;
    let mut change =
        Change::new(Place::Kuma, format!("the notification \"{name}\""), "you chose email, and the test arrived")
            .after(format!("email from {} to {} through {}:{}", mail.from, mail.to, mail.host, mail.port))
            .undo(if had {
                "`moi init monitors` sets it again as you want it".to_string()
            } else {
                crate::undo::command(crate::undo::Action::KumaNotificationGone { notification: name.clone() })
            });
    if had {
        change = change.before("moi's email notification, as it was");
    }
    s.changed(change);
    Ok(Branch::Set(name))
}

/// The steps on the phone: the ntfy app, subscribed to this server's topic.
fn phone_steps(server: &str, topic: &str, own_server: bool) -> Steps {
    let host = server.trim_start_matches("https://").trim_start_matches("http://");
    let mut steps = Steps::new(
        "On your phone: this server's alerts in the ntfy app",
        "moi has Uptime Kuma send a test push to the topic, and asks you whether it arrived",
        format!("check that the topic in the app is exactly {topic} and that the phone allows notifications from ntfy; then answer no, and moi asks again"),
    )
    .why("ntfy is a free app that shows the pushes sent to a topic, a name like a channel's. moi made one for this server that nobody can guess.")
    .step("Install the app ntfy: from Google Play or F-Droid on Android, from the App Store on an iPhone.")
    .at("Open it, tap + to add a topic, and type this topic:", topic)
    .careful(
        "Keep the topic to yourself.",
        "whoever knows the topic's name can read these alerts and send to it: do not share it or post a screenshot of it. It is not shown again",
    );
    if own_server {
        steps = steps
            .at("Turn on \"Use another server\" (a tick on Android, a switch on iPhone) and type this server:", server);
    }
    steps.step("Tap Subscribe.").instead(
        Steps::new(
            "On Android, with the app installed: open the link instead of typing",
            "the same test push",
            "type the topic as in the first way",
        )
        .at("Open this link on the phone (or scan the code below with its camera): it opens the app and subscribes to the topic.", format!("ntfy://{host}/{topic}")),
    )
}

/// The phone: a topic of moi's own at ntfy, shown as an address and a QR code to subscribe to; tested,
/// then saved as moi's own notification. `None`: not set up.
fn phone(s: &mut Session<'_>, first_round: bool) -> Result<Branch, Error> {
    let none = Answers::default();
    let flags = if first_round { s.flags.alerts_flags.clone() } else { none };
    let question = Question::text(
        "The ntfy server that sends pushes to the phone",
        format!("Its address [{}]:", alerts::NTFY),
        format!("{}, ntfy's own free server", alerts::NTFY),
    )
    .yes("the address of your own ntfy server, if you run one (an address starts with https://)");
    let Some(server) = value(s, flags.ntfy_server.as_ref(), &question, Some(alerts::NTFY)) else {
        return Ok(Branch::NotNow);
    };
    let server = server.trim_end_matches('/').to_string();
    if !(server.starts_with("https://") || server.starts_with("http://")) {
        s.say("That is not an address (one starts with https://): no phone alerts are set up.");
        return Ok(Branch::Failed);
    }
    let own_server = server != alerts::NTFY;
    let token = if own_server {
        let question = Question::secret(
            format!("An access token for {server}"),
            "Paste it (Enter for none):",
            "Uptime Kuma sends without one: fine where the server lets anyone send",
        )
        .yes("Uptime Kuma sends with it; it is kept in Uptime Kuma's notification");
        secret(s, flags.ntfy_token_file.as_ref(), &question)?
    } else {
        None
    };
    // the topic this server has stays: the phone that subscribed to it goes on hearing
    let (_, _, db) = s.state()?;
    let made = alerts::made(&db);
    let named = s.loaded().map(|l| l.config.monitors.kuma.notifications).unwrap_or_default();
    let kept = connect(s).and_then(|mut kuma| kuma.notifications()).ok().and_then(|there| {
        let mine = phone_of(&there, made.phone, &named)?;
        (mine.config["ntfyserverurl"].as_str() == Some(server.as_str()))
            .then(|| mine.config["ntfytopic"].as_str().map(str::to_string))?
    });
    let topic = match kept {
        Some(topic) => topic,
        None => alerts::topic(s.host.as_ref()).map_err(Error::Monitors)?,
    };
    let address = alerts::subscribe_address(&server, &topic);
    let host = server.trim_start_matches("https://").trim_start_matches("http://");
    s.say(&phone_steps(&server, &topic, own_server).render(crate::talk::width()));
    if let Some(code) = crate::qr::encode(&format!("ntfy://{host}/{topic}")) {
        s.say(&format!("\n{}", crate::qr::terminal(&code)));
    }
    s.say(&format!("(In a browser, {address} shows the topic's pushes too.)"));
    if typing(s) {
        let question =
            Question::text("The phone", "Enter when the phone is subscribed:", "moi sends the test push now")
                .now(format!("the topic {topic} on {server} is waiting for a phone"));
        let _ = s.answer(&question);
    }
    let settings = alerts::ntfy(alerts::PHONE, &server, &topic, token.as_deref());
    if !tested(s, &settings, "push", "the phone", "check the topic in the app and that ntfy may show notifications") {
        return Ok(Branch::Failed);
    }
    let had = made.phone.is_some();
    let name =
        connect(s).and_then(|mut kuma| alerts::save(&mut kuma, &db, Own::Phone, settings)).map_err(Error::Monitors)?;
    let mut change = Change::new(
        Place::Kuma,
        format!("the notification \"{name}\""),
        "you chose the phone, and the test push arrived",
    )
    .after(format!("a push through {server} to the topic this server has (not shown)"))
    .undo(if had {
        "`moi init monitors` sets it again as you want it".to_string()
    } else {
        crate::undo::command(crate::undo::Action::KumaNotificationGone { notification: name.clone() })
    });
    if had {
        change = change.before("moi's phone notification, as it was");
    }
    s.changed(change);
    Ok(Branch::Set(name))
}

/// The ntfy server and topic of moi's phone notification in Uptime Kuma, where there is one.
pub(crate) fn phone_topic(s: &Session<'_>) -> Option<(String, String)> {
    let (_, _, db) = s.state().ok()?;
    let there = connect(s).and_then(|mut kuma| kuma.notifications()).ok()?;
    let named = s.loaded().map(|l| l.config.monitors.kuma.notifications).unwrap_or_default();
    let mine = phone_of(&there, alerts::made(&db).phone, &named)?;
    Some((mine.config["ntfyserverurl"].as_str()?.to_string(), mine.config["ntfytopic"].as_str()?.to_string()))
}

/// The SMTP settings and the address of Uptime Kuma's e-mail notification, where there is one: the
/// one of moi's monitors' notifications (by name) that is e-mail, else the only one.
pub(crate) fn mail_settings(s: &Session<'_>) -> Option<(crate::mcp::mail::Smtp, String)> {
    let there = connect(s).and_then(|mut kuma| kuma.notifications()).ok()?;
    let named = s.loaded().map(|l| l.config.monitors.kuma.notifications).unwrap_or_default();
    let mail: Vec<&crate::monitors::kuma::Notification> = there.iter().filter(|n| n.kind == "smtp").collect();
    let mine = mail.iter().find(|n| named.contains(&n.name)).or_else(|| (mail.len() == 1).then(|| &mail[0]))?;
    let to = mine.config["smtpTo"].as_str()?.split(',').next()?.trim().to_string();
    Some((crate::mcp::mail::Smtp::from_kuma(&mine.config)?, to))
}

/// The ntfy notification the phone hears from: the one moi made, else the one of moi's monitors'
/// notifications (by name) that is ntfy, else the only ntfy notification in Uptime Kuma. One made by
/// hand, or by a moi that did not write it down, is found as well as moi's own.
fn phone_of<'a>(
    there: &'a [crate::monitors::kuma::Notification],
    made: Option<i64>,
    named: &[String],
) -> Option<&'a crate::monitors::kuma::Notification> {
    let ntfy: Vec<&crate::monitors::kuma::Notification> = there.iter().filter(|n| n.kind == "ntfy").collect();
    made.and_then(|id| ntfy.iter().find(|n| n.id == id))
        .or_else(|| ntfy.iter().find(|n| named.contains(&n.name)))
        .or_else(|| (ntfy.len() == 1).then(|| &ntfy[0]))
        .copied()
}

/// The steps at healthchecks.io, for a watchdog; with the phone's ntfy topic, how healthchecks.io
/// pushes to it too (its integration "ntfy": Topic, Server URL, the two priorities; its own form).
fn watchdog_steps(server: &str, ntfy: Option<&(String, String)>) -> Steps {
    let tell = match ntfy {
        Some((at, topic)) => format!(
            "Open Integrations (at the top), find ntfy and click Add Integration. Topic: {topic}. Server URL: {at}. Priority for \"down\" events: 5 (max); for \"up\" events: 3. Click Save Integration: your phone hears from healthchecks.io on the same topic as from Uptime Kuma. Then, on the check's page, make sure ntfy is among the integrations it notifies."
        ),
        None => "Open Integrations (at the top) and check that the email or phone you want to be told on is there: that is what tells you.".to_string(),
    };
    Steps::new(
        "At healthchecks.io: a check that tells you when this server goes quiet",
        "moi pings the address once and sees healthchecks.io accept it; the check there shows its first ping",
        "copy the address again, all of it from https:// on, and paste it at the next question; Enter alone goes on without a watchdog",
    )
    .why("Uptime Kuma runs on this server: when the server or Uptime Kuma is down, it can tell nobody. healthchecks.io is outside it: Uptime Kuma pings it every minute, and when the pings stop, healthchecks.io tells you.")
    .at("Sign up, or sign in, at healthchecks.io:", "https://healthchecks.io")
    .at("It has a free plan; what each plan includes is on its page of prices:", "https://healthchecks.io/pricing/")
    .step(format!("On the Checks page of your project, click Add Check, and give it the Name {server}."))
    .step("Set its schedule: Period 1 minute, Grace Time 5 minutes.")
    .step(tell)
    .careful(
        "Copy the check's ping address: it starts with https://hc-ping.com/ and goes on with a long code.",
        "whoever has the address can ping the check and keep it quiet: moi keeps it in secrets.toml, readable by root only, and never shows it",
    )
}

/// Step four: the watchdog. `true`: one was set up now.
fn watchdog(s: &mut Session<'_>) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let flags = s.flags.alerts_flags.clone();
    let set = loaded.config.monitors.healthchecks.ping_url.is_some();
    let was = decided(s, WATCHDOG);
    if (set || was.is_some()) && !s.change && flags.watchdog_url_file.is_none() {
        return Ok(false);
    }
    if flags.no_watchdog {
        decide(s, WATCHDOG, DECLINED);
        return Ok(false);
    }
    // a watchdog that works is said in one line, and nothing is asked: only a flag replaces it
    let stored_url = loaded.config.monitors.healthchecks.ping_url.as_ref().map(|u| u.expose().to_string());
    let broken = match (&stored_url, &flags.watchdog_url_file) {
        (Some(url), None) => match alerts::try_ping(s.host, url) {
            None => {
                s.say(
                    "The watchdog works: healthchecks.io answers its ping address just now. `moi init monitors --watchdog-url-file FILE` puts in another one, `--no-watchdog` stops it.",
                );
                return Ok(false);
            }
            Some(why) => Some(why),
        },
        _ => None,
    };
    let server = loaded.config.server.name.clone();
    let name = monitors::fixed_name(monitors::WATCHDOG).unwrap_or_default();
    // one that is there pings healthchecks.io already: moi may take it over in place, with its history
    // (the flag's address comes first: it says what the watchdog is)
    if flags.watchdog_url_file.is_none() && !set {
        let theirs = connect(s).and_then(|mut kuma| kuma.refresh()).ok().and_then(|inventory| {
            inventory
                .monitors
                .iter()
                .find(|m| m.is_watchdog() && m.whose() != monitors::Whose::Moi(monitors::WATCHDOG))
                .map(|m| (m.id, m.name.clone(), m.url.clone().unwrap_or_default()))
        });
        if let Some((id, theirs, url)) = theirs {
            return take_over_watchdog(s, id, &theirs, &url);
        }
    }
    let stored = if let Some(file) = &flags.watchdog_url_file {
        let Some(url) = secret(s, Some(file), &Question::secret("", "", ""))? else {
            return Err(Error::Usage(format!(
                "{} is empty: no watchdog was set up. Put the ping address of your healthchecks.io check in it (https://hc-ping.com/…), or run `moi init monitors` at a terminal",
                file.display()
            )));
        };
        if let Some(why) = alerts::try_ping(s.host, &url) {
            return Err(Error::Usage(format!(
                "the watchdog's ping address in {} does not work: {why}. Copy it again from the check at healthchecks.io",
                file.display()
            )));
        }
        crate::secret::set(
            s.host.as_ref(),
            s.paths,
            PING_SECRET,
            &url,
            &format!("the watchdog's ping address, read from {}, answered", file.display()),
        )?;
        true
    } else if typing(s) {
        let ntfy = phone_topic(s);
        s.say(&watchdog_steps(&server, ntfy.as_ref()).render(crate::talk::width()));
        let mut stored = false;
        let mut refused: Option<String> = None;
        for _ in 0..crate::secret::TRIES {
            // Enter never removes what is there: with one stored it stays, as it is
            let (prompt, empty) = if stored_url.is_some() {
                (
                    "Paste the new one (Enter keeps the one stored):",
                    "the stored one stays as it is, and `moi status` says it does not work",
                )
            } else {
                (
                    "Paste it (Enter for no watchdog):",
                    "no watchdog: when this server or Uptime Kuma is down, nobody is told",
                )
            };
            let mut question = Question::secret("The watchdog's ping address", prompt, empty)
            .yes(format!(
                "moi tries it, keeps it in {} as {PING_SECRET}, and makes the monitor \"{name}\" that pings it every minute",
                s.paths.secrets.display()
            ))
            .undo("`moi init monitors` asks again; delete the check at healthchecks.io to stop it");
            if let Some(why) = &refused {
                question = question.now(format!("the last one does not work: {why}"));
            } else if let Some(why) = &broken {
                question = question.now(format!("the ping address stored for the watchdog does not work: {why}"));
            } else {
                question = question.now("this server has no watchdog: when it or Uptime Kuma is down, nobody is told");
            }
            // nobody answering is not a no: the question is asked again by the next `moi init`
            let Some(url) = crate::talk::ask_line(s.host.as_ref(), &question) else {
                s.leave_open("no watchdog: `moi init monitors` asks again");
                return Ok(false);
            };
            if url.is_empty() {
                break;
            }
            match alerts::try_ping(s.host, &url) {
                None => {
                    crate::secret::set(
                        s.host.as_ref(),
                        s.paths,
                        PING_SECRET,
                        &url,
                        "you typed the watchdog's ping address, and it answered",
                    )?;
                    stored = true;
                    break;
                }
                Some(why) => refused = Some(why),
            }
        }
        stored
    } else {
        // a ping address is a secret of the user's making: no default
        s.leave_open("no watchdog: `moi init monitors` at a terminal asks for its ping address from healthchecks.io");
        return Ok(false);
    };
    if !stored && stored_url.is_some() {
        s.say("The watchdog's ping address stays as it was.");
        return Ok(false);
    }
    if !stored {
        decide(s, WATCHDOG, DECLINED);
        s.say("No watchdog: when this server or Uptime Kuma is down, nobody is told.");
        return Ok(false);
    }
    // the address is the secret's change, made where it was stored; the setting is one only where
    // the file did not say it already
    let host = Arc::clone(s.host);
    let wrote = super::edit::apply(host.as_ref(), s.paths, |text| {
        let text =
            super::edit::set(text, "monitors.healthchecks", "ping_url", &quoted(&format!("secret:{PING_SECRET}")));
        super::edit::set(&text, "monitors.healthchecks", "expect_watchdog", "true")
    });
    let said = loaded.config.monitors.healthchecks.expect_watchdog && set;
    wrote?;
    if !said {
        config_change(
            s,
            "[monitors.healthchecks] ping_url and expect_watchdog",
            None,
            &format!("secret:{PING_SECRET}, true"),
            "the watchdog you set up: moi makes its monitor, and warns when it is paused or gone",
        );
    }
    decide(s, WATCHDOG, "made");
    s.say(&format!(
        "The watchdog's address works. moi makes the monitor \"{name}\" that pings it every minute.\nIt tells you only if an email or phone is on for the check at healthchecks.io (Integrations)."
    ));
    Ok(true)
}

/// A monitor of the user's pings healthchecks.io already: asked whether moi takes it over in place,
/// with its history (moi reads the address from it, keeps it as the secret, sets `ping_url` and marks
/// the monitor as moi's), or leaves it the user's. The default is to take it over.
fn take_over_watchdog(s: &mut Session<'_>, id: i64, theirs: &str, url: &str) -> Result<bool, Error> {
    let name = monitors::fixed_name(monitors::WATCHDOG).unwrap_or_default();
    let question = Question::yes_no(
        format!("The monitor \"{theirs}\" in Uptime Kuma"),
        "Let moi take it over?",
        format!(
            "\"{theirs}\" stays yours, as it is: moi does not keep it in sync and only warns when it is paused or gone. `moi init monitors` asks again"
        ),
    )
    .now(format!(
        "\"{theirs}\" pings a check at healthchecks.io: the watchdog that tells you when this server or Uptime Kuma goes quiet. moi did not make it"
    ))
    .yes(format!(
        "moi reads the ping address from it and keeps it in {} as {PING_SECRET}; the monitor becomes moi's in place, with its history, renamed \"{name}\", and moi keeps it right from then on",
        s.paths.secrets.display()
    ))
    .undo(format!("`moi monitors manual {id}` gives it back to you"));
    match s.confirm(&question, true) {
        Some(true) => {}
        answer => {
            s.say(&format!(
                "\"{theirs}\" stays yours: moi warns when it is paused or gone, and makes no watchdog of its own."
            ));
            decide(s, WATCHDOG, "there");
            s.set("monitors.healthchecks", "expect_watchdog", "true")?;
            config_change(
                s,
                "[monitors.healthchecks] expect_watchdog",
                None,
                "true",
                "Uptime Kuma has a watchdog monitor of yours: moi warns when it is paused or gone",
            );
            if answer.is_none() {
                s.leave_open(format!(
                    "the watchdog \"{theirs}\" is yours, not kept in sync by moi: `moi init monitors` at a terminal asks whether moi takes it over"
                ));
            }
            return Ok(false);
        }
    }
    if url.is_empty() {
        s.leave_open(format!("\"{theirs}\" has no address moi could read: `moi init monitors --watchdog-url-file F`"));
        return Ok(false);
    }
    crate::secret::set(
        s.host.as_ref(),
        s.paths,
        PING_SECRET,
        url,
        &format!("you said moi takes over \"{theirs}\": its ping address is the watchdog's"),
    )?;
    let host = Arc::clone(s.host);
    super::edit::apply(host.as_ref(), s.paths, |text| {
        let text =
            super::edit::set(text, "monitors.healthchecks", "ping_url", &quoted(&format!("secret:{PING_SECRET}")));
        super::edit::set(&text, "monitors.healthchecks", "expect_watchdog", "true")
    })?;
    config_change(
        s,
        "[monitors.healthchecks] ping_url and expect_watchdog",
        None,
        &format!("secret:{PING_SECRET}, true"),
        "the watchdog moi took over: moi keeps its monitor right, and warns when it is paused or gone",
    );
    // the monitor is moi's from now on: its owner key in the description, moi's tag, no `manual`
    let (_, _, db) = s.state()?;
    let marked = connect(s).and_then(|mut kuma| {
        let mut monitor = kuma.monitor(id)?;
        monitor["description"] = serde_json::json!(monitors::description(monitors::WATCHDOG));
        kuma.edit_monitor(&monitor)?;
        let inventory = kuma.refresh()?;
        monitors::apply::take_back(&mut kuma, &inventory, id, true)
    });
    match marked {
        Ok(()) => {
            let now = crate::routes::unix(s.host.as_ref());
            monitors::apply::bind(&db, monitors::WATCHDOG, id, None, now)
                .map_err(|e| Error::Monitors(e.to_string()))?;
            s.changed(
                Change::new(
                    Place::Kuma,
                    format!("the monitor \"{theirs}\""),
                    "you said moi takes over the watchdog that was there",
                )
                .before("yours")
                .after(format!("moi's, with its history; moi names it \"{name}\" and keeps it right"))
                .undo(format!("`moi monitors manual {id}`")),
            );
        }
        Err(why) => {
            s.leave_open(format!("\"{theirs}\" could not be marked as moi's ({why}): `moi init monitors` tries again"))
        }
    }
    decide(s, WATCHDOG, "made");
    Ok(true)
}

/// Step five: the monitors, with what was chosen on them. Run when moi has made none here yet, and
/// when a choice changed.
fn sync(s: &mut Session<'_>, changed: bool) -> Result<(), Error> {
    let (loaded, state, db) = s.state()?;
    let config = &loaded.config;
    let none_yet = monitors::bindings(&db)?.is_empty();
    if !(changed || none_yet || s.change) || !s.answered() {
        return Ok(());
    }
    let mut kuma = match connect(s) {
        Ok(kuma) => kuma,
        Err(why) => {
            s.leave_open(format!("moi's monitors were not made ({why}): `moi monitors sync`"));
            return Ok(());
        }
    };
    let asking = typing(s);
    let host = Arc::clone(s.host);
    // only somebody at a terminal is asked: without one nothing happens to a monitor of another's
    let mut ask = |question: &monitors::Question| -> Option<monitors::Answer> {
        if !asking {
            return None;
        }
        monitors::put(host.as_ref(), question)
    };
    let task = crate::ui::current().task("monitors").explain("moi's monitors are made in Uptime Kuma and put right");
    let synced = monitors::sync(s.host, config, &state, &db, &mut kuma, &|_| true, &mut ask, &mut |gone| {
        asking && monitors::put_gone(host.as_ref(), gone)
    });
    task.end(synced.is_ok(), synced.as_ref().err().map(ToString::to_string).as_deref().unwrap_or_default());
    match synced {
        Ok(synced) => {
            s.say(&format!("monitors: {}", synced.report.summary()));
            for failure in &synced.report.failed {
                s.say(&format!("  failed: {}: {}", failure.monitor, failure.error));
            }
            if !synced.report.failed.is_empty() || !synced.plan.questions.is_empty() {
                s.leave_open("some monitors wait for you (one failed, or one of yours watches what moi's would): `moi monitors sync` says which, and asks");
            }
        }
        Err(e) => s.leave_open(format!("moi's monitors were not made ({e}): `moi monitors sync`")),
    }
    Ok(())
}

/// Step six: the status page, made once and never touched again.
fn status_page(s: &mut Session<'_>) -> Result<(), Error> {
    let flags = s.flags.alerts_flags.clone();
    if decided(s, STATUS_PAGE).is_some() && !s.change && !flags.status_page {
        return Ok(());
    }
    if flags.no_status_page {
        decide(s, STATUS_PAGE, DECLINED);
        return Ok(());
    }
    let there = match connect(s).and_then(|mut kuma| kuma.status_page(page::SLUG)) {
        Ok(there) => there.is_some(),
        Err(why) => {
            s.leave_open(format!("the status page was not looked at ({why}): `moi init monitors`"));
            return Ok(());
        }
    };
    if there {
        // whoever made it, it is not written to
        s.say(&format!("Uptime Kuma has a status page at /status/{}: moi leaves it as it is.", page::SLUG));
        if decided(s, STATUS_PAGE).is_none() {
            decide(s, STATUS_PAGE, "there");
        }
        return Ok(());
    }
    let url = s.loaded().ok().and_then(|l| monitors::url(s.host, &l.config)).unwrap_or_default();
    let wanted = if flags.status_page {
        Some(true)
    } else {
        let question = Question::yes_no(
            "A status page",
            "Make it?",
            "no status page; `moi init monitors --status-page` makes it later",
        )
        .now("Uptime Kuma has no status page: how this server is shows only on Uptime Kuma's own page, behind its sign-in")
        .yes(format!(
            "moi makes one page, {url}/status/{}, that shows whether each of this server's monitors is up, grouped as moi's are, to anyone who has the address and without signing in. It is yours from then on: moi never changes it",
            page::SLUG
        ))
        .undo(format!("{}; `moi uninstall` also offers to remove it", crate::undo::LISTED));
        s.confirm(&question, true)
    };
    match wanted {
        Some(true) => {}
        Some(false) => {
            decide(s, STATUS_PAGE, DECLINED);
            return Ok(());
        }
        None => {
            s.leave_open("whether there is a status page: `moi init monitors --status-page`, or `moi init monitors` at a terminal");
            return Ok(());
        }
    }
    let (loaded, _, db) = s.state()?;
    let title = format!("{} status", monitors::capital_case(&loaded.config.server.name));
    let title_q = Question::text("The status page's title", format!("Its title [{title}]:"), title.clone())
        .yes("the page shows it at the top");
    let line_q = Question::text("A line under the title", "The line (Enter for none):", "no line")
        .yes("the page shows it under the title");
    let foot_q = Question::text("A line at the bottom of the page", "The line (Enter for none):", "no line")
        .yes("the page shows it at the bottom");
    let made = page::Page {
        title: value(s, flags.status_title.as_ref(), &title_q, Some(&title)).unwrap_or(title),
        description: value(s, flags.status_description.as_ref(), &line_q, Some("")).unwrap_or_default(),
        footer: value(s, flags.status_footer.as_ref(), &foot_q, Some("")).unwrap_or_default(),
        domain: public_name(s, &flags),
    };
    let bindings = monitors::bindings(&db)?;
    let result = connect(s).and_then(|mut kuma| {
        let inventory = kuma.refresh()?;
        let groups = page::groups(&inventory, &monitors::owners(&inventory, &bindings));
        page::make(&mut kuma, &made, &groups)
    });
    match result {
        Ok(made_now) => {
            decide(s, STATUS_PAGE, "made");
            if made_now {
                // the page is the user's to change, and moi's to take away again at `moi uninstall`
                decide(s, page::MADE, page::SLUG);
                s.changed(
                    Change::new(
                        Place::Kuma,
                        format!("the status page /status/{}", page::SLUG),
                        "you said yes to a status page",
                    )
                    .before(format!("none: Uptime Kuma had no status page /status/{}", page::SLUG))
                    .after(format!("\"{}\", open to anyone with the address; yours from now on", made.title))
                    .undo(crate::undo::command(crate::undo::Action::KumaStatusPageGone {
                        slug: page::SLUG.to_string(),
                    })),
                );
            }
            if let Some(name) = &made.domain {
                route(s, name)?;
            }
        }
        Err(why) => s.leave_open(format!("the status page could not be made ({why}): `moi init monitors`")),
    }
    Ok(())
}

/// Whether the page gets a public name, and which: asked, and the default is no. Only a server with a
/// public domain and a Kuma in a container moi knows can have one.
fn public_name(s: &mut Session<'_>, flags: &Answers) -> Option<String> {
    let loaded = s.loaded().ok()?;
    let wanted = flags.status_name.as_deref().filter(|name| *name != "none");
    let (Some(domain), Some(_)) =
        (loaded.config.cloudflare.domain.clone(), loaded.config.monitors.kuma.container.clone())
    else {
        if let Some(name) = wanted {
            s.say(&format!(
                "{name} was not made: a public name needs a public domain (`moi init domain` on this server) and an Uptime Kuma in a container on this server."
            ));
        }
        return None;
    };
    if let Some(name) = wanted {
        return Some(name.to_string());
    }
    if flags.status_name.is_some() || !typing(s) {
        return None;
    }
    let proposed = format!("status.{domain}");
    let question = Question::yes_no(
        "A public name for the status page",
        "Give it one?",
        "the page is reached only where Uptime Kuma's page is (at home, or however you reach it now)",
    )
    .now(format!("the status page has no name on the internet; {domain} is your public domain"))
    .yes(format!(
        "anyone on the internet reaches the status page at a name such as {proposed} (asked next): moi makes a public name for it through Cloudflare, open to anyone, that leads only to the page and never to Uptime Kuma's sign-in or settings"
    ))
    .undo(format!("`moi route remove {proposed}` (or the name you give)"));
    if s.confirm(&question, false) != Some(true) {
        return None;
    }
    let name_q = Question::text("The status page's public name", format!("The name [{proposed}]:"), proposed.clone())
        .yes(format!("a name in {domain}; anyone on the internet reaches the status page at it"));
    value(s, None, &name_q, Some(&proposed)).filter(|name| !name.is_empty())
}

/// The page's public name: a route of moi's like any other (ARCHITECTURE.md § Routes), open to
/// anyone, and only for the paths the page needs. A failure is said with the command that tries again.
fn route(s: &mut Session<'_>, name: &str) -> Result<(), Error> {
    use crate::routes::{self, public};
    let (loaded, state, db) = s.state()?;
    let Some(container) = loaded.config.monitors.kuma.container.clone() else { return Ok(()) };
    let only = page::paths().join(" ");
    let cx = routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(Arc::clone(s.host));
    let asked = public::Asked {
        container: Some(container.clone()),
        name: Some(name.to_string()),
        port: Some(install::PORT),
        who: Some(routes::Who::Anyone),
        health: Some("/api/entry-page".to_string()),
        only: Some(only.clone()),
        video: None,
        domain: name.split_once('.').map(|(_, domain)| domain.to_string()),
        yes: s.flags.yes || !typing(s),
        ..public::Asked::default()
    };
    let made = match public::plan(&cx, &docker, &asked) {
        Ok(public::Planned::Go(plan)) => {
            routes::open(&cx, &docker, typing(s)).and_then(|opened| public::apply(&cx, &opened, &plan)).map(|_| ())
        }
        Ok(public::Planned::Stop(why, _)) => Err(why),
        Err(e) => Err(e.to_string()),
    };
    match made {
        Ok(()) => s.say(&format!(
            "https://{name} is the status page, for anyone; nothing else of Uptime Kuma is reached through it. `moi route test {name}` checks it from outside."
        )),
        Err(why) => {
            let why = loaded.masker.mask(&why);
            s.say(&format!("{name} has no route yet: {why}"));
            s.leave_open(format!(
                "the status page's public name {name}: `moi route add {container} --name {name} --who anyone --health /api/entry-page --only \"{only}\"`"
            ));
        }
    }
    Ok(())
}
