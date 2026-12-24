//! An app that was on the server before moi is used where it is when it fits; one that does not fit
//! gets one question: replace it with moi's own? (ARCHITECTURE.md § An app that was there). What
//! "fits" means is each app's own list ([`crate::beszel::install::Found::misfits`],
//! [`crate::monitors::install::misfits`], [`crate::homepage::misfits`], [`crate::adguard::misfits`]);
//! the question, the remembered no and the line that waits for the user are here, the same for all.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;

use crate::config::{Config, Paths};
use crate::docker::Docker;
use crate::error::Error;
use crate::host::Host;
use crate::init::groups::Session;
use crate::state::db::Db;
use serde_json::Value;

use crate::talk::{Change, Place, Question};

/// What becomes of the data of an app that keeps it in a directory or a volume of this server.
pub const DATA_STAYS: &str = "Its data stays where it is, as data nobody uses, which the daily cleanup looks at.";

/// One thing an app of the user's lacks, and what it costs to use the app without it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Misfit {
    /// After "it ": `publishes no port on this server`.
    pub what: String,
    /// After "so ": `the agent is rewritten and restarted after every boot`.
    pub cost: String,
}

impl Misfit {
    pub fn new(what: impl Into<String>, cost: impl Into<String>) -> Self {
        Self { what: what.into(), cost: cost.into() }
    }
}

/// An app of the user's that does not fit, and what replacing it with moi's own would be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// The group of `moi init`: `beszel`.
    pub group: &'static str,
    /// `Beszel's hub`.
    pub app: &'static str,
    /// The user's container.
    pub container: String,
    pub misfits: Vec<Misfit>,
    /// What moi installs: `Beszel's hub henrygd/beszel:0.21.2 in /opt/services/beszel`.
    pub own: String,
    /// What is moi's in the old one and is made again in the new: `this server's system and the agent on it`.
    pub moved: String,
    /// What becomes of the old one's data: a sentence.
    pub data: String,
    /// What cannot be moved: `the old hub's history`.
    pub left: String,
    /// What moi does with the old one after a no.
    pub no: String,
    /// The flag that turns the group off: `--no-beszel`.
    pub off: &'static str,
    /// The flag that is the yes: `--beszel-own-hub`.
    pub flag: &'static str,
    /// The images of what belongs to the app besides its Compose project, as
    /// [`crate::apps::repository`] gives them: every container of one goes with it ([`stack`]).
    pub also: &'static [&'static str],
}

/// What of the user's goes with an app's container when moi's own replaces it: the app is more
/// than the one container moi talks to (a hub's agent in the same Compose project would go on
/// reporting to a hub that is gone).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Stack {
    /// The other containers that go, by name.
    pub with: Vec<String>,
    /// The directory of its Compose project, where every container of the project goes: nothing
    /// is left for a boot to bring up.
    pub dir: Option<String>,
}

fn label<'a>(container: &'a Value, key: &str) -> &'a str {
    let labels =
        if container["Config"]["Labels"].is_object() { &container["Config"]["Labels"] } else { &container["Labels"] };
    labels[key].as_str().unwrap_or_default()
}

fn name_of(container: &Value) -> String {
    container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string()
}

fn image_of(container: &Value) -> &str {
    container["Config"]["Image"].as_str().unwrap_or_default()
}

/// The containers that go with `container`: those of its Compose project, and every container of
/// one of the images `also` (the app's own agents on this server, whatever project they are in).
/// A container of the project that is another app of the table, or has a name of its own among
/// moi's names, is not part of this app: it stays, and so does the project on the boot list.
pub fn stack(docker: &Docker, db: Option<&Db>, container: &str, also: &[&str]) -> Stack {
    let all = docker.containers_inspect().unwrap_or_default();
    let Some(main) = all.iter().find(|c| name_of(c) == container) else { return Stack::default() };
    let project = label(main, "com.docker.compose.project");
    let app = crate::apps::lookup(image_of(main)).map(|app| app.name);
    let named: Vec<String> =
        db.map(|db| crate::routes::Book::load(db).names).unwrap_or_default().into_iter().map(|e| e.container).collect();
    let mut with = Vec::new();
    let mut stays = false;
    for other in all.iter().filter(|c| name_of(c) != container) {
        let name = name_of(other);
        let agent = also.contains(&crate::apps::repository(image_of(other)));
        let same_project = !project.is_empty() && label(other, "com.docker.compose.project") == project;
        let another_app =
            crate::apps::lookup(image_of(other)).is_some_and(|other| Some(other.name) != app) || named.contains(&name);
        if agent || (same_project && !another_app) {
            with.push(name);
        } else if same_project {
            stays = true;
        }
    }
    with.sort();
    let dir = (!project.is_empty() && !stays).then(|| Docker::compose_dir(main)).flatten();
    Stack { with, dir }
}

