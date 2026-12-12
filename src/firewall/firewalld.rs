//! Ports in firewalld, on a server where firewalld runs (Fedora, Rocky Linux, openSUSE as they are
//! installed). moi changes one zone, the one the packet arrives in, permanently and in force at
//! once with two commands and never a reload, and writes down what it added, because firewalld has
//! no place for a mark (ARCHITECTURE.md § Firewalls and SELinux, firewalld).

use std::sync::Arc;

use super::ports::{Change, Error, Opened, Port, Ports, TOOL_TIMEOUT, what};
use crate::host::{Cmd, Host};
use crate::state::StateDir;

/// Where moi writes down what it added (the `settings` table of `moi.db`).
const RECORD: &str = "firewall.firewalld.opened";

pub struct Firewalld {
    host: Arc<dyn Host>,
    state: StateDir,
}

impl std::fmt::Debug for Firewalld {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Firewalld")
    }
}

/// A question to firewalld itself (`firewall-cmd --query-…`, `--get-…`), and the change commands:
/// its exit code, what it printed, and what it said on stderr.
fn query(host: &dyn Host, args: &[&str]) -> Result<(i32, String, String), Error> {
    let cmd = Cmd::new("firewall-cmd").args(args.iter().copied()).timeout(TOOL_TIMEOUT);
    let out = host.run(&cmd).map_err(|e| Error::Command { line: cmd.line(), why: e.to_string() })?;
    Ok((out.status, out.stdout_str().trim().to_string(), out.stderr_str().trim().to_string()))
}

fn lines(host: &dyn Host, program: &str, args: &[&str]) -> Vec<String> {
    host.run(&Cmd::new(program).args(args.iter().copied()).timeout(TOOL_TIMEOUT))
        .ok()
        .filter(crate::host::CmdOutput::success)
        .map(|out| out.stdout_str().lines().map(str::to_string).collect())
        .unwrap_or_default()
}

/// The zone an interface is in: the one it is bound to, else firewalld's default zone.
fn zone_of(host: &dyn Host, interface: Option<&str>) -> Option<String> {
    if let Some(interface) = interface
        && let Ok((0, zone, _)) = query(host, &[&format!("--get-zone-of-interface={interface}")])
        && !zone.is_empty()
    {
        return Some(zone);
    }
    query(host, &["--get-default-zone"]).ok().filter(|(code, zone, _)| *code == 0 && !zone.is_empty()).map(|a| a.1)
}

/// The interface the default route leaves through: where "anywhere" comes in.
fn outside_interface(host: &dyn Host) -> Option<String> {
    [["-4", "route", "show", "default"], ["-6", "route", "show", "default"]].iter().find_map(|args| {
        lines(host, "ip", args).iter().find_map(|line| {
            let words: Vec<&str> = line.split_whitespace().collect();
            words.iter().position(|w| *w == "dev").and_then(|i| words.get(i + 1)).map(ToString::to_string)
        })
    })
}

/// The zone packets from the internet arrive in.
pub fn outside_zone(host: &dyn Host) -> Option<String> {
    zone_of(host, outside_interface(host).as_deref())
}

/// An IPv4 address as a number.
fn v4(text: &str) -> Option<u32> {
    text.parse::<std::net::Ipv4Addr>().ok().map(u32::from)
}

/// The interface whose own network holds `network` (a Docker bridge for a Docker network).
fn interface_of(host: &dyn Host, network: &str) -> Option<String> {
    let base = v4(network.split('/').next()?)?;
    lines(host, "ip", &["-o", "-4", "addr", "show"]).iter().find_map(|line| {
        // `5: br-abc    inet 172.18.0.1/16 brd 172.18.255.255 scope global br-abc`
        let words: Vec<&str> = line.split_whitespace().collect();
        let (address, bits) =
            words.iter().position(|w| *w == "inet").and_then(|i| words.get(i + 1))?.split_once('/')?;
        let bits: u32 = bits.parse().ok().filter(|bits| *bits <= 32)?;
        let mask = if bits == 0 { 0 } else { u32::MAX << (32 - bits) };
        (v4(address)? & mask == base & mask).then(|| words.get(1).map(|name| name.trim_end_matches(':').to_string()))?
    })
}

/// The zone a port's packets arrive in: that of the interface its network is on, else the zone of
/// the internet's interface.
fn zone_for(host: &dyn Host, port: &Port) -> Option<String> {
    match port.from.as_deref().and_then(|network| interface_of(host, network)) {
        Some(interface) => zone_of(host, Some(&interface)),
        None => outside_zone(host),
    }
}

/// How a port is said to firewalld: a plain port when it is from anywhere to any address, else a
/// rich rule. The two words are firewalld's options without `--add-`, `--query-` or `--remove-`.
fn item(port: &Port) -> (&'static str, String) {
    if port.from.is_none() && port.to.is_none() {
        return ("port", port.short());
    }
    let family =
        if port.from.as_deref().or(port.to.as_deref()).is_some_and(|a| a.contains(':')) { "ipv6" } else { "ipv4" };
    let mut rule = format!("rule family=\"{family}\"");
    if let Some(from) = &port.from {
        rule.push_str(&format!(" source address=\"{from}\""));
    }
    if let Some(to) = &port.to {
        rule.push_str(&format!(" destination address=\"{to}\""));
    }
    rule.push_str(&format!(" port port=\"{}\" protocol=\"{}\" accept", port.port, port.proto.word()));
    ("rich-rule", rule)
}

impl Firewalld {
    pub fn new(host: Arc<dyn Host>, state: StateDir) -> Self {
        Self { host, state }
    }

