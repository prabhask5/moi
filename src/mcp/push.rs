//! The pushes that bring the user to moi's page: a session asks, a window is about to end, too many
//! wrong passcodes, a browser signed in that was not. They go to every device with the app, whatever it wants to hear of what is down, and carry
//! only who asks, what, and the page: the plan, its record and the approval itself stay on moi's page.
//!
//! Spec: ARCHITECTURE.md § The connector (The push).

use std::path::PathBuf;

use serde_json::Value;

use super::app::Here;
use super::store::{Approval, Grant, Window};
use crate::app::devices::{self, Session};
use crate::app::phones;
use crate::app::push::{self, Push, send};
use crate::state::StateDir;

fn ring(here: &Here<'_>, push: &Push) -> Vec<String> {
    let needs = here.store().waiting(here.now).map_or(0, |w| w.len());
    let phones = phones::ring(&here.cx.host, &here.loaded.config, &here.db, &here.party.origin, push, needs);
    let mut sent = send(&here.cx.host, &here.db, &here.party.origin, push, false, needs);
    here.cx.live.stir();
    sent.extend(phones);
    sent
}

/// A session asks: the devices it went to.
pub fn approval(here: &Here<'_>, a: &Approval, plan: &Value, grant: &Grant) -> Vec<String> {
    let what = match plan["changes"].as_array().map_or(0, Vec::len) {
        _ if plan["tier"] == "exec" => String::new(),
        0 => String::new(),
        1 => ": 1 change".into(),
        n => format!(": {n} changes"),
    };
    let push = Push {
        title: format!("{} asks", grant.name),
        words: format!("{}{what}. Tap to see it.", super::words::asks(plan)),
        go: format!("/approve/{}", a.id),
        about: format!("approval {}", a.id),
        lasts: a.until - here.now,
        urgent: true,
    };
    ring(here, &push)
}

/// Too many wrong tries at the passcode: told once, however many follow.
pub fn locked(here: &Here<'_>) {
    let push = Push {
        title: "Wrong passcodes".into(),
        words: "5 wrong tries. moi waits longer after each one more. Your devices and passkeys go on working.".into(),
        go: "/settings/devices".into(),
        about: "passcode".into(),
        lasts: 3600,
        urgent: true,
    };
    ring(here, &push);
}

/// A browser signed in that was not signed in: every device hears of it. What a push says of it is its name
/// and the part of its hash that opens nothing; it is kept 12 hours for a phone that is off.
///
/// It is sent behind the answer: a push service has 10 seconds for each device, and whether one takes it is
/// nothing to who signs in.
pub fn signed_in(here: &Here<'_>, session: &Session) {
    let push = Push {
        title: "New sign-in".into(),
        words: format!("{} signed in to moi. If that was not you, sign it out in Settings.", session.name()),
        go: "/settings/devices".into(),
        about: format!("sign-in {}", session.id()),
        lasts: 12 * 3600,
        urgent: true,
    };
    push::noted(&here.db, &push);
    let needs = here.store().waiting(here.now).map_or(0, |w| w.len());
    phones::ring(&here.cx.host, &here.loaded.config, &here.db, &here.party.origin, &push, needs);
    if devices::all(&here.db).is_empty() {
        return;
    }
    let (cx, origin) = (here.cx.clone(), here.party.origin.clone());
    let state = StateDir::new(PathBuf::from(&here.loaded.config.state.dir));
    let sends = move || {
        let Ok(db) = state.open_db(cx.host.as_ref()) else { return };
        push::ring(&cx.host, &db, &origin, &push, false, needs);
        cx.live.stir();
    };
    // where no thread can be had, whoever signs in is signed in all the same
    let _ = std::thread::Builder::new().name("push".into()).spawn(sends);
}

fn name(here: &Here<'_>, w: &Window) -> String {
    here.store().grant(&w.grant).ok().flatten().map_or_else(|| "A session".to_string(), |g| g.name)
}

/// The push a write or root window owes 10 minutes before it ends, sent once.
pub fn windows(here: &Here<'_>) {
    let s = here.store();
    for w in s.windows(i64::MIN).unwrap_or_default() {
        let soon = w.until - here.now <= 10 * 60 && w.until > here.now;
        if !soon || !s.warn_window(&w.id, here.now).unwrap_or(false) {
            continue;
        }
        let (name, root) = (name(here, &w), w.kind == "root");
        let push = Push {
            title: if root {
                format!("{name}'s root ends in 10 minutes")
            } else {
                format!("{name} asks you again in 10 minutes")
            },
            words: if root {
                "It runs as root on this server until then.".into()
            } else {
                "Its writes go through without asking until then. 1 hour more is on its page.".into()
            },
            go: format!("/mcp-sessions/{}/{}", w.grant, if root { "root" } else { "writes" }),
            about: format!("window {}", w.id),
            lasts: 600,
            urgent: true,
        };
        ring(here, &push);
    }
}

/// The push when a window has ended by its time, with what was done in it.
pub fn ended(here: &Here<'_>, w: &Window) {
    let (name, root) = (name(here, w), w.kind == "root");
    let done = here.store().jobs_of_window(&w.id).map_or(0, |j| j.len());
    let push = Push {
        title: if root { format!("{name}'s root window ended") } else { format!("{name}'s write window ended") },
        words: match (root, done) {
            (true, 0) => "It ran nothing.".into(),
            (true, 1) => "It ran 1 command. It is in Logs.".into(),
            (true, n) => format!("It ran {n} commands. They are in Logs."),
            (false, 0) => "Nothing was changed in it. Its writes ask you again.".into(),
            (false, 1) => "1 change went through. It is in Logs.".into(),
            (false, n) => format!("{n} changes went through. They are in Logs."),
        },
        go: if root { "/mcp-sessions".into() } else { "/server/logs".into() },
        about: format!("window {}", w.id),
        lasts: 3600,
        urgent: false,
    };
    ring(here, &push);
}
