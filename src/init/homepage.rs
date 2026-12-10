//! The group "Homepage" of `moi init` (ARCHITECTURE.md § Homepage cards): whether the owner wants a
//! page that shows the apps. A Homepage that runs is used where it is; where none runs, moi's own is
//! installed; a no means moi reads and touches none. Turning it off asks about the cards moi wrote
//! and, where moi installed it, about Homepage itself.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use super::groups::{Reply, Session, Standing};
use crate::docker::Docker;
use crate::error::Error;
use crate::homepage::{self, Drive, First, Weather, cards, install};
use crate::net::Client;
use crate::routes;

/// What the command line says about Homepage.
#[derive(Debug, Clone, Default, clap::Args)]
#[group(id = "homepage_answers")]
pub struct Answers {
    /// Keep a card in Homepage for every app with a name at home; installs Homepage where none runs
    #[arg(long, conflicts_with = "no_homepage")]
    pub homepage: bool,
    /// No Homepage: moi installs none, adds no card and touches none that is there
    #[arg(long)]
    pub no_homepage: bool,
    /// The place for the weather on a new Homepage: a town's name, or `name,latitude,longitude`; `none`: no weather
    #[arg(long, value_name = "PLACE")]
    pub homepage_weather: Option<String>,
    /// With --no-homepage: what becomes of the cards moi wrote [default: remove]
    #[arg(long, value_name = "WHAT", value_parser = ["remove", "keep"])]
    pub homepage_cards: Option<String>,
    /// With --no-homepage: what becomes of a Homepage moi installed [default: keep]
    #[arg(long, value_name = "WHAT", value_parser = ["remove", "keep"])]
    pub homepage_install: Option<String>,
}

/// The setting of `moi.db` that says the question was answered: a no is not asked again.
pub const ASKED: &str = "homepage.asked";

/// The owner's answer so far: `None` before the question was ever answered.
pub fn answer(config: &crate::config::Config, db: &crate::state::db::Db) -> Option<bool> {
    if config.homepage.on() { Some(true) } else { db.setting(ASKED).map(|_| false) }
}

const QUESTION: &str = "Would you like Homepage, a page that shows your apps?";
const HOW: &str = "`moi init --homepage` says yes, `--no-homepage` no";

pub fn look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok((loaded, _, db)) = s.state() else { return standing };
    let flags = &s.flags.homepage_flags;
    match answer(&loaded.config, &db) {
        Some(true) => {
            let record = cards::Record::load(&db);
            match (&record.homepage, &record.problem) {
                (Some(container), None) => standing
                    .set
                    .push(format!("Homepage (the container {container}) shows {}", count(record.cards.len(), "app"))),
                (Some(container), Some(why)) => {
                    standing.set.push(format!("Homepage (the container {container})"));
                    standing.missing.push(format!("moi cannot write its cards into Homepage: {why}"));
                }
                (None, _) => standing.set.push("Homepage is wanted, and none runs at the moment".to_string()),
            }
            if flags.no_homepage {
                standing.missing.push("Homepage is to be switched off".to_string());
            }
        }
        Some(false) => {
            standing.set.push("no Homepage, as you chose".to_string());
            if flags.homepage {
                standing.missing.push("Homepage is to be switched on".to_string());
            }
        }
        None if s.found.docker => {
            standing.missing.push("whether you want Homepage, a page that shows your apps".to_string())
        }
        None => {}
    }
    standing
}

fn count(n: usize, what: &str) -> String {
    format!("{n} {what}{}", if n == 1 { "" } else { "s" })
}

