//! The host firewall: moi owns exactly the chains named in `firewall.chains` and fills them from the
//! rules files — nothing else in the kernel's tables is touched (ARCHITECTURE.md § Daemon (Firewall)).
//!
//! A chain is replaced in one `iptables-restore --noflush` transaction: the generated input flushes
//! the owned chains and adds their rules, so there is no moment with half a rule set, and Docker's own
//! chains and every other table stay as they are.
//!
//! Where firewalld or ufw runs, that firewall is in charge and moi applies none of this: [`ports`] is
//! what moi asks of whichever firewall there is.

pub mod file;
mod firewalld;
pub mod input;
pub mod ports;
pub mod ufw;

use std::path::Path;
use std::time::Duration;

use serde::Serialize;
use sha2::{Digest, Sha256};

use crate::config::Config;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::state::StateDir;
use crate::state::db::Db;

/// Chains the kernel has from the start; every other owned chain is created if missing.
const BUILTIN: [&str; 3] = ["INPUT", "FORWARD", "OUTPUT"];
const TOOL_TIMEOUT: Duration = Duration::from_secs(30);
/// Saved rule sets kept for rolling back.
const KEEP_SAVED: usize = 10;

/// IPv4 or IPv6: its tools and its rules file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Family {
    V4,
    V6,
}

impl Family {
    pub const ALL: [Family; 2] = [Family::V4, Family::V6];

    pub fn name(self) -> &'static str {
        match self {
            Family::V4 => "v4",
            Family::V6 => "v6",
        }
    }

    fn tool(self) -> &'static str {
        match self {
            Family::V4 => "iptables",
            Family::V6 => "ip6tables",
        }
    }

    fn rules_file(self, config: &Config) -> &str {
        match self {
            Family::V4 => &config.firewall.rules_v4,
            Family::V6 => &config.firewall.rules_v6,
        }
    }
}

/// Whether a chain exists without Docker having to create it.
/// A target that ends a rule's work here, not a jump into another chain.
pub fn standard_target(jump: &str) -> bool {
    matches!(
        jump,
        "" | "ACCEPT" | "DROP" | "REJECT" | "RETURN" | "LOG" | "NFLOG" | "MARK" | "CONNMARK" | "TCPMSS" | "CT"
    )
}

/// The live rules of these chains that jump into a chain of another tool (fail2ban's `f2b-…`,
/// CrowdSec's, anyone's but moi's and Docker's): kept in front when moi replaces the chain, because
/// that tool added them and will not add them again until it restarts.
pub fn others_jumps(host: &dyn Host, family: Family, chains: &[String]) -> Vec<String> {
    let mut out = Vec::new();
    for chain in chains {
        let Ok(listed) = host.run(&Cmd::new(family.tool()).args(["-S", chain.as_str()]).timeout(TOOL_TIMEOUT)) else {
            continue;
        };
        if listed.status != 0 {
            continue;
        }
        for line in listed.stdout_str().lines() {
            let words: Vec<&str> = line.split_whitespace().collect();
            let jump =
                words.iter().position(|w| *w == "-j").and_then(|i| words.get(i + 1)).copied().unwrap_or_default();
            if words.first() == Some(&"-A")
                && !standard_target(jump)
                && !jump.starts_with("DOCKER")
                && !chains.iter().any(|c| c == jump)
            {
                out.push(line.to_string());
            }
        }
    }
    out
}

pub fn builtin(chain: &str) -> bool {
    BUILTIN.contains(&chain)
}

fn usage(message: String) -> Error {
    Error::Usage(message)
}

/// The rules of a family's file, checked: every line must fill one of the owned chains.
pub fn rules(host: &dyn Host, config: &Config, family: Family) -> Result<Vec<String>, Error> {
    let file = family.rules_file(config);
    let text = host
        .read_to_string(Path::new(file))
        .map_err(|e| Error::host(format!("cannot read the firewall rules {file}"), e))?;
    let mut out = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let mut words = line.split_whitespace();
        let (action, chain) = (words.next().unwrap_or_default(), words.next().unwrap_or_default());
        if !matches!(action, "-A" | "-I" | "-P") {
            return Err(usage(format!(
                "{file}:{}: only -A, -I and -P lines belong in a rules file, found `{line}`",
                n + 1
            )));
        }
        if !config.firewall.chains.iter().any(|owned| owned == chain) {
            return Err(usage(format!(
                "{file}:{}: chain {chain} is not one moi manages (firewall.chains = {:?})",
                n + 1,
                config.firewall.chains
            )));
        }
        if action == "-P" && !builtin(chain) {
            return Err(usage(format!("{file}:{}: only built-in chains have a policy", n + 1)));
        }
        out.push(line.to_string());
    }
    Ok(out)
}

