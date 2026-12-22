//! `moi init`'s group "Beszel" (ARCHITECTURE.md § Beszel): whether there is one, the hub (one that
//! runs, or moi's own), moi's login, the agent and the two systems, the devbox's agent, and whether the
//! hub is reached from outside the house. Every question has a flag in [`Answers`].

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::groups::{Reply, Session, Standing};
use crate::beszel::hub::{self, Hub, Trouble};
use crate::beszel::{self, install};
use crate::docker::Docker;
use crate::error::Error;
use crate::talk::{Change, Place, Question, Steps};

/// The answers to this group's questions, given on the command line.
#[derive(Debug, Clone, Default, clap::Args)]
#[group(id = "beszel_answers")]
pub struct Answers {
    /// Beszel: this server's processor, memory, disks and containers over time (a hub that runs is used, else one is installed)
    #[arg(long, conflicts_with = "no_beszel")]
    pub beszel: bool,
    /// No Beszel; where moi set it up, turn it off again
    #[arg(long)]
    pub no_beszel: bool,
    /// The email address of moi's login in Beszel's hub (a new hub gets it as its first user)
    #[arg(long, value_name = "ADDRESS")]
    pub beszel_email: Option<String>,
    /// A file that holds the password of that login in a hub that has users already, and nothing else
    #[arg(long, value_name = "FILE")]
    pub beszel_password_file: Option<PathBuf>,
    /// Install a hub of moi's own in place of one of yours (asked at a terminal where yours does not fit moi)
    #[arg(long)]
    pub beszel_own_hub: bool,
    /// Reach Beszel from outside under this public name, for you alone (a route of moi's; `none`: only at home)
    #[arg(long, value_name = "NAME")]
    pub beszel_name: Option<String>,
    /// When turning Beszel off: `systems` removes this server and the devbox from the hub with their history, `all` the hub moi installed too
    #[arg(long, value_name = "WHAT", value_parser = ["systems", "all"])]
    pub beszel_remove: Option<String>,
}

/// What the user decided that no key of `moi.toml` holds (the `settings` table).
const BESZEL: &str = "init.beszel";
/// `declined`, or the public name.
const OUTSIDE: &str = "init.beszel_outside";
const DECLINED: &str = "declined";

/// Why something was done, for the record of the change: the flag, `--yes`, or the answer.
fn because(s: &Session<'_>, flag: Option<&str>) -> String {
    match flag {
        Some(flag) => format!("you said so on the command line ({flag})"),
        None if s.flags.yes => "`--yes` takes what moi proposes".to_string(),
        None => "you said so in `moi init`".to_string(),
    }
}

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

/// Somebody types: a question may be asked again, and a secret can be typed.
fn typing(s: &Session<'_>) -> bool {
    !s.flags.yes && !s.flags.json && s.host.at_terminal()
}

// --------------------------------------------------------------------------------------------- look

pub fn look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok((loaded, _, db)) = s.state() else { return standing };
    let config = &loaded.config;
    if !config.beszel.enabled {
        if db.setting(BESZEL).as_deref() == Some(DECLINED) {
            standing.set.push("no Beszel, as you chose".to_string());
        } else if s.found.docker {
            standing.missing.push(
                "whether you want Beszel, graphs of this server's processor, memory, disks and containers over time"
                    .to_string(),
            );
        }
        return standing;
    }
    let container = config.beszel.container.clone().unwrap_or_default();
    match beszel::login(config).map(|(email, _)| email) {
        Some(email) => {
            standing.set.push(format!("Beszel's hub in the container {container}, signed in as {email}"));
        }
        _ => {
            standing.set.push(format!("Beszel's hub in the container {container}"));
            standing.missing.push("no login to Beszel's hub: moi cannot add this server to it".to_string());
        }
    }
    if let Some(last) = beszel::standing(&db) {
        standing.missing.extend(last.problem().map(|problem| format!("Beszel: {problem}")));
        standing.missing.extend(last.waiting.iter().map(|(what, command)| format!("{what} `{command}`")));
    }
    match db.setting(OUTSIDE).as_deref() {
        Some(DECLINED) => standing.set.push("Beszel is reached at home only, as you chose".to_string()),
        Some(name) => standing.set.push(format!("Beszel is reached from outside at https://{name}, by you alone")),
        None if config.cloudflare.domain.is_some() => {
            standing.missing.push("whether Beszel is reached from outside your home".to_string());
        }
        None => {}
    }
    standing
}

// ---------------------------------------------------------------------------------------------- ask

pub fn ask(s: &mut Session<'_>) -> Result<(), Error> {
    let on = s.loaded()?.config.beszel.enabled;
    let flags = s.flags.beszel_flags.clone();
    if on {
        if flags.no_beszel {
            return turn_off(s);
        }
        // a hub that does not fit is asked about first: whether Beszel goes is a question only
        // where moi's own did not just take its place
        let replaced = replace(s)?;
        let off = !replaced
            && s.change
            && typing(s)
            && !flags.beszel
            && {
                let loaded = s.loaded()?;
                let container = loaded.config.beszel.container.clone().unwrap_or_default();
                let question = Question::yes_no("Beszel", "Turn it off?", "Beszel stays as it is.")
                .now(format!(
                    "Beszel's hub runs in the container {container} and shows this server{}; moi runs its agent here, as the service {}.",
                    if crate::devbox::host_config(s.host.as_ref(), &loaded.config).is_some() { " and the devbox" } else { "" },
                    beszel::agent::SERVICE
                ))
                .yes("moi removes the agent on this server and the relay to the devbox, then asks whether this server and the devbox leave the hub, and whether the hub goes too where moi installed it.")
                .undo("`moi init beszel` sets it up again; the history of a system taken out of the hub is gone.");
                s.confirm(&question, false) == Some(true)
            };
        if off {
            return turn_off(s);
        }
    } else if !turn_on(s)? {
        return Ok(());
    }
    if !login(s)? {
        return Ok(());
    }
    settle(s)?;
    outside(s)
}

