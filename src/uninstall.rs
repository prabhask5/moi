//! `moi uninstall`, beyond moi itself: one question for each thing moi made outside itself, asked
//! after the service is gone so that the daemon makes nothing again meanwhile
//! (ARCHITECTURE.md § The whole (Uninstall)). Enter keeps; without a terminal everything is kept and said. What moi did
//! not make is never touched: every piece is found by its record in `moi.db` or its mark, as the
//! command that made it finds it.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use crate::config::Loaded;
use crate::docker::Docker;
use crate::host::{Cmd, Host};
use crate::routes::{Book, Cx};
use crate::state::StateDir;

/// How long a question waits for its answer.
const WAIT: Duration = Duration::from_secs(300);

/// What uninstall did beyond moi itself, and what it kept, in words.
#[derive(Debug, Default)]
pub struct Outside {
    pub removed: Vec<String>,
    pub kept: Vec<String>,
}

impl Outside {
    fn did(&mut self, lines: impl IntoIterator<Item = String>) {
        self.removed.extend(lines);
    }

    fn failed(&mut self, what: &str, why: impl std::fmt::Display) {
        self.kept.push(format!("{what} (NOT removed: {why})"));
    }
}

/// One yes or no; Enter, anything but `y` and no terminal keep. With `typed`, only that word removes.
fn ask(host: &dyn Host, question: &str, typed: Option<&str>) -> bool {
    if !host.at_terminal() {
        return false;
    }
    let prompt = match typed {
        Some(word) => format!("{question}\nType {word} to delete it, or Enter to keep it: "),
        None => format!("{question} [y/N] "),
    };
    let answer = host.ask(&prompt, WAIT).ok().flatten().unwrap_or_default();
    match typed {
        Some(word) => answer.trim() == word,
        None => matches!(answer.trim(), "y" | "Y" | "yes"),
    }
}

/// The apps moi installs, each a Compose project of its own: where, how moi's own is known, and its data.
struct App {
    name: &'static str,
    dir: &'static str,
    ours: fn(&dyn Host) -> bool,
    /// What goes when it goes, said in the question.
    means: &'static str,
}

const APPS: [App; 4] = [
    App {
        name: "Uptime Kuma",
        dir: crate::monitors::install::DIR,
        ours: crate::monitors::install::installed,
        means: "every monitor's history and the status page go with its data",
    },
    App {
        name: "AdGuard Home",
        dir: crate::house::DIR,
        ours: crate::init::adguard::installed,
        means: "the devices at home that ask it for names, or for addresses, ask nobody once it is gone: give the router its DNS (and DHCP) back first, on its page (the address in a browser at home, often on a sticker on the router): DNS server automatic, and its DHCP on if AdGuard Home handed out the addresses",
    },
    App {
        name: "Homepage",
        dir: crate::homepage::first::DIR,
        ours: crate::homepage::install::installed,
        means: "its configuration in the directory is yours to keep",
    },
    App {
        name: "Beszel's hub",
        dir: crate::beszel::install::DIR,
        ours: crate::beszel::install::installed,
        means: "every system's history goes with its data",
    },
];

/// Ask about everything moi made outside itself, and remove what the owner says. `loaded` is `None`
/// when the configuration does not load: then moi cannot reach what it made, and says so.
pub fn outside(host: &Arc<dyn Host>, loaded: Option<&Loaded>, state: &StateDir) -> Outside {
    let mut out = Outside::default();
    let h = host.as_ref();
    let (Some(loaded), true) = (loaded, h.exists(state.root())) else {
        return out;
    };
    let Ok(db) = state.open_db(h) else { return out };
    let cx = Cx { host, loaded, state, db: &db };
    let docker = Docker::new(Arc::clone(host));
    if !h.at_terminal() {
        if !anything(&cx) {
            return out;
        }
        out.kept.push(
            "what moi made outside itself (nobody at a terminal to ask: run `moi uninstall` at one to remove it)"
                .to_string(),
        );
        return out;
    }
    names(&cx, &docker, &mut out);
    cloudflare(&cx, &mut out);
    buckets(&cx, &mut out);
    kuma(&cx, &mut out);
    beszel(&cx, &mut out);
    homepage_cards(&cx, &docker, &mut out);
    rewrites(&cx, &docker, &mut out);
    router(&cx, &mut out);
    firewall(&cx, &mut out);
    apps(&cx, &mut out);
    out
}

