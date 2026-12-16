//! The names moi keeps, asked again as they are served: a name at home whose page answers on another
//! port than the one saved, a public name whose app answers its saved health path wrongly (ARCHITECTURE.md § Routes (Saved names are asked again)). `moi route add` and
//! `edit` check both before they save; a name saved before those checks existed, or one whose app
//! moved, is found here by the daemon's look and by `moi doctor`, and `moi doctor --fix` puts it
//! right after a question.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::{Book, To};
use crate::docker::Docker;
use crate::host::Host;
use crate::state::db::Db;

/// What the last look found (the `settings` table).
const KEPT: &str = "routes.wrong";

/// A name that does not work as it is saved.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wrong {
    pub name: String,
    /// What is wrong, in words.
    pub why: String,
    /// The change of `moi route edit` that puts it right, where moi found one that works: the flag
    /// and its value (`--port`, `8085`).
    pub fix: Option<(String, String)>,
    /// What the name does after that change (what its monitor checks), in words.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub says: String,
}

impl Wrong {
    /// The command that puts it right, or that shows where it stops.
    pub fn command(&self) -> String {
        match &self.fix {
            Some((flag, value)) => format!("moi route edit {} {flag} {value}", self.name),
            None => format!("moi route test {}", self.name),
        }
    }

    /// The line for the screen, `moi status` and `moi doctor`.
    pub fn line(&self) -> String {
        format!("{}: {}", self.name, self.why)
    }

    /// The fix as `moi route edit` takes it: its arguments after `route edit <name>`.
    pub fn args(&self) -> Option<Vec<String>> {
        self.fix.as_ref().map(|(flag, value)| vec![flag.clone(), value.clone()])
    }
}

/// What the daemon's last look found: nothing is asked again.
pub fn kept(db: &Db) -> Vec<Wrong> {
    db.setting(KEPT).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Ask every name in `book` as it is served, and store what does not work for [`kept`].
pub fn look(host: &Arc<dyn Host>, docker: &Docker, shared: Option<&str>, book: &Book, db: &Db) -> Vec<Wrong> {
    let containers = docker.containers_inspect().unwrap_or_default();
    // the container, or the running task of the service a route is keyed by
    let named = |container: &str| {
        let all = || containers.iter().filter(|c| super::lan::is_container(container, c));
        all().find(|c| c["State"]["Running"] == true).or_else(|| all().next())
    };
    let mut out = Vec::new();
    for entry in &book.names {
        let (container, port) = match &entry.to {
            To::Container { name, port } => (name.as_str(), port),
            // an app on the host's network is reached at this server's own address
            To::Host { port } if !entry.container.is_empty() => (entry.container.as_str(), port),
            _ => continue,
        };
        let Some(c) = named(container) else { continue };
        if entry.public {
            let behind = super::Behind::of(docker, container);
            // the key the app publishes, read from it now: never kept by moi
            let key = if entry.key {
                match behind.key() {
                    Ok(Some(key)) => Some(key),
                    found => {
                        let why = match found {
                            Err(why) => why,
                            _ => format!("{} publishes no key now", entry.app),
                        };
                        let after = super::Entry { key: false, ..entry.clone() };
                        out.push(Wrong {
                            name: entry.name.clone(),
                            why: format!("its monitor is to send {}'s publishable key, and {why}", entry.app),
                            fix: Some(("--health-key".to_string(), "none".to_string())),
                            says: super::monitor_words(&after, None),
                        });
                        continue;
                    }
                }
            } else {
                None
            };
            if entry.health.is_empty() {
                continue;
            }
            let header = key.as_ref().map(|(h, k)| (*h, k.as_str()));
            // an app that does not answer at all is down, which its monitor says: here only a path
            // that it answers wrongly
            let Err(super::Health::Wrong(why)) = super::health_answers(
                host,
                docker,
                shared,
                &entry.to,
                &entry.name,
                &entry.app,
                &entry.health,
                entry.keyword.as_deref(),
                header,
            ) else {
                continue;
            };
            let offer = super::offer(host, docker, shared, entry, &why);
            out.push(Wrong {
                name: entry.name.clone(),
                why: format!("its health path {} does not work through moi's route: {why}", entry.health),
                fix: Some((offer.flag.to_string(), offer.value.clone())),
                says: offer.says,
            });
        } else {
            let Some(at) = super::lan::address(c) else { continue };
            // on the host's network the port may be the reverse proxy's own, which answers the name by
            // sending it back to itself: there the app is asked by its address alone
            let asked = if matches!(entry.to, To::Host { .. }) { at.clone() } else { entry.name.clone() };
            if super::lan::page(host, &at, *port, &asked) {
                continue;
            }
            let sockets = crate::sockets::listening(host.as_ref());
            let id = c["Id"].as_str().unwrap_or_default();
            let mut ports = super::lan::exposed(c);
            ports.extend(crate::sockets::of_container(host.as_ref(), &sockets, id));
            // where the app's own settings, or the table, say its page is
            if let Some(app) = crate::apps::lookup(c["Config"]["Image"].as_str().unwrap_or_default()) {
                ports.extend(app.port_written(host.as_ref(), c));
                ports.push(app.port_in(&c["Config"]["Env"]));
                ports.extend(app.ports.iter().copied());
            }
            ports.sort_unstable();
            ports.dedup();
            let fix = ports
                .into_iter()
                .filter(|p| p != port)
                .find(|p| super::lan::page(host, &at, *p, &asked))
                .map(|p| ("--port".to_string(), p.to_string()));
            // no page on any port is an app that is down, which its monitor says: here only a port
            // that is not the page's
            let Some((flag, found)) = fix else { continue };
            out.push(Wrong {
                name: entry.name.clone(),
                why: format!(
                    "{container} has no page on port {port}, where the name leads: its page answers on port {found}"
                ),
                says: format!("{} leads to port {found} of {container}, where its page answers", entry.name),
                fix: Some((flag, found)),
            });
        }
    }
    if let Ok(text) = serde_json::to_string(&out) {
        db.set_setting(KEPT, &text);
    }
    out
}
