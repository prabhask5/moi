//! The e-mail of a push: SMTP to the mail service of Uptime Kuma's e-mail notification, with the
//! settings `moi init mcp` copies from it into the secret `[mcp] smtp` names. TLS from the start on a
//! port that wants it (465), else STARTTLS, which is required: the password never crosses the network
//! in the clear.
//!
//! Spec: ARCHITECTURE.md § The connector (The push).

use std::io::{BufRead, BufReader, Read, Write};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use super::b64;
use crate::host::Host;

/// Where and how mail is sent: the fields of Uptime Kuma's own SMTP settings.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Smtp {
    pub host: String,
    pub port: u16,
    /// TLS from the first byte (port 465); otherwise STARTTLS.
    pub secure: bool,
    #[serde(default)]
    pub user: String,
    #[serde(default)]
    pub pass: String,
    pub from: String,
}

impl Smtp {
    /// The settings of a Kuma notification of type `smtp`, as its `config` holds them.
    #[must_use]
    pub fn from_kuma(config: &serde_json::Value) -> Option<Self> {
        let text = |k: &str| config[k].as_str().map(str::trim).filter(|s| !s.is_empty()).map(str::to_string);
        let port = config["smtpPort"]
            .as_u64()
            .or_else(|| config["smtpPort"].as_str().and_then(|p| p.parse().ok()))
            .and_then(|p| u16::try_from(p).ok())?;
        Some(Self {
            host: text("smtpHost")?,
            port,
            secure: config["smtpSecure"].as_bool().unwrap_or(port == 465),
            user: text("smtpUsername").unwrap_or_default(),
            pass: text("smtpPassword").unwrap_or_default(),
            from: text("smtpFrom")?,
        })
    }
}

/// One message.
#[derive(Debug, Clone)]
pub struct Mail<'a> {
    pub to: &'a str,
    pub subject: &'a str,
    pub body: &'a str,
}

/// Send `mail` with `smtp`.
///
/// # Errors
/// What went wrong, in the mail service's own words where it answered.
pub fn send(host: &Arc<dyn Host>, smtp: &Smtp, mail: &Mail<'_>) -> Result<(), String> {
    let client = crate::net::Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(20));
    let mut conn = host
        .connect_tcp(&smtp.host, smtp.port, Duration::from_secs(20))
        .map_err(|e| format!("cannot reach {}:{}: {e}", smtp.host, smtp.port))?;
    conn.set_timeout(Some(Duration::from_secs(20))).map_err(|e| e.to_string())?;
    if smtp.secure {
        let conn = client.secure(conn, &smtp.host).map_err(|e| format!("TLS with {}: {e}", smtp.host))?;
        return dialogue(conn, smtp, mail);
    }
    let mut session = Session::new(conn);
    session.expect(220)?;
    session.ehlo()?;
    session.say("STARTTLS", 220)?;
    let conn = client.secure(session.into_inner(), &smtp.host).map_err(|e| format!("TLS with {}: {e}", smtp.host))?;
    let mut session = Session::new(conn);
    session.ehlo()?;
    session.deliver(smtp, mail)
}

/// The whole conversation on a connection that is already private, from the greeting on.
///
/// # Errors
/// The first answer that is not what was asked for.
pub fn dialogue<S: Read + Write>(stream: S, smtp: &Smtp, mail: &Mail<'_>) -> Result<(), String> {
    let mut session = Session::new(stream);
    session.expect(220)?;
    session.ehlo()?;
    session.deliver(smtp, mail)
}

/// The message as it goes after DATA: its headers, its body with every line ending CRLF and a line
/// that starts with a dot doubled, and the line with the dot alone.
#[must_use]
pub fn message(from: &str, mail: &Mail<'_>) -> String {
    let one = |s: &str| s.replace(['\r', '\n'], " ");
    let subject = if mail.subject.is_ascii() {
        one(mail.subject)
    } else {
        format!("=?UTF-8?B?{}?=", b64::encode(one(mail.subject).as_bytes()))
    };
    let mut out = format!(
        "From: moi <{}>\r\nTo: <{}>\r\nSubject: {subject}\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Transfer-Encoding: 8bit\r\n\r\n",
        one(from),
        one(mail.to)
    );
    for line in mail.body.lines() {
        if line.starts_with('.') {
            out.push('.');
        }
        out.push_str(line);
        out.push_str("\r\n");
    }
    out.push_str(".\r\n");
    out
}

struct Session<S: Read + Write> {
    reader: BufReader<S>,
}

impl<S: Read + Write> Session<S> {
    fn new(stream: S) -> Self {
        Self { reader: BufReader::new(stream) }
    }

    fn into_inner(self) -> S {
        self.reader.into_inner()
    }

    /// One answer, every line of it; fails unless its code is `code`.
    fn expect(&mut self, code: u16) -> Result<String, String> {
        let mut said = String::new();
        loop {
            let mut line = String::new();
            let n = self.reader.read_line(&mut line).map_err(|e| e.to_string())?;
            if n == 0 || line.len() < 4 {
                return Err("the mail service closed the connection".into());
            }
            said.push_str(line.trim_end());
            said.push(' ');
            if line.as_bytes()[3] != b'-' {
                return match line[..3].parse::<u16>() {
                    Ok(got) if got == code => Ok(said),
                    _ => Err(format!("the mail service said: {}", said.trim_end())),
                };
            }
        }
    }

    fn say(&mut self, line: &str, code: u16) -> Result<String, String> {
        let stream = self.reader.get_mut();
        stream.write_all(line.as_bytes()).and_then(|()| stream.write_all(b"\r\n")).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        self.expect(code)
    }

    fn ehlo(&mut self) -> Result<(), String> {
        self.say("EHLO moi", 250).map(drop)
    }

    fn deliver(&mut self, smtp: &Smtp, mail: &Mail<'_>) -> Result<(), String> {
        let clean = |s: &str| s.replace(['\r', '\n', '<', '>'], "");
        if !smtp.user.is_empty() {
            let token = b64::encode(format!("\0{}\0{}", smtp.user, smtp.pass).as_bytes());
            self.say(&format!("AUTH PLAIN {token}"), 235).map_err(|_| {
                format!("the mail service did not take the login of {} (Uptime Kuma's e-mail settings)", smtp.user)
            })?;
        }
        self.say(&format!("MAIL FROM:<{}>", clean(&smtp.from)), 250)?;
        self.say(&format!("RCPT TO:<{}>", clean(mail.to)), 250)?;
        self.say("DATA", 354)?;
        let text = message(&smtp.from, mail);
        let stream = self.reader.get_mut();
        stream.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
        stream.flush().map_err(|e| e.to_string())?;
        self.expect(250)?;
        let _ = self.say("QUIT", 221);
        Ok(())
    }
}