/// Step one: a hub. One that runs and shares a folder with the server is used where it is; where none
/// runs, moi's own is installed. `false`: there is none to go on with, and nothing was touched.
fn turn_on(s: &mut Session<'_>) -> Result<bool, Error> {
    let flags = s.flags.beszel_flags.clone();
    let docker = Docker::new(Arc::clone(s.host));
    if !s.found.docker || !docker.ping() {
        return Ok(false);
    }
    let declined = decided(s, BESZEL).as_deref() == Some(DECLINED);
    if flags.no_beszel || (declined && !s.change && !flags.beszel) {
        decide(s, BESZEL, DECLINED);
        return Ok(false);
    }
    let loaded = s.loaded()?;
    let network = loaded.config.network.shared.clone();
    let hubs = install::existing(&docker, network.as_deref());
    let fits = |hub: &install::Found| hub.ours || hub.misfits().is_empty();
    let usable = hubs.iter().find(|hub| fits(hub)).or(hubs.first()).cloned();
    let agent = format!(
        "installs Beszel's agent {} on this server as the service {} (a program of Beszel's, under a user of its own, reached by the hub through a shared folder, with no port open)",
        install::VERSION,
        beszel::agent::SERVICE
    );
    let devbox = if crate::devbox::host_config(s.host.as_ref(), &loaded.config).is_some() {
        ", and the devbox beside it (its agent comes with `moi devbox up`)"
    } else {
        ""
    };
    let (now, yes) = match &usable {
        Some(hub) if fits(hub) => (
            format!("Beszel's hub runs here, in the container {}; this server is not in it.", hub.container),
            format!(
                "moi uses that hub where it is: it {agent}, signs in to the hub (asking for your login) and adds this server to it{devbox}. Nothing else of the hub changes."
            ),
        ),
        Some(hub) => (
            format!(
                "Beszel's hub runs here, in the container {}, and does not fit moi as it is: it {}.",
                hub.container,
                hub.misfits().iter().map(|m| m.what.clone()).collect::<Vec<_>>().join(", and ")
            ),
            "moi says next what that costs, and asks whether a hub of its own replaces it.".to_string(),
        ),
        None => (
            "no Beszel runs on this server.".to_string(),
            format!(
                "moi installs Beszel's hub {}:{} in {} (a Docker Compose project{}), makes its first user (your email address, a password moi makes), {agent}, and adds this server to the hub{devbox}.",
                install::IMAGE,
                install::VERSION,
                install::DIR,
                network.as_deref().map(|n| format!(" on the network {n}")).unwrap_or_default()
            ),
        ),
    };
    let question = Question::yes_no(
        "Beszel, graphs of this server over time",
        "Set it up?",
        "nothing is installed or changed. `moi init beszel` asks again.",
    )
    .now(format!(
        "{now} Beszel shows a server's processor, memory, disks, network and containers over time, in its own page."
    ))
    .yes(yes)
    .undo(
        "`moi init beszel --no-beszel` removes the agent and the relay, and asks whether the systems and the hub go.",
    );
    let wanted = if flags.beszel { Some(true) } else { s.confirm(&question, false) };
    match wanted {
        Some(true) => {}
        Some(false) => {
            decide(s, BESZEL, DECLINED);
            return Ok(false);
        }
        None => {
            s.leave_open("whether you want Beszel, graphs of this server over time: `moi init beszel` at a terminal asks (or `--beszel`)");
            return Ok(false);
        }
    }
    let container = match usable {
        // one that fits is used where it is, unless the flag asks for moi's own in its place
        Some(hub) if hub.ours || (fits(&hub) && !flags.beszel_own_hub) => match used(s, &hub) {
            Some(container) => container,
            None => return Ok(false),
        },
        Some(hub) => {
            let offer = offer(s.host.as_ref(), &loaded.config, &hub);
            let (_, _, db) = s.state()?;
            match crate::fit::ask(s, &db, &offer, flags.beszel_own_hub) {
                crate::fit::Said::Replace { remove } => {
                    match replaced(s, &docker, network.as_deref(), &offer, remove)? {
                        Some(container) => container,
                        None => return Ok(false),
                    }
                }
                // it stays: moi works with what it has, which without the shared folder is nothing
                crate::fit::Said::Keep | crate::fit::Said::Nobody if hub.sockets.is_some() => match used(s, &hub) {
                    Some(container) => container,
                    None => return Ok(false),
                },
                crate::fit::Said::Keep => {
                    s.leave_open(format!(
                        "Beszel: the hub in the container {} stays as you said, and moi cannot use it without the volume `./beszel_socket:{}` in its compose file; with it, `moi init beszel`. A hub of moi's own: `moi init beszel --beszel-own-hub`",
                        hub.container,
                        install::SOCKETS
                    ));
                    return Ok(false);
                }
                crate::fit::Said::Nobody => return Ok(false),
            }
        }
        None => match installed(s, &docker, network.as_deref(), None)? {
            Some(container) => container,
            None => return Ok(false),
        },
    };
    s.set("beszel", "container", &quoted(&container))?;
    s.set("beszel", "enabled", "true")?;
    let why = because(s, flags.beszel.then_some("--beszel"));
    s.changed(
        Change::new(Place::Server, format!("beszel.enabled in {}", s.paths.config.display()), why)
            .before("off")
            .after(format!(
                "on: moi keeps Beszel's agent, the relay and the systems, with the hub in the container {container}"
            ))
            .undo("`moi init beszel --no-beszel`"),
    );
    Ok(true)
}