/// What `iptables-restore --noflush` gets: flush these chains, then fill them — one transaction.
pub fn restore_input(chains: &[String], rules: &[String]) -> String {
    let mut out = String::from("*filter\n");
    // declaring a chain creates it if it is missing (and empties it); built-in ones are flushed below
    for chain in chains.iter().filter(|c| !builtin(c)) {
        out.push_str(&format!(":{chain} - [0:0]\n"));
    }
    for chain in chains.iter().filter(|c| builtin(c)) {
        out.push_str(&format!("-F {chain}\n"));
    }
    for rule in rules.iter().filter(|rule| chains.iter().any(|c| rule.split_whitespace().nth(1) == Some(c.as_str()))) {
        out.push_str(rule);
        out.push('\n');
    }
    out.push_str("COMMIT\n");
    out
}

/// The owned chains as the kernel has them now (`iptables -S <chain>`); a chain that does not exist
/// contributes nothing. `None` when the tool is not installed.
pub fn live(host: &dyn Host, config: &Config, family: Family) -> Option<String> {
    let mut out = String::new();
    for chain in &config.firewall.chains {
        match host.run(&Cmd::new(family.tool()).args(["-S", chain.as_str()]).timeout(TOOL_TIMEOUT)) {
            Ok(listed) if listed.status == 0 => out.push_str(&listed.stdout_str()),
            Ok(_) => {}
            Err(_) => return None,
        }
    }
    Some(out)
}

fn setting(db: &Db, key: &str) -> Option<String> {
    db.conn().query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).ok()
}

fn set(db: &Db, key: &str, value: &str) -> Result<(), Error> {
    db.conn()
        .execute(
            "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
            (key, value),
        )
        .map(|_| ())
        .map_err(|e| Error::Db(e.to_string()))
}

fn digest(rules: &[String]) -> String {
    Sha256::digest(rules.join("\n").as_bytes()).iter().map(|b| format!("{b:02x}")).collect()
}

/// Where a saving of a family's rules is kept.
fn save_path(state: &StateDir, saving: &str, family: Family) -> std::path::PathBuf {
    state.archive().join("firewall").join(format!("{saving}.{}.rules", family.name()))
}

/// Save a family's whole rule set (every table) before it is changed; returns where.
pub fn save(host: &dyn Host, state: &StateDir, family: Family) -> Result<String, Error> {
    let saved = host
        .run(&Cmd::new(format!("{}-save", family.tool())).timeout(TOOL_TIMEOUT))
        .map_err(|e| Error::host(format!("cannot run {}-save", family.tool()), e))?;
    if saved.status != 0 {
        return Err(usage(format!("{}-save failed: {}", family.tool(), saved.stderr_str().trim())));
    }
    let dir = state.archive().join("firewall");
    host.create_dir_all(&dir, 0o700).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
    let stamp = host::format_rfc3339(host.now()).replace(':', "");
    let path = save_path(state, &stamp, family);
    host.write(&path, &saved.stdout, 0o600).map_err(|e| Error::host(format!("cannot write {}", path.display()), e))?;
    // older saves go; the newest few stay
    let suffix = format!(".{}.rules", family.name());
    let mut saves: Vec<String> =
        host.read_dir(&dir).unwrap_or_default().into_iter().filter(|name| name.ends_with(&suffix)).collect();
    saves.sort();
    for old in saves.iter().rev().skip(KEEP_SAVED) {
        let _ = host.remove_file(&dir.join(old));
    }
    Ok(path.to_string_lossy().into_owned())
}

/// Put a saved rule set back (every table, as it was).
pub fn restore(host: &dyn Host, family: Family, saved: &str) -> Result<(), Error> {
    let tool = format!("{}-restore", family.tool());
    let out = host
        .run(&Cmd::new(&tool).arg(saved).timeout(TOOL_TIMEOUT))
        .map_err(|e| Error::host(format!("cannot run {tool}"), e))?;
    if out.status == 0 { Ok(()) } else { Err(usage(format!("{tool} {saved} failed: {}", out.stderr_str().trim()))) }
}

/// What applying did for one family.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Applied {
    pub family: Family,
    pub chains: Vec<String>,
    pub rules: usize,
}