impl Offer {
    /// The one question. It removes a container moi did not make, so `--yes` never answers it.
    pub fn question(&self, stack: &Stack) -> Question {
        let Self { group, app, container, own, moved, data, left, no, off, flag, .. } = self;
        let with = match stack.with.as_slice() {
            [] => String::new(),
            names => format!(
                " and, with it, {} ({})",
                names.join(", "),
                match &stack.dir {
                    Some(dir) => format!("the rest of its Compose project in {dir}"),
                    None => "what belongs to it on this server".to_string(),
                }
            ),
        };
        let why = if self.misfits.is_empty() {
            "it fits moi as it is; you asked for moi's own".to_string()
        } else {
            self.misfits.iter().map(|m| format!("it {}, so {}", m.what, m.cost)).collect::<Vec<_>>().join("; ")
        };
        Question::yes_no(
            format!("{app} in the container {container}, which is yours"),
            "Replace it with moi's own?",
            format!("{no} moi does not ask again; `moi init {group} {flag}` installs moi's own later."),
        )
        .now(format!("{why}."))
        .yes(format!(
            "moi stops and removes the container {container}{with}, then installs {own}, and makes what is moi's again in it ({moved}). The names, the cards, the monitors and the checks that lead to {container} lead to moi's own afterwards. {data} Not moved: {left}."
        ))
        .undo(format!(
            "`moi init {group} {off}` takes moi's own away again; the container {container} does not come back by itself: start it from where you made it."
        ))
    }

    /// What waits for the user where nobody could be asked: the text, and the command it reads on into.
    pub fn waiting(&self) -> (String, String) {
        let first = self.misfits.first().map(|m| format!(" (it {})", m.what)).unwrap_or_default();
        (
            format!(
                "{} in the container {} is yours and does not fit moi{first}: whether moi's own replaces it is asked by",
                self.app, self.container
            ),
            format!("moi init {}", self.group),
        )
    }
}

/// The apps of the user's that stay as they are, by group: the container the no was about.
const KEPT: &str = "apps.kept";

fn kept(db: &Db) -> BTreeMap<String, String> {
    db.setting(KEPT).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Whether the user said that this container stays as it is.
pub fn declined(db: &Db, group: &str, container: &str) -> bool {
    kept(db).get(group).is_some_and(|said| said == container)
}

/// Remember a no: the container stays, and is not asked about again.
pub fn decline(db: &Db, group: &str, container: &str) {
    db.change_json(KEPT, |kept: &mut BTreeMap<String, String>| {
        kept.insert(group.to_string(), container.to_string());
    });
}

/// Forget a no: the app was replaced, or is gone.
pub fn forget(db: &Db, group: &str) {
    db.change_json(KEPT, |kept: &mut BTreeMap<String, String>| {
        kept.remove(group);
    });
}

/// How the question about an app that does not fit ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Said {
    /// moi's own takes its place. `remove`: the user said so at a terminal, and the old container
    /// goes; with the flag alone it stays, for moi removes nothing it did not make without a question.
    Replace { remove: bool },
    /// A no, now or remembered.
    Keep,
    /// Nobody could be asked: nothing changes, and the question waits.
    Nobody,
}

