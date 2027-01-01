//! An iPhone app that is closed: it rings through the relay, which is the standards dashboard it was
//! installed from.
//!
//! Spec: ARCHITECTURE.md § The app (An iPhone app). iOS gives Web Push to no native app, and Apple's own
//! service wants a key that only the maker of the app has. So the dashboard has that key, and gives each
//! installed app an address; for moi that is one more Web Push subscription, sealed for the phone like a
//! browser's (`push`). What goes on (`activity`) goes there too, unsealed, because iOS draws it by itself.
//! An app is known by its API token: what it registered goes with that. A push goes out behind whoever
//! caused it: a phone or a relay that does not answer holds up nobody.

use std::collections::{BTreeMap, VecDeque};
use std::net::IpAddr;
use std::path::PathBuf;
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::activity::Content;
use super::api::Who;
use super::push::{self, Push};
use crate::config::Config;
use crate::host::Host;
use crate::mcp::app::{Here, refuse};
use crate::mcp::b64;
use crate::mcp::http::Response;
use crate::state::StateDir;
use crate::state::db::Db;

/// What every address of a relay has after its name, and before 32 random bytes.
const PATH: &str = "/hooks/apps/push/";
/// How long one request may take, all of it, whatever drips in.
pub const PATIENCE: Duration = Duration::from_secs(15);
const TRIES: u32 = 4;
/// Before the second try, and four times as long before each further one.
const PAUSE: Duration = Duration::from_secs(2);
/// The most that is sealed: Apple takes 4096 bytes, in which it stands as base64.
const MOST: usize = 2600;
/// Requests to relays on their way at once, how many of them to one address, and how many pushes wait for
/// that.
const AT_ONCE: usize = 32;
const OF_ONE_ADDRESS: usize = 4;
const WAITS: usize = 50;
/// What every answer of a relay has. One without it is of something in between, a proxy while the
/// dashboard starts anew, and says nothing of the phone.
const ITS_OWN: &str = "x-push-relay";
/// What one API token may register of a kind, the oldest going first; and all of them together.
const OF_ONE: [(&str, i64); 3] = [("device", 4), ("activity_start", 4), ("activity", 16)];
const OF_ALL: i64 = 200;
/// An activity lives for 12 hours at the most: iOS ends it after 8, and takes it off 4 later.
const ACTIVITY_LASTS: i64 = 12 * 3600;
/// Between two tests of one app, and what one may take.
const TESTS: Duration = Duration::from_secs(5);
const TEST_LASTS: Duration = Duration::from_secs(20);

// ------------------------------------------------------------------------------- who registered

/// What an app registered: where its pushes go.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Target {
    pub endpoint: String,
    /// `device`, `activity_start` or `activity`.
    pub kind: String,
    /// What a push to a `device` is sealed with.
    pub p256dh: String,
    pub auth: String,
    /// The kinds it wants, or the activities it lets moi start; none said: all.
    pub wants: Option<Vec<String>>,
    /// The activity an `activity` is of.
    pub about: String,
    /// The API token it was registered with, and what that is called.
    pub app: String,
    pub name: String,
}

impl Target {
    #[must_use]
    pub fn wants(&self, what: &str) -> bool {
        self.wants.as_ref().is_none_or(|all| all.iter().any(|w| w == what))
    }
}

