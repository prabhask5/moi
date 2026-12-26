//! moi's cards in Homepage: one for every name on the LAN, kept by the daemon's look at the names
//! and by `moi init` at once.
//!
//! Spec: ARCHITECTURE.md § Homepage cards. Whose card it is: one with a `container:` line for a
//! container that has a name on the LAN is moi's, wherever it stands; for what is not a container
//! (DevRex, devbox's editor, a swarm service's task) one whose address is the name moi made. Every other
//! card is the user's and is never added, changed or brought back.

use std::collections::BTreeMap;
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::services::{self, Card, Services};
use super::{Config, Error, GROUP, Homepage};
use crate::apps;
use crate::docker::Docker;
use crate::host::Host;
use crate::proxy;
use crate::routes::{Book, Cx, unix};
use crate::state::db::Db;
use crate::talk::{Change, Place, changed};

/// The setting of `moi.db` that holds the [`Record`].
pub const KEY: &str = "homepage.cards";

/// A card moi looks after, as the last look left it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// The container it is the card of; empty for what is not a container.
    #[serde(default)]
    pub container: String,
    /// The name on the LAN it opens.
    pub name: String,
    /// moi wrote it (and did not find it there).
    #[serde(default)]
    pub added: bool,
}

/// What `moi.db` remembers of the cards: which ones the last look took for moi's, so that a card
/// goes with its name, and why they could not be written, for the screen.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Record {
    #[serde(default)]
    pub cards: Vec<Kept>,
    /// The container of the Homepage they are in.
    #[serde(default)]
    pub homepage: Option<String>,
    /// Why moi cannot write its cards.
    #[serde(default)]
    pub problem: Option<String>,
    /// Since when.
    #[serde(default)]
    pub since: i64,
    #[serde(default)]
    pub looked: i64,
    /// The names whose card of the user's names another container, which the user was asked about
    /// once: asked again only when the card changes.
    #[serde(default)]
    pub asked: Vec<String>,
    /// By a name at home: where Homepage's own container was last asked to reach what answers it.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub reached: BTreeMap<String, Reached>,
    /// What `moi.db` held when this was loaded (`state::record`): no part of the record.
    #[serde(skip)]
    pub base: crate::state::record::Base,
}

/// The addresses moi tried from inside Homepage's container for one name, and the first that answered.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Reached {
    pub tried: Vec<String>,
    pub at: Option<String>,
    /// When (unix seconds).
    pub when: i64,
}

/// How long addresses that did not answer from inside Homepage are left before they are tried again.
const TRY_AGAIN: i64 = 3600;

/// The first of `addresses` that answers from inside Homepage's own container (`wget`, which its
/// image has, run there through Docker): the only honest test that Homepage can ask it, since its
/// container may be on other networks than the proxy and resolves names its own way. Tried once
/// for the same addresses, and again after [`TRY_AGAIN`] while none answered.
fn reached_from(
    cx: &Cx<'_>,
    docker: &Docker,
    homepage: &str,
    name: &str,
    addresses: Vec<String>,
    record: &mut Record,
) -> Option<String> {
    let now = crate::routes::unix(cx.host.as_ref());
    if let Some(known) = record.reached.get(name)
        && known.tried == addresses
        && (known.at.is_some() || (0..TRY_AGAIN).contains(&(now - known.when)))
    {
        return known.at.clone();
    }
    let answers = |address: &String| {
        let asked = ["wget", "-q", "-T", "5", "-O", "/dev/null", address.as_str()];
        docker.exec(homepage, &asked, &crate::docker::ExecOptions::default()).is_ok_and(|out| out.success())
    };
    let at = addresses.iter().find(|address| answers(address)).cloned();
    record.reached.insert(name.to_string(), Reached { tried: addresses, at: at.clone(), when: now });
    at
}

impl Record {
    pub fn load(db: &Db) -> Self {
        crate::state::record::load(db, KEY, |record: &Self| &record.base)
    }

    /// The daemon's look and the user's answers both save it: what another saved since this one
    /// was loaded stays (`state::record::save`).
    pub fn save(&self, db: &Db) {
        crate::state::record::save(db, KEY, self, &self.base);
    }
}

