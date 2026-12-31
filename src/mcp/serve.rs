//! moi-app: the part of moi that faces the internet, behind moi's tunnel. It reads HTTP, answers the
//! app's own files itself, and hands every other request to the daemon over `/run/moi-app.sock`, which
//! only root and moi-app's own group may open.
//!
//! Spec: ARCHITECTURE.md § The app (The front door). moi-app runs as its own user with no
//! root and holds no secret: what it forwards is checked again by the daemon, which has the grants,
//! the passkeys and moi.db. A connection is read for 30 s at most between requests, and a request has a minute to arrive; at most 64 are
//! served at once.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

use super::http::{self, Request, Response};
use crate::host::{Conn, Host, Listener};
use crate::net::Timed;

/// The most streams open at once: one for each page that is looked at.
const STREAMS: usize = 32;

/// The daemon's socket for moi-app.
pub const SOCKET: &str = "/run/moi-app.sock";
/// moi-app's user and group.
pub const USER: &str = "moi-app";
/// The most connections served at once.
const AT_ONCE: usize = 64;
/// How long an answer from the daemon may take: `moi_wait` waits up to 60 s.
const ANSWER: Duration = Duration::from_secs(75);

/// What answers a request.
pub trait Answers: Send + Sync {
    fn answer(&self, req: &Request) -> Response;

    /// Send the rest of an answer that goes on ([`crate::app::api::STREAM`]) until it ends.
    fn pour(&self, req: &Request, out: &mut dyn Write);

    /// A page asked for Terminal's shell, which goes both ways on this connection.
    fn shell(&self, req: &Request, mut conn: Box<dyn Conn>) {
        let _ = (req, http::write_response(&mut conn, &Response::with(404, "text/plain", "no Terminal here"), false));
    }
}

type Answer = Arc<dyn Answers>;

/// The daemon's side: it knows who asks, and answers.
#[derive(Debug)]
pub struct Here(pub super::app::Cx);

impl Answers for Here {
    fn answer(&self, req: &Request) -> Response {
        super::app::handle(&self.0, req)
    }

    fn pour(&self, req: &Request, out: &mut dyn Write) {
        crate::app::live::pour(&self.0, req, out);
    }
}

/// moi-app's side: the app's files, and for everything else the daemon.
#[derive(Debug)]
pub struct Forward(pub Arc<dyn Host>);

impl Answers for Forward {
    fn answer(&self, req: &Request) -> Response {
        if let Some(r) = super::app::served_alone(req) {
            return r;
        }
        if req.path.starts_with(crate::app::terminal::PATH) {
            // moi-terminal's own, which answers also when the daemon does not
            return super::app::handed(match relayed(self.0.as_ref(), crate::app::terminal::SOCKET, req) {
                Ok((response, _)) => response,
                Err(_) => Response::refused(
                    503,
                    "terminal_stopped",
                    "Terminal does not answer: `systemctl status moi-terminal` on the server says why",
                ),
            });
        }
        match relayed(self.0.as_ref(), SOCKET, req) {
            Ok((response, _)) => response,
            // the pages say that moi has stopped; the files, which are here, still open
            Err(_) if matches!(req.method.as_str(), "GET" | "HEAD") && !req.path.starts_with("/api/") => {
                super::app::handed(crate::web::page("", 200))
            }
            // it runs, and is still at it: the pages do not say that it has stopped
            Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {
                let words = format!("moi is still at it after {} seconds: ask again in a moment", ANSWER.as_secs());
                super::app::handed(Response::refused(504, "still_at_it", &words))
            }
            Err(_) => super::app::handed(Response::refused(
                503,
                "stopped",
                "moi has stopped: `systemctl restart moi` on the server starts it again",
            )),
        }
    }

    fn pour(&self, req: &Request, out: &mut dyn Write) {
        // asked again as the stream itself: the daemon checks who asks each time it sends
        let Ok((_, mut rest)) = relayed(self.0.as_ref(), SOCKET, req) else { return };
        let _ = rest.get_mut().set_timeout(Some(QUIET));
        let mut buffer = [0u8; 8192];
        while let Ok(n) = std::io::Read::read(&mut rest, &mut buffer) {
            if n == 0 || out.write_all(&buffer[..n]).and_then(|()| out.flush()).is_err() {
                return;
            }
        }
    }