/// A hub that is there is used where it is: its container's name, or `None` where it does not run.
fn used(s: &mut Session<'_>, hub: &install::Found) -> Option<String> {
    if !hub.running {
        s.tell(&format!(
            "The hub in the container {} does not run, so moi installs no second one. Start it (`docker start {}`), then `moi init beszel`.",
            hub.container, hub.container
        ));
        s.leave_open(format!(
            "Beszel's hub in the container {} does not run: `docker start {}`, then `moi init beszel`",
            hub.container, hub.container
        ));
        return None;
    }
    decide(s, BESZEL, "used");
    Some(hub.container.clone())
}

/// What replacing a hub of the user's with moi's own would be (ARCHITECTURE.md § An app that was there).
fn offer(host: &dyn crate::host::Host, config: &crate::config::Config, hub: &install::Found) -> crate::fit::Offer {
    let devbox = crate::devbox::host_config(host, config).is_some();
    crate::fit::Offer {
        group: "beszel",
        app: "Beszel's hub",
        container: hub.container.clone(),
        misfits: hub.misfits(),
        own: format!(
            "its own hub {}:{} in {}, with a first user of its own (your email address, a password moi makes)",
            install::IMAGE,
            install::VERSION,
            install::DIR
        ),
        moved: if devbox {
            "this server's system and the devbox's, and the agent on this server".to_string()
        } else {
            "this server's system, and the agent on this server".to_string()
        },
        data: crate::fit::DATA_STAYS.to_string(),
        left: "what the old hub recorded (its history is in its data directory, and stays there), its users, and the systems you added to it"
            .to_string(),
        no: if hub.sockets.is_some() {
            "the hub stays as it is, and moi works with what it has: the agent answers on its socket in the shared folder only, and no longer dials the hub.".to_string()
        } else {
            format!(
                "the hub stays as it is, and moi cannot use it: give it the volume `./beszel_socket:{}` in its compose file and start it again, then `moi init beszel`.",
                install::SOCKETS
            )
        },
        off: "--no-beszel",
        flag: "--beszel-own-hub",
        also: &[install::AGENT_IMAGE],
    }
}

/// The hub in use, where it is the user's and does not fit.
pub fn unfit(
    host: &Arc<dyn crate::host::Host>,
    config: &crate::config::Config,
    docker: &Docker,
) -> Option<crate::fit::Offer> {
    if !config.beszel.enabled {
        return None;
    }
    let hub = install::named(docker, config.beszel.container.as_deref()?, config.network.shared.as_deref())?;
    (!hub.ours && !hub.misfits().is_empty()).then(|| offer(host.as_ref(), config, &hub))
}

/// Beszel is on with a hub of the user's that does not fit, or the flag asks for moi's own: the one
/// question, and after a yes moi's own in its place. The login and the systems follow in the steps
/// after this one, as for any new hub.
fn replace(s: &mut Session<'_>) -> Result<bool, Error> {
    let flagged = s.flags.beszel_flags.beszel_own_hub;
    let loaded = s.loaded()?;
    let network = loaded.config.network.shared.clone();
    let docker = Docker::new(Arc::clone(s.host));
    let Some(hub) =
        loaded.config.beszel.container.as_deref().and_then(|c| install::named(&docker, c, network.as_deref()))
    else {
        return Ok(false);
    };
    if hub.ours || (hub.misfits().is_empty() && !flagged) {
        return Ok(false);
    }
    let offer = offer(s.host.as_ref(), &loaded.config, &hub);
    let (_, _, db) = s.state()?;
    let crate::fit::Said::Replace { remove } = crate::fit::ask(s, &db, &offer, flagged) else { return Ok(false) };
    let Some(container) = replaced(s, &docker, network.as_deref(), &offer, remove)? else { return Ok(false) };
    s.set("beszel", "container", &quoted(&container))?;
    // moi's own took the name the old one left free: the setting says what it said
    if container == hub.container {
        return Ok(true);
    }
    s.changed(
        Change::new(
            Place::Server,
            format!("beszel.container in {}", s.paths.config.display()),
            "moi's own hub replaces the one that did not fit",
        )
        .before(hub.container.clone())
        .after(container)
        .undo(format!(
            "`moi init beszel --no-beszel --beszel-remove all` removes moi's hub; the container {} is started from where you made it",
            hub.container
        )),
    );
    Ok(true)
}

/// moi's own hub in the place of the user's, after a yes to the one question. The old container
/// goes first, with what belongs to it, so that moi's own takes the name it leaves free and every
/// name, card, monitor and probe that leads to it stays right; where moi's own has another name,
/// they are led to it ([`crate::fit::follow`]). With the flag alone the old one stays, and moi's own
/// is installed beside it. `None`: not installed, with the reason left open.
fn replaced(
    s: &mut Session<'_>,
    docker: &Docker,
    network: Option<&str>,
    offer: &crate::fit::Offer,
    remove: bool,
) -> Result<Option<String>, Error> {
    // what is known to stand in the way is said before anything of the user's goes
    if network.is_some()
        && let Some(why) = install::in_the_way(s.host.as_ref())
    {
        s.tell(&why);
        s.leave_open(format!("no Beszel yet: {why}. `moi init beszel` tries again"));
        return Ok(None);
    }
    if network.is_none() {
        return installed(s, docker, network, None);
    }
    let back = crate::fit::retire(s, docker, offer, remove);
    let gone = back.is_some().then_some(offer.container.as_str());
    let made = installed(s, docker, network, gone)?;
    if let Some(back) = &back {
        let at = made.as_ref().map(|name| crate::proxy::To::Container { name: name.clone(), port: install::PORT });
        crate::fit::follow(s, docker, &offer.container, made.as_deref(), at);
        if made.is_none() {
            crate::fit::not_installed(s, offer, back);
        }
    }
    Ok(made)
}

