//! What goes on, on the lock screen of an iPhone whose app is closed: an approval that waits, a window
//! that is open, an update, the backup, and which apps are back after a reboot.
//!
//! Spec: ARCHITECTURE.md § The app (An iPhone app). Looked at every few seconds, and only where an app
//! registered for it: then each activity is sent what differs from what it was sent, a phone that lets
//! moi start one gets what began, and what is over is ended. The words are the pages' own. Nothing is
//! sent for time that passes: the phone counts by itself.

use std::collections::{BTreeMap, BTreeSet};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::apps::State;
use super::phones::{self, Event, Target};
use super::state::QUIET;
use crate::mcp::app::{Cx, Here, within};
use crate::mcp::http::{Request, Response};
use crate::mcp::words;
use crate::state::db::Db;

/// What is only further on is sent this often at the most: iOS gives an app a share of pushes.
const CALM: Duration = Duration::from_secs(15);

/// What did not arrive is sent again after so many seconds; a start only while it is still news.
const AGAIN: i64 = 30;
const NEWS: i64 = 600;

/// Something that goes on, as a lock screen shows it.
#[derive(Debug, Clone, PartialEq)]
pub struct Content {
    /// `approval`, `window`, `update`, `backup` or `boot`.
    pub what: &'static str,
    /// Which one: `window:<id>`.
    pub about: String,
    /// The page it leads to.
    pub url: String,
    pub state: &'static str,
    pub title: String,
    pub text: String,
    /// How far, from 0 to 1, where that is known.
    pub done: Option<f64>,
    pub started: Option<i64>,
    pub ends: Option<i64>,
    /// Grows with each that is sent.
    pub version: i64,
}

impl Content {
    #[must_use]
    pub fn state_json(&self) -> Value {
        json!({
            "state": self.state, "title": self.title, "text": self.text, "done": self.done,
            "started_at": self.started, "ends_at": self.ends, "version": self.version,
        })
    }

    /// Whether the other one is the same but for how far it is.
    fn only_further(&self, before: &Self) -> bool {
        let still = |c: &Self| (c.state, c.title.clone(), c.ends);
        still(self) == still(before)
    }
}

fn counted(n: usize, one: &str) -> String {
    if n == 1 { format!("1 {one} so far") } else { format!("{n} {one}s so far") }
}

/// What goes on now, and of what nobody can say it: a database that is locked, a Docker that does not
/// answer. What is not known is not over.
struct Now {
    on: Vec<Content>,
    unknown: Vec<&'static str>,
}

fn all(here: &Here<'_>, boot: &mut Option<Content>) -> Now {
    let s = here.store();
    let mut now = Now { on: Vec::new(), unknown: Vec::new() };
    let name = |grant: &str| s.grant(grant).ok().flatten().map_or_else(|| "A session".to_string(), |g| g.name);
    let waiting = s.waiting(here.now).unwrap_or_else(|_| {
        now.unknown.push("approval");
        Vec::new()
    });
    for a in waiting {
        let plan = s.plan(&a.plan).ok().flatten().map_or(Value::Null, |(_, plan, _)| plan);
        let changes = plan["changes"].as_array().filter(|_| plan["tier"] != "exec").map_or(0, Vec::len);
        let who = name(&a.grant);
        now.on.push(Content {
            what: "approval",
            about: format!("approval:{}", a.id),
            url: format!("/approve/{}", a.id),
            state: "waits",
            title: words::asks(&plan) + if plan["tier"] == "exec" { "" } else { "?" },
            text: match changes {
                0 => who,
                1 => format!("{who}: 1 change"),
                n => format!("{who}: {n} changes"),
            },
            done: None,
            started: Some(a.made),
            ends: Some(a.until),
            version: 0,
        });
    }
    let windows = s.windows(here.now).unwrap_or_else(|_| {
        now.unknown.push("window");
        Vec::new()
    });
    for w in windows {
        let root = w.kind == "root";
        let done = s.jobs_of_window(&w.id).map_or(0, |jobs| jobs.len());
        now.on.push(Content {
            what: "window",
            about: format!("window:{}", w.id),
            url: format!("/mcp-sessions/{}/{}", w.grant, if root { "root" } else { "writes" }),
            state: "open",
            title: format!("{} {}", name(&w.grant), if root { "has root" } else { "writes without asking" }),
            text: counted(done, if root { "command" } else { "change" }),
            done: None,
            started: Some(w.opened),
            ends: Some(w.until),
            version: 0,
        });
    }
    match super::apps::being_updated(&here.cx.host, &here.loaded, &here.db) {
        None => now.unknown.push("update"),
        Some(all) => now.on.extend(all.into_iter().map(|(app, work)| Content {
            what: "update",
            about: format!("update:{}", app.id),
            url: format!("/apps/{}", app.id),
            state: "running",
            title: match app.next {
                Some(next) if !app.version.is_empty() => format!("{} {} → {next}", app.name, app.version),
                _ => app.name,
            },
            text: work.step,
            done: Some((f64::from(work.done) * 100.0).round() / 100.0),
            started: None,
            ends: None,
            version: 0,
        })),
    }
    now.on.extend(backup(here));
    match booting(here, boot) {
        None => now.unknown.push("boot"),
        Some(is) => now.on.extend(is),
    }
    now
}