/// Everything registered of a kind.
#[must_use]
pub fn targets(db: &Db, kind: &str) -> Vec<Target> {
    db.conn()
        .prepare(
            "SELECT p.endpoint, p.kind, p.p256dh, p.auth, p.wants, p.about, p.app, t.name FROM app_phones p
             JOIN app_tokens t ON t.id = p.app WHERE p.kind = ?1 ORDER BY p.made, p.rowid",
        )
        .and_then(|mut s| {
            s.query_map([kind], |r| {
                Ok(Target {
                    endpoint: r.get(0)?,
                    kind: r.get(1)?,
                    p256dh: r.get(2)?,
                    auth: r.get(3)?,
                    wants: r.get::<_, Option<String>>(4)?.and_then(|w| serde_json::from_str(&w).ok()),
                    about: r.get(5)?,
                    app: r.get(6)?,
                    name: r.get(7)?,
                })
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default()
}

/// Forget an address.
pub fn forget(db: &Db, endpoint: &str) {
    let _ = db.conn().execute("DELETE FROM app_phones WHERE endpoint = ?1", [endpoint]);
}

/// Forget the activities that are over by their age.
pub fn forget_old(db: &Db, now: i64) {
    let old = now - ACTIVITY_LASTS;
    let _ = db.conn().execute("DELETE FROM app_phones WHERE kind = 'activity' AND made < ?1", [old]);
}

/// The API token that asks. A browser has pushes of its own.
fn app(who: &Who) -> Result<&str, Response> {
    match who {
        Who::Token { id, .. } => Ok(id),
        Who::Browser(_) => Err(Response::refused(
            403,
            "not_allowed",
            "this is for an iPhone app, which comes with an API token: a browser has pushes of its own",
        )),
    }
}

/// The name in an address of a relay; `None`: it is none, and moi would only be made to ask it.
#[must_use]
pub fn relay(endpoint: &str) -> Option<&str> {
    let (name, path) = endpoint.strip_prefix("https://")?.split_at_checked(endpoint.find(PATH)?.checked_sub(8)?)?;
    let key = path.strip_prefix(PATH)?;
    let label =
        |l: &str| !l.is_empty() && !l.starts_with('-') && l.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-');
    let named = name.contains('.')
        && name.split('.').all(label)
        // no address in figures, however it is written
        && name.rsplit('.').next().is_some_and(|l| l.starts_with(|c: char| c.is_ascii_alphabetic()));
    (named && endpoint.len() <= 300 && key.len() == 43 && b64::from_url(key).is_some()).then_some(name)
}

/// `POST /api/v1/push/app`: an iPhone app says where it is reached. Said again, the last one counts.
pub fn register(here: &Here<'_>, who: &Who) -> Response {
    let body = here.req.json();
    registered(here, who, &body).unwrap_or_else(|refused| refused)
}

fn endpoint_of(body: &Value) -> Result<&str, Response> {
    let endpoint = body["endpoint"].as_str().unwrap_or_default();
    relay(endpoint)
        .map(|_| endpoint)
        .ok_or_else(|| refuse(400, "`endpoint` is the address that the app's standards dashboard gave it"))
}

fn registered(here: &Here<'_>, who: &Who, body: &Value) -> Result<Response, Response> {
    let (app, endpoint) = (app(who)?, endpoint_of(body)?);
    let kind = body["kind"].as_str().unwrap_or(if body["kind"].is_null() { "device" } else { "" });
    let Some((_, most)) = OF_ONE.iter().find(|(k, _)| *k == kind) else {
        return Err(refuse(400, "`kind` is device, activity or activity_start"));
    };
    let key = |name: &str| body["keys"][name].as_str().unwrap_or_default();
    let (p256dh, auth) = if kind == "device" { (key("p256dh"), key("auth")) } else { ("", "") };
    let is = |text: &str, length: usize| b64::from_url(text).is_some_and(|k| k.len() == length);
    if kind == "device" && !(is(p256dh, 65) && is(auth, 16)) {
        return Err(refuse(400, "`keys` are p256dh and auth, which the app made: what comes is sealed with them"));
    }
    let wants = match &body["wants"] {
        Value::Null => None,
        Value::Array(all) if all.len() <= 50 && all.iter().all(|w| w.as_str().is_some_and(|w| w.len() <= 60)) => {
            Some(body["wants"].to_string())
        }
        _ => return Err(refuse(400, "`wants` is a list of words")),
    };
    let about = body["about"].as_str().unwrap_or_default();
    if (kind == "activity") == about.is_empty() || about.len() > 300 {
        return Err(refuse(400, "`about` says which activity it is, and comes with the kind activity alone"));
    }
    let c = here.db.conn();
    let kept = |e: rusqlite::Error| refuse(503, &format!("it was not kept: {e}"));
    let others = "SELECT COUNT(*) FROM app_phones WHERE endpoint <> ?1";
    c.execute(
        "INSERT OR REPLACE INTO app_phones (endpoint, kind, p256dh, auth, wants, about, app, made) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)",
        (endpoint, kind, p256dh, auth, wants, about, app, here.now),
    )
    .map_err(kept)?;
    // the oldest of this app's own go first; only then is there none too many of all
    c.execute(
        "DELETE FROM app_phones WHERE app = ?1 AND kind = ?2 AND rowid NOT IN
           (SELECT rowid FROM app_phones WHERE app = ?1 AND kind = ?2 ORDER BY made DESC, rowid DESC LIMIT ?3)",
        (app, kind, most),
    )
    .map_err(kept)?;
    if c.query_row(others, [endpoint], |r| r.get::<_, i64>(0)).map_err(kept)? >= OF_ALL {
        forget(&here.db, endpoint);
        return Err(refuse(409, "moi keeps 200 of these, and has them: stop an API token that is not used any more"));
    }
    Ok(Response::json(200, &json!({ "ok": true })))
}

/// `DELETE /api/v1/push/app`: it wants none there any more.
pub fn unregister(here: &Here<'_>, who: &Who) -> Response {
    let body = here.req.json();
    let gone = app(who).and_then(|app| Ok((app, endpoint_of(&body)?)));
    match gone {
        Ok(which) => match here.db.conn().execute("DELETE FROM app_phones WHERE app = ?1 AND endpoint = ?2", which) {
            Ok(_) => Response::json(200, &json!({ "ok": true })),
            Err(e) => refuse(503, &format!("it still rings: {e}")),
        },
        Err(refused) => refused,
    }
}

/// `POST /api/v1/push/app/test`: the test, to every iPhone of the app that asks; answered once the relay
/// has said what became of it. It is tried once.
pub fn test(here: &Here<'_>, who: &Who) -> Response {
    static LAST: Mutex<BTreeMap<String, Instant>> = Mutex::new(BTreeMap::new());
    let app = match app(who) {
        Ok(app) => app,
        Err(refused) => return refused,
    };
    {
        let mut last = LAST.lock().unwrap_or_else(PoisonError::into_inner);
        last.retain(|_, at| at.elapsed() < TESTS);
        if last.insert(app.to_string(), Instant::now()).is_some() {
            let words = "a test went out a moment ago: try again in a few seconds";
            return Response::refused(429, "wait", words).header("retry-after", TESTS.as_secs().to_string());
        }
    }
    let (mut sent, mut removed, mut failed, mut error) = (0, 0, 0, None);
    let until = Instant::now() + TEST_LASTS;
    let delivery = alert(&push::the_test(), 0);
    for to in targets(&here.db, "device").into_iter().filter(|t| t.app == app) {
        let left = until.saturating_duration_since(Instant::now()).min(PATIENCE);
        let done = signature(&here.db, &here.party.origin, &to.endpoint, here.now)
            .and_then(|by| deliver(&here.cx.host, &here.party.origin, &by, &to, &delivery, 1, left, &|| true));
        match done {
            Ok(()) => sent += 1,
            Err(Failed::Gone | Failed::Out) => {
                forget(&here.db, &to.endpoint);
                removed += 1;
            }
            Err(Failed::Why(why)) => {
                failed += 1;
                error = Some(crate::mcp::http::sentence(&why));
            }
        }
    }
    Response::json(200, &json!({ "sent": sent, "failed": failed, "removed": removed, "error": error }))
}

// ------------------------------------------------------------------------------- what is sent

/// One push, before it is sealed.
#[derive(Debug, Clone, PartialEq)]
pub struct Delivery {
    pub payload: Value,
    /// Whether it is worth waking a phone that saves its battery, or breaking through a Focus.
    pub high: bool,
    /// A newer one with the same takes its place.
    pub topic: Option<String>,
    /// How long it is worth delivering, in seconds.
    pub lasts: i64,
}

/// The kind of a push, by which an app asks for it.
#[must_use]
pub fn kind(push: &Push) -> &'static str {
    match push.about.split(' ').next().unwrap_or_default() {
        "approval" => "asks",
        "window" => "window",
        "sign-in" | "passcode" => "who",
        "monitor" | "boot" => "down",
        _ => "test",
    }
}

/// A push as an iPhone app gets it: what a browser gets, with what iOS wants to know besides. `needs` is
/// the number on the app's icon.
#[must_use]
pub fn alert(push: &Push, needs: usize) -> Delivery {
    let kind = kind(push);
    let with = |words: &str| {
        let mut said = json!({
            "title": push.title, "body": words, "url": push.go, "kind": kind, "about": push.about,
            "thread": kind, "category": kind, "level": if push.urgent { "time-sensitive" } else { "active" },
        });
        if needs > 0 {
            said["badge"] = json!(needs);
        }
        said
    };
    let mut payload = with(&push.words);
    let mut keep = push.words.chars().count();
    while payload.to_string().len() > MOST && keep > 0 {
        keep = keep * 3 / 4;
        payload = with(&(push.words.chars().take(keep).collect::<String>() + "…"));
    }
    Delivery { payload, high: push.urgent, topic: Some(push::topic(&push.about)), lasts: push.lasts.max(0) }
}

/// What a push to an activity does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Event {
    Start,
    /// It is as this says; `true` where it is only further on.
    Update(bool),
    End,
}

/// A push that starts, changes or ends what stands on the lock screen.
#[must_use]
pub fn activity(event: Event, is: &Content, now: i64) -> Delivery {
    let mut aps = json!({
        "timestamp": now,
        "event": match event { Event::Start => "start", Event::Update(_) => "update", Event::End => "end" },
        "content-state": is.state_json(),
    });
    match event {
        Event::Start => {
            aps["attributes-type"] = json!("MoiActivityAttributes");
            aps["attributes"] = json!({ "what": is.what, "about": is.about, "url": is.url });
            aps["alert"] = json!({ "title": is.title, "body": is.text });
        }
        Event::Update(_) => {
            if let Some(ends) = is.ends {
                aps["stale-date"] = json!(ends + 60);
            }
        }
        // what came of it can be read for a while; what is only over goes at once
        Event::End => aps["dismissal-date"] = json!(if is.state == "ended" { now } else { now + 300 }),
    }
    Delivery { payload: json!({ "aps": aps }), high: event != Event::Update(true), topic: None, lasts: 600 }
}

/// Why a push did not get there.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Failed {
    /// The relay does not know that address any more.
    Gone,
    /// The app does not want it any more, its token was stopped, or a newer one about the same came.
    Out,
    Why(String),
}

/// Who sends (RFC 8292): the relay takes a push from nobody but the server that the app named to it.
fn signature(db: &Db, origin: &str, endpoint: &str, now: i64) -> Result<String, Failed> {
    push::signed(db, origin, endpoint, now).map_err(Failed::Why)
}

/// Where a relay is asked at: an address moi may call. The name comes from whoever holds an API token, so
/// it leads to nothing on this machine; and into this network only where it is of the server's own family
/// (`ci.example.com` for `moi.example.com`), as names at home are.
fn places(host: &dyn Host, origin: &str, name: &str, patience: Duration) -> Result<Vec<IpAddr>, String> {
    let own = origin.strip_prefix("https://").and_then(|o| o.split([':', '/']).next()).unwrap_or_default();
    let parent = |n: &str| n.split_once('.').map(|(_, p)| p.to_ascii_lowercase()).filter(|p| p.contains('.'));
    let family = parent(own).is_some() && parent(own) == parent(name);
    let found = host.resolve(name, patience).map_err(|e| format!("the relay of the app was not found: {e}"))?;
    let may = |ip: &IpAddr| !never(ip) && (family || !private(ip));
    let all: Vec<IpAddr> = found.into_iter().map(|ip| ip.to_canonical()).filter(may).collect();
    if all.is_empty() { Err("the relay of the app is at an address moi doesn't call".to_string()) } else { Ok(all) }
}

fn never(ip: &IpAddr) -> bool {
    ip.is_loopback()
        || ip.is_unspecified()
        || ip.is_multicast()
        || match ip {
            IpAddr::V4(ip) => ip.is_link_local() || ip.is_broadcast() || ip.octets()[0] == 0,
            IpAddr::V6(ip) => ip.is_unicast_link_local(),
        }
}

fn private(ip: &IpAddr) -> bool {
    match ip {
        // with what a provider shares among its customers (RFC 6598), which Tailscale uses too
        IpAddr::V4(ip) => ip.is_private() || ip.octets()[0] == 100 && (64..128).contains(&ip.octets()[1]),
        IpAddr::V6(ip) => ip.is_unique_local(),
    }
}

/// Hand one push to the relay, tried up to `tries` times where it stumbles or says nothing, and never
/// after it is worth nothing or nobody `wanted` it any more. Each try has `patience` for all of it.
///
/// # Errors
/// What became of it.
#[expect(clippy::too_many_arguments, reason = "what it takes to send one")]
pub fn deliver(
    host: &Arc<dyn Host>,
    origin: &str,
    by: &str,
    to: &Target,
    push: &Delivery,
    tries: u32,
    patience: Duration,
    wanted: &dyn Fn() -> bool,
) -> Result<(), Failed> {
    let name = relay(&to.endpoint).ok_or(Failed::Gone)?;
    let text = push.payload.to_string();
    let mut headers = vec![
        ("Authorization".to_string(), by.to_string()),
        ("Urgency".to_string(), if push.high { "high" } else { "normal" }.to_string()),
    ];
    let body = if to.kind == "device" {
        headers.push(("Content-Encoding".into(), "aes128gcm".into()));
        headers.push(("Content-Type".into(), "application/octet-stream".into()));
        push::seal(text.as_bytes(), &to.p256dh, &to.auth)
            .ok_or_else(|| Failed::Why("the push could not be sealed".into()))?
    } else {
        headers.push(("Content-Type".into(), "application/json".into()));
        text.into_bytes()
    };
    if let Some(topic) = &push.topic {
        headers.push(("Topic".into(), topic.clone()));
    }
    let began = crate::host::unix_seconds(host.now());
    let client = crate::net::Client::new(Arc::clone(host)).within(patience);
    let mut why = String::new();
    for tried in 0..tries {
        let left = began + push.lasts - crate::host::unix_seconds(host.now());
        if tried > 0 && left <= 0 {
            break;
        }
        let Some(slot) = Slot::take() else {
            why = "too many others are still on their way".into();
            break;
        };
        if !wanted() {
            return Err(Failed::Out);
        }
        let mut pause = PAUSE * 4_u32.pow(tried);
        let headers = [headers.as_slice(), &[("TTL".to_string(), left.max(0).to_string())]].concat();
        let answer = places(host.as_ref(), origin, name, patience.min(Duration::from_secs(5))).and_then(|all| {
            let asked = Instant::now();
            let mut no = String::new();
            for at in all {
                match client.post_at(at, &to.endpoint, &headers, &body) {
                    Ok(a) => return Ok(a),
                    Err(e) => no = format!("the relay of the app could not be reached: {e}"),
                }
                // a name may have several addresses, and one of them be dead
                if asked.elapsed() >= patience / 2 {
                    break;
                }
            }
            Err(no)
        });
        drop(slot);
        match answer {
            Ok(a) if a.header(ITS_OWN).is_none() => {
                why = format!("something before the relay of the app answered {}", a.status);
            }
            Ok(a) if a.is_success() => return Ok(()),
            Ok(a) if a.status == 410 => return Err(Failed::Gone),
            Ok(a) => {
                why = format!("the relay of the app answered {}", a.status);
                if a.status != 429 && a.status != 500 && a.status != 503 && a.status != 504 {
                    break;
                }
                let after = a.header("retry-after").and_then(|s| s.parse::<u64>().ok()).unwrap_or(0);
                pause = pause.max(Duration::from_secs(after.min(600)));
            }
            Err(e) => why = e,
        }
        if tried + 1 < tries {
            host.sleep(pause);
        }
    }
    Err(Failed::Why(why))
}

/// The requests that are on their way: a push has one of these only while it is asked, never while it
/// waits to be tried again.
static SLOTS: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());

