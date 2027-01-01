//! What the pages are sent, and when: the parts of the state, each read again at its own pace while
//! somebody looks, and the stream that carries them.
//!
//! Spec: ARCHITECTURE.md § The app (Live). Nothing is read while no page is open. A part that is asked
//! for is given as it was read last, and read again behind it when it is older than its pace, so a page
//! never waits for Docker, Beszel or AdGuard. The stream sends the state when it differs from what it
//! sent, and the numbers every second.

use std::collections::{BTreeMap, BTreeSet, VecDeque};
use std::io::Write;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde_json::{Value, json};

use super::metrics::{Counters, Looks, Numbers, Used};
use crate::mcp::app::{Cx, within};
use crate::mcp::http::Request;

/// The most streams open at once: each device has one while its page is open.
const STREAMS: usize = 24;
/// Something is sent at least this often, so that a connection that is gone is noticed.
const BEAT: Duration = Duration::from_secs(20);

#[derive(Debug, Clone)]
struct Part {
    /// When it began to be read.
    at: Instant,
    value: Arc<Value>,
}

/// The state's parts as they were read last.
#[derive(Debug, Default)]
pub struct Live {
    parts: Mutex<BTreeMap<String, Part>>,
    making: Mutex<BTreeSet<String>>,
    /// Counts up whenever something may have changed.
    turn: Mutex<u64>,
    turned: Condvar,
    streams: AtomicUsize,
    looks: Mutex<(Looks, Option<(Instant, Numbers)>)>,
    /// How many changes Logs shows.
    earlier: AtomicUsize,
    /// When everything was back after the boot.
    back: Mutex<Option<i64>>,
    /// What went wrong after it was asked for, for the device that asked.
    troubles: Mutex<Vec<Trouble>>,
    /// What buttons asked for and is not done yet, or not in the state yet: the button and what it is about.
    doing: Mutex<Vec<(String, String)>>,
    /// What each container uses.
    used: Mutex<Usage>,
}

/// What did not work after its button was answered.
#[derive(Debug, Clone)]
struct Trouble {
    at: Instant,
    device: String,
    /// The button, as in [`Live::doing`].
    of: String,
    words: String,
}

/// Something a button asked for, for as long as this is held.
#[derive(Debug)]
pub struct Doing {
    live: Arc<Live>,
    what: String,
    asked: String,
}

impl Doing {
    /// The button and what it is about.
    #[must_use]
    pub fn what(&self) -> &str {
        &self.what
    }
}

impl Drop for Doing {
    fn drop(&mut self) {
        {
            let mut all = lock(&self.live.doing);
            if let Some(i) = all.iter().position(|(what, asked)| *what == self.what && *asked == self.asked) {
                all.remove(i);
            }
        }
        self.live.stir();
    }
}

/// The processor time of each container at the last looks, and what was made of them.
#[derive(Debug, Default)]
struct Usage {
    times: BTreeMap<String, VecDeque<(Instant, u64)>>,
    kept: Option<(Instant, Arc<Vec<Used>>)>,
}

/// Every open page of this process, for what has no [`Cx`] at hand.
static OPEN: Mutex<Vec<std::sync::Weak<Live>>> = Mutex::new(Vec::new());

