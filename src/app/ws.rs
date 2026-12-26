//! WebSocket (RFC 6455), as the server's side of it: what Terminal's page and moi-terminal speak.
//!
//! Spec: ARCHITECTURE.md § The app (Terminal). Only what a page needs: no extensions, no compression. A
//! message larger than [`MOST`], one that is not masked, or anything else a browser never sends ends it.

use std::io::{self, Read, Write};

use crate::mcp::http::Request;

/// The largest message taken: a long paste.
pub const MOST: usize = 1 << 20;
/// What the key of a handshake is hashed with (RFC 6455, 1.3).
const MAGIC: &str = "258EAFA5-E914-47DA-95CA-C5AB0DC85B11";

/// Whether a request asks for a WebSocket.
#[must_use]
pub fn asked(req: &Request) -> bool {
    req.method == "GET" && req.header("upgrade").is_some_and(|u| u.eq_ignore_ascii_case("websocket"))
}

/// The answer's first lines, for a request that asks for one as a browser does.
#[must_use]
pub fn accepted(req: &Request) -> Option<String> {
    let key = req.header("sec-websocket-key").filter(|k| k.len() == 24)?;
    (req.header("sec-websocket-version") == Some("13")).then_some(())?;
    let hash = ring::digest::digest(&ring::digest::SHA1_FOR_LEGACY_USE_ONLY, format!("{key}{MAGIC}").as_bytes());
    let accept = crate::mcp::b64::encode(hash.as_ref());
    Some(format!(
        "HTTP/1.1 101 Switching Protocols\r\nupgrade: websocket\r\nconnection: Upgrade\r\nsec-websocket-accept: {accept}\r\n\r\n"
    ))
}

/// What came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Message {
    Text(String),
    Binary(Vec<u8>),
    Ping(Vec<u8>),
    Pong,
    /// The other side is done.
    Close,
}

fn bad(why: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why)
}

/// The next message, put together from its parts.
///
/// # Errors
/// The connection is gone, or what came is not a WebSocket's.
pub fn read(from: &mut dyn Read) -> io::Result<Message> {
    let mut whole: Option<(bool, Vec<u8>)> = None;
    loop {
        let mut head = [0u8; 2];
        from.read_exact(&mut head)?;
        let (last, op, masked) = (head[0] & 0x80 != 0, head[0] & 0x0f, head[1] & 0x80 != 0);
        if head[0] & 0x70 != 0 || !masked {
            return Err(bad("not a frame of a browser's"));
        }
        let length = match head[1] & 0x7f {
            126 => {
                let mut n = [0u8; 2];
                from.read_exact(&mut n)?;
                usize::from(u16::from_be_bytes(n))
            }
            127 => {
                let mut n = [0u8; 8];
                from.read_exact(&mut n)?;
                usize::try_from(u64::from_be_bytes(n)).unwrap_or(usize::MAX)
            }
            n => usize::from(n),
        };
        let control = op >= 8;
        if length > MOST
            || whole.as_ref().is_some_and(|(_, w)| w.len() + length > MOST)
            || (control && (length > 125 || !last))
        {
            return Err(bad("too large"));
        }
        let mut mask = [0u8; 4];
        from.read_exact(&mut mask)?;
        let mut data = vec![0u8; length];
        from.read_exact(&mut data)?;
        data.iter_mut().zip(mask.iter().cycle()).for_each(|(b, m)| *b ^= m);
        match op {
            8 => return Ok(Message::Close),
            9 => return Ok(Message::Ping(data)),
            10 => return Ok(Message::Pong),
            0 => whole.as_mut().ok_or_else(|| bad("a part of nothing"))?.1.append(&mut data),
            1 | 2 if whole.is_none() => whole = Some((op == 1, data)),
            _ => return Err(bad("not a frame of a browser's")),
        }
        if last && let Some((text, data)) = whole.take() {
            return if text {
                String::from_utf8(data).map(Message::Text).map_err(|_| bad("text that is not UTF-8"))
            } else {
                Ok(Message::Binary(data))
            };
        }
    }
}

fn frame(to: &mut dyn Write, op: u8, data: &[u8]) -> io::Result<()> {
    let mut out = Vec::with_capacity(data.len() + 10);
    out.push(0x80 | op);
    match data.len() {
        n @ 0..=125 => out.push(n as u8),
        n @ 126..=0xffff => {
            out.push(126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    out.extend(data);
    to.write_all(&out)?;
    to.flush()
}

/// What the shell printed.
///
/// # Errors
/// The connection is gone.
pub fn binary(to: &mut dyn Write, data: &[u8]) -> io::Result<()> {
    frame(to, 2, data)
}

/// What is said about the shell.
///
/// # Errors
/// The connection is gone.
pub fn text(to: &mut dyn Write, data: &str) -> io::Result<()> {
    frame(to, 1, data.as_bytes())
}

/// Is somebody there? What stands in between drops a connection that is quiet for long.
///
/// # Errors
/// The connection is gone.
pub fn ping(to: &mut dyn Write) -> io::Result<()> {
    frame(to, 9, b"")
}

/// The answer to a ping.
///
/// # Errors
/// The connection is gone.
pub fn pong(to: &mut dyn Write, data: &[u8]) -> io::Result<()> {
    frame(to, 10, data)
}

/// The end, with why as a number the page knows.
///
/// # Errors
/// The connection is gone.
pub fn close(to: &mut dyn Write, code: u16) -> io::Result<()> {
    frame(to, 8, &code.to_be_bytes())
}