pub fn ask(s: &mut Session<'_>) -> Result<(), Error> {
    let (loaded, _, db) = s.state()?;
    let was = answer(&loaded.config, &db);
    let flags = s.flags.homepage_flags.clone();
    let wanted = if flags.homepage {
        Some(true)
    } else if flags.no_homepage {
        Some(false)
    } else if was.is_none() || s.change {
        // no default that is right on any server: a dashboard is a matter of taste, and with a
        // Homepage that is there a yes means writing into a file of the owner's. `--yes` leaves it open
        s.removal(QUESTION, was.unwrap_or(true))
    } else {
        was
    };
    match wanted {
        None => {
            if was.is_none() {
                s.leave_open(format!("whether you want Homepage, a page that shows your apps: {HOW}"));
            }
            Ok(())
        }
        Some(true) => on(s, was),
        Some(false) => off(s, was),
    }
}

/// A yes: the Homepage that runs is used where it is, or moi's own is installed; then the cards, at once.
fn on(s: &mut Session<'_>, was: Option<bool>) -> Result<(), Error> {
    let docker = Docker::new(Arc::clone(s.host));
    if !s.found.docker || !docker.ping() {
        s.leave_open("Homepage runs in Docker, which does not answer here: `moi init` once it does");
        return Ok(());
    }
    let running = cards::find(&docker).map_err(Error::Usage)?;
    match (&running, homepage::existing(&docker)) {
        (Some(found), _) => {
            if was != Some(true) {
                s.say(&format!(
                    "Homepage runs here (the container {}): it is used where it is, with its own setup. moi adds a card for every app with a name at home and changes no other card.",
                    found.container
                ));
            }
        }
        (None, Some(container)) => {
            // one that is there is used, never installed a second time: stopped, it is the owner's to start
            s.say(&format!(
                "A Homepage is there (the container {container}) and does not run: moi installs no second one. Its cards come once it runs."
            ));
        }
        (None, None) => {
            if !install_own(s, &docker)? {
                return Ok(());
            }
        }
    }
    s.set("homepage", "enabled", "true")?;
    if let Ok((_, _, db)) = s.state() {
        db.set_setting(ASKED, "yes");
    }
    sync(s, &docker)
}

/// Install moi's own Homepage. `false`: it could not be, and why is said and left open.
fn install_own(s: &mut Session<'_>, docker: &Docker) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let Some(network) = loaded.config.network.shared.clone() else {
        s.leave_open(
            "no Homepage yet: it is installed on the shared network, which `moi init` asks for first (`moi init`, then `network`)",
        );
        return Ok(false);
    };
    let weather = weather(s);
    let host = s.host.as_ref();
    let mounts = crate::snapshot::mounts(host);
    let drives = s
        .found
        .data_roots
        .iter()
        .filter(|root| root.as_str() != "/" && mounts.iter().any(|mount| mount.target == **root))
        .map(|root| Drive {
            name: Path::new(root).file_name().map_or_else(|| root.clone(), |n| n.to_string_lossy().into_owned()),
            mount: root.into(),
            // a drive's size is what the disk says, never a number somebody typed
            size: host
                .statvfs(Path::new(root))
                .map(|fs| crate::audit::human(fs.blocks.saturating_mul(fs.block_size)))
                .unwrap_or_default(),
        })
        .collect();
    let from = First {
        server: loaded.config.server.name.clone(),
        model: model(host),
        drives,
        // the name at home it is about to get; the look at the names keeps the line in step with the
        // names it really has (§ Homepage cards)
        hosts: vec![format!("{}.{}", homepage::CONTAINER, loaded.config.routes.ending)],
        listen: None,
        network: Some(network.clone()),
        search: "duckduckgo".to_string(),
        swarm: docker.swarm_active().unwrap_or(false),
        weather,
    };
    let task = crate::ui::current()
        .task("installing Homepage")
        .explain("two images are downloaded and their containers started")
        .expect(Duration::from_secs(60));
    let installed = install::install(s.host, docker, &from);
    task.end(installed.is_ok(), installed.as_ref().err().map(String::as_str).unwrap_or_default());
    if let Err(why) = installed {
        s.say(&why);
        s.leave_open(format!("no Homepage yet: {why}"));
        return Ok(false);
    }
    s.say(&format!("installed Homepage in {}, on the network {network}; its files are yours to edit", homepage::DIR));
    // its configuration is part of what makes this server this server
    let backup = &loaded.config.backup;
    if backup.enabled && !backup.paths.iter().any(|path| crate::backup::under(homepage::DIR, path)) {
        let host = Arc::clone(s.host);
        super::edit::apply(host.as_ref(), s.paths, |text| {
            super::edit::append(text, "backup", "paths", &crate::secret::quote(homepage::DIR))
        })?;
        s.say(&format!("{} is backed up with the rest every night", homepage::DIR));
    }
    Ok(true)
}