/// moi's own hub, installed: its container's name, or `None` with the reason left open.
fn installed(
    s: &mut Session<'_>,
    docker: &Docker,
    network: Option<&str>,
    gone: Option<&str>,
) -> Result<Option<String>, Error> {
    let Some(network) = network else {
        s.leave_open(
            "no Beszel yet: moi installs its hub on the Docker network your proxy and apps share, and none is chosen. `moi init network` chooses one, then `moi init beszel`",
        );
        return Ok(None);
    };
    let container = install::free_name(docker, gone);
    let task = crate::ui::current()
        .task("installing Beszel's hub")
        .explain("its image is downloaded and its container started")
        .expect(Duration::from_secs(40));
    let had_hub = {
        let file = std::path::Path::new(install::DIR).join("compose.yaml");
        if s.host.exists(&file) {
            format!("{} there, its containers not running", file.display())
        } else {
            format!("none: {} had no compose.yaml", install::DIR)
        }
    };
    let port = match s.state() {
        Ok((_, _, db)) => install::port(s.host.as_ref(), &db),
        Err(_) => install::PORT,
    };
    let done = install::install(s.host, docker, network, container, port);
    task.end(done.is_ok(), done.as_ref().err().map(String::as_str).unwrap_or_default());
    if let Err(why) = done {
        s.tell(&why);
        s.leave_open(format!("no Beszel yet: {why}. `moi init beszel` tries again"));
        return Ok(None);
    }
    decide(s, BESZEL, "installed");
    let why = because(s, s.flags.beszel_flags.beszel.then_some("--beszel"));
    s.changed(
        Change::new(Place::Server, format!("Beszel's hub in {}", install::DIR), why)
            .before(had_hub)
            .after(format!(
                "the container {container} runs {}:{} on the network {network}, from {}/compose.yaml, its port on this server only (127.0.0.1:{port}); what it records is in {}",
                install::IMAGE,
                install::VERSION,
                install::DIR,
                install::DIR
            ))
            .undo("`moi init beszel --no-beszel --beszel-remove all` removes it, with what it recorded"),
    );
    // the hub's key and what it recorded are this server's now
    let loaded = s.loaded()?;
    let backup = &loaded.config.backup;
    if backup.enabled && !backup.paths.iter().any(|path| crate::backup::under(install::DIR, path)) {
        let host = Arc::clone(s.host);
        super::edit::apply(host.as_ref(), s.paths, |text| {
            super::edit::append(text, "backup", "paths", &quoted(install::DIR))
        })?;
        s.changed(
            Change::new(
                Place::Server,
                format!("backup.paths in {}", s.paths.config.display()),
                "the hub's key and what it recorded are part of this server, and a rebuild needs them",
            )
            .before(format!("backup.paths without {}", install::DIR))
            .after(format!("{} is backed up with the rest every night", install::DIR))
            .undo(crate::undo::command(crate::undo::Action::ConfigRemove {
                section: "backup".into(),
                key: "paths".into(),
                item: format!("\"{}\"", install::DIR),
            })),
        );
    }
    Ok(Some(container.to_string()))
}

/// An email address, from the flag or asked for; it has no default.
fn email(s: &mut Session<'_>, question: &Question) -> Option<String> {
    let given = match s.flags.beszel_flags.beszel_email.clone() {
        Some(given) => Some(given),
        None => match s.answer(question) {
            Reply::Said(answer) => Some(answer),
            Reply::Default | Reply::Nobody => None,
        },
    };
    given.map(|address| address.trim().to_string()).filter(|address| address.contains('@') && !address.contains(' '))
}

fn keep_login(s: &mut Session<'_>, email: &str, password: &str, why: &str) -> Result<(), Error> {
    let name = crate::secret::name_for(s.host.as_ref(), s.paths, "beszel.password", beszel::SECRET);
    // the password is a change of its own, its value before kept in the archive
    crate::secret::set(s.host.as_ref(), s.paths, &name, password, why)?;
    let was = crate::config::load(s.host.as_ref(), s.paths).ok().and_then(|l| beszel::email(&l.config));
    if was.as_deref() == Some(email) {
        return Ok(());
    }
    let back =
        crate::undo::keep_copy(s.host.as_ref(), &crate::undo::archive(s.host.as_ref(), s.paths), &s.paths.config);
    s.set("beszel", "email", &quoted(email))?;
    s.set("beszel", "password", &quoted(&format!("secret:{name}")))?;
    s.changed(
        Change::new(
            Place::Server,
            format!("moi's login to Beszel's hub (beszel.email in {})", s.paths.config.display()),
            why,
        )
        .before(was.unwrap_or_else(|| "none: no beszel.email".to_string()))
        .after(format!("{email}, its password as {name}"))
        .undo(back),
    );
    Ok(())
}

