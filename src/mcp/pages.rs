//! moi's own pages: Needs you, an approval, Grants, a root or write window, Activity, Passkeys, the
//! sign-in and grant page, the first passkey, and signing in. Plain HTML from the server, one
//! stylesheet and two small scripts (`assets/`); each page starts with its prints ([`super::prints`]).
//!
//! Spec: ARCHITECTURE.md § The connector (moi's own pages). Every value that comes from outside
//! (names, commands, plans, reasons) goes through [`esc`]; no page holds inline script or style, so
//! the pages' Content-Security-Policy allows none. What a page's script updates in place is found by
//! its key, `data-k`: the same thing has the same key each time the page is read.

use std::fmt::Write as _;

use serde_json::Value;

use super::prints::{self, GHOST, Picture, Print, drain, full, proof, series, small};
use super::store::{Approval, Call, Grant, Job, Level, Passkey, Window};
use super::tiers;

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

/// A window that is open now, for the chip every page shows of it.
#[derive(Debug, Clone)]
pub struct Open {
    pub root: bool,
    pub grant: String,
    pub until: i64,
}

/// What a page needs to know of the one who looks at it.
#[derive(Debug, Clone)]
pub struct Look {
    pub now: i64,
    /// Minutes east of UTC, as the browser said (`moi_tz`); 0 until it has.
    pub tz: i64,
    /// What approves on this device, in words: Face ID, Touch ID or the passkey.
    pub verifier: &'static str,
    /// The version of the stylesheet and scripts, for their addresses.
    pub assets: &'static str,
    /// How many things need the user: the tab's number. This and what follows is only told to a
    /// signed-in browser.
    pub waiting: usize,
    pub grants: usize,
    pub keys: usize,
    pub open: Vec<Open>,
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
        let (_, m, d) = crate::host::civil_from_days(self.day_number(at));
        let month = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
        format!("{d} {}", month[usize::try_from(m - 1).unwrap_or(0).min(11)])
    }

    /// The day `at` falls on for the user, counted from 1970.
    fn day_number(&self, at: i64) -> i64 {
        (at + self.tz * 60).div_euclid(86_400)
    }

    /// `09:42` today, `yesterday`, else `24 Dec`.
    pub fn when(&self, at: i64) -> String {
        match self.day_number(self.now) - self.day_number(at) {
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

/// The part of `whole` that `left` is, 0 to 1.
#[allow(clippy::cast_precision_loss)] // seconds of a few days at most
fn part(left: i64, whole: i64) -> f64 {
    left.max(0) as f64 / whole.max(1) as f64
}

// ------------------------------------------------------------------------------- the frame

/// The tabs' icons: drawn as thin lines over a fill a little out of register, which the tab you are on has.
const ICON_HOME: &str = "M4 8.5Q4 4 12 4T20 8.5V10q0 1-1 1H16.5q-1 0-1-1V9q-3.5-1-7 0v1q0 1-1 1H5q-1 0-1-1ZM7 12.5Q12 10.5 17 12.5L19 19q.2 1-1 1H6q-1.2 0-1-1ZM12 14.6a1.7 1.7 0 1 0 .01 0";
const ICON_GRANT: &str = "M3 7H21V10a2 2 0 0 0 0 4V17H3V14a2 2 0 0 0 0-4ZM15.5 8.5V9.5M15.5 11.5V12.5M15.5 14.5V15.5";
const ICON_LOG: &str = "M3.5 4.5H20.5V19.5H3.5ZM3.5 12H20.5M12 4.5V19.5";
const ICON_KEY: &str = "M8 7.5a4.5 4.5 0 1 0 .01 0M12.5 12H21V15.5M17.5 12V14.5";

fn icon(path: &str) -> String {
    format!(
        r#"<svg class="ic" viewBox="0 0 24 24" aria-hidden="true"><path class="fi" d="{path}"/><path class="li" d="{path}"/></svg>"#
    )
}

/// The four places of the tab bar and the rail.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Home,
    Grants,
    Activity,
    Passkeys,
    /// A page outside the tabs (signing in, the first passkey): a wall of prints beside its words.
    None,
}

/// One page: what goes into the frame.
struct Page<'a> {
    title: &'a str,
    tab: Tab,
    /// The page's name, for the stylesheet and the script.
    name: &'a str,
    /// The chip at the top right of a phone, in place of the open window's or the server's.
    chip: Option<String>,
    /// Its prints.
    art: String,
    main: String,
    /// Whether a phone's own bar of buttons stands where the tabs are.
    bar: bool,
}

impl Look {
    /// The chip of a window that is open: `writes · 3 h left`.
    fn open_chip(&self, w: &Open) -> String {
        let s = (w.until - self.now).max(0);
        let left = if s >= 3600 { format!("{} h left", s / 3600) } else { format!("{} left", left(s)) };
        let (kind, name, class) = if w.root { ("root", "root", "f") } else { ("writes", "writes", "w") };
        format!(
            r#"<a class="chip {class}" href="/grants/{}/{kind}" data-nav data-k="open-{kind}">{name} · {left}</a>"#,
            esc(&w.grant)
        )
    }

    /// What a phone shows at the top right: root before writes, else the server.
    fn chip(&self) -> String {
        let first = self.open.iter().find(|w| w.root).or_else(|| self.open.first());
        first.map_or_else(|| SERVER.to_string(), |w| self.open_chip(w))
    }
}

const SERVER: &str = r#"<span class="chip" data-k="server"><i></i>the real server</span>"#;