/// Whether moi wrote down anything it made outside itself: the records the questions below go by.
fn anything(cx: &Cx<'_>) -> bool {
    let h = cx.host.as_ref();
    let house = crate::house::kept(cx.db);
    let pieces = crate::cloudflare::pieces::Pieces::load(cx.db);
    let alerts = crate::monitors::alerts::made(cx.db);
    !Book::load(cx.db).names.is_empty()
        || house.code.is_some()
        || !house.rewrites.is_empty()
        || !crate::certificate::kept(cx.db).names.is_empty()
        || pieces.tunnel.is_some()
        || !pieces.wildcards.is_empty()
        || !crate::cloudflare::r2::Buckets::load(cx.db).made().is_empty()
        || !crate::monitors::bindings(cx.db).unwrap_or_default().is_empty()
        || alerts.email.is_some()
        || alerts.phone.is_some()
        || cx.db.setting(crate::monitors::page::MADE).is_some()
        || h.exists(Path::new(crate::beszel::agent::UNIT))
        || crate::beszel::relay::there(h)
        || !crate::homepage::cards::written(cx.db).is_empty()
        || crate::devbox::router::kept(cx.db).made.is_some()
        || APPS.iter().any(|app| (app.ours)(h))
}

/// Public names, the names at home, `code.<ending>` and the certificate: all of them in the proxy.
fn names(cx: &Cx<'_>, docker: &Docker, out: &mut Outside) {
    let h = cx.host.as_ref();
    let book = Book::load(cx.db);
    let public: Vec<String> = book.names.iter().filter(|e| e.public).map(|e| e.name.clone()).collect();
    let home: Vec<String> = book.names.iter().filter(|e| !e.public).map(|e| e.name.clone()).collect();
    let code = crate::house::kept(cx.db).code;
    let certificate = crate::certificate::kept(cx.db);
    if public.is_empty() && home.is_empty() && code.is_none() && certificate.names.is_empty() {
        return;
    }
    let opened = match crate::routes::open(cx, docker, false) {
        Ok(opened) => opened,
        Err(why) => {
            out.failed("moi's names in the proxy", why);
            return;
        }
    };
    for name in &public {
        if ask(
            h,
            &format!("Take the public name {name} away (its route, its DNS record and its sign-in at Cloudflare)?"),
            None,
        ) {
            match crate::routes::public::remove(cx, &opened, name, false) {
                Ok(lines) => out.did(lines),
                Err(why) => out.failed(name, why),
            }
        } else {
            out.kept.push(format!("{name} (a public name)"));
        }
    }
    if !home.is_empty() {
        let shown = home.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
        let more = home.len().saturating_sub(4);
        let list = if more > 0 { format!("{shown} and {more} more") } else { shown };
        if ask(h, &format!("Take moi's {} names at home out of the proxy ({list})?", home.len()), None) {
            let mut book = Book::load(cx.db);
            for name in &home {
                match opened.proxy.remove(name) {
                    Ok(_) => {
                        book.names.retain(|e| &e.name != name);
                        out.removed.push(format!("{name} taken out of the proxy"));
                    }
                    Err(why) => out.failed(name, why),
                }
            }
            book.save(cx.db);
        } else {
            out.kept.push(format!("{} names at home in the proxy", home.len()));
        }
    }
    if let Some(code) = code {
        if ask(h, &format!("Take {code}, the editor's name at home, out of the proxy?"), None) {
            out.did(crate::house::code_remove(cx, docker));
        } else {
            out.kept.push(format!("{code} (the editor's name at home)"));
        }
    }
    if !certificate.names.is_empty() {
        let names = certificate.names.join(", ");
        if ask(h, &format!("Take the certificate for {names} out of the proxy and delete its files?"), None) {
            out.did(crate::certificate::remove(cx, docker));
        } else {
            out.kept.push(format!("the certificate for {names}"));
        }
    }
}