/// A card that should be there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Want {
    /// Empty for what is not a container.
    pub container: String,
    /// The name on the LAN.
    pub name: String,
    pub title: String,
    pub icon: Option<String>,
    /// What Homepage asks instead of Docker, for what is not a container.
    pub monitor: Option<String>,
    /// The other containers of the same app (its Compose project): a card of the user's that names
    /// one of them is the app's card already.
    pub siblings: Vec<String>,
}

impl Want {
    fn address(&self) -> String {
        format!("http://{}", self.name)
    }

    fn is(&self, kept: &Kept) -> bool {
        if self.container.is_empty() {
            kept.container.is_empty() && kept.name == self.name
        } else {
            kept.container == self.container
        }
    }
}

/// Whether an address opens this name on the LAN: over plain HTTP, whatever path follows.
fn opens(address: &str, name: &str) -> bool {
    let Some(rest) = address.trim().strip_prefix("http://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    host.eq_ignore_ascii_case(name) || host.eq_ignore_ascii_case(&format!("{name}:80"))
}

/// What a look did to the text of `services.yaml`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Plan {
    pub text: String,
    /// By the card's name on the LAN.
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub addressed: Vec<String>,
    /// moi's own cards taken out because a card of the user's is the app's already.
    pub doubled: Vec<String>,
    pub kept: Vec<Kept>,
    /// Cards of the user's that moi counts as one of its names' but whose `container:` is another
    /// one's, so their status dot shows that container's state.
    pub wrong: Vec<Wrong>,
}

/// A card of the user's whose `container:` is not its name's container.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Wrong {
    /// The name on the LAN it opens.
    pub name: String,
    /// The card's own title.
    pub title: String,
    pub line: usize,
    /// What it names, and the container of the name: the app's title where the name is a swarm
    /// task's, whose container has another name after every update.
    pub has: String,
    pub want: String,
    /// Where a swarm task is asked instead: the card's `siteMonitor`.
    pub monitor: Option<String>,
    /// The name is a container's, which the card can name; not a swarm task's, DevRex's or the editor's.
    pub container: bool,
}

/// The cards of a kept one that are in the file: by its `container:` line, or by its address.
fn cards_of<'a>(services: &'a Services, container: &str, name: &str) -> Vec<&'a Card> {
    services
        .cards()
        .into_iter()
        .filter(|card| {
            if container.is_empty() {
                card.container.is_none() && card.address.as_deref().is_some_and(|a| opens(a, name))
            } else {
                card.container.as_deref() == Some(container)
            }
        })
        .collect()
}

