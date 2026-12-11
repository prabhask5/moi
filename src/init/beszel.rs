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
    /// Install a hub of moi's own where the one that runs shares no folder with this server
    #[arg(long)]
    pub beszel_own_hub: bool,
    /// Reach Beszel from outside under this public name, for you alone (a route of moi's; `none`: only at home)
    #[arg(long, value_name = "NAME")]
    pub beszel_name: Option<String>,
    /// When turning Beszel off: `systems` removes this server and the devbox from the hub with their history, `all` the hub moi installed too
    #[arg(long, value_name = "WHAT", value_parser = ["systems", "all"])]
    pub beszel_remove: Option<String>,
}

/// What the owner decided that no key of `moi.toml` holds (the `settings` table).
const BESZEL: &str = "init.beszel";
/// `declined`, or the public name.
const OUTSIDE: &str = "init.beszel_outside";
const DECLINED: &str = "declined";

const QUESTION: &str =
    "Would you like Beszel, which shows this server's processor, memory, disks and containers over time?";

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
            standing.missing.push("whether Beszel shows this server over time".to_string());
        }
        return standing;
    }
    let container = config.beszel.container.clone().unwrap_or_default();
    match &config.beszel.email {
        Some(email) if config.beszel.password.is_some() => {
            standing.set.push(format!("Beszel's hub in the container {container}, signed in as {email}"));
        }
        _ => {
            standing.set.push(format!("Beszel's hub in the container {container}"));
            standing.missing.push("no login in Beszel's hub: moi cannot add this server to it".to_string());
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
        let off = flags.no_beszel
            || (s.change && typing(s) && !flags.beszel && s.yes_no("Beszel is on. Keep it?", true) == Some(false));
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
    let usable = hubs.iter().find(|hub| hub.sockets.is_some()).or(hubs.first()).cloned();
    let how = match &usable {
        Some(hub) if hub.sockets.is_some() => format!(
            "A hub runs here (the container {}): moi uses it where it is, adds this server to it, and runs Beszel's agent on this server.",
            hub.container
        ),
        Some(hub) => {
            format!("A hub runs here (the container {}); moi says next what it takes to use it.", hub.container)
        }
        None => format!(
            "moi installs its hub ({}:{}, in {}) and runs Beszel's agent on this server.",
            install::IMAGE,
            install::VERSION,
            install::DIR
        ),
    };
    let wanted = if flags.beszel { Some(true) } else { s.yes_no(&format!("{QUESTION}\n{how}\nSet it up?"), false) };
    match wanted {
        Some(true) => {}
        Some(false) => {
            decide(s, BESZEL, DECLINED);
            return Ok(false);
        }
        None => {
            s.leave_open("whether Beszel shows this server over time: `moi init beszel` at a terminal asks");
            return Ok(false);
        }
    }
    let container = match usable {
        Some(hub) if hub.sockets.is_some() => {
            if !hub.running {
                s.say(&format!("The hub in the container {} does not run: moi installs no second one.", hub.container));
                s.leave_open(format!(
                    "Beszel's hub in the container {} does not run: start it, then `moi init beszel`",
                    hub.container
                ));
                return Ok(false);
            }
            decide(s, BESZEL, "used");
            hub.container
        }
        Some(hub) => {
            s.say(&format!(
                "The hub in the container {} shares no folder with this server (a volume at {}, as in Beszel's own example), and through such a folder is how it reaches an agent that has no port. To give it one, moi would have to edit its compose file, which moi never does.",
                hub.container,
                install::SOCKETS
            ));
            let own = if flags.beszel_own_hub {
                Some(true)
            } else {
                s.yes_no("Install a hub of moi's own beside it instead?", false)
            };
            if own != Some(true) {
                s.leave_open(format!(
                    "Beszel: give the hub in the container {} the volume `./beszel_socket:{}` and start it again, or take a hub of moi's own (`--beszel-own-hub`); then `moi init beszel`",
                    hub.container,
                    install::SOCKETS
                ));
                return Ok(false);
            }
            // moi did not make the old one: only its owner, at a terminal, says that it goes
            let question = format!(
                "Remove the old hub's container {}? Its data directory stays where it is; what it recorded is not moved into the new hub.",
                hub.container
            );
            if s.removal(&question, false) == Some(true) {
                let gone = docker.stop(&hub.container).and_then(|()| docker.remove_container(&hub.container));
                match gone {
                    Ok(()) => s.say(&format!("removed the container {}", hub.container)),
                    Err(e) => s.say(&format!("the container {} could not be removed ({e}): it stays", hub.container)),
                }
            } else {
                s.say(&format!("The hub in the container {} stays as it is.", hub.container));
            }
            match installed(s, &docker, network.as_deref())? {
                Some(container) => container,
                None => return Ok(false),
            }
        }
        None => match installed(s, &docker, network.as_deref())? {
            Some(container) => container,
            None => return Ok(false),
        },
    };
    s.set("beszel", "container", &quoted(&container))?;
    s.set("beszel", "enabled", "true")?;
    Ok(true)
}

/// moi's own hub, installed: its container's name, or `None` with the reason left open.
fn installed(s: &mut Session<'_>, docker: &Docker, network: Option<&str>) -> Result<Option<String>, Error> {
    let Some(network) = network else {
        s.leave_open(
            "Beszel's hub is installed on the shared network, which `moi init` asks for first: then `moi init beszel`",
        );
        return Ok(None);
    };
    let container = install::free_name(docker);
    let task = crate::ui::current()
        .task("installing Beszel's hub")
        .explain("its image is downloaded and its container started")
        .expect(Duration::from_secs(40));
    let done = install::install(s.host, docker, network, container);
    task.end(done.is_ok(), done.as_ref().err().map(String::as_str).unwrap_or_default());
    if let Err(why) = done {
        s.say(&why);
        s.leave_open(format!("Beszel: {why}"));
        return Ok(None);
    }
    decide(s, BESZEL, "installed");
    s.say(&format!("installed Beszel's hub {} in {}", install::VERSION, install::DIR));
    // the hub's key and what it recorded are this server's now
    let loaded = s.loaded()?;
    let backup = &loaded.config.backup;
    if backup.enabled && !backup.paths.iter().any(|path| crate::backup::under(install::DIR, path)) {
        let host = Arc::clone(s.host);
        super::edit::apply(host.as_ref(), s.paths, |text| {
            super::edit::append(text, "backup", "paths", &quoted(install::DIR))
        })?;
        s.say(&format!("{} is backed up with the rest every night", install::DIR));
    }
    Ok(Some(container.to_string()))
}

/// An email address, from the flag or asked for; it has no default.
fn email(s: &mut Session<'_>, prompt: &str) -> Option<String> {
    let given = match s.flags.beszel_flags.beszel_email.clone() {
        Some(given) => Some(given),
        None => match s.ask(prompt) {
            Reply::Said(answer) => Some(answer),
            Reply::Default | Reply::Nobody => None,
        },
    };
    given.map(|address| address.trim().to_string()).filter(|address| address.contains('@') && !address.contains(' '))
}

fn keep_login(s: &mut Session<'_>, email: &str, password: &str) -> Result<(), Error> {
    crate::secret::set(s.host.as_ref(), s.paths, beszel::SECRET, password)?;
    s.set("beszel", "email", &quoted(email))?;
    s.set("beszel", "password", &quoted(&format!("secret:{}", beszel::SECRET)))
}

/// Step two: a login. A new hub gets its first user here, through the call its own first page makes,
/// with a password moi makes; a hub that has users is asked for the owner's. `false`: no login.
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
    match hub::first_run(s.host, &url) {
        Ok(true) => {
            let prompt = "Beszel's hub is new and needs its first user. moi makes the password. Your email address, which is the login: ";
            let Some(address) = email(s, prompt) else {
                s.leave_open("Beszel's hub has no user yet: `sudo moi init beszel` on this server, at a terminal, asks for your email address and makes it (a script gives it with --beszel-email)");
                return Ok(false);
            };
            let password = crate::monitors::alerts::password(s.host.as_ref()).map_err(Error::Usage)?;
            if let Err(why) = hub::create_user(s.host, &url, &address, &password) {
                s.say(&format!("Beszel's hub did not make the user ({why})."));
                s.leave_open("Beszel's hub has no user yet: `moi init beszel`");
                return Ok(false);
            }
            keep_login(s, &address, &password)?;
            s.say(&format!(
                "Beszel's login is {address}. Its password, shown this once (it is kept in {} as {}):\n  {password}",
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
    let has = config.beszel.email.clone().zip(config.beszel.password.clone());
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
    if let Some(why) = &refused {
        s.say(&format!("Beszel's hub does not take the login moi has ({why})."));
    }
    // a password has no default: `--yes` gives one only with the file that holds it
    let file = s.flags.beszel_flags.beszel_password_file.clone();
    if file.is_none() && !typing(s) {
        s.leave_open(match refused {
            Some(_) => "Beszel's hub does not take the login moi has: `moi init beszel` at a terminal asks for the new one",
            None => "no login in Beszel's hub: `moi init beszel` at a terminal asks for it (or `--beszel-email` with `--beszel-password-file`)",
        });
        return Ok(false);
    }
    let prompt = "The hub has users already: moi signs in as one of them, to add this server. The email address of your login in Beszel: ";
    let Some(address) = email(s, prompt).or_else(|| has.as_ref().filter(|_| file.is_some()).map(|(a, _)| a.clone()))
    else {
        s.leave_open("no login in Beszel's hub: `moi init beszel`");
        return Ok(false);
    };
    let password = match &file {
        Some(file) => {
            let text =
                s.host.read_to_string(file).map_err(|e| Error::host(format!("cannot read {}", file.display()), e))?;
            Some(text.trim().to_string()).filter(|text| !text.is_empty())
        }
        None => crate::secret::ask(s.host.as_ref(), "Its password (not shown as you type; kept in secrets.toml): "),
    };
    let Some(password) = password else {
        s.leave_open("no login in Beszel's hub: `moi init beszel`");
        return Ok(false);
    };
    // tried before it is kept
    match Hub::open(s.host, &url, &address, &password) {
        Ok(_) => {
            keep_login(s, &address, &password)?;
            s.say("Beszel's login kept: the address in moi.toml, the password in secrets.toml");
            Ok(true)
        }
        Err(why) => {
            s.say(&format!("That login does not work ({why}): nothing was kept."));
            s.leave_open("no login in Beszel's hub: `moi init beszel`");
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
    let mut kept = look(s)?;
    if let Some(pool) = pools(s.host.as_ref()) {
        s.say(&format!(
            "Beszel's agent asks about {pool} every minute (ZFS: `zpool list`, and `zfs list` every five minutes; btrfs: its own questions to the kernel). The kernel answers them from memory while the pool is in use; whether disks that are spun down stay asleep was not proven. If they should sleep, look at them after a day (`moi` shows a disk that is asleep)."
        ));
    }
    // both orders work: a devbox that was there first gets its agent now
    let needs_up = |kept: &beszel::Kept| kept.standing.waiting.iter().any(|(_, command)| command == "moi devbox up");
    if needs_up(&kept) && kept.standing.problem().is_none() && s.answered() {
        s.say("The devbox gets Beszel's agent now, with the hub's key (`moi devbox up`). This wakes the VM.");
        let yes = !typing(s);
        match crate::cli::devbox_up(s.host, s.paths, yes, s.out) {
            Ok(()) => kept = look(s)?,
            Err(e) => s.say(&format!("`moi devbox up` did not go through ({e}): the devbox is not in Beszel yet.")),
        }
    }
    if let Some(problem) = kept.standing.problem() {
        s.say(&format!("Beszel is not whole yet: {problem}."));
        s.leave_open(format!("Beszel: {problem}: `moi init beszel` goes on from here"));
    }
    for (what, command) in &kept.standing.waiting {
        if command == beszel::INIT {
            s.say(&format!("{what} `{command}`."));
        }
        s.leave_open(format!("{what} `{command}`"));
    }
    if kept.standing.problem().is_none() && kept.standing.waiting.is_empty() {
        s.say(&format!("Beszel shows this server now ({}).", kept.standing.parts()));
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
            s.say(&format!(
                "{name} was not made: a public name takes a public domain (`sudo moi init domain` on this server)."
            ));
        }
        return Ok(());
    };
    let name = match flags.beszel_name.as_deref() {
        Some("none") => None,
        Some(name) => Some(name.to_string()),
        None => {
            let question = "Also reach it from outside your home? Under a public name, behind Cloudflare's sign-in, for you alone.";
            match s.yes_no(question, false) {
                None => {
                    s.leave_open("whether Beszel is reached from outside your home: `moi init beszel`");
                    return Ok(());
                }
                Some(false) => None,
                Some(true) => {
                    let proposed = format!("metrics.{domain}");
                    match s.ask(&format!("The name [{proposed}]: ")) {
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

/// The public name: a route of moi's like any other (ARCHITECTURE.md § Routes), for the owner alone.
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
            s.say(&format!("https://{name} is Beszel, for you alone (`moi route test {name}`)."));
        }
        Err(why) => {
            let why = loaded.masker.mask(&why);
            s.say(&format!("{name} has no route yet: {why}"));
            s.leave_open(format!(
                "Beszel's public name: `moi route add {container} --name {name} --who me --health /api/health`"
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
            s.say(&format!("{name} is gone: Beszel is no longer reached under it."));
        }
        Err(why) => {
            let why = loaded.masker.mask(&why);
            s.say(&format!("{name} is still there ({why})."));
            s.leave_open(format!("Beszel's old public name: `moi route remove {name}`"));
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
    let systems =
        match flags.beszel_remove.as_deref() {
            Some(_) => true,
            None => s.removal(
                "Remove this server and the devbox from the hub? Everything the hub recorded of them goes with them.",
                false,
            ) == Some(true),
        };
    let done = beszel::off(s.host, config, &db, systems).or_else(|why| {
        s.say(&format!("{why}: the systems stay in the hub."));
        beszel::off(s.host, config, &db, false)
    });
    match done {
        Ok(lines) => {
            for line in lines {
                s.say(&line);
            }
        }
        Err(why) => {
            s.say(&why);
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
                let question =
                    format!("moi installed this hub ({}). Remove it too, with everything it recorded?", install::DIR);
                s.removal(&question, false) == Some(true)
            }
        };
        if hub {
            match install::remove(s.host.as_ref()) {
                Ok(()) => s.say(&format!("removed Beszel's hub and {}", install::DIR)),
                Err(why) => {
                    s.say(&why);
                    s.leave_open(format!("Beszel's hub is still there ({why})"));
                }
            }
        } else {
            s.say(&format!("Beszel's hub stays, with what it recorded ({}): it is yours from now on.", install::DIR));
        }
    }
    s.set("beszel", "enabled", "false")?;
    db.set_setting(BESZEL, DECLINED);
    db.unset_setting(OUTSIDE);
    s.say("Beszel is off: moi runs no agent and no relay for it any more.");
    Ok(())
}