/// When the user's login to the hub is not at hand: a superuser of the hub's database sets a new
/// password for their user on the hub's admin page (Beszel's documentation, User accounts). moi makes
/// it itself after a yes, from the address and the password the user types (hidden, twice); the
/// password goes to the hub through Docker's API and is never shown, kept or recorded.
fn superuser(s: &mut Session<'_>, container: &str, ending: &str) -> Result<(), Error> {
    let admin = format!("http://{container}.{ending}/_/");
    let as_it_is = "moi asks for your login as it is, next.";
    let question = Question::yes_no(
        "If you do not have your login to Beszel's hub at hand",
        "Make a superuser of the hub's database now, to set a new password with?",
        as_it_is,
    )
    .now(format!(
        "the hub in the container {container} has users already, and moi signs in to it with your login. A superuser of its database, made from this server, can set a new password for your user on the hub's admin page ({admin})."
    ))
    .yes(format!(
        "moi asks for your email address and a password of your choice, typed hidden and twice, and makes that superuser in the container {container} itself. The password is never shown and never kept."
    ))
    .undo("none from moi: the superuser is the hub's own, and the hub's admin page deletes it under Superusers");
    if s.confirm(&question, false) != Some(true) {
        return Ok(());
    }
    let none = "no superuser is made, and moi asks for your login as it is.";
    let address = Question::text("The superuser's email address", "Email address:", none)
        .yes("you sign in to the hub's admin page with it.")
        .undo("none needed: nothing is made until the password is typed twice");
    let address = match s.answer(&address) {
        Reply::Said(said) => Some(said.trim().to_string()).filter(|a| a.contains('@') && !a.contains(' ')),
        _ => None,
    };
    let Some(address) = address else {
        s.tell(&format!("That is not an email address: {none}"));
        return Ok(());
    };
    let typed = |s: &mut Session<'_>, title: &str, prompt: &str, yes: &str| {
        let question = Question::secret(title.to_string(), prompt.to_string(), none.to_string()).yes(yes.to_string());
        match s.answer(&question) {
            Reply::Said(said) => Some(said).filter(|p| !p.is_empty()),
            _ => None,
        }
    };
    let Some(password) = typed(
        s,
        "The superuser's password",
        "Password:",
        "a password of your choice; asked again next, to be sure of it. It is never shown and never kept.",
    ) else {
        return Ok(());
    };
    if typed(s, "The superuser's password, again", "Password again:", "the same password once more.").as_deref()
        != Some(password.as_str())
    {
        s.tell(&format!("The two passwords differ: {none}"));
        return Ok(());
    }
    let docker = Docker::new(Arc::clone(s.host));
    let made = docker
        .exec(
            container,
            &["/beszel", "superuser", "upsert", &address, &password],
            &crate::docker::ExecOptions::default(),
        )
        .map_err(|e| e.to_string())
        .and_then(|out| {
            if out.success() {
                Ok(())
            } else {
                Err(format!("it ended with {}: {}", out.exit_code, String::from_utf8_lossy(&out.stderr).trim()))
            }
        });
    if let Err(why) = made {
        // whatever the hub said, the password stays out of it
        s.tell(&format!("The hub did not make the superuser ({}): {none}", why.replace(&password, "…")));
        return Ok(());
    }
    s.changed(
        Change::new(
            Place::Beszel,
            format!("a superuser {address} of the hub's database"),
            "you said yes, to set a new password for your user",
        )
        .before("not known: moi does not read the hub's superusers; `superuser upsert` makes the user or gives it the new password")
        .after("a superuser, with the password you typed (moi does not keep it)")
        .undo("none from moi: the hub's admin page deletes it under Superusers"),
    );
    s.tell(&format!("Done: {address} is a superuser of the hub's database."));
    s.tell(
        &Steps::new(
            "Your new password, on the hub's admin page",
            "moi signs in with what you type, at once, and keeps it only if the hub takes it",
            "the hub says why it refused; nothing is kept, and `moi init beszel` asks again",
        )
        .why("moi signs in to the hub by itself each time it adds or pauses a system, with the login you sign in to its page with")
        .at(format!("Open the hub's admin page and sign in as {address}, with the password you just typed:"), admin)
        .careful(
            "Open the collection users, open your own user, set a new password, and save.",
            "the superuser and your login to Beszel's page are separate: change the password of your user in users, not the superuser's",
        )
        .step("Come back here and type your email address and that new password.")
        .render(crate::talk::width()),
    );
    Ok(())
}