/// Replace these owned chains of a family with the rules from its file.
pub fn apply(host: &dyn Host, config: &Config, db: &Db, family: Family, chains: &[String]) -> Result<Applied, Error> {
    let rules = rules(host, config, family)?;
    // another tool's jumps first, as that tool put them (`-I … 1`), then moi's rules
    let mut with_theirs = others_jumps(host, family, chains);
    with_theirs.retain(|jump| !rules.contains(jump));
    with_theirs.extend(rules.iter().cloned());
    let input = restore_input(chains, &with_theirs);
    let tool = format!("{}-restore", family.tool());
    let out = host
        .run(&Cmd::new(&tool).arg("--noflush").stdin(input.into_bytes()).timeout(TOOL_TIMEOUT))
        .map_err(|e| Error::host(format!("cannot run {tool} (is iptables installed?)"), e))?;
    if out.status != 0 {
        // the transaction failed as a whole: nothing was changed
        return Err(usage(format!(
            "{tool} refused the rules in {} (nothing was changed): {}",
            family.rules_file(config),
            out.stderr_str().trim()
        )));
    }
    // remember what was applied and what the kernel made of it, to notice later when either changes
    set(db, &format!("firewall.{}.file", family.name()), &digest(&rules))?;
    if chains.len() == config.firewall.chains.len() {
        set(db, &format!("firewall.{}.live", family.name()), &live(host, config, family).unwrap_or_default())?;
    }
    let applied =
        rules.iter().filter(|rule| chains.iter().any(|c| rule.split_whitespace().nth(1) == Some(c.as_str()))).count();
    Ok(Applied { family, chains: chains.to_vec(), rules: applied })
}

/// How long someone applying over SSH has to say that they can still reach the machine.
pub const CONFIRM: Duration = Duration::from_secs(60);
/// The transient unit that puts the previous rules back if nobody confirms.
pub const ROLLBACK_UNIT: &str = "moi-firewall-rollback";

/// What a guarded apply did, and where the rules it replaced are.
#[derive(Debug, Clone)]
pub struct Guarded {
    pub applied: Vec<Applied>,
    pub saved: Vec<(Family, String)>,
}

/// Where the rules there were are kept: the files [`save`] wrote, as one phrase.
pub fn saved_in(saved: &[(Family, String)]) -> String {
    saved.iter().map(|(_, file)| file.as_str()).collect::<Vec<_>>().join(" and ")
}

/// The name of a saving of the rules (`2026-11-26T170000Z`): what `moi firewall restore` takes.
#[must_use]
pub fn saving(saved: &[(Family, String)]) -> String {
    saved
        .first()
        .and_then(|(_, file)| Path::new(file).file_name()?.to_str()?.split('.').next().map(str::to_string))
        .unwrap_or_default()
}

/// The command that puts the saved rules back, for every family: one moi command, not an
/// `iptables-restore …` and an `ip6tables-restore …` to type.
pub fn put_back(saved: &[(Family, String)]) -> String {
    format!("`moi firewall restore {}`", saving(saved))
}

/// The files of a saving, for each family, as [`save`] named them.
pub fn saved_files(state: &StateDir, saving: &str) -> Vec<(Family, String)> {
    Family::ALL
        .iter()
        .map(|family| {
            let file = save_path(state, saving, *family);
            (*family, file.display().to_string())
        })
        .collect()
}

/// Put back a saving of both families (`moi firewall restore`).
///
/// # Errors
///
/// When a file of it is not there, or the restore tool refuses it.
pub fn restore_saving(host: &dyn Host, state: &StateDir, saving: &str) -> Result<Vec<(Family, String)>, Error> {
    let files = saved_files(state, saving);
    for (_, file) in &files {
        if !host.exists(Path::new(file)) {
            return Err(usage(format!(
                "there is no saving {saving} of the firewall rules ({file} is not there): the change of each `moi firewall apply` in `moi log` names its saving"
            )));
        }
    }
    for (family, file) in &files {
        restore(host, *family, file)?;
    }
    Ok(files)
}

/// Whether the managed chains are in force as a saving has them, for every family: restoring it
/// would change nothing. A family whose tool is not there, or a saving that cannot be read, is not
/// taken for the same.
#[must_use]
pub fn in_force(host: &dyn Host, config: &Config, state: &StateDir, saving: &str) -> bool {
    saved_files(state, saving).iter().all(|(family, file)| is_live(host, config, *family, Path::new(file)))
}

