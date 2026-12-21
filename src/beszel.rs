//! Beszel: the server's processor, memory, disks and containers over time, and the devbox's beside
//! them (ARCHITECTURE.md § Beszel). A hub that runs is used where it is; where none runs moi installs
//! its own. moi's part is the agent on the server, the relay to the devbox's agent, and the two
//! systems in the hub, which it knows by their sockets.
//!
//! [`keep`] is the whole of it: `moi init`, `moi devbox up` and the daemon's job `metrics` all call
//! it, and what it found is what the screen and `moi status` show.

pub mod agent;
pub mod hub;
pub mod install;
pub mod relay;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::docker::Docker;
use crate::host::{self, Host};
use crate::state::db::Db;
use crate::talk::{Change, Place, changed};
use hub::{Hub, Trouble};

/// How often the daemon looks: the hub asks its agents once a minute, so a devbox that fell asleep
/// is paused before the hub has called it down twice.
pub const EVERY: Duration = Duration::from_secs(60);
/// The secret the password of moi's login is kept as.
pub const SECRET: &str = "beszel_password";
/// What `moi init` says where the daemon's look ends up, and the screen after it.
pub const INIT: &str = "moi init beszel";

/// What the last look found (the `settings` table).
const STANDING: &str = "beszel.standing";
/// The devbox's system, by the hub's id, while moi is the one who paused it.
const PAUSED: &str = "beszel.paused";
/// The hub's public key as moi last saw it: a hub that comes back from a backup without its key file
/// makes a new one, and this is how moi notices.
const KEY: &str = "beszel.key";
/// When moi first saw the devbox asleep, in Unix seconds: the time its journal line gives.
const ASLEEP: &str = "beszel.asleep";
/// [`ASLEEP`] when moi had no record of the VM before it found it asleep: when it fell asleep is not
/// known.
const FOUND: &str = "found:";
/// [`ASLEEP`] when a look saw the VM awake.
const AWAKE: &str = "awake";
/// What moi was last told, where it neither paused nor resumed: said once for each change.
const SAID: &str = "beszel.said";

/// How the parts stand: `None` is "works".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Standing {
    pub at: i64,
    pub hub: Option<String>,
    pub agent: Option<String>,
    pub relay: Option<String>,
    /// There is a devbox, so the relay is one of the parts.
    pub devbox: bool,
    /// The devbox sleeps and its system is paused: not a problem.
    pub asleep: bool,
    /// Since when the devbox sleeps, as moi first saw it (Unix seconds).
    pub since: Option<i64>,
    /// What is wrong with this server's system in the hub: no reading, and the agent's own words.
    pub server: Option<String>,
    /// What is wrong with the devbox's system in the hub: down while the VM sleeps, paused while it
    /// is awake.
    pub vm: Option<String>,
    /// What is the owner's to do: the words, and the command.
    pub waiting: Vec<(String, String)>,
}

impl Standing {
    /// The first thing that does not work, with the part's name.
    pub fn problem(&self) -> Option<String> {
        self.hub
            .as_ref()
            .map(|why| format!("the hub: {why}"))
            .or_else(|| self.agent.as_ref().map(|why| format!("the agent: {why}")))
            .or_else(|| self.server.as_ref().map(|why| format!("this server's system: {why}")))
            .or_else(|| self.relay.as_ref().map(|why| format!("the relay to the devbox: {why}")))
            .or_else(|| self.vm.as_ref().map(|why| format!("the devbox's system: {why}")))
    }

    /// What the `services` check says of moi's systems in the hub, from this look when it is at most
    /// [`READING`] seconds old at `now`: each as `(name, reason)`, with reasons that stay the same from
    /// one minute to the next, so that Uptime Kuma tells once.
    pub fn unread(&self, server: &str, now: i64) -> Vec<(String, String)> {
        if now - self.at > READING {
            return Vec::new();
        }
        let short = |why: &str| {
            let first = why.split(':').next().unwrap_or(why);
            if first.contains("no reading") { "no reading in Beszel".to_string() } else { first.to_string() }
        };
        let mut out = Vec::new();
        if let Some(why) = &self.server {
            out.push((format!("{server} in Beszel"), short(why)));
        }
        if let Some(why) = &self.vm {
            out.push(("the devbox in Beszel".to_string(), short(why)));
        }
        out
    }