/// Step two: a login. A new hub gets its first user here, through the call its own first page makes,
/// with a password moi makes; a hub that has users is asked for the user's. `false`: no login.
fn login(s: &mut Session<'_>) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let config = &loaded.config;
    let url = match beszel::place(s.host, config) {
        Ok(found) => found.url.unwrap_or_default(),
        Err(why) => {
            s.leave_open(format!("Beszel's hub: {why}: `moi init beszel` once it runs"));
            return Ok(false);
        }
    };
    let container = config.beszel.container.clone().unwrap_or_default();
    let ending = crate::routes::ending(config).to_string();
    match hub::first_run(s.host, &url) {
        Ok(true) => {
            let question = Question::text("The first user of Beszel's new hub", "Your email address:", "the hub has no user yet, and moi cannot add this server to it. `moi init beszel` asks again.")
                .now(format!("the hub in the container {container} is new and has no user: until it has one, anybody at home who opens its page could make one."))
                .yes(format!("your email address becomes the hub's first user, its admin, and your login to its page (at home: http://{container}.{ending}). moi makes the password and shows it once."))
                .undo("none needed: the user is yours, and `moi init beszel` asks for its login again when you change it on the hub's page");
            // a hub that replaced another: the address moi signed in to the old one with is the user's
            let known = beszel::email(config).filter(|_| s.flags.beszel_flags.beszel_email.is_none());
            let Some(address) = known.or_else(|| email(s, &question)) else {
                s.leave_open("Beszel's hub has no user yet, so anybody at home who opens its page could make one: `moi init beszel` at a terminal asks for your email address (or `--beszel-email`)");
                return Ok(false);
            };
            let password = crate::monitors::alerts::password(s.host.as_ref()).map_err(Error::Usage)?;
            if let Err(why) = hub::create_user(s.host, &url, &address, &password) {
                s.tell(&format!("Beszel's hub did not make the user ({why})."));
                s.leave_open("Beszel's hub has no user yet: `moi init beszel` tries again");
                return Ok(false);
            }
            s.changed(
                Change::new(
                    Place::Beszel,
                    format!("the hub's first user {address}"),
                    "the hub was new and had no user",
                )
                .before("none: the hub was new and had no user")
                .after("its admin, with a password moi made")
                .undo("none needed: the user is yours, and `moi init beszel` asks for its login again when you change it on the hub's page"),
            );
            keep_login(s, &address, &password, "moi made this user when it set the hub up")?;
            s.tell(&format!(
                "Sign in to Beszel (at home: http://{container}.{ending}) as {address} with this password, shown this once (moi keeps it in {} as {}):\n  {password}",
                s.paths.secrets.display(),
                beszel::SECRET
            ));
            return Ok(true);
        }
        Ok(false) => {}
        Err(why) => {
            s.leave_open(format!("Beszel's hub does not answer as one ({why}): `moi init beszel` once it does"));
            return Ok(false);
        }
    }
    let has = beszel::login(config);
    let refused = match &has {
        Some((address, password)) => match Hub::open(s.host, &url, address, password.expose()) {
            Ok(_) => return Ok(true),
            Err(Trouble::Refused(why)) => Some(why),
            Err(Trouble::Other(why)) => {
                s.leave_open(format!("Beszel's hub could not be asked ({why}): `moi init beszel` once it answers"));
                return Ok(false);
            }
        },
        None => None,
    };

    // a password has no default: `--yes` gives one only with the file that holds it
    let file = s.flags.beszel_flags.beszel_password_file.clone();
    if file.is_none() && !typing(s) {
        s.leave_open(match refused {
            Some(_) => "Beszel's hub does not take the login moi has, so moi cannot keep this server in it: `moi init beszel` at a terminal asks for the new one",
            None => "no login to Beszel's hub, so moi cannot add this server to it: `moi init beszel` at a terminal asks for it (or `--beszel-email` with `--beszel-password-file`)",
        });
        return Ok(false);
    }
    if typing(s) && file.is_none() {
        superuser(s, &container, &ending)?;
    }
    let now = match &refused {
        Some(why) => format!("the hub in the container {container} does not take the login moi has ({why})."),
        None => format!("the hub in the container {container} has users already, and moi has no login to it."),
    };
    let question = Question::text("Your login to Beszel's hub", "Email address:", "no login is kept, and moi cannot add this server to the hub. `moi init beszel` asks again.")
        .now(now)
        .yes("the email address you sign in to Beszel with; its password is asked next. moi tries the login and keeps it only if the hub takes it: the address in moi.toml, the password in secrets.toml, which only root can read. moi uses it to add, pause and resume its systems, nothing else.")
        .undo("`moi init beszel` asks for another.");
    let Some(address) = email(s, &question).or_else(|| has.as_ref().filter(|_| file.is_some()).map(|(a, _)| a.clone()))
    else {
        s.leave_open(
            "no login to Beszel's hub, so moi cannot add this server to it: `moi init beszel` at a terminal asks",
        );
        return Ok(false);
    };
    let password = match &file {
        Some(file) => {
            let text =
                s.host.read_to_string(file).map_err(|e| Error::host(format!("cannot read {}", file.display()), e))?;
            Some(text.trim().to_string()).filter(|text| !text.is_empty())
        }
        None => {
            let question = Question::secret(
                format!("The password of {address} in Beszel"),
                "Password:",
                "no login is kept, and moi cannot add this server to the hub. `moi init beszel` asks again.",
            )
            .yes("moi signs in with it once, and keeps it in secrets.toml if the hub takes it.");
            match s.answer(&question) {
                Reply::Said(answer) => Some(answer).filter(|a| !a.is_empty()),
                _ => None,
            }
        }
    };
    let Some(password) = password else {
        s.leave_open(
            "no login to Beszel's hub, so moi cannot add this server to it: `moi init beszel` at a terminal asks",
        );
        return Ok(false);
    };
    // tried before it is kept
    match Hub::open(s.host, &url, &address, &password) {
        Ok(_) => {
            keep_login(s, &address, &password, "you typed it, and the hub took it")?;
            Ok(true)
        }
        Err(why) => {
            s.tell(&format!("That login does not work ({why}): nothing was kept."));
            s.leave_open("no login to Beszel's hub, so moi cannot add this server to it: `moi init beszel` asks again");
            Ok(false)
        }
    }
}

/// The btrfs and ZFS pools of this server, in words, where it has any: what Beszel's agent looks at
/// every minute (ARCHITECTURE.md § Beszel (Sleeping disks)).
fn pools(host: &dyn crate::host::Host) -> Option<String> {
    let mut kinds: Vec<&str> = crate::snapshot::mounts(host)
        .iter()
        .filter_map(|m| match m.fstype.as_str() {
            "zfs" => Some("its ZFS pools"),
            "btrfs" => Some("its btrfs file systems"),
            _ => None,
        })
        .collect();
    kinds.sort_unstable();
    kinds.dedup();
    (!kinds.is_empty()).then(|| kinds.join(" and "))
}

