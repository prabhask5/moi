//! What moi needs of whichever firewall is in charge of the server: let this in, stop letting it in,
//! is it in force (ARCHITECTURE.md § Firewalls and SELinux, The firewall that is there).
//!
//! A firewall that already runs is used where it is: with firewalld or ufw active, moi does not take
//! over and does not switch it off, it asks that firewall. Without one, the ports go into moi's own
//! rules file. Whatever moi lets in is marked or written down as moi's, so that it can be taken out
//! again and nothing else is: nothing here closes a port that moi did not open.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::config::Config;
use crate::host::{Cmd, Host};
use crate::state::StateDir;

/// How long a firewall's own tool gets to answer.
pub(super) const TOOL_TIMEOUT: Duration = Duration::from_secs(30);

/// TCP or UDP.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Proto {
    Tcp,
    Udp,
}

impl Proto {
    pub fn word(self) -> &'static str {
        match self {
            Proto::Tcp => "tcp",
            Proto::Udp => "udp",
        }
    }

    pub fn from_word(word: &str) -> Option<Self> {
        match word {
            "tcp" => Some(Proto::Tcp),
            "udp" => Some(Proto::Udp),
            _ => None,
        }
    }
}

/// One thing the host lets in: a port, from anywhere or from one network, to the host.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Port {
    pub port: u16,
    pub proto: Proto,
    /// The network it may come from, as a CIDR; `None` is anywhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<String>,
    /// The host's address it is for; `None` is any of them.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub to: Option<String>,
}

impl Port {
    pub fn tcp(port: u16) -> Self {
        Self { port, proto: Proto::Tcp, from: None, to: None }
    }

    pub fn udp(port: u16) -> Self {
        Self { port, proto: Proto::Udp, from: None, to: None }
    }

    #[must_use]
    pub fn from(mut self, network: impl Into<String>) -> Self {
        self.from = Some(network.into());
        self
    }

    #[must_use]
    pub fn to(mut self, address: impl Into<String>) -> Self {
        self.to = Some(address.into());
        self
    }

    /// `8080`, `8080/tcp` or `53/udp`, as a person writes it.
    pub fn parse(text: &str) -> Option<Self> {
        let (port, proto) = match text.split_once('/') {
            Some((port, proto)) => (port, Proto::from_word(proto)?),
            None => (text, Proto::Tcp),
        };
        let port: u16 = port.parse().ok().filter(|port| *port != 0)?;
        Some(Self { port, proto, from: None, to: None })
    }

    /// `2222/tcp`.
    pub fn short(&self) -> String {
        format!("{}/{}", self.port, self.proto.word())
    }

    /// The port as one phrase, for plans and reports: `tcp 2222 from anywhere`,
    /// `tcp 172.18.0.1:8080 from 172.18.0.0/16`.
    pub fn what(&self) -> String {
        let proto = self.proto.word();
        let to = match &self.to {
            Some(address) => format!("{proto} {address}:{}", self.port),
            None => format!("{proto} {}", self.port),
        };
        format!("{to} from {}", self.from.as_deref().unwrap_or("anywhere"))
    }

    /// Whether the port names an IPv6 network or address (then it is not for the IPv4 rules), an IPv4
    /// one, or neither (then it is for both).
    pub(super) fn family(&self) -> Option<super::Family> {
        let named = self.from.as_deref().or(self.to.as_deref())?;
        Some(if named.contains(':') { super::Family::V6 } else { super::Family::V4 })
    }
}

/// Several ports as one phrase.
pub fn what(ports: &[Port]) -> String {
    if ports.is_empty() {
        return "nothing".to_string();
    }
    ports.iter().map(Port::what).collect::<Vec<_>>().join(", ")
}

/// A port moi let in, and for whom.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct Opened {
    /// Which part of moi asked for it (`devbox`, `owner` for `moi firewall open`).
    pub owner: String,
    #[serde(flatten)]
    pub port: Port,
    /// firewalld's zone it was put into.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
}

/// What a change did, or would do.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Change {
    /// Whether anything changes; `false` when it is in force already.
    pub changed: bool,
    /// One line for a plan or a report.
    pub summary: String,
}