/// A whole page.
fn frame(look: &Look, p: &Page<'_>) -> String {
    let n = look.waiting;
    let counted = if n > 0 { format!("({n}) ") } else { String::new() };
    let wall = p.tab == Tab::None;
    let mut html = format!(
        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><meta name="viewport" content="width=device-width,initial-scale=1,viewport-fit=cover"><meta name="color-scheme" content="light dark"><meta name="theme-color" content="&#35;F5F0E6" media="(prefers-color-scheme: light)"><meta name="theme-color" content="&#35;17181F" media="(prefers-color-scheme: dark)"><meta name="apple-mobile-web-app-capable" content="yes"><meta name="apple-mobile-web-app-status-bar-style" content="default"><meta name="apple-mobile-web-app-title" content="moi"><meta name="referrer" content="no-referrer"><title>{counted}{title} · moi</title><link rel="icon" href="/assets/icon.svg" type="image/svg+xml"><link rel="apple-touch-icon" href="/assets/icon-180.png"><link rel="manifest" href="/manifest.webmanifest"><link rel="stylesheet" href="/assets/moi.css?v={v}"><meta name="prints" content="/assets/prints.bin?v={v}"><script type="module" src="/assets/prints.js?v={v}"></script><script type="module" src="/assets/moi.js?v={v}"></script></head><body data-page="{name}" data-frame="{frame}" data-verifier="{verifier}"{bar}>"#,
        title = esc(p.title),
        v = look.assets,
        name = p.name,
        frame = if wall { "wall" } else { "app" },
        verifier = look.verifier,
        bar = if p.bar { " data-bar" } else { "" },
    );
    if wall {
        let _ = write!(
            html,
            r#"<header class="top"><span class="logo">moi</span>{SERVER}</header><main id="main" class="wall">{}<div class="body"><div class="g">{}</div></div></main></body></html>"#,
            p.art, p.main
        );
        return html;
    }
    let count = |n: usize| if n > 0 { n.to_string() } else { String::new() };
    let items = [
        (Tab::Home, "/", ICON_HOME, "Needs you", count(n)),
        (Tab::Grants, "/grants", ICON_GRANT, "Grants", count(look.grants)),
        (Tab::Activity, "/activity", ICON_LOG, "Activity", String::new()),
        (Tab::Passkeys, "/passkeys", ICON_KEY, "Passkeys", count(look.keys)),
    ];
    html.push_str(r#"<div class="app"><nav class="rail" aria-label="moi"><a class="logo" href="/" data-nav>moi</a>"#);
    for (t, href, path, name, count) in &items {
        let current = if *t == p.tab { r#" aria-current="page""# } else { "" };
        let _ = write!(
            html,
            r#"<a class="to" href="{href}" data-nav{current}>{}<span>{name}</span><em>{count}</em></a>"#,
            icon(path)
        );
    }
    let open: String = look.open.iter().map(|w| look.open_chip(w)).collect();
    let _ = write!(
        html,
        r#"<div class="chips">{open}{SERVER}</div></nav><div class="col"><header class="top"><a class="logo" href="/" data-nav>moi</a>{}</header><main id="main">{}{}</main></div></div><nav class="tabs" aria-label="moi">"#,
        p.chip.clone().unwrap_or_else(|| look.chip()),
        p.art,
        p.main
    );
    for (t, href, path, name, _) in &items {
        let current = if *t == p.tab { r#" aria-current="page""# } else { "" };
        let badge = if *t == Tab::Home && n > 0 { format!("<em>{n}</em>") } else { String::new() };
        let _ = write!(html, r#"<a href="{href}" data-nav{current}>{}{badge}<span>{name}</span></a>"#, icon(path));
    }
    html.push_str("</nav></body></html>");
    html
}

/// The words of a page under its prints. `key` is what the page is of: the same page read again is
/// changed in place, another one arrives.
fn body(key: &str, inner: &str) -> String {
    format!(r#"<div class="body" data-k="{key}"><div class="g">{inner}</div></div>"#)
}

/// One thing in a list: a card of its own. `lead` is what stands before its words, `right` after them;
/// all but the key is HTML.
fn row(key: &str, lead: &str, title: &str, sub: &str, right: &str) -> String {
    format!(
        r#"<div class="card row" data-k="{key}">{lead}<div class="g"><b>{title}</b><span class="q sm">{sub}</span></div>{right}</div>"#
    )
}

/// The same, whose words open a page.
fn linked(key: &str, lead: &str, href: &str, title: &str, sub: &str, right: &str) -> String {
    format!(
        r#"<div class="card row" data-k="{key}">{lead}<a class="g" href="{href}" data-nav><b>{title}</b><span class="q sm">{sub}</span></a>{right}</div>"#
    )
}

const RUNNING: &str = r#"<i class="st run"></i>"#;

/// `End` on a row: a form of its own.
fn end(action: &str, name: &str) -> String {
    format!(
        r#"<form method="post" action="{action}/end" data-end><button class="btn s" aria-label="End {name}">End</button></form>"#
    )
}

// ------------------------------------------------------------------------------- plans and changes

/// A plan's command line as its title: `route remove photos.example.com`.
#[must_use]
pub fn command(plan: &Value) -> String {
    words(plan).map_or_else(|| plan["command"].as_str().unwrap_or_default().to_string(), |w| w.join(" "))
}

fn words(plan: &Value) -> Option<Vec<String>> {
    Some(plan["words"].as_array()?.iter().filter_map(Value::as_str).map(str::to_string).collect())
}

/// What a plan asks of the user, in words: "Remove the name photos", "Run as root: uptime".
#[must_use]
pub fn asks(plan: &Value) -> String {
    if plan["tier"] == "exec" {
        let line = command(plan);
        // a long command is read where it stands whole, not in a title
        return if line.chars().count() > 40 || line.contains('\n') {
            "Run a command as root".into()
        } else {
            format!("Run as root: {line}")
        };
    }
    let secret = plan["secrets_asked"].as_array().filter(|s| s.len() == 1).and_then(|s| s[0]["subject"].as_str());
    match (words(plan), secret) {
        (Some(w), Some(subject)) if w.starts_with(&["secret".into(), "set".into()]) => {
            format!("Save a new {}", subject.trim_end_matches('?'))
        }
        (Some(w), _) => tiers::asks(&w),
        (None, _) => command(plan),
    }
}

/// What ties an answer to what its page showed: a hash of everything a yes agrees to. It goes with the
/// answer, and an answer to another plan than the one that waits now is refused.
#[must_use]
pub fn shown(plan: &Value) -> String {
    let agreed: Vec<&Value> =
        ["tier", "words", "command", "place", "limit", "digest", "changes", "asked", "secrets_asked"]
            .map(|k| &plan[k])
            .to_vec();
    super::store::hash(&serde_json::to_string(&agreed).unwrap_or_default())[..32].to_string()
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

fn list(plan: &Value, key: &str) -> Vec<Value> {
    plan[key].as_array().cloned().unwrap_or_default()
}

fn what(change: &Value) -> &str {
    change["what"].as_str().unwrap_or_default()
}

/// A series that counts a plan's changes, each in the inks and with the dots that `inks` gives for its
/// place; one print of the command where the plan names no change.
fn prints_of(plan: &Value, inks: impl Fn(usize) -> (&'static str, u8)) -> String {
    let one = |i: usize, picture: Picture| {
        let (inks, thin) = inks(i);
        Print::new(picture, inks).key(&format!("c{i}")).thin(thin)
    };
    if plan["tier"] == "exec" {
        return series(&[one(0, Picture::Match)]);
    }
    let changes = list(plan, "changes");
    if changes.is_empty() {
        return series(&[one(0, Picture::of_command(&command(plan)))]);
    }
    series(&changes.iter().enumerate().map(|(i, c)| one(i, Picture::of_change(what(c)))).collect::<Vec<_>>())
}

/// How far the changes of a plan are.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Far {
    Planned,
    /// This many made, the next one being made.
    Applying(usize),
    /// All of these made, with their undo codes.
    Made,
}

/// The changes of a plan, each a card with its state.
fn changes(plan: &Value, far: Far) -> String {
    let list = list(plan, "changes");
    let mut out = String::from(r#"<div class="blocks" data-k="changes">"#);
    if list.is_empty() {
        let line = if plan["secrets_asked"].as_array().is_some_and(|s| !s.is_empty()) {
            "It goes on once you type the secret"
        } else if plan["partial"].is_string() {
            "What it changes depends on answers from outside"
        } else {
            "Nothing changes"
        };
        let state = match far {
            Far::Planned => r#"<i class="st"></i>"#,
            Far::Applying(_) => RUNNING,
            Far::Made => r#"<i class="st on"></i>"#,
        };
        out.push_str(&row("c0", state, line, &esc(&first_line(plan["output"].as_str().unwrap_or_default())), ""));
    }
    for (i, change) in list.iter().enumerate() {
        let state = match far {
            Far::Applying(done) if i == done => "st run",
            Far::Applying(done) if i < done => "st on",
            Far::Made => "st on",
            _ => "st",
        };
        let code = if far == Far::Made { undo_code(change) } else { None };
        let undo = match (far, &code, change["undo"].as_str()) {
            (Far::Made, None, Some(u)) => format!("<br>undo: <span class=\"mono\">{}</span>", esc(u.trim_matches('`'))),
            _ => String::new(),
        };
        out.push_str(&row(
            &format!("c{i}"),
            &format!(r#"<i class="{state}"></i>"#),
            &esc(what(change)),
            &format!("{}{undo}", esc(&before_after(change))),
            &code.map(|c| format!(r#"<span class="mono q">{}</span>"#, esc(&c))).unwrap_or_default(),
        ));
    }
    out.push_str("</div>");
    out
}

/// A line with its first letter a capital.
fn capital(line: &str) -> String {
    let mut line = line.to_string();
    if let Some(first) = line.get_mut(0..1) {
        first.make_ascii_uppercase();
    }
    line
}

fn first_line(text: &str) -> String {
    text.lines().map(str::trim).find(|l| !l.is_empty()).unwrap_or("").to_string()
}

/// The questions the command asks and what each is answered with: a yes to the plan is a yes to these.
fn answers(plan: &Value, who: &str) -> String {
    let asked: Vec<Value> = list(plan, "asked").into_iter().filter(|q| q["kind"] != "secret").collect();
    if asked.is_empty() {
        return String::new();
    }
    let mut out = String::from(r#"<h2>What it answers</h2><div class="blocks" data-k="answers">"#);
    for (i, q) in asked.iter().enumerate() {
        let answer = q["answer"].as_str().filter(|a| !a.is_empty()).unwrap_or("nothing");
        let by = if q["given"] == true { format!("{who}'s answer") } else { "as moi would by itself".to_string() };
        let question = serde_json::from_value::<crate::host::dry::Asked>(q.clone()).map(|q| q.question());
        let question = esc(&question.unwrap_or_else(|_| q["text"].as_str().unwrap_or_default().to_string()));
        out.push_str(&row(&format!("q{i}"), "", &question, &format!("{} · {by}", esc(answer)), ""));
    }
    out.push_str("</div>");
    out
}

/// What runs underneath, folded: the files, programs and requests a plan would touch.
fn underneath(plan: &Value) -> String {
    let effects = list(plan, "effects");
    if effects.is_empty() {
        return String::new();
    }
    let mut out = format!(
        r#"<details class="card pad after"><summary class="q sm">Underneath: {}</summary><div class="steps">"#,
        plural(effects.len(), "step", "steps")
    );
    for e in &effects {
        let of = |key: &str| e[key].as_str().unwrap_or_default();
        let line = match e["kind"].as_str() {
            Some("write") => format!("writes {}", of("path")),
            Some("remove") => format!("removes {}", of("path")),
            Some("dir") => format!("makes {}", of("path")),
            Some("link") => format!("links {} → {}", of("path"), of("target")),
            Some("mode") => format!("sets {} to {}", of("path"), of("mode")),
            Some("run") => format!("runs {}", of("line")),
            Some("send") => format!("{} {}", of("method"), of("to")),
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

fn name_of(g: Option<&Grant>) -> &str {
    g.map_or("A session", |g| g.name.as_str())
}

/// The windows open now, each a row with its End.
fn window_rows(look: &Look, windows: &[(Window, Option<Grant>, usize)]) -> String {
    let mut out = String::new();
    for (w, g, count) in windows {
        let who = esc(name_of(g.as_ref()));
        let (path, lead, title, done) = if w.kind == "root" {
            ("root", small(Picture::Match, "g"), format!("{who} has root"), plural(*count, "command", "commands"))
        } else {
            let done = plural(*count, "change", "changes");
            ("writes", small(Picture::Pencil, "d"), format!("{who} writes without asking"), done)
        };
        out.push_str(&linked(
            &format!("w-{}", esc(&w.id)),
            &lead,
            &format!("/grants/{}/{path}", esc(&w.grant)),
            &title,
            &format!("<span data-num>{} left</span> · {done}", left(w.until - look.now)),
            &end(&format!("/windows/{}", esc(&w.id)), &title),
        ));
    }
    out
}

/// How many prints a page has where there is nothing to count: a phone shows the first four.
const IDLE: usize = 6;

/// Needs you: what waits for the user, what runs, what happened lately.
#[must_use]
pub fn home(look: &Look, h: &Home) -> String {
    let n = h.waiting.len();
    let title = match n {
        0 => "Nothing needs you".to_string(),
        1 => "1 thing needs you".to_string(),
        n => format!("{n} things need you"),
    };
    let phones: Vec<Print> = (0..IDLE.max(n))
        .map(|i| Print::new(Picture::Phone, if i < n { full(i) } else { GHOST }).key(&format!("p{i}")))
        .collect();
    let mut main =
        format!(r#"<h1>{title}</h1><p class="q">{} can use moi.</p>"#, plural(h.grants, "session", "sessions"));
    if n > 0 {
        main.push_str(r#"<div class="blocks" data-k="waiting">"#);
        for (a, plan, g) in &h.waiting {
            let id = esc(&a.id);
            let first = list(plan, "changes").first().map(|c| Picture::of_change(what(c)));
            let picture = if plan["tier"] == "exec" {
                Picture::Match
            } else {
                first.unwrap_or_else(|| Picture::of_command(&command(plan)))
            };
            let count = if plan["tier"] == "exec" {
                "a command as root".to_string()
            } else if plan["secrets_asked"].as_array().is_some_and(|s| !s.is_empty()) {
                "a secret to type".to_string()
            } else {
                plural(list(plan, "changes").len(), "change", "changes")
            };
            main.push_str(&linked(
                &format!("a-{id}"),
                &small(picture, prints::of_moment(picture, a.made)),
                &format!("/approve/{id}"),
                &esc(&asks(plan)),
                &format!(
                    r#"{} · {count} · <span data-num>{} left</span>"#,
                    esc(name_of(g.as_ref())),
                    left(a.until - look.now)
                ),
                &format!(
                    r#"<button class="btn s d-only" type="button" data-deny="{id}">Deny</button><a class="btn s k" href="/approve/{id}" data-nav><span>See<span class="d-only"> and approve</span></span></a>"#
                ),
            ));
        }
        main.push_str("</div>");
    }
    let mut open = String::new();
    if !h.windows.is_empty() || !h.running.is_empty() {
        let _ = write!(
            open,
            r#"<section data-k="open"><h2>Open now</h2><div class="blocks">{}"#,
            window_rows(look, &h.windows)
        );
        for (j, g) in &h.running {
            open.push_str(&row(
                &format!("j-{}", esc(&j.id)),
                RUNNING,
                &esc(&j.words),
                &format!("{} · running since {}", esc(name_of(g.as_ref())), look.clock(j.started)),
                "",
            ));
        }
        open.push_str("</div></section>");
    }
    let today = |at: i64| look.day_number(at) == look.day_number(look.now);
    let some_today = h.lately.iter().any(|c| today(c.at));
    let mut lately =
        format!(r#"<section data-k="lately"><h2>{}</h2>"#, if some_today { "Earlier today" } else { "Lately" });
    if h.lately.is_empty() {
        lately.push_str(r#"<p class="q">Nothing yet. Add moi in Claude or ChatGPT from Grants.</p>"#);
    } else {
        lately.push_str(r#"<div class="blocks">"#);
        for c in h.lately.iter().filter(|c| !some_today || today(c.at)).take(8) {
            lately.push_str(&call_row(c, look, false));
        }
        lately.push_str("</div>");
    }
    lately.push_str("</section>");
    let _ = write!(main, r#"<div class="cols">{open}{lately}</div>"#);
    let page = Page {
        title: &title,
        tab: Tab::Home,
        name: "home",
        chip: None,
        art: series(&phones),
        main: body("home", &main),
        bar: false,
    };
    frame(look, &page)
}

/// The picture of a call, and its inks: what it ran, or what the user did.
fn print_of(c: &Call) -> (Picture, &'static str) {
    let words = c.words.as_deref().unwrap_or_default();
    let picture = match c.tool.as_str() {
        "moi_read" | "moi_commands" | "moi_wait" => Picture::Loupe,
        "moi_plan" => Picture::Bulb,
        "moi_exec" => Picture::Match,
        "passkey" => Picture::Key,
        "grant" => Picture::Ticket,
        "window" if c.outcome.contains("root") => Picture::Match,
        "window" => Picture::Pencil,
        _ if words.is_empty() => Picture::Phone,
        _ => Picture::of_command(words),
    };
    let nothing = c.outcome.starts_with("refused") || c.outcome.contains("denied") || c.outcome.starts_with("ran out");
    (picture, if nothing { GHOST } else { prints::of_moment(picture, c.at) })
}

fn call_row(c: &Call, look: &Look, activity: bool) -> String {
    let who = if c.grant.is_empty() {
        "you".to_string()
    } else if c.who.is_empty() {
        "a session".to_string()
    } else {
        c.who.clone()
    };
    // a call of a tool is its command; what the user did is said in words
    let (title, sub) = match &c.words {
        Some(words) => (words.clone(), format!("{who} · {}", c.outcome)),
        None => (capital(&c.outcome), who),
    };
    let (picture, inks) = print_of(c);
    let sub = if activity {
        format!("{} · {}", look.clock(c.at), esc(&sub))
    } else {
        format!("{} · {}", esc(&sub), look.when(c.at))
    };
    let key = format!("l-{}-{}", c.at, crate::mcp::store::hash(&format!("{title}{sub}")).get(..6).unwrap_or_default());
    row(&key, &small(picture, inks), &esc(&title), &sub, "")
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
        seconds: i64,
    },
    /// It stopped: why, and whether changes were made before.
    Failed {
        why: String,
        made: bool,
    },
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

/// The stamp a page is answered with.
fn stamp(word: &str, under: &str, blue: bool) -> String {
    format!(
        r#"<div class="stamped"><span class="stamp{}">{word}<small>{}</small></span></div>"#,
        if blue { " b" } else { "" },
        esc(under)
    )
}

/// The approval page in each of its states.
#[must_use]
pub fn approve(look: &Look, a: &Approve<'_>) -> String {
    let who = esc(name_of(a.grant));
    let cmd = command(a.plan);
    let count = list(a.plan, "changes").len();
    let ghost = |thin: &'static [u8]| move |i: usize| (GHOST, thin[i % thin.len()]);
    let (art, key, main) = match &a.standing {
        Standing::Waiting | Standing::Changed => {
            return frame(
                look,
                &Page {
                    title: &asks(a.plan),
                    tab: Tab::Home,
                    name: "approve",
                    chip: None,
                    art: asking_prints(a),
                    main: asking(look, a),
                    bar: true,
                },
            );
        }
        Standing::Applying(done) => {
            let many = count.max(1);
            let main = format!(
                r#"<h1>Applying <span data-num>{}</span> of {many}</h1><p class="q">You can close this. The chat is told when it ends.</p>{}"#,
                (done + 1).min(many),
                changes(a.plan, Far::Applying(*done)),
            );
            (prints_of(a.plan, |i| if i < *done { (made(a.plan, i), 0) } else { (proof(i), 0) }), "applying", main)
        }
        Standing::Done { at, seconds } => {
            let took = if *seconds < 1 { "less than a second".to_string() } else { format!("{seconds} s") };
            let undo = if list(a.plan, "changes").iter().any(|c| undo_code(c).is_some()) {
                r#"<p class="q sm after">Undo any of them with <span class="mono">moi undo</span> and its code.</p>"#
            } else {
                ""
            };
            let main = format!(
                r#"{}<h1>Done</h1><p class="q"><span class="mono">{}{}</span>: {}, in {took}. {who} was told.</p>{}{undo}"#,
                stamp("APPROVED", &format!("{} · {} · MOI", look.day(*at).to_uppercase(), look.clock(*at)), false),
                if a.plan["tier"] == "exec" { "" } else { "moi " },
                esc(&cmd),
                if a.plan["tier"] == "exec" { "it ran".into() } else { plural(count, "change", "changes") },
                if a.plan["tier"] == "exec" { String::new() } else { changes(a.plan, Far::Made) },
            );
            (prints_of(a.plan, |i| (made(a.plan, i), 0)), "done", main)
        }
        Standing::Failed { why, made: some } => {
            let main = format!(
                r#"<h1>It stopped</h1><p class="q">{}. What was done is in moi log, each with its undo; {who} was told.</p><h2>{}</h2>{}"#,
                esc(why.trim_end_matches('.')),
                if *some { "What was made" } else { "What it wanted" },
                changes(a.plan, if *some { Far::Made } else { Far::Planned }),
            );
            let inks = |i| if *some { (made(a.plan, i), 0) } else { (GHOST, 35) };
            (prints_of(a.plan, inks), "failed", main)
        }
        Standing::Denied { at, reason } => {
            let mut main = format!(
                r#"{}<h1>Nothing changed</h1><p class="q">{who} was told{}</p>"#,
                stamp("DENIED", &format!("{} · {}", look.day(*at).to_uppercase(), look.clock(*at)), true),
                if reason.is_some() { ", with your reason:" } else { "." }
            );
            if let Some(reason) = reason {
                let _ = write!(main, r#"<div class="card pad"><span class="quote">{}</span></div>"#, esc(reason));
            }
            (prints_of(a.plan, ghost(&[35])), "denied", main)
        }
        Standing::Expired { at } => {
            let main = format!(
                r#"<h1>This one ran out</h1><p class="q">Nobody answered in time, so nothing changed. {who} was told, and can ask again.</p>{}<h2>What it wanted</h2><div class="faded">{}</div>"#,
                drain(0.0, "0 min left", &format!("ended at {}", look.clock(*at))),
                changes(a.plan, Far::Planned)
            );
            (prints_of(a.plan, ghost(&[25, 50, 72])), "expired", main)
        }
    };
    let page = Page {
        title: &asks(a.plan),
        tab: Tab::Home,
        name: match a.standing {
            Standing::Applying(_) => "applying",
            Standing::Done { .. } | Standing::Failed { .. } | Standing::Denied { .. } => "answered",
            _ => "expired",
        },
        chip: None,
        art,
        main: body(key, &main),
        bar: matches!(a.standing, Standing::Applying(_)),
    };
    frame(look, &page)
}

/// The inks of a change once it is made: root has its own.
fn made(plan: &Value, i: usize) -> &'static str {
    if plan["tier"] == "exec" { "g" } else { full(i) }
}

/// The prints of a question: white on their grounds, since nothing is made. After the server changed,
/// what fell away is there still, as dots alone.
fn asking_prints(a: &Approve<'_>) -> String {
    if a.plan["secrets_asked"].as_array().is_some_and(|s| !s.is_empty()) {
        return series(&[Print::new(Picture::Envelope, "h").key("c0")]);
    }
    let gone = gone(a);
    if gone.is_empty() {
        return prints_of(a.plan, |i| (proof(i), 0));
    }
    let now = list(a.plan, "changes");
    let print = |i: usize, c: &Value, inks| Print::new(Picture::of_change(what(c)), inks).key(&format!("c{i}"));
    let mut all: Vec<Print> = now.iter().enumerate().map(|(i, c)| print(i, c, proof(i))).collect();
    all.extend(gone.iter().enumerate().map(|(i, c)| print(now.len() + i, c, GHOST).thin(50)));
    series(&all)
}

/// The changes the first plan had and the one made again has not.
fn gone(a: &Approve<'_>) -> Vec<Value> {
    if !matches!(a.standing, Standing::Changed) {
        return Vec::new();
    }
    let now = list(a.plan, "changes");
    list(a.plan, "was").into_iter().filter(|c| !now.iter().any(|n| what(n) == what(c))).collect()
}

/// The question itself: what is asked and by whom, what changes, and the answer's buttons, which on a
/// phone stand at the bottom, on a computer beside it.
#[allow(clippy::too_many_lines)] // one page, top to bottom
fn asking(look: &Look, a: &Approve<'_>) -> String {
    let who = esc(name_of(a.grant));
    let exec = a.plan["tier"] == "exec";
    let changed = matches!(a.standing, Standing::Changed);
    let id = esc(&a.approval.id);
    let cmd = esc(&command(a.plan));
    let secrets = list(a.plan, "secrets_asked");
    let gone = gone(a);
    let mut main = format!(
        r#"<h1>{}</h1><p class="q">"#,
        if changed {
            "The server changed, so here is the new plan".to_string()
        } else {
            format!("{}?", esc(&asks(a.plan)))
        }
    );
    if changed {
        let (then, now) = (list(a.plan, "was").len(), list(a.plan, "changes").len());
        let _ = write!(
            main,
            r#"Something that <span class="mono">moi {cmd}</span> changes is not as it was when {who} asked.{}</p>"#,
            match (a.plan["was"].is_array(), then.cmp(&now)) {
                (true, std::cmp::Ordering::Greater) =>
                    format!(" It's {} fewer.", plural(then - now, "change", "changes")),
                (true, std::cmp::Ordering::Less) => format!(" It's {} more.", plural(now - then, "change", "changes")),
                _ => String::new(),
            }
        );
    } else {
        let _ = write!(
            main,
            r#"Asked by <b>{who}</b> at {}{}</p>"#,
            look.clock(a.approval.made),
            a.grant.map_or_else(String::new, |g| format!(
                r#" · {} on {}<span class="d-only">, until {}</span>"#,
                g.level.name(),
                esc(&g.server_words()),
                look.day(g.until)
            ))
        );
    }
    let time = a.approval.until - look.now;
    let _ = write!(
        main,
        r#"<div class="asked">{}"#,
        drain(
            part(time, a.approval.until - a.approval.made),
            &format!("{} left to answer", left(time)),
            "then nothing happens"
        )
    );
    if !secrets.is_empty() {
        main.push_str(r#"<h2>What it needs</h2><div class="blocks" data-k="secrets">"#);
        for (i, secret) in secrets.iter().enumerate() {
            let _ = write!(
                main,
                r#"<div class="card pad"><label for="s{i}"><b>{}</b></label><input class="field mono" id="s{i}" type="password" form="answer" name="secret:{}" autocomplete="off" required></div>"#,
                esc(secret["subject"].as_str().unwrap_or("A secret")),
                esc(secret["id"].as_str().unwrap_or_default()),
            );
        }
        let _ =
            write!(main, r#"</div><p class="q after">It goes straight into moi's secrets. {who} never sees it.</p>"#);
    }
    if exec {
        let _ = write!(
            main,
            r#"<h2>The command</h2><div class="term pad">{cmd}</div><p class="q after">On {}. It is stopped after {}.</p>"#,
            esc(a.plan["where"].as_str().unwrap_or("the real server")),
            esc(a.plan["limit"].as_str().unwrap_or("10 min"))
        );
    } else {
        let _ = write!(
            main,
            "<h2>{}</h2>{}",
            if changed { "What changes now" } else { "What changes" },
            changes(a.plan, Far::Planned)
        );
        if !gone.is_empty() {
            main.push_str(r#"<div class="blocks faded after">"#);
            for (i, c) in gone.iter().enumerate() {
                let title = format!("<s>{}</s>", esc(what(c)));
                main.push_str(&row(&format!("g{i}"), r#"<i class="st on"></i>"#, &title, "no longer part of it", ""));
            }
            main.push_str("</div>");
        }
        if let Some(partial) = a.plan["partial"].as_str() {
            let _ = write!(main, r#"<p class="q sm after">{}</p>"#, esc(partial));
        }
        main.push_str(&answers(a.plan, &who));
        main.push_str(&underneath(a.plan));
        let _ = write!(main, r#"<p class="q after">The command: <span class="mono">moi {cmd}</span></p>"#);
    }
    // every change with its undo: said only where it is so
    let undone =
        !exec && !list(a.plan, "changes").is_empty() && list(a.plan, "changes").iter().all(|c| c["undo"].is_string());
    let why = format!(
        "{}{}.{}",
        if a.approval.why.starts_with("it ") { "It waits because " } else { "It waits: " },
        esc(&a.approval.why),
        if undone { " Each change can be undone." } else { "" }
    );
    let pin = if a.pin {
        format!(r#"<a href="/pin?then=/approve/{id}" data-pin="approve:{id}">Use your moi PIN instead</a>"#)
    } else {
        String::new()
    };
    let _ = write!(
        main,
        r#"<p class="q after m-only">{why}</p>{}</div><div class="denying"><h2><label for="why">Say why, if you like</label></h2><textarea class="field" id="why" form="answer" name="reason" rows="3" maxlength="500"></textarea><p class="q after">{who} is told, word for word.</p></div>"#,
        if a.pin { format!(r#"<p class="q sm after m-only">{pin}</p>"#) } else { String::new() }
    );
    let mut side = format!(
        r#"<form class="panel" id="answer" method="post" action="/approve/{id}" data-approve="{id}" data-asks="{asks}"><input type="hidden" name="shown" value="{shown}"><div class="d-only"><h2>Why it waits</h2><p class="q">{}</p><hr></div>"#,
        capital(why.trim_start_matches("It waits because ").trim_start_matches("It waits: ")),
        asks = esc(&asks(a.plan)),
        shown = shown(a.plan)
    );
    if !a.windows.is_empty() {
        let _ = write!(
            side,
            r#"<fieldset class="window"><legend><span class="m-only">And then let it write without asking?</span><span class="d-only">And let {who} write without asking?</span></legend><div class="seg"><label><input type="radio" name="window" value="0" checked><span>No</span></label>"#
        );
        for hours in a.windows {
            let _ = write!(
                side,
                r#"<label><input type="radio" name="window" value="{hours}"><span>{hours} h</span></label>"#
            );
        }
        side.push_str(
            r#"</div><p class="q sm" data-until>Root, secrets, undos, questions and data gone for good still ask.</p></fieldset>"#,
        );
    }
    let yes = match (changed, secrets.is_empty()) {
        (true, _) => "Approve the new plan".to_string(),
        (_, false) => "Save and approve".to_string(),
        _ => format!("Approve with {}", look.verifier),
    };
    let _ = write!(
        side,
        r#"<div class="d-only"><label class="vh" for="why2">Reason, if you deny</label><textarea class="field" id="why2" name="reason" rows="2" maxlength="500" placeholder="Reason, if you deny ({who} is told)"></textarea></div><div class="btns answers"><button class="btn" name="answer" value="deny" formnovalidate formaction="/approve/{id}/deny">{}</button><button class="btn k" name="answer" value="approve">{yes}</button></div><div class="btns denials"><button class="btn" type="button" data-back>Back</button><button class="btn k" name="answer" value="deny" formnovalidate formaction="/approve/{id}/deny">Deny it</button></div>{}</form>"#,
        if secrets.is_empty() { "Deny" } else { "Not now" },
        if a.pin { format!(r#"<p class="q sm c d-only">{pin}</p>"#) } else { String::new() }
    );
    format!(
        r#"<div class="body split" data-k="{}"><div class="g">{main}</div>{side}</div>"#,
        if changed { "again" } else { "ask" }
    )
}

// ------------------------------------------------------------------------------- grants

/// The picture of a level, its inks where it is given, and white ones where it could be.
fn of_level(level: Level) -> (Picture, &'static str, &'static str) {
    match level {
        Level::Read => (Picture::Loupe, "c", "pa"),
        Level::Plan => (Picture::Bulb, "b", "pb"),
        Level::Write => (Picture::Pencil, "d", "pa"),
        Level::Exec => (Picture::Match, "g", "pc"),
    }
}

/// Grants: who may use moi, the windows open, root on the real server.
#[must_use]
pub fn grants(look: &Look, grants: &[Grant], windows: &[(Window, Option<Grant>, usize)], hours: &[u64]) -> String {
    let art: Vec<Print> = if grants.is_empty() {
        (0..4).map(|i| Print::new(Picture::Ticket, GHOST).key(&format!("t{i}"))).collect()
    } else {
        grants
            .iter()
            .map(|g| Print::new(of_level(g.level).0, of_level(g.level).1).key(&format!("g-{}", g.id)))
            .collect()
    };
    let mut main = String::from(r#"<div class="cols wide"><div>"#);
    if grants.is_empty() {
        main.push_str(r#"<h1>Nobody may use moi</h1><p class="q">A session gets its grant when you add moi to its app.</p><div class="card pad"><b>Add moi to Claude or ChatGPT</b><ol class="q"><li>In Claude: Settings → Connectors → Add custom connector. In ChatGPT: Settings → Apps → Create.</li><li>Its address: this page's, with <span class="mono">/mcp</span> at the end.</li><li>Sign in with your passkey here, and choose what it may do.</li></ol></div>"#);
    } else {
        main.push_str(r#"<h1>Who may use moi</h1><p class="q">One print each<span class="m-only">, given when you add moi to an app</span>. End one, and its next call is refused.</p><div class="blocks" data-k="grants">"#);
        for g in grants {
            main.push_str(&row(
                &format!("g-{}", esc(&g.id)),
                "",
                &esc(&g.name),
                &format!("{} · {} · {} left", g.level.name(), esc(&g.server_words()), left(g.until - look.now)),
                &end(&format!("/grants/{}", esc(&g.id)), &esc(&g.name)),
            ));
        }
        main.push_str("</div>");
    }
    main.push_str("</div><div>");
    if !windows.is_empty() {
        let _ = write!(
            main,
            r#"<section data-k="windows"><h2>Open now</h2><div class="blocks">{}</div></section>"#,
            window_rows(look, windows)
        );
    }
    // root is opened for a grant that has none open
    let exec: Vec<&Grant> = grants.iter().filter(|g| g.level == Level::Exec && g.server == "real").collect();
    if !exec.is_empty() {
        main.push_str(r#"<section data-k="root"><h2>Root on the real server</h2><div class="blocks">"#);
        for g in exec {
            let (id, name) = (esc(&g.id), esc(&g.name));
            if windows.iter().any(|(w, ..)| w.kind == "root" && w.grant == g.id) {
                let _ = write!(
                    main,
                    r#"<div class="card pad" data-k="r-{id}"><p class="q">On for {name}: its commands run without asking until the window ends.</p></div>"#
                );
                continue;
            }
            let _ = write!(
                main,
                r#"<form class="card pad" method="post" action="/grants/{id}/root" data-passkey="root:{id}" data-k="r-{id}"><fieldset><legend class="q">Off. Open a window and that session's commands run without asking.</legend><div class="seg">"#
            );
            for (i, h) in hours.iter().enumerate() {
                let checked = if i == 1 || hours.len() == 1 { " checked" } else { "" };
                let _ = write!(
                    main,
                    r#"<label><input type="radio" name="hours" value="{h}"{checked}><span>{h} hour{}</span></label>"#,
                    if *h == 1 { "" } else { "s" }
                );
            }
            let _ = write!(main, r#"</div></fieldset><button class="btn k">Open root for {name}</button></form>"#);
        }
        main.push_str("</div></section>");
    }
    main.push_str("</div></div>");
    let page = Page {
        title: "Grants",
        tab: Tab::Grants,
        name: "grants",
        chip: None,
        art: series(&art),
        main: body("grants", &main),
        bar: false,
    };
    frame(look, &page)
}

/// A root window or a write window, live.
#[must_use]
pub fn window(look: &Look, w: &Window, g: Option<&Grant>, jobs: &[Job], more: bool) -> String {
    let who = name_of(g);
    let open = w.closed.is_none() && w.until > look.now;
    let root = w.kind == "root";
    let title = match (root, open) {
        (true, true) => format!("{who} has root"),
        (true, false) => format!("{who} had root"),
        (false, true) => format!("{who} writes without asking"),
        (false, false) => format!("{who} wrote without asking"),
    };
    let ended = w.closed.unwrap_or(w.until).min(w.until);
    let mut main = format!(
        r#"<h1>{}</h1><p class="q">{}</p>{}"#,
        esc(&title),
        if root {
            format!(
                "On {}. Every command shows here as it runs, and goes in moi log.",
                esc(&g.map_or_else(|| "the real server".into(), Grant::server_words))
            )
        } else {
            format!("You opened this at {}. Each change it makes shows here as it happens.", look.clock(w.opened))
        },
        if open {
            let time = w.until - look.now;
            drain(
                part(time, w.until - w.opened),
                &format!("{} left", left(time)),
                &format!("until {}", look.clock(w.until)),
            )
        } else {
            drain(0.0, "0 min left", &format!("ended at {}", look.clock(ended)))
        }
    );
    if root {
        main.push_str(r#"<div class="term after" data-k="jobs">"#);
        if jobs.is_empty() {
            main.push_str(r#"<div class="ln" data-k="none"><span class="q">No command yet.</span></div>"#);
        }
        for j in jobs {
            let exit = match (j.state.as_str(), j.exit) {
                ("running", _) => RUNNING.to_string(),
                (_, Some(code)) => format!(r#"<span class="x">{code}</span>"#),
                _ => r#"<span class="x">–</span>"#.to_string(),
            };
            let _ = write!(
                main,
                r#"<div class="ln" tabindex="0" data-k="j-{}"><span class="q">{}</span><span class="cmd">{}</span>{exit}</div>"#,
                esc(&j.id),
                look.clock(j.started),
                esc(&j.words),
            );
        }
        main.push_str("</div>");
    } else {
        main.push_str(r#"<h2>Done in this window</h2><div class="blocks" data-k="jobs">"#);
        if jobs.is_empty() {
            main.push_str(r#"<p class="q" data-k="none">Nothing yet.</p>"#);
        }
        for j in jobs {
            let picture = Picture::of_command(&j.words);
            let (sub, right) = match j.state.as_str() {
                "running" => ("now".to_string(), RUNNING.to_string()),
                "done" => (
                    format!("{} · {}", look.clock(j.started), plural(list_of(&j.changes), "change", "changes")),
                    j.changes
                        .as_array()
                        .and_then(|c| c.iter().find_map(undo_code))
                        .map(|c| format!(r#"<span class="mono q">{}</span>"#, esc(&c)))
                        .unwrap_or_default(),
                ),
                other => (format!("{} · {}", look.clock(j.started), esc(other)), String::new()),
            };
            let lead = small(picture, prints::of_moment(picture, j.started));
            main.push_str(&row(&format!("j-{}", esc(&j.id)), &lead, &esc(&j.words), &sub, &right));
        }
        main.push_str(
            r#"</div><p class="q sm after">Still asks you: root, secrets, undos, questions, data gone for good.</p>"#,
        );
    }
    if open {
        let id = esc(&w.id);
        main.push_str(r#"<div class="panel btns" data-k="buttons">"#);
        if more {
            let _ = write!(
                main,
                r#"<form method="post" action="/windows/{id}/more" data-passkey="more:{id}"><button class="btn">1 hour more</button></form>"#
            );
        }
        let _ = write!(
            main,
            r#"<form method="post" action="/windows/{id}/end" data-end><button class="btn k">End it now</button></form></div>"#
        );
    }
    let (picture, inks) = if root { (Picture::Match, "g") } else { (Picture::Pencil, "d") };
    let print = Print::new(picture, if open { inks } else { GHOST }).thin(if open { 0 } else { 35 }).key("window");
    let page = Page {
        title: &title,
        tab: Tab::Grants,
        name: if root { "root" } else { "writes" },
        chip: match (root, open) {
            (true, true) => Some(r#"<span class="chip f" data-k="open-root">root is on</span>"#.into()),
            (false, true) => Some(SERVER.into()),
            _ => None,
        },
        art: series(&[print]),
        main: body(&format!("window-{}", esc(&w.id)), &main),
        bar: open,
    };
    frame(look, &page)
}

fn list_of(changes: &Value) -> usize {
    changes.as_array().map_or(0, Vec::len)
}

// ------------------------------------------------------------------------------- activity

/// How many calls Activity prints: the newest, five in a row on a phone.
const PRINTED: usize = 10;

/// Activity: every call, newest first, all, changes or root.
#[must_use]
pub fn activity(look: &Look, calls: &[Call], filter: &str) -> String {
    let mut main = String::from(
        r#"<h1>Activity</h1><p class="q">One print a call, newest first. Changes are in moi log too.</p><nav class="seg" aria-label="Which calls">"#,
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
    let mut art: Vec<Print> = shown
        .iter()
        .take(PRINTED)
        .map(|c| {
            let (picture, inks) = print_of(c);
            Print::new(picture, inks)
        })
        .collect();
    // a row that is not full is filled with what idles
    while art.is_empty() || !art.len().is_multiple_of(5) {
        art.push(Print::new(Picture::Loupe, GHOST));
    }
    if shown.is_empty() {
        main.push_str(r#"<p class="q after">Nothing yet.</p>"#);
    }
    for day in shown.chunk_by(|a, b| look.day_number(a.at) == look.day_number(b.at)) {
        let name = match look.day_number(look.now) - look.day_number(day[0].at) {
            0 => "Today".to_string(),
            1 => "Yesterday".to_string(),
            _ => look.day(day[0].at),
        };
        let _ =
            write!(main, r#"<section data-k="d{}"><h2>{name}</h2><div class="blocks">"#, look.day_number(day[0].at));
        for c in day {
            main.push_str(&call_row(c, look, true));
        }
        main.push_str("</div></section>");
    }
    let page = Page {
        title: "Activity",
        tab: Tab::Activity,
        name: "activity",
        chip: None,
        art: series(&art),
        main: body(&format!("activity-{}", if matches!(filter, "changes" | "root") { filter } else { "all" }), &main),
        bar: false,
    };
    frame(look, &page)
}

// ------------------------------------------------------------------------------- passkeys

/// Passkeys: each one, Remove, Add this device.
#[must_use]
pub fn passkeys(look: &Look, keys: &[Passkey]) -> String {
    const INKS: [&str; 6] = ["b", "c", "a", "d", "e", "h"];
    let mut main = String::from(
        r#"<h1>Passkeys</h1><p class="q">Only these can approve, open a window or give a grant. Each stays on its device, never on the server.</p><div class="blocks" data-k="keys">"#,
    );
    let mut art = Vec::new();
    for (i, k) in keys.iter().enumerate() {
        let id = esc(&k.credential.id);
        let used = k.used.map_or_else(|| "never used".to_string(), |u| format!("used {}", look.when(u)));
        art.push(Print::new(Picture::Key, INKS[i % INKS.len()]).key(&format!("k-{}", k.credential.id)));
        main.push_str(&row(
            &format!("k-{id}"),
            "",
            &esc(&k.name),
            &format!("added {} · {used}", look.day(k.made)),
            &format!(
                r#"<form method="post" action="/passkeys/{id}/remove" data-passkey="remove:{id}"><button class="btn s" aria-label="Remove {}">Remove</button></form>"#,
                esc(&k.name)
            ),
        ));
    }
    main.push_str(r#"</div><button class="btn after" type="button" data-register="add">Add this device</button><p class="q sm after">Lost every device? <span class="mono">moi mcp passkey</span> on the server prints a one-time link.</p>"#);
    let page = Page {
        title: "Passkeys",
        tab: Tab::Passkeys,
        name: "passkeys",
        chip: None,
        art: series(&art),
        main: body("passkeys", &main),
        bar: false,
    };
    frame(look, &page)
}

// ------------------------------------------------------------------------------- signing in

/// A page beside a wall of `prints`, `name` its name.
fn beside(look: &Look, title: &str, name: &str, prints: &[Print], main: &str) -> String {
    let main = format!(r#"<span class="logo d-only">moi</span>{main}"#);
    let art = series(prints);
    frame(look, &Page { title, tab: Tab::None, name, chip: None, art, main, bar: false })
}

fn wall_of_keys(inks: &[&'static str]) -> Vec<Print> {
    inks.iter().map(|v| Print::new(Picture::Key, v)).collect()
}

/// Signing in to moi's pages with a passkey.
#[must_use]
pub fn sign_in(look: &Look, then: &str) -> String {
    let main = format!(
        r#"<h1>Sign in to moi</h1><p class="q">With the passkey you made for moi's pages.</p><button class="btn k" type="button" data-signin="{}">Sign in with {}</button><p class="q sm after"><a href="/pin?then={}">Use your moi PIN instead</a></p>"#,
        esc(then),
        look.verifier,
        esc(&super::http::encode(then))
    );
    beside(look, "Sign in", "signin", &wall_of_keys(&["b", "c", "h", "a"]), &main)
}

/// The inks of the six locks, one for each digit typed.
const LOCKS: [&str; 6] = ["b", "a", "c", "e", "d", "h"];

/// The PIN pad, where no passkey works on this device: six locks, one inked for each digit.
#[must_use]
pub fn pin(look: &Look, then: &str, tries_left: i64, locked: Option<i64>) -> String {
    let locks: Vec<Print> = (0..6).map(|i| Print::new(Picture::Lock, GHOST).key(&format!("d{i}"))).collect();
    let mut main = String::from("<h1>Your moi PIN</h1>");
    if let Some(until) = locked {
        let _ = write!(
            main,
            r#"<p class="q">Locked until {}, after 5 wrong tries. The push told you.</p>"#,
            look.clock(until)
        );
        return beside(look, "Your moi PIN", "pin", &locks, &main);
    }
    let _ = write!(
        main,
        r#"<p class="q">For this device, which has no passkey. {} left, then it locks for 15 minutes.</p><p class="q" data-for hidden>It approves: <b></b></p><form method="post" action="/pin" data-pinpad="{}"><input type="hidden" name="then" value="{}"><div class="keys">"#,
        plural(usize::try_from(tries_left).unwrap_or(0), "try", "tries"),
        LOCKS.join(" "),
        esc(then)
    );
    for k in ["1", "2", "3", "4", "5", "6", "7", "8", "9", "", "0", "⌫"] {
        if k.is_empty() {
            main.push_str("<span></span>");
        } else {
            let name = if k == "⌫" { "Delete" } else { k };
            let _ = write!(main, r#"<button type="button" data-key="{k}" aria-label="{name}">{k}</button>"#);
        }
    }
    main.push_str("</div></form>");
    beside(look, "Your moi PIN", "pin", &locks, &main)
}

/// The first passkey, from the one-time link: `code` while it works, with the seconds it has left.
#[must_use]
pub fn setup(look: &Look, code: Option<(&str, i64)>) -> String {
    let (keys, main) = match code {
        Some((code, seconds)) => (
            wall_of_keys(&["a", "b", "c", "d", "g", "e", "h", "c", "b"]),
            format!(
                r#"<h1>Make your key</h1><p class="q">This link came from <span class="mono">moi init mcp</span>. It works once, for 15 minutes. From now on, only your passkey approves what a session asks for.</p>{}<button class="btn k" type="button" data-register="setup:{}">Make a passkey with {}</button><p class="q sm after">Then add your phone from its Passkeys page.</p>"#,
                drain(part(seconds, super::auth::SETUP), &format!("{} left", left(seconds)), "then print a new link"),
                esc(code),
                look.verifier
            ),
        ),
        None => (
            wall_of_keys(&[GHOST; 9]),
            r#"<h1>Used or ran out</h1><p class="q">A setup link works once, for 15 minutes: run <span class="mono">moi mcp passkey</span> on the server for a new one.</p>"#.to_string(),
        ),
    };
    beside(look, "Your first passkey", "setup", &keys, &main)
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
    let picked = Level::Write;
    let mut main = format!(
        r#"<h1>What may {} do?</h1><p class="q">{}You can change or end this any time, on Grants.</p><form method="post" action="/oauth/authorize" data-passkey="grant">"#,
        esc(app),
        if signed_in { "Signed in with your passkey. " } else { "" }
    );
    for (n, v) in fields {
        let _ = write!(main, r#"<input type="hidden" name="{}" value="{}">"#, esc(n), esc(v));
    }
    main.push_str(r#"<fieldset><legend class="vh">What it may do</legend><div class="levels" data-says>"#);
    let mut wall = Vec::new();
    for (level, _) in days {
        let (picture, inks, planned) = of_level(*level);
        let on = *level == picked;
        // on the wall a pencil stands between two pale grounds: it gets the dark one
        let on_wall = if *level == Level::Write { "g" } else { inks };
        wall.push(Print::new(picture, if on { on_wall } else { planned }).key(level.name()));
        let _ = write!(
            main,
            r#"<label class="level"><input type="radio" name="level" value="{l}" data-says="{s}" data-on="{inks}" data-wall="{on_wall}" data-off="{planned}"{}>{}<b>{l}</b><span class="q sm">{}</span></label>"#,
            if on { " checked" } else { "" },
            Print::new(picture, if on { inks } else { planned }).html("pr"),
            match level {
                Level::Read => "look",
                Level::Plan => "look and plan",
                Level::Write => "change things",
                Level::Exec => "root",
            },
            l = level.name(),
            s = esc(level.says()),
        );
    }
    let _ = write!(
        main,
        r#"</div></fieldset><p class="q sm" data-said>{}</p><div class="cols"><fieldset><legend><h2>On</h2></legend><div class="seg">"#,
        esc(picked.says())
    );
    for (i, s) in servers.iter().enumerate() {
        let name = if s == "real" { "the real server" } else { s.as_str() };
        let checked = if i == 0 { " checked" } else { "" };
        let _ = write!(
            main,
            r#"<label><input type="radio" name="server" value="{}"{checked}><span>{}</span></label>"#,
            esc(s),
            esc(name)
        );
    }
    main.push_str(r#"</div></fieldset><fieldset><legend><h2>Until</h2></legend><div class="seg">"#);
    for (d, checked) in [(1, ""), (7, " checked"), (30, "")] {
        let _ =
            write!(main, r#"<label><input type="radio" name="days" value="{d}"{checked}><span>{d} d</span></label>"#);
    }
    let _ = write!(
        main,
        r#"</div></fieldset></div><h2><label for="its">Its name</label></h2><input class="field" id="its" name="name" value="{}" maxlength="60" required><div class="btns"><button class="btn" name="answer" value="cancel" formnovalidate>Cancel</button><button class="btn k" name="answer" value="allow">Allow with {}</button></div></form>"#,
        esc(&format!("{app}, this device")),
        look.verifier
    );
    beside(look, &format!("What may {app} do?"), "authorize", &wall, &main)
}

/// A page that says what went wrong, plainly.
#[must_use]
pub fn trouble(look: &Look, title: &str, words: &str) -> String {
    let main =
        format!(r#"<h1>{}</h1><p class="q">{}</p><a class="btn" href="/">Needs you</a>"#, esc(title), esc(words));
    let ghosts: Vec<Print> = (0..4).map(|_| Print::new(Picture::Loupe, GHOST)).collect();
    beside(look, title, "trouble", &ghosts, &main)
}