/// Ask about an app of the user's that does not fit, once: a no is remembered, the flag is a yes
/// to moi's own, and where nobody is at a terminal the question is left open with its command.
pub fn ask(s: &mut Session<'_>, db: &Db, offer: &Offer, flagged: bool) -> Said {
    if flagged {
        forget(db, offer.group);
        answered(db, offer.group);
        return Said::Replace { remove: false };
    }
    if declined(db, offer.group, &offer.container) {
        return Said::Keep;
    }
    let stack = stack(&Docker::new(Arc::clone(s.host)), Some(db), &offer.container, offer.also);
    match s.remove(&offer.question(&stack), false) {
        Some(true) => {
            answered(db, offer.group);
            Said::Replace { remove: true }
        }
        Some(false) => {
            decline(db, offer.group, &offer.container);
            answered(db, offer.group);
            Said::Keep
        }
        None => {
            let (what, command) = offer.waiting();
            db.change_json(WAITING, |stored: &mut BTreeMap<String, (String, String)>| {
                stored.insert(offer.group.to_string(), offer.waiting());
            });
            s.leave_open(format!("{what} `{command}` at a terminal (or `{}`)", offer.flag));
            Said::Nobody
        }
    }
}

/// The old container where moi's own takes its place: stopped and removed where the user said so
/// at a terminal, with what goes with it ([`Stack`]), each a change with its undo; their data is not
/// touched, and a Compose project of which nothing is left leaves what moi brings up at boot.
/// Otherwise it is said to stay. `Some`: the container went, with the undo that brings it back.
pub fn retire(s: &mut Session<'_>, docker: &Docker, offer: &Offer, remove: bool) -> Option<String> {
    let container = &offer.container;
    if !remove {
        s.tell(&format!(
            "The container {container} stays as it is, beside moi's own: moi removes nothing it did not make without a question at a terminal. `docker rm -f {container}` removes it; its data stays where it is."
        ));
        return None;
    }
    // what goes with it, looked at while it is still there
    let stack = match s.state() {
        Ok((_, _, db)) => stack(docker, Some(&db), container, offer.also),
        Err(_) => stack(docker, None, container, offer.also),
    };
    let described = docker.container(container).ok();
    let dir = described.as_ref().and_then(Docker::compose_dir);
    // where its data is, for the cleanup to say what it was: its mounts, and the directory of its
    // project where nothing of the project is left
    let now = crate::host::unix_seconds(s.host.now());
    let left = |described: Option<&Value>, dir: Option<&String>| {
        let (mut paths, volumes) = described.map(crate::clean::replaced::data_of).unwrap_or_default();
        paths.extend(dir.cloned());
        crate::clean::replaced::Replaced { app: offer.app.to_string(), at: now, paths, volumes }
    };
    let main = left(described.as_ref(), stack.dir.as_ref());
    // from here until moi's own answers, what asks the container finds nothing: no failure
    if let Ok((_, _, db)) = s.state() {
        replacing_until(s.host.as_ref(), &db, container, REPLACING_FOR);
    }
    let undo = |dir: &Option<String>| match dir {
        Some(dir) => crate::undo::command(crate::undo::Action::Compose { dir: dir.clone() }),
        None => {
            "none from moi: it was not made from a Compose project moi knows of; its data is where it was".to_string()
        }
    };
    if let Err(e) = docker.stop(container).and_then(|()| docker.remove_container_only(container)) {
        s.tell(&format!("The container {container} could not be removed ({e}): it stays."));
        if let Ok((_, _, db)) = s.state() {
            replacing_until(s.host.as_ref(), &db, container, 0);
        }
        return None;
    }
    if let Ok((_, _, db)) = s.state() {
        crate::clean::replaced::record(&db, container, main);
    }
    let back = undo(&dir);
    s.changed(
        Change::new(
            Place::Server,
            format!("the container {container}"),
            format!("you said that moi's own {} replaces it", offer.app),
        )
        .before(format!("{}, not moi's", offer.app))
        .after(format!("stopped and removed. {}", offer.data))
        .undo(back.clone()),
    );
    for other in &stack.with {
        let described = docker.container(other).ok();
        let from = described.as_ref().and_then(Docker::compose_dir);
        let kept = left(described.as_ref(), None);
        match docker.stop(other).and_then(|()| docker.remove_container_only(other)) {
            Ok(()) => {
                if let Ok((_, _, db)) = s.state() {
                    crate::clean::replaced::record(&db, other, kept);
                }
                s.changed(
                    Change::new(
                        Place::Server,
                        format!("the container {other}"),
                        format!("it belongs to {} in the container {container}, which moi's own replaces", offer.app),
                    )
                    .before("running, not moi's")
                    .after("stopped and removed; its data stays where it is")
                    .undo(undo(&from)),
                );
                forget_probes(s, other);
            }
            Err(e) => s.tell(&format!("The container {other} could not be removed ({e}): it stays.")),
        }
    }
    // nothing of the project is left: a boot must not bring it up again
    if let Some(dir) = &stack.dir
        && let Ok((loaded, _, db)) = s.state()
        && crate::boot::stacks(s.host.as_ref(), &loaded.config).iter().any(|stack| stack == dir.trim_end_matches('/'))
    {
        let also = crate::boot::Also { policy: Some(false), stop: Some(false) };
        let why = format!("its containers were {}, which moi's own replaces", offer.app);
        if let Err(e) = crate::boot::take_off(s.host, &loaded.config, s.paths, Some(&db), dir, &why, also) {
            s.tell(&format!("{dir} is still among what moi brings up at boot ({e}): `moi boot remove {dir}`."));
        }
    }
    Some(back)
}