    fn shell(&self, req: &Request, mut conn: Box<dyn Conn>) {
        let Ok(mut there) = self.0.connect_unix(Path::new(crate::app::terminal::SOCKET)) else {
            let _ =
                http::write_response(&mut conn, &Response::with(503, "text/plain", "Terminal does not answer"), false);
            return;
        };
        let Ok(mut line) = serde_json::to_vec(req) else { return };
        line.push(b'\n');
        // from here on what comes on one side goes to the other as it is, until either is done
        let (Ok(mut from_page), Ok(mut to_shell)) = (conn.split(), there.split()) else { return };
        let _ = conn.set_timeout(None);
        let _ = there.set_timeout(None);
        if there.write_all(&line).and_then(|()| there.flush()).is_err() {
            return;
        }
        std::thread::spawn(move || {
            let _ = std::io::copy(&mut from_page, &mut to_shell);
            let _ = to_shell.close_write();
        });
        let _ = std::io::copy(&mut there, &mut conn);
        let _ = conn.close_write();
    }
}

/// How long a request may take to arrive, from its first byte to its last: at most 1 MB.
const REQUEST: Duration = Duration::from_secs(60);

/// How long a stream may be silent: something is sent every second while a page is open.
const QUIET: Duration = Duration::from_secs(60);

/// Whether an answer goes on as long as its connection.
fn goes_on(r: &Response) -> bool {
    r.status == 200 && r.get("content-type") == Some(crate::app::api::STREAM)
}

/// A stream as HTTP sends one whose length nobody knows.
struct Chunked<'a>(&'a mut dyn Write, Vec<u8>);

impl Write for Chunked<'_> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.1.extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        if self.1.is_empty() {
            return Ok(());
        }
        write!(self.0, "{:x}\r\n", self.1.len())?;
        self.0.write_all(&self.1)?;
        self.0.write_all(b"\r\n")?;
        self.1.clear();
        self.0.flush()
    }
}

/// Serve HTTP on `listener`, each request answered by `answer`.
pub fn http(listener: Box<dyn Listener>, answer: Answer) {
    let (open, streams) = (Arc::new(AtomicUsize::new(0)), Arc::new(AtomicUsize::new(0)));
    loop {
        let Ok(conn) = listener.accept() else { continue };
        if open.load(Ordering::SeqCst) >= AT_ONCE {
            let mut conn = conn;
            let _ =
                http::write_response(&mut conn, &Response::with(503, "text/plain", "moi is busy: try again"), false);
            continue;
        }
        open.fetch_add(1, Ordering::SeqCst);
        let (answer, open, streams) = (Arc::clone(&answer), Arc::clone(&open), Arc::clone(&streams));
        std::thread::spawn(move || {
            serve_one(conn, &answer, &open, &streams);
        });
    }
}

/// One connection, request after request. What goes on is counted by itself, so that open pages never
/// keep anybody else out.
fn serve_one(conn: Box<dyn Conn>, answer: &Answer, open: &AtomicUsize, streams: &AtomicUsize) {
    let Some((req, mut conn)) = requests(conn, answer) else {
        open.fetch_sub(1, Ordering::SeqCst);
        return;
    };
    open.fetch_sub(1, Ordering::SeqCst);
    if streams.fetch_add(1, Ordering::SeqCst) < STREAMS {
        if crate::app::ws::asked(&req) {
            answer.shell(&req, conn);
            streams.fetch_sub(1, Ordering::SeqCst);
            return;
        }
        let mut chunked = Chunked(&mut conn, Vec::new());
        answer.pour(&req, &mut chunked);
        let _ = chunked.flush();
        let _ = conn.write_all(b"0\r\n\r\n").and_then(|()| conn.flush());
    }
    streams.fetch_sub(1, Ordering::SeqCst);
}

