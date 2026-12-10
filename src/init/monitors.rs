//! `moi init`'s group "notifications and Uptime Kuma" (ARCHITECTURE.md § Alerts): Uptime Kuma
//! installed where none runs, its login, where alerts go, the watchdog, the first sync and the status
//! page. Every question has a flag in [`Answers`].
//!
//! Uptime Kuma drops a session that is silent for half a minute, and the owner takes longer than that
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
}

/// What the owner decided that no key of `moi.toml` holds (the `settings` table): `declined`, or what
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
fn value(s: &mut Session<'_>, flag: Option<&String>, prompt: &str, default: Option<&str>) -> Option<String> {
    if let Some(given) = flag {
        return Some(given.clone());
    }
    match s.ask(prompt) {
        Reply::Said(answer) if !answer.is_empty() => Some(answer),
        Reply::Said(_) | Reply::Default => default.map(str::to_string),
        Reply::Nobody => None,
    }
}

/// A secret: from the file a flag names, else typed without echo. Never taken from `--yes`.
fn secret(s: &mut Session<'_>, file: Option<&PathBuf>, prompt: &str) -> Result<Option<String>, Error> {
    if let Some(file) = file {
        let text =
            s.host.read_to_string(file).map_err(|e| Error::host(format!("cannot read {}", file.display()), e))?;
        return Ok(Some(text.trim().to_string()).filter(|t| !t.is_empty()));
    }
    Ok(if typing(s) { crate::secret::ask(s.host.as_ref(), prompt) } else { None })
}

// --------------------------------------------------------------------------------------------- look