/// The server came up a moment ago, and not every app is back. Looked at for ten minutes, until the first
/// moment in which all are. `None`: nobody can say it, since Docker does not answer yet.
fn booting(here: &Here<'_>, last: &mut Option<Content>) -> Option<Option<Content>> {
    let up = super::state::up_for(here.host()).unwrap_or(QUIET);
    let over = last.as_ref().is_some_and(|c| c.state == "done");
    if up >= QUIET || over {
        return Some(None);
    }
    let list = super::apps::list(&here.cx.host, &here.loaded, &here.db).ok()?;
    let watched: Vec<_> = list.iter().filter(|a| !matches!(a.state, State::Stopped | State::Unwatched)).collect();
    let away: Vec<&str> = watched.iter().filter(|a| a.state != State::Up).map(|a| a.name.as_str()).collect();
    let back = watched.len() - away.len();
    #[expect(clippy::cast_precision_loss, reason = "a server has no 2^52 apps")]
    let done = if watched.is_empty() { 1.0 } else { back as f64 / watched.len() as f64 };
    let is = Content {
        what: "boot",
        about: "boot".into(),
        url: "/".into(),
        state: if away.is_empty() { "done" } else { "running" },
        title: if away.is_empty() { "Everything is up" } else { "The server is starting" }.into(),
        text: match away.as_slice() {
            [] => String::new(),
            [one] => format!("{one} is still away"),
            [one, other] => format!("{one} and {other} are still away"),
            all => format!("{} of {} are still away", all.len(), watched.len()),
        },
        done: Some((done * 100.0).round() / 100.0),
        started: Some(here.now - up),
        ends: None,
        version: 0,
    };
    *last = Some(is.clone());
    Some((!away.is_empty()).then_some(is))
}

/// The backup that runs.
fn backup(here: &Here<'_>) -> Option<Content> {
    let run = crate::backup::progress::read(here.host(), &here.db)?;
    let at = usize::try_from(run["done"].as_u64().unwrap_or(0)).unwrap_or(0);
    Some(Content {
        what: "backup",
        about: "backup".into(),
        url: "/server/backups".into(),
        state: "running",
        title: "Backing up".into(),
        text: run["steps"][at]["name"].as_str().unwrap_or_default().to_string(),
        done: run["share"].as_f64(),
        started: run["started"].as_i64(),
        ends: crate::backup::progress::ends(here.host(), &here.db),
        version: 0,
    })
}

/// How something ended that goes on no more; `was`: what was last sent of it, `boot` how the start stood.
fn ended(here: &Here<'_>, about: &str, was: Option<&Content>, boot: Option<&Content>) -> Content {
    if let Some(is) = boot.filter(|c| about == "boot" && c.state == "done") {
        return is.clone();
    }
    let mut is = was.cloned().unwrap_or_else(|| Content {
        what: "",
        about: about.to_string(),
        url: "/".into(),
        state: "ended",
        title: "moi".into(),
        text: String::new(),
        done: None,
        started: None,
        ends: None,
        version: 0,
    });
    (is.state, is.ends) = ("ended", None);
    if about == "backup" {
        let failed = crate::backup::progress::failed(&here.db);
        is.state = if failed.is_some() { "failed" } else { "done" };
        is.title = "Backing up".into();
        is.text = failed.as_ref().and_then(|f| f["title"].as_str()).unwrap_or_default().to_string();
        is.done = failed.is_none().then_some(1.0);
    }
    is
}

/// What became of something that was sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Came {
    OnItsWay,
    There,
    Not,
}

/// What was sent last to an activity.
#[derive(Debug)]
struct Sent {
    is: Content,
    end: bool,
    at: Instant,
    /// The same by the host's clock, in seconds.
    when: i64,
    came: Arc<Mutex<Came>>,
}

impl Sent {
    fn came(&self) -> Came {
        *self.came.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// It did not arrive, and it is too early to send anything again.
    fn rests(&self, now: i64) -> bool {
        self.came() == Came::Not && (0..AGAIN).contains(&(now - self.when))
    }
}

/// A start that is owed to a phone until it arrived, or is no news any more.
#[derive(Debug)]
struct Owed {
    endpoint: String,
    about: String,
    since: i64,
    sent: Option<Sent>,
}

/// What was sent last to each activity, and what went on at the last look.
#[derive(Debug, Default)]
pub struct Activities {
    /// How the server's start stood at the last look.
    boot: Option<Content>,
    sent: BTreeMap<String, Sent>,
    owed: Vec<Owed>,
    /// None before the first look: what goes on by then began before, and is not news.
    known: Option<BTreeSet<String>>,
}

impl Activities {
    /// One look.
    pub fn look(&mut self, cx: &Cx) {
        let req = Request { method: "GET".into(), path: "/".into(), ..Request::default() };
        let _ = within(cx, &req, |here| {
            self.looked(here);
            Response::default()
        });
    }