struct Slot;

impl Slot {
    fn take() -> Option<Self> {
        let busy = SLOTS.0.lock().unwrap_or_else(PoisonError::into_inner);
        let full = |n: &mut usize| *n >= AT_ONCE;
        let (mut busy, late) =
            SLOTS.1.wait_timeout_while(busy, PATIENCE * 4, full).unwrap_or_else(PoisonError::into_inner);
        if late.timed_out() && *busy >= AT_ONCE {
            return None;
        }
        *busy += 1;
        Some(Self)
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        *SLOTS.0.lock().unwrap_or_else(PoisonError::into_inner) -= 1;
        SLOTS.1.notify_one();
    }
}

/// What is to be done once it is known whether a push arrived.
pub type Done = Box<dyn FnOnce(Option<&Db>, &str, bool) + Send>;

/// A push that waits for those before it to the same address.
struct Waits {
    host: Arc<dyn Host>,
    state: PathBuf,
    origin: String,
    by: String,
    to: Target,
    push: Delivery,
    /// A newer one of the same takes its place while it waits.
    about: String,
    /// Which it is of all that went there: one that is tried again gives way to a newer one of the same.
    number: u64,
    /// Another about the same gives way to it, and did not arrive yet: dropped, it would leave neither.
    over: bool,
    done: Option<Done>,
}