/// moi's own could not be installed after the old container went: said with the way back, for
/// what the user had runs no longer.
pub fn not_installed(s: &mut Session<'_>, offer: &Offer, back: &str) {
    // an undo that is a command brings it back; otherwise the words say where it is started from
    let way = if back.starts_with('`') {
        format!("{back} brings it back as it was")
    } else {
        back.trim_start_matches("none from moi: ").to_string()
    };
    s.tell(&format!("moi's own {} is not installed, and the container {} is gone: {way}.", offer.app, offer.container));
}

/// The containers moi is replacing right now, each with the time until which that is so.
const REPLACING: &str = "apps.replacing";
/// How long a replacement may take: the old container goes, an image is downloaded, moi's own
/// starts. Past it the mark holds no longer, whatever became of the command that set it.
const REPLACING_FOR: i64 = 15 * 60;
/// How long after moi's own is there what leads to it may still settle.
const SETTLING_FOR: i64 = 2 * 60;

fn replacing_until(host: &dyn Host, db: &Db, container: &str, seconds: i64) {
    let until = crate::host::unix_seconds(host.now()) + seconds;
    db.change_json(REPLACING, |marks: &mut BTreeMap<String, i64>| {
        marks.insert(container.to_string(), until);
    });
}

/// A container is made again on another image (`crate::updates`): what asks it meanwhile finds
/// nothing there, and that is no failure.
pub fn replacing_for(host: &dyn Host, db: &Db, container: &str) {
    replacing_until(host, db, container, 2 * REPLACING_FOR);
}

/// It is there again; what leads to it may still settle.
pub fn replaced(host: &dyn Host, db: &Db, container: &str) {
    replacing_until(host, db, container, SETTLING_FOR);
}

/// The containers moi is replacing with its own at this moment (their old names): what asks them
/// finds nothing there, and that is no failure (the services check, whose probes name them).
pub fn replacing(host: &dyn Host, db: &Db) -> Vec<String> {
    let now = crate::host::unix_seconds(host.now());
    let marks: BTreeMap<String, i64> =
        db.setting(REPLACING).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    marks.into_iter().filter(|(_, until)| *until > now).map(|(name, _)| name).collect()
}

/// Take the probes of the services check that name a container moi removed out of `moi.toml`, as a
/// change: a probe of what is gone for good fails for ever, and tells nobody anything.
pub fn forget_probes(s: &mut Session<'_>, container: &str) {
    let Ok(before) = s.host.read_to_string(&s.paths.config) else { return };
    let (after, names) = crate::init::edit::drop_probes(&before, container);
    if names.is_empty() {
        return;
    }
    let back =
        crate::undo::keep_copy(s.host.as_ref(), &crate::undo::archive(s.host.as_ref(), s.paths), &s.paths.config);
    if crate::init::edit::write(s.host.as_ref(), s.paths, &before, &after).is_ok() {
        s.changed(
            Change::new(
                Place::Server,
                format!("checks.services in {}", s.paths.config.display()),
                format!("moi removed the container {container}, and a probe of what is gone would fail from now on"),
            )
            .before(format!("{} asked the container {container}", probes(&names)))
            .after("no longer asked")
            .undo(back),
        );
    }
}