pub fn look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok(loaded) = s.loaded() else { return standing };
    let config = &loaded.config;
    let kuma = &config.monitors.kuma;
    if !kuma.enabled {
        if s.found.kuma_url.is_some() {
            standing.missing.push("Uptime Kuma runs here and is not set up".to_string());
        } else if s.found.docker {
            standing.missing.push(format!("no Uptime Kuma: {}", monitors::NOBODY));
        }
        return standing;
    }
    let place =
        kuma.url.clone().unwrap_or_else(|| format!("in the container {}", kuma.container.clone().unwrap_or_default()));
    match &kuma.username {
        Some(user) => standing.set.push(format!("Uptime Kuma at {place}, signed in as {user}")),
        None => {
            standing.set.push(format!("Uptime Kuma at {place}"));
            standing.missing.push("no Uptime Kuma login: moi cannot make its monitors".to_string());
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
        Some(_) => standing.set.push(format!("the status page `{}`", page::SLUG)),
        None => standing.missing.push("whether there is a status page".to_string()),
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
/// silent for about 45 seconds; a question to the owner takes longer than this, a `--yes` run less.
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

/// Step one: an Uptime Kuma to use. One that is configured or runs here is used where it is; where
/// none runs, moi's own is installed after a yes. `false`: there is none to go on with.
fn place(s: &mut Session<'_>) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let kuma = &loaded.config.monitors.kuma;
    if kuma.enabled {
        return Ok(true);
    }
    let docker = Docker::new(Arc::clone(s.host));
    let there = if s.found.docker { install::existing(&docker) } else { None };
    // moi's own, from a run that stopped before it answered (slow to start, or its image half
    // downloaded): installed again, which starts it and waits, never taken for somebody's
    let own = install::installed(s.host.as_ref())
        && there.as_ref().is_none_or(|(container, _)| container == install::CONTAINER);
    if let Some((container, false)) = there.as_ref().filter(|_| !own) {
        // one that is there is used, never installed a second time: stopped, it is the owner's to start
        s.say(&format!(
            "An Uptime Kuma is there (the container {container}) and does not run: moi installs no second one."
        ));
        s.leave_open(format!("the Uptime Kuma in the container {container} does not run: start it, then `moi init`"));
        return Ok(false);
    }
    if let Some(url) = s.found.kuma_url.clone().filter(|_| !own) {
        match s.yes_no(&format!("Uptime Kuma runs here ({url}). May moi make its monitors there?"), true) {
            Some(true) => {
                // an address Docker does not keep is looked up each time, by the container
                match s.found.kuma_container.clone().filter(|_| !s.found.kuma_url_stays) {
                    Some(container) => s.set("monitors.kuma", "container", &quoted(&container))?,
                    None => s.set("monitors.kuma", "url", &quoted(&url))?,
                }
                return Ok(true);
            }
            Some(false) => return Ok(false),
            None => {
                s.leave_open("Uptime Kuma runs here and is not set up: `moi init` at a terminal asks");
                return Ok(false);
            }
        }
    }
    if !s.found.docker || !docker.ping() {
        return Ok(false);
    }
    let nobody = format!("no Uptime Kuma: {}", monitors::NOBODY);
    if let Some((container, _)) = there.filter(|_| !own) {
        s.say(&format!("An Uptime Kuma is there (the container {container}) and has no address moi can reach: moi installs no second one."));
        s.leave_open(format!(
            "the Uptime Kuma in the container {container} has no address moi can reach: put it on the shared network, then `moi init`"
        ));
        return Ok(false);
    }
    let Some(network) = loaded.config.network.shared.clone() else {
        s.leave_open(format!("{nobody} (it is installed on the shared network, which `moi init` asks for first)"));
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
        s.leave_open(format!("{nobody}: `moi init` installs it"));
        return Ok(false);
    }
    let question = format!(
        "No Uptime Kuma runs here. It is what watches this server's checks and tells you when one fails.\nInstall it ({}:{}, in {}, on the network {network})?",
        install::IMAGE,
        install::VERSION,
        install::DIR
    );
    match if own { Some(true) } else { s.yes_no(&question, true) } {
        Some(true) => {}
        Some(false) => {
            decide(s, KUMA, DECLINED);
            s.say(&format!("No Uptime Kuma, so {}. `moi status`, `moi audit` and moi's screen say so until you run `moi init` again.", monitors::NOBODY));
            return Ok(false);
        }
        None => {
            s.leave_open(format!("{nobody}: `moi init` at a terminal installs it"));
            return Ok(false);
        }
    }
    let task = crate::ui::current()
        .task("installing Uptime Kuma")
        .explain("its image is downloaded, its container started, and its database made")
        .expect(Duration::from_secs(90));
    let installed = install::install(s.host, &docker, &network);
    task.end(installed.is_ok(), installed.as_ref().err().map(String::as_str).unwrap_or_default());
    if let Err(why) = installed {
        s.say(&why);
        s.leave_open(format!("{nobody}: {why}"));
        return Ok(false);
    }
    s.set("monitors.kuma", "container", &quoted(install::CONTAINER))?;
    decide(s, KUMA, "installed");
    s.say(&format!("installed Uptime Kuma {} in {}", install::VERSION, install::DIR));
    // what makes this server this server now includes Kuma's data
    let loaded = s.loaded()?;
    let backup = &loaded.config.backup;
    if backup.enabled && !backup.paths.iter().any(|path| crate::backup::under(install::DIR, path)) {
        let host = Arc::clone(s.host);
        super::edit::apply(host.as_ref(), s.paths, |text| {
            super::edit::append(text, "backup", "paths", &quoted(install::DIR))
        })?;
        s.say(&format!("{} is backed up with the rest every night", install::DIR));
    }
    Ok(true)
}

/// Step two: a login. A new Kuma gets its first user here, with a password moi makes; one that has
/// users is asked for the owner's. `false`: no login, so nothing more can be done.
fn login(s: &mut Session<'_>) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let config = &loaded.config;
    let Some(url) = monitors::url(s.host, config) else {
        s.leave_open("Uptime Kuma's container has no address now: `moi init` once it runs");
        return Ok(false);
    };
    let fresh = Kuma::connect(s.host, &url).and_then(|mut kuma| kuma.needs_setup());
    if fresh == Ok(true) {
        let Some(user) = value(
            s,
            s.flags.alerts_flags.kuma_user.as_ref(),
            "Uptime Kuma is new and needs its first user. moi makes the password. The user's name [admin]: ",
            Some("admin"),
        ) else {
            s.leave_open("Uptime Kuma has no user yet: `moi init` at a terminal makes one");
            return Ok(false);
        };
        let password = alerts::password(s.host.as_ref()).map_err(Error::Monitors)?;
        Kuma::connect(s.host, &url).and_then(|mut kuma| kuma.setup(&user, &password)).map_err(Error::Monitors)?;
        crate::secret::keep_kuma_login(s.host.as_ref(), s.paths, &user, &password)?;
        s.say(&format!(
            "Uptime Kuma's user is {user}. Its password, shown this once (it is kept in {} as kuma_password):\n  {password}",
            s.paths.secrets.display()
        ));
        return Ok(true);
    }
    let kuma = &config.monitors.kuma;
    let has = kuma.username.is_some() && kuma.password.is_some();
    // a Kuma that does not answer has refused nothing: the login moi has is not asked for again
    if let (true, Err(why)) = (has, &fresh) {
        s.leave_open(format!("Uptime Kuma does not answer ({why}): `moi init` once it does"));
        return Ok(false);
    }
    let refused = if has { monitors::connect(s.host, config).err() } else { None };
    if has && refused.is_none() {
        return Ok(true);
    }
    // a secret has no default: `--yes` and a run without a terminal leave it to `moi monitors sync`
    if !typing(s) {
        s.leave_open(match &refused {
            Some(why) => {
                format!("Uptime Kuma refuses the login moi has ({why}): `moi monitors sync` asks for the new one")
            }
            None => "no Uptime Kuma login: `moi monitors sync` asks for it".to_string(),
        });
        return Ok(false);
    }
    if let Some(why) = &refused {
        s.say(&format!("Uptime Kuma refuses the login moi has ({why})."));
    }
    match super::ask_kuma_login(s.host, &url) {
        Some((username, password)) => {
            crate::secret::keep_kuma_login(s.host.as_ref(), s.paths, &username, &password)?;
            s.say("Uptime Kuma login kept: the username in moi.toml, the password in secrets.toml");
            Ok(true)
        }
        None => {
            s.leave_open("no Uptime Kuma login: `moi monitors sync` asks for it");
            Ok(false)
        }
    }
}

/// What the owner chose in the first question.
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
            s.leave_open(format!("{}: Uptime Kuma could not be asked ({why})", monitors::NOBODY));
            return Ok(false);
        }
    };
    // moi's own two are offered as "email" and "phone", the rest by name
    let others: Vec<(String, String)> = there
        .iter()
        .filter(|n| Some(n.id) != made.email && Some(n.id) != made.phone)
        .map(|n| (n.name.clone(), n.kind.clone()))
        .collect();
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
            // who is told is the owner's to say: no default is right on any server
            None
        } else {
            s.say("How should this server tell you when something is wrong?");
            s.say("  1  email");
            s.say("  2  phone (a push through the ntfy app)");
            s.say("  3  both");
            s.say("  4  not now");
            if !others.is_empty() {
                s.say("Uptime Kuma already has these, which moi can use as they are and never changes:");
                for (n, (name, kind)) in others.iter().enumerate() {
                    s.say(&format!("  {}  {name} ({kind})", n + 5));
                }
            }
            match s.ask("Your answer, or several with commas [3]: ") {
                Reply::Said(answer) => Some(parse_choice(&answer, &others)),
                Reply::Default | Reply::Nobody => None,
            }
        };
        let Some(choice) = choice else {
            s.leave_open(format!(
                "{}: `moi init --alerts email|phone|both|none`, or `moi init` at a terminal",
                monitors::NOBODY
            ));
            return Ok(false);
        };
        if let Some(unknown) = choice.existing.iter().find(|name| !there.iter().any(|n| n.name == **name)) {
            return Err(Error::Usage(format!("Uptime Kuma has no notification named \"{unknown}\"")));
        }
        names.clear();
        let mut all = true;
        if choice.email {
            match email(s, round == 0)? {
                Some(name) => names.push(name),
                None => all = false,
            }
        }
        if choice.phone && all {
            match phone(s, round == 0)? {
                Some(name) => names.push(name),
                None => all = false,
            }
        }
        round += 1;
        if all || !typing(s) || round >= crate::secret::TRIES {
            if !all {
                s.leave_open(format!(
                    "an alert could not be set up, so {} that way: `moi init` asks again",
                    monitors::NOBODY
                ));
            }
            break choice;
        }
        // back to the question: another way may work where this one did not
    };
    names.extend(choice.existing.iter().cloned());
    let before = loaded.config.monitors.kuma.notifications.clone();
    if names.is_empty() {
        if !choice.email && !choice.phone {
            s.say(&format!(
                "Not now: {}. `moi status`, `moi audit` and moi's screen say so until you choose: `moi init`.",
                monitors::NOBODY
            ));
            if !before.is_empty() {
                s.set("monitors.kuma", "notifications", "[]")?;
                s.say("moi's monitors keep the notifications they have in Uptime Kuma until you take them off there.");
            }
        }
        return Ok(false);
    }
    let list: Vec<String> = names.iter().map(|name| quoted(name)).collect();
    s.set("monitors.kuma", "notifications", &format!("[{}]", list.join(", ")))?;
    s.say(&format!("every monitor of moi's alerts through: {}", names.join(", ")));
    // what other tools' monitors get is not moi's to change without a yes that `--yes` does not give
    let mine = names.iter().any(|name| !choice.existing.contains(name));
    if mine {
        let default = if flags.default_notifications {
            Some(true)
        } else {
            s.removal(
                "Should monitors made in Uptime Kuma from now on, by you or by other tools, get these too (Kuma's \"Default enabled\")? The monitors that are there keep what they have.",
                false,
            )
        };
        if default == Some(true) {
            match connect(s).and_then(|mut kuma| alerts::make_default(&mut kuma, &db)) {
                Ok(done) if !done.is_empty() => s.say(&format!("default for new monitors: {}", done.join(", "))),
                Ok(_) => {}
                Err(why) => s.say(&format!("could not make them the default for new monitors: {why}")),
            }
        }
    }
    Ok(names != before)
}