/// What goes to one address: what waits there takes nothing from another.
#[derive(Default)]
struct Lane {
    waiting: VecDeque<Waits>,
    running: usize,
    /// What those that run are about, between two tries too.
    going: Vec<String>,
    /// How many came, and the number of the last one about each thing.
    came: u64,
    newest: BTreeMap<String, u64>,
}

static LANES: Mutex<BTreeMap<String, Lane>> = Mutex::new(BTreeMap::new());

fn lanes() -> MutexGuard<'static, BTreeMap<String, Lane>> {
    LANES.lock().unwrap_or_else(PoisonError::into_inner)
}

/// Send a push to a phone behind whoever caused it. An address the relay does not know is forgotten; what
/// else goes wrong is in the log, without the address.
pub fn behind(host: &Arc<dyn Host>, config: &Config, db: &Db, origin: &str, to: Target, push: Delivery) {
    let about = push.payload["about"].as_str().unwrap_or_default().to_string();
    line_up(host, config, db, origin, to, push, &about, None, OF_ONE_ADDRESS);
}

/// The same for what is one story: each waits until the one before it is through.
#[expect(clippy::too_many_arguments, reason = "what it takes to send one")]
pub fn in_order(
    host: &Arc<dyn Host>,
    config: &Config,
    db: &Db,
    origin: &str,
    to: Target,
    push: Delivery,
    about: &str,
    done: Done,
) {
    line_up(host, config, db, origin, to, push, about, Some(done), 1);
}