/// A folder of the user's on the way to the agent's sockets that its user cannot pass through (the
/// folder the hub shares, made root-only): said, and changed only after a yes at a terminal, which
/// `--yes` never gives. After a no it stays, and the screen and `moi status` say it.
fn let_through(s: &mut Session<'_>) -> Result<(), Error> {
    let (loaded, _, _) = s.state()?;
    let Some(shared) = beszel::place(s.host, &loaded.config).ok().and_then(|found| found.sockets) else {
        return Ok(());
    };
    let blocked = beszel::agent::blocked(s.host.as_ref(), &shared);
    if blocked.is_empty() {
        return Ok(());
    }
    let now: Vec<String> = blocked.iter().map(beszel::agent::Blocked::sentence).collect();
    let yes: Vec<String> = blocked.iter().map(beszel::agent::Blocked::change).collect();

    let question = Question::yes_no(
        "Beszel's agent and the folder the hub shares",
        "Let the agent through?",
        "nothing is changed, the hub gets no reading from this server, and the screen and `moi status` say so until `moi init beszel` is answered yes.",
    )
    .now(format!("{}.", now.join("; ")))
    .yes(format!("{}; nothing else of the folder changes.", capital(&yes.join("; "))))
    .undo(crate::undo::LISTED);
    let said = if typing(s) { crate::talk::ask_yes_no(s.host.as_ref(), &question, true) } else { None };
    match said {
        Some(true) => {
            if let Err(why) = beszel::agent::let_through(s.host.as_ref(), &blocked) {
                s.tell(&format!("{why}: the agent still cannot reach its socket."));
            }
        }
        Some(false) => {}
        None => s.tell(&format!(
            "{}. `moi init beszel` at a terminal asks to {}.",
            capital(&now.join("; ")),
            yes.join("; ")
        )),
    }
    Ok(())
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|first| first.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Step three: the agent, the relay and the systems, and the devbox's agent where there is a devbox.
fn settle(s: &mut Session<'_>) -> Result<(), Error> {
    let look = |s: &mut Session<'_>| -> Result<beszel::Kept, Error> {
        let (loaded, _, db) = s.state()?;
        let task = crate::ui::current()
            .task("setting up Beszel")
            .explain("the agent is downloaded and started, and the hub told where it listens");
        let kept = beszel::keep(s.host, &loaded.config, &db);
        task.end(kept.standing.problem().is_none(), &kept.standing.problem().unwrap_or_default());
        for line in &kept.done {
            s.say(line);
        }
        Ok(kept)
    };
    let_through(s)?;
    let mut kept = look(s)?;
    if let Some(pool) = pools(s.host.as_ref()) {
        s.tell(&format!(
            "Beszel's agent asks about {pool} every minute (ZFS: `zpool list`, and `zfs list` every five minutes; btrfs: its own questions to the kernel). The kernel answers them from memory while the pool is in use; it is not known whether disks that are spun down stay asleep. If they should sleep, look at them after a day: `moi` shows a disk that is asleep."
        ));
    }
    // both orders work: a devbox that was there first gets its agent now
    let needs_up = |kept: &beszel::Kept| kept.standing.waiting.iter().any(|(_, command)| command == "moi devbox up");
    if needs_up(&kept) && kept.standing.problem().is_none() && s.answered() {
        s.tell("The devbox gets Beszel's agent now, with the hub's key: moi runs `moi devbox up`, which wakes the devbox if it sleeps.");
        let yes = !typing(s);
        match crate::cli::devbox_up(s.host, s.paths, yes, s.out) {
            Ok(()) => kept = look(s)?,
            Err(e) => s.tell(&format!("`moi devbox up` did not go through ({e}): the devbox is not in Beszel yet.")),
        }
    }
    if let Some(problem) = kept.standing.problem() {
        s.tell(&format!("Beszel does not work yet: {problem}."));
        s.leave_open(format!("Beszel does not work yet: {problem}. `moi init beszel` goes on from here"));
    }
    for (what, command) in &kept.standing.waiting {
        if command == beszel::INIT {
            s.tell(&format!("{what} `{command}`."));
        }
        s.leave_open(format!("{what} `{command}`"));
    }
    if kept.standing.problem().is_none() && kept.standing.waiting.is_empty() {
        s.tell(&format!("Beszel shows this server now ({} work).", kept.standing.parts()));
    }
    Ok(())
}

/// Step four: whether the hub is reached from outside the house. The default is no, and no makes nothing.
fn outside(s: &mut Session<'_>) -> Result<(), Error> {
    let flags = s.flags.beszel_flags.clone();
    let before = decided(s, OUTSIDE);
    if before.is_some() && !s.change && flags.beszel_name.is_none() {
        return Ok(());
    }
    let loaded = s.loaded()?;
    let Some(domain) = loaded.config.cloudflare.domain.clone() else {
        if let Some(name) = flags.beszel_name.as_deref().filter(|name| *name != "none") {
            s.tell(&format!(
                "{name} was not made: a public name needs a public domain, and none is set. `moi init domain` sets one."
            ));
        }
        return Ok(());
    };
    let name = match flags.beszel_name.as_deref() {
        Some("none") => None,
        Some(name) => Some(name.to_string()),
        // a public name that is there stays, as it is: only a flag changes it, and Enter never takes it away
        None if before.as_deref().is_some_and(|b| b != DECLINED) => {
            let had = before.clone().unwrap_or_default();
            s.say(&format!(
                "Beszel is reached from outside at https://{had}, behind Cloudflare's sign-in. `moi init beszel --beszel-name NAME` gives it another name, `--beszel-name none` takes it away."
            ));
            return Ok(());
        }
        None => {
            let container = loaded.config.beszel.container.clone().unwrap_or_default();
            let ending = crate::routes::ending(&loaded.config).to_string();
            let question = Question::yes_no(
                "Beszel from outside your home",
                "Reach it from outside?",
                format!("Beszel is reached at home only (http://{container}.{ending}). `moi init beszel` asks again."),
            )
            .now(format!("Beszel's hub is reached at home only, at http://{container}.{ending}."))
            .yes(format!(
                "moi gives it a public name in {domain} (asked next, like metrics.{domain}): first Cloudflare's sign-in, which lets in your email address alone, then the record at Cloudflare and the route in your proxy to the container {container}. Nobody else can open it."
            ))
            .undo("none needed now: the change that makes the name says the whole command that takes it away");
            match s.confirm(&question, false) {
                None => {
                    s.leave_open("whether Beszel is reached from outside your home: `moi init beszel` at a terminal asks (or `--beszel-name`)");
                    return Ok(());
                }
                Some(false) => None,
                Some(true) => {
                    let proposed = format!("metrics.{domain}");
                    let question = Question::text(
                        "Beszel's public name",
                        format!("Name [{proposed}]:"),
                        format!("it is {proposed}"),
                    )
                    .yes(format!("a name in {domain}, for Beszel alone"))
                    .undo(format!(
                        "`moi route remove {proposed}` takes it away at once (with the name you type, if another)"
                    ));
                    match s.answer(&question) {
                        Reply::Said(answer) if !answer.is_empty() => Some(answer),
                        Reply::Said(_) | Reply::Default => Some(proposed),
                        Reply::Nobody => None,
                    }
                }
            }
        }
    };
    let old = before.filter(|old| old != DECLINED && Some(old) != name.as_ref());
    if let Some(old) = old {
        unroute(s, &old)?;
    }
    match name {
        None => decide(s, OUTSIDE, DECLINED),
        Some(name) => route(s, &name)?,
    }
    Ok(())
}