/// `1`, `3`, `1,5`, `email, Team chat`.
fn parse_choice(answer: &str, others: &[(String, String)]) -> Choice {
    let mut choice = Choice::default();
    let answer = if answer.trim().is_empty() { "3" } else { answer };
    for word in answer.split(',').map(str::trim).filter(|w| !w.is_empty()) {
        match word.to_lowercase().as_str() {
            "1" | "email" => choice.email = true,
            "2" | "phone" => choice.phone = true,
            "3" | "both" => {
                choice.email = true;
                choice.phone = true;
            }
            "4" | "not now" | "none" | "no" => {}
            _ => {
                let by_number = word.parse::<usize>().ok().and_then(|n| others.get(n.wrapping_sub(5)));
                let name = by_number.map_or_else(|| word.to_string(), |(name, _)| name.clone());
                if !choice.existing.contains(&name) {
                    choice.existing.push(name);
                }
            }
        }
    }
    choice
}

/// Have Kuma send its test through these settings, and ask whether it arrived. `Ok(true)`: it did.
fn tested(s: &mut Session<'_>, settings: &serde_json::Value, what: &str, to: &str) -> bool {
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
    // `--yes` and a run without a terminal take Kuma's word for it
    s.yes_no(&format!("A test {what} went to {to}. Did it arrive?"), true).unwrap_or(true)
}

