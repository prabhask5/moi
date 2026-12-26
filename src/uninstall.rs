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
use crate::talk::{self, Change, Place, Question, Steps};

/// Why every removal here happened.
const WHY: &str = "you said yes to removing it in `moi uninstall`";

/// What uninstall did beyond moi itself, and what it kept, in words.
#[derive(Debug, Default)]
pub struct Outside {
    /// Everything removed, for `--json`.
    pub removed: Vec<String>,
    /// What was removed by another part of moi, which says it in its own words: shown after the run.
    pub said: Vec<String>,
    pub kept: Vec<String>,
}

impl Outside {
    /// Lines another part of moi wrote about what it removed.
    fn did(&mut self, lines: impl IntoIterator<Item = String>) {
        let lines: Vec<String> = lines.into_iter().collect();
        self.said.extend(lines.iter().cloned());
        self.removed.extend(lines);
    }

    /// A removal made here: recorded as a change (shown as it happens, in the summary and in `moi log`).
    fn gone(&mut self, host: &dyn Host, change: Change) {
        self.removed.push(change.line());
        talk::changed(host, change);
    }

    fn failed(&mut self, what: &str, why: impl std::fmt::Display) {
        self.kept.push(format!("{what} (NOT removed: {why})"));
    }
}

/// One question; Enter, no and no terminal keep. With `typed`, only that word typed removes.
fn ask(host: &dyn Host, question: &Question, typed: Option<&str>) -> bool {
    if !host.at_terminal() {
        return false;
    }
    match typed {
        Some(word) => crate::typed::word(host, question, word),
        None => talk::ask_yes_no(host, question, false).unwrap_or(false),
    }
}

/// A question answered by typing `word` to delete.
fn typed(subject: String, word: &str, keep: String) -> Question {
    Question::text(subject, format!("Type \"{word}\" to delete it, or Enter to keep it:"), keep)
}

/// Up to four of `names`, and how many more.
fn some(names: &[String]) -> String {
    let shown = names.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
    match names.len().saturating_sub(4) {
        0 => shown,
        more => format!("{shown} and {more} more"),
    }
}

/// The apps moi installs, each a Compose project of its own: where, how moi's own is known, and its data.
struct App {
    name: &'static str,
    dir: &'static str,
    ours: fn(&dyn Host) -> bool,
    /// What the app does for the user now, said in the question.
    does: &'static str,
    /// What goes with its data, said in the question.
    means: &'static str,
    /// The command that installs it again.
    again: &'static str,
}

/// The directories of the apps moi installed here: its own, whoever they look unused to, so the
/// cleanup never offers them.
pub fn own_stacks(host: &dyn Host) -> Vec<&'static str> {
    APPS.iter().filter(|app| (app.ours)(host)).map(|app| app.dir).collect()
}

const APPS: [App; 5] = [
    App {
        name: "Uptime Kuma",
        dir: crate::monitors::install::DIR,
        ours: crate::monitors::install::installed,
        does: "watches this server's checks, containers and backups, and sends your alerts",
        means: "every monitor's history, the notifications and the status page go with it",
        again: "`moi init monitors` installs a new one (empty)",
    },
    App {
        name: "AdGuard Home",
        dir: crate::house::DIR,
        ours: crate::init::adguard::installed,
        does: "answers the devices at home when they look up names (and, if you chose it, hands out their addresses)",
        means: "its settings, its lists and its query log go with it",
        again: "`moi init adguard` installs a new one (empty)",
    },
    App {
        name: "Homepage",
        dir: crate::homepage::first::DIR,
        ours: crate::homepage::install::installed,
        does: "shows a page with a card for each of your apps",
        means: "its configuration (services.yaml and the rest), with every change you made to it, goes with it",
        again: "`moi init homepage` installs a new one with moi's cards",
    },
    App {
        name: "Beszel's hub",
        dir: crate::beszel::install::DIR,
        ours: crate::beszel::install::installed,
        does: "shows the CPU, memory and disks of this server (and the devbox) over time",
        means: "every system's history and the hub's users go with it",
        again: "`moi init beszel` installs a new one (empty)",
    },
    App {
        name: "Traefik",
        dir: crate::proxy::own::DIR,
        ours: crate::proxy::own::installed,
        does: "is this server's reverse proxy: every name of an app goes through it",
        means: "its compose file and the routes moi wrote into it",
        again: "`moi route proxy install` installs a new one",
    },
];

