//! The `INPUT` chain, where a port to this server is let in, for a server whose firewall is moi's own
//! but whose `firewall.chains` leaves `INPUT` out. moi takes it only after a yes at a terminal: its
//! rules as they are in force now go into the rules files unchanged, `INPUT` into `firewall.chains`,
//! and the whole is applied the way `moi firewall apply` applies, the way back arranged first. One
//! `moi undo` puts both files and `firewall.chains` back (ARCHITECTURE.md § Daemon (Firewall)).

use std::path::Path;
use std::sync::Arc;

use super::{Family, ports};
use crate::config::{Config, Paths};
use crate::error::Error;
use crate::host::{Cmd, Host};
use crate::state::StateDir;
use crate::talk::{Change, Place, Question};
use crate::undo::Action;

const CHAIN: &str = "INPUT";

/// Whether this server's ports wait on `INPUT`: moi's own firewall is in charge and does not own it.
pub fn missing(host: &dyn Host, config: &Config) -> bool {
    ports::in_charge(host, Some(config)) == ports::Charge::Moi && !config.firewall.chains.iter().any(|c| c == CHAIN)
}

/// `INPUT`'s rules in force now (`iptables -S INPUT`), each family's; `None` where one cannot be read,
/// because owning the chain in one family and not the other would leave that one's rules to chance.
fn in_force(host: &dyn Host) -> Option<Vec<(Family, Vec<String>)>> {
    Family::ALL
        .into_iter()
        .map(|family| {
            let listed = host
                .run(&Cmd::new(family.tool()).args(["-S", CHAIN]).timeout(super::TOOL_TIMEOUT))
                .ok()
                .filter(|out| out.status == 0)?;
            Some((family, listed.stdout_str().lines().map(str::to_string).filter(|l| !l.trim().is_empty()).collect()))
        })
        .collect()
}

/// What the user is asked: what `INPUT` holds now, and what a yes does. `what` is what waits for a
/// port ("devbox's ports (SSH, DevRex and the editor)"), `closed` what a no leaves ("nothing is let in for …").
pub fn question(host: &dyn Host, paths: &Paths, config: &Config, what: &str, closed: &str) -> Question {
    let rules = match in_force(host) {
        Some(families) => families
            .iter()
            .map(|(family, lines)| {
                let shown = if lines.is_empty() { "none".to_string() } else { lines.join("; ") };
                format!("{}: {shown}", if *family == Family::V4 { "IPv4" } else { "IPv6" })
            })
            .collect::<Vec<_>>()
            .join(". "),
        None => "they cannot be read here (iptables -S INPUT)".to_string(),
    };
    Question::yes_no(
        format!("The INPUT chain, for {what}"),
        "Let moi's firewall own INPUT, with these rules?",
        format!("{closed}, and `moi doctor` says so; `moi doctor --fix` asks again."),
    )
    .now(format!(
        "moi's firewall owns the chains {} only, and a port to this server is a rule in INPUT, so moi cannot let {what} in. The rules this server has in INPUT now, which it needs there: {rules}.",
        config.firewall.chains.join(", ")
    ))
    .yes(format!(
        "moi adds \"INPUT\" to firewall.chains in {}, writes these rules into {} and {} as they are, so nothing in force changes, and applies them as `moi firewall apply` does: the rules in place saved first, and over SSH a timer that puts them back unless you say you can still reach the server. Then moi lets {what} in.",
        paths.config.display(),
        config.firewall.rules_v4,
        config.firewall.rules_v6
    ))
    .undo(crate::undo::LISTED)
}

/// Without a terminal: why the port waits, and what asks.
pub fn refusal(what: &str, then: &str) -> String {
    format!(
        "for {what}, moi's firewall needs the INPUT chain, where a port to this server is let in, and it does not own it: nothing was changed. `moi doctor --fix` at a terminal shows the rules INPUT has and asks whether moi's firewall may own it{then}"
    )
}

/// Ask at a terminal and, after a yes, [`take`] the chain; the configuration to go on with. Where
/// nothing waits on `INPUT` it is `config` as it is.
///
/// # Errors
/// No terminal, a no, or the chain could not be taken: each says what stays closed.
pub fn ensure(
    host: &Arc<dyn Host>,
    paths: &Paths,
    config: &Config,
    state: &StateDir,
    (what, then): (&str, &str),
) -> Result<Config, Error> {
    if !missing(host.as_ref(), config) {
        return Ok(config.clone());
    }
    if !host.at_terminal() {
        return Err(Error::Usage(refusal(what, then)));
    }
    let closed = format!("nothing is let in for {what}");
    match crate::talk::ask_yes_no(host.as_ref(), &question(host.as_ref(), paths, config, what, &closed), false) {
        Some(true) => take(host, paths, config, state),
        _ => Err(Error::Usage(format!(
            "{closed}: moi's firewall does not own INPUT, and nothing was changed. `moi doctor` says so, and `moi doctor --fix` asks again"
        ))),
    }
}