/// What is left at Cloudflare after the names: the domain's wildcard record, and SSH from anywhere with
/// the tunnel, its connector and the policy, which go with the tunnel's last name.
fn cloudflare(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let pieces = crate::cloudflare::pieces::Pieces::load(cx.db);
    for wildcard in pieces.wildcards.iter().filter(|w| !w.theirs && w.record.is_some()) {
        let domain = &wildcard.domain;
        if ask(
            h,
            &format!(
                "Delete the record *.{domain}, which leads every name without a record of its own to this server?"
            ),
            None,
        ) {
            match crate::routes::wildcard::remove(cx, domain) {
                Ok(lines) => out.did(lines),
                Err(why) => out.failed(&format!("*.{domain}"), why),
            }
        } else {
            out.kept.push(format!("*.{domain} (the wildcard record)"));
        }
    }
    if let Some(hostname) = crate::ssh::hostname_of(cx) {
        let over = h.env("SSH_CONNECTION").is_some();
        let warning = if over { " You are on SSH now: if it came through this name, the session ends." } else { "" };
        if ask(
            h,
            &format!(
                "Take SSH from anywhere away ({hostname}: the tunnel, its connector, the sign-in and the record)?{warning}"
            ),
            None,
        ) {
            match crate::ssh::down(cx, cx.loaded.config.cloudflare.api_token.clone(), false) {
                Ok(lines) => out.did(lines),
                Err(why) => out.failed(&hostname, why),
            }
        } else {
            out.kept.push(format!("{hostname} (SSH from anywhere, and the tunnel)"));
        }
    } else {
        tunnel(cx, out);
    }
}

/// moi's tunnel with no SSH name: made for the public names (`moi init` with a domain), it goes with
/// its connector once nothing of moi's leads through it any more, after a question.
fn tunnel(cx: &Cx<'_>, out: &mut Outside) {
    use crate::cloudflare::{Api, pieces, tunnel};
    let h = cx.host.as_ref();
    let server = cx.loaded.config.server.name.clone();
    let mut pieces = pieces::Pieces::load(cx.db);
    // a wildcard record moi meant to make and never made holds nothing at Cloudflare
    pieces.wildcards.retain(|w| w.theirs || w.record.is_some());
    if pieces.uses_tunnel() {
        if pieces.tunnel.is_some() {
            out.kept
                .push(format!("the tunnel {} (names of moi's still lead through it)", pieces::tunnel_name(&server)));
        }
        return;
    }
    if pieces.tunnel.is_none() && !tunnel::there(h) {
        return;
    }
    let name = pieces::tunnel_name(&server);
    if !ask(
        h,
        &format!("Take moi's Cloudflare Tunnel {name} away, with its connector {} on this server?", tunnel::SERVICE),
        None,
    ) {
        out.kept.push(format!("the tunnel {name} and its connector {}", tunnel::SERVICE));
        return;
    }
    let mut say = crate::ssh::Saying { dry_run: false, said: Vec::new() };
    let left = if pieces.tunnel.is_some() {
        match crate::cloudflare::token::stored(h, cx.loaded) {
            Some(secret) => {
                let api = Api::new(cx.host, secret);
                let id = pieces.account.clone();
                let account = pieces::Account { api: &api, id: &id, server: &server };
                crate::ssh::leave_tunnel(cx, &account, &mut pieces, &mut say)
            }
            None => Err(format!(
                "the Cloudflare API token is needed to remove what moi made there (secret {})",
                crate::cloudflare::token::SECRET
            )),
        }
    } else {
        // only the connector is left on this server: nothing at Cloudflare to ask about
        say.act(format!("stop and remove {}, the tunnel's secret and cloudflared", tunnel::SERVICE), || tunnel::down(h))
    };
    match left {
        Ok(()) => out.did(say.said),
        Err(why) => {
            out.did(say.said);
            out.failed(&name, why);
        }
    }
}

/// moi's own buckets: each with its size, deleted only after its name was typed.
fn buckets(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let buckets = crate::cloudflare::r2::Buckets::load(cx.db);
    let sizes = crate::cloudflare::r2::standing(cx.db).map(|view| view.buckets).unwrap_or_default();
    for (role, made) in buckets.made() {
        let name = made.name.clone();
        let size =
            sizes.get(&name).map_or_else(|| "its size is not known yet".to_string(), |b| crate::audit::human(*b));
        let question = format!(
            "The bucket {name} holds {role} ({size}). Deleting it deletes all of it, the backups' history included."
        );
        if !ask(h, &question, Some(&name)) {
            out.kept.push(format!("{name} (moi's bucket for {role})"));
            continue;
        }
        match crate::cloudflare::r2::setup::delete_made(cx.host, cx.loaded, cx.db, &name) {
            Ok(objects) => out.removed.push(format!("deleted the bucket {name} ({objects} objects)")),
            Err(why) => out.failed(&name, why),
        }
    }
}

