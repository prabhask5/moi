//! The group "Homepage" of `moi init` (ARCHITECTURE.md § Homepage cards): whether the user wants a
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
use crate::talk::{Change, Place, Question};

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
    /// Install moi's own Homepage in place of one of yours (asked at a terminal where yours does not fit moi)
    #[arg(long, conflicts_with = "no_homepage")]
    pub homepage_own: bool,
}

/// The setting of `moi.db` that says the question was answered: a no is not asked again.
pub const ASKED: &str = "homepage.asked";

/// The user's answer so far: `None` before the question was ever answered.
pub fn answer(config: &crate::config::Config, db: &crate::state::db::Db) -> Option<bool> {
    if config.homepage.on() { Some(true) } else { db.setting(ASKED).map(|_| false) }
}

const HOW: &str = "`moi init homepage` at a terminal asks; `--homepage` says yes, `--no-homepage` no";

/// Why something was done, for the record of the change: the flag, `--yes`, or the answer.
fn because(s: &Session<'_>, flag: Option<&str>) -> String {
    match flag {
        Some(flag) => format!("you said so on the command line ({flag})"),
        None if s.flags.yes => "`--yes` takes what moi proposes".to_string(),
        None => "you said so in `moi init`".to_string(),
    }
}

/// The question whether the user wants Homepage, in the words of what runs here.
fn question(s: &Session<'_>, was: Option<bool>) -> Question {
    let docker = Docker::new(Arc::clone(s.host));
    let ending = s.loaded().map(|l| routes::ending(&l.config).to_string()).unwrap_or_else(|_| "home".to_string());
    let running = cards::find(&docker).ok().flatten();
    let stopped = homepage::existing(&docker);
    let cards = format!(
        "a card for each app with a name at home (like photos.{ending}), in a group called {}, that comes and goes with its app's name; a copy of the file is kept in moi's archive before a card is taken out",
        homepage::GROUP
    );
    let (now, yes) = match (&running, &stopped) {
        (Some(found), _) => (
            format!(
                "Homepage runs here, in the container {}{}.",
                found.container,
                if was == Some(true) {
                    ", and moi keeps a card in it for each of your apps"
                } else {
                    "; moi has not touched it"
                }
            ),
            format!(
                "moi adds to its services.yaml {cards}. No other card of yours changes, and its other settings stay as they are."
            ),
        ),
        (None, Some(container)) => (
            format!("a Homepage is here, in the container {container}, and does not run."),
            format!("moi installs no second one; once you start it, moi adds {cards}."),
        ),
        (None, None) => (
            "no Homepage runs on this server.".to_string(),
            format!(
                "moi installs Homepage in {} (a Docker Compose project, its page at http://homepage.{ending} at home), with the weather if you give a place, and {cards}. Its files are yours to edit.",
                homepage::DIR
            ),
        ),
    };
    let no = if was == Some(true) {
        "moi stops keeping cards in Homepage: it asks next whether the cards it wrote go, and (where moi installed it) whether Homepage goes too."
    } else {
        "moi installs no Homepage, reads none and adds no card; names at home work the same. `moi init homepage` asks again."
    };
    Question::yes_no("Homepage, a page that shows your apps", "Would you like it?", no).now(now).yes(yes).undo(
        "`moi init homepage` and answer no: moi asks whether its cards go, and Homepage itself where moi installed it.",
    )
}