/// The text with moi's cards as they should be: those of `before` that nothing wants any more are
/// taken out, a card of moi's with another address gets its name's, and what has no card gets one
/// in [`GROUP`]. Nothing else in the text changes. `server`: the Docker server's name in this
/// Homepage's `docker.yaml`.
pub fn plan(text: &str, wants: &[Want], before: &[Kept], server: Option<&str>) -> Result<Plan, services::Refused> {
    let mut plan = Plan { text: text.to_string(), ..Plan::default() };
    // what went: a card goes with its name
    for gone in before.iter().filter(|kept| !wants.iter().any(|want| want.is(kept))) {
        loop {
            let read = services::parse(&plan.text)?;
            let Some(line) = cards_of(&read, &gone.container, &gone.name).first().map(|card| card.line) else { break };
            plan.text = read.remove(line)?;
            if !plan.removed.contains(&gone.name) {
                plan.removed.push(gone.name.clone());
            }
        }
    }
    for want in wants {
        let was = before.iter().find(|kept| want.is(kept));
        let read = services::parse(&plan.text)?;
        let there: Vec<usize> = cards_of(&read, &want.container, &want.name).iter().map(|card| card.line).collect();
        // a card of the user's that opens the same name, or names another container of the same app,
        // is the app's card: moi adds none, takes its own out where it added one, and changes nothing of
        // the user's (else an app is there twice: the user's card naming its database, moi's its gateway)
        // (only the user's: a card moi added, before or in this plan, for a sibling is not one)
        let mine: Vec<usize> = before
            .iter()
            .chain(plan.kept.iter())
            .filter(|kept| kept.added)
            .flat_map(|kept| cards_of(&read, &kept.container, &kept.name).into_iter().map(|card| card.line))
            .collect();
        let theirs = read.cards().into_iter().any(|card| {
            !there.contains(&card.line)
                && !mine.contains(&card.line)
                && (card.address.as_deref().is_some_and(|a| opens(a, &want.name))
                    || card.container.as_ref().is_some_and(|c| want.siblings.contains(c)))
        });
        if theirs {
            // the user's card that opens the name, naming another container than the name's
            // (a swarm task's name too, which has no container to name: a card for such a name
            // that says another `container:` is asked about as well).
            // Whatever Homepage can reach: the question is which container the card shows, and what
            // it can be set to is found when it is asked ([`Fix`])
            for card in read.cards() {
                if !there.contains(&card.line)
                    && !mine.contains(&card.line)
                    && card.address.as_deref().is_some_and(|a| opens(a, &want.name))
                    && let Some(has) =
                        card.container.as_ref().filter(|c| **c != want.container && !want.siblings.contains(c))
                {
                    plan.wrong.push(Wrong {
                        name: want.name.clone(),
                        title: card.name.clone(),
                        line: card.line,
                        has: has.clone(),
                        want: if want.container.is_empty() { want.title.clone() } else { want.container.clone() },
                        monitor: want.monitor.clone().filter(|_| want.container.is_empty()),
                        container: !want.container.is_empty(),
                    });
                }
            }
            if was.is_some_and(|kept| kept.added) {
                for line in there.into_iter().rev() {
                    plan.text = services::parse(&plan.text)?.remove(line)?;
                }
                plan.doubled.push(want.name.clone());
            }
            continue;
        }
        if there.is_empty() {
            let card = Card {
                name: want.title.clone(),
                icon: want.icon.clone(),
                address: Some(want.address()),
                container: (!want.container.is_empty()).then(|| want.container.clone()),
                server: server.filter(|_| !want.container.is_empty()).map(str::to_string),
                site_monitor: want.monitor.clone(),
                line: 0,
            };
            plan.text = read.add(GROUP, &card)?;
            plan.added.push(want.name.clone());
            plan.kept.push(Kept { container: want.container.clone(), name: want.name.clone(), added: true });
            continue;
        }
        // its address, and nothing else of it: name, icon, place and text are the user's once it is
        // there. From the last card up: an address that becomes a card's first line moves the lines
        // below it, and those are done by then
        for line in there.into_iter().rev() {
            let read = services::parse(&plan.text)?;
            let Some(card) = read.cards().into_iter().find(|card| card.line == line) else { continue };
            if card.address.as_deref().is_some_and(|a| opens(a, &want.name)) {
                continue;
            }
            plan.text = read.set_address(line, &want.address())?;
            if !plan.addressed.contains(&want.name) {
                plan.addressed.push(want.name.clone());
            }
        }
        plan.kept.push(Kept {
            container: want.container.clone(),
            name: want.name.clone(),
            added: was.is_some_and(|kept| kept.added),
        });
    }
    Ok(plan)
}

/// The Homepage moi writes its cards into: the one moi installed where it runs, else the first by
/// name whose configuration is in a directory of this server, else the first.
pub fn find(docker: &Docker) -> Result<Option<Homepage>, String> {
    let mut found = super::find(docker).map_err(|e| format!("Docker does not answer: {e}"))?;
    found.sort_by(|a, b| a.container.cmp(&b.container));
    let rank = |homepage: &Homepage| match (&homepage.config, homepage.container == super::CONTAINER) {
        (Config::Inside, _) => 2,
        (_, true) => 0,
        _ => 1,
    };
    found.sort_by_key(rank);
    Ok(found.into_iter().next())
}