/// What to do on the router before AdGuard Home goes, when the devices at home ask it for names.
fn router_back() -> Steps {
    Steps::new(
        "On your router: let it answer names (and hand out addresses) again",
        "on a phone at home (on the Wi-Fi), open any website: it loads.",
        "the phone still asks AdGuard Home: switch its Wi-Fi off and on so it gets the router's settings again, then try once more.",
    )
    .why("devices at home that ask AdGuard Home for names get no answer once it is gone, and no website opens for them")
    .step("In a browser at home, open your router's page: its address is often on a sticker on the router (such as 192.168.1.1).")
    .step("Find the DNS server setting (often under LAN, DHCP or Internet) and set it back to automatic, or to the router's own address.")
    .careful(
        "If AdGuard Home handed out the addresses at home, switch the router's DHCP server on again.",
        "with no DHCP server at all, devices that join the Wi-Fi get no address and cannot connect.",
    )
    .step("Save, and wait a minute for the devices to pick it up.")
}

/// Ask about everything moi made outside itself, and remove what the user says. `loaded` is `None`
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
            "everything moi made outside itself (names, Cloudflare, monitors, the apps it installed): nobody was at a terminal to answer for each, so all of it stays. `moi uninstall` at a terminal asks about each"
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
        || house.dev.is_some()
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

