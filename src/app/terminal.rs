//! moi-terminal: the server's own shell, for the app. It runs as the server's user, apart from moi, so
//! it opens also when moi has stopped, and it lets nobody in but by the user's passkey, which it checks
//! itself, or by the passcode, which moi checks.
//!
//! Spec: ARCHITECTURE.md § The app (Terminal). It holds no secret: the public halves of the passkeys are
//! in a file only root writes ([`keep_keys`]). A passkey's answer opens a pass, which is good while a page
//! shows the shell and for `[app] terminal_lock` after it. moi-app hands it what comes under
//! `/api/v1/terminal/…`, over a socket only moi-app may open.

use std::io::{BufRead, BufReader, Read, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, SyncSender, sync_channel};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::session::{self, Client};
use super::ws::{self, Message};
use crate::config::{Loaded, Pages};
use crate::host::{Cmd, Conn, Host, Listener};
use crate::mcp::http::{self, Request, Response};
use crate::mcp::store::{hash, random};
use crate::mcp::webauthn::{Credential, Party, verify};
use crate::mcp::{
    app::{hostname, refuse},
    b64,
};
use crate::state::db::Db;

/// Where moi-app reaches it.
pub const SOCKET: &str = "/run/moi-terminal.sock";
/// The passkeys that open it, their public halves; root writes it.
pub const KEYS: &str = "/var/lib/moi-terminal/keys.json";
/// What is asked of it: a challenge for the passkey, its answer, and the shell itself.
pub const PATH: &str = "/api/v1/terminal/";
const CHALLENGED: &str = "/api/v1/terminal/challenge";
const OPEN: &str = "/api/v1/terminal/open";
const LIVE: &str = "/api/v1/terminal/live";
/// moi.db: passes from before this moment open nothing any more.
const CUT: &str = "app.terminal.cut";
/// The passes moi gave for a passcode, which only moi can check; root writes them.
const PASSES: &str = "/run/moi-terminal";
/// How long a challenge may be answered, and a pass of moi's be used first.
const CHALLENGE: i64 = 120;
/// How many challenges, and how many pages, there are at most.
const AT_ONCE: usize = 32;
/// How many more connections are told that there is no room: what comes beyond them is dropped.
const TOLD: usize = 32;
/// What they are told.
const FULL: &str = "Terminal is open on as many pages as it takes: close one of them";
/// How long tmux has to answer, and a page to say who it is.
const PATIENCE: Duration = Duration::from_secs(10);
/// How often a page is asked whether it is there, and after how long without a word it is not.
const PING: Duration = Duration::from_secs(25);
const GONE: Duration = Duration::from_secs(80);
/// How often it is looked whether the passkey that opened it is still one.
const LOOK: Duration = Duration::from_secs(3);
/// What a page is told when its pass is worth nothing: it asks for the passkey again.
const NO_PASS: u16 = 4001;
/// What a page is closed with when there is no room for it (RFC 6455's registry: try again later).
const TRY_LATER: u16 = 1013;