/// The cards the names of the book want, in name order. `homepage`: the container the cards go
/// into, which gets no card of itself.
pub fn wants(cx: &Cx<'_>, docker: &Docker, book: &Book, homepage: &str) -> Vec<Want> {
    // where the proxy reaches the server itself, asked once: what is not a container is asked there
    let mut server: Option<Option<String>> = None;
    let mut at_server = || server.get_or_insert_with(|| server_address(cx, docker)).clone();
    let mut wants = Vec::new();
    let mut record = Record::load(cx.db);
    let tried = record.reached.clone();
    let mut by_name = Vec::new();
    let before = record.cards.clone();
    let ending = &cx.loaded.config.routes.ending;
    // the containers of each Compose project: a card of the user's for one of them is the app's
    let listed = docker.containers(true).unwrap_or_default();
    let project = |c: &serde_json::Value| c["Labels"]["com.docker.compose.project"].as_str().map(str::to_string);
    let name_of =
        |c: &serde_json::Value| c["Names"][0].as_str().unwrap_or_default().trim_start_matches('/').to_string();
    let siblings = |container: &str| -> Vec<String> {
        let Some(mine) = listed.iter().find(|c| name_of(c) == container).and_then(project) else { return Vec::new() };
        listed.iter().filter(|c| project(c).as_deref() == Some(&mine)).map(name_of).filter(|n| n != container).collect()
    };
    for entry in book.names.iter().filter(|e| !e.public) {
        if book.no_card.contains(&entry.container) || entry.container == homepage {
            continue;
        }
        // a card follows a name once it is in force: its route answers, and AdGuard Home sends the
        // house to it. Until then a card keeps the name it had, and a new one waits
        let in_force = entry.problem.is_none() && crate::house::answers_at_home(cx.db, ending, &entry.name);
        let name = if in_force {
            entry.name.clone()
        } else {
            // a container's card is known by its container, a swarm task's by its address
            let had = before.iter().find(|k| {
                if entry.task { k.container.is_empty() && k.name == entry.name } else { k.container == entry.container }
            });
            match had {
                Some(had) => had.name.clone(),
                None => continue,
            }
        };
        let app = apps::APPS.iter().find(|app| app.name == entry.app);
        wants.push(Want {
            // a swarm task's container name changes with every update: its card is known by its address
            container: if entry.task { String::new() } else { entry.container.clone() },
            name,
            title: entry.app.clone(),
            icon: app.map(|app| format!("{}.png", app.icon)),
            // the task is reached on the server's port, and asked there
            siblings: if entry.task { Vec::new() } else { siblings(&entry.container) },
            monitor: match &entry.to {
                proxy::To::Host { port } if entry.task => {
                    let health = if entry.health.is_empty() { "/" } else { &entry.health };
                    at_server().map(|address| format!("http://{address}:{port}{health}"))
                }
                // a task its route reaches by its service's name publishes no port of the server:
                // it is asked by that name where Homepage's container is on its network, else by
                // its name at home, whichever answers from inside that container (seen on a real
                // server: without an address, a card of the user's for it was never compared)
                proxy::To::Container { name: service, port } if entry.task => {
                    let health = if entry.health.is_empty() { "/" } else { &entry.health };
                    let addresses =
                        vec![format!("http://{service}:{port}{health}"), format!("http://{}{health}", entry.name)];
                    by_name.push(entry.name.clone());
                    reached_from(cx, docker, homepage, &entry.name, addresses, &mut record)
                }
                // a container's card names its container, and a redirect answers nothing to ask
                proxy::To::Host { .. } | proxy::To::Container { .. } | proxy::To::Redirect(_) => None,
            },
        });
    }
    record.reached.retain(|name, _| by_name.contains(name));
    if record.reached != tried {
        record.save(cx.db);
    }
    wants.extend(gateway(cx, book, at_server));
    wants
}