/// The public name: a route of moi's like any other (ARCHITECTURE.md § Routes), for the user alone.
fn route(s: &mut Session<'_>, name: &str) -> Result<(), Error> {
    use crate::routes::{self, public};
    let (loaded, state, db) = s.state()?;
    let Some(container) = loaded.config.beszel.container.clone() else { return Ok(()) };
    let cx = routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(Arc::clone(s.host));
    let asked = public::Asked {
        container: Some(container.clone()),
        name: Some(name.to_string()),
        port: Some(install::PORT),
        who: Some(routes::Who::Me),
        health: Some("/api/health".to_string()),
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
        Ok(()) => {
            db.set_setting(OUTSIDE, name);
            s.tell(&format!(
                "Open https://{name}: Cloudflare asks for your email address first, then Beszel for its login. `moi route test {name}` follows the name to Beszel and says where it stops."
            ));
        }
        Err(why) => {
            let why = loaded.masker.mask(&why);
            s.tell(&format!("{name} was not made: {why}"));
            s.leave_open(format!(
                "Beszel's public name {name} was not made: `moi route add {container} --name {name} --who me --health /api/health`"
            ));
        }
    }
    Ok(())
}

/// A public name moi made for the hub, taken away again.
fn unroute(s: &mut Session<'_>, name: &str) -> Result<(), Error> {
    use crate::routes::{self, public};
    let (loaded, state, db) = s.state()?;
    let cx = routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(Arc::clone(s.host));
    let gone = routes::open(&cx, &docker, typing(s))
        .and_then(|opened| public::remove(&cx, &opened, name, typing(s)).map_err(|e| e.to_string()));
    match gone {
        Ok(_) => {
            db.unset_setting(OUTSIDE);
        }
        Err(why) => {
            let why = loaded.masker.mask(&why);
            s.tell(&format!("{name} still leads to Beszel ({why})."));
            s.leave_open(format!("Beszel's old public name {name} still leads to it: `moi route remove {name}`"));
        }
    }
    Ok(())
}

/// Beszel turned off. What moi runs on the server goes without a question; what holds history is asked
/// about, the hub last, and neither `--yes` nor a run without a terminal answers that.
fn turn_off(s: &mut Session<'_>) -> Result<(), Error> {
    let flags = s.flags.beszel_flags.clone();
    let (loaded, _, db) = s.state()?;
    let config = &loaded.config;
    let ours = install::installed(s.host.as_ref());
    let container = config.beszel.container.clone().unwrap_or_default();
    let systems = match flags.beszel_remove.as_deref() {
        Some(_) => true,
        None => {
            let devbox = crate::devbox::host_config(s.host.as_ref(), config).is_some();
            let question = Question::yes_no(
                format!("This server{} in Beszel's hub", if devbox { " and the devbox" } else { "" }),
                "Remove them from the hub?",
                "they stay in the hub with what it recorded, and show as down from now on: nothing answers for them.",
            )
            .now(format!(
                "the hub in the container {container} shows {}{}, with everything it recorded of them.",
                config.server.name,
                if devbox { " and the devbox" } else { "" }
            ))
            .yes("moi removes their systems from the hub; everything it recorded of them goes with them.")
            .undo("none for what was recorded: it is gone. `moi init beszel` adds them again, from then on.");
            s.remove(&question, false) == Some(true)
        }
    };
    let done = beszel::off(s.host, config, &db, systems).or_else(|why| {
        s.tell(&format!("{why}: the systems stay in the hub."));
        beszel::off(s.host, config, &db, false)
    });
    match done {
        Ok(lines) => {
            for line in lines {
                s.tell(&line);
            }
        }
        Err(why) => {
            s.tell(&why);
            s.leave_open(format!("Beszel is not turned off yet ({why}): `moi init beszel --no-beszel`"));
            return Ok(());
        }
    }
    if let Some(name) = db.setting(OUTSIDE).filter(|name| name != DECLINED) {
        unroute(s, &name)?;
    }
    if ours {
        let hub = match flags.beszel_remove.as_deref() {
            Some(what) => what == "all",
            None => {
                let question = Question::yes_no(
                    format!("The hub moi installed in {}", install::DIR),
                    "Remove it too?",
                    format!("it stays, with what it recorded, and is yours from now on: moi no longer touches {}.", install::DIR),
                )
                .now(format!("Beszel's hub runs in the container {container}, from {}.", install::DIR))
                .yes(format!(
                    "moi stops and removes its container and deletes {}, with everything the hub recorded and its users.",
                    install::DIR
                ))
                .undo("none for what it recorded: it is gone. `moi init beszel` installs a new, empty hub.");
                s.remove(&question, false) == Some(true)
            }
        };
        if hub {
            match install::remove(s.host.as_ref()) {
                Ok(()) => {
                    let why = because(s, flags.beszel_remove.as_ref().map(|_| "--beszel-remove all"));
                    s.changed(
                        Change::new(Place::Server, format!("Beszel's hub in {}", install::DIR), why)
                            .before(format!("the container {container}, with everything it recorded"))
                            .undo("none for what it recorded; `moi init beszel` installs a new, empty hub"),
                    );
                    // a probe of what moi removed would fail from now on
                    crate::fit::forget_probes(s, &container);
                }
                Err(why) => {
                    s.tell(&why);
                    s.leave_open(format!(
                        "Beszel's hub is still there ({why}): `moi init beszel --no-beszel --beszel-remove all`"
                    ));
                }
            }
        } else {
            s.tell(&format!("Beszel's hub stays, with what it recorded ({}): it is yours from now on.", install::DIR));
        }
    }
    s.set("beszel", "enabled", "false")?;
    let why = because(s, flags.no_beszel.then_some("--no-beszel"));
    s.changed(
        Change::new(Place::Server, format!("beszel.enabled in {}", s.paths.config.display()), why)
            .before("on")
            .after("off: moi runs no agent and no relay for Beszel")
            .undo("`moi init beszel`"),
    );
    db.set_setting(BESZEL, DECLINED);
    db.unset_setting(OUTSIDE);
    Ok(())
}