    /// What works, in words for the screen.
    pub fn parts(&self) -> String {
        match (self.devbox, self.asleep) {
            (false, _) => "hub and agent".to_string(),
            (true, false) => "hub, agent and relay".to_string(),
            (true, true) => "hub, agent and relay; devbox: asleep, paused in Beszel".to_string(),
        }
    }
}

/// What the last look found, for the screen and `moi status`: nothing is asked again.
pub fn standing(db: &Db) -> Option<Standing> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}

/// A look, and what it did. What it changed is recorded (`crate::talk`) as it happens, by whichever
/// command or job looked; `done` is what is left to say besides.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Kept {
    pub standing: Standing,
    pub done: Vec<String>,
    /// The hub has another key than the one moi saw before: its key file did not come back.
    pub new_key: bool,
}

/// The path the hub reaches one of moi's sockets at.
fn seen_by_hub(socket: &str) -> String {
    format!("{}/moi/{socket}", install::SOCKETS)
}

/// The hub of the configuration, and a session with it.
pub struct Open {
    pub found: install::Found,
    pub hub: Hub,
    pub info: hub::Info,
}

impl std::fmt::Debug for Open {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Open").field("found", &self.found).finish_non_exhaustive()
    }
}

/// Where the hub is, as Docker says, or what is wrong with it.
///
/// # Errors
/// In words that go after "the hub: ".
pub fn place(host: &Arc<dyn Host>, config: &Config) -> Result<install::Found, String> {
    let container = config.beszel.container.as_deref().ok_or("no container is named for it")?;
    let docker = Docker::new(Arc::clone(host));
    let found = install::named(&docker, container, config.network.shared.as_deref())
        .ok_or_else(|| format!("the container {container} is not there"))?;
    if !found.running {
        return Err(format!("the container {container} does not run"));
    }
    if found.url.is_none() {
        return Err(format!("the container {container} has no address"));
    }
    Ok(found)
}

/// moi's login to the hub: `[beszel] email` and `password` (docs/sources.md).
pub fn login(config: &Config) -> Option<(String, crate::config::Secret)> {
    email(config).zip(config.beszel.password.clone())
}

/// The address moi signs in to the hub with, whether or not its password is set.
pub fn email(config: &Config) -> Option<String> {
    config.beszel.email.clone()
}

/// The hub, signed in.
///
/// # Errors
/// [`Trouble::Refused`] when the hub answers and does not take moi's login (or moi has none).
pub fn open(host: &Arc<dyn Host>, config: &Config) -> Result<Open, Trouble> {
    let found = place(host, config).map_err(Trouble::Other)?;
    let url = found.url.clone().unwrap_or_default();
    let Some((email, password)) = login(config) else {
        return Err(Trouble::Refused("moi has no login for it".to_string()));
    };
    let (hub, info) = Hub::open(host, &url, &email, password.expose())?;
    Ok(Open { found, hub, info })
}

/// The hub's public key, for `moi devbox up`.
///
/// # Errors
/// Why the hub could not be asked.
pub fn hub_key(host: &Arc<dyn Host>, config: &Config) -> Result<String, String> {
    open(host, config).map(|open| open.info.key).map_err(|e| e.to_string())
}

/// What devbox's own configuration says of the VM: its name, its address, and the hub's key its
/// agent lets in.
fn devbox(host: &dyn Host, config: &Config) -> Option<(String, String, Option<String>)> {
    let found = crate::devbox::host_config(host, config)?;
    let text = |value: Option<&toml::Value>| value.and_then(toml::Value::as_str).map(str::to_string);
    Some((
        text(found.get("instance")).unwrap_or_else(|| "devbox".to_string()),
        text(found.get("vm").and_then(|vm| vm.get("address"))).unwrap_or_default(),
        text(found.get("metrics").and_then(|metrics| metrics.get("key"))),
    ))
}

/// Whether the hub's data directory holds a `config.yml`: with one, Beszel deletes every system the
/// file does not list, history included, each time the hub starts.
pub fn lists_systems(host: &dyn Host, found: &install::Found) -> Option<PathBuf> {
    found.data.as_ref().map(|data| data.join("config.yml")).filter(|file| host.exists(file))
}