fn probes(names: &[String]) -> String {
    match names {
        [one] => format!("the probe {one}"),
        many => format!("the probes {}", many.join(", ")),
    }
}

/// After the user's container `old` went: what named it names `new`, moi's own in its place, each a
/// change. A name at home stays the name it was; a public name keeps its record, its sign-in and its
/// monitor, and only its route in the proxy is written again; the probes of the services check ask
/// the new container. `new` is `None` where moi's own could not be installed: the probes go, for a
/// probe of what moi removed is never left failing. With the same name there is nothing to do: that
/// is why the old one goes first. `at`: where moi's own is known to answer.
pub fn follow(s: &mut Session<'_>, docker: &Docker, old: &str, new: Option<&str>, at: Option<crate::proxy::To>) {
    // the replacement is over: what asks the name counts again, once what leads to it has settled
    if let Ok((_, _, db)) = s.state() {
        replacing_until(s.host.as_ref(), &db, old, if new.is_some() { SETTLING_FOR } else { 0 });
    }
    let Some(new) = new else {
        forget_probes(s, old);
        return;
    };
    if new == old {
        return;
    }
    // ---- the probes
    if let Ok(before) = s.host.read_to_string(&s.paths.config) {
        let (after, names) = crate::init::edit::retarget_probes(&before, old, new);
        if !names.is_empty() {
            let back = crate::undo::keep_copy(
                s.host.as_ref(),
                &crate::undo::archive(s.host.as_ref(), s.paths),
                &s.paths.config,
            );
            if crate::init::edit::write(s.host.as_ref(), s.paths, &before, &after).is_ok() {
                s.changed(
                    Change::new(
                        Place::Server,
                        format!("checks.services in {}", s.paths.config.display()),
                        format!("moi's own in the container {new} replaced the container {old}"),
                    )
                    .before(format!("{} asked the container {old}", probes(&names)))
                    .after(format!("asks the container {new}"))
                    .undo(back),
                );
            }
        }
    }
    // ---- the names: the book first, then the routes of the public ones
    let Ok((loaded, state, db)) = s.state() else { return };
    let mut book = crate::routes::Book::load(&db);
    let ending = crate::routes::ending(&loaded.config).to_string();
    let mut moved: Vec<crate::routes::Entry> = Vec::new();
    for entry in book.names.iter_mut().filter(|e| e.container == old) {
        entry.container = new.to_string();
        if let crate::proxy::To::Container { name, .. } = &mut entry.to {
            *name = new.to_string();
        }
        entry.problem = None;
        moved.push(entry.clone());
    }
    // the name at home stays what it was: the first part the old container gave it is kept for the new
    if !book.labels.contains_key(new) {
        let first = book.labels.remove(old).or_else(|| {
            moved
                .iter()
                .find(|e| !e.public)
                .and_then(|e| e.name.strip_suffix(&format!(".{ending}")))
                .map(str::to_string)
        });
        if let Some(first) = first {
            book.labels.insert(new.to_string(), first);
        }
    }
    // a port the user named was the old container's: moi knows where its own answers
    book.ports.remove(old);
    for list in [&mut book.off, &mut book.on, &mut book.no_card] {
        for name in list.iter_mut().filter(|name| *name == old) {
            *name = new.to_string();
        }
    }
    book.missing.remove(old);
    let cx = crate::routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let opened = crate::routes::open(&cx, docker, false);
    // where moi's own answers, as the look at the names finds it (another port than the old one's,
    // a port of the server itself); where it cannot say yet, for an app that was started a moment
    // ago, where its installer knows it to be
    let to = crate::routes::lan::look(&cx, docker, &mut book, opened.as_ref().ok())
        .ok()
        .and_then(|seen| seen.into_iter().find(|one| one.owner() == new).and_then(|one| one.to))
        .or(at);
    if let Some(to) = &to {
        for entry in &mut moved {
            entry.to = to.clone();
        }
        for entry in book.names.iter_mut().filter(|e| e.container == new) {
            entry.to = to.clone();
        }
    }
    book.save(&db);
    for entry in &moved {
        let written = match &opened {
            Ok(opened) => opened.proxy.put(&entry.route()).map(|_| ()).map_err(|e| e.to_string()),
            Err(why) => Err(why.clone()),
        };
        match written {
            Ok(()) => s.changed(
                Change::new(
                    Place::Proxy,
                    format!("route {}", entry.name),
                    format!("moi's own in the container {new} replaced the container {old}"),
                )
                .before(format!("{} → the container {old}, which is gone", entry.name))
                .after(format!(
                    "{} → {}{}",
                    entry.name,
                    crate::routes::lan::to_words(&entry.to),
                    if entry.public { "; its DNS record, its sign-in and its monitor are as they were" } else { "" }
                ))
                .undo(if entry.public {
                    format!("`moi route remove {}` takes the public name away", entry.name)
                } else {
                    format!("`moi route edit {} --off`", entry.name)
                }),
            ),
            // the book says where it leads: the daemon's next look at the names writes the route
            Err(why) => s.tell(&format!(
                "{} leads to {new} from the next look at the names on (in five minutes at most): its route could not be written now ({why}).",
                entry.name
            )),
        }
    }
}

