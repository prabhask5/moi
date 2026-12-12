//! One DNS question to one server, over TCP, and what came back (ARCHITECTURE.md § AdGuard Home, "Does
//! it answer").
//!
//! TCP because that is the connection `host::Host` has: every DNS server answers on it (RFC 7766), a
//! test answers it like any other connection, and nothing is lost on the way without being noticed.

use std::io::{self, Read, Write};
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use crate::host::Host;

const A: u16 = 1;
const AAAA: u16 = 28;

/// What a DNS server said about a name.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    /// `NOERROR`, `NXDOMAIN`, `SERVFAIL`, `REFUSED`, or `RCODE<n>`: the server's own verdict on the
    /// question for IPv4 addresses.
    pub code: String,
    /// The IPv4 and IPv6 addresses it gave, in its order.
    pub addresses: Vec<IpAddr>,
}

fn invalid(what: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what.into())
}

/// The question as it goes on the wire: one name, one type, recursion wanted.
fn question(id: u16, name: &str, kind: u16) -> io::Result<Vec<u8>> {
    let name = name.trim_end_matches('.');
    if name.is_empty() || name.len() > 253 {
        return Err(io::Error::new(io::ErrorKind::InvalidInput, format!("not a DNS name: {name:?}")));
    }
    let mut out = Vec::with_capacity(name.len() + 18);
    out.extend_from_slice(&id.to_be_bytes());
    out.extend_from_slice(&[0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0]);
    for label in name.split('.') {
        let len = u8::try_from(label.len()).ok().filter(|len| (1..=63).contains(len));
        let len =
            len.ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, format!("not a DNS name: {name:?}")))?;
        out.push(len);
        out.extend_from_slice(label.as_bytes());
    }
    out.push(0);
    out.extend_from_slice(&kind.to_be_bytes());
    out.extend_from_slice(&[0, 1]);
    Ok(out)
}

/// Where the name that starts at `at` ends (a pointer ends it: what it points to is not followed).
fn skip_name(message: &[u8], mut at: usize) -> io::Result<usize> {
    loop {
        let len = usize::from(*message.get(at).ok_or_else(|| invalid("a DNS answer that ends inside a name"))?);
        match len {
            0 => return Ok(at + 1),
            len if len & 0xc0 == 0xc0 => return Ok(at + 2),
            len => at += 1 + len,
        }
    }
}

/// The server's code and the addresses among its answers.
fn read_answer(message: &[u8], id: u16) -> io::Result<(u8, Vec<IpAddr>)> {
    let word = |at: usize| -> io::Result<u16> {
        match message.get(at..at + 2) {
            Some(&[high, low]) => Ok(u16::from_be_bytes([high, low])),
            _ => Err(invalid("a DNS answer that is cut short")),
        }
    };
    if word(0)? != id {
        return Err(invalid("a DNS answer to another question"));
    }
    let flags = word(2)?;
    if flags & 0x8000 == 0 {
        return Err(invalid("a DNS message that is not an answer"));
    }
    let code = message[3] & 0x0f;
    let (questions, answers) = (word(4)?, word(6)?);
    let mut at = 12;
    for _ in 0..questions {
        at = skip_name(message, at)? + 4;
    }
    let mut addresses = Vec::new();
    for _ in 0..answers {
        at = skip_name(message, at)?;
        let (kind, len) = (word(at)?, usize::from(word(at + 8)?));
        let data = message.get(at + 10..at + 10 + len).ok_or_else(|| invalid("a DNS answer that is cut short"))?;
        match (kind, data.len()) {
            (A, 4) => addresses.push(IpAddr::V4(Ipv4Addr::new(data[0], data[1], data[2], data[3]))),
            (AAAA, 16) => {
                let mut bytes = [0_u8; 16];
                bytes.copy_from_slice(data);
                addresses.push(IpAddr::V6(Ipv6Addr::from(bytes)));
            }
            _ => {}
        }
        at += 10 + len;
    }
    Ok((code, addresses))
}

fn one(
    host: &dyn Host,
    server: &str,
    port: u16,
    name: &str,
    kind: u16,
    timeout: Duration,
) -> io::Result<(u8, Vec<IpAddr>)> {
    let id = match host.random_bytes(2)?.as_slice() {
        &[high, low] => u16::from_be_bytes([high, low]),
        _ => 0,
    };
    let query = question(id, name, kind)?;
    let mut conn = host.connect_tcp(server, port, timeout)?;
    conn.set_timeout(Some(timeout))?;
    // on TCP, a message goes behind its length
    let mut framed = u16::try_from(query.len()).map_err(|_| invalid("a DNS question too long"))?.to_be_bytes().to_vec();
    framed.extend_from_slice(&query);
    conn.write_all(&framed)?;
    conn.flush()?;
    let mut len = [0_u8; 2];
    conn.read_exact(&mut len)?;
    let mut message = vec![0_u8; usize::from(u16::from_be_bytes(len))];
    conn.read_exact(&mut message)?;
    read_answer(&message, id)
}

/// Query the DNS server at `server:port` for the addresses of `name`, IPv4 and IPv6.
///
/// # Errors
/// The server could not be reached, did not answer in `timeout`, or answered something that is not
/// DNS. A name it does not know is not an error: that is `NXDOMAIN` in the answer.
pub fn query_at(host: &dyn Host, server: &str, port: u16, name: &str, timeout: Duration) -> io::Result<Answer> {
    let (code, mut addresses) = one(host, server, port, name, A, timeout)?;
    if code == 0 {
        addresses.extend(one(host, server, port, name, AAAA, timeout)?.1);
    }
    let code = match code {
        0 => "NOERROR".to_string(),
        2 => "SERVFAIL".to_string(),
        3 => "NXDOMAIN".to_string(),
        5 => "REFUSED".to_string(),
        other => format!("RCODE{other}"),
    };
    Ok(Answer { code, addresses })
}
