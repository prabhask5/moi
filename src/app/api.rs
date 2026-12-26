//! What the pages ask, and an app that was let in: the state, the stream, a graph, an approval, and
//! every button.
//!
//! Spec: ARCHITECTURE.md § The app (Getting in). `/api/…` answers a signed-in browser of moi's own
//! pages only: its cookie is never sent by another site, and a POST must come from moi's own page.
//! `/api/v1/…` answers the token of an app that was let in, and nothing else: a cookie is worth nothing
//! there, so no page can use it. Both reach the same answers, and both need a passkey made for the act
//! where it is sensitive.

use std::time::Duration;

use serde_json::{Value, json};

use super::devices::{self, Session};
use super::{acts, metrics, state};
use crate::config::Pages;
use crate::mcp::app::{COOKIE, Here, refuse};
use crate::mcp::approvals::{self, Standing};
use crate::mcp::http::Response;
use crate::mcp::{auth, words};

/// Who asks.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Who {
    /// A browser that is signed in.
    Browser(Session),
    /// An app that was let in.
    Token { id: String, name: String },
}

impl Who {
    /// How the log names them.
    #[must_use]
    pub fn words(&self) -> String {
        match self {
            Who::Browser(s) => format!("you, {}", s.device),
            Who::Token { name, .. } => format!("you, {name}"),
        }
    }

    /// The browser's session, where it is one.
    #[must_use]
    pub fn session(&self) -> Option<&str> {
        match self {
            Who::Browser(s) => Some(&s.hash),
            Who::Token { .. } => None,
        }
    }

    /// The passkey it signed in with.
    #[must_use]
    pub fn passkey(&self) -> Option<&str> {
        match self {
            Who::Browser(s) => s.passkey.as_deref(),
            Who::Token { .. } => None,
        }
    }

    /// What tells it from every other.
    #[must_use]
    pub fn key(&self) -> &str {
        match self {
            Who::Browser(s) => &s.hash,
            Who::Token { id, .. } => id,
        }
    }
}

/// Who sent this request: by its cookie, and under `/api/v1` by its token alone.
pub fn who(here: &Here<'_>) -> Option<Who> {
    if here.req.path.starts_with("/api/v1/") {
        let token = here.req.header("authorization")?.strip_prefix("Bearer ")?.trim();
        let found = devices::token(&here.db, token, here.now)?;
        return Some(Who::Token { id: found.id, name: found.name });
    }
    let cookie = here.req.cookie(COOKIE)?;
    devices::session(&here.db, cookie, here.loaded.config.app.signed_in, here.now).map(Who::Browser)
}

fn signed_out(here: &Here<'_>) -> Response {
    // a browser that was in before is asked to come back, not to begin
    let again = here.req.cookie(COOKIE).is_some();
    Response::json(401, &json!({ "ok": false, "error": "sign in first", "signin": true, "again": again }))
}

/// Answer `/api/…` or `/api/v1/…`: `rest` is what follows.
pub fn handle(here: &Here<'_>, rest: &[&str]) -> Response {
    let method = here.req.method.as_str();
    // what nobody needs to be signed in for
    match (method, rest) {
        ("GET", ["webauthn"]) => return auth::begin(here),
        ("POST", ["webauthn"]) => return auth::finish(here),
        ("GET", ["pin"]) => return auth::pin_now(here),
        ("POST", ["pin"]) => return auth::pin(here),
        ("GET", ["setup", code]) => return setup(here, code),
        ("GET", ["adding"]) => return crate::mcp::oauth::adding(here),
        ("POST", ["pair"]) => return pair(here),
        _ => {}
    }
    let Some(who) = who(here) else { return signed_out(here) };
    let answer = match (method, rest) {
        ("GET", ["state"]) => {
            let now = here.cx.live.numbers(here.host());
            let text = super::live::with_numbers(&state::whole(here, &who).to_string(), &now, here.now);
            let answer = Response::with(200, "application/json", text);
            return remember(here, &who, answer);
        }
        // its body is poured by whoever holds the connection
        ("GET", ["live"]) => return Response::with(200, STREAM, "").header("x-accel-buffering", "no"),
        ("GET", ["graph"]) => graph(here),
        ("GET", ["approval", id]) => Ok(approval(here, id)),
        ("GET", ["feed", grant, kind]) => Ok(feed(here, grant, kind)),
        ("GET", ["pairing"]) => {
            let q = |k: &str| here.req.query.get(k).map_or("", String::as_str);
            devices::asks(&here.db, q("name"), q("challenge"), here.now)
        }
        ("GET", ["push"]) => super::push::key(here),
        ("POST", ["push"]) => super::push::subscribe(here, &who),
        ("POST", ["rang"]) => super::push::rang(here, &who),
        ("POST", ["signout"]) => {
            devices::sign_out(&here.db, who.session().unwrap_or_default());
            here.cx.live.stir();
            return Response::json(200, &json!({ "ok": true }))
                .header("set-cookie", format!("{COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0"));
        }
        ("POST", ["act"]) => return act(here, &who),
        _ => return refuse(404, "moi has no such address"),
    };
    match answer {
        Ok(value) => Response::json(200, &value),
        Err(e) => refuse(409, &e),
    }
}