    fn record(&self) -> Vec<Opened> {
        self.state
            .open_db(self.host.as_ref())
            .ok()
            .and_then(|db| db.setting(RECORD))
            .and_then(|text| serde_json::from_str(&text).ok())
            .unwrap_or_default()
    }

    fn keep(&self, record: &[Opened]) -> Result<(), Error> {
        let failed = |why: String| Error::Command { line: "moi's record of what it opened".to_string(), why };
        // before `moi init` there may be no state directory yet (`moi devbox up` on a new server)
        self.state.ensure(self.host.as_ref()).map_err(|e| failed(e.to_string()))?;
        let db = self.state.open_db(self.host.as_ref()).map_err(|e| failed(e.to_string()))?;
        db.set_setting(RECORD, &serde_json::to_string(record).map_err(|e| failed(e.to_string()))?);
        Ok(())
    }

    /// Whether the zone has the item, in what is in force now or in what is kept for the next start.
    fn has(&self, zone: &str, port: &Port, permanent: bool) -> Result<bool, Error> {
        let (kind, value) = item(port);
        let (zone, asked) = (format!("--zone={zone}"), format!("--query-{kind}={value}"));
        let mut args = vec![zone.as_str(), asked.as_str()];
        if permanent {
            args.insert(0, "--permanent");
        }
        Ok(query(self.host.as_ref(), &args)?.0 == 0)
    }

    /// A zone whose target is ACCEPT lets everything in already (Docker's own zone for its bridges,
    /// `trusted`): there is nothing to add.
    fn accepts_all(&self, zone: &str) -> bool {
        query(self.host.as_ref(), &["--permanent", &format!("--zone={zone}"), "--get-target"])
            .is_ok_and(|(code, target, _)| code == 0 && target == "ACCEPT")
    }

    fn change(&self, verb: &str, zone: &str, port: &Port, permanent: bool) -> Result<(), Error> {
        let (kind, value) = item(port);
        let (zone, change) = (format!("--zone={zone}"), format!("--{verb}-{kind}={value}"));
        let mut args = vec![zone.as_str(), change.as_str()];
        if permanent {
            args.insert(0, "--permanent");
        }
        let (code, _, said) = query(self.host.as_ref(), &args)?;
        if code == 0 {
            return Ok(());
        }
        Err(Error::Command { line: format!("firewall-cmd {}", args.join(" ")), why: said })
    }

    fn zone(&self, port: &Port) -> Result<String, Error> {
        zone_for(self.host.as_ref(), port).ok_or_else(|| Error::Command {
            line: "firewall-cmd --get-default-zone".to_string(),
            why: "firewalld names no zone".to_string(),
        })
    }
}

impl Ports for Firewalld {
    fn name(&self) -> &'static str {
        "firewalld"
    }

    fn set(&self, owner: &str, wanted: &[Port], apply: bool) -> Result<Change, Error> {
        let mut record = self.record();
        let stale: Vec<Opened> =
            record.iter().filter(|open| open.owner == owner && !wanted.contains(&open.port)).cloned().collect();
        // (port, zone, kept for the next start, in force now)
        let mut missing: Vec<(Port, String, bool, bool)> = Vec::new();
        let mut zones: Vec<String> = Vec::new();
        for port in wanted {
            let zone = self.zone(port)?;
            if !zones.contains(&zone) {
                zones.push(zone.clone());
            }
            if self.accepts_all(&zone) {
                continue;
            }
            let (permanent, runtime) = (self.has(&zone, port, true)?, self.has(&zone, port, false)?);
            if !(permanent && runtime) {
                missing.push((port.clone(), zone, permanent, runtime));
            }
        }
        let summary = if wanted.is_empty() {
            format!("no ports of {owner}'s in firewalld")
        } else {
            format!(
                "allow {} in firewalld (zone {}), kept and in force at once, without a reload",
                what(wanted),
                zones.join(", ")
            )
        };
        let change = Change { changed: !stale.is_empty() || !missing.is_empty(), summary };
        if !apply || !change.changed {
            return Ok(change);
        }
        let before: Vec<Port> =
            record.iter().filter(|open| open.owner == owner).map(|open| open.port.clone()).collect();
        // what moi put there and is no longer wanted goes, and only that
        for open in &stale {
            let zone = open.zone.clone().unwrap_or_default();
            for permanent in [true, false] {
                if self.has(&zone, &open.port, permanent)? {
                    self.change("remove", &zone, &open.port, permanent)?;
                }
            }
            record.retain(|kept| kept != open);
            self.keep(&record)?;
        }
        for (port, zone, permanent, runtime) in missing {
            if !permanent {
                // written down first: a port moi added and did not record could never be closed by
                // moi, and one that was already there is never recorded, so it is never closed
                let open = Opened { owner: owner.to_string(), port: port.clone(), zone: Some(zone.clone()) };
                if !record.contains(&open) {
                    record.push(open);
                    self.keep(&record)?;
                }
                self.change("add", &zone, &port, true)?;
            }
            if !runtime {
                self.change("add", &zone, &port, false)?;
            }
        }
        let place = format!("firewalld, zone {}", zones.join(", "));
        super::ports::changed(self.host.as_ref(), &place, owner, (&before, wanted), None);
        Ok(change)
    }

    fn opened(&self) -> Result<Vec<Opened>, Error> {
        Ok(self.record())
    }

    fn in_force(&self, port: &Port) -> Result<bool, Error> {
        let zone = self.zone(port)?;
        Ok(self.accepts_all(&zone) || self.has(&zone, port, false)?)
    }
}