#[expect(clippy::too_many_arguments, reason = "what it takes to send one")]
fn line_up(
    host: &Arc<dyn Host>,
    config: &Config,
    db: &Db,
    origin: &str,
    to: Target,
    push: Delivery,
    about: &str,
    done: Option<Done>,
    most: usize,
) {
    let by = match signature(db, origin, &to.endpoint, crate::host::unix_seconds(host.now())) {
        Ok(by) => by,
        Err(no) => {
            if let Failed::Why(why) = no {
                failed(host, &to.name, &why);
            }
            if let Some(done) = done {
                done(Some(db), &to.endpoint, false);
            }
            return;
        }
    };
    // (an address is one server's: in a test there are several)
    let key = format!("{:p} {}", Arc::as_ptr(host).cast::<()>(), to.endpoint);
    let mut new = Waits {
        host: Arc::clone(host),
        state: PathBuf::from(&config.state.dir),
        origin: origin.to_string(),
        by,
        to,
        push,
        about: about.to_string(),
        number: 0,
        over: false,
        done,
    };
    let (mut left, mut begins) = (Vec::new(), false);
    {
        let mut all = lanes();
        let lane = all.entry(key.clone()).or_default();
        new.over = lane.going.contains(&new.about);
        while let Some(at) = lane.waiting.iter().position(|w| w.about == new.about) {
            left.extend(lane.waiting.remove(at));
            new.over = true;
        }
        lane.came += 1;
        new.number = lane.came;
        lane.newest.insert(new.about.clone(), new.number);
        lane.waiting.push_back(new);
        // where too many wait the oldest goes that no other gave way to. Where each has one that did, all stay:
        // they are no more than there may be and those that run
        if lane.waiting.len() > WAITS
            && let Some(at) = lane.waiting.iter().position(|w| !w.over)
        {
            left.extend(lane.waiting.remove(at));
        }
        if lane.running < most {
            lane.running += 1;
            begins = true;
        }
    }
    for old in left {
        if let Some(done) = old.done {
            done(None, &old.to.endpoint, false);
        }
    }
    if begins {
        let of = key.clone();
        // where no thread can be had it waits for the next push there
        if std::thread::Builder::new().name("app-push".into()).spawn(move || run(&of)).is_err()
            && let Some(lane) = lanes().get_mut(&key)
        {
            lane.running -= 1;
        }
    }
}