/// The rules of the managed chains, chain by chain, each after its policy (`-P INPUT DROP`), from
/// `iptables -S` or from a saving, which holds every table: other tables have an `INPUT` of their own.
fn managed(config: &Config, text: &str) -> Vec<String> {
    let mut table = "*filter";
    let mut rules = Vec::new();
    for line in text.lines() {
        if line.starts_with('*') {
            table = line.trim();
        }
        let mut words = line.split_whitespace();
        let (chain, rule) = match words.next() {
            Some("-A") => (words.next(), line.to_string()),
            Some("-P") => (words.next(), line.trim().to_string()),
            // a saving's way to say it: `:INPUT DROP [12:3456]`
            Some(first) if first.starts_with(':') => {
                let (chain, policy) = (&first[1..], words.next().unwrap_or("-"));
                if policy == "-" {
                    continue;
                }
                (Some(chain), format!("-P {chain} {policy}"))
            }
            _ => continue,
        };
        if let Some(at) = chain.and_then(|chain| config.firewall.chains.iter().position(|c| c == chain))
            && table == "*filter"
        {
            rules.push((at, rule));
        }
    }
    // stable: within a chain the order is what the rules mean
    rules.sort_by_key(|(at, _)| *at);
    rules.into_iter().map(|(_, rule)| rule).collect()
}

/// Whether the managed chains of a family are in force as the file of a saving has them.
fn is_live(host: &dyn Host, config: &Config, family: Family, file: &Path) -> bool {
    let (saved, now) = (host.read_to_string(file).ok(), live(host, config, family));
    matches!((saved, now), (Some(saved), Some(now)) if managed(config, &saved) == managed(config, &now))
}

/// Whether the rules in force differ from the saved ones only in ports that moi's own parts let in or no
/// longer do (devbox's, say), and none that went is the port this session came in by: nobody has to look
/// whether the server is still reached.
fn only_ports_of_mois(host: &dyn Host, config: &Config, saved: &[(Family, String)]) -> bool {
    // `client port server port`
    let mine = host.env("SSH_CONNECTION").and_then(|c| c.split_whitespace().nth(3)?.parse::<u16>().ok());
    saved.iter().all(|(family, file)| {
        let (Ok(was), Some(now)) = (host.read_to_string(Path::new(file)), live(host, config, *family)) else {
            return false;
        };
        let (was, now) = (managed(config, &was), managed(config, &now));
        let others = |rules: &[String]| -> Vec<String> {
            rules.iter().filter(|r| file::port_of(r).is_none()).cloned().collect()
        };
        others(&was) == others(&now)
            && !was.iter().any(|r| !now.contains(r) && mine.is_some() && file::port_of(r) == mine)
    })
}

/// Whether what is in force is what moi had saved before an apply: `moi firewall restore` put it back, or
/// the timer did when nobody confirmed the new rules.
fn an_earlier_one_is_back(host: &dyn Host, config: &Config, family: Family) -> bool {
    let dir = StateDir::new(std::path::PathBuf::from(&config.state.dir)).archive().join("firewall");
    let suffix = format!(".{}.rules", family.name());
    let saves = host.read_dir(&dir).unwrap_or_default();
    saves.iter().filter(|name| name.ends_with(&suffix)).any(|name| is_live(host, config, family, &dir.join(name)))
}