/// What machine this is, as its firmware says; a board that says nothing useful is "Server".
fn model(host: &dyn crate::host::Host) -> String {
    let read = |file: &str| {
        host.read_to_string(&Path::new("/sys/class/dmi/id").join(file))
            .map(|t| t.trim().to_string())
            .unwrap_or_default()
    };
    let said = |text: &String| {
        let low = text.to_lowercase();
        !text.is_empty()
            && !["to be filled", "default string", "system product name", "not specified"]
                .iter()
                .any(|n| low.contains(n))
    };
    let (vendor, product) = (read("sys_vendor"), read("product_name"));
    match (said(&vendor), said(&product)) {
        (true, true) if !product.to_lowercase().starts_with(&vendor.to_lowercase()) => format!("{vendor} {product}"),
        (_, true) => product,
        _ => "Server".to_string(),
    }
}

/// The place for the weather: asked, and no weather where none is given. A town's name is looked up
/// once at Open-Meteo, the service Homepage then asks for the weather; coordinates can be typed instead.
fn weather(s: &mut Session<'_>) -> Option<Weather> {
    let mut flag = s.flags.homepage_flags.homepage_weather.clone();
    for _ in 0..3 {
        let typed = match flag.take() {
            Some(flag) => flag,
            None => match s.ask(
                "Weather on the page? Type a town's name (moi asks open-meteo.com for where it is, and Homepage asks it for the weather), or `name,latitude,longitude`. Enter for none: ",
            ) {
                Reply::Said(answer) => answer,
                _ => return None,
            },
        };
        let typed = typed.trim();
        if typed.is_empty() || typed == "none" {
            return None;
        }
        match place(s.host, typed) {
            Ok(weather) => {
                s.say(&format!("weather for {} ({}, {})", weather.place, weather.latitude, weather.longitude));
                return Some(weather);
            }
            Err(why) => s.say(&format!("{why}: no weather for it")),
        }
    }
    None
}

fn degrees(text: &str, most: f64) -> Option<String> {
    let value: f64 = text.trim().parse().ok()?;
    (value.abs() <= most).then(|| format!("{value:.2}"))
}

fn place(host: &Arc<dyn crate::host::Host>, typed: &str) -> Result<Weather, String> {
    let parts: Vec<&str> = typed.split(',').map(str::trim).collect();
    if let [name, latitude, longitude] = parts.as_slice()
        && let (Some(latitude), Some(longitude)) = (degrees(latitude, 90.0), degrees(longitude, 180.0))
        && !name.is_empty()
    {
        return Ok(Weather { place: (*name).to_string(), latitude, longitude });
    }
    let url = format!(
        "https://geocoding-api.open-meteo.com/v1/search?name={}&count=1&format=json",
        crate::net::encode(typed)
    );
    let answer = Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(10))
        .send("GET", &url, &[], None)
        .map_err(|e| format!("open-meteo.com could not be asked where {typed} is ({e})"))?;
    let found: serde_json::Value = serde_json::from_str(&answer.text()).unwrap_or_default();
    let first = &found["results"][0];
    let number = |key: &str, most: f64| first[key].as_f64().and_then(|v| degrees(&v.to_string(), most));
    match (first["name"].as_str(), number("latitude", 90.0), number("longitude", 180.0)) {
        (Some(name), Some(latitude), Some(longitude)) => {
            // the town's name only: region and country say more about where the server stands than a page needs
            Ok(Weather { place: name.to_string(), latitude, longitude })
        }
        _ => Err(format!("open-meteo.com knows no place called {typed}")),
    }
}

