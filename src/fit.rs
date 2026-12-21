//! An app that was on the server before moi is used where it is when it fits; one that does not fit
//! gets one question: replace it with moi's own? (ARCHITECTURE.md § An app that was there). What
//! "fits" means is each app's own list ([`crate::beszel::install::Found::misfits`],
//! [`crate::monitors::install::misfits`], [`crate::homepage::misfits`], [`crate::adguard::misfits`]);
//! the question, the remembered no and the line that waits for the owner are here, the same for all.

use std::collections::BTreeMap;
use std::io::Write;
use std::sync::Arc;

use crate::config::{Config, Paths};
use crate::docker::Docker;
use crate::error::Error;
use crate::host::Host;
use crate::init::groups::Session;
use crate::state::db::Db;
use crate::talk::{Change, Place, Question};

/// What becomes of the data of an app that keeps it in a directory or a volume of this server.
pub const DATA_STAYS: &str = "Its data stays where it is, as data nobody uses, which the daily cleanup looks at.";

/// One thing an app of the owner's lacks, and what it costs to use the app without it.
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

/// An app of the owner's that does not fit, and what replacing it with moi's own would be.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Offer {
    /// The group of `moi init`: `beszel`.
    pub group: &'static str,
    /// `Beszel's hub`.
    pub app: &'static str,
    /// The owner's container.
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
}

impl Offer {
    /// The one question. It removes a container moi did not make, so `--yes` never answers it.
    pub fn question(&self) -> Question {
        let Self { group, app, container, own, moved, data, left, no, off, flag, .. } = self;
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
            "moi installs {own}, makes what is moi's again in it ({moved}), then stops and removes the container {container}. {data} Not moved: {left}."
        ))
        .undo(format!(
            "`moi init {group} {off}` takes moi's own away again; the container {container} does not come back by itself: start it from where you made it."
        ))
    }

    /// What waits for the owner where nobody could be asked: the text, and the command it reads on into.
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

/// The apps of the owner's that stay as they are, by group: the container the no was about.
const KEPT: &str = "apps.kept";

fn kept(db: &Db) -> BTreeMap<String, String> {
    db.setting(KEPT).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Whether the owner said that this container stays as it is.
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
    /// moi's own takes its place. `remove`: the owner said so at a terminal, and the old container
    /// goes; with the flag alone it stays, for moi removes nothing it did not make without a question.
    Replace { remove: bool },
    /// A no, now or remembered.
    Keep,
    /// Nobody could be asked: nothing changes, and the question waits.
    Nobody,
}

/// Ask about an app of the owner's that does not fit, once: a no is remembered, the flag is a yes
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
    match s.remove(&offer.question(), false) {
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

/// The old container after moi's own took its place: stopped and removed where the owner said so
/// at a terminal, a change with its undo; its data is not touched. Otherwise it is said to stay.
pub fn retire(s: &mut Session<'_>, docker: &Docker, offer: &Offer, remove: bool) {
    let container = &offer.container;
    if !remove {
        s.tell(&format!(
            "The container {container} stays as it is, beside moi's own: moi removes nothing it did not make without a question at a terminal. `docker rm -f {container}` removes it; its data stays where it is."
        ));
        return;
    }
    let dir = docker.container(container).ok().and_then(|c| Docker::compose_dir(&c));
    match docker.stop(container).and_then(|()| docker.remove_container_only(container)) {
        Ok(()) => s.changed(
            Change::new(
                Place::Server,
                format!("the container {container}"),
                format!("you said that moi's own {} replaces it", offer.app),
            )
            .before(format!("{}, not moi's", offer.app))
            .after(format!("stopped and removed. {}", offer.data))
            .undo(match dir {
                Some(dir) => crate::undo::command(crate::undo::Action::Compose { dir }),
                None => "none from moi: it was not made from a Compose project moi knows of; its data is where it was"
                    .to_string(),
            }),
        ),
        Err(e) => s.tell(&format!("The container {container} could not be removed ({e}): it stays.")),
    }
}

/// Every app in use that is the owner's and does not fit, as it stands now.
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

/// Look at the apps in use and store which of the owner's do not fit and were not decided about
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

/// What waits for the owner's answer, as the last look stored it (moi's screen: it asks nothing).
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
            crate::init::groups::ask_one(host, paths, offer.group, out)?;
        }
    }
    Ok(())
}