/// The cards of DevRex and devbox's editor: each opens its name at home while `moi devbox up` keeps
/// that name (ARCHITECTURE.md § The house), and asks the gateway's own health address, on the network
/// where the proxy reaches this server: not through Cloudflare, and it never wakes the VM.
fn gateway(cx: &Cx<'_>, book: &Book, at_server: impl FnOnce() -> Option<String>) -> Vec<Want> {
    use crate::house::Gateway;
    let kept = crate::house::kept(cx.db);
    let names: Vec<(Gateway, String)> = Gateway::BOTH
        .into_iter()
        .filter(|which| !book.no_card.iter().any(|subject| subject == crate::devbox::app(*which)))
        .filter_map(|which| Some((which, kept.gateway(which)?.clone())))
        .collect();
    if names.is_empty() {
        return Vec::new();
    }
    let port = crate::devbox::host_config(cx.host.as_ref(), &cx.loaded.config).and_then(|found| {
        let port_of = |url: &str| url.trim_end_matches('/').rsplit(':').next()?.parse::<u16>().ok();
        let text = |table: &str, key: &str| found.get(table)?.get(key)?.as_str().map(str::to_string);
        text("gateway", "listen")
            .as_deref()
            .and_then(port_of)
            .or_else(|| text("routing", "service_url").as_deref().and_then(port_of))
    });
    let monitor = port.and_then(|port| at_server().map(|address| format!("http://{address}:{port}/__devbox/health")));
    names
        .into_iter()
        .map(|(which, name)| Want {
            container: String::new(),
            name,
            title: crate::devbox::app(which).to_string(),
            icon: Some(if which == Gateway::Dev { "mdi-robot" } else { "vscode.png" }.to_string()),
            monitor: monitor.clone(),
            siblings: Vec::new(),
        })
        .collect()
}

/// The server's address on the network where the proxy reaches it.
fn server_address(cx: &Cx<'_>, docker: &Docker) -> Option<String> {
    let found = proxy::find(cx.host, docker).into_iter().next()?;
    let container = docker.container(&found.container).ok()?;
    proxy::host_network(docker, &container).ok().flatten().map(|(_, address)| address)
}

/// What a look at the cards did.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Synced {
    /// The container of the Homepage; `None`: none runs.
    pub homepage: Option<String>,
    pub added: Vec<String>,
    pub removed: Vec<String>,
    pub addressed: Vec<String>,
    pub doubled: Vec<String>,
    /// How many cards moi looks after.
    pub cards: usize,
    /// Why the cards could not be written.
    pub problem: Option<String>,
    /// Where the file is kept as it was before a card was taken out of it.
    pub archived: Option<PathBuf>,
}

impl Synced {
    /// What is left to say for a log or a command's output: why the cards could not be written.
    /// Each card added, removed or given its name's address is recorded as a change
    /// (`crate::talk`) when it happens, so `None` when the look went through.
    pub fn summary(&self) -> Option<String> {
        self.problem.as_ref().map(|why| {
            format!("moi cannot write its cards into Homepage, so its page does not follow your apps' names: {why}")
        })
    }
}

/// Keep the file as it was, where nobody but root reads it: widget keys stand in it.
fn archive(cx: &Cx<'_>, now: i64, text: &str) -> Result<PathBuf, String> {
    let dir = cx.state.archive().join("homepage").join(crate::archive::stamp_at(now));
    let file = dir.join("services.yaml");
    cx.host.create_dir_all(&dir, 0o700).map_err(|e| format!("cannot create {}: {e}", dir.display()))?;
    cx.host.write(&file, text.as_bytes(), 0o600).map_err(|e| format!("cannot write {}: {e}", file.display()))?;
    Ok(file)
}

/// Each card added, removed or given its name's address, as a change of Homepage's.
fn record_changes(host: &dyn Host, homepage: &Homepage, wants: &[Want], before: &[Kept], synced: &Synced) {
    let file = homepage.path().map(|p| p.display().to_string()).unwrap_or_else(|_| "services.yaml".to_string());
    let of = |name: &str| {
        wants
            .iter()
            .find(|want| want.name == name)
            .map(|want| if want.container.is_empty() { want.title.clone() } else { want.container.clone() })
            .or_else(|| before.iter().find(|kept| kept.name == name).map(|kept| kept.container.clone()))
            .filter(|what| !what.is_empty())
            .unwrap_or_else(|| name.to_string())
    };
    for name in &synced.added {
        changed(
            host,
            Change::new(
                Place::Homepage,
                format!("card {name}"),
                format!("{} has the name {name} at home, and every app with one gets a card", of(name)),
            )
            .before(format!("none: {file} had no card opening http://{name}"))
            .after(format!("a card in the group {GROUP} of {file}, opening http://{name}"))
            .undo(format!("`moi route edit {name} --homepage no` takes it away, and moi makes none again")),
        );
    }
    for name in &synced.removed {
        let mut change = Change::new(
            Place::Homepage,
            format!("card {name}"),
            format!("nothing of yours is called {name} at home any more, and a card goes with its name"),
        )
        .before(format!("a card in {file}, opening http://{name}"));
        if let Some(copy) = &synced.archived {
            change = change.copy(copy.display().to_string()).undo(crate::undo::file(&file, Some(copy)));
        }
        changed(host, change);
    }
    for name in &synced.doubled {
        changed(
            host,
            Change::new(
                Place::Homepage,
                format!("card {name}"),
                format!("a card of yours is {}'s already (it opens http://{name}, or names a container of the same app), so moi's second one goes", of(name)),
            )
            .before(format!("two cards opening http://{name}: yours, and moi's in the group {GROUP} of {file}"))
            .after("yours only, as it was")
            .undo("none needed: your card stays as it was, and if it goes, moi's next look adds its own again"),
        );
    }
    for name in &synced.addressed {
        changed(
            host,
            Change::new(
                Place::Homepage,
                format!("card {name}"),
                format!(
                    "the card of {} opened another address, and a card of moi's opens its app's name at home",
                    of(name)
                ),
            )
            .before("another address")
            .after(format!("it opens http://{name}; its name, icon and place stay as they were"))
            .undo(format!(
                "`moi route edit {name} --homepage no`: moi then leaves the card alone, and its address is yours to set"
            )),
        );
    }
}