// ------------------------------------------------------------------------------------- root's side

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Keys {
    /// The host name the passkeys are for, and the one origin the pages come from.
    host: String,
    origin: String,
    /// How long a pass is good after the last page is gone, in seconds.
    lock: i64,
    /// Passes from before this moment are worth nothing: somebody was signed out then.
    #[serde(default)]
    cut: i64,
    keys: Vec<Key>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct Key {
    id: String,
    key: String,
    alg: i64,
    count: u32,
}

/// Write down which passkeys open Terminal, where that changed: from the daemon, after every change of
/// them and now and then. With the app off, or only the connector's pages on, none does.
pub fn keep_keys(host: &dyn Host, loaded: &Loaded, db: &Db, origin: Option<&str>) {
    let app = &loaded.config.app;
    let name = hostname(loaded).filter(|_| app.enabled && app.pages == Pages::All);
    let had = host.read_to_string(Path::new(KEYS)).ok();
    let Some(name) = name else {
        if had.is_some() {
            let _ = host.remove_file(Path::new(KEYS));
        }
        return;
    };
    let keys = crate::mcp::store::Store::new(db).passkeys().unwrap_or_default();
    let now = Keys {
        origin: origin.map_or_else(|| format!("https://{name}"), str::to_string),
        host: origin.and_then(|o| o.split("://").nth(1)?.split(':').next().map(str::to_string)).unwrap_or(name),
        lock: i64::try_from(app.terminal_lock).unwrap_or(15) * 60,
        cut: db.setting(CUT).and_then(|at| at.parse().ok()).unwrap_or(0),
        keys: keys
            .into_iter()
            .map(|k| k.credential)
            .map(|c| Key { id: c.id, key: b64::url(&c.key), alg: c.alg, count: c.sign_count })
            .collect(),
    };
    if had.as_deref().and_then(|t| serde_json::from_str::<Keys>(t).ok()).as_ref() == Some(&now) {
        return;
    }
    let Ok(text) = serde_json::to_string(&now) else { return };
    if let Some(dir) = Path::new(KEYS).parent() {
        let _ = host.create_dir_all(dir, 0o755);
    }
    let _ = host.write(Path::new(KEYS), text.as_bytes(), 0o644);
}

/// Shut every shell that is open: somebody was signed out, or a token was stopped, and a shell on their
/// screen must not outlast it. Who may still come in proves it once more.
pub fn close_all(here: &crate::mcp::app::Here<'_>) {
    here.db.set_setting(CUT, &here.now.to_string());
    here.keys_changed();
}

/// A pass for whoever typed the passcode: moi checks it and moi-terminal takes its word, a file that
/// only root can have written.
///
/// # Errors
/// When it cannot be written.
pub fn pass_for_passcode(host: &dyn Host) -> Result<String, String> {
    let pass = random(host, 32).map_err(|e| e.to_string())?;
    let dir = Path::new(PASSES);
    host.create_dir_all(dir, 0o755).map_err(|e| format!("cannot make {PASSES}: {e}"))?;
    let now = crate::host::unix_seconds(host.now());
    for old in host.read_dir(dir).unwrap_or_default() {
        let at = dir.join(&old);
        if host.read_to_string(&at).ok().and_then(|t| t.parse::<i64>().ok()).is_none_or(|until| until < now) {
            let _ = host.remove_file(&at);
        }
    }
    host.write(&dir.join(hash(&pass)), (now + CHALLENGE).to_string().as_bytes(), 0o644)
        .map_err(|e| format!("cannot write in {PASSES}: {e}"))?;
    Ok(pass)
}

// ------------------------------------------------------------------------------------- who may

#[derive(Debug, Clone)]
struct Pass {
    hash: String,
    /// The passkey that opened it; `None` for the passcode's.
    key: Option<String>,
    made: i64,
    until: i64,
    /// How many pages show the shell with it now.
    open: usize,
}

#[derive(Debug, Default)]
struct Kept {
    challenges: Vec<(String, i64)>,
    passes: Vec<Pass>,
}

/// Everybody's shell, and who may see it.
#[derive(Debug)]
pub struct Shells {
    host: Arc<dyn Host>,
    kept: Mutex<Kept>,
}

impl Shells {
    #[must_use]
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self { host, kept: Mutex::new(Kept::default()) }
    }

    fn kept(&self) -> MutexGuard<'_, Kept> {
        self.kept.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn now(&self) -> i64 {
        crate::host::unix_seconds(self.host.now())
    }

    fn keys(&self) -> Option<Keys> {
        serde_json::from_str(&self.host.read_to_string(Path::new(KEYS)).ok()?).ok()
    }

    /// A request that is not the shell itself: a challenge for the passkey, and its answer.
    pub fn answer(&self, req: &Request) -> Response {
        let Some(keys) = self.keys() else { return refuse(503, "Terminal is off: `moi init app` turns it on") };
        match (req.method.as_str(), req.path.as_str()) {
            ("GET", CHALLENGED) => self.challenge(&keys),
            ("POST", OPEN) if !ours(req, &keys) => {
                refuse(403, "a request from another site: moi takes its own pages' only")
            }
            ("POST", OPEN) => self.opened(&keys, &req.json()),
            _ => refuse(404, "moi has no such address"),
        }
    }

    fn challenge(&self, keys: &Keys) -> Response {
        if keys.keys.is_empty() {
            return Response::refused(
                409,
                "no_passkey",
                "there is no passkey for this address: the passcode opens Terminal",
            );
        }
        let Ok(challenge) = random(self.host.as_ref(), 32) else { return refuse(503, "no random bytes") };
        let now = self.now();
        let mut kept = self.kept();
        kept.challenges.retain(|(_, until)| *until > now);
        if kept.challenges.len() >= AT_ONCE {
            kept.challenges.remove(0);
        }
        kept.challenges.push((hash(&challenge), now + CHALLENGE));
        Response::json(
            200,
            &json!({ "get": {
                "challenge": challenge, "rpId": keys.host, "userVerification": "required", "timeout": 120_000,
                "allowCredentials": keys.keys.iter().map(|k| json!({ "type": "public-key", "id": k.id })).collect::<Vec<_>>(),
            } }),
        )
    }

    fn opened(&self, keys: &Keys, proof: &Value) -> Response {
        let (challenge, now) = (proof["challenge"].as_str().unwrap_or_default(), self.now());
        let asked = {
            let mut kept = self.kept();
            let at = kept.challenges.iter().position(|(h, until)| *h == hash(challenge) && *until > now);
            at.map(|at| kept.challenges.remove(at)).is_some()
        };
        if !asked {
            return refuse(403, "this passkey's answer is for a request moi no longer waits for: try again");
        }
        let party = Party { id: keys.host.clone(), origin: keys.origin.clone() };
        let known: Vec<Credential> = keys
            .keys
            .iter()
            .filter_map(|k| {
                Some(Credential { id: k.id.clone(), key: b64::from_url(&k.key)?, alg: k.alg, sign_count: k.count })
            })
            .collect();
        let proved = match verify(&proof["credential"], challenge, &party, &known) {
            Ok(proved) => proved,
            Err(why) => return refuse(403, &format!("the passkey's answer does not hold: {why}")),
        };
        let Ok(pass) = random(self.host.as_ref(), 32) else { return refuse(503, "no random bytes") };
        let mut kept = self.kept();
        kept.passes.retain(|p| p.open > 0 || p.until > now);
        kept.passes.push(Pass { hash: hash(&pass), key: Some(proved.id), made: now, until: now + keys.lock, open: 0 });
        Response::json(200, &json!({ "pass": pass }))
    }

    /// Whether a pass opens the shell: one page more shows it then.
    fn takes(&self, pass: &str, keys: &Keys) -> Option<String> {
        let (hash, now) = (hash(pass), self.now());
        let mut kept = self.kept();
        if !kept.passes.iter().any(|p| p.hash == hash) {
            // one moi gave for the passcode: only root can have put it there
            let root = self.host.metadata(Path::new(PASSES)).is_ok_and(|m| m.uid == 0 && m.mode & 0o022 == 0);
            let until = self.host.read_to_string(&Path::new(PASSES).join(&hash)).ok()?.parse::<i64>().ok()?;
            if !root || until < now {
                return None;
            }
            kept.passes.push(Pass { hash: hash.clone(), key: None, made: until - CHALLENGE, until, open: 0 });
        }
        let p = kept.passes.iter_mut().find(|p| p.hash == hash)?;
        if p.open == 0 && p.until <= now || !holds(p, keys) {
            return None;
        }
        p.open += 1;
        Some(hash)
    }

    /// Whether the pass is still good: its passkey was not removed meanwhile.
    fn still(&self, hash: &str) -> bool {
        let Some(keys) = self.keys() else { return false };
        self.kept().passes.iter().any(|p| p.hash == hash && holds(p, &keys))
    }

    fn left(&self, hash: &str) {
        let until = self.now() + self.keys().map_or(0, |k| k.lock);
        if let Some(p) = self.kept().passes.iter_mut().find(|p| p.hash == hash) {
            p.open = p.open.saturating_sub(1);
            p.until = until;
        }
    }

    /// There is no room for one more: whoever asks is told so, in the way they asked.
    fn full(req: &Request, mut conn: Box<dyn Conn>) {
        let Some(head) = ws::asked(req).then(|| ws::accepted(req)).flatten() else {
            return handed(&mut conn, &refuse(503, FULL));
        };
        // a browser shows a page nothing of an answer that is not a WebSocket's
        let _ = conn
            .write_all(head.as_bytes())
            .and_then(|()| ws::text(&mut conn, &json!({ "error": FULL }).to_string()))
            .and_then(|()| ws::close(&mut conn, TRY_LATER));
        let _ = conn.close_write();
    }

    // --------------------------------------------------------------------------------- the shell

    /// The shell itself: `req` asked for a WebSocket on `conn`.
    pub fn talk(&self, req: &Request, mut conn: Box<dyn Conn>) {
        let refused = |conn: &mut Box<dyn Conn>, status, why| {
            let _ = http::write_response(conn, &refuse(status, why), false);
        };
        let Some(keys) = self.keys() else { return refused(&mut conn, 503, "Terminal is off") };
        if req.path != LIVE || !ours(req, &keys) {
            return refused(&mut conn, 403, "a request from another site: moi takes its own pages' only");
        }
        let Some(head) = ws::accepted(req) else { return refused(&mut conn, 400, "not a WebSocket of a browser's") };
        let Ok(mut from) = conn.split() else { return };
        if conn.write_all(head.as_bytes()).and_then(|()| conn.flush()).is_err() {
            return;
        }
        // who it is comes first, in the connection and not in its address, which others write down
        let _ = from.set_timeout(Some(PATIENCE));
        let Ok(Message::Text(first)) = ws::read(&mut from) else { return };
        let said: Value = serde_json::from_str(&first).unwrap_or_default();
        let Some(pass) = self.takes(said["pass"].as_str().unwrap_or_default(), &keys) else {
            let _ = ws::close(&mut conn, NO_PASS);
            return;
        };
        // a page answers each ping, so one that is silent for longer is gone
        let _ = conn.set_timeout(Some(GONE));
        let (to, events) = sync_channel(16);
        let page = to.clone();
        std::thread::spawn(move || listen(from, &page));
        let _ = self.shows(&mut conn, &pass, size_of(&said).unwrap_or((80, 24)), &events, &to);
        self.left(&pass);
        // the page's side of the connection ends with it, and with that the thread that reads it
        let _ = conn.close_write();
    }

    /// Session after session: `exit` ends one, and the next opens when the page says so.
    fn shows(
        &self,
        to: &mut dyn Write,
        pass: &str,
        mut size: (u16, u16),
        events: &Receiver<Event>,
        sender: &SyncSender<Event>,
    ) -> std::io::Result<()> {
        let mut quiet = Quiet { heard: Instant::now(), asked: Instant::now(), looked: Instant::now() };
        for number in 0_u32.. {
            if number > 0 {
                ws::binary(to, &[session::AS_NEW, session::EMPTY].concat())?;
            }
            match self.one(to, pass, &mut size, number, events, sender, &mut quiet)? {
                End::Exited => ws::text(to, r#"{"ended":true}"#)?,
                End::Gone => return Ok(()),
                End::Closed => return ws::close(to, NO_PASS),
                End::Failed(why) => {
                    ws::text(to, &json!({ "error": why }).to_string())?;
                    return ws::close(to, 1011);
                }
            }
            loop {
                match events.recv_timeout(Duration::from_secs(1)) {
                    Ok(Event::Page(m)) => {
                        quiet.heard = Instant::now();
                        match m {
                            Message::Text(t) => {
                                let said: Value = serde_json::from_str(&t).unwrap_or_default();
                                size = size_of(&said).unwrap_or(size);
                                if said["new"] == true {
                                    break;
                                }
                            }
                            Message::Ping(data) => ws::pong(to, &data)?,
                            Message::Close => return Ok(()),
                            _ => {}
                        }
                    }
                    Ok(Event::PageGone) | Err(RecvTimeoutError::Disconnected) => return Ok(()),
                    Ok(_) | Err(RecvTimeoutError::Timeout) => {}
                }
                if !quiet.passes(to, || self.still(pass))? {
                    return ws::close(to, NO_PASS);
                }
            }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn one(
        &self,
        to: &mut dyn Write,
        pass: &str,
        size: &mut (u16, u16),
        number: u32,
        events: &Receiver<Event>,
        sender: &SyncSender<Event>,
        quiet: &mut Quiet,
    ) -> std::io::Result<End> {
        let home = self.host.env("HOME").unwrap_or_else(|| "/".into());
        let tmux = session::tmux(*size, &home, &language(self.host.as_ref()));
        let pipes = match self.host.converse(&tmux) {
            Ok(pipes) => pipes,
            Err(e) => return Ok(End::Failed(format!("tmux, which keeps the session, cannot be started: {e}"))),
        };
        // what is named last goes first: tmux ends when nobody can tell it anything any more, so the way to
        // tell it closes before its end is waited for
        let crate::host::Pipes { read: said, child, write } = pipes;
        let _child = child;
        let mut say = write;
        let lines = sender.clone();
        std::thread::spawn(move || hear(said, number, &lines));
        let (mut client, ask) = Client::new(*size);
        let (began, mut early) = (Instant::now(), Vec::new());
        if say.write_all(ask.as_bytes()).and_then(|()| say.flush()).is_err() {
            return Ok(End::Failed("tmux, which keeps the session, went away".into()));
        }
        loop {
            if !client.ready() && began.elapsed() > PATIENCE {
                return Ok(End::Failed("tmux, which keeps the session, did not answer".into()));
            }
            let mut tell = String::new();
            match events.recv_timeout(Duration::from_millis(500)) {
                Ok(Event::Page(message)) => {
                    quiet.heard = Instant::now();
                    match message {
                        // typed before the session is there: it gets it once it is
                        Message::Binary(bytes) if !client.ready() => early.extend(bytes),
                        Message::Binary(bytes) => {
                            tell.extend(client.used(*size));
                            tell.push_str(&client.typed(&bytes));
                        }
                        Message::Text(text) => {
                            if let Some(new) = size_of(&serde_json::from_str(&text).unwrap_or_default()) {
                                *size = new;
                                tell.extend(client.used(new));
                            }
                        }
                        Message::Ping(data) => ws::pong(to, &data)?,
                        Message::Pong => {}
                        Message::Close => return Ok(End::Gone),
                    }
                }
                Ok(Event::PageGone) | Err(RecvTimeoutError::Disconnected) => return Ok(End::Gone),
                Ok(Event::Said(n, line)) if n == number => {
                    let heard = client.heard(&line);
                    if !heard.show.is_empty() {
                        ws::binary(to, &heard.show)?;
                    }
                    if heard.over {
                        return Ok(self.over(client.ready()));
                    }
                    tell = heard.tell;
                    if client.ready() && !early.is_empty() {
                        tell.push_str(&client.typed(&std::mem::take(&mut early)));
                    }
                }
                Ok(Event::Silent(n)) if n == number => return Ok(self.over(client.ready())),
                Ok(_) | Err(RecvTimeoutError::Timeout) => {}
            }
            if !tell.is_empty() && say.write_all(tell.as_bytes()).and_then(|()| say.flush()).is_err() {
                return Ok(self.over(client.ready()));
            }
            if !quiet.passes(to, || self.still(pass))? {
                return Ok(End::Closed);
            }
        }
    }

    /// tmux is done with this page: the session ended, or it never was, or tmux itself went away.
    fn over(&self, shown: bool) -> End {
        if !shown {
            return End::Failed("tmux, which keeps the session, ended before it had one".into());
        }
        if self.host.run(&session::there()).is_ok_and(|out| out.success()) { End::Gone } else { End::Exited }
    }
}

fn holds(pass: &Pass, keys: &Keys) -> bool {
    pass.made >= keys.cut && pass.key.as_ref().is_none_or(|id| keys.keys.iter().any(|k| k.id == *id))
}

/// Whether a request comes from moi's own pages, or from no browser at all: every browser says where a
/// WebSocket or a POST comes from, and the iPhone app has no page to name.
fn ours(req: &Request, keys: &Keys) -> bool {
    req.header("origin").is_none_or(|origin| origin == keys.origin)
}

/// How one session on a page ended.
#[derive(Debug, PartialEq, Eq)]
enum End {
    /// `exit`: the next one opens.
    Exited,
    /// The page is gone, or tmux let go of it: it comes back by itself.
    Gone,
    /// The passkey that opened it was removed, or Terminal was turned off.
    Closed,
    Failed(String),
}

enum Event {
    Page(Message),
    PageGone,
    Said(u32, Vec<u8>),
    Silent(u32),
}

/// What a page that says nothing is asked, and when.
struct Quiet {
    heard: Instant,
    asked: Instant,
    looked: Instant,
}

impl Quiet {
    /// Whether the page is there and may go on.
    fn passes(&mut self, to: &mut dyn Write, still: impl Fn() -> bool) -> std::io::Result<bool> {
        if self.heard.elapsed() > GONE {
            return Err(std::io::ErrorKind::TimedOut.into());
        }
        if self.asked.elapsed() > PING {
            self.asked = Instant::now();
            ws::ping(to)?;
        }
        if self.looked.elapsed() > LOOK {
            self.looked = Instant::now();
            return Ok(still());
        }
        Ok(true)
    }
}

fn listen(mut from: Box<dyn Conn>, to: &SyncSender<Event>) {
    while let Ok(message) = ws::read(&mut from) {
        if to.send(Event::Page(message)).is_err() {
            return;
        }
    }
    let _ = to.send(Event::PageGone);
}

fn hear(from: Box<dyn Read + Send>, number: u32, to: &SyncSender<Event>) {
    let mut from = BufReader::new(from);
    loop {
        let mut line = Vec::new();
        match from.read_until(b'\n', &mut line) {
            Ok(0) | Err(_) => break,
            Ok(_) => {
                while line.last().is_some_and(|b| matches!(b, b'\n' | b'\r')) {
                    line.pop();
                }
                if to.send(Event::Said(number, line)).is_err() {
                    return;
                }
            }
        }
    }
    let _ = to.send(Event::Silent(number));
}

fn size_of(said: &Value) -> Option<(u16, u16)> {
    let of = |i: usize| said["size"][i].as_u64().filter(|n| (2..=1000).contains(n)).and_then(|n| u16::try_from(n).ok());
    Some((of(0)?, of(1)?))
}

/// The language the server speaks, as a login has it: a service of systemd's is given none.
fn language(host: &dyn Host) -> String {
    ["/etc/locale.conf", "/etc/default/locale"]
        .iter()
        .filter_map(|f| host.read_to_string(Path::new(f)).ok())
        .find_map(|t| t.lines().find_map(|l| Some(l.trim().strip_prefix("LANG=")?.trim_matches('"').to_string())))
        .filter(|l| !l.is_empty())
        .unwrap_or_else(|| "C.UTF-8".into())
}

// ------------------------------------------------------------------------------------- the service

/// One connection, counted for as long as it is there, however it ends.
struct Counted(Arc<AtomicUsize>);

impl Drop for Counted {
    fn drop(&mut self) {
        self.0.fetch_sub(1, Ordering::SeqCst);
    }
}

/// End the clients that a moi-terminal before this one left in the session. When it goes while something it
/// did not take yet waits for it, tmux waits for that to be read, for good (tmux 3.6, `control_all_done`),
/// and lets go of the client not even when it is told to detach it. Only a
/// client whose starter is gone is one: another program's, and this one's own, stay.
pub fn clear_up(host: &dyn Host) {
    let Ok(out) = host.run(&session::clients()) else { return };
    for pid in session::in_control_mode(&out.stdout_str()) {
        if out.success() && crate::host::lineage::orphaned(host, pid) {
            let _ = host.run(&Cmd::new("kill").args(["-TERM", &pid.to_string()]).timeout(Duration::from_secs(5)));
        }
    }
}

/// `moi terminal serve`: every connection of moi-app's is one request, or a page's shell.
pub fn serve(listener: &dyn Listener, shells: &Arc<Shells>) {
    // beside the first page, which waits for nothing of it
    let host = Arc::clone(&shells.host);
    std::thread::spawn(move || clear_up(host.as_ref()));
    let open = Arc::new(AtomicUsize::new(0));
    loop {
        let Ok(mut conn) = listener.accept() else {
            std::thread::sleep(Duration::from_millis(200));
            continue;
        };
        let before = open.fetch_add(1, Ordering::SeqCst);
        let counted = Counted(Arc::clone(&open));
        if before >= AT_ONCE + TOLD {
            continue;
        }
        let shells = Arc::clone(shells);
        std::thread::spawn(move || {
            let _counted = counted;
            let _ = conn.set_timeout(Some(Duration::from_secs(30)));
            let Some(req) = asked(&mut conn) else { return };
            if before >= AT_ONCE {
                Shells::full(&req, conn);
            } else if ws::asked(&req) {
                shells.talk(&req, conn);
            } else {
                handed(&mut conn, &shells.answer(&req));
            }
        });
    }
}

/// An answer, as moi-app takes it: one line of JSON.
fn handed(conn: &mut Box<dyn Conn>, answer: &Response) {
    if let Ok(mut out) = serde_json::to_vec(answer) {
        out.push(b'\n');
        let _ = conn.write_all(&out).and_then(|()| conn.flush());
    }
}

/// The request moi-app hands over, one line of JSON.
fn asked(conn: &mut Box<dyn Conn>) -> Option<Request> {
    let (mut line, mut byte) = (Vec::new(), [0u8; 1]);
    while line.len() < 3 * http::BODY {
        match conn.read(&mut byte) {
            Ok(1) if byte[0] == b'\n' => break,
            Ok(1) => line.push(byte[0]),
            _ => return None,
        }
    }
    serde_json::from_slice(&line).ok()
}
