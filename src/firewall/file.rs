//! Ports in moi's own rules file, for a server whose firewall moi manages: marked lines in front of
//! the first `INPUT` rule, applied the way `moi firewall apply` applies everything — the rules in
//! place saved first, and over SSH the rollback timer and the typed confirmation
//! (ARCHITECTURE.md § Daemon (Firewall), § devbox (Firewall)).

use std::path::{Path, PathBuf};
use std::sync::Arc;

use super::ports::{Change, Error, Opened, Port, Ports, Proto, what};
use super::{Family, State};
use crate::config::Config;
use crate::host::Host;
use crate::state::StateDir;

/// devbox's own name for its ports: the comment devbox writes, and the line in front of them.
/// There is no end marker: devbox's own `moi` manager (which `devbox doctor` uses, and a standalone
/// `devbox` on this host) puts the rules directly in front of the first `INPUT` rule, and the file
/// must be what it would write.
pub const DEVBOX: &str = "devbox";
const DEVBOX_COMMENT: &str = "devbox: gateway";
const DEVBOX_MARKER: &str = "# devbox: the gateway's ports, kept by `moi devbox up`";

/// The comment that marks an owner's rules.
pub(super) fn comment(owner: &str) -> String {
    if owner == DEVBOX { DEVBOX_COMMENT.to_string() } else { format!("moi: {owner}") }
}

/// The owner a comment names, if it is one of moi's marks.
pub(super) fn owner_of(comment: &str) -> Option<String> {
    if comment == DEVBOX_COMMENT {
        return Some(DEVBOX.to_string());
    }
    comment.strip_prefix("moi: ").filter(|owner| !owner.is_empty()).map(str::to_string)
}

fn marker(owner: &str) -> String {
    if owner == DEVBOX { DEVBOX_MARKER.to_string() } else { format!("# moi: ports opened for {owner}") }
}

fn is_of(line: &str, owner: &str) -> bool {
    if owner == DEVBOX {
        // as devbox itself recognises its lines
        return line.contains(DEVBOX_COMMENT);
    }
    line.contains(&format!("--comment \"{}\"", comment(owner)))
}

/// One port as a line of the rules file, in the form devbox writes its own:
/// `-A INPUT [-s net] [-d address/32] -p tcp -m tcp --dport N -m comment --comment "…" -j ACCEPT`.
pub fn line(owner: &str, port: &Port) -> String {
    let mut line = "-A INPUT".to_string();
    if let Some(from) = &port.from {
        line.push_str(&format!(" -s {from}"));
    }
    if let Some(to) = &port.to {
        let bits = if to.contains(':') { 128 } else { 32 };
        line.push_str(&if to.contains('/') { format!(" -d {to}") } else { format!(" -d {to}/{bits}") });
    }
    let proto = port.proto.word();
    line.push_str(&format!(
        " -p {proto} -m {proto} --dport {} -m comment --comment \"{}\" -j ACCEPT",
        port.port,
        comment(owner)
    ));
    line
}

/// A line of the rules file as a port moi opened, with its owner.
fn parse(line: &str) -> Option<(String, Port)> {
    let (rest, tail) = line.split_once(" -m comment --comment \"")?;
    let owner = owner_of(tail.split_once('"')?.0)?;
    let words: Vec<&str> = rest.split_whitespace().collect();
    if words.first() != Some(&"-A") {
        return None;
    }
    let after = |flag: &str| words.iter().position(|w| *w == flag).and_then(|i| words.get(i + 1)).copied();
    let port = Port {
        port: after("--dport")?.parse().ok()?,
        proto: Proto::from_word(after("-p")?)?,
        from: after("-s").map(str::to_string),
        to: after("-d").map(|to| to.trim_end_matches("/32").trim_end_matches("/128").to_string()),
    };
    Some((owner, port))
}

/// A rules file with exactly these ports of `owner` in it: its marker line and one line per port, in
/// front of the first `INPUT` rule, where they are reached before whatever ends the chain (else at
/// the end). Every rule of the owner's that is there goes, by its comment; every other line stays
/// where it is.
pub fn with_ports(existing: &str, owner: &str, ports: &[Port]) -> String {
    let marker = marker(owner);
    let kept: Vec<&str> = existing.lines().filter(|line| line.trim() != marker && !is_of(line, owner)).collect();
    if ports.is_empty() {
        return if kept.is_empty() { String::new() } else { kept.join("\n") + "\n" };
    }
    let at = kept.iter().position(|l| l.starts_with("-A INPUT ")).unwrap_or(kept.len());
    let mut out: Vec<String> = kept[..at].iter().map(ToString::to_string).collect();
    out.push(marker);
    out.extend(ports.iter().map(|port| line(owner, port)));
    out.extend(kept[at..].iter().map(ToString::to_string));
    out.join("\n") + "\n"
}

/// moi's rules file as the firewall in charge.
pub struct RulesFile {
    host: Arc<dyn Host>,
    config: Config,
    state: StateDir,
    /// False during a rebuild: the ports are put into the rules file, and the firewall phase that
    /// follows applies the whole file once.
    apply: bool,
}

impl std::fmt::Debug for RulesFile {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "RulesFile({})", self.config.firewall.rules_v4)
    }
}