fn write(cx: &Cx<'_>, homepage: &Homepage, wants: &[Want], before: &[Kept], now: i64) -> Result<Synced, String> {
    let host: &dyn Host = cx.host.as_ref();
    let text = homepage.text(host).map_err(|e| e.to_string())?;
    let path = |reason| Error::Refused { path: homepage.path().unwrap_or_default(), reason }.to_string();
    let mut plan = plan(&text, wants, before, homepage.docker_server(host).as_deref()).map_err(path)?;
    let fixed = set_right(cx, homepage, &mut plan, now);
    let mut synced = Synced {
        homepage: Some(homepage.container.clone()),
        cards: plan.kept.len(),
        added: plan.added,
        removed: plan.removed,
        addressed: plan.addressed,
        doubled: plan.doubled,
        ..Synced::default()
    };
    if plan.text != text {
        // a card that goes may hold what the user wrote into it: the file as it was is kept
        if !synced.removed.is_empty() || !synced.doubled.is_empty() {
            synced.archived = Some(archive(cx, now, &text)?);
        }
        homepage.replace(host, &text, &plan.text).map_err(|e| e.to_string())?;
        record_changes(host, homepage, wants, before, &synced);
    }
    let mut record = Record::load(cx.db);
    record.cards = plan.kept;
    for asked in fixed {
        if !record.asked.contains(&asked) {
            record.asked.push(asked);
        }
    }
    record.save(cx.db);
    Ok(synced)
}

/// What a card of the user's that names another container than its name's can be set to.
enum Fix {
    /// The container of the name; for a swarm service its service's name, where this Homepage's
    /// `docker.yaml` asks the swarm.
    Container(String),
    /// An address of it that answers from inside Homepage's container, as the card's `siteMonitor`.
    Monitor(String),
    /// Neither: the `container:` line goes, for a dot of another container tells nothing of this one.
    Off,
}