/// Something changed that only this process knows of: what is being done to an app.
pub fn stir_all() {
    lock(&OPEN).retain(|live| {
        live.upgrade().is_some_and(|live| {
            live.stir();
            true
        })
    });
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

impl Live {
    #[must_use]
    pub fn new() -> Arc<Self> {
        let live = Arc::new(Self::default());
        lock(&OPEN).push(Arc::downgrade(&live));
        live
    }

    /// How many changes Logs shows now.
    pub fn earlier(&self) -> usize {
        30 + self.earlier.load(Ordering::SeqCst)
    }

    /// Show older changes too.
    pub fn show_earlier(&self) {
        self.earlier.fetch_add(50, Ordering::SeqCst);
        self.stale(&["logs"]);
    }

    /// Everything is back since `at`, or not yet; since when it is.
    pub fn booted(&self, at: Option<i64>) -> Option<i64> {
        let mut back = lock(&self.back);
        *back = match (at, *back) {
            (None, _) => None,
            (Some(_), Some(before)) => Some(before),
            (Some(now), None) => Some(now),
        };
        *back
    }

    /// A button is at work: every open page shows it as that, until what is given back is dropped. `asked` is
    /// everything it was pressed with. `None` where the very same is at work already and `once` says that it is
    /// not to be done a second time.
    pub fn does(self: &Arc<Self>, what: String, asked: String, once: bool) -> Option<Doing> {
        let mut all = lock(&self.doing);
        if once && all.iter().any(|(w, a)| *w == what && *a == asked) {
            return None;
        }
        all.push((what.clone(), asked.clone()));
        drop(all);
        self.stir();
        Some(Doing { live: Arc::clone(self), what, asked })
    }

    /// What buttons are at work.
    #[must_use]
    pub fn doing(&self) -> Vec<String> {
        lock(&self.doing).iter().map(|(what, _)| what.clone()).collect()
    }

    /// Tell the device that asked for something that it did not work after all.
    pub fn trouble(&self, device: &str, of: &str, words: &str) {
        let mut all = lock(&self.troubles);
        all.retain(|t| t.at.elapsed() < Duration::from_secs(60));
        all.push(Trouble { at: Instant::now(), device: device.into(), of: of.into(), words: words.into() });
        drop(all);
        self.stir();
    }

    /// What went wrong for a device since `after`.
    fn troubles(&self, device: &str, after: Instant) -> Vec<Trouble> {
        lock(&self.troubles).iter().filter(|t| t.at > after && t.device == device).cloned().collect()
    }

    /// How often something changed.
    pub fn turns(&self) -> u64 {
        *lock(&self.turn)
    }

    /// Something changed: every open page is sent how it stands now.
    pub fn stir(&self) {
        *lock(&self.turn) += 1;
        self.turned.notify_all();
    }

    /// These parts are not as they were: they are read again the next time somebody asks.
    pub fn stale(&self, names: &[&str]) {
        let mut parts = lock(&self.parts);
        for (name, part) in parts.iter_mut() {
            if names.contains(&name.as_str()) || names.is_empty() {
                part.at = Instant::now().checked_sub(Duration::from_secs(3600)).unwrap_or(part.at);
            }
        }
        drop(parts);
        self.stir();
    }

    fn turn(&self) -> u64 {
        *lock(&self.turn)
    }

    /// Wait until something changed after `seen`, or `most` is over.
    fn wait(&self, seen: u64, most: Duration) -> u64 {
        let turn = lock(&self.turn);
        let (turn, _) =
            self.turned.wait_timeout_while(turn, most, |t| *t == seen).unwrap_or_else(PoisonError::into_inner);
        *turn
    }

    /// What each running container uses now, and how busy it was for the last while of this length (at
    /// most five minutes). Asked for a minute's, it is read every 15 seconds, however many look.
    pub fn used(&self, host: &Arc<dyn crate::host::Host>, over: Duration) -> Arc<Vec<Used>> {
        const MINUTE: Duration = Duration::from_secs(60);
        const LONGEST: Duration = Duration::from_secs(330);
        let cores = self.numbers(host.as_ref()).cores.unwrap_or(1).max(1) as f64;
        let mut usage = lock(&self.used);
        if over == MINUTE
            && let Some((at, kept)) = &usage.kept
            // how busy it is takes two looks: the second comes soon
            && at.elapsed() < Duration::from_secs(if kept.iter().any(|u| u.cpu.is_none()) { 2 } else { 15 })
        {
            return Arc::clone(kept);
        }
        let docker = crate::docker::Docker::new(Arc::clone(host)).with_timeout(Duration::from_secs(5));
        let mut running = docker.containers(false).unwrap_or_default();
        running.extend(super::apps::OWN_UNITS.map(|unit| serde_json::json!({ "Id": unit, "Names": [unit] })));
        let mut out = Vec::new();
        for c in running {
            let id = c["Id"].as_str().unwrap_or_default().to_string();
            let Some((mem, time)) = super::metrics::container(host.as_ref(), &id) else { continue };
            let now = Instant::now();
            let times = usage.times.entry(id).or_default();
            // counted from nothing again: it was started anew
            if times.back().is_some_and(|(_, before)| *before > time) {
                times.clear();
            }
            while times.len() > 1 && times[1].0.elapsed() > LONGEST {
                times.pop_front();
            }
            // the look nearest to the beginning of the while
            let from = times.iter().rfind(|(at, _)| now.duration_since(*at) >= over).or_else(|| times.front());
            let cpu = from.map(|(at, before)| {
                time.saturating_sub(*before) as f64 / now.duration_since(*at).as_micros().max(1) as f64 / cores * 100.0
            });
            if times.back().is_none_or(|(at, _)| now.duration_since(*at) > Duration::from_secs(1)) {
                times.push_back((now, time));
            }
            let name = crate::deployers::name_of(&c);
            out.push(Used { name, mem, cpu, container: c });
        }
        let there: Vec<&str> = out.iter().filter_map(|u| u.container["Id"].as_str()).collect();
        usage.times.retain(|id, _| there.contains(&id.as_str()));
        let out = Arc::new(out);
        if over == MINUTE {
            usage.kept = Some((Instant::now(), Arc::clone(&out)));
        }
        out
    }

    /// The machine now: read at most every half second, however many look.
    pub fn numbers(&self, host: &dyn crate::host::Host) -> Numbers {
        let mut kept = lock(&self.looks);
        if let Some((at, numbers)) = &kept.1
            && at.elapsed() < Duration::from_millis(500)
        {
            return *numbers;
        }
        let first = kept.1.is_none();
        let mut numbers = kept.0.now(host);
        if first && numbers.cpu.is_none() {
            // how busy it is takes two looks
            host.sleep(Duration::from_millis(120));
            numbers = kept.0.now(host);
        }
        kept.1 = Some((Instant::now(), numbers));
        numbers
    }

    /// The daemon looked at the machine for its reading of this minute.
    pub fn looked(&self, at: Duration, counters: Counters, heat: Option<f64>) {
        lock(&self.looks).0.keep(at, counters, heat);
    }
}

/// How a part is read: [`super::state`] has one for each.
pub type Make = fn(&Cx) -> Value;

/// The parts asked for, by name. One that was never read is read now, all of them at once; one older
/// than its pace is given as it is, and read again behind this.
pub fn parts(cx: &Cx, wanted: &[(&'static str, Duration, Make)]) -> BTreeMap<&'static str, Arc<Value>> {
    let live = &cx.live;
    let mut out = BTreeMap::new();
    let mut missing = Vec::new();
    for (name, pace, make) in wanted {
        let part = lock(&live.parts).get(*name).cloned();
        match part {
            Some(part) => {
                if part.at.elapsed() > *pace {
                    again(cx, name, *make);
                }
                out.insert(*name, part.value);
            }
            None => missing.push((*name, *make)),
        }
    }
    read(cx, &missing, |name, value| {
        out.insert(name, value);
    });
    out
}

/// Read these now, all of them at once.
fn read(cx: &Cx, wanted: &[(&'static str, Make)], mut then: impl FnMut(&'static str, Arc<Value>)) {
    let began = Instant::now();
    std::thread::scope(|s| {
        let reading: Vec<_> = wanted.iter().map(|(name, make)| (*name, s.spawn(move || make(cx)))).collect();
        for (name, thread) in reading {
            let value = Arc::new(thread.join().unwrap_or(Value::Null));
            keep(&cx.live, name, Arc::clone(&value), began);
            then(name, value);
        }
    });
}

/// Something was done to these parts: they are read again before anybody is told that it is done. What nobody
/// looked at yet is read when somebody does.
pub fn fresh(cx: &Cx, touched: &[(&'static str, Make)]) {
    let kept: Vec<_> = touched.iter().filter(|(name, _)| lock(&cx.live.parts).contains_key(*name)).copied().collect();
    read(cx, &kept, |_, _| ());
}

/// Keep a part that began to be read then: one that was read from later on stays.
fn keep(live: &Live, name: &str, value: Arc<Value>, began: Instant) -> bool {
    let mut parts = lock(&live.parts);
    if parts.get(name).is_some_and(|p| p.at > began) {
        return false;
    }
    let differs = parts.get(name).is_none_or(|p| p.value != value);
    parts.insert(name.to_string(), Part { at: began, value });
    differs
}

/// Read a part again on a thread of its own, unless one does already.
fn again(cx: &Cx, name: &'static str, make: Make) {
    if !lock(&cx.live.making).insert(name.to_string()) {
        return;
    }
    let cx = cx.clone();
    let spawned = std::thread::Builder::new().name(format!("moi-app-{name}")).spawn({
        let cx = cx.clone();
        move || {
            let began = Instant::now();
            let value = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| make(&cx)));
            if let Ok(value) = value
                && keep(&cx.live, name, Arc::new(value), began)
            {
                cx.live.stir();
            }
            lock(&cx.live.making).remove(name);
        }
    });
    if spawned.is_err() {
        lock(&cx.live.making).remove(name);
    }
}

fn event(out: &mut dyn Write, name: &str, data: &str) -> std::io::Result<()> {
    // in one piece: each write to the connection is a call to the kernel
    out.write_all(format!("event: {name}\ndata: {data}\n\n").as_bytes())?;
    out.flush()
}

/// Something changed: its name, what it is now, already JSON, and what else is said of it.
fn change(out: &mut dyn Write, name: &str, is: &str, more: &str) -> std::io::Result<()> {
    event(out, "change", &format!("{{\"names\":[\"{name}\"],\"{name}\":{is}{more}}}"))
}

/// The stream, while whoever opened it listens: `ready` at once, then `change` for whatever changed. The
/// state at first and whenever it differs, the numbers every second, `more` where something changed
/// that the state does not hold (an approval's own changes), and `trouble` where something this device
/// asked for failed after its answer. The state and `more` say up to which `turn` they know: what a
/// button was answered with has the turn that holds what it did. It ends when the connection does, or when whoever opened it is
/// signed out or their token stopped.
pub fn pour(cx: &Cx, req: &Request, out: &mut dyn Write) {
    if cx.live.streams.fetch_add(1, Ordering::SeqCst) >= STREAMS {
        cx.live.streams.fetch_sub(1, Ordering::SeqCst);
        // whoever hears nothing more asks again a little later
        let _ = write!(out, "retry: 15000\n\n").and_then(|()| out.flush());
        return;
    }
    let _ = poured(cx, req, out);
    cx.live.streams.fetch_sub(1, Ordering::SeqCst);
}

fn poured(cx: &Cx, req: &Request, out: &mut dyn Write) -> std::io::Result<()> {
    let mut sent = String::new();
    let mut numbers = Instant::now();
    let mut beat = Instant::now();
    let mut seen = cx.live.turn();
    let mut told = Instant::now();
    let mut stirred = false;
    event(out, "ready", "{}")?;
    loop {
        let mut now = Ok(None);
        within(cx, req, |here| {
            now = super::api::who(here)
                .map(|who| who.map(|who| (super::state::whole(here, &who), who.key().to_string())));
            crate::mcp::http::Response::default()
        });
        // (ended too where nobody can say who it is: it comes again, and hears it then)
        let Ok(Some((state, device))) = now else { return Ok(()) };
        // what went wrong is told before the state that says that nothing is at work any more
        let looked = Instant::now();
        let troubles = cx.live.troubles(&device, told);
        told = looked;
        for t in troubles {
            let of = format!(",\"of\":{}", json!(t.of));
            change(out, "trouble", &json!(crate::mcp::http::sentence(&t.words)).to_string(), &of)?;
        }
        let turn = format!(",\"turn\":{seen}");
        let text = state.to_string();
        if text != sent {
            let with =
                with_numbers(&text, &cx.live.numbers(cx.host.as_ref()), crate::host::unix_seconds(cx.host.now()));
            change(out, "state", &with, &turn)?;
            sent = text;
        } else if stirred {
            // what changed is not in the state: a page that shows more of something asks for it again
            change(out, "more", "true", &turn)?;
        }
        loop {
            let turn = cx.live.wait(seen, Duration::from_secs(1).saturating_sub(numbers.elapsed()));
            if beat.elapsed() >= BEAT {
                beat = Instant::now();
                write!(out, ": beat\n\n")?;
                out.flush()?;
            }
            if numbers.elapsed() >= Duration::from_secs(1) {
                numbers = Instant::now();
                let mut read = json!(cx.live.numbers(cx.host.as_ref()));
                read["now"] = json!(crate::host::unix_seconds(cx.host.now()));
                change(out, "numbers", &read.to_string(), "")?;
                stirred = turn != seen;
                seen = turn;
                break;
            }
            if turn != seen {
                stirred = true;
                seen = turn;
                break;
            }
        }
    }
}

/// The state as it is sent: with the numbers, which are not part of what is compared.
#[must_use]
pub fn with_numbers(state: &str, numbers: &Numbers, now: i64) -> String {
    match state.strip_suffix('}') {
        Some(start) => format!("{start},\"numbers\":{},\"now\":{now}}}", json!(numbers)),
        None => state.to_string(),
    }
}