/// Answer what comes over a connection; the request whose answer goes on, with the connection.
fn requests(mut conn: Box<dyn Conn>, answer: &Answer) -> Option<(Request, Box<dyn Conn>)> {
    let each = Duration::from_secs(30);
    let _ = conn.set_timeout(Some(each));
    // reads go through the buffer, writes to the connection under it
    let mut reader = BufReader::new(Timed::new(conn, each));
    for _ in 0..100 {
        // between two requests it may be silent; one that began comes whole in its time, or not at all: who asks
        // is looked at once it is there, and a request held open is no way around that
        if reader.fill_buf().is_err() {
            return None;
        }
        reader.get_mut().until(Some(Instant::now() + REQUEST));
        let read = http::read_request(&mut reader);
        reader.get_mut().until(None);
        let request = match read {
            Ok(Some(r)) => r,
            Ok(None) => return None,
            Err(e) => {
                let _ =
                    http::write_response(reader.get_mut(), &Response::with(400, "text/plain", e.to_string()), false);
                return None;
            }
        };
        if crate::app::ws::asked(&request) && request.path.starts_with(crate::app::terminal::PATH) {
            return Some((request, reader.into_inner().into_inner()));
        }
        let keep = !request.header("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
        let mut response = answer.answer(&request);
        if goes_on(&response) && request.method == "GET" {
            return http::write_head(reader.get_mut(), &response)
                .is_ok()
                .then(|| (request, reader.into_inner().into_inner()));
        }
        if request.method == "HEAD" {
            response.body.clear();
        }
        if http::write_response(reader.get_mut(), &response, keep).is_err() || !keep {
            return None;
        }
    }
    None
}

/// One request over the socket of the daemon or of moi-terminal, as a line of JSON each way; what comes after the answer's line
/// is the rest of one that goes on.
fn relayed(host: &dyn Host, socket: &str, req: &Request) -> std::io::Result<(Response, BufReader<Box<dyn Conn>>)> {
    let mut conn = host.connect_unix(Path::new(socket))?;
    conn.set_timeout(Some(ANSWER))?;
    let mut line = serde_json::to_vec(req).map_err(std::io::Error::other)?;
    line.push(b'\n');
    conn.write_all(&line)?;
    conn.flush()?;
    conn.close_write()?;
    let mut reader = BufReader::new(conn);
    let mut answer = String::new();
    reader.read_line(&mut answer)?;
    let response = serde_json::from_str(&answer).map_err(std::io::Error::other)?;
    Ok((response, reader))
}

/// The daemon's side: each line from moi-app is a request, answered by `answer`.
pub fn daemon(listener: Box<dyn Listener>, answer: Answer) {
    let open = Arc::new(AtomicUsize::new(0));
    loop {
        let Ok(mut conn) = listener.accept() else { continue };
        if open.load(Ordering::SeqCst) >= AT_ONCE {
            continue;
        }
        open.fetch_add(1, Ordering::SeqCst);
        let (answer, open) = (Arc::clone(&answer), Arc::clone(&open));
        std::thread::spawn(move || {
            let _ = conn.set_timeout(Some(ANSWER));
            let mut line = Vec::new();
            let mut byte = [0u8; 1];
            // one line, at most the largest request moi reads
            while line.len() < 3 * http::BODY {
                match std::io::Read::read(&mut conn, &mut byte) {
                    Ok(1) if byte[0] == b'\n' => break,
                    Ok(1) => line.push(byte[0]),
                    _ => break,
                }
            }
            let request = serde_json::from_slice::<Request>(&line).ok();
            let response = match &request {
                // an error inside moi costs this one answer, never the daemon
                Some(req) => std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| answer.answer(req)))
                    .unwrap_or_else(|_| {
                        Response::refused(500, "broke", "moi stopped on an error of its own while it answered this: `journalctl -u moi` on the server says which")
                    }),
                None => Response::with(400, "text/plain", "not a request"),
            };
            if let Ok(mut out) = serde_json::to_vec(&response) {
                out.push(b'\n');
                let _ = conn.write_all(&out).and_then(|()| conn.flush());
            }
            // a stream is counted by itself (`app::live`), and never keeps another request out
            open.fetch_sub(1, Ordering::SeqCst);
            if let (Some(req), true) = (&request, goes_on(&response)) {
                answer.pour(req, &mut conn);
            }
        });
    }
}

/// The id of a group, from `/etc/group`.
fn group_id(host: &dyn Host, name: &str) -> Option<u32> {
    host.read_to_string(Path::new("/etc/group")).ok()?.lines().find_map(|l| {
        let mut f = l.split(':');
        (f.next()? == name).then(|| f.nth(1)?.parse().ok())?
    })
}