/// Email: the service, its key, sender and recipient; tested, then saved as moi's own notification.
/// `None`: not set up.
fn email(s: &mut Session<'_>, first_round: bool) -> Result<Option<String>, Error> {
    let none = Answers::default();
    let flags = if first_round { s.flags.alerts_flags.clone() } else { none };
    let asking = typing(s);
    let chosen = match &flags.email_provider {
        Some(key) => Some(key.clone()),
        None if flags.smtp_host.is_some() => Some(alerts::OTHER.to_string()),
        None => {
            s.say("Email. Which mail service sends it?");
            for (n, provider) in alerts::PROVIDERS.iter().enumerate() {
                s.say(&format!("  {}  {}", n + 1, provider.name));
            }
            s.say(&format!("  {}  another mail server", alerts::PROVIDERS.len() + 1));
            match s.ask("Your answer [1]: ") {
                Reply::Said(answer) => {
                    let answer = if answer.is_empty() { "1".to_string() } else { answer };
                    let by_number = answer.parse::<usize>().ok().and_then(|n| alerts::PROVIDERS.get(n.wrapping_sub(1)));
                    Some(by_number.or_else(|| alerts::provider(&answer)).map_or(alerts::OTHER, |p| p.key).to_string())
                }
                // a mail service needs a key: nothing to take by default
                Reply::Default | Reply::Nobody => None,
            }
        }
    };
    let Some(chosen) = chosen else { return Ok(None) };
    let mail = match alerts::provider(&chosen) {
        Some(provider) => {
            s.say(&format!("{}: {}, port {}.", provider.name, provider.host, provider.port));
            s.say(&format!("  First: {}.", provider.first));
            s.say(&format!("  What it costs, and how much it sends for nothing: {}", provider.plans));
            let Some(from) = value(s, flags.email_from.as_ref(), "Send from (the address alerts come from): ", None)
            else {
                return Ok(None);
            };
            let user = match provider.user {
                User::Fixed(user) => Some(user.to_string()),
                User::Sender => Some(from.clone()),
                User::Asked(what) => value(s, flags.email_user.as_ref(), &format!("{what}: "), None),
            };
            let Some(user) = user else { return Ok(None) };
            let prompt = format!("The {}, made at {}\n(not shown as you type): ", provider.password, provider.made_at);
            let Some(password) = secret(s, flags.email_key_file.as_ref(), &prompt)? else { return Ok(None) };
            let Some(to) = value(s, flags.email_to.as_ref(), "Send to (where you read mail): ", None) else {
                return Ok(None);
            };
            Mail { host: provider.host.to_string(), port: provider.port, user, password, from, to }
        }
        None => {
            let Some(host) = value(s, flags.smtp_host.as_ref(), "The mail server's name: ", None) else {
                return Ok(None);
            };
            let port = match flags.smtp_port {
                Some(port) => port,
                None => value(s, None, "Its port (465 for TLS from the start, 587 for STARTTLS) [465]: ", Some("465"))
                    .and_then(|port| port.parse().ok())
                    .unwrap_or(465),
            };
            let Some(user) = value(s, flags.email_user.as_ref(), "The login at it: ", None) else { return Ok(None) };
            let Some(password) =
                secret(s, flags.email_key_file.as_ref(), "The password for it (not shown as you type): ")?
            else {
                return Ok(None);
            };
            let Some(from) = value(s, flags.email_from.as_ref(), "Send from (the address alerts come from): ", None)
            else {
                return Ok(None);
            };
            let Some(to) = value(s, flags.email_to.as_ref(), "Send to (where you read mail): ", None) else {
                return Ok(None);
            };
            Mail { host, port, user, password, from, to }
        }
    };
    if !mail.from.contains('@') || !mail.to.contains('@') {
        s.say("That is not an email address.");
        return Ok(None);
    }
    let settings = alerts::email(alerts::EMAIL, &mail);
    if !tested(s, &settings, "email", &mail.to) {
        if asking {
            s.say("Look in the spam folder, and check that the sender is verified at the mail service.");
        }
        return Ok(None);
    }
    let (_, _, db) = s.state()?;
    let name =
        connect(s).and_then(|mut kuma| alerts::save(&mut kuma, &db, Own::Email, settings)).map_err(Error::Monitors)?;
    Ok(Some(name))
}