/// Why the firewall could not be asked or changed.
#[derive(Debug, thiserror::Error)]
pub enum Error {
    /// A rules file could not be read or written.
    #[error("{path}: {source}")]
    Io { path: PathBuf, source: std::io::Error },
    /// A command of the firewall failed, or moi's own apply did.
    #[error("`{line}` failed: {why}")]
    Command { line: String, why: String },
}

impl From<Error> for crate::error::Error {
    fn from(error: Error) -> Self {
        crate::error::Error::Usage(error.to_string())
    }
}

/// The firewall in charge, as far as moi needs it.
pub trait Ports: std::fmt::Debug + Send + Sync {
    /// `moi` (its rules file), `firewalld` or `ufw`.
    fn name(&self) -> &'static str;

    /// What `owner` has open becomes exactly `wanted`: what is missing is let in, what `owner` had
    /// open before and no longer wants is closed, and nothing of anyone else's is touched. One change
    /// of the firewall, whatever the number of ports. With `apply` false it only says what it would do.
    fn set(&self, owner: &str, wanted: &[Port], apply: bool) -> Result<Change, Error>;

    /// Everything moi let in here, by its marks or its record.
    fn opened(&self) -> Result<Vec<Opened>, Error>;

    /// Whether the firewall lets this in now, whoever opened it.
    fn in_force(&self, port: &Port) -> Result<bool, Error>;

    /// Let this in, next to what `owner` has open already.
    fn allow(&self, owner: &str, port: &Port) -> Result<Change, Error> {
        let mut wanted = self.of(owner)?;
        if !wanted.contains(port) {
            wanted.push(port.clone());
        }
        self.set(owner, &wanted, true)
    }

    /// Stop letting this in. A port `owner` did not open through moi stays as it is.
    fn stop(&self, owner: &str, port: &Port) -> Result<Change, Error> {
        let mine = self.of(owner)?;
        if !mine.contains(port) {
            return Ok(Change {
                changed: false,
                summary: format!("moi did not open {} in {}: nothing is closed", port.what(), self.name()),
            });
        }
        let wanted: Vec<Port> = mine.into_iter().filter(|open| open != port).collect();
        self.set(owner, &wanted, true)
    }

    /// What `owner` has open.
    fn of(&self, owner: &str) -> Result<Vec<Port>, Error> {
        Ok(self.opened()?.into_iter().filter(|open| open.owner == owner).map(|open| open.port).collect())
    }
}

/// Why a part of moi has ports let in, in the user's words: the `why` of the change.
pub fn reason(owner: &str) -> String {
    match owner {
        super::file::DEVBOX => {
            "devbox's gateway is reached from outside on these ports (SSH, DevRex and the editor; `moi devbox up`)"
                .to_string()
        }
        "owner" => "you asked for it (`moi firewall open` or `moi firewall close`)".to_string(),
        "adguard" => {
            "the devices at home ask AdGuard Home on this server for names (DNS), and with DHCP for an address"
                .to_string()
        }
        other => format!("{other} needs them"),
    }
}

/// The command that undoes a change of `owner`'s ports, which went from `before` to `after`.
fn undo(owner: &str, before: &[Port], after: &[Port]) -> String {
    let flag = |port: &Port| port.from.as_ref().map(|from| format!(" --from {from}")).unwrap_or_default();
    match owner {
        "owner" => {
            let mut commands: Vec<String> = after
                .iter()
                .filter(|port| !before.contains(port))
                .map(|port| format!("`moi firewall close {}{}`", port.short(), flag(port)))
                .collect();
            commands.extend(
                before
                    .iter()
                    .filter(|port| !after.contains(port))
                    .map(|port| format!("`moi firewall open {}{}`", port.short(), flag(port))),
            );
            if commands.is_empty() {
                "none needed: what moi lets in for you is as it was".to_string()
            } else {
                commands.join(", then ")
            }
        }
        super::file::DEVBOX => "`moi devbox down` closes devbox's ports; `moi devbox up` opens them again".to_string(),
        _ => "`moi uninstall` asks whether to close the ports moi let in".to_string(),
    }
}