impl RulesFile {
    /// Refuses when the rules could not take effect: ports to the host are `INPUT` rules.
    pub fn new(
        host: Arc<dyn Host>,
        config: &Config,
        state: StateDir,
        apply: bool,
    ) -> Result<Self, crate::error::Error> {
        if !config.firewall.chains.iter().any(|chain| chain == "INPUT") {
            return Err(crate::error::Error::Usage(format!(
                "a port to this server is a rule in the INPUT chain, which moi's firewall does not own (firewall.chains = {:?}).\nAdd \"INPUT\" to firewall.chains in moi.toml, with the INPUT rules this server needs in {}",
                config.firewall.chains, config.firewall.rules_v4
            )));
        }
        Ok(Self { host, config: config.clone(), state, apply })
    }

    fn file(&self, family: Family) -> PathBuf {
        PathBuf::from(match family {
            Family::V4 => &self.config.firewall.rules_v4,
            Family::V6 => &self.config.firewall.rules_v6,
        })
    }

    /// The ports of `wanted` that belong into a family's file. devbox's VM and Traefik's network are
    /// IPv4 only, and devbox's own manager looks at the IPv4 file alone, so nothing of devbox's goes
    /// into the other; for anyone else a port from anywhere is in both, where there is a second file.
    fn for_family(&self, owner: &str, wanted: &[Port], family: Family) -> Option<Vec<Port>> {
        if family == Family::V6 && (owner == DEVBOX || !self.host.exists(&self.file(Family::V6))) {
            return None;
        }
        Some(wanted.iter().filter(|port| port.family().is_none_or(|named| named == family)).cloned().collect())
    }

    fn in_sync(&self, family: Family) -> bool {
        self.state
            .open_db(self.host.as_ref())
            .and_then(|db| super::state(self.host.as_ref(), &self.config, &db, family))
            .is_ok_and(|state| state == State::InSync)
    }

    fn write(&self, file: &Path, text: &str) -> Result<(), Error> {
        let io = |source: std::io::Error| Error::Io { path: file.to_path_buf(), source };
        if let Some(dir) = file.parent() {
            self.host.create_dir_all(dir, 0o755).map_err(io)?;
        }
        self.host.write(file, text.as_bytes(), 0o644).map_err(io)
    }
}

impl Ports for RulesFile {
    fn name(&self) -> &'static str {
        "moi"
    }

    fn set(&self, owner: &str, wanted: &[Port], apply: bool) -> Result<Change, Error> {
        let summary = if wanted.is_empty() {
            format!("no rules of {owner}'s in {}", self.config.firewall.rules_v4)
        } else {
            format!(
                "allow {} in {} (moi's rules file, applied by moi with its rollback)",
                what(wanted),
                self.config.firewall.rules_v4
            )
        };
        // (file, as it is, as it should be)
        let mut files: Vec<(Family, PathBuf, String, String)> = Vec::new();
        for family in Family::ALL {
            let Some(ports) = self.for_family(owner, wanted, family) else { continue };
            let file = self.file(family);
            let existing = self.host.read_to_string(&file).unwrap_or_default();
            let wanted = with_ports(&existing, owner, &ports);
            files.push((family, file, existing, wanted));
        }
        let written = files.iter().all(|(_, _, existing, wanted)| existing == wanted);
        if written && (!self.apply || files.iter().all(|(family, ..)| self.in_sync(*family))) {
            return Ok(Change { changed: false, summary });
        }
        if !apply {
            return Ok(Change { changed: true, summary });
        }
        let before: Vec<Port> = self.of(owner)?;
        for (_, file, existing, wanted) in &files {
            if existing != wanted {
                self.write(file, wanted)?;
            }
        }
        let mut copy = None;
        if self.apply {
            let failed = |why: String| Error::Command { line: "moi firewall apply".to_string(), why };
            let db = self.state.open_db(self.host.as_ref()).map_err(|e| failed(e.to_string()))?;
            match super::apply_guarded(&self.host, &self.config, &self.state, &db) {
                Ok(guarded) => copy = Some(super::saved_in(&guarded.saved)),
                Err(e) => {
                    // not in force: the files go back to what they were, so that file and kernel agree again
                    for (_, file, existing, wanted) in &files {
                        if existing != wanted {
                            let _ = self.host.write(file, existing.as_bytes(), 0o644);
                        }
                    }
                    return Err(failed(e.to_string()));
                }
            }
        }
        let place = format!("moi's rules file {}", self.config.firewall.rules_v4);
        super::ports::changed(self.host.as_ref(), &place, owner, (&before, wanted), copy);
        Ok(Change { changed: true, summary })
    }

    fn opened(&self) -> Result<Vec<Opened>, Error> {
        let mut out: Vec<Opened> = Vec::new();
        for family in Family::ALL {
            let text = self.host.read_to_string(&self.file(family)).unwrap_or_default();
            for (owner, port) in text.lines().filter_map(parse) {
                let open = Opened { owner, port, zone: None };
                if !out.contains(&open) {
                    out.push(open);
                }
            }
        }
        Ok(out)
    }

    fn in_force(&self, port: &Port) -> Result<bool, Error> {
        let families: Vec<Family> = match port.family() {
            Some(family) => vec![family],
            None => vec![Family::V4],
        };
        Ok(families.into_iter().all(|family| {
            let text = self.host.read_to_string(&self.file(family)).unwrap_or_default();
            text.lines().filter_map(parse).any(|(_, open)| &open == port) && self.in_sync(family)
        }))
    }
}