/// Public names, the names at home, devbox's two (`dev.<ending>`, `code.<ending>`) and the certificate: all of them in the proxy.
fn names(cx: &Cx<'_>, docker: &Docker, out: &mut Outside) {
    let h = cx.host.as_ref();
    let book = Book::load(cx.db);
    let public: Vec<String> = book.names.iter().filter(|e| e.public).map(|e| e.name.clone()).collect();
    let home: Vec<String> = book.names.iter().filter(|e| !e.public).map(|e| e.name.clone()).collect();
    let kept = crate::house::kept(cx.db);
    let gateway: Vec<(crate::house::Gateway, String)> = crate::house::Gateway::BOTH
        .into_iter()
        .filter_map(|which| Some((which, kept.gateway(which)?.clone())))
        .collect();
    let certificate = crate::certificate::kept(cx.db);
    if public.is_empty() && home.is_empty() && gateway.is_empty() && certificate.names.is_empty() {
        return;
    }
    let opened = match crate::routes::open(cx, docker, false) {
        Ok(opened) => opened,
        Err(why) => {
            out.failed("moi's names in the reverse proxy", why);
            return;
        }
    };
    let proxy = opened.found.container.clone();
    for name in &public {
        let question = Question::yes_no(
            format!("The public name {name}"),
            "Take it away?",
            format!("{name} keeps working from anywhere as it does now; nothing keeps it up to date any more."),
        )
        .now(format!(
            "{name} answers from anywhere: Cloudflare leads visitors here (signing them in first, where you chose that), and the reverse proxy {proxy} sends them on to the app."
        ))
        .yes(format!(
            "{name} stops answering: moi takes its route out of {proxy}, and deletes its DNS record and its sign-in page (Access application) at Cloudflare. The app itself keeps running."
        ))
        .undo(format!(
            "{} gives the app its public name again, as it is now (once moi is installed again).",
            book.entry(name).map_or_else(|| format!("`moi route add --name {name}`"), crate::routes::Entry::add_command)
        ));
        if ask(h, &question, None) {
            match crate::routes::public::remove(cx, &opened, name, false) {
                Ok(lines) => out.did(lines),
                Err(why) => out.failed(name, why),
            }
        } else {
            out.kept.push(format!("{name} (a public name)"));
        }
    }
    if !home.is_empty() {
        let question = Question::yes_no(
            format!("moi's {} names at home", home.len()),
            "Take them out of the proxy?",
            "the names stay in the proxy and keep working at home; nothing adds or removes them any more.",
        )
        .now(format!("{} lead devices at home to their apps, through the reverse proxy {proxy}.", some(&home)))
        .yes("these names stop answering at home. The apps keep running, and their own addresses (this server's address and their ports) still work.".to_string())
        .undo("`moi init` makes them again, as on a new server (where moi itself is gone too, install it first)");
        if ask(h, &question, None) {
            let mut book = Book::load(cx.db);
            for name in &home {
                match opened.proxy.remove(name) {
                    Ok(_) => {
                        book.names.retain(|e| &e.name != name);
                        out.gone(
                            h,
                            Change::new(Place::Proxy, format!("the name {name} in {proxy}"), WHY)
                                .before(format!("{name} → its app, at home"))
                                .undo("`moi init` makes it again (once moi is installed again)"),
                        );
                    }
                    Err(why) => out.failed(name, why),
                }
            }
            book.save(cx.db);
        } else {
            out.kept.push(format!("{} names at home in the proxy", home.len()));
        }
    }
    for (which, name) in gateway {
        let what = which.what();
        let question = Question::yes_no(
            format!("{name}, the name of {what} at home"),
            "Take it out of the proxy?",
            format!("{name} stays in the proxy and keeps opening {what} at home."),
        )
        .now(format!("{name} opens {what} in a browser at home, through the reverse proxy {proxy}."))
        .yes(format!("{name} stops answering at home. The devbox keeps running, and the public name of {what} (if it has one) is not touched."))
        .undo("`moi devbox up` makes it again (once moi is installed again).");
        if ask(h, &question, None) {
            out.did(crate::house::gateway_remove(cx, docker, which));
        } else {
            out.kept.push(format!("{name} (the name of {what} at home)"));
        }
    }
    if !certificate.names.is_empty() {
        let names = certificate.names.join(", ");
        let question = Question::yes_no(
            format!("The certificate for {names}"),
            "Take it out of the proxy and delete it?",
            "it stays in the proxy and keeps working until it expires (Let's Encrypt's last for 90 days); nothing renews it any more.",
        )
        .now(format!(
            "the reverse proxy {proxy} answers {names} over HTTPS with this certificate from Let's Encrypt, and moi renews it before it expires."
        ))
        .yes(format!(
            "moi takes it out of {proxy} and deletes its files: browsers then warn that {names} is not secure, or do not open it."
        ))
        .undo("`moi certificate renew` gets a new one (once moi is installed again).");
        if ask(h, &question, None) {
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
        let question = Question::yes_no(
            format!("The catch-all DNS record *.{domain} at Cloudflare"),
            "Delete it?",
            "the record stays at Cloudflare and keeps leading those names to this server.",
        )
        .now(format!("every name in {domain} that has no DNS record of its own is led to this server by it."))
        .yes(format!(
            "moi deletes it at Cloudflare: those names stop answering. Names in {domain} with a record of their own are not touched."
        ))
        .undo("`moi init domain` makes it again (once moi is installed again).");
        if ask(h, &question, None) {
            match crate::routes::wildcard::remove(cx, domain) {
                Ok(lines) => out.did(lines),
                Err(why) => out.failed(&format!("*.{domain}"), why),
            }
        } else {
            out.kept.push(format!("*.{domain} (the catch-all DNS record)"));
        }
    }
    if let Some(hostname) = crate::ssh::hostname_of(cx) {
        let over = crate::firewall::over_ssh(h);
        let warning =
            if over { " You are connected over SSH now: if it came through this name, your session ends." } else { "" };
        let question = Question::yes_no(
            format!("SSH to this server from anywhere ({hostname})"),
            "Take it away?",
            "SSH from anywhere keeps working as it does now; nothing keeps it up to date any more.",
        )
        .now(format!(
            "`ssh {hostname}` reaches this server from anywhere: through moi's Cloudflare Tunnel (its connector {} runs here), after a sign-in with a one-time code sent to your email.",
            crate::cloudflare::tunnel::SERVICE
        ))
        .yes(format!(
            "moi deletes the tunnel, its connector here, the sign-in page (Access application) and the DNS record {hostname} at Cloudflare. SSH then works only where this server's own address can be reached, such as at home.{warning}"
        ))
        .undo("`moi ssh up` makes it again (once moi is installed again).");
        if ask(h, &question, None) {
            match crate::ssh::down(cx, crate::cloudflare::token::stored(h, cx.loaded), false) {
                Ok(lines) => out.did(lines),
                Err(why) => out.failed(&hostname, why),
            }
        } else {
            out.kept.push(format!("{hostname} (SSH from anywhere, and the tunnel)"));
        }
    } else {
        tunnel(cx, out);
    }
    worker(cx, out);
}

/// The small Worker that tries devbox's SSH port from outside the home.
fn worker(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let Some(worker) = crate::cloudflare::reach::kept(cx.db) else { return };
    let question = Question::yes_no(
        format!("The Worker {} at Cloudflare", worker.script),
        "Delete it?",
        "it stays in your Cloudflare account and does nothing unless asked with moi's key.",
    )
    .now("moi tries the devbox's SSH port from outside your home through it, once a day.")
    .yes("moi deletes it at Cloudflare.")
    .undo("`moi devbox up` makes it again (once moi is installed again).");
    if !ask(h, &question, None) {
        out.kept.push(format!("the Worker {} at Cloudflare", worker.script));
        return;
    }
    let Some(token) = crate::cloudflare::token::stored(h, cx.loaded) else {
        out.failed(
            &worker.script,
            "moi has no Cloudflare token: delete it under Workers & Pages at Cloudflare".to_string(),
        );
        return;
    };
    match crate::cloudflare::reach::remove(&crate::cloudflare::Api::new(cx.host, token), cx.db) {
        Ok(_) => {}
        Err(why) => out.failed(&worker.script, why.to_string()),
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
            out.kept.push(format!(
                "the Cloudflare Tunnel {} (names you kept still reach this server through it)",
                pieces::tunnel_name(&server)
            ));
        }
        return;
    }
    if pieces.tunnel.is_none() && !tunnel::there(h) {
        return;
    }
    let name = pieces::tunnel_name(&server);
    let question = Question::yes_no(
        format!("moi's Cloudflare Tunnel {name}"),
        "Take it away?",
        format!("the tunnel stays at Cloudflare and its connector {} keeps running here.", tunnel::SERVICE),
    )
    .now(format!(
        "the tunnel is there at Cloudflare and its connector {} runs on this server, but no name leads through it any more.",
        tunnel::SERVICE
    ))
    .yes(format!(
        "moi deletes the tunnel at Cloudflare, and stops and removes {}, its secret and cloudflared here. Nothing you reach uses it.",
        tunnel::SERVICE
    ))
    .undo("`moi init domain` makes a new one when a public name needs it (once moi is installed again).");
    if !ask(h, &question, None) {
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
                "moi has no Cloudflare API token to remove it with (it was never stored, or was removed): `moi secret set {}` stores it, then `moi uninstall` again",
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
        let question = typed(
            format!("The bucket {name} at Cloudflare R2"),
            &name,
            "the bucket stays at Cloudflare with all it holds.".to_string(),
        )
        .now(format!("{name} holds this server's {role} ({size})."))
        .yes("moi deletes the bucket and everything in it, the backups' whole history included. Keep it if you may want to rebuild this server from it.".to_string())
        .undo("none: what is deleted at Cloudflare cannot be brought back.");
        if !ask(h, &question, Some(&name)) {
            out.kept.push(format!("{name} (moi's bucket for {role})"));
            continue;
        }
        match crate::cloudflare::r2::setup::delete_made(cx.host, cx.loaded, cx.db, &name) {
            Ok(objects) => out.gone(
                h,
                Change::new(
                    Place::Cloudflare,
                    format!("the R2 bucket {name}"),
                    "you typed its name in `moi uninstall`".to_string(),
                )
                .before(format!("{role}, {objects} files ({size})"))
                .undo("none: it cannot be brought back"),
            ),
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
        let names: Vec<String> = ours.iter().map(|(_, name)| name.clone()).collect();
        let question = Question::yes_no(
            format!("moi's {} monitors in Uptime Kuma", ours.len()),
            "Delete them?",
            "they stay in Uptime Kuma. Those moi reported to (the checks, the backups) turn red once nothing reports any more: pause or delete them there when you like.",
        )
        .now(format!("{} watch this server and tell you when something breaks.", some(&names)))
        .yes("moi deletes them, with their history. Monitors of your own stay as they are.")
        .undo("`moi monitors sync` makes them again, without their history (once moi is installed again).");
        if ask(h, &question, None) {
            for (id, name) in &ours {
                match kuma.delete(*id) {
                    Ok(()) => out.gone(
                        h,
                        Change::new(Place::Kuma, format!("the monitor {name}"), WHY)
                            .before("watching, with its history")
                            .undo("`moi monitors sync` makes it again (without its history)"),
                    ),
                    Err(why) => out.failed(&format!("the monitor {name}"), why),
                }
            }
            let _ = cx.db.conn().execute("DELETE FROM monitor_bindings", []);
        } else {
            out.kept.push(format!("moi's {} monitors in Uptime Kuma", ours.len()));
        }
    }
    let notifications = kuma.notifications().unwrap_or_default();
    for (id, what) in [(made.email, "email"), (made.phone, "a push to your phone")] {
        let Some(found) = id.and_then(|id| notifications.iter().find(|n| n.id == id)) else { continue };
        let question = Question::yes_no(
            format!("The notification \"{}\" in Uptime Kuma", found.name),
            "Delete it?",
            "it stays, and the monitors that use it keep alerting you through it.",
        )
        .now(format!("Uptime Kuma alerts you by {what} through it."))
        .yes(format!("moi deletes it: monitors that used it no longer alert you by {what}."))
        .undo("`moi init monitors` makes it again (once moi is installed again).");
        if ask(h, &question, None) {
            match kuma.delete_notification(found.id) {
                Ok(()) => out.gone(
                    h,
                    Change::new(Place::Kuma, format!("the notification \"{}\"", found.name), WHY)
                        .before(format!("alerts by {what}"))
                        .undo("`moi init monitors` makes it again"),
                ),
                Err(why) => out.failed(&found.name, why),
            }
        } else {
            out.kept.push(format!("the notification \"{}\"", found.name));
        }
    }
    if let Some(slug) = page
        && kuma.status_page(&slug).ok().flatten().is_some()
    {
        let question = Question::yes_no(
            format!("The status page /status/{slug} in Uptime Kuma"),
            "Delete it?",
            "it stays and keeps showing how this server is.",
        )
        .now("it shows how this server is to whoever has its address.")
        .yes("moi deletes it: its address then answers that there is no such page.")
        .undo("`moi init monitors` makes it again (once moi is installed again).");
        if ask(h, &question, None) {
            match kuma.delete_status_page(&slug) {
                Ok(()) => {
                    cx.db.unset_setting(crate::monitors::page::MADE);
                    out.gone(
                        h,
                        Change::new(Place::Kuma, format!("the status page /status/{slug}"), WHY)
                            .before("showing how this server is")
                            .undo("`moi init monitors` makes it again"),
                    );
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
    let question = Question::yes_no(
        "Beszel's agent on this server, and the relay to the devbox",
        "Remove them?",
        "both keep running and reporting to the hub.",
    )
    .now(format!(
        "the agent ({}) sends this server's CPU, memory and disks to the Beszel hub, and the relay passes the devbox's along.",
        crate::beszel::agent::UNIT
    ))
    .yes("moi stops and removes both: the hub shows this server (and the devbox) as down from then on.")
    .undo("`moi init beszel` puts them back (once moi is installed again).");
    if !ask(h, &question, None) {
        out.kept.push("Beszel's agent and relay".to_string());
        return;
    }
    let question = Question::yes_no(
        "This server and the devbox in Beszel's hub",
        "Delete them from the hub too?",
        "they stay in the hub, shown as down, with the history they have.",
    )
    .now("the hub keeps their history of CPU, memory and disks.")
    .yes("moi deletes both from the hub, with their history.")
    .undo("`moi init beszel` adds them again, without their history.");
    let systems = ask(h, &question, None);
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
    let question = Question::yes_no(
        format!("moi's {} cards in your Homepage", written.len()),
        "Take them out?",
        "they stay in Homepage as they are; nothing keeps them up to date any more.",
    )
    .now(format!("your Homepage shows cards moi wrote: {}.", some(&written)))
    .yes("moi takes them out of Homepage's services.yaml. Everything else in Homepage stays as you made it.")
    .undo("`moi init homepage` writes them again (once moi is installed again).");
    if ask(h, &question, None) {
        match crate::homepage::cards::give_up(cx, docker, true) {
            Ok(names) => {
                for name in names {
                    out.gone(
                        h,
                        Change::new(Place::Homepage, format!("the card {name}"), WHY)
                            .before("on your Homepage")
                            .undo("`moi init homepage` writes it again"),
                    );
                }
            }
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
    let names: Vec<String> = kept.rewrites.iter().map(|(name, _)| name.clone()).collect();
    let question = Question::yes_no(
        format!("moi's {} names in your AdGuard Home", names.len()),
        "Take them out?",
        "they stay in AdGuard Home and keep answering at home.",
    )
    .now(format!(
        "AdGuard Home answers {} with this server's address, for the devices at home that ask it (its DNS rewrites).",
        some(&names)
    ))
    .yes("moi deletes these rewrites: those names stop working at home. Rewrites of your own stay.")
    .undo("`moi init adguard` makes them again (once moi is installed again).");
    if !ask(h, &question, None) {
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
    let port = made.port;
    let question = Question::yes_no(
        format!("Port {port} on your router"),
        "Take it away?",
        format!("the router keeps sending port {port} from the internet to this server, for SSH to the devbox."),
    )
    .now(format!("your router sends port {port} from the internet to this server: moi asked it to (over UPnP), for SSH to the devbox."))
    .yes(format!("moi asks the router to remove it: the devbox can no longer be reached from outside on port {port}."))
    .undo("`moi devbox up --router-port` asks the router again (once moi is installed again).");
    if ask(h, &question, None) {
        out.did(crate::devbox::router::close(cx.host, cx.db, false));
    } else {
        out.kept.push(format!("port {port} on the router (UPnP)"));
    }
}

/// The ports moi let in, in whichever firewall is in charge. Rules of the user's are never touched.
fn firewall(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    let Ok(ports) = crate::firewall::ports::ports(cx.host, &cx.loaded.config, cx.state, true) else { return };
    let opened = ports.opened().unwrap_or_default();
    if opened.is_empty() {
        return;
    }
    let list = opened.iter().map(|o| format!("{} (for {})", o.port.what(), o.owner)).collect::<Vec<_>>().join(", ");
    let question = Question::yes_no(
        format!("The ports moi let in through {}", ports.name()),
        "Close them?",
        "they stay open, and what uses them keeps answering from outside.",
    )
    .now(format!("{list} answer from outside this server."))
    .yes("moi closes them: what uses them stops answering from outside. Ports you opened yourself are not touched.")
    .undo(format!(
        "{} (once moi is installed again)",
        opened
            .iter()
            .map(|o| {
                let from = o.port.from.as_ref().map(|from| format!(" --from {from}")).unwrap_or_default();
                format!("`moi firewall open {}{from}`", o.port.short())
            })
            .collect::<Vec<_>>()
            .join(", ")
    ));
    if !ask(h, &question, None) {
        out.kept.push(format!("the ports moi let in ({list})"));
        return;
    }
    let mut owners: Vec<&str> = opened.iter().map(|o| o.owner.as_str()).collect();
    owners.dedup();
    for owner in owners {
        let theirs: Vec<String> = opened.iter().filter(|o| o.owner == owner).map(|o| o.port.what()).collect();
        match ports.set(owner, &[], true) {
            Ok(change) if change.changed => out.gone(
                h,
                Change::new(Place::Server, format!("the ports for {owner} in {}", ports.name()), WHY)
                    .before(format!("open: {}", theirs.join(", ")))
                    .after("closed")
                    .undo(format!("`moi firewall open {}`", theirs.first().cloned().unwrap_or_default())),
            ),
            Ok(_) => {}
            Err(why) => out.failed(&format!("the ports for {owner}"), why),
        }
    }
}

/// The apps moi installed: the containers first, then, after its name was typed, the data.
fn apps(cx: &Cx<'_>, out: &mut Outside) {
    let h = cx.host.as_ref();
    for app in APPS.iter().filter(|app| (app.ours)(h)) {
        let mut question = Question::yes_no(
            format!("{}, which moi installed in {}", app.name, app.dir),
            "Stop and remove its containers?",
            format!("{} keeps running as it does now.", app.name),
        )
        .now(format!("it {}.", app.does))
        .yes(format!(
            "moi stops it and removes its containers; its data in {} stays unless you also say so in the next question.",
            app.dir
        ))
        .undo(crate::undo::LISTED);
        if app.dir == crate::house::DIR {
            question = question.after_steps(router_back());
        }
        if !ask(h, &question, None) {
            out.kept.push(format!("{} in {}", app.name, app.dir));
            continue;
        }
        let down = Cmd::new("docker")
            .args(["compose", "--project-directory", app.dir, "down", "--remove-orphans"])
            .timeout(Duration::from_secs(600));
        let task = crate::ui::current().task(&format!("stopping {}", app.name));
        match h.run(&down) {
            Ok(done) if done.status == 0 => {
                task.end(true, "");
                out.gone(
                    h,
                    Change::new(Place::Server, format!("{}'s containers", app.name), WHY)
                        .before("running")
                        .after(format!("removed; its data is still in {}", app.dir))
                        .undo(crate::undo::command(crate::undo::Action::Compose { dir: app.dir.to_string() })),
                );
            }
            Ok(done) => {
                let why = done.stderr_str().trim().to_string();
                task.end(false, &why);
                out.failed(app.name, why);
                continue;
            }
            Err(why) => {
                task.end(false, &why.to_string());
                out.failed(app.name, why);
                continue;
            }
        }
        let word = app.dir.rsplit('/').next().unwrap_or(app.dir);
        let question = typed(
            format!("{}'s data in {}", app.name, app.dir),
            word,
            format!(
                "{} stays on this server; `docker compose --project-directory {} up -d` starts the app again.",
                app.dir, app.dir
            ),
        )
        .now(format!("{} holds everything {} kept: {}.", app.dir, app.name, app.means))
        .yes(format!("moi deletes {} and all of it.", app.dir))
        .undo(format!("none from this server; a backup of moi's from before holds a copy, and {}.", app.again));
        if ask(h, &question, Some(word)) {
            match crate::init::remove_tree(h, Path::new(app.dir)) {
                Ok(()) => out.gone(
                    h,
                    Change::new(Place::Server, app.dir.to_string(), format!("you typed {word} in `moi uninstall`"))
                        .before(format!("{}'s data", app.name))
                        .undo("none: restore it from a backup of moi's"),
                ),
                Err(why) => out.failed(app.dir, why),
            }
        } else {
            out.kept.push(format!("{} (the data of {})", app.dir, app.name));
        }
    }
}