/// Record that `owner`'s ports in `firewall` went from `before` to `after`, as the firewall now has
/// them (ARCHITECTURE.md § How moi talks): what, before → after, why, the copy of the rules there
/// were, and the command that undoes it. Called by each firewall once its change is in force.
pub(super) fn changed(
    host: &dyn Host,
    firewall: &str,
    owner: &str,
    (before, after): (&[Port], &[Port]),
    copy: Option<String>,
) {
    let shown = |ports: &[Port]| {
        if ports.is_empty() { "nothing let in".to_string() } else { format!("lets in {}", what(ports)) }
    };
    let mut sorted = (before.to_vec(), after.to_vec());
    sorted.0.sort();
    sorted.1.sort();
    let before_text =
        if sorted.0 == sorted.1 { format!("{} (but not all of it in force)", shown(before)) } else { shown(before) };
    let mut change = crate::talk::Change::new(
        crate::talk::Place::Server,
        format!("the firewall ({firewall}): the ports moi opened for {}", if owner == "owner" { "you" } else { owner }),
        reason(owner),
    )
    .before(before_text)
    .after(shown(after))
    .undo(undo(owner, before, after));
    if let Some(copy) = copy {
        change = change.copy(copy);
    }
    crate::talk::changed(host, change);
}

/// Which firewall decides what reaches this server.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Charge {
    /// firewalld runs.
    Firewalld,
    /// ufw is active.
    Ufw,
    /// moi's own rules file (`firewall.manage`).
    Moi,
    /// None that moi knows: whatever rules are in the kernel are the user's.
    Nobody,
}

impl Charge {
    pub fn name(self) -> &'static str {
        match self {
            Charge::Firewalld => "firewalld",
            Charge::Ufw => "ufw",
            Charge::Moi => "moi",
            Charge::Nobody => "none",
        }
    }

    /// A firewall of the system's own that runs: moi uses it and leaves its rules alone.
    pub fn theirs(self) -> bool {
        matches!(self, Charge::Firewalld | Charge::Ufw)
    }
}

fn answers(host: &dyn Host, program: &str, args: &[&str]) -> Option<String> {
    if !crate::system::has(host, program) {
        return None;
    }
    let out = host.run(&Cmd::new(program).args(args.iter().copied()).timeout(TOOL_TIMEOUT)).ok()?;
    out.success().then(|| out.stdout_str().into_owned())
}

/// Look at the machine: a running firewalld, else an active ufw, else moi's rules file when
/// `firewall.manage` is on. Both tools are asked themselves, because a unit that is enabled says
/// nothing about rules that are in force.
pub fn in_charge(host: &dyn Host, config: Option<&Config>) -> Charge {
    if answers(host, "firewall-cmd", &["--state"]).is_some_and(|state| state.trim() == "running") {
        Charge::Firewalld
    } else if answers(host, "ufw", &["status"]).is_some_and(|status| status.starts_with("Status: active")) {
        Charge::Ufw
    } else if config.is_some_and(|config| config.firewall.manage) {
        Charge::Moi
    } else {
        Charge::Nobody
    }
}

/// Why moi's own rules are not applied on a server whose firewall is another's.
pub fn left_alone(charge: Charge) -> String {
    format!(
        "{name} is in charge of this server's firewall: moi leaves its rules as they are and applies no rules of its own beside them (a packet moi's rules let in would still be refused by {name}). The ports moi needs it lets in through {name} itself: `moi firewall status` lists them, and `moi firewall open` and `moi firewall close` with the port change them (`moi firewall open 8080/tcp`)",
        name = charge.name()
    )
}

/// The firewall in charge, to open and close ports in. `apply` false is for a rebuild, where moi's
/// own rules file is only written and the firewall phase applies it once. `Err` says why there is
/// nothing to ask: no firewall runs and moi manages none.
pub fn ports(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    apply: bool,
) -> Result<Box<dyn Ports>, crate::error::Error> {
    match in_charge(host.as_ref(), Some(config)) {
        Charge::Firewalld => Ok(Box::new(super::firewalld::Firewalld::new(Arc::clone(host), state.clone()))),
        Charge::Ufw => Ok(Box::new(super::ufw::Ufw::new(Arc::clone(host)))),
        Charge::Moi => Ok(Box::new(super::file::RulesFile::new(Arc::clone(host), config, state.clone(), apply)?)),
        Charge::Nobody => Err(crate::error::Error::Usage(
            "no firewall is in charge of this server: neither firewalld nor ufw runs, and moi does not manage one (firewall.manage is off), so there is nothing to let a port in through, and nothing keeps one out.\nStart the firewall this system ships, letting SSH in first (`sudo ufw allow OpenSSH`, then `sudo ufw enable`; or `sudo systemctl enable --now firewalld`), then run this again".to_string(),
        )),
    }
}