/// Ask once, at a terminal, whether a card of the user's that names another container than its
/// name's is set right; a yes changes that one line, with the file kept. Returns the names asked
/// about, which are not asked about again.
fn set_right(cx: &Cx<'_>, homepage: &Homepage, plan: &mut Plan, now: i64) -> Vec<String> {
    let host = cx.host.as_ref();
    let asked = Record::load(cx.db).asked;
    let mut done = Vec::new();
    if !host.at_terminal() {
        return done;
    }
    let file = homepage.path().map(|p| p.display().to_string()).unwrap_or_else(|_| "services.yaml".to_string());
    let book = Book::load(cx.db);
    for wrong in plan.wrong.clone() {
        let key = format!("{}={}", wrong.name, wrong.has);
        if asked.contains(&key) {
            continue;
        }
        let fix = match (&wrong.monitor, book.entry(&wrong.name)) {
            _ if wrong.container => Fix::Container(wrong.want.clone()),
            (Some(monitor), _) => Fix::Monitor(monitor.clone()),
            (None, Some(entry)) if entry.task && homepage.swarm(host) => Fix::Container(match &entry.to {
                proxy::To::Container { name, .. } => name.clone(),
                proxy::To::Host { .. } | proxy::To::Redirect(_) => entry.container.clone(),
            }),
            (None, _) => Fix::Off,
        };
        let service = book.entry(&wrong.name).is_some_and(|entry| entry.task);
        let question = match &fix {
            Fix::Off => crate::talk::Question::yes_no(
                format!("The card \"{}\" in {file}", wrong.title),
                "Take its `container:` line off?",
                format!("the card stays as it is, its dot showing {}; moi does not ask again", wrong.has),
            )
            .now(format!(
                "it opens http://{}, which is {}'s name at home, and says `container: {}`, so its dot shows {}'s state. {} is no container Homepage can show: {}, and no address of it answers from inside Homepage's container",
                wrong.name,
                wrong.want,
                wrong.has,
                wrong.has,
                wrong.want,
                if service {
                    "it runs as a swarm service, whose container has another name after every update, and this Homepage's `docker.yaml` does not ask the swarm (`swarm: true`)"
                } else {
                    "it does not run in one"
                }
            ))
            .yes(format!(
                "moi takes the line `container: {}` off that card, so it shows no other container's state; nothing else of the card changes, and the file as it was is kept in moi's archive",
                wrong.has
            )),
            Fix::Container(service) if *service != wrong.want => crate::talk::Question::yes_no(
                format!("The card \"{}\" in {file}", wrong.title),
                format!("Make its status dot show {}?", wrong.want),
                format!("the card stays as it is, its dot showing {}; moi does not ask again", wrong.has),
            )
            .now(format!(
                "it opens http://{}, which is {}'s name at home, and says `container: {}`, so its dot shows {}'s state. {} runs as the swarm service {service}, and this Homepage's `docker.yaml` asks the swarm (`swarm: true`)",
                wrong.name, wrong.want, wrong.has, wrong.has, wrong.want
            ))
            .yes(format!(
                "moi sets `container: {service}` in that card, the service's name, which Homepage shows in a swarm; nothing else of the card changes, and the file as it was is kept in moi's archive"
            )),
            Fix::Container(_) => crate::talk::Question::yes_no(
                format!("The card \"{}\" in {file}", wrong.title),
                format!("Make its status dot show {}?", wrong.want),
                format!("the card stays as it is, its dot showing {}; moi does not ask again", wrong.has),
            )
            .now(format!(
                "it opens http://{}, which is {}'s name at home, and says `container: {}`, so its dot shows {}'s state",
                wrong.name, wrong.want, wrong.has, wrong.has
            ))
            .yes(format!(
                "moi sets `container: {}` in that card, nothing else of it; the file as it was is kept in moi's archive",
                wrong.want
            )),
            // a swarm task has no container name that lasts: its card asks where the proxy reaches it
            Fix::Monitor(monitor) => crate::talk::Question::yes_no(
                format!("The card \"{}\" in {file}", wrong.title),
                format!("Make its status dot show {}?", wrong.want),
                format!("the card stays as it is, its dot showing {}; moi does not ask again", wrong.has),
            )
            .now(format!(
                "it opens http://{}, which is {}'s name at home, and says `container: {}`, so its dot shows {}'s state. {} runs as a swarm service, whose container has another name after every update",
                wrong.name, wrong.want, wrong.has, wrong.has, wrong.want
            ))
            .yes(format!(
                "moi replaces `container: {}` in that card with `siteMonitor: {monitor}`, so its dot shows whether {} answers; nothing else of the card changes, and the file as it was is kept in moi's archive",
                wrong.has, wrong.want
            )),
        }
        .undo(crate::undo::LISTED);
        // only an answer is remembered: a question nobody answered is asked again
        let Some(answer) = crate::talk::ask_yes_no(host, &question, true) else { continue };
        done.push(key);
        if !answer {
            continue;
        }
        let Ok(read) = services::parse(&plan.text) else { continue };
        let set = match &fix {
            Fix::Container(container) => read.set_container(wrong.line, container),
            Fix::Monitor(monitor) => read.monitor_instead(wrong.line, monitor),
            Fix::Off => read.without_container(wrong.line),
        };
        let Ok(text) = set else { continue };
        let Ok(copy) = archive(cx, now, &plan.text) else { continue };
        plan.text = text;
        changed(
            host,
            Change::new(
                Place::Homepage,
                format!("card \"{}\" (http://{})", wrong.title, wrong.name),
                format!("you said yes: its status dot showed {}, not {}, whose name it opens", wrong.has, wrong.want),
            )
            .before(format!("container: {}", wrong.has))
            .after(match &fix {
                Fix::Container(container) => format!("container: {container}"),
                Fix::Monitor(monitor) => format!("siteMonitor: {monitor}"),
                Fix::Off => "no `container:` line: the card shows no container's state".to_string(),
            })
            .copy(copy.display().to_string())
            .undo(crate::undo::file(&file, Some(&copy))),
        );
    }
    done
}