fn failed(host: &Arc<dyn Host>, name: &str, why: &str) {
    crate::log::Logger::new(Arc::clone(host), "moi")
        .warn(&format!("a push did not reach the iPhone of {name}: {why}"), &[]);
}

/// Send what waits for an address, one after another, until nothing does.
fn run(key: &str) {
    loop {
        let next = {
            let mut all = lanes();
            let Some(lane) = all.get_mut(key) else { return };
            let next = lane.waiting.pop_front();
            if let Some(w) = &next {
                lane.going.push(w.about.clone());
            } else {
                lane.running -= 1;
                if lane.running == 0 {
                    all.remove(key);
                }
            }
            next
        };
        let Some(w) = next else { return };
        let db = StateDir::new(w.state).open_db(w.host.as_ref()).ok();
        // (asked before each try: what is late would stand over what is newer)
        let last = || lanes().get(key).and_then(|l| l.newest.get(&w.about)).is_none_or(|n| *n == w.number);
        let wanted = || last() && db.as_ref().is_none_or(|db| registered_still(db, &w.to));
        let sent = deliver(&w.host, &w.origin, &w.by, &w.to, &w.push, TRIES, PATIENCE, &wanted);
        if let Some(lane) = lanes().get_mut(key)
            && let Some(at) = lane.going.iter().position(|about| *about == w.about)
        {
            lane.going.swap_remove(at);
        }
        match &sent {
            Ok(()) | Err(Failed::Out) => {}
            Err(Failed::Gone) => {
                if let Some(db) = &db {
                    forget(db, &w.to.endpoint);
                }
            }
            Err(Failed::Why(why)) => failed(&w.host, &w.to.name, why),
        }
        if let Some(done) = w.done {
            done(db.as_ref(), &w.to.endpoint, sent.is_ok());
        }
    }
}

/// Whether an app still takes what goes to its address: its token may have been stopped since, or it
/// wants none any more. What cannot be looked up is not said to be over.
fn registered_still(db: &Db, to: &Target) -> bool {
    let of = "SELECT COUNT(*) FROM app_phones p JOIN app_tokens t ON t.id = p.app WHERE p.endpoint = ?1 AND p.app = ?2";
    db.conn().query_row(of, (&to.endpoint, &to.app), |r| r.get::<_, i64>(0)).map_or(true, |n| n > 0)
}

/// What rings the browsers rings the iPhones: the names of those it is on its way to.
pub fn ring(host: &Arc<dyn Host>, config: &Config, db: &Db, origin: &str, push: &Push, needs: usize) -> Vec<String> {
    let (kind, delivery) = (kind(push), alert(push, needs));
    let mut names = Vec::new();
    for to in targets(db, "device").into_iter().filter(|t| t.wants(kind)) {
        if !names.contains(&to.name) {
            names.push(to.name.clone());
        }
        behind(host, config, db, origin, to, delivery.clone());
    }
    names
}

/// Whether an iPhone app would ring.
#[must_use]
pub fn rings(db: &Db) -> bool {
    !targets(db, "device").is_empty()
}