/// The names first (the new Homepage's own among them), then the cards, and what was done is said.
fn sync(s: &mut Session<'_>, docker: &Docker) -> Result<(), Error> {
    let (loaded, state, db) = s.state()?;
    let cx = routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    if let Some(line) = routes::lan::keep(&cx, docker, false).homepage {
        s.say(&line);
    }
    let Some(synced) = cards::keep(&cx, docker) else { return Ok(()) };
    match (&synced.problem, &synced.homepage) {
        (Some(why), _) => {
            s.say(&format!("moi cannot write its cards into Homepage: {why}"));
            s.leave_open(format!("moi cannot write its cards into Homepage: {why}"));
        }
        (None, None) => {}
        (None, Some(container)) => {
            if let Some(summary) = synced.summary() {
                s.say(&summary);
            }
            s.say(&format!(
                "Homepage (the container {container}) shows {}; a card follows its app's name at home, and `moi route edit <name> --homepage no` is how an app gets none",
                count(synced.cards, "app")
            ));
        }
    }
    Ok(())
}

/// A no. Where Homepage was on, the owner is asked about the cards moi wrote, and about Homepage
/// itself where moi installed it; both are moi's own, so `--yes` takes the defaults.
fn off(s: &mut Session<'_>, was: Option<bool>) -> Result<(), Error> {
    let flags = s.flags.homepage_flags.clone();
    if was == Some(true) {
        let (loaded, state, db) = s.state()?;
        let cx = routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
        let docker = Docker::new(Arc::clone(s.host));
        let written = cards::written(&db);
        let remove = match flags.homepage_cards.as_deref() {
            Some(word) => Some(word == "remove"),
            None if written.is_empty() => Some(false),
            None => s.yes_no(
                &format!(
                    "moi wrote {} into Homepage ({}). Remove {}? (The file as it is now is kept in moi's archive.)",
                    count(written.len(), "card"),
                    written.join(", "),
                    if written.len() == 1 { "it" } else { "them" }
                ),
                true,
            ),
        };
        let Some(remove) = remove else {
            s.leave_open("Homepage stays on: whether the cards moi wrote go was not answered (`--homepage-cards remove` or `keep`)");
            return Ok(());
        };
        let removed = cards::give_up(&cx, &docker, remove).map_err(Error::Usage)?;
        if !removed.is_empty() {
            s.say(&format!("removed from Homepage: the cards of {}", removed.join(", ")));
        } else if !written.is_empty() {
            s.say("the cards moi wrote stay in Homepage, and are yours from now on");
        }
        if install::installed(s.host.as_ref()) {
            let gone = match flags.homepage_install.as_deref() {
                Some(word) => Some(word == "remove"),
                None => s.yes_no(
                    &format!(
                        "moi installed this Homepage ({}). Remove it too? (Its files go into moi's archive, not away.)",
                        homepage::DIR
                    ),
                    false,
                ),
            };
            if gone == Some(true) {
                let keep = state.archive().join("homepage").join(format!("{}-install", routes::unix(s.host.as_ref())));
                for line in install::remove(s.host.as_ref(), &keep).map_err(Error::Usage)? {
                    s.say(&line);
                }
            } else {
                s.say(&format!("Homepage stays installed in {}, and is yours from now on", homepage::DIR));
            }
        }
    }
    if was != Some(false) {
        if was == Some(true) {
            s.set("homepage", "enabled", "false")?;
        }
        if let Ok((_, _, db)) = s.state() {
            db.set_setting(ASKED, "no");
        }
        s.say(
            "no Homepage: moi installs none, adds no card and touches none that is there. Names at home work the same.",
        );
    }
    Ok(())
}