/// What the stream is sent as: what holds the connection knows it by this.
pub const STREAM: &str = "text/event-stream";

/// A browser that is used stays signed in: its cookie gets its whole time again, once a day.
fn remember(here: &Here<'_>, who: &Who, answer: Response) -> Response {
    let Who::Browser(s) = who else { return answer };
    if here.now - s.used < 3600 {
        return answer;
    }
    match here.req.cookie(COOKIE) {
        Some(cookie) => answer.header("set-cookie", cookie_line(cookie, here.loaded.config.app.signed_in)),
        None => answer,
    }
}

/// The cookie of a signed-in browser.
#[must_use]
pub fn cookie_line(cookie: &str, days: u64) -> String {
    format!("{COOKIE}={cookie}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={}", days * 86_400)
}

/// A button. What is sensitive carries a passkey's answer that was made for it.
fn act(here: &Here<'_>, who: &Who) -> Response {
    let body = here.req.json();
    let (what, about) = (body["what"].as_str().unwrap_or_default(), &body["about"]);
    if here.loaded.config.app.pages == Pages::Mcp && !FOR_MCP.contains(&what) {
        return refuse(404, "moi's app shows only its sessions here: `moi init app` turns on the rest");
    }
    if let Some(purpose) = acts::sensitive(what, about)
        && let Err(refused) = auth::proven(here, who, &purpose, &body["proof"])
    {
        return refused;
    }
    match acts::act(here, who, what, about) {
        Ok(value) => {
            let mut value = value;
            value["ok"] = json!(true);
            Response::json(200, &value)
        }
        Err(e) => refuse(409, &e),
    }
}

/// The buttons of an app that shows only the connector's pages.
const FOR_MCP: &[&str] = &[
    "approve",
    "deny",
    "mcp revoke",
    "window end",
    "window more",
    "window root",
    "app devices test",
    "push down",
    "passkey remove",
    "pin set",
    "pair",
    "app remove",
];

fn graph(here: &Here<'_>) -> Result<Value, String> {
    if here.loaded.config.app.pages == Pages::Mcp {
        return Err("moi's app shows only its sessions here".into());
    }
    let q = |k: &str| here.req.query.get(k).map_or("", String::as_str);
    let app = match q("of") {
        "" => None,
        id => {
            let list = super::apps::list(&here.cx.host, &here.loaded, &here.db)?;
            Some(list.into_iter().find(|a| a.id == id).ok_or("no app has this name")?)
        }
    };
    metrics::graph(&here.cx.host, &here.loaded, &here.db, q("metric"), q("range"), app.as_ref()).map(|g| json!(g))
}

/// The first device's link, while it works.
fn setup(here: &Here<'_>, code: &str) -> Response {
    match auth::setup_until(here, code) {
        Some(until) => Response::json(200, &json!({ "ok": true, "until": until })),
        None => Response::json(410, &json!({ "ok": false, "error": "this link was used or ran out", "until": 0 })),
    }
}

/// An app fetches its token, with what it kept to itself.
fn pair(here: &Here<'_>) -> Response {
    let body = here.req.json();
    match devices::fetch(here.host(), &here.db, body["verifier"].as_str().unwrap_or_default(), here.now) {
        Ok(Some((name, token))) => Response::json(200, &json!({ "ok": true, "name": name, "token": token })),
        Ok(None) => Response::json(202, &json!({ "ok": true, "waits": true })),
        Err(e) => refuse(403, &e),
    }
}

