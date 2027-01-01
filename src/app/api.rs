//! The API: what the pages ask, and the iPhone app or a script with a token. The state, the stream, a
//! graph, an approval, and every button.
//!
//! Spec: ARCHITECTURE.md § The app (Getting in, The API). There is one, `/api/v1/…`, for the pages and
//! for tokens alike. A browser is known by its cookie, which another site cannot send, and a POST of
//! its must come from moi's own page; whoever has a token sends it with every request, and no cookie
//! counts then. [`ROUTES`] says who may ask for what, `openapi.json` describes each to who writes a
//! client, and a test holds the two together.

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
    /// Whoever has a token of the user's: the iPhone app, a script.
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

/// Who may ask for something.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum May {
    /// Anybody: it says nothing of the server, or carries a proof of its own.
    Anybody,
    /// A browser that is signed in, or a token.
    User,
    /// A browser that is signed in, or a token with the passcode in the same request: who may come in.
    Proof,
    /// Only a browser that is signed in: it is about the browser itself.
    Browser,
    /// It is moi-terminal's, which asks for a proof itself.
    Terminal,
}

/// Every address of the API, below `/api/v1/`.
pub const ROUTES: &[(&str, &str, May)] = &[
    ("GET", "instance", May::Anybody),
    ("GET", "openapi.json", May::Anybody),
    ("GET", "challenge", May::Anybody),
    ("POST", "signin", May::Anybody),
    ("GET", "setup/{code}", May::Anybody),
    ("POST", "setup", May::Anybody),
    ("GET", "adding", May::Anybody),
    ("POST", "grant", May::Anybody),
    ("GET", "state", May::User),
    ("GET", "live", May::User),
    ("GET", "graph", May::User),
    ("GET", "approval/{id}", May::User),
    ("GET", "feed/{grant}/{kind}", May::User),
    ("POST", "act", May::User),
    ("POST", "signout", May::Proof),
    ("POST", "passcode", May::Proof),
    ("POST", "passkeys", May::Browser),
    ("GET", "push", May::Browser),
    ("POST", "push", May::Browser),
    ("DELETE", "push", May::Browser),
    ("POST", "rang", May::Browser),
    ("POST", "push/app", May::User),
    ("DELETE", "push/app", May::User),
    ("POST", "push/app/test", May::User),
    ("GET", "terminal/challenge", May::Terminal),
    ("POST", "terminal/open", May::Terminal),
    ("GET", "terminal/live", May::Terminal),
];

/// The route of this address, and whether another method has it.
fn route(method: &str, rest: &[&str]) -> Result<(&'static str, May), bool> {
    let is = |path: &str| {
        let parts: Vec<&str> = path.split('/').collect();
        parts.len() == rest.len() && parts.iter().zip(rest).all(|(p, r)| p.starts_with('{') || p == r)
    };
    let mut here = ROUTES.iter().filter(|(_, path, _)| is(path)).peekable();
    let known = here.peek().is_some();
    here.find(|(m, ..)| *m == method).map(|(_, path, may)| (*path, *may)).ok_or(known)
}

/// The API as a client's author reads it.
pub const OPENAPI: &str = include_str!("openapi.json");

/// Who sent this request: by its token where it has one, else by its cookie.
///
/// # Errors
/// When moi.db cannot say it now: nobody is shut out for that.
pub fn who(here: &Here<'_>) -> Result<Option<Who>, String> {
    let cannot = |e: rusqlite::Error| e.to_string();
    if let Some(given) = here.req.header("authorization") {
        let Some((_, token)) = given.split_once(' ').filter(|(kind, _)| kind.eq_ignore_ascii_case("bearer")) else {
            return Ok(None);
        };
        let found = devices::token(&here.db, token.trim(), here.now).map_err(cannot)?;
        return Ok(found.map(|t| Who::Token { id: t.id, name: t.name }));
    }
    let Some(cookie) = here.req.cookie(COOKIE) else { return Ok(None) };
    let days = here.loaded.config.app.signed_in;
    Ok(devices::session(&here.db, cookie, days, here.now).map_err(cannot)?.map(Who::Browser))
}

/// What there is at this address, for whoever has no token yet: nothing of the user's.
fn instance(here: &Here<'_>) -> Value {
    let passcode = super::passcode::shape(&here.db, here.now);
    let passkeys = here.store().passkeys().is_ok_and(|k| !k.is_empty());
    json!({
        "name": "moi",
        "version": env!("CARGO_PKG_VERSION"),
        "api_version": 1,
        "now": here.now,
        "configured": passcode.is_some() || passkeys,
        // which files the pages are made of: another one means that a newer moi runs
        "build": crate::web::version(),
        "passcode": passcode.map(|p| json!({ "digits": p.digits, "wait_until": p.wait })),
        "passkeys": passkeys,
        "pages": if here.loaded.config.app.pages == Pages::Mcp { "mcp" } else { "all" },
        "demo": here.loaded.config.app.demo,
        // what an iPhone app names to its relay: only who signs with it rings the phone
        "push_key": super::push::public(&here.db).ok(),
        // what a token may send as its proof, for what it may not do alone
        "proof": ["passcode"],
    })
}