/// The phone: a topic of moi's own at ntfy, shown as an address and a QR code to subscribe to; tested,
/// then saved as moi's own notification. `None`: not set up.
fn phone(s: &mut Session<'_>, first_round: bool) -> Result<Option<String>, Error> {
    let none = Answers::default();
    let flags = if first_round { s.flags.alerts_flags.clone() } else { none };
    let Some(server) = value(
        s,
        flags.ntfy_server.as_ref(),
        &format!(
            "The phone, through the ntfy app. Its server (Enter for {}, or the address of your own): ",
            alerts::NTFY
        ),
        Some(alerts::NTFY),
    ) else {
        return Ok(None);
    };
    let server = server.trim_end_matches('/').to_string();
    if !(server.starts_with("https://") || server.starts_with("http://")) {
        s.say("That is not an address: it starts with https://");
        return Ok(None);
    }
    let own_server = server != alerts::NTFY;
    let token = if own_server {
        secret(s, flags.ntfy_token_file.as_ref(), "An access token for it (Enter for none; not shown as you type): ")?
    } else {
        None
    };
    // the topic this server has stays: the phone that subscribed to it goes on hearing
    let (_, _, db) = s.state()?;
    let made = alerts::made(&db);
    let kept = connect(s).and_then(|mut kuma| kuma.notifications()).ok().and_then(|there| {
        let mine = there.into_iter().find(|n| Some(n.id) == made.phone)?;
        (mine.config["ntfyserverurl"].as_str() == Some(server.as_str()))
            .then(|| mine.config["ntfytopic"].as_str().map(str::to_string))?
    });
    let topic = match kept {
        Some(topic) => topic,
        None => alerts::topic(s.host.as_ref()).map_err(Error::Monitors)?,
    };
    let address = alerts::subscribe_address(&server, &topic);
    s.say("Subscribe to this topic in the ntfy app on your phone (the + button, \"Subscribe to topic\"):");
    if own_server {
        s.say(&format!("  server {server} (tick \"Use another server\")"));
    }
    s.say(&format!("  topic  {topic}"));
    s.say(&format!("or open {address} on the phone, or scan this:"));
    if let Some(code) = crate::qr::encode(&address) {
        s.say(&format!("\n{}", crate::qr::terminal(&code)));
    }
    s.say("Whoever knows the topic's name can read these alerts: it is not shown again, and it is not the one devbox uses.");
    if typing(s) {
        let _ = s.ask("Enter when the phone is subscribed: ");
    }
    let settings = alerts::ntfy(alerts::PHONE, &server, &topic, token.as_deref());
    if !tested(s, &settings, "push", "the phone") {
        return Ok(None);
    }
    let name =
        connect(s).and_then(|mut kuma| alerts::save(&mut kuma, &db, Own::Phone, settings)).map_err(Error::Monitors)?;
    Ok(Some(name))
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
    // one that is there is the owner's: used as it is
    let there = connect(s).and_then(|mut kuma| kuma.refresh()).is_ok_and(|inventory| {
        inventory.monitors.iter().any(|m| m.is_watchdog() && m.whose() != monitors::Whose::Moi(monitors::WATCHDOG))
    });
    if there && !set {
        s.say("Uptime Kuma already pings a watchdog at healthchecks.io: it is left as it is.");
        decide(s, WATCHDOG, "there");
        s.set("monitors.healthchecks", "expect_watchdog", "true")?;
        return Ok(false);
    }
    let server = loaded.config.server.name.clone();
    let name = monitors::fixed_name(monitors::WATCHDOG).unwrap_or_default();
    let stored = if let Some(file) = &flags.watchdog_url_file {
        let Some(url) = secret(s, Some(file), "")? else {
            return Err(Error::Usage(format!("{} is empty: no watchdog was set up", file.display())));
        };
        if let Some(why) = alerts::try_ping(s.host, &url) {
            return Err(Error::Usage(format!("the watchdog's ping address does not work: {why}")));
        }
        crate::secret::set(s.host.as_ref(), s.paths, PING_SECRET, &url)?;
        true
    } else if typing(s) {
        s.say("A watchdog. When this server or Uptime Kuma itself is down, Uptime Kuma tells nobody.");
        s.say("Healthchecks.io can: Uptime Kuma pings it every minute, and it tells you when the pings stop.");
        s.say("  1. Sign in at https://healthchecks.io (what it costs: https://healthchecks.io/pricing/).");
        s.say(&format!("  2. Add a check named {server}, with a period of 1 minute and a grace time of 5 minutes."));
        s.say("  3. Under Integrations, turn on the same email or phone as here: that is what tells you.");
        s.say("  4. Copy the check's ping address (https://hc-ping.com/…).");
        let mut prompt = "The ping address (Enter for no watchdog; not shown as you type): ".to_string();
        let mut stored = false;
        for _ in 0..crate::secret::TRIES {
            // nobody answering is not a no: the question is asked again by the next `moi init`
            let Ok(Some(url)) = s.host.ask_secret(&prompt, Duration::from_secs(300)) else {
                s.leave_open("no watchdog: `moi init` asks again");
                return Ok(false);
            };
            let url = url.trim().to_string();
            if url.is_empty() {
                break;
            }
            match alerts::try_ping(s.host, &url) {
                None => {
                    crate::secret::set(s.host.as_ref(), s.paths, PING_SECRET, &url)?;
                    stored = true;
                    break;
                }
                Some(why) => {
                    prompt = format!(
                        "That one does not work: {why}.\nThe ping address (Enter for no watchdog; not shown as you type): "
                    );
                }
            }
        }
        stored
    } else {
        // a ping address is a secret of the owner's making: no default
        s.leave_open("no watchdog: on this server, at a terminal, sudo moi init monitors asks for its ping address");
        return Ok(false);
    };
    if !stored {
        decide(s, WATCHDOG, DECLINED);
        s.say("No watchdog: when this server or Uptime Kuma is down, nobody is told.");
        return Ok(false);
    }
    let host = Arc::clone(s.host);
    super::edit::apply(host.as_ref(), s.paths, |text| {
        let text =
            super::edit::set(text, "monitors.healthchecks", "ping_url", &quoted(&format!("secret:{PING_SECRET}")));
        super::edit::set(&text, "monitors.healthchecks", "expect_watchdog", "true")
    })?;
    decide(s, WATCHDOG, "made");
    s.say(&format!(
        "The watchdog's address works. moi makes the monitor \"{name}\" that pings it every minute.\nIt alerts only if email or the phone is turned on for the check at healthchecks.io (Integrations)."
    ));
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
        let said = host.ask(&question.text(), Duration::from_secs(300)).ok().flatten()?;
        Some(if matches!(said.trim(), "r" | "R" | "replace") {
            monitors::Answer::Replace
        } else {
            monitors::Answer::Keep
        })
    };
    let task = crate::ui::current().task("monitors").explain("moi's monitors are made in Uptime Kuma and put right");
    let synced = monitors::sync(s.host, config, &state, &db, &mut kuma, &|_| true, &mut ask);
    task.end(synced.is_ok(), synced.as_ref().err().map(ToString::to_string).as_deref().unwrap_or_default());
    match synced {
        Ok(synced) => {
            s.say(&format!("monitors: {}", synced.report.summary()));
            for failure in &synced.report.failed {
                s.say(&format!("  failed: {}: {}", failure.monitor, failure.error));
            }
            if !synced.report.failed.is_empty() || !synced.plan.questions.is_empty() {
                s.leave_open("some monitors wait for you: `moi monitors sync` says which, and asks");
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
            s.leave_open(format!("the status page was not looked at ({why}): `moi init`"));
            return Ok(());
        }
    };
    if there {
        // whoever made it, it is not written to
        s.say(&format!("Uptime Kuma has a status page `{}`: it is left as it is.", page::SLUG));
        if decided(s, STATUS_PAGE).is_none() {
            decide(s, STATUS_PAGE, "there");
        }
        return Ok(());
    }
    let wanted = if flags.status_page {
        Some(true)
    } else {
        s.yes_no(
            &format!(
                "Make a status page: one page that shows how this server is, for you and whoever you give its address (/status/{} in Uptime Kuma)?",
                page::SLUG
            ),
            true,
        )
    };
    match wanted {
        Some(true) => {}
        Some(false) => {
            decide(s, STATUS_PAGE, DECLINED);
            return Ok(());
        }
        None => {
            s.leave_open("whether there is a status page: `moi init --status-page`, or `moi init` at a terminal");
            return Ok(());
        }
    }
    let (loaded, _, db) = s.state()?;
    let title = format!("{} status", monitors::capital_case(&loaded.config.server.name));
    let made = page::Page {
        title: value(s, flags.status_title.as_ref(), &format!("Its title [{title}]: "), Some(&title)).unwrap_or(title),
        description: value(s, flags.status_description.as_ref(), "A line under the title (Enter for none): ", Some(""))
            .unwrap_or_default(),
        footer: value(s, flags.status_footer.as_ref(), "A line at the bottom (Enter for none): ", Some(""))
            .unwrap_or_default(),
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
                // the page is the owner's to change, and moi's to take away again at `moi uninstall`
                decide(s, page::MADE, page::SLUG);
            }
            s.say(&format!(
                "made the status page \"{}\" (/status/{} in Uptime Kuma). It is yours from here: moi never changes it.",
                made.title,
                page::SLUG
            ));
            if let Some(name) = &made.domain {
                route(s, name)?;
            }
        }
        Err(why) => s.leave_open(format!("the status page could not be made ({why}): `moi init`")),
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
                "{name} was not made: a public name takes a public domain (`sudo moi init domain` on this server) and an Uptime Kuma in a container moi knows."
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
    let question = "Give the page a public name, open to anyone? Only the page is reached through it, never Uptime Kuma's sign-in.";
    if s.yes_no(question, false) != Some(true) {
        return None;
    }
    let proposed = format!("status.{domain}");
    value(s, None, &format!("The name [{proposed}]: "), Some(&proposed)).filter(|name| !name.is_empty())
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
            "https://{name} is the status page, for anyone (`moi route test {name}`); nothing else of Uptime Kuma is reached through it."
        )),
        Err(why) => {
            let why = loaded.masker.mask(&why);
            s.say(&format!("{name} has no route yet: {why}"));
            s.leave_open(format!(
                "the status page's public name: `moi route add {container} --name {name} --who anyone --health /api/entry-page --only \"{only}\"`"
            ));
        }
    }
    Ok(())
}