fn config_yml_waits(file: &Path) -> (String, String) {
    (
        format!(
            "{} makes Beszel delete every system it does not list, with its history, at each start: moi adds no system until you removed it, then",
            file.display()
        ),
        INIT.to_string(),
    )
}

/// Look at everything and put right what is moi's: the agent with the hub's key, the relay, the
/// server's and the devbox's system, and the devbox's system paused while the VM sleeps. Never fails:
/// what does not work is in the standing, which is stored for the screen.
pub fn keep(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Kept {
    let mut kept = Kept::default();
    look(host, config, db, &mut kept);
    kept.standing.at = host::unix_seconds(host.now());
    if let Ok(text) = serde_json::to_string(&kept.standing) {
        db.set_setting(STANDING, &text);
    }
    kept
}

fn look(host: &Arc<dyn Host>, config: &Config, db: &Db, kept: &mut Kept) {
    let h = host.as_ref();
    let devbox = devbox(h, config);
    kept.standing.devbox = devbox.is_some();
    // the agent on moi's release first: an update never waits for the hub (H)
    if agent::there(h)
        && let Err(why) = agent::keep_release(host)
    {
        kept.standing.agent = Some(format!("{} is not on moi's release of it: {why}", agent::SERVICE));
    }
    // whatever else is wrong, the services say for themselves whether they run
    let services = |standing: &mut Standing| {
        if !agent::running(h) {
            standing.agent.get_or_insert_with(|| format!("{} does not run", agent::SERVICE));
        }
        if standing.devbox && !relay::listening(h) {
            standing.relay.get_or_insert_with(|| format!("{} does not listen", relay::SOCKET_UNIT));
        }
    };
    // moi's own hub answers on a port of the server itself: one installed before it did gets it now
    let docker = Docker::new(Arc::clone(host));
    let network = config.network.shared.as_deref();
    if let Some(hub) = config.beszel.container.as_deref().and_then(|c| install::named(&docker, c, network)) {
        match install::publish(host, &docker, db, &hub, network) {
            Ok(Some(port)) => changed(h, hub_published(&hub.container, port)),
            Ok(None) => {}
            Err(why) => {
                kept.standing.hub = Some(format!("moi could not give it its port on this server: {why}"));
                services(&mut kept.standing);
                return;
            }
        }
    }
    let open = match open(host, config) {
        Ok(open) => open,
        Err(Trouble::Refused(why)) => {
            kept.standing.waiting.push((
                format!("Beszel's hub does not take moi's login ({why}): give the new one with"),
                INIT.to_string(),
            ));
            services(&mut kept.standing);
            return;
        }
        Err(Trouble::Other(why)) => {
            kept.standing.hub = Some(why);
            services(&mut kept.standing);
            return;
        }
    };
    let key = open.info.key.clone();
    let before = db.setting(KEY);
    if before.as_deref() != Some(key.as_str()) {
        db.set_setting(KEY, &key);
        if before.is_some() {
            kept.new_key = true;
            kept.done.push(
                "Beszel's hub has another key than before (its key file was made again): the agent on this server gets the new one now"
                    .to_string(),
            );
        }
    }
    let Some(shared) = open.found.sockets.clone() else {
        kept.standing.hub =
            Some(format!("it shares no folder with this server any more (a volume at {})", install::SOCKETS));
        services(&mut kept.standing);
        return;
    };
    let blocked = lists_systems(h, &open.found);
    if let Some(file) = &blocked {
        kept.standing.waiting.push(config_yml_waits(file));
    }
    let systems = match open.hub.systems() {
        Ok(systems) => systems,
        Err(why) => {
            kept.standing.hub = Some(why);
            services(&mut kept.standing);
            return;
        }
    };
    let (server, vm) = (seen_by_hub(agent::SOCKET), seen_by_hub(relay::SOCKET));
    let mut own = systems.iter().find(|system| system.host == server).map(|system| system.id.clone());
    if blocked.is_none() && own.is_none() {
        match open.hub.add(&config.server.name, &server) {
            Ok(id) => {
                changed(h, system_added(&config.server.name, &server, "Beszel is on, and shows this server"));
                own = Some(id);
            }
            Err(why) => kept.standing.hub = Some(why),
        }
    }
    // the agent dials the hub with its system's token; without one it only answers on the socket
    let hub_url = open.found.url.clone().unwrap_or_default();
    let token = own.as_deref().and_then(|id| {
        let new = h.random_bytes(16).ok()?.iter().map(|b| format!("{b:02x}")).collect::<String>();
        match open.hub.token(id, &new) {
            Ok(token) => {
                // the hub takes the token only from the machine it first came from: after this server
                // was rebuilt elsewhere, its agent is another machine and is refused until it is forgotten
                if !token.fingerprint.is_empty() && agent::fingerprint(h).as_deref() != Some(token.fingerprint.as_str()) {
                    match open.hub.forget_fingerprint(&token.id) {
                        Ok(()) => changed(
                            h,
                            Change::new(
                                Place::Beszel,
                                format!("the fingerprint of system {}", config.server.name),
                                "the agent on this machine is not the one the hub took the token from: this server was rebuilt, or its agent made a new one",
                            )
                            .before("another machine's")
                            .after("none: the next agent that dials with the token is taken, and its fingerprint kept")
                            .undo("none needed: the hub keeps the agent's fingerprint at its first call"),
                        ),
                        Err(why) => kept.standing.hub = Some(format!("it refuses this server's agent as another machine, and would not forget the old one: {why}")),
                    }
                }
                Some(token.token)
            }
            Err(why) => {
                kept.standing.hub = Some(format!("it gives no token for this server's agent to dial it with: {why}"));
                None
            }
        }
    });
    // a hub that gives no token this once (it answers, but not this) is no reason to stop dialing it:
    // the token the agent has is kept, and the unit with it (6W of QA pass 6: a look right after a
    // boot must not write the service one way and the next look the other)
    let token = token.or_else(|| {
        h.read_to_string(Path::new(agent::TOKEN)).ok().map(|kept| kept.trim().to_string()).filter(|t| !t.is_empty())
    });
    // a hub of the owner's that publishes no port, kept as it is after the question: its address is
    // another after every boot, so the agent is not told to dial it and answers on its socket only
    let dialed = open.found.ours || open.found.published || !crate::fit::declined(db, "beszel", &open.found.container);
    let dial = token.as_deref().filter(|_| dialed && !hub_url.is_empty()).map(|token| (hub_url.as_str(), token));
    match agent::up(host, &shared, &key, dial) {
        Ok(done) => kept.done.extend(done),
        Err(why) => kept.standing.agent = Some(why),
    }
    let now = host::unix_seconds(h.now());
    if let Some(why) = systems.iter().find(|system| system.host == server).and_then(|system| unread(system, now)) {
        kept.standing.server = Some(match agent::last_error(h) {
            Some(said) => format!("{why}; {said}"),
            None => why,
        });
    }
    let theirs = systems.iter().find(|system| system.host == vm);
    match devbox {
        Some((name, address, vm_key)) => {
            match relay::up(h, &agent::socket_dir(&shared).join(relay::SOCKET), &address) {
                Ok(done) => kept.done.extend(done),
                Err(why) => kept.standing.relay = Some(why),
            }
            let fits = match vm_key.as_deref().map(str::trim) {
                Some(theirs) if theirs == key => true,
                Some(_) => {
                    kept.standing.waiting.push((
                        "the devbox's metrics agent lets in an old key of the hub: give it the new one with"
                            .to_string(),
                        "moi devbox up".to_string(),
                    ));
                    false
                }
                None => {
                    kept.standing.waiting.push((
                        "the devbox has no metrics agent yet: it gets one with".to_string(),
                        "moi devbox up".to_string(),
                    ));
                    false
                }
            };
            match theirs {
                Some(system) => {
                    sleep_or_wake(host, config, db, &open.hub, system, kept);
                    if kept.standing.vm.is_none() && !kept.standing.asleep {
                        kept.standing.vm = unread(system, now);
                    }
                }
                None if fits && blocked.is_none() => match open.hub.add(&name, &vm) {
                    Ok(_) => changed(
                        h,
                        system_added(&name, &vm, "there is a devbox, and Beszel shows it beside this server"),
                    ),
                    Err(why) => kept.standing.hub = Some(why),
                },
                None => {}
            }
        }
        // the devbox is gone from this server: what moi made for it goes too
        None if !h.exists(Path::new(crate::devbox::CONFIG)) => {
            if relay::there(h) {
                match relay::down(h) {
                    Ok(()) => changed(h, relay_removed("there is no devbox on this server any more")),
                    Err(why) => kept.standing.relay = Some(why),
                }
            }
            if let Some(system) = theirs {
                match open.hub.remove(&system.id) {
                    Ok(()) => changed(
                        h,
                        system_removed(&system.name, "there is no devbox on this server any more")
                            .undo("none needed: `moi devbox up` adds it again when there is a devbox"),
                    ),
                    Err(why) => kept.standing.hub = Some(why),
                }
                db.unset_setting(PAUSED);
            }
        }
        // devbox is there and switched off in moi.toml: nothing of it is touched
        None => {}
    }
    services(&mut kept.standing);
}

/// Asleep is not down: while the VM sleeps its system is `paused`, so the hub neither asks it nor
/// calls it down; once it is awake the system is `pending`, which is how the hub dials again. Only
/// what moi paused is resumed: a system its owner paused stays paused, and is said while the VM is
/// awake. Whether the VM sleeps is devbox's own word ([`crate::devbox::sleeps`], the call `devbox
/// status` makes), whatever the gateway calls it; each pause and resume is said in the journal, and
/// when moi pauses nothing because of another answer, that answer is said once for each change.
fn sleep_or_wake(host: &Arc<dyn Host>, config: &Config, db: &Db, hub: &Hub, system: &hub::System, kept: &mut Kept) {
    let h = host.as_ref();
    let ours = db.setting(PAUSED).as_deref() == Some(system.id.as_str());
    let now = host::unix_seconds(h.now());
    let vm = crate::devbox::sleeps(host, config)
        .unwrap_or_else(|| crate::devbox::Vm::Other(format!("{} does not read", crate::devbox::CONFIG)));
    match vm {
        crate::devbox::Vm::Asleep { .. } => {
            db.unset_setting(SAID);
            // when it fell asleep is known only after a look that saw it awake; without that record,
            // moi knows only when it found it asleep (sweep 5 of QA pass 5)
            let record = db.setting(ASLEEP);
            let (since, known) = match record.as_deref().map(|at| (at.strip_prefix(FOUND), at)) {
                Some((Some(found), _)) => (found.parse::<i64>().unwrap_or(now), false),
                Some((None, at)) if at.parse::<i64>().is_ok() => (at.parse::<i64>().unwrap_or(now), true),
                Some((None, _)) => {
                    db.set_setting(ASLEEP, &now.to_string());
                    (now, true)
                }
                None => {
                    db.set_setting(ASLEEP, &format!("{FOUND}{now}"));
                    (now, false)
                }
            };
            let at = crate::monitors::clock(&crate::daemon::zone::load(h), since);
            let clock =
                if known { format!("since {at}") } else { format!("found asleep at {at}, when before is not known") };
            kept.standing.since = known.then_some(since);
            if system.status == "paused" {
                kept.standing.asleep = true;
                return;
            }
            match hub.set_status(&system.id, "paused") {
                Ok(()) => {
                    db.set_setting(PAUSED, &system.id);
                    kept.standing.asleep = true;
                    kept.done.push(format!("the devbox sleeps ({clock}): its system paused in the hub"));
                    changed(
                        h,
                        Change::new(
                            Place::Beszel,
                            format!("system {}", system.name),
                            format!("the devbox sleeps ({clock}), and the hub would call it down while it does"),
                        )
                        .before(format!("{}: the hub asks it every minute", system.status))
                        .after("paused: the hub does not ask it")
                        .undo("none needed: moi resumes it when the devbox wakes"),
                    );
                }
                Err(why) => {
                    kept.standing.vm = Some(format!(
                        "{} while the devbox sleeps, not paused: the hub refused the pause ({why})",
                        system.status
                    ));
                }
            }
        }
        crate::devbox::Vm::Awake => {
            // seen awake: the next look that finds it asleep knows it fell asleep since
            db.set_setting(ASLEEP, AWAKE);
            db.unset_setting(SAID);
            match (system.status.as_str(), ours) {
                ("paused", true) => match hub.set_status(&system.id, "pending") {
                    Ok(()) => {
                        db.unset_setting(PAUSED);
                        kept.done.push("the devbox is awake: its system resumed in the hub".to_string());
                        changed(
                            h,
                            Change::new(
                                Place::Beszel,
                                format!("system {}", system.name),
                                "the devbox is awake again, and moi was the one who paused it",
                            )
                            .before("paused while the devbox slept")
                            .after("pending: the hub asks it again from its next round")
                            .undo("none needed: moi pauses it again when the devbox sleeps"),
                        );
                    }
                    Err(why) => {
                        kept.standing.vm =
                            Some(format!("paused while the devbox is awake: the hub refused to resume it ({why})"));
                    }
                },
                ("paused", false) => {
                    kept.standing.vm = Some(
                        "paused in Beszel while the devbox is awake: somebody paused it there, so moi leaves it; resume it in the hub"
                            .to_string(),
                    );
                }
                // somebody resumed it by hand
                (_, true) => db.unset_setting(PAUSED),
                _ => {}
            }
        }
        crate::devbox::Vm::Other(said) => {
            let gateway = crate::devbox::vm_now(host, config, db)
                .map_or("the gateway does not answer".to_string(), |(vm, phase)| {
                    format!("the gateway says vm {vm}, phase {phase}")
                });
            let word = format!("{said}; {gateway}");
            if db.setting(SAID).as_deref() != Some(word.as_str()) {
                db.set_setting(SAID, &word);
                kept.done.push(format!("the devbox's system is neither paused nor resumed: {word}"));
            }
            kept.standing.asleep = ours && system.status == "paused";
            if system.status == "down" {
                kept.standing.vm = Some(format!("down, and not paused, because devbox did not say it sleeps: {word}"));
            }
        }
    }
}

/// How long a system may go without a reading before it counts as not read: the hub asks every
/// minute, so three missed rounds.
pub const READING: i64 = 180;

/// What is wrong with one of moi's systems as the hub holds it: `None` while the hub has a reading
/// from it in the last [`READING`] seconds (or it was added, or paused, that recently). A system
/// whose time the hub does not give is judged by its status alone.
pub fn unread(system: &hub::System, now: i64) -> Option<String> {
    let age = system.updated.map(|at| now - at);
    let fresh = age.is_none_or(|age| age <= READING);
    let minutes = age.map(|age| age / 60).unwrap_or_default();
    match (system.status.as_str(), fresh) {
        ("up" | "pending", true) | ("paused", _) => None,
        ("up", false) => Some(format!("no reading: up in the hub, but nothing read for {minutes} minutes")),
        ("pending", false) => Some(format!("no reading: the hub has not reached it in {minutes} minutes")),
        ("down", _) => Some("no reading: down, the hub cannot reach it".to_string()),
        (other, _) => Some(format!("{other} in the hub")),
    }
}

/// What goes with the devbox, in words for before the question of `moi devbox down`: `None` when moi
/// has nothing of the devbox in Beszel.
pub fn with_devbox(host: &Arc<dyn Host>, config: &Config) -> Option<String> {
    if !config.beszel.enabled {
        return None;
    }
    let system = open(host, config)
        .ok()
        .and_then(|open| open.hub.systems().ok()?.into_iter().find(|system| system.host == seen_by_hub(relay::SOCKET)));
    match (system, relay::there(host.as_ref())) {
        (Some(system), _) => Some(format!(
            "the system {} in Beszel, with everything the hub recorded of the devbox (its metrics history), and the relay to its agent",
            system.name
        )),
        (None, true) => Some("the relay from Beszel's hub to the devbox's agent".to_string()),
        (None, false) => None,
    }
}

/// The devbox is gone: its relay and its system go, the system with its history. What it changes is
/// recorded (`crate::talk`); the lines it returns are what is left to say (none today).
///
/// # Errors
/// What could not be removed.
pub fn without_devbox(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Result<Vec<String>, String> {
    let done = Vec::new();
    let why = "the devbox is taken down (`moi devbox down`)";
    if relay::there(host.as_ref()) {
        relay::down(host.as_ref())?;
        changed(host.as_ref(), relay_removed(why));
    }
    if !config.beszel.enabled {
        return Ok(done);
    }
    let open = open(host, config).map_err(|why| {
        format!("the devbox's system is still in Beszel, because the hub could not be asked ({why}): `{INIT}`")
    })?;
    for system in open.hub.systems()?.into_iter().filter(|system| system.host == seen_by_hub(relay::SOCKET)) {
        open.hub.remove(&system.id)?;
        changed(
            host.as_ref(),
            system_removed(&system.name, why)
                .undo("none needed: `moi devbox up` adds it again; the history before is gone"),
        );
    }
    db.unset_setting(PAUSED);
    Ok(done)
}

/// Beszel turned off: the agent and the relay go; with `systems`, moi's systems go from the hub too,
/// with their history. The hub itself is [`install::remove`]'s. What it changes is recorded
/// (`crate::talk`); the lines it returns are what is left to say (none today).
///
/// # Errors
/// What could not be removed; what came before it is gone.
pub fn off(host: &Arc<dyn Host>, config: &Config, db: &Db, systems: bool) -> Result<Vec<String>, String> {
    let h = host.as_ref();
    let done = Vec::new();
    let why = "Beszel is turned off";
    let shared = place(host, config).ok().and_then(|found| found.sockets);
    if systems {
        let open = open(host, config).map_err(|why| format!("the hub could not be asked ({why})"))?;
        let mine = [seen_by_hub(agent::SOCKET), seen_by_hub(relay::SOCKET)];
        for system in open.hub.systems()?.into_iter().filter(|system| mine.contains(&system.host)) {
            open.hub.remove(&system.id)?;
            changed(h, system_removed(&system.name, "Beszel is turned off, and you said its systems go too"));
        }
    }
    if relay::there(h) {
        relay::down(h)?;
        changed(h, relay_removed(why));
    }
    if agent::there(h) {
        agent::down(h, shared.as_deref())?;
        changed(
            h,
            Change::new(Place::Server, format!("the service {} ({})", agent::SERVICE, agent::UNIT), why)
                .before(format!("Beszel's agent running as the user {}", agent::USER))
                .after("gone, with its program and its user")
                .undo("`moi init beszel` installs it again"),
        );
    }
    for key in [STANDING, PAUSED, KEY, ASLEEP, SAID] {
        db.unset_setting(key);
    }
    Ok(done)
}

/// moi's own hub got its port on the server itself.
fn hub_published(container: &str, port: u16) -> Change {
    Change::new(
        Place::Server,
        format!("Beszel's hub in {}", install::DIR),
        "the agent on this server dialed the hub at its container's address, which Docker gives anew at every start: after a boot the agent's service was written and restarted again. A port of the server itself is the same after every boot",
    )
    .before(format!("no port published: the container {container} was reached at its address on the Docker network"))
    .after(format!(
        "{}/compose.yaml publishes the hub's port as 127.0.0.1:{port}, which answers on this server only; the container {container} was made again from it, with what it recorded",
        install::DIR
    ))
    .undo("none needed: the port answers on this server only, and nothing else of the hub changed")
}

/// A system moi added to the hub, as a change.
fn system_added(name: &str, socket: &str, why: &str) -> Change {
    Change::new(Place::Beszel, format!("system {name}"), why)
        .before(format!("none: the hub had no system {name}"))
        .after(format!("in the hub, asked every minute through {socket}"))
        .undo("`moi init beszel --no-beszel --beszel-remove systems` removes it, with its history")
}

/// A system moi took out of the hub, as a change: its history goes with it.
fn system_removed(name: &str, why: &str) -> Change {
    Change::new(Place::Beszel, format!("system {name}"), why)
        .before("in the hub, with everything it recorded")
        .undo("`moi init beszel` adds it again; what it recorded before is gone")
}

/// The relay to the devbox's agent, removed, as a change.
fn relay_removed(why: &str) -> Change {
    Change::new(Place::Server, format!("the relay {}", relay::SOCKET_UNIT), why)
        .before("listening for the hub, and passing it on to the devbox's agent")
        .undo("none needed: `moi devbox up` makes it again")
}