/// Take `INPUT` into moi's firewall: its rules in force into each rules file as they are (an `INPUT`
/// line already there, which moi could not apply, makes way; the copy keeps it), `"INPUT"` into
/// `firewall.chains`, then applied with the way back first. Refused, or not confirmed over SSH:
/// both files and `firewall.chains` are put back at once. The change's undo is one `moi undo`.
///
/// # Errors
/// The rules cannot be read or written, or the apply was refused or not confirmed.
pub fn take(host: &Arc<dyn Host>, paths: &Paths, config: &Config, state: &StateDir) -> Result<Config, Error> {
    let Some(families) = in_force(host.as_ref()) else {
        return Err(Error::Usage(
            "the INPUT chain's rules cannot be read here (iptables -S INPUT, ip6tables -S INPUT): moi's firewall does not own INPUT, and nothing was changed".to_string(),
        ));
    };
    let archive = state.archive();
    let mut back =
        vec![Action::ConfigRemove { section: "firewall".into(), key: "chains".into(), item: format!("\"{CHAIN}\"") }];
    let mut kept = 0;
    // what moi itself is about to write, as it is now: put back at once if the apply does not stand
    let as_it_is = |file: &Path| {
        let mode = host.metadata(file).map(|m| m.mode & 0o7777).unwrap_or(0o600);
        (file.to_path_buf(), host.read_to_string(file).ok(), mode)
    };
    let mut earlier = vec![as_it_is(&paths.config)];
    for (family, lines) in &families {
        let file = Path::new(family.rules_file(config));
        let before = host.read_to_string(file).unwrap_or_default();
        earlier.push(as_it_is(file));
        back.push(crate::undo::copied(host.as_ref(), &archive, file));
        let mut text: Vec<String> =
            before.lines().filter(|line| line.split_whitespace().nth(1) != Some(CHAIN)).map(str::to_string).collect();
        text.push("# INPUT, as this server had it when moi's firewall took the chain (moi doctor)".to_string());
        text.extend(lines.iter().cloned());
        kept += lines.len();
        let mode = host.metadata(file).map(|m| m.mode & 0o7777).unwrap_or(0o600);
        host.write(file, (text.join("\n") + "\n").as_bytes(), mode)
            .map_err(|e| Error::host(format!("cannot write the firewall rules {}", file.display()), e))?;
    }
    let way_back = Action::all(back);
    let put_back = |why: Error| {
        for (file, text, mode) in &earlier {
            let _ = match text {
                Some(text) => host.write(file, text.as_bytes(), *mode),
                None => host.remove_file(file),
            };
        }
        Error::Usage(format!(
            "{why}\nmoi's firewall does not own INPUT, as before: the rules files and firewall.chains are as they were"
        ))
    };
    if let Err(e) = crate::init::edit::apply(host.as_ref(), paths, |text| {
        crate::init::edit::append(text, "firewall", "chains", &format!("\"{CHAIN}\""))
    }) {
        return Err(put_back(e));
    }
    let taken = match crate::config::load(host.as_ref(), paths) {
        Ok(loaded) => loaded.config,
        Err(e) => return Err(put_back(e)),
    };
    let db = state.open_db(host.as_ref())?;
    let guarded = match super::apply_guarded(host, &taken, state, &db) {
        Ok(guarded) => guarded,
        Err(e) => return Err(put_back(e)),
    };
    crate::talk::changed(
        host.as_ref(),
        Change::new(
            Place::Server,
            format!("the INPUT chain, in firewall.chains in {}", paths.config.display()),
            "you said yes: a port to this server is a rule in INPUT",
        )
        .before(format!("not moi's: firewall.chains = {:?}", config.firewall.chains))
        .after(format!(
            "moi's, with the {kept} rules it had, as they were, in {} and {} (the rules in force before are in {})",
            config.firewall.rules_v4,
            config.firewall.rules_v6,
            super::saved_in(&guarded.saved)
        ))
        .undo(crate::undo::command(way_back.clone())),
    );
    Ok(taken)
}