/// An approval, as its page shows it.
pub fn approval(here: &Here<'_>, id: &str) -> Value {
    let s = here.store();
    let Ok(Some(a)) = s.approval(id) else { return json!({ "id": id, "state": "missing" }) };
    let (standing, plan) = approvals::standing(here, &a);
    let grant = s.grant(&a.grant).ok().flatten();
    let planned: Vec<&Value> =
        plan["planned"].as_array().or(plan["changes"].as_array()).into_iter().flatten().collect();
    let made: Vec<&Value> = plan["made"].as_array().into_iter().flatten().collect();
    let mut changes: Vec<Value> = planned.iter().enumerate().map(|(i, c)| words::change(i, c)).collect();
    // what is made is known by its name: a change made has its undo, a planned one has none yet
    for m in &made {
        let what = m["what"].as_str().unwrap_or_default();
        match changes.iter_mut().find(|c| c["what"] == what && c["made"] != true) {
            Some(c) => {
                c["made"] = json!(true);
                c["undo"] = json!(words::undo_code_of(m));
            }
            None => {
                let mut c = words::change(changes.len(), m);
                c["made"] = json!(true);
                changes.push(c);
            }
        }
    }
    let state = match &standing {
        Standing::Waiting | Standing::Changed if grant.as_ref().is_none_or(|g| !g.live(here.now)) => "ended",
        Standing::Waiting | Standing::Changed => "waits",
        Standing::Applying(_) => "applying",
        Standing::Done { .. } => "done",
        Standing::Denied { .. } => "denied",
        Standing::Expired { .. } => "expired",
        Standing::Failed { .. } => "failed",
    };
    if let (Standing::Changed, Some(was)) = (&standing, plan["was"].as_array()) {
        // what it was going to do before the server changed, and needs no more
        let now: Vec<Value> = changes.clone();
        for (i, c) in was.iter().enumerate().filter(|(_, c)| !now.iter().any(|n| n["what"] == c["what"])) {
            let mut c = words::change(100 + i, c);
            c["dropped"] = json!(true);
            changes.push(c);
        }
    }
    if let Standing::Failed { made: true, .. } = &standing
        && let Some(c) = changes.iter_mut().find(|c| c["made"] != true)
    {
        c["failed"] = json!(true);
    }
    let exec = plan["tier"] == "exec";
    let write = grant.as_ref().is_some_and(|g| g.level >= crate::mcp::store::Level::Write);
    let secrets: Vec<Value> = plan["secrets_asked"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|q| {
            let subject = q["subject"].as_str().unwrap_or("A secret").trim_end_matches('?');
            json!({ "name": q["id"], "title": format!("It needs {}", first_small(subject)), "label": subject, "permissions": "", "link": null })
        })
        .collect();
    let undo = changes.iter().filter(|c| c["dropped"] != true).count() > 0
        && planned.iter().all(|c| c["undo"].as_str().is_none_or(|u| !u.starts_with("none")));
    let command = words::command(&plan);
    let mut out = json!({
        "id": a.id,
        "state": state,
        "asks": words::asks(&plan) + if exec { "" } else { "?" },
        "who": grant.as_ref().map_or("A session", |g| g.name.as_str()),
        "at": a.made,
        "until": a.until,
        "lasts": a.until - a.made,
        "shown": words::shown(&plan),
        "command": command,
        "root": exec,
        "where": plan["where"],
        "limit": plan["limit"],
        "window": plan["window_lets_through"] == true && write && !exec,
        "why": a.why,
        "undoable": undo && !exec,
        "did": if exec { "The command ran".to_string() } else { format!("moi {command}") },
        "changes": changes,
        "answers": words::answers(&plan),
        "underneath": words::underneath(&plan),
        "secrets": secrets,
        "answered": a.answered,
        "reason": a.reason,
    });
    match standing {
        Standing::Changed => {
            out["moved"] = json!("The server is not as it was when this was planned, so nothing was done.")
        }
        Standing::Done { seconds, .. } => out["took"] = json!(seconds.max(0) as f64),
        Standing::Failed { why, .. } => out["why_failed"] = json!(first_big(&why)),
        _ => {}
    }
    out
}

fn first_small(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|c| c.to_lowercase().chain(letters).collect()).unwrap_or_default()
}

fn first_big(text: &str) -> String {
    let mut letters = text.chars();
    let text: String = letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default();
    if text.ends_with('.') { text } else { format!("{text}.") }
}

/// What went on in a window, live: the commands run as root, or the writes that went through.
fn feed(here: &Here<'_>, grant: &str, kind: &str) -> Value {
    let s = here.store();
    let root = kind == "root";
    let Some(window) = s.last_window(grant, if root { "root" } else { "writes" }).ok().flatten() else {
        return json!([]);
    };
    let jobs = s.jobs_of_window(&window.id).unwrap_or_default();
    json!(
        jobs.iter()
            .map(|j| {
                let changes = j.changes.as_array().map_or(0, Vec::len);
                let picture = crate::mcp::prints::Picture::of_command(&j.words);
                json!({
                    "id": j.id,
                    "icon": picture.name(),
                    "inks": crate::mcp::prints::of_moment(picture, j.started),
                    "command": j.words,
                    "at": j.started,
                    "exit": j.exit.unwrap_or(0),
                    "running": j.state == "running",
                    "note": match changes { 0 => String::new(), 1 => "1 change".into(), n => format!("{n} changes") },
                    "undo": if changes == 1 { words::undo_code_of(&j.changes[0]) } else { None },
                })
            })
            .collect::<Vec<_>>()
    )
}

/// How long a page's request may take before it is told that it takes too long.
pub const MOST: Duration = Duration::from_secs(20);