    fn looked(&mut self, here: &Here<'_>) {
        phones::forget_old(&here.db, here.now);
        let (shown, starters) = (phones::targets(&here.db, "activity"), phones::targets(&here.db, "activity_start"));
        if shown.is_empty() && starters.is_empty() {
            return self.nobody();
        }
        let version = here.host().now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_millis();
        let version = i64::try_from(version).unwrap_or(0);
        let send = |to: &Target, event: Event, is: &Content| {
            let push = phones::activity(event, &Content { version, ..is.clone() }, here.now);
            let came = Arc::new(Mutex::new(Came::OnItsWay));
            let (told, over) = (Arc::clone(&came), event == Event::End);
            let done = move |db: Option<&Db>, endpoint: &str, arrived: bool| {
                // until its end arrived an activity is registered: it would say for hours that it goes on
                if let Some(db) = db.filter(|_| arrived && over) {
                    phones::forget(db, endpoint);
                }
                *told.lock().unwrap_or_else(PoisonError::into_inner) = if arrived { Came::There } else { Came::Not };
            };
            let (host, config, origin) = (&here.cx.host, &here.loaded.config, &here.party.origin);
            phones::in_order(host, config, &here.db, origin, to.clone(), push, &is.about, Box::new(done));
            Sent { is: is.clone(), end: over, at: Instant::now(), when: here.now, came }
        };
        let Now { on, unknown } = all(here, &mut self.boot);
        let is_unknown = |about: &str| unknown.iter().any(|what| about.split(':').next() == Some(what));
        for to in &shown {
            let before = self.sent.get(&to.endpoint);
            let Some(is) = on.iter().find(|c| c.about == to.about) else {
                if is_unknown(&to.about) {
                    continue;
                }
                if before.is_some_and(|s| s.end && s.came() != Came::Not || s.rests(here.now)) {
                    continue;
                }
                let sent = send(to, Event::End, &ended(here, &to.about, before.map(|s| &s.is), self.boot.as_ref()));
                self.sent.insert(to.endpoint.clone(), sent);
                continue;
            };
            let before = before.filter(|s| !s.end);
            let further = before.is_some_and(|s| is.only_further(&s.is));
            let same = |s: &Sent| s.is == *is && s.came() != Came::Not;
            if before.is_some_and(|s| same(s) || s.rests(here.now) || further && s.is != *is && s.at.elapsed() < CALM) {
                continue;
            }
            self.sent.insert(to.endpoint.clone(), send(to, Event::Update(further), is));
        }
        self.sent.retain(|endpoint, _| shown.iter().any(|t| t.endpoint == *endpoint));
        let known = self.known.take();
        let mut now: BTreeSet<String> = on.iter().map(|c| c.about.clone()).collect();
        now.extend(known.iter().flatten().filter(|about| is_unknown(about)).cloned());
        let news = |c: &&Content| match c.what {
            // it began before moi did: once for each boot, whenever that is seen first
            "boot" => starters.iter().any(|t| t.wants("boot")) && booted(here, c),
            _ => known.as_ref().is_some_and(|k| !k.contains(&c.about)),
        };
        for is in on.iter().filter(news) {
            for to in starters.iter().filter(|t| t.wants(is.what)) {
                let (endpoint, about) = (to.endpoint.clone(), is.about.clone());
                self.owed.retain(|o| o.endpoint != endpoint || o.about != about);
                self.owed.push(Owed { endpoint, about, since: here.now, sent: None });
            }
        }
        self.owed.retain_mut(|o| {
            let Some(to) = starters.iter().find(|t| t.endpoint == o.endpoint) else { return false };
            let came = o.sent.as_ref().map(Sent::came);
            let there = |t: &Target| t.app == to.app && t.about == o.about;
            if came == Some(Came::There) || here.now - o.since > NEWS || shown.iter().any(there) {
                return false;
            }
            let Some(is) = on.iter().find(|c| c.about == o.about) else { return is_unknown(&o.about) };
            if came != Some(Came::OnItsWay) && !o.sent.as_ref().is_some_and(|s| s.rests(here.now)) {
                o.sent = Some(send(to, Event::Start, is));
            }
            true
        });
        self.known = Some(now);
    }

    fn nobody(&mut self) {
        self.sent.clear();
        self.owed.clear();
        self.known = None;
    }
}

/// Whether this boot is put on the lock screens now, for the first time.
fn booted(here: &Here<'_>, is: &Content) -> bool {
    const SHOWN: &str = "app.boot_shown";
    // the clock may be set a moment after the start
    let boot = is.started.unwrap_or(0) / 120;
    let shown = here.db.setting(SHOWN).and_then(|t| t.parse::<i64>().ok());
    if shown.is_some_and(|t| (t - boot).abs() <= 1) {
        return false;
    }
    here.db.set_setting(SHOWN, &boot.to_string());
    true
}