/// Answer `/api/v1/…`: `rest` is what follows.
pub fn handle(here: &Here<'_>, rest: &[&str]) -> Response {
    let (path, may) = match route(here.req.method.as_str(), rest) {
        Ok(found) => found,
        Err(true) => return refuse(405, "this address takes another method: /api/v1/openapi.json says which"),
        Err(false) => return refuse(404, "moi's API has no such address: /api/v1/openapi.json describes it"),
    };
    if matches!(here.req.method.as_str(), "POST" | "DELETE")
        && !here.req.body.is_empty()
        && !here.req.json().is_object()
    {
        return refuse(400, "what was sent is no JSON object");
    }
    let arg = |i: usize| rest.get(i).copied().unwrap_or_default();
    match path {
        "instance" => return Response::json(200, &instance(here)),
        "openapi.json" => return Response::with(200, "application/json", OPENAPI),
        "challenge" => return auth::challenge(here),
        "signin" => return auth::signin(here),
        "setup/{code}" => return setup(here, arg(1)),
        "setup" => return auth::setup(here),
        "adding" => return crate::mcp::oauth::adding(here),
        "grant" => return auth::grant(here),
        _ => {}
    }
    let who = match who(here) {
        Ok(Some(who)) => who,
        Ok(None) if here.req.header("authorization").is_some() => return auth::stopped(),
        Ok(None) => return refuse(401, "sign in first"),
        Err(e) => return auth::untold(&e),
    };
    if may == May::Browser && who.session().is_none() {
        return Response::refused(
            403,
            "not_for_tokens",
            "a token can't do this: it is done in moi itself, in Settings",
        );
    }
    if may == May::Proof
        && who.session().is_none()
        && let Err(refused) = auth::by_passcode(here, &here.req.json()["proof"])
    {
        return refused;
    }
    let answer = match (here.req.method.as_str(), path) {
        (_, "state") => {
            let now = here.cx.live.numbers(here.host());
            let text = super::live::with_numbers(&state::whole(here, &who).to_string(), &now, here.now);
            return remember(here, &who, Response::with(200, "application/json", text));
        }
        // its body is poured by whoever holds the connection
        (_, "live") => return Response::with(200, STREAM, "").header("x-accel-buffering", "no"),
        (_, "graph") => graph(here),
        (_, "approval/{id}") => Ok(approval(here, arg(1))),
        (_, "feed/{grant}/{kind}") => Ok(feed(here, arg(1), arg(2))),
        ("GET", "push") => super::push::key(here),
        ("POST", "push") => super::push::subscribe(here, &who),
        ("DELETE", "push") => super::push::hush(here, &who),
        (_, "rang") => super::push::rang(here, &who),
        ("POST", "push/app") => return super::phones::register(here, &who),
        (_, "push/app") => return super::phones::unregister(here, &who),
        (_, "push/app/test") => return super::phones::test(here, &who),
        (_, "passcode") => return auth::change(here, who.session().is_none()),
        (_, "passkeys") => return auth::passkey(here),
        (_, "signout") => return signout(here, &who),
        (_, "act") => return act(here, &who),
        _ => return refuse(404, "moi's API has no such address"),
    };
    match answer {
        Ok(value) => Response::json(200, &value),
        Err(e) => refuse(409, &e),
    }
}

/// Sign this browser out, or every one that is signed in. Tokens go on working. For an app its token is
/// the sign-in: signing out stops it.
fn signout(here: &Here<'_>, who: &Who) -> Response {
    let out = if here.req.json()["everywhere"] == true {
        devices::sign_out_all(&here.db)
    } else {
        match who {
            Who::Browser(s) => devices::sign_out(&here.db, &s.hash),
            Who::Token { id, .. } => devices::remove_token(&here.db, id).map(|_| ()),
        }
    };
    if let Err(e) = out {
        return refuse(503, &e);
    }
    super::terminal::close_all(here);
    here.cx.live.stir();
    let done = Response::json(200, &json!({ "ok": true }));
    if who.session().is_none() {
        return done;
    }
    done.header("set-cookie", format!("{COOKIE}=; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age=0"))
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

/// A button. What is risky carries its proof: the passcode, or a passkey's answer that was made for it.
fn act(here: &Here<'_>, who: &Who) -> Response {
    let body = here.req.json();
    let (what, about) = (body["what"].as_str().unwrap_or_default(), &body["about"]);
    if here.loaded.config.app.pages == Pages::Mcp && !FOR_MCP.contains(&what) {
        return refuse(404, "moi's app shows only its sessions here: `moi init app` turns on the rest");
    }
    if !acts::ALL.contains(&what) {
        return refuse(404, "moi knows no such button: /api/v1/openapi.json has them all");
    }
    let token = who.session().is_none();
    if acts::BROWSER.contains(&what) && token {
        return Response::refused(
            403,
            "not_for_tokens",
            "a token can't do this: it is done in moi itself, in Settings",
        );
    }
    if acts::OWNER.contains(&what) && token {
        if let Err(refused) = auth::by_passcode(here, &body["proof"]) {
            return refused;
        }
    } else if let Some(purpose) = acts::risky(what, about)
        && let Err(refused) = auth::proven(here, &purpose, &body["proof"])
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
    "device out",
    "token make",
    "token stop",
];

fn graph(here: &Here<'_>) -> Result<Value, String> {
    if here.loaded.config.app.pages == Pages::Mcp {
        return Err("moi's app shows only its sessions here".into());
    }
    let q = |k: &str| here.req.query.get(k).map_or("", String::as_str);
    let app = match q("of") {
        "" => None,
        id => Some(super::state::under(here, id)?),
    };
    metrics::graph(&here.cx.host, &here.loaded, &here.db, q("metric"), q("range"), app.as_ref()).map(|g| json!(g))
}

/// The one-time link, while it works.
fn setup(here: &Here<'_>, code: &str) -> Response {
    match auth::setup_until(here, code) {
        Some(until) => Response::json(200, &json!({ "until": until })),
        None => refuse(410, "this link was used or ran out: `moi app passcode` on the server prints another"),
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