pub fn look(s: &Session<'_>) -> Standing {
    let mut standing = Standing::default();
    let Ok((loaded, _, db)) = s.state() else { return standing };
    let flags = &s.flags.homepage_flags;
    match answer(&loaded.config, &db) {
        Some(true) => {
            let record = cards::Record::load(&db);
            match (&record.homepage, &record.problem) {
                (Some(container), None) if crate::fit::declined(&db, "homepage", container) => {
                    standing.set.push(format!(
                        "Homepage (the container {container}) stays as it is, as you chose: moi writes no card into it"
                    ))
                }
                (Some(container), None) => standing.set.push(format!(
                    "Homepage (the container {container}) shows {} of moi's",
                    count(record.cards.len(), "card")
                )),
                (Some(container), Some(why)) => {
                    standing.set.push(format!("Homepage (the container {container})"));
                    standing.missing.push(format!(
                        "moi cannot write its cards into Homepage, so it does not follow your apps: {why}"
                    ));
                }
                (None, _) => standing.set.push("Homepage is wanted, and none runs at the moment".to_string()),
            }
            if flags.no_homepage {
                standing.missing.push("Homepage is to be switched off (--no-homepage)".to_string());
            }
        }
        Some(false) => {
            standing.set.push("no Homepage, as you chose".to_string());
            if flags.homepage {
                standing.missing.push("Homepage is to be switched on (--homepage)".to_string());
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
        // Homepage that is there a yes means writing into a file of the user's. `--yes` leaves it open
        let question = question(s, was);
        s.remove(&question, was.unwrap_or(true))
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
        s.leave_open("Homepage runs in Docker, which does not answer here: `moi init homepage` once it does");
        return Ok(());
    }
    let running = cards::find(&docker).map_err(Error::Usage)?;
    // one of the user's that does not fit, or the flag: the one question, and moi's own after a yes
    let theirs = running
        .as_ref()
        .filter(|found| !(found.container == homepage::CONTAINER && install::installed(s.host.as_ref())));
    let flagged = s.flags.homepage_flags.homepage_own;
    let mut kept_as_it_is = false;
    let replaced = match theirs.filter(|found| flagged || !found.misfits().is_empty()) {
        Some(found) => {
            let offer = offer(found);
            let (_, _, db) = s.state()?;
            match crate::fit::ask(s, &db, &offer, flagged) {
                crate::fit::Said::Replace { remove } => {
                    if !replace(s, &docker, &offer, remove)? {
                        return Ok(());
                    }
                    true
                }
                crate::fit::Said::Keep => {
                    kept_as_it_is = true;
                    false
                }
                crate::fit::Said::Nobody => false,
            }
        }
        None => false,
    };
    match (&running, homepage::existing(&docker)) {
        (Some(_), _) if replaced => {}
        (Some(found), _) => {
            if was != Some(true) {
                s.tell(&format!(
                    "Homepage runs here (the container {}): moi uses it where it is, with its own settings, and adds a card for every app with a name at home. No other card changes.",
                    found.container
                ));
            }
        }
        (None, Some(container)) => {
            // one that is there is used, never installed a second time: stopped, it is the user's to start
            s.tell(&format!(
                "A Homepage is here (the container {container}) and does not run, so moi installs no second one. Your apps' cards come once you start it (`docker start {container}`)."
            ));
        }
        (None, None) => {
            if !install_own(s, &docker)? {
                return Ok(());
            }
        }
    }
    s.set("homepage", "enabled", "true")?;
    let why = because(s, s.flags.homepage_flags.homepage.then_some("--homepage"));
    if was != Some(true) {
        s.changed(
            Change::new(Place::Server, format!("homepage.enabled in {}", s.paths.config.display()), why)
                .before("off")
                .after("on: moi keeps a card in Homepage for each app with a name at home")
                .undo("`moi init homepage` and answer no"),
        );
    }
    if let Ok((_, _, db)) = s.state() {
        db.set_setting(ASKED, "yes");
    }
    if kept_as_it_is {
        // said once in the question; nothing is left open about what the user decided
        return Ok(());
    }
    sync(s, &docker)
}

/// What replacing a Homepage of the user's with moi's own would be (ARCHITECTURE.md § An app that was there).
fn offer(found: &homepage::Homepage) -> crate::fit::Offer {
    let container = &found.container;
    let inside = matches!(found.config, homepage::Config::Inside);
    crate::fit::Offer {
        group: "homepage",
        app: "Homepage",
        container: container.clone(),
        misfits: found.misfits(),
        own: format!(
            "its own Homepage in {} (a Docker Compose project, its settings in {}/config, yours to edit)",
            homepage::DIR,
            homepage::DIR
        ),
        moved: "a card for every app with a name at home".to_string(),
        data: if inside {
            format!(
                "What you set up in it is in no directory of this server and goes with the container: copy it out first if you want it (`docker cp {container}:/app/config ./homepage-config`)."
            )
        } else {
            crate::fit::DATA_STAYS.to_string()
        },
        left: "your own cards, bookmarks, widgets and settings".to_string(),
        no: if inside {
            "the Homepage stays as it is, and moi writes no card into it.".to_string()
        } else {
            "the Homepage stays as it is, and moi keeps its cards in it as before.".to_string()
        },
        off: "--no-homepage",
        flag: "--homepage-own",
        also: &[],
    }
}

/// The Homepage in use, where it is the user's and does not fit.
pub fn unfit(
    host: &Arc<dyn crate::host::Host>,
    config: &crate::config::Config,
    docker: &Docker,
) -> Option<crate::fit::Offer> {
    if !config.homepage.on() {
        return None;
    }
    let found = cards::find(docker).ok().flatten()?;
    let theirs = !(found.container == homepage::CONTAINER && install::installed(host.as_ref()));
    (theirs && !found.misfits().is_empty()).then(|| offer(&found))
}

/// moi's own Homepage in the place of the user's. moi's container is called `homepage`: where the
/// user's has that name it goes first, which only a yes at a terminal allows. `false`: not done,
/// and why is said and left open.
fn replace(s: &mut Session<'_>, docker: &Docker, offer: &crate::fit::Offer, remove: bool) -> Result<bool, Error> {
    let same_name = offer.container == homepage::CONTAINER;
    if same_name && !remove {
        s.leave_open(format!(
            "moi's own Homepage takes the container name {}, which yours has, and moi removes nothing it did not make without a question: `moi init homepage` at a terminal asks",
            homepage::CONTAINER
        ));
        return Ok(false);
    }
    // what is known to stand in the way is said before anything of the user's goes
    if s.loaded()?.config.network.shared.is_none()
        || (!install::installed(s.host.as_ref())
            && !s.host.read_dir(Path::new(homepage::DIR)).unwrap_or_default().is_empty())
    {
        return install_own(s, docker);
    }
    // the old one goes first, with what belongs to it: what leads to it then leads to moi's own
    let back = crate::fit::retire(s, docker, offer, remove);
    let made = install_own(s, docker)?;
    if let Some(back) = &back {
        let at = crate::proxy::To::Container { name: homepage::CONTAINER.to_string(), port: install::PORT };
        crate::fit::follow(s, docker, &offer.container, made.then_some(homepage::CONTAINER), Some(at));
        if !made {
            crate::fit::not_installed(s, offer, back);
        }
    }
    Ok(made)
}

/// Install moi's own Homepage. `false`: it could not be, and why is said and left open.
fn install_own(s: &mut Session<'_>, docker: &Docker) -> Result<bool, Error> {
    let loaded = s.loaded()?;
    let Some(network) = loaded.config.network.shared.clone() else {
        s.leave_open(
            "no Homepage yet: moi installs it on the Docker network your proxy and apps share, and none is chosen. `moi init network` chooses one, then `moi init homepage`",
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
    let had_homepage = {
        let file = std::path::Path::new(homepage::DIR).join("compose.yaml");
        if s.host.exists(&file) {
            format!("{} there, its containers not running", file.display())
        } else {
            format!("none: {} had no compose.yaml", homepage::DIR)
        }
    };
    let installed = install::install(s.host, docker, &from);
    task.end(installed.is_ok(), installed.as_ref().err().map(String::as_str).unwrap_or_default());
    if let Err(why) = installed {
        s.tell(&why);
        s.leave_open(format!("no Homepage yet: {why}"));
        return Ok(false);
    }
    let why = because(s, s.flags.homepage_flags.homepage.then_some("--homepage"));
    s.changed(
        Change::new(Place::Server, format!("Homepage in {}", homepage::DIR), why)
            .before(had_homepage)
            .after(format!(
                "the container {} runs, on the network {network}, from {}/compose.yaml; its settings are in {}/config, yours to edit",
                homepage::CONTAINER,
                homepage::DIR,
                homepage::DIR
            ))
            .undo("`moi init homepage` and answer no: moi asks whether it goes (its files into moi's archive); `moi uninstall` asks too"),
    );
    // its configuration is part of what makes this server this server
    let backup = &loaded.config.backup;
    if backup.enabled && !backup.paths.iter().any(|path| crate::backup::under(homepage::DIR, path)) {
        let host = Arc::clone(s.host);
        super::edit::apply(host.as_ref(), s.paths, |text| {
            super::edit::append(text, "backup", "paths", &crate::secret::quote(homepage::DIR))
        })?;
        s.changed(
            Change::new(
                Place::Server,
                format!("backup.paths in {}", s.paths.config.display()),
                "Homepage's settings are yours to edit, and a rebuild needs them",
            )
            .before(format!("backup.paths without {}", homepage::DIR))
            .after(format!("{} is backed up with the rest every night", homepage::DIR))
            .undo(crate::undo::command(crate::undo::Action::ConfigRemove {
                section: "backup".into(),
                key: "paths".into(),
                item: format!("\"{}\"", homepage::DIR),
            })),
        );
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
            None => {
                let question = Question::text(
                    "The weather on the new Homepage",
                    "Town, or Enter for none:",
                    "no weather on the page",
                )
                .yes("a town's name: moi asks open-meteo.com once where it is, and Homepage then asks open-meteo.com for its weather. Or `name,latitude,longitude`, which asks nobody.")
                .undo("none needed: Enter puts no weather on the page, and the weather is a widget of Homepage's, yours to change");
                match s.answer(&question) {
                    Reply::Said(answer) => answer,
                    _ => return None,
                }
            }
        };
        let typed = typed.trim();
        if typed.is_empty() || typed == "none" {
            return None;
        }
        match place(s.host, typed) {
            Ok(weather) => {
                s.tell(&format!(
                    "The page shows the weather for {} ({}, {}).",
                    weather.place, weather.latitude, weather.longitude
                ));
                return Some(weather);
            }
            Err(why) => s.tell(&format!("{why}: no weather for it. Type another, or Enter for none.")),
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
        s.tell(&line);
    }
    let Some(synced) = cards::keep(&cx, docker) else { return Ok(()) };
    match (&synced.problem, &synced.homepage) {
        (Some(why), _) => {
            s.tell(&format!("moi cannot write its cards into Homepage: {why}"));
            s.leave_open(format!("moi cannot write its cards into Homepage: {why}. `moi init homepage` tries again"));
        }
        (None, None) => {}
        (None, Some(container)) => {
            // the cards moi keeps, which are not all Homepage shows, and a name of this server's written
            // out: never one to fill in
            let away = routes::Book::load(&db).names.iter().find(|e| !e.public).map_or_else(String::new, |e| {
                format!(
                    " `moi route edit {} --homepage no` takes its card away for good, and so on for each name.",
                    e.name
                )
            });
            s.tell(&format!(
                "Homepage (the container {container}) shows {} of moi's. A card follows its app's name at home.{away}",
                count(synced.cards, "card")
            ));
        }
    }
    Ok(())
}

/// A no. Where Homepage was on, the user is asked about the cards moi wrote, and about Homepage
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
            None => {
                let archive = state.archive().join("homepage");
                let question = Question::yes_no(
                    "The cards moi wrote into Homepage",
                    "Remove them?",
                    "they stay as they are, and are yours from now on: moi no longer adds, changes or removes a card.",
                )
                .now(format!("Homepage shows {} of moi's: {}.", count(written.len(), "card"), written.join(", ")))
                .yes(format!(
                    "moi keeps a copy of services.yaml in {}, then takes these cards out of it. Your own cards stay.",
                    archive.display()
                ))
                .undo(format!("{}; or `moi init homepage`, answered yes, adds moi's cards again", crate::undo::LISTED));
                s.confirm(&question, true)
            }
        };
        let Some(remove) = remove else {
            s.leave_open("Homepage stays on, because whether the cards moi wrote go was not answered: `moi init --no-homepage --homepage-cards remove` (or `keep`)");
            return Ok(());
        };
        let removed = cards::give_up(&cx, &docker, remove).map_err(Error::Usage)?;
        if removed.is_empty() && !written.is_empty() {
            s.tell("The cards moi wrote stay in Homepage, and are yours from now on.");
        }
        if install::installed(s.host.as_ref()) {
            let gone = match flags.homepage_install.as_deref() {
                Some(word) => Some(word == "remove"),
                None => {
                    let keep = state.archive().join("homepage");
                    let question = Question::yes_no(
                        format!("The Homepage moi installed in {}", homepage::DIR),
                        "Remove it too?",
                        format!("it stays installed and running, and is yours from now on: moi no longer touches {}.", homepage::DIR),
                    )
                    .now(format!("Homepage runs in the container {}, from {}.", homepage::CONTAINER, homepage::DIR))
                    .yes(format!(
                        "moi stops and removes its containers (`docker compose down`), and moves {} with your edits into {}: nothing is deleted. Its page at home stops working.",
                        homepage::DIR,
                        keep.display()
                    ))
                    .undo(crate::undo::LISTED);
                    s.confirm(&question, false)
                }
            };
            if gone == Some(true) {
                let keep = state
                    .archive()
                    .join("homepage")
                    .join(format!("{}-install", crate::archive::stamp_at(routes::unix(s.host.as_ref()))));
                install::remove(s.host.as_ref(), &keep).map_err(Error::Usage)?;
                let why = because(s, flags.homepage_install.as_ref().map(|_| "--homepage-install remove"));
                s.changed(
                    Change::new(Place::Server, format!("Homepage in {}", homepage::DIR), why)
                        .before(format!("the container {} ran from {}", homepage::CONTAINER, homepage::DIR))
                        .copy(keep.display().to_string())
                        .undo(crate::undo::command(crate::undo::Action::all(vec![
                            crate::undo::Action::Moved {
                                now: keep.display().to_string(),
                                was: homepage::DIR.to_string(),
                            },
                            crate::undo::Action::Compose { dir: homepage::DIR.to_string() },
                        ]))),
                );
                // a probe of what moi removed would fail from now on
                crate::fit::forget_probes(s, homepage::CONTAINER);
            } else {
                s.tell(&format!("Homepage stays installed in {}, and is yours from now on.", homepage::DIR));
            }
        }
    }
    if was != Some(false) {
        if was == Some(true) {
            s.set("homepage", "enabled", "false")?;
            let why = because(s, flags.no_homepage.then_some("--no-homepage"));
            s.changed(
                Change::new(Place::Server, format!("homepage.enabled in {}", s.paths.config.display()), why)
                    .before("on: moi kept a card in Homepage for each app")
                    .after("off: moi reads and touches no Homepage")
                    .undo("`moi init homepage` and answer yes"),
            );
        }
        if let Ok((_, _, db)) = s.state() {
            db.set_setting(ASKED, "no");
        }
        s.tell(
            "No Homepage: moi installs none, adds no card and touches none that is here. Names at home work the same.",
        );
    }
    Ok(())
}
