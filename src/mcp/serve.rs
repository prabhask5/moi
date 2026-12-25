//! moi-mcp: the part of the connector that faces the internet, behind moi's tunnel. It reads HTTP,
//! answers the stylesheet, the script and the icon itself, and hands every other request to the
//! daemon over `/run/moi-mcp.sock`, which only root and moi-mcp's own group may open.
//!
//! Spec: ARCHITECTURE.md § The connector (The front door). moi-mcp runs as its own user with no
//! root and holds no secret: what it forwards is checked again by the daemon, which has the grants,
//! the passkeys and moi.db. A connection is read for 30 s at most between requests; at most 64 are
//! served at once.

use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::Duration;

use super::http::{self, Request, Response};
use crate::host::{Conn, Host, Listener};

/// The daemon's socket for moi-mcp.
pub const SOCKET: &str = "/run/moi-mcp.sock";
/// moi-mcp's user and group.
pub const USER: &str = "moi-mcp";
/// The most connections served at once.
const AT_ONCE: usize = 64;
/// How long an answer from the daemon may take: `moi_wait` waits up to 60 s.
const ANSWER: Duration = Duration::from_secs(75);

type Answer = Arc<dyn Fn(&Request) -> Response + Send + Sync>;

/// Serve HTTP on `listener`, each request answered by `answer`.
pub fn http(listener: Box<dyn Listener>, answer: Answer) {
    let open = Arc::new(AtomicUsize::new(0));
    loop {
        let Ok(conn) = listener.accept() else { continue };
        if open.load(Ordering::SeqCst) >= AT_ONCE {
            let mut conn = conn;
            let _ =
                http::write_response(&mut conn, &Response::with(503, "text/plain", "moi is busy: try again"), false);
            continue;
        }
        open.fetch_add(1, Ordering::SeqCst);
        let (answer, open) = (Arc::clone(&answer), Arc::clone(&open));
        std::thread::spawn(move || {
            serve_one(conn, &answer);
            open.fetch_sub(1, Ordering::SeqCst);
        });
    }
}

fn serve_one(mut conn: Box<dyn Conn>, answer: &Answer) {
    let _ = conn.set_timeout(Some(Duration::from_secs(30)));
    // reads go through the buffer, writes to the connection under it
    let mut reader = BufReader::new(conn);
    for _ in 0..100 {
        let request = match http::read_request(&mut reader) {
            Ok(Some(r)) => r,
            Ok(None) => return,
            Err(e) => {
                let _ =
                    http::write_response(reader.get_mut(), &Response::with(400, "text/plain", e.to_string()), false);
                return;
            }
        };
        let keep = !request.header("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
        let mut response = answer(&request);
        if request.method == "HEAD" {
            response.body.clear();
        }
        if http::write_response(reader.get_mut(), &response, keep).is_err() || !keep {
            return;
        }
    }
}

/// moi-mcp's answer to a request: its own files, or the daemon's.
pub fn forward(host: Arc<dyn Host>) -> Answer {
    Arc::new(move |req: &Request| {
        if let Some(r) = super::app::served_alone(req) {
            return r;
        }
        ask(host.as_ref(), req).unwrap_or_else(|e| {
            Response::with(502, "text/plain; charset=utf-8", format!("moi's daemon is not answering: {e}"))
        })
    })
}

/// One request over the daemon's socket, as a line of JSON each way.
fn ask(host: &dyn Host, req: &Request) -> std::io::Result<Response> {
    let mut conn = host.connect_unix(Path::new(SOCKET))?;
    conn.set_timeout(Some(ANSWER))?;
    let mut line = serde_json::to_vec(req).map_err(std::io::Error::other)?;
    line.push(b'\n');
    conn.write_all(&line)?;
    conn.flush()?;
    conn.close_write()?;
    let mut reader = BufReader::new(conn);
    let mut answer = String::new();
    reader.read_line(&mut answer)?;
    serde_json::from_str(&answer).map_err(std::io::Error::other)
}

/// The daemon's side: each line from moi-mcp is a request, answered by `answer`.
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
            let response = match serde_json::from_slice::<Request>(&line) {
                Ok(req) => answer(&req),
                Err(_) => Response::with(400, "text/plain", "not a request"),
            };
            if let Ok(mut out) = serde_json::to_vec(&response) {
                out.push(b'\n');
                let _ = conn.write_all(&out);
            }
            open.fetch_sub(1, Ordering::SeqCst);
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

/// Start the daemon's side of the connector: its socket for moi-mcp, and what answers it. Jobs a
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
    let cx = Arc::new(super::app::Cx {
        host: Arc::clone(host),
        paths: paths.clone(),
        jobs: super::jobs::Jobs::new(Arc::clone(host), state.db()),
        origin: None,
    });
    let ticking = Arc::clone(&cx);
    // real time between ticks, as the daemon's own loop waits: what is due is decided by the host's clock
    std::thread::Builder::new().name("moi-mcp-tick".into()).spawn(move || {
        loop {
            std::thread::sleep(std::time::Duration::from_secs(30));
            super::app::tick(&ticking);
        }
    })?;
    std::thread::Builder::new().name("moi-mcp".into()).spawn(move || {
        daemon(listener, Arc::new(move |req: &Request| super::app::handle(&cx, req)));
    })?;
    Ok(())
}

/// `moi mcp serve`: moi-mcp's loop, forwarding to the daemon; or, with `here`, answering in this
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
            let cx = Arc::new(super::app::Cx {
                host: Arc::clone(host),
                paths: paths.clone(),
                jobs: super::jobs::Jobs::new(Arc::clone(host), state.db()),
                origin: Some(origin.to_string()),
            });
            Arc::new(move |req: &Request| super::app::handle(&cx, req))
        }
        None => forward(Arc::clone(host)),
    };
    http(listener, answer);
    Ok(())
}