/// Start the daemon's side of the app and the connector: its socket for moi-app, what answers it, and
/// what rings. Jobs a
/// daemon that stopped left running are reported as stopped first.
///
/// # Errors
/// When the socket cannot be made.
pub fn in_daemon(
    host: &Arc<dyn Host>,
    paths: &crate::config::Paths,
    state: &crate::state::StateDir,
) -> std::io::Result<()> {
    if let Ok(db) = state.open_db(host.as_ref()) {
        let _ = super::store::Store::new(&db).stop_left_over(super::store::now(host.as_ref()));
    }
    let listener = host.listen_unix(Path::new(SOCKET), 0o660)?;
    if let Some(gid) = group_id(host.as_ref(), USER) {
        host.set_owner(Path::new(SOCKET), 0, gid)?;
    }
    let cx = super::app::Cx::new(Arc::clone(host), paths.clone(), state.db(), None);
    // the services of the app run this moi, and are as it has them
    let (keeps, log) = (cx.clone(), crate::log::Logger::new(Arc::clone(host), "moi"));
    std::thread::Builder::new().name("moi-app-units".into()).spawn(move || {
        let Ok(loaded) = crate::config::load(keeps.host.as_ref(), &keeps.paths) else { return };
        let state = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
        if let Ok(db) = state.open_db(keeps.host.as_ref())
            && let Err(why) = crate::init::app::keep(keeps.host.as_ref(), &loaded.config, &db)
        {
            log.warn(&format!("moi's app is not in order: {why}"), &[]);
        }
    })?;
    let ticking = cx.clone();
    // real time between ticks, as the daemon's own loop waits: what is due is decided by the host's clock
    crate::daemon::vital("moi-app-tick", move || {
        let (mut watch, mut counters) =
            (crate::app::alerts::Watch::default(), crate::app::metrics::Counters::default());
        let mut activities = crate::app::activity::Activities::default();
        let mut tick = 0_u64;
        loop {
            std::thread::sleep(crate::app::alerts::EVERY);
            // one turn that fails of an error inside moi costs that turn
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                if tick.is_multiple_of(10) {
                    super::app::tick(&ticking);
                }
                if tick.is_multiple_of(20) {
                    crate::app::metrics::minute(&ticking, &mut counters);
                }
                watch.look(&ticking);
                activities.look(&ticking);
            }));
            tick += 1;
        }
    })?;
    crate::daemon::vital("moi-app", move || {
        daemon(listener, Arc::new(Here(cx)));
    })?;
    Ok(())
}

/// Everything in one process, with the shell too: a fixture machine's app, for the pages' tests.
#[derive(Debug)]
struct Alone(Here, crate::app::terminal::Shells);

impl Answers for Alone {
    fn answer(&self, req: &Request) -> Response {
        if req.path.starts_with(crate::app::terminal::PATH) {
            super::app::handed(self.1.answer(req))
        } else {
            self.0.answer(req)
        }
    }

    fn pour(&self, req: &Request, out: &mut dyn Write) {
        self.0.pour(req, out);
    }

    fn shell(&self, req: &Request, conn: Box<dyn Conn>) {
        self.1.talk(req, conn);
    }
}

/// `moi app serve`: moi-app's loop, forwarding to the daemon; or, with `here`, answering in this
/// process (moi run against a fixture, and the pages' own tests), served from `origin`.
///
/// # Errors
/// When the address cannot be listened on.
pub fn run(
    host: &Arc<dyn Host>,
    paths: &crate::config::Paths,
    listen: &str,
    here: Option<&str>,
) -> std::io::Result<()> {
    let listener = host.listen_tcp(listen)?;
    let answer: Answer = match here {
        Some(origin) => {
            let loaded = crate::config::load(host.as_ref(), paths).map_err(|e| std::io::Error::other(e.to_string()))?;
            let state = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
            state.ensure(host.as_ref()).map_err(|e| std::io::Error::other(e.to_string()))?;
            let origin = Some(origin.to_string());
            let here = Here(super::app::Cx::new(Arc::clone(host), paths.clone(), state.db(), origin));
            // the shell of a machine that is not a fixture is moi-terminal's alone, which is not root
            if host.env("MOI_ROOT").is_some() {
                Arc::new(Alone(here, crate::app::terminal::Shells::new(Arc::clone(host))))
            } else {
                Arc::new(here)
            }
        }
        None => Arc::new(Forward(Arc::clone(host))),
    };
    http(listener, answer);
    Ok(())
}