/// moi's monitors, the notifications moi made and the status page, in the Kuma that runs.
fn kuma(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let config = &cx.loaded.config;
    if !config.monitors.kuma.enabled {
        return;
    }
    let bindings = crate::monitors::bindings(cx.db).unwrap_or_default();
    let made = crate::monitors::alerts::made(cx.db);
    let page = cx.db.setting(crate::monitors::page::MADE);
    if bindings.is_empty() && made.email.is_none() && made.phone.is_none() && page.is_none() {
        return;
    }
    let mut kuma = match crate::monitors::connect(cx.host, config) {
        Ok(kuma) => kuma,
        Err(why) => {
            out.failed("moi's monitors, notifications and status page in Uptime Kuma", why);
            return;
        }
    };
    let inventory = match kuma.refresh() {
        Ok(inventory) => inventory,
        Err(why) => {
            out.failed("moi's monitors in Uptime Kuma", why);
            return;
        }
    };
    let ours: Vec<(i64, String)> = inventory
        .monitors
        .iter()
        .filter(|m| matches!(m.whose(), crate::monitors::inventory::Whose::Moi(_)))
        .map(|m| (m.id, m.name.clone()))
        .collect();
    if !ours.is_empty() {
        if ask(h, &format!("Delete moi's {} monitors in Uptime Kuma, with their history?", ours.len()), None) {
            let mut gone = 0;
            for (id, name) in &ours {
                match kuma.delete(*id) {
                    Ok(()) => gone += 1,
                    Err(why) => out.failed(&format!("the monitor {name}"), why),
                }
            }
            let _ = cx.db.conn().execute("DELETE FROM monitor_bindings", []);
            out.removed.push(format!("deleted {gone} monitors of moi's in Uptime Kuma"));
        } else {
            out.kept.push(format!("moi's {} monitors in Uptime Kuma", ours.len()));
        }
    }
    let notifications = kuma.notifications().unwrap_or_default();
    for (id, what) in [(made.email, "email"), (made.phone, "phone")] {
        let Some(found) = id.and_then(|id| notifications.iter().find(|n| n.id == id)) else { continue };
        if ask(h, &format!("Delete the notification \"{}\" ({what}) that moi made in Uptime Kuma?", found.name), None) {
            match kuma.delete_notification(found.id) {
                Ok(()) => out.removed.push(format!("deleted the notification \"{}\"", found.name)),
                Err(why) => out.failed(&found.name, why),
            }
        } else {
            out.kept.push(format!("the notification \"{}\"", found.name));
        }
    }
    if let Some(slug) = page
        && kuma.status_page(&slug).ok().flatten().is_some()
    {
        if ask(h, &format!("Delete the status page /status/{slug} that moi made?"), None) {
            match kuma.delete_status_page(&slug) {
                Ok(()) => {
                    cx.db.unset_setting(crate::monitors::page::MADE);
                    out.removed.push(format!("deleted the status page /status/{slug}"));
                }
                Err(why) => out.failed(&format!("/status/{slug}"), why),
            }
        } else {
            out.kept.push(format!("the status page /status/{slug}"));
        }
    }
}

/// Beszel's agent on the server and the relay to the devbox, then this server and the devbox in the hub.
fn beszel(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let config = &cx.loaded.config;
    let there = h.exists(Path::new(crate::beszel::agent::UNIT)) || crate::beszel::relay::there(h);
    if !there {
        return;
    }
    if !ask(h, "Remove Beszel's agent on this server and the relay to the devbox?", None) {
        out.kept.push("Beszel's agent and relay".to_string());
        return;
    }
    let systems = ask(h, "Also take this server and the devbox out of the hub, with their history?", None);
    match crate::beszel::off(cx.host, config, cx.db, systems) {
        Ok(lines) => out.did(lines),
        Err(why) => out.failed("Beszel's agent and relay", why),
    }
}

