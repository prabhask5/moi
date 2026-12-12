//! Ports in ufw, on a server where ufw is active. A rule of moi's carries a comment that says whose it
//! is, and devbox's are written exactly as devbox writes its own, so that `devbox doctor` finds them
//! (ARCHITECTURE.md § Firewalls and SELinux, ufw).

use std::sync::Arc;

use super::file::{comment, owner_of};
use super::ports::{Change, Error, Opened, Port, Ports, Proto, TOOL_TIMEOUT, what};
use crate::host::{Cmd, Host};

pub struct Ufw {
    host: Arc<dyn Host>,
}

impl std::fmt::Debug for Ufw {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Ufw")
    }
}

/// A port as ufw's arguments, in the form `ufw show added` prints them back: `allow 2222/tcp` for a
/// port open to anyone, `allow from … to … port … proto tcp` for the rest. Without the comment.
pub fn args(port: &Port) -> Vec<String> {
    let mut args = vec!["allow".to_string()];
    if port.from.is_none() && port.to.is_none() {
        args.push(port.short());
    } else {
        let number = port.port.to_string();
        for word in [
            "from",
            port.from.as_deref().unwrap_or("any"),
            "to",
            port.to.as_deref().unwrap_or("any"),
            "port",
            &number,
            "proto",
            port.proto.word(),
        ] {
            args.push(word.to_string());
        }
    }
    args
}

/// A line of `ufw show added` as a port and its comment. Anything that is not an `allow` of one port
/// (a range, a `deny`, an application profile) is `None`: moi writes none of those.
pub fn parse(line: &str) -> Option<(Port, Option<String>)> {
    let rest = line.trim().strip_prefix("ufw allow ")?;
    let (head, comment) = match rest.split_once(" comment ") {
        Some((head, comment)) => (head, Some(comment.trim().trim_matches('\'').to_string())),
        None => (rest, None),
    };
    let words: Vec<&str> = head.split_whitespace().collect();
    let port = match words.as_slice() {
        [one] => Port::parse(one).filter(|_| one.contains('/'))?,
        ["from", from, "to", to, "port", port, "proto", proto] => Port {
            port: port.parse().ok()?,
            proto: Proto::from_word(proto)?,
            from: (*from != "any").then(|| (*from).to_string()),
            to: (*to != "any").then(|| (*to).to_string()),
        },
        _ => return None,
    };
    Some((port, comment))
}

impl Ufw {
    pub fn new(host: Arc<dyn Host>) -> Self {
        Self { host }
    }

    fn run(&self, words: &[String]) -> Result<String, Error> {
        let cmd = Cmd::new("ufw").args(words.iter().cloned()).timeout(TOOL_TIMEOUT);
        match self.host.run(&cmd) {
            Ok(out) if out.success() => Ok(out.stdout_str().into_owned()),
            Ok(out) => Err(Error::Command {
                line: cmd.line(),
                why: [out.stderr_str().trim(), out.stdout_str().trim()].join(" ").trim().to_string(),
            }),
            Err(e) => Err(Error::Command { line: cmd.line(), why: e.to_string() }),
        }
    }

    /// Every single-port `allow` ufw has, with its comment.
    fn added(&self) -> Result<Vec<(Port, Option<String>)>, Error> {
        Ok(self.run(&["show".to_string(), "added".to_string()])?.lines().filter_map(parse).collect())
    }
}

impl Ports for Ufw {
    fn name(&self) -> &'static str {
        "ufw"
    }

    fn set(&self, owner: &str, wanted: &[Port], apply: bool) -> Result<Change, Error> {
        let mark = comment(owner);
        let added = self.added()?;
        let stale: Vec<&Port> = added
            .iter()
            .filter(|(port, comment)| comment.as_deref() == Some(mark.as_str()) && !wanted.contains(port))
            .map(|(port, _)| port)
            .collect();
        // a rule that is there already, whoever wrote it, is in force: adding it again would put
        // moi's comment on a rule of the owner's, and closing it later would close theirs
        let missing: Vec<&Port> = wanted.iter().filter(|port| !added.iter().any(|(open, _)| open == *port)).collect();
        let summary = match (wanted.is_empty(), stale.len()) {
            (true, _) => format!("no rules of {owner}'s in ufw"),
            (false, 0) => format!("allow {} in ufw", what(wanted)),
            (false, n) => format!("allow {} in ufw, in place of {n} rule(s) of {owner}'s", what(wanted)),
        };
        let change = Change { changed: !stale.is_empty() || !missing.is_empty(), summary };
        if !apply || !change.changed {
            return Ok(change);
        }
        let before: Vec<Port> = added
            .iter()
            .filter(|(_, comment)| comment.as_deref() == Some(mark.as_str()))
            .map(|(port, _)| port.clone())
            .collect();
        for port in stale {
            let mut words = vec!["delete".to_string()];
            words.extend(args(port));
            self.run(&words)?;
        }
        for port in missing {
            let mut words = args(port);
            words.extend(["comment".to_string(), mark.clone()]);
            self.run(&words)?;
        }
        super::ports::changed(self.host.as_ref(), "ufw", owner, (&before, wanted), None);
        Ok(change)
    }

    fn opened(&self) -> Result<Vec<Opened>, Error> {
        Ok(self
            .added()?
            .into_iter()
            .filter_map(|(port, comment)| Some(Opened { owner: owner_of(&comment?)?, port, zone: None }))
            .collect())
    }

    fn in_force(&self, port: &Port) -> Result<bool, Error> {
        Ok(self.added()?.iter().any(|(open, _)| open == port))
    }
}