/// What moi knows about the firewall at the moment of its last look: who is in charge, where, and
/// what moi opened. Stored for the parts of moi that must not ask a service themselves (the screen).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Standing {
    pub in_charge: Charge,
    /// firewalld's zone of the interface the internet comes in on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub zone: Option<String>,
    pub opened: Vec<Opened>,
    /// Why the firewall could not be read, when it could not.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub problem: Option<String>,
}

const STANDING: &str = "firewall.standing";

impl Standing {
    /// One phrase: `firewalld (zone public), 2 ports opened by moi`.
    pub fn phrase(&self) -> String {
        let zone = self.zone.as_ref().map(|zone| format!(" (zone {zone})")).unwrap_or_default();
        let opened = match self.opened.len() {
            0 => "nothing opened by moi".to_string(),
            1 => "1 port opened by moi".to_string(),
            n => format!("{n} ports opened by moi"),
        };
        format!("{}{zone}, {opened}", self.in_charge.name())
    }

    /// The ports as `2222/tcp (devbox)`, for lists.
    pub fn ports(&self) -> Vec<String> {
        self.opened.iter().map(|open| format!("{} for {}", open.port.what(), open.owner)).collect()
    }
}

/// Look at the firewall in charge now.
pub fn look(host: &Arc<dyn Host>, config: &Config, state: &StateDir) -> Standing {
    let in_charge = in_charge(host.as_ref(), Some(config));
    let zone = (in_charge == Charge::Firewalld).then(|| super::firewalld::outside_zone(host.as_ref())).flatten();
    let (opened, problem) = match ports(host, config, state, true).map(|ports| ports.opened()) {
        Ok(Ok(opened)) => (opened, None),
        Ok(Err(e)) => (Vec::new(), Some(e.to_string())),
        Err(_) => (Vec::new(), None),
    };
    Standing { in_charge, zone, opened, problem }
}

/// Look, and keep what was seen for the screen. Returns it.
pub fn record(host: &Arc<dyn Host>, config: &Config, state: &StateDir) -> Standing {
    let standing = look(host, config, state);
    if let (Ok(db), Ok(text)) = (state.open_db(host.as_ref()), serde_json::to_string(&standing)) {
        db.set_setting(STANDING, &text);
    }
    standing
}

/// What the last look saw. `None` before the first one.
pub fn standing(db: &crate::state::db::Db) -> Option<Standing> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}

/// `manage = false` in `[firewall]` of `path`, the rest of the file as it was: for a server where
/// another firewall is in charge and moi's own rules are not applied (a rebuild, `moi doctor --fix`).
/// `Ok(false)` when it was not on.
pub fn manage_off(host: &dyn Host, path: &std::path::Path) -> Result<bool, String> {
    let text = host.read_to_string(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let mut section = String::new();
    let mut changed = false;
    let lines: Vec<String> = text
        .lines()
        .map(|line| {
            let trimmed = line.trim();
            if trimmed.starts_with('[') {
                section = trimmed.to_string();
            } else if section == "[firewall]"
                && trimmed.split('=').next().is_some_and(|k| k.trim() == "manage")
                && trimmed.split('=').nth(1).is_some_and(|v| v.split('#').next().unwrap_or_default().trim() == "true")
            {
                changed = true;
                return "manage = false".to_string();
            }
            line.to_string()
        })
        .collect();
    if !changed {
        return Ok(false);
    }
    let mode = host.metadata(path).map_or(0o644, |m| m.mode & 0o777);
    host.write(path, (lines.join("\n") + "\n").as_bytes(), mode)
        .map_err(|e| format!("cannot write {}: {e}", path.display()))?;
    Ok(true)
}
