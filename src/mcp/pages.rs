//! moi's own pages: Needs you, an approval, Grants, a root or write window, Activity, Passkeys, the
//! sign-in and grant page, the first passkey, and signing in. Plain HTML from the server, one
//! stylesheet and one small script (`assets/`), every state of the board's Screens.
//!
//! Spec: ARCHITECTURE.md § The connector (moi's own pages). Every value that comes from outside
//! (names, commands, plans, reasons) goes through [`esc`]; no page holds inline script or style, so
//! the pages' Content-Security-Policy allows none.

use std::fmt::Write as _;

use serde_json::Value;

use super::store::{Approval, Call, Grant, Job, Level, Passkey, Window};

/// Text for HTML: `&`, `<`, `>`, `"` and `'` written as entities.
#[must_use]
pub fn esc(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

/// What a page needs to know of the one who looks at it.
#[derive(Debug, Clone)]
pub struct Look {
    pub now: i64,
    /// Minutes east of UTC, as the browser said (`moi_tz`); 0 until it has.
    pub tz: i64,
    /// What approves on this device, in words: Face ID, Touch ID or the passkey.
    pub verifier: &'static str,
    /// How many things need the user: the tab's number.
    pub waiting: usize,
    /// The version of the stylesheet and script, for their addresses.
    pub assets: &'static str,
}

impl Look {
    /// `09:42`, in the user's own time.
    pub fn clock(&self, at: i64) -> String {
        let t = at + self.tz * 60;
        let rem = t.rem_euclid(86_400);
        format!("{:02}:{:02}", rem / 3600, rem % 3600 / 60)
    }

    /// `24 Dec`.
    pub fn day(&self, at: i64) -> String {
        let (_, m, d) = crate::host::civil_from_days((at + self.tz * 60).div_euclid(86_400));
        let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("{d} {}", month[usize::try_from(m - 1).unwrap_or(0).min(11)])
    }

    /// `09:42` today, `yesterday`, else `24 Dec`.
    pub fn when(&self, at: i64) -> String {
        let today = (self.now + self.tz * 60).div_euclid(86_400);
        match today - (at + self.tz * 60).div_euclid(86_400) {
            0 => self.clock(at),
            1 => "yesterday".into(),
            _ => self.day(at),
        }
    }
}

/// `58 min`, `3 h 12 min`, `6 days`.
#[must_use]
pub fn left(seconds: i64) -> String {
    let s = seconds.max(0);
    if s >= 2 * 86_400 {
        return format!("{} days", s / 86_400);
    }
    if s >= 86_400 {
        return "1 day".into();
    }
    let (h, m) = (s / 3600, (s % 3600) / 60);
    match (h, m) {
        (0, 0) => "less than a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

fn plural(n: usize, one: &str, many: &str) -> String {
    if n == 1 { format!("1 {one}") } else { format!("{n} {many}") }
}

const ICON_HOME: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M4 11l8-6 8 6v8a1 1 0 0 1-1 1h-4v-6H9v6H5a1 1 0 0 1-1-1z"/></svg>"#;
const ICON_KEY: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><circle cx="8" cy="15" r="4"/><path d="M11 12l8-8M16 7l2 2M14 9l2 2"/></svg>"#;
const ICON_GRANT: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linejoin="round" aria-hidden="true"><path d="M12 3l7 3v6c0 4-3 7-7 9-4-2-7-5-7-9V6z"/><path d="M9 12l2 2 4-4"/></svg>"#;
const ICON_LOG: &str = r#"<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" aria-hidden="true"><path d="M5 6h14M5 12h14M5 18h9"/></svg>"#;
/// The face the passkey sheet draws.
pub const FACE: &str = r#"<svg viewBox="0 0 64 64" fill="none" stroke="currentColor" stroke-width="2.6" stroke-linecap="round" aria-hidden="true"><path d="M6 20V12a6 6 0 0 1 6-6h8M44 6h8a6 6 0 0 1 6 6v8M58 44v8a6 6 0 0 1-6 6h-8M20 58h-8a6 6 0 0 1-6-6v-8"/><path class="f" stroke="var(--pink)" d="M23 24v5M41 24v5M32 25v11h-3M24 43c5 5 11 5 16 0"/></svg>"#;

/// The four places of the tab bar and the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    Grants,
    Activity,
    Passkeys,
    /// A page outside the tabs (sign-in, setup).
    None,
}

/// A whole page around `main`.
#[must_use]
pub fn frame(look: &Look, title: &str, tab: Tab, page: &str, top: &str, main: &str) -> String {
    let n = look.waiting;
    let counted = if n > 0 { format!("({n}) ") } else { String::new() };
    let mut html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover"><meta name="color-scheme" content="light dark"><meta name="theme-color" content="&#35;F5F0E6" media="(prefers-color-scheme: light)"><meta name="theme-color" content="&#35;17181F" media="(prefers-color-scheme: dark)"><meta name="apple-mobile-web-app-capable" content="yes"><meta name="apple-mobile-web-app-title" content="moi"><meta name="referrer" content="no-referrer"><title>{counted}{} · moi</title><link rel="icon" href="/assets/icon.svg" type="image/svg+xml"><link rel="apple-touch-icon" href="/assets/icon-180.png"><link rel="manifest" href="/manifest.webmanifest"><link rel="stylesheet" href="/assets/moi.css?v={v}"><script src="/assets/moi.js?v={v}" defer></script></head><body data-page="{page}" data-n="{n}"><div class="prog" aria-hidden="true"><i></i></div><div class="band ht" aria-hidden="true"></div>"#,
        esc(title),
        v = look.assets,
    );
    if tab == Tab::None {
        let _ = write!(html, r#"<main id="main" class="arrive">{main}</main></body></html>"#);
        return html;
    }
    let items = [
        (Tab::Home, "/", ICON_HOME, "Needs you", if n > 0 { n.to_string() } else { String::new() }),
        (Tab::Grants, "/grants", ICON_GRANT, "Grants", String::new()),
        (Tab::Activity, "/activity", ICON_LOG, "Activity", String::new()),
        (Tab::Passkeys, "/passkeys", ICON_KEY, "Passkeys", String::new()),
    ];
    let _ = write!(
        html,
        r#"<div class="app"><nav class="rail" aria-label="moi"><a class="logo" href="/" data-nav>moi</a>"#
    );
    for (t, href, icon, name, count) in &items {
        let current = if *t == tab { r#" aria-current="page""# } else { "" };
        let _ = write!(
            html,
            r#"<a href="{href}" data-nav{current}><span>{icon}</span><span>{name}</span><span class="q">{count}</span></a>"#
        );
    }
    let _ = write!(
        html,
        r#"<span class="chip"><span class="dot"></span>the real server</span></nav><div class="g"><header class="top"><a class="logo" href="/" data-nav>moi</a>{top}</header><main id="main" class="arrive">{main}</main></div></div><nav class="tabs" aria-label="moi">"#
    );
    for (t, href, icon, name, _) in &items {
        let current = if *t == tab { r#" aria-current="page""# } else { "" };
        let badge = if *t == Tab::Home && n > 0 { format!(r#" class="n" data-n="{n}""#) } else { String::new() };
        let _ = write!(html, r#"<a href="{href}" data-nav{current}><i{badge}>{icon}</i>{name}</a>"#);
    }
    html.push_str("</nav></body></html>");
    html
}

/// The chip at the top right: which server, or what is open.
#[must_use]
pub fn server_chip() -> String {
    r#"<span class="chip"><span class="dot"></span>the real server</span>"#.into()
}

fn row(state: &str, title: &str, sub: &str, right: &str) -> String {
    format!(
        r#"<div class="row"><i class="{state}"></i><div class="g"><b>{title}</b><span class="q sm">{sub}</span></div>{right}</div>"#
    )
}

// ------------------------------------------------------------------------------- plans and changes

/// A plan's command line as its title: `route remove photos.example.com`.
#[must_use]
pub fn command(plan: &Value) -> String {
    match plan["words"].as_array() {
        Some(words) => words.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
        None => plan["command"].as_str().unwrap_or_default().to_string(),
    }
}

/// `before → after`, `none` where nothing was.
fn before_after(change: &Value) -> String {
    let side = |v: &Value| v.as_str().map_or_else(|| "none".to_string(), |s| s.lines().next().unwrap_or(s).to_string());
    format!("{} → {}", side(&change["before"]), side(&change["after"]))
}

/// The undo code of a change: what follows `moi undo` in its undo, if that is what it is.
fn undo_code(change: &Value) -> Option<String> {
    let undo = change["undo"].as_str()?;
    let code = undo.trim_matches('`').strip_prefix("moi undo ")?;
    Some(code.split_whitespace().next()?.to_string())
}

/// The changes of a plan as rows: each waiting, being made, or done (`done` of them).
#[must_use]
pub fn changes(plan: &Value, done: usize, running: bool, codes: bool) -> String {
    let list = plan["changes"].as_array().cloned().unwrap_or_default();
    let mut out = String::from(r#"<div class="card" data-k="changes">"#);
    if list.is_empty() {
        let line = if plan["secrets_asked"].as_array().is_some_and(|s| !s.is_empty()) {
            "It goes on once you type the secret"
        } else if plan["partial"].is_string() {
            "What it changes depends on answers from outside"
        } else {
            "Nothing changes"
        };
        let _ = write!(out, "{}", row("st", line, &esc(&first_line(plan["output"].as_str().unwrap_or_default())), ""));
    }
    for (i, change) in list.iter().enumerate() {
        let state = if i < done {
            "st on"
        } else if running && i == done {
            "st run"
        } else {
            "st"
        };
        let code =
            if codes { undo_code(change).map(|c| format!(r#"<span class="mono q">{}</span>"#, esc(&c))) } else { None };
        let undo = match (codes, undo_code(change), change["undo"].as_str()) {
            (true, None, Some(u)) => format!(r#"<span class="mono q sm">undo: {}</span>"#, esc(u.trim_matches('`'))),
            _ => String::new(),
        };
        let _ = write!(
            out,
            r#"<div class="row" data-k="c{i}"><i class="{state}"></i><div class="g"><b>{}</b><span class="q sm">{}</span>{undo}</div>{}</div>"#,
            esc(change["what"].as_str().unwrap_or_default()),
            esc(&before_after(change)),
            code.unwrap_or_default()
        );
    }
    out.push_str("</div>");
    out
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

/// What runs underneath, folded: the files, programs and requests a plan would touch.
fn underneath(plan: &Value) -> String {
    let effects = plan["effects"].as_array().cloned().unwrap_or_default();
    if effects.is_empty() {
        return String::new();
    }
    let mut out = format!(
        r#"<details class="card pad rule"><summary class="q sm">Underneath: {}</summary><div class="blocks rule">"#,
        plural(effects.len(), "step", "steps")
    );
    for e in &effects {
        let line = match e["kind"].as_str() {
            Some("write") => format!("writes {}", e["path"].as_str().unwrap_or_default()),
            Some("remove") => format!("removes {}", e["path"].as_str().unwrap_or_default()),
            Some("dir") => format!("makes {}", e["path"].as_str().unwrap_or_default()),
            Some("link") => format!(
                "links {} → {}",
                e["path"].as_str().unwrap_or_default(),
                e["target"].as_str().unwrap_or_default()
            ),
            Some("mode") => {
                format!("sets {} to {}", e["path"].as_str().unwrap_or_default(), e["mode"].as_str().unwrap_or_default())
            }
            Some("run") => format!("runs {}", e["line"].as_str().unwrap_or_default()),
            Some("send") => {
                format!("{} {}", e["method"].as_str().unwrap_or_default(), e["to"].as_str().unwrap_or_default())
            }
            _ => continue,
        };
        let _ = write!(out, r#"<span class="mono">{}</span>"#, esc(&line));
    }
    out.push_str("</div></details>");
    out
}

// ------------------------------------------------------------------------------- Needs you

/// What the home page holds.
#[derive(Debug, Default)]
pub struct Home {
    pub waiting: Vec<(Approval, Value, Option<Grant>)>,
    pub windows: Vec<(Window, Option<Grant>, usize)>,
    pub running: Vec<(Job, Option<Grant>)>,
    pub lately: Vec<Call>,
    pub grants: usize,
}

fn window_line(w: &Window, g: Option<&Grant>, look: &Look) -> String {
    let who = g.map_or_else(|| "A session".to_string(), |g| g.name.clone());
    let _ = look;
    if w.kind == "root" { format!("{who} has root") } else { format!("{who} writes without asking") }
}

/// Needs you: what waits for the user, what runs, what happened lately.
#[must_use]
pub fn home(look: &Look, h: &Home) -> String {
    let n = h.waiting.len();
    let title = match n {
        0 => "Nothing needs you".to_string(),
        1 => "1 thing needs you".to_string(),
        n => format!("{n} things need you"),
    };
    let mut sub = format!("{} can use moi.", plural(h.grants, "session", "sessions"));
    if let Some((w, g, _)) = h.windows.iter().find(|(w, ..)| w.kind == "writes") {
        let _ = write!(sub, " {} until {}.", window_line(w, g.as_ref(), look), look.clock(w.until));
    }
    let mut main = format!(r#"<div class="split1"><h1>{}</h1><p class="q">{}</p>"#, esc(&title), esc(&sub));
    if n > 0 {
        main.push_str(r#"<div class="card" data-k="waiting">"#);
        for (a, plan, g) in &h.waiting {
            let who = g.as_ref().map_or("A session", |g| g.name.as_str());
            let count = plan["changes"].as_array().map_or(0, Vec::len);
            let what = if plan["tier"] == "exec" {
                "a command as root".to_string()
            } else {
                plural(count, "change", "changes")
            };
            let _ = write!(
                main,
                r#"<a class="row wide" href="/approve/{id}" data-nav data-k="a{id}"><i class="dot p"></i><div class="g"><b>{cmd}</b><span class="q sm">{who} · {what} · {left} left</span></div><span class="btn s k">See</span></a>"#,
                id = esc(&a.id),
                cmd = esc(&command(plan)),
                who = esc(who),
                left = left(a.until - look.now),
            );
        }
        main.push_str("</div>");
    }
    if !h.windows.is_empty() || !h.running.is_empty() {
        main.push_str(r#"<h2 class="head">Open now</h2><div class="card" data-k="open">"#);
        for (w, g, count) in &h.windows {
            let path = if w.kind == "root" { "root" } else { "writes" };
            let _ = write!(
                main,
                r#"<div class="row wide" data-k="w{id}"><i class="dot p"></i><a class="g" href="/grants/{grant}/{path}" data-nav><b>{line}</b><span class="q sm">{left} left · {count}</span></a><form method="post" action="/windows/{id}/end" data-confirm><button class="btn s">End</button></form></div>"#,
                id = esc(&w.id),
                grant = esc(&w.grant),
                line = esc(&window_line(w, g.as_ref(), look)),
                left = left(w.until - look.now),
                count = if w.kind == "root" {
                    plural(*count, "command", "commands")
                } else {
                    plural(*count, "change", "changes")
                },
            );
        }
        for (j, g) in &h.running {
            let who = g.as_ref().map_or("A session", |g| g.name.as_str());
            let _ = write!(
                main,
                r#"<div class="row wide" data-k="j{}"><i class="st run"></i><div class="g"><b>{}</b><span class="q sm">{} · running since {}</span></div></div>"#,
                esc(&j.id),
                esc(&job_title(j)),
                esc(who),
                look.clock(j.started)
            );
        }
        main.push_str("</div>");
    }
    main.push_str(r#"<h2 class="head">Lately</h2>"#);
    if h.lately.is_empty() {
        main.push_str(r#"<p class="q">Nothing yet. Add moi in Claude or ChatGPT from Grants.</p>"#);
    } else {
        main.push_str(r#"<div class="card" data-k="lately">"#);
        for c in h.lately.iter().take(8) {
            main.push_str(&call_row(c, look, false));
        }
        main.push_str("</div>");
    }
    main.push_str("</div>");
    frame(look, &title, Tab::Home, "home", &server_chip(), &main)
}

fn job_title(j: &Job) -> String {
    if j.kind == "exec" { format!("exec: {}", j.words) } else { j.words.clone() }
}

/// What a call came to, in a word, for the right edge of its row.
fn came_to(c: &Call) -> &'static str {
    let o = c.outcome.as_str();
    if o.starts_with("read") {
        "read"
    } else if o.contains("denied") {
        "denied"
    } else if o.contains("approved") {
        "approved"
    } else if o.starts_with("waits") {
        "waits"
    } else if o.starts_with("applying") || o.starts_with("ran") {
        "done"
    } else if o.starts_with("refused") {
        "refused"
    } else if o.starts_with("planned") {
        "planned"
    } else {
        ""
    }
}

fn call_row(c: &Call, look: &Look, activity: bool) -> String {
    let dot = match c.tool.as_str() {
        "moi_read" | "moi_commands" | "moi_wait" | "moi_plan" => "dot h",
        "moi_exec" => "dot p",
        _ if c.outcome.contains("approved") || c.outcome.contains("root") => "dot p",
        _ => "dot",
    };
    let who = if c.grant.is_empty() {
        "you".to_string()
    } else if c.who.is_empty() {
        "a session".to_string()
    } else {
        c.who.clone()
    };
    // a call of a tool is its command; what the user did is said in words
    let (title, sub) = match &c.words {
        Some(words) => {
            let words = if c.tool == "moi_exec" { format!("exec: {words}") } else { words.clone() };
            (words, format!("{who} · {}", c.outcome))
        }
        None => {
            let mut said = c.outcome.clone();
            if let Some(first) = said.get_mut(0..1) {
                first.make_ascii_uppercase();
            }
            (said, who)
        }
    };
    if activity {
        format!(
            r#"<div class="row"><span class="mono q">{}</span><div class="g"><b class="mono">{}</b><span class="q sm">{}</span></div><i class="{dot}"></i></div>"#,
            look.clock(c.at),
            esc(&title),
            esc(&sub)
        )
    } else {
        format!(
            r#"<div class="row wide"><i class="{dot}"></i><div class="g"><b>{}</b><span class="q sm">{} · {}</span></div><span class="q sm">{}</span></div>"#,
            esc(&title),
            esc(&sub),
            look.when(c.at),
            came_to(c)
        )
    }
}

// ------------------------------------------------------------------------------- an approval

/// Where an approval stands, as its page shows it.
#[derive(Debug, Clone)]
pub enum Standing {
    /// Waiting for the user.
    Waiting,
    /// Approved and being applied: how many changes are done.
    Applying(usize),
    Done {
        at: i64,
        seconds: f64,
    },
    Failed(String),
    Denied {
        at: i64,
        reason: Option<String>,
    },
    Expired {
        at: i64,
    },
    /// The server changed: the plan was made again.
    Changed,
}

/// What the approval page shows.
#[derive(Debug)]
pub struct Approve<'a> {
    pub approval: &'a Approval,
    pub plan: &'a Value,
    pub grant: Option<&'a Grant>,
    pub standing: Standing,
    /// The write windows the user may open with it, in hours; empty where none may be.
    pub windows: &'a [u64],
    /// Whether the user may approve with the PIN on this device.
    pub pin: bool,
}

/// The approval page in each of its states.
#[must_use]
pub fn approve(look: &Look, a: &Approve<'_>) -> String {
    let who = a.grant.map_or("A session", |g| g.name.as_str());
    let grant = a.grant.map_or_else(String::new, |g| format!("{} on {}", g.level.name(), g.server_words()));
    let cmd = command(a.plan);
    let exec = a.plan["tier"] == "exec";
    let count = a.plan["changes"].as_array().map_or(0, Vec::len);
    let id = esc(&a.approval.id);
    let mut main = String::new();
    match &a.standing {
        Standing::Waiting | Standing::Changed => {
            let chip = if matches!(a.standing, Standing::Changed) {
                "waits for you · plan made again".to_string()
            } else {
                format!("waits for you · {} left", left(a.approval.until - look.now))
            };
            let changed = matches!(a.standing, Standing::Changed);
            let title = if changed {
                "The server changed since this was asked".to_string()
            } else if exec {
                format!("Run as root: {cmd}?")
            } else {
                format!("{cmd}?")
            };
            let _ = write!(
                main,
                r#"<div class="split"><div class="g"><span class="chip p">{}</span><h1 class="t1">{}</h1><p class="q">Asked by <b>{}</b> at {} · {}</p>"#,
                esc(&chip),
                esc(&title),
                esc(who),
                look.clock(a.approval.made),
                esc(&grant)
            );
            if changed {
                let _ = write!(
                    main,
                    r#"<p class="q rule">Something that <span class="mono">moi {}</span> changes is not as it was when {} asked. Here is the plan as it is now.</p>"#,
                    esc(&cmd),
                    esc(who)
                );
            }
            if exec {
                let _ = write!(
                    main,
                    r#"<h3 class="head">The command</h3><div class="card pad mono">{}</div><p class="q rule">Where: {}. Its own time limit: {}.</p>"#,
                    esc(&cmd),
                    esc(a.plan["where"].as_str().unwrap_or("the real server")),
                    esc(a.plan["limit"].as_str().unwrap_or("10 min"))
                );
            } else {
                let _ = write!(
                    main,
                    r#"<h3 class="head">{}</h3>{}"#,
                    if changed { "What changes now" } else { "What changes" },
                    changes(a.plan, 0, false, false)
                );
                if let Some(partial) = a.plan["partial"].as_str() {
                    let _ = write!(main, r#"<p class="q sm rule">{}</p>"#, esc(partial));
                }
                main.push_str(&underneath(a.plan));
                let _ = write!(
                    main,
                    r#"<p class="q rule d-only">The command: <span class="mono">moi {}</span></p>"#,
                    esc(&cmd)
                );
            }
            main.push_str(r#"</div><aside><div class="panel">"#);
            let mut side = String::new();
            let why = a.approval.why.as_str();
            let _ = write!(
                side,
                r#"<h3 class="d-only">Why it waits</h3><p class="q rule">It waits because {}.{}</p>"#,
                esc(why),
                if exec { "" } else { " Each change can be undone." }
            );
            let _ = write!(side, r#"<form class="approve" method="post" action="/approve/{id}" data-approve="{id}">"#);
            for secret in a.plan["secrets_asked"].as_array().into_iter().flatten() {
                let _ = write!(
                    side,
                    r#"<h3 class="head">{}</h3><input class="field" type="password" name="secret:{}" autocomplete="off" required><p class="sm q rule">Typed here, saved by moi: {} never sees it.</p>"#,
                    esc(secret["subject"].as_str().unwrap_or("A secret")),
                    esc(secret["id"].as_str().unwrap_or_default()),
                    esc(who)
                );
            }
            if !a.windows.is_empty() {
                let _ = write!(
                    side,
                    r#"<fieldset class="card pad rule"><legend class="vh">A write window</legend><b>And let {} write without asking</b><div class="seg rule" role="radiogroup"><label><input type="radio" name="window" value="0" checked><span>No</span></label>"#,
                    esc(who)
                );
                for hours in a.windows {
                    let _ = write!(
                        side,
                        r#"<label><input type="radio" name="window" value="{hours}"><span>{hours} h</span></label>"#
                    );
                }
                side.push_str(r#"</div><p class="q sm rule" data-until>Root, secrets and data gone for good still ask.</p></fieldset>"#);
            }
            let _ = write!(
                side,
                r#"<label class="vh" for="reason">Reason, if you deny</label><textarea class="field t rule deny-only" id="reason" name="reason" placeholder="Reason, if you deny ({} is told)"></textarea><div class="btns"><button class="btn" name="answer" value="deny" formaction="/approve/{id}/deny">Deny</button><button class="btn k" name="answer" value="approve">{}</button></div>"#,
                esc(who),
                if changed { "Approve the new plan".to_string() } else { format!("Approve with {}", look.verifier) }
            );
            if a.pin {
                let _ = write!(
                    side,
                    r#"<p class="q sm rule c"><a href="/approve/{id}?pin=1" data-pin>Use your moi PIN instead</a></p>"#
                );
            }
            side.push_str("</form>");
            main.push_str(&side);
            main.push_str("</div></aside></div>");
            let _ = write!(
                main,
                r#"<div class="sheet" role="dialog" aria-label="{v}" aria-hidden="true">{FACE}<b>{v}</b><span class="q sm">Approving with your passkey for moi</span></div>"#,
                v = look.verifier
            );
        }
        Standing::Applying(done) => {
            let _ = write!(
                main,
                r#"<span class="chip p">approved · applying {} of {}</span><h1>{}</h1><p class="q">Asked by <b>{}</b> · {}</p><h3 class="head">What changes</h3>{}<p class="q rule">You can close this. {} is told when it ends.</p>"#,
                (done + 1).min(count.max(1)),
                count.max(1),
                esc(&cmd),
                esc(who),
                esc(&grant),
                changes(a.plan, *done, true, false),
                esc(who)
            );
        }
        Standing::Done { at, seconds } => {
            let _ = write!(
                main,
                r#"<div class="c"><div class="stamped"><span class="stamp land">APPROVED<small>{} · {} · MOI</small></span></div><h1 class="after">Done</h1><p class="q lead after">{}: {}, in {:.1} s. {} was told.</p></div>{}"#,
                esc(&look.day(*at).to_uppercase()),
                look.clock(*at),
                esc(&cmd),
                plural(count, "change", "changes"),
                seconds,
                esc(who),
                changes(a.plan, count, false, true)
            );
            if let Some(code) = a.plan["changes"].as_array().and_then(|c| c.iter().find_map(undo_code)) {
                let _ = write!(
                    main,
                    r#"<p class="q sm rule">Undo any of them: <span class="mono">moi undo {}</span></p>"#,
                    esc(&code)
                );
            }
        }
        Standing::Failed(why) => {
            let _ = write!(
                main,
                r#"<span class="chip p">approved · stopped</span><h1>It stopped</h1><p class="q">{}. What was done is in moi log, each with its undo; {} was told.</p><h3 class="head">What changes</h3>{}"#,
                esc(why),
                esc(who),
                changes(a.plan, 0, false, true)
            );
        }
        Standing::Denied { at, reason } => {
            let _ = write!(
                main,
                r#"<div class="c"><div class="stamped"><span class="stamp b land">DENIED<small>{} · {}</small></span></div><h1 class="after">Nothing changed</h1><p class="q lead after">{} was told{}</p></div>"#,
                esc(&look.day(*at).to_uppercase()),
                look.clock(*at),
                esc(who),
                if reason.is_some() { ", with your reason:" } else { "." }
            );
            if let Some(reason) = reason {
                let _ =
                    write!(main, r#"<div class="card pad after"><span class="quote">“{}”</span></div>"#, esc(reason));
            }
        }
        Standing::Expired { at } => {
            let _ = write!(
                main,
                r#"<span class="chip">ended at {}</span><h1>This one ran out</h1><p class="q">Nobody answered in time, so nothing changed. {} was told, and can ask again.</p><div class="faded rule">{}</div><div class="card pad head"><b>Already answered elsewhere?</b><p class="q sm">If you answer on your computer, this page shows that instead, with who and when.</p></div>"#,
                look.clock(*at),
                esc(who),
                changes(a.plan, 0, false, false)
            );
        }
    }
    frame(look, &format!("moi {cmd}"), Tab::Home, "approve", &server_chip(), &main)
}

// ------------------------------------------------------------------------------- grants

/// Grants: who may use moi, the windows open, root on the real server.
#[must_use]
pub fn grants(look: &Look, grants: &[Grant], windows: &[(Window, Option<Grant>, usize)], hours: &[u64]) -> String {
    let mut main = String::from(
        r#"<h1>Who may use moi</h1><p class="q">Given when you add moi to an app. Ending one stops its next call.</p>"#,
    );
    if grants.is_empty() {
        main.push_str(r#"<div class="card pad"><b>Add moi to Claude or ChatGPT</b><ol class="q blocks rule"><li>In Claude: Settings → Connectors → Add custom connector. In ChatGPT: Settings → Apps → Create.</li><li>Its address: this page's, with <span class="mono">/mcp</span> at the end.</li><li>Sign in with your passkey here, and choose what it may do.</li></ol></div>"#);
    } else {
        main.push_str(r#"<div class="card" data-k="grants">"#);
        for g in grants {
            let _ = write!(
                main,
                r#"<div class="row" data-k="g{id}"><i class="dot{p}"></i><div class="g"><b>{name}</b><span class="q sm">{level} · {server} · {left} left</span></div><form method="post" action="/grants/{id}/end" data-confirm><button class="btn s">End</button></form></div>"#,
                id = esc(&g.id),
                p = if g.level == Level::Exec { " p" } else { "" },
                name = esc(&g.name),
                level = g.level.name(),
                server = esc(&g.server_words()),
                left = left(g.until - look.now),
            );
        }
        main.push_str("</div>");
    }
    if !windows.is_empty() {
        main.push_str(r#"<h2 class="head">Open windows</h2><div class="card" data-k="windows">"#);
        for (w, g, count) in windows {
            let path = if w.kind == "root" { "root" } else { "writes" };
            let _ = write!(
                main,
                r#"<div class="row" data-k="w{id}"><i class="dot p"></i><a class="g" href="/grants/{grant}/{path}" data-nav><b>{line}</b><span class="q sm">{server} · {left} left · {count}</span></a><form method="post" action="/windows/{id}/end" data-confirm><button class="btn s">End</button></form></div>"#,
                id = esc(&w.id),
                grant = esc(&w.grant),
                line = esc(&window_line(w, g.as_ref(), look)),
                server = esc(&g.as_ref().map_or_else(|| "the real server".into(), Grant::server_words)),
                left = left(w.until - look.now),
                count = if w.kind == "root" {
                    plural(*count, "command", "commands")
                } else {
                    plural(*count, "change", "changes")
                },
            );
        }
        main.push_str("</div>");
    }
    let exec: Vec<&Grant> = grants.iter().filter(|g| g.level == Level::Exec && g.server == "real").collect();
    if !exec.is_empty() {
        let open = windows.iter().any(|(w, ..)| w.kind == "root");
        let _ = write!(
            main,
            r#"<h2 class="head">Root on the real server</h2><p class="q rule">{}</p>"#,
            if open {
                "Open for a session: its commands run without asking until the window ends."
            } else {
                "Off. Open a window and that session's commands run without asking."
            }
        );
        for g in exec {
            let _ = write!(
                main,
                r#"<form method="post" action="/grants/{id}/root" data-passkey="root:{id}" class="rule"><div class="seg" role="radiogroup">"#,
                id = esc(&g.id)
            );
            for (i, h) in hours.iter().enumerate() {
                let checked = if i == 1 || hours.len() == 1 { " checked" } else { "" };
                let _ = write!(
                    main,
                    r#"<label><input type="radio" name="hours" value="{h}"{checked}><span>{h} hour{}</span></label>"#,
                    if *h == 1 { "" } else { "s" }
                );
            }
            let _ = write!(main, r#"</div><button class="btn k rule">Open root for {}</button></form>"#, esc(&g.name));
        }
    }
    let chip = format!(r#"<span class="chip">{}</span>"#, plural(grants.len(), "grant", "grants"));
    frame(look, "Grants", Tab::Grants, "grants", &chip, &main)
}

/// A root window or a write window, live.
#[must_use]
pub fn window(look: &Look, w: &Window, g: Option<&Grant>, jobs: &[Job], more: bool) -> String {
    let who = g.map_or("A session", |g| g.name.as_str());
    let server = g.map_or_else(|| "the real server".into(), Grant::server_words);
    let open = w.closed.is_none() && w.until > look.now;
    let root = w.kind == "root";
    let chip = if open {
        format!(
            r#"<span class="chip f">{} · {} left</span>"#,
            if root { "root" } else { "writes" },
            left(w.until - look.now)
        )
    } else {
        format!(r#"<span class="chip">ended at {}</span>"#, look.clock(w.closed.unwrap_or(w.until)))
    };
    let title = if root { format!("{who} has root") } else { format!("{who} writes without asking") };
    let mut main = format!(
        r#"<h1>{}</h1><p class="q">On {}, until {}. {}</p>"#,
        esc(&title),
        esc(&server),
        look.clock(w.until),
        if root {
            "Every command shows here as it runs, and goes in moi log."
        } else {
            "Each change it makes shows here as it happens."
        }
    );
    if !root {
        let total = (w.until - w.opened).max(1);
        let gone = ((look.now - w.opened).max(0) * 100 / total).min(100);
        let _ = write!(
            main,
            r#"<div class="prog inline" data-k="time"><i data-w="{gone}"></i></div><h3 class="head">Done in this window</h3>"#
        );
    }
    if jobs.is_empty() {
        let _ = write!(main, r#"<p class="q">{}</p>"#, if root { "No command yet." } else { "Nothing yet." });
    } else {
        let _ = write!(main, r#"<div class="card{}" data-k="jobs">"#, if root { " typing" } else { "" });
        for j in jobs {
            if root {
                let exit = match (j.state.as_str(), j.exit) {
                    ("running", _) => r#"<i class="st run"></i>"#.to_string(),
                    (_, Some(code)) => format!(r#"<span class="mono exit">{code}</span>"#),
                    _ => r#"<span class="mono exit">–</span>"#.to_string(),
                };
                let _ = write!(
                    main,
                    r#"<div class="row top" data-k="j{}"><span class="mono q">{}</span><div class="g mono"><span class="cmd">{}</span></div>{}</div>"#,
                    esc(&j.id),
                    look.clock(j.started),
                    esc(&j.words),
                    exit
                );
            } else {
                let (state, sub) = match j.state.as_str() {
                    "running" => ("st run", "now".to_string()),
                    "done" => (
                        "st on",
                        format!(
                            "{} · {}",
                            look.clock(j.started),
                            plural(j.changes.as_array().map_or(0, Vec::len), "change", "changes")
                        ),
                    ),
                    other => ("st", format!("{} · {other}", look.clock(j.started))),
                };
                let code = j.changes.as_array().and_then(|c| c.iter().find_map(undo_code));
                let _ = write!(
                    main,
                    r#"<div class="row" data-k="j{}"><i class="{state}"></i><div class="g"><b>{}</b><span class="q sm">{}</span></div>{}</div>"#,
                    esc(&j.id),
                    esc(&j.words),
                    esc(&sub),
                    code.map(|c| format!(r#"<span class="mono q">{}</span>"#, esc(&c))).unwrap_or_default()
                );
            }
        }
        main.push_str("</div>");
    }
    if !root {
        main.push_str(r#"<p class="q sm rule">Still asks you: root, secrets, data gone for good.</p>"#);
    }
    if open {
        let id = esc(&w.id);
        main.push_str(r#"<div class="btns">"#);
        if more {
            let _ = write!(
                main,
                r#"<form method="post" action="/windows/{id}/more" data-passkey="more:{id}"><button class="btn">1 hour more</button></form>"#
            );
        }
        let _ = write!(
            main,
            r#"<form method="post" action="/windows/{id}/end"><button class="btn k">End {}</button></form></div>"#,
            if root { "the window now" } else { "it now" }
        );
    }
    frame(look, &title, Tab::Grants, if root { "root" } else { "writes" }, &chip, &main)
}

// ------------------------------------------------------------------------------- activity

/// Activity: every call, newest first, all, changes or root.
#[must_use]
pub fn activity(look: &Look, calls: &[Call], filter: &str) -> String {
    let mut main = String::from(
        r#"<h1>Activity</h1><p class="q">Every call from every session, newest first. Changes are in moi log too.</p><nav class="seg" aria-label="Which calls">"#,
    );
    for (f, name) in [("all", "All"), ("changes", "Changes"), ("root", "Root")] {
        let current = if f == filter { r#" aria-current="page""# } else { "" };
        let _ = write!(main, r#"<a href="/activity?f={f}" data-nav{current}>{name}</a>"#);
    }
    main.push_str("</nav>");
    let shown: Vec<&Call> = calls
        .iter()
        .filter(|c| match filter {
            "changes" => matches!(c.tool.as_str(), "moi_apply") || c.outcome.contains("change"),
            "root" => c.tool == "moi_exec",
            _ => true,
        })
        .collect();
    if shown.is_empty() {
        main.push_str(r#"<p class="q head">Nothing yet.</p>"#);
    } else {
        let mut day = i64::MIN;
        let mut open = false;
        for c in shown {
            let d = (c.at + look.tz * 60).div_euclid(86_400);
            if d != day {
                if open {
                    main.push_str("</div>");
                }
                let today = (look.now + look.tz * 60).div_euclid(86_400);
                let name = match today - d {
                    0 => "Today".to_string(),
                    1 => "Yesterday".to_string(),
                    _ => look.day(c.at),
                };
                let _ = write!(main, r#"<h3 class="head">{name}</h3><div class="card">"#);
                day = d;
                open = true;
            }
            main.push_str(&call_row(c, look, true));
        }
        if open {
            main.push_str("</div>");
        }
    }
    frame(look, "Activity", Tab::Activity, "activity", &server_chip(), &main)
}

// ------------------------------------------------------------------------------- passkeys

/// Passkeys: each one, Remove, Add this device.
#[must_use]
pub fn passkeys(look: &Look, keys: &[Passkey]) -> String {
    let mut main = String::from(
        r#"<h1>Passkeys</h1><p class="q">Only these can approve, open root windows or give a grant. Each is kept on its device, never on the server.</p><div class="card" data-k="keys">"#,
    );
    for k in keys {
        let used = k.used.map_or_else(|| "never used".to_string(), |u| format!("used {}", look.when(u)));
        let _ = write!(
            main,
            r#"<div class="row" data-k="k{}"><i class="dot"></i><div class="g"><b>{}</b><span class="q sm">added {} · {}</span></div><form method="post" action="/passkeys/{}/remove" data-passkey="remove:{}"><button class="btn s">Remove</button></form></div>"#,
            esc(&k.credential.id),
            esc(&k.name),
            look.day(k.made),
            used,
            esc(&k.credential.id),
            esc(&k.credential.id)
        );
    }
    main.push_str(r#"</div><button class="btn rule" type="button" data-register="add">Add this device</button><p class="q sm rule">Lost every device? <span class="mono">moi mcp passkey</span> on the server prints a one-time link.</p>"#);
    let chip = format!(r#"<span class="chip">{}</span>"#, plural(keys.len(), "passkey", "passkeys"));
    frame(look, "Passkeys", Tab::Passkeys, "passkeys", &chip, &main)
}

// ------------------------------------------------------------------------------- signing in

/// Signing in to moi's pages with a passkey.
#[must_use]
pub fn sign_in(look: &Look, then: &str) -> String {
    let main = format!(
        r#"<div class="center"><div class="c"><span class="logo big">moi</span><h1 class="head">Sign in to moi</h1><p class="q lead">With the passkey you made for moi's pages.</p><button class="btn k" type="button" data-signin="{}">Sign in with {}</button><p class="q sm rule"><a href="/pin?then={}" data-nav>Use your moi PIN instead</a></p></div></div>"#,
        esc(then),
        look.verifier,
        esc(&super::http::encode(then))
    );
    frame(look, "Sign in", Tab::None, "signin", "", &main)
}

/// The PIN pad, where no passkey works on this device.
#[must_use]
pub fn pin(look: &Look, then: &str, tries_left: i64, locked: Option<i64>) -> String {
    let mut main = String::from(
        r#"<div class="top"><span class="logo">moi</span><span class="chip"><span class="dot"></span>the real server</span></div><div class="c pinpage"><h1>Your moi PIN</h1><p class="q lead">This device can't use a passkey, so moi asks for the PIN you set with <span class="mono">moi mcp pin</span>.</p>"#,
    );
    if let Some(until) = locked {
        let _ = write!(
            main,
            r#"<p class="q">Locked until {} after 5 wrong tries. The push told you.</p></div>"#,
            look.clock(until)
        );
        return frame(look, "Your moi PIN", Tab::None, "pin", "", &main);
    }
    let _ = write!(
        main,
        r#"<form method="post" action="/pin" data-pinpad><input type="hidden" name="then" value="{}"><input class="vh" name="pin" inputmode="numeric" autocomplete="one-time-code" pattern="[0-9]{{6}}" maxlength="6" aria-label="PIN"><div class="pins" aria-hidden="true">"#,
        esc(then)
    );
    for _ in 0..6 {
        main.push_str("<i></i>");
    }
    main.push_str(r#"</div><div class="keys">"#);
    for k in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "", "0", "⌫"] {
        if k.is_empty() {
            main.push_str("<span></span>");
        } else {
            let _ = write!(
                main,
                r#"<button type="button" data-key="{k}" aria-label="{}">{k}</button>"#,
                if k == "⌫" { "Delete" } else { k }
            );
        }
    }
    let _ = write!(
        main,
        r#"</div></form><p class="q sm rule">{} tries left, then it locks for 15 minutes and the push tells you.</p></div>"#,
        tries_left
    );
    frame(look, "Your moi PIN", Tab::None, "pin", "", &main)
}

/// The first passkey, from the one-time link.
#[must_use]
pub fn setup(look: &Look, code: Option<&str>) -> String {
    let main = match code {
        Some(code) => format!(
            r#"<div class="center"><div class="c"><span class="logo big">moi</span><div class="stamped"><span class="stamp land welcome">WELCOME<small>FIRST PASSKEY</small></span></div><h1>Make moi's sign-in</h1><p class="q lead wide">This link came from <span class="mono">moi init mcp</span> and works once, for 15 minutes. Your passkey is what approves changes, from now on.</p><button class="btn k narrow" type="button" data-register="setup:{}">Make a passkey with {}</button><p class="q sm rule">Then add your phone from its Passkeys page.</p></div></div>"#,
            esc(code),
            look.verifier
        ),
        None => r#"<div class="center"><div class="c"><span class="logo big">moi</span><h1 class="head">Used or ran out</h1><p class="q lead">A setup link works once, for 15 minutes: run <span class="mono">moi mcp passkey</span> on the server for a new one.</p></div></div>"#.to_string(),
    };
    frame(look, "Your first passkey", Tab::None, "setup", "", &main)
}

/// The sign-in and grant page an app sends the user to.
#[must_use]
pub fn authorize(
    look: &Look,
    app: &str,
    signed_in: bool,
    fields: &[(String, String)],
    servers: &[String],
    days: &[(Level, u64)],
) -> String {
    let mut hidden = String::new();
    for (n, v) in fields {
        let _ = write!(hidden, r#"<input type="hidden" name="{}" value="{}">"#, esc(n), esc(v));
    }
    let mut main = format!(
        r#"<div class="center"><div><div class="c"><span class="logo big">moi</span></div><div class="card pad big"><form method="post" action="/oauth/authorize" data-passkey="grant" class="grant">{hidden}"#
    );
    if signed_in {
        main.push_str(r#"<span class="chip f">✓ signed in with your passkey</span>"#);
    }
    let _ = write!(
        main,
        r#"<h1 class="head">{} wants to use moi</h1><p class="q">On this server. Choose what it may do; you can change or end it later on Grants.</p><h3 class="head">What it may do</h3><div class="seg" role="radiogroup" data-says>"#,
        esc(app)
    );
    for (level, _) in days {
        let checked = if *level == Level::Write { " checked" } else { "" };
        let _ = write!(
            main,
            r#"<label><input type="radio" name="level" value="{l}" data-says="{s}"{checked}><span>{l}</span></label>"#,
            l = level.name(),
            s = esc(level.says())
        );
    }
    let _ = write!(
        main,
        r#"</div><p class="q sm rule" data-said>{}</p><div class="pair"><div class="g"><h3 class="head">On</h3><div class="seg" role="radiogroup">"#,
        esc(Level::Write.says())
    );
    for (i, s) in servers.iter().enumerate() {
        let name = if s == "real" { "the real server".to_string() } else { s.clone() };
        let checked = if i == 0 { " checked" } else { "" };
        let _ = write!(
            main,
            r#"<label><input type="radio" name="server" value="{}"{checked}><span>{}</span></label>"#,
            esc(s),
            esc(&name)
        );
    }
    main.push_str(r#"</div></div><div class="until"><h3 class="head">Until</h3><div class="seg" role="radiogroup">"#);
    for (d, checked) in [(1, ""), (7, " checked"), (30, "")] {
        let _ =
            write!(main, r#"<label><input type="radio" name="days" value="{d}"{checked}><span>{d} d</span></label>"#);
    }
    let _ = write!(
        main,
        r#"</div></div></div><h3 class="head">Its name</h3><input class="field t" name="name" value="{}" maxlength="60" required><div class="btns"><button class="btn" name="answer" value="cancel" formnovalidate>Cancel</button><button class="btn k" name="answer" value="allow">Allow with {}</button></div></form></div></div></div>"#,
        esc(&format!("{app}, {}", "this device")),
        look.verifier
    );
    frame(look, &format!("{app} wants to use moi"), Tab::None, "authorize", "", &main)
}

/// A page that says what went wrong, plainly.
#[must_use]
pub fn trouble(look: &Look, title: &str, words: &str) -> String {
    let main = format!(
        r#"<div class="center"><div class="c"><span class="logo big">moi</span><h1 class="head">{}</h1><p class="q lead">{}</p><a class="btn" href="/" data-nav>Needs you</a></div></div>"#,
        esc(title),
        esc(words)
    );
    frame(look, title, Tab::None, "trouble", "", &main)
}