/// Put moi's cards right: one for every name on the LAN the book has, none for a name that went.
/// `None`: the user wants no Homepage, and nothing is read or touched. What it found is in the
/// record, for the screen.
pub fn keep(cx: &Cx<'_>, docker: &Docker) -> Option<Synced> {
    if !cx.loaded.config.homepage.on() {
        return None;
    }
    let now = unix(cx.host.as_ref());
    let mut record = Record::load(cx.db);
    let homepage = match find(docker) {
        Ok(Some(homepage)) => homepage,
        // none runs: its container is what a monitor watches, and the cards wait for it
        Ok(None) => {
            record.homepage = None;
            record.problem = None;
            record.looked = now;
            record.save(cx.db);
            return Some(Synced::default());
        }
        // an error is not "none": nothing is concluded from it
        Err(_) => return Some(Synced { homepage: record.homepage, cards: record.cards.len(), ..Synced::default() }),
    };
    // one of the user's that moi cannot write into, which stays as it is after the user's no:
    // nothing is tried, and nothing is a problem
    if !homepage.misfits().is_empty() && crate::fit::declined(cx.db, "homepage", &homepage.container) {
        record.homepage = Some(homepage.container.clone());
        record.problem = None;
        record.since = 0;
        record.looked = now;
        record.save(cx.db);
        return Some(Synced { homepage: Some(homepage.container), ..Synced::default() });
    }
    let book = Book::load(cx.db);
    let wants = wants(cx, docker, &book, &homepage.container);
    let result = write(cx, &homepage, &wants, &record.cards, now);
    // `write` stored the cards; the rest of the record is this look's
    let mut record = Record::load(cx.db);
    record.homepage = Some(homepage.container.clone());
    record.looked = now;
    let synced = match result {
        Ok(synced) => {
            record.problem = None;
            record.since = 0;
            synced
        }
        Err(why) => {
            if record.problem.is_none() {
                record.since = now;
            }
            record.problem = Some(why.clone());
            Synced {
                homepage: Some(homepage.container),
                cards: record.cards.len(),
                problem: Some(why),
                ..Synced::default()
            }
        }
    };
    record.save(cx.db);
    Some(synced)
}

/// The cards moi wrote itself, by their names on the LAN: what turning Homepage off offers to remove.
pub fn written(db: &Db) -> Vec<String> {
    Record::load(db).cards.into_iter().filter(|kept| kept.added).map(|kept| kept.name).collect()
}

/// Take the cards moi wrote out of the Homepage that runs, and forget every card: from here on they
/// are all the user's. `remove`: false only forgets. Returns the names whose cards went.
///
/// # Errors
/// The file could not be read or written; nothing is forgotten then.
pub fn give_up(cx: &Cx<'_>, docker: &Docker, remove: bool) -> Result<Vec<String>, String> {
    let record = Record::load(cx.db);
    let mine: Vec<Kept> = record.cards.iter().filter(|kept| kept.added).cloned().collect();
    let mut removed = Vec::new();
    if remove
        && !mine.is_empty()
        && let Some(homepage) = find(docker)?
    {
        let now = unix(cx.host.as_ref());
        removed = write(cx, &homepage, &[], &mine, now)?.removed;
    }
    Record::default().save(cx.db);
    Ok(removed)
}