/// Every app in use that is the user's and does not fit, as it stands now.
pub fn offers(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Vec<Offer> {
    let docker = Docker::new(Arc::clone(host));
    [
        crate::init::monitors::unfit(host, config, &docker),
        crate::init::adguard::unfit(host, config, db, &docker),
        crate::init::homepage::unfit(host, config, &docker),
        crate::init::beszel::unfit(host, config, &docker),
    ]
    .into_iter()
    .flatten()
    .collect()
}

/// What the last look found waiting, by group: the text and the command it reads on into.
const WAITING: &str = "apps.unfit";

/// Look at the apps in use and store which of the user's do not fit and were not decided about
/// (the daemon, with its look at the names; `moi init` and `moi doctor` after their questions).
/// Returns them, each with the command that asks.
pub fn look(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Vec<(String, String)> {
    let mut found: BTreeMap<String, (String, String)> = offers(host, config, db)
        .iter()
        .filter(|offer| !declined(db, offer.group, &offer.container))
        .map(|offer| (offer.group.to_string(), offer.waiting()))
        .collect();
    // an address of Uptime Kuma's that another file holds and that is no longer its address
    if let Some(waits) = crate::devbox::reports_elsewhere(host, config, db) {
        found.insert("devbox".to_string(), waits);
    }
    db.change_json(WAITING, |stored: &mut BTreeMap<String, (String, String)>| stored.clone_from(&found));
    found.into_values().collect()
}

/// What waits for the user's answer, as the last look stored it (moi's screen: it asks nothing).
pub fn waiting(db: &Db) -> Vec<(String, String)> {
    let stored: BTreeMap<String, (String, String)> =
        db.setting(WAITING).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default();
    stored.into_values().collect()
}

/// An answer was given for a group: it waits no longer.
fn answered(db: &Db, group: &str) {
    db.change_json(WAITING, |stored: &mut BTreeMap<String, (String, String)>| {
        stored.remove(group);
    });
}

/// `moi doctor --fix` at a terminal: the question of each app that does not fit and was not decided
/// about, asked by its group of `moi init`, which goes on from the answer as `moi init <group>` does.
///
/// # Errors
/// What the group could not write.
pub fn ask_in_doctor(
    host: &Arc<dyn Host>,
    paths: &Paths,
    config: &Config,
    db: &Db,
    out: &mut dyn Write,
) -> Result<(), Error> {
    if !host.at_terminal() {
        return Ok(());
    }
    for offer in offers(host, config, db) {
        if !declined(db, offer.group, &offer.container) {
            crate::init::groups::run_one(host, paths, offer.group, out)?;
        }
    }
    Ok(())
}