/// The cards moi wrote into a Homepage that is not its own (its own goes whole with the app).
fn homepage_cards(cx: &Cx<'_>, docker: &Docker, out: &mut Outside) {
    let h = cx.host.as_ref();
    let written = crate::homepage::cards::written(cx.db);
    if written.is_empty() || crate::homepage::install::installed(h) {
        return;
    }
    if ask(h, &format!("Take the {} cards moi wrote out of Homepage?", written.len()), None) {
        match crate::homepage::cards::give_up(cx, docker, true) {
            Ok(names) => out.removed.push(format!("took {} cards out of Homepage", names.len())),
            Err(why) => out.failed("moi's cards in Homepage", why),
        }
    } else {
        out.kept.push(format!("{} cards in Homepage", written.len()));
    }
}

/// The rewrites moi made in an AdGuard Home that is not its own (its own goes whole with the app).
fn rewrites(cx: &Cx<'_>, docker: &Docker, out: &mut Outside) {
    let h = cx.host.as_ref();
    let kept = crate::house::kept(cx.db);
    if kept.rewrites.is_empty() || crate::init::adguard::installed(h) {
        return;
    }
    let names: Vec<&str> = kept.rewrites.iter().map(|(name, _)| name.as_str()).collect();
    if !ask(h, &format!("Take moi's rewrites out of AdGuard Home ({})?", names.join(", ")), None) {
        out.kept.push(format!("{} rewrites in AdGuard Home", names.len()));
        return;
    }
    match crate::house::rewrites_remove(cx, docker) {
        Ok(lines) => out.did(lines),
        Err(why) => out.failed("moi's rewrites in AdGuard Home", why),
    }
}

/// The router's port for devbox, which moi mapped over UPnP.
fn router(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let Some(made) = crate::devbox::router::kept(cx.db).made else { return };
    if ask(h, &format!("Take away the router's port {} that moi mapped to devbox?", made.port), None) {
        out.did(crate::devbox::router::close(cx.host, cx.db, false));
    } else {
        out.kept.push(format!("the router's port {} (UPnP)", made.port));
    }
}

/// The ports moi let in, in whichever firewall is in charge. Rules of the owner's are never touched.
fn firewall(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let Ok(ports) = crate::firewall::ports::ports(cx.host, &cx.loaded.config, cx.state, true) else { return };
    let opened = ports.opened().unwrap_or_default();
    if opened.is_empty() {
        return;
    }
    let list = opened.iter().map(|o| format!("{} ({})", o.port.what(), o.owner)).collect::<Vec<_>>().join(", ");
    let question = format!(
        "Close the ports moi let in through {}: {list}? What needs them stops answering from outside.",
        ports.name()
    );
    if !ask(h, &question, None) {
        out.kept.push(format!("the ports moi let in ({list})"));
        return;
    }
    let mut owners: Vec<&str> = opened.iter().map(|o| o.owner.as_str()).collect();
    owners.dedup();
    for owner in owners {
        match ports.set(owner, &[], true) {
            Ok(change) => out.removed.push(change.summary),
            Err(why) => out.failed(&format!("the ports of {owner}"), why),
        }
    }
}

/// The apps moi installed: the containers first, then, after its name was typed, the data.
fn apps(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    for app in APPS.iter().filter(|app| (app.ours)(h)) {
        if !ask(h, &format!("Remove {}, which moi installed in {} (its containers)?", app.name, app.dir), None) {
            out.kept.push(format!("{} in {}", app.name, app.dir));
            continue;
        }
        let down = Cmd::new("docker")
            .args(["compose", "--project-directory", app.dir, "down", "--remove-orphans"])
            .timeout(Duration::from_secs(600));
        match h.run(&down) {
            Ok(done) if done.status == 0 => {
                out.removed.push(format!("stopped and removed the containers of {}", app.name))
            }
            Ok(done) => {
                out.failed(app.name, done.stderr_str().trim());
                continue;
            }
            Err(why) => {
                out.failed(app.name, why);
                continue;
            }
        }
        let word = app.dir.rsplit('/').next().unwrap_or(app.dir);
        if ask(h, &format!("Delete {} too, with everything {} kept? {}.", app.dir, app.name, app.means), Some(word)) {
            match crate::init::remove_tree(h, Path::new(app.dir)) {
                Ok(()) => out.removed.push(format!("deleted {}", app.dir)),
                Err(why) => out.failed(app.dir, why),
            }
        } else {
            out.kept.push(format!("{} (the data of {})", app.dir, app.name));
        }
    }
}