/// The rules a diff ([`diff`]) adds or takes away, one a line (`+ rule`, `- rule`), without its headers
/// and the rules that stay: what a change of an apply says.
#[must_use]
pub fn changed_lines(diff: &str) -> String {
    diff.lines()
        .filter(|l| !l.starts_with("+++") && !l.starts_with("---"))
        .filter_map(|l| {
            l.strip_prefix('+').map(|r| format!("+ {r}")).or_else(|| l.strip_prefix('-').map(|r| format!("- {r}")))
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether this command runs for someone connected over SSH: its environment says so (`SSH_CONNECTION`,
/// kept through moi's own sudo), or one of the processes it was started from is sshd's, which also
/// holds under a sudo that dropped the environment.
pub fn over_ssh(host: &dyn Host) -> bool {
    if ["SSH_CONNECTION", "SSH_CLIENT", "SSH_TTY"].iter().any(|name| host.env(name).is_some()) {
        return true;
    }
    crate::host::lineage::of_this(host)
        .iter()
        .any(|p| matches!(p.name.as_str(), "sshd" | "sshd-session" | "sshd-auth") || p.name.starts_with("sshd:"))
}

/// The question over SSH, once the rules are in force: can the user still reach the server?
fn confirmation(config: &Config, saved: &[(Family, String)]) -> crate::talk::Question {
    crate::talk::Question::yes_no(
        "The firewall rules just applied, while you are connected over SSH",
        "Can you still reach the server, and keep the rules?",
        format!(
            "the rules there were before are put back at once. Without any answer, the timer {ROLLBACK_UNIT} puts them back after {} seconds, so a rule that cut you off undoes itself.",
            CONFIRM.as_secs() + 30
        ),
    )
    .now(format!(
        "the rules of {} and {} are in force in the chains {}. If one of them cut off your SSH connection, you cannot read this, and nobody answers.",
        config.firewall.rules_v4,
        config.firewall.rules_v6,
        config.firewall.chains.join(", ")
    ))
    .yes(format!("the rules stay, and the timer {ROLLBACK_UNIT} that would put the old ones back is stopped. Answer within {} seconds.", CONFIRM.as_secs()))
    .undo(format!("{} puts back the rules there were, saved before the apply", put_back(saved)))
}

/// Apply both families with the way back arranged first: the rules in place are saved, and over SSH —
/// where a wrong rule locks the person out, and their shell with this very process — a systemd timer
/// outside the session puts them back unless the person confirms that they can still reach the machine, or,
/// where nobody can be asked, moi sees that only ports of its own parts changed.
pub fn apply_guarded(
    host: &std::sync::Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
) -> Result<Guarded, Error> {
    // a firewall of the system's own that runs is used where it is: moi's chains stay out of its way
    let charge = ports::in_charge(host.as_ref(), Some(config));
    if charge.theirs() {
        return Err(Error::Usage(ports::left_alone(charge)));
    }
    // read both files first: a typo in one must not leave the other family applied alone
    for family in Family::ALL {
        rules(host.as_ref(), config, family)?;
    }
    let mut saved = Vec::new();
    for family in Family::ALL {
        saved.push((family, save(host.as_ref(), state, family)?));
    }
    let stop_timer = || host.run(&Cmd::new("systemctl").args(["stop", &format!("{ROLLBACK_UNIT}.timer")]));
    let remote = over_ssh(host.as_ref());
    if remote {
        let back: Vec<String> = saved
            .iter()
            .map(|(family, file)| {
                format!("{}-restore '{file}'", if *family == Family::V4 { "iptables" } else { "ip6tables" })
            })
            .collect();
        let seconds = format!("--on-active={}s", CONFIRM.as_secs() + 30);
        let unit = format!("--unit={ROLLBACK_UNIT}");
        let script = back.join("; ");
        let timer = Cmd::new("systemd-run").args([
            "--quiet",
            "--collect",
            unit.as_str(),
            seconds.as_str(),
            "/bin/sh",
            "-c",
            script.as_str(),
        ]);
        let scheduled =
            host.run(&timer).map_err(|e| Error::host("cannot schedule the automatic rollback (systemd-run)", e))?;
        if scheduled.status != 0 {
            return Err(Error::Usage(format!(
                "nothing was applied: over SSH moi applies rules only with a way back, and systemd-run could not schedule the automatic rollback ({}). Run `moi firewall apply` at the server's own console instead",
                scheduled.stderr_str().trim()
            )));
        }
    }
    let mut applied = Vec::new();
    let task = crate::ui::current()
        .task("Applying the firewall rules")
        .explain("each family (IPv4, IPv6) is replaced in one step, so there is no moment with half the rules");
    for family in Family::ALL {
        match apply(host.as_ref(), config, db, family, &config.firewall.chains) {
            Ok(done) => applied.push(done),
            Err(e) => {
                task.end(false, "refused: the rules there were are back");
                // one family must not stay applied alone: put back what was there
                for (family, file) in &saved {
                    let _ = restore(host.as_ref(), *family, file);
                }
                if remote {
                    let _ = stop_timer();
                }
                return Err(e);
            }
        }
    }
    task.end(true, "");
    if remote {
        // started by a command of moi's that goes on when this ends (`moi devbox update` starts the new
        // release, which starts this): what this says is read by that, and nobody is there to be asked
        let alone = crate::mcp::lock::started_by_the_holder() && !host.at_terminal();
        let kept = if alone {
            only_ports_of_mois(host.as_ref(), config, &saved)
        } else {
            let asked_at = host.monotonic();
            let answered = crate::talk::confirm_within(host.as_ref(), &confirmation(config, &saved), CONFIRM);
            // an answer after the timer fired comes too late: the rules there were are back already
            answered == Some(true) && host.monotonic().saturating_sub(asked_at) <= CONFIRM
        };
        if !kept {
            // not confirmed: put everything back now rather than leave it to the timer
            for (family, file) in &saved {
                restore(host.as_ref(), *family, file)?;
            }
            let _ = stop_timer();
            if alone {
                return Err(Error::Usage(
                    "not confirmed: the rules files change more than the ports of moi's own parts, and over SSH somebody has to say that the server is still reached. The firewall rules there were before are back in place, as they were. Run `moi firewall apply` first and answer it, then this again".to_string(),
                ));
            }
            return Err(Error::Usage(format!(
                "not confirmed within {} seconds: the firewall rules there were before are back in place, as they were. `moi firewall diff` shows what the rules files would change; `moi firewall apply` tries again",
                CONFIRM.as_secs()
            )));
        }
        // tried twice before the user is told: it is urgent, and stopping it loses nothing
        if !(stop_timer().is_ok_and(|o| o.status == 0) || stop_timer().is_ok_and(|o| o.status == 0)) {
            return Err(Error::Usage(format!(
                "the rules are applied, but the timer that would put the old ones back could not be stopped ({ROLLBACK_UNIT}.timer): the old rules come back when it fires, within a minute, and `moi firewall apply` then applies these again"
            )));
        }
    }
    Ok(Guarded { applied, saved })
}

/// Where a family's owned chains stand.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    /// The kernel has what moi applied, and the file has not changed since.
    InSync,
    /// moi has never applied this family.
    NeverApplied,
    /// The rules file changed since it was applied.
    Pending,
    /// Something else changed the owned chains since moi applied them.
    Drifted,
    /// The rules from before an apply are in force again: moi put them back.
    PutBack,
    /// The tool is not installed.
    Unavailable,
}

impl State {
    pub fn describe(self) -> &'static str {
        match self {
            State::InSync => "in sync",
            State::NeverApplied => "never applied by moi",
            State::Pending => {
                "the rules file changed since moi applied it: `moi firewall diff` shows how, `moi firewall apply` puts it in force"
            }
            State::Drifted => {
                "something else changed the rules in force since moi applied them: `moi firewall diff` shows how"
            }
            State::PutBack => {
                "the rules from before the last apply are in force again: they were put back, or nobody confirmed the new ones. `moi firewall diff` shows how they differ, `moi firewall apply` puts the rules file in force"
            }
            State::Unavailable => "cannot be read here (iptables is not installed)",
        }
    }
}

pub fn state(host: &dyn Host, config: &Config, db: &Db, family: Family) -> Result<State, Error> {
    let Some(now) = live(host, config, family) else { return Ok(State::Unavailable) };
    let (Some(file), Some(applied)) = (
        setting(db, &format!("firewall.{}.file", family.name())),
        setting(db, &format!("firewall.{}.live", family.name())),
    ) else {
        return Ok(State::NeverApplied);
    };
    if digest(&rules(host, config, family)?) != file {
        return Ok(State::Pending);
    }
    Ok(if now == applied {
        State::InSync
    } else if an_earlier_one_is_back(host, config, family) {
        State::PutBack
    } else {
        State::Drifted
    })
}

/// What differs, as two unified diffs: the kernel against what moi last applied (someone changed the
/// chains), and against that the rules file as it is now (to be applied).
pub fn diff(host: &dyn Host, config: &Config, db: &Db, family: Family) -> Result<String, Error> {
    let mut out = String::new();
    let now = live(host, config, family).unwrap_or_default();
    let name = family.name();
    match setting(db, &format!("firewall.{name}.live")) {
        Some(applied) => {
            if applied != now {
                out.push_str(&format!(
                    "--- {name}: applied by moi\n+++ {name}: live\n{}",
                    crate::state::diff::unified(&applied, &now, 3)
                ));
            }
            let wanted = rules(host, config, family)?;
            if Some(digest(&wanted)) != setting(db, &format!("firewall.{name}.file")) {
                out.push_str(&format!(
                    "{name}: {} changed since it was applied; `moi firewall apply` replaces the chains with:\n",
                    family.rules_file(config)
                ));
                for rule in wanted {
                    out.push_str(&format!("  {rule}\n"));
                }
            }
        }
        None => {
            // nothing to compare with yet: show both sides
            let wanted = rules(host, config, family)?.join("\n") + "\n";
            out.push_str(&format!(
                "--- {name}: live\n+++ {name}: {}\n{}",
                family.rules_file(config),
                crate::state::diff::unified(&now, &wanted, 3)
            ));
        }
    }
    Ok(out)
}
