//! What each command is to a session that uses moi through its connector: one table, read by the
//! connector to decide what a grant may run and what waits for the user.
//!
//! Spec: ARCHITECTURE.md § The connector (Tiers).
//!
//! The table names every command of the command line by its path (`route remove`). `tests/suite/mcp.rs`
//! walks clap's tree and fails on a command that has no row, and on a row that names no command.

use std::fmt;

/// What a command is to a session.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tier {
    /// Changes nothing: a `read` grant runs it.
    Read,
    /// Changes only what moi keeps and cleans up itself: a `write` grant runs it at once.
    Write,
    /// A `write` grant may ask for it, and it waits for the user's approval (or a write window).
    Waits(Why),
    /// Not offered to a session at all.
    NotATool(&'static str),
}

/// Why a command waits for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Why {
    /// It removes something.
    Removal,
    /// Data goes for good, or is no longer copied.
    Data,
    /// It reaches root: the user approves it every time, also inside a write window.
    Root,
    /// It can let the internet in, or lock the user out.
    Firewall,
    /// A secret is typed on the approval page.
    Secret,
    /// It sends something out where others can open it.
    SendsOut,
    /// It changes who may come in.
    Access,
    /// It takes back a change: it can let in again what the user shut out.
    TakesBack,
    /// It holds an answer about what is the user's: moi's rule is that only the user gives it, so a
    /// write window, like `--yes`, does not.
    Answer,
}

impl Why {
    /// The words of the approval page: "It waits because …".
    #[must_use]
    pub fn because(self) -> &'static str {
        match self {
            Why::Removal => "it removes something",
            Why::Data => "data goes for good, or is no longer copied",
            Why::Root => "it reaches root",
            Why::Firewall => "it can let the internet in, or lock you out",
            Why::Secret => "a secret is typed on your page",
            Why::SendsOut => "it sends something out that others can open",
            Why::Access => "it changes who may come in",
            Why::TakesBack => "it takes back a change",
            Why::Answer => "it holds an answer that is yours to give",
        }
    }

    /// Whether a write window lets it through without asking. Root, secrets, data gone for good, an
    /// undo and an answer that is the user's always ask.
    #[must_use]
    pub fn window_lets_through(self) -> bool {
        !matches!(self, Why::Root | Why::Secret | Why::Data | Why::TakesBack | Why::Answer)
    }

    /// The short name used in `--json` and the tables.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Why::Removal => "removal",
            Why::Data => "data",
            Why::Root => "root",
            Why::Firewall => "firewall",
            Why::Secret => "secret",
            Why::SendsOut => "sends-out",
            Why::Access => "access",
            Why::TakesBack => "takes-back",
            Why::Answer => "answer",
        }
    }
}

impl fmt::Display for Tier {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Tier::Read => f.write_str("read"),
            Tier::Write => f.write_str("write"),
            Tier::Waits(why) => write!(f, "waits ({})", why.key()),
            Tier::NotATool(_) => f.write_str("not a tool"),
        }
    }
}

/// One row: the command's path, its tier, and a note for the people who read the table.
#[derive(Debug, Clone, Copy)]
pub struct Row {
    pub path: &'static str,
    pub tier: Tier,
    pub note: &'static str,
}

const fn row(path: &'static str, tier: Tier, note: &'static str) -> Row {
    Row { path, tier, note }
}

use Tier::{NotATool, Read, Waits, Write};
use Why::{Access, Answer, Data, Firewall, Removal, Root, Secret, SendsOut, TakesBack};

/// Every command, by its path.
pub const TABLE: &[Row] = &[
    row("init", Write, "waits when it asks a question or gets a flag that answers one; secrets on your page"),
    row("snapshot", Write, ""),
    row("log", Read, ""),
    row("archive", Read, "the list; emptying it waits"),
    row("archive clean", Waits(Data), "data gone for good"),
    row("undo", Waits(TakesBack), "with no code it lists"),
    row("diff", Read, ""),
    row("context", Write, "rewrites CONTEXT.md"),
    row("context share", Waits(SendsOut), "a link others can open; --list only reads"),
    row("notes", NotATool("opens your editor"), ""),
    row("audit", Read, ""),
    row("clean", Waits(Removal), "removes what is left over after a yes"),
    row("keep", Write, ""),
    row("data", Read, "the list"),
    row("data fungible", Waits(Data), "what is under the path leaves the backup"),
    row("data keep", Write, ""),
    row("data forget", Waits(Data), "a path leaves the backup"),
    row("check", Read, "runs checks and sends their results to Kuma, as the daemon does"),
    row("monitors", Read, ""),
    row("monitors sync", Write, "waits when it asks: about monitors moi didn't make"),
    row("monitors list", Read, ""),
    row("monitors test", Write, ""),
    row("monitors mute", Write, ""),
    row("monitors unmute", Write, ""),
    row("monitors pause", Write, ""),
    row("monitors resume", Write, ""),
    row("monitors manual", Write, ""),
    row("monitors managed", Write, ""),
    row("monitors rename", Write, ""),
    row("backup", Write, ""),
    row("updates", Read, "the list"),
    row("updates watch", Write, ""),
    row("updates unwatch", Write, ""),
    row("updates now", Write, ""),
    row("updates bump", Write, ""),
    row("push", Write, "the encrypted bundle, to your own off-site"),
    row("pull", Waits(Root), "a bundle puts back units, scripts and /etc"),
    row("restore", Waits(Root), "a bundle puts back units, scripts and /etc"),
    row("verify", Read, ""),
    row("boot", Read, "the list"),
    row("boot add", Write, "the boot list only, nothing stops"),
    row("boot remove", Write, "the boot list only, nothing stops"),
    row("recovery-card", NotATool("it prints what rebuilds the server"), ""),
    row("firewall", Read, ""),
    row("firewall apply", Waits(Firewall), "can lock you out"),
    row("firewall diff", Read, ""),
    row("firewall restore", Waits(Firewall), "can lock you out"),
    row("firewall status", Read, ""),
    row("firewall open", Waits(Firewall), "lets the internet in"),
    row("firewall close", Write, "only ports `open` opened"),
    row("config", Read, ""),
    row("config check", Read, "secrets masked"),
    row("config path", Read, ""),
    row("secret", Read, ""),
    row("secret set", Waits(Secret), "typed on your page, never in the chat"),
    row("secret list", Read, "names and where they're used, never values"),
    row("secret show", NotATool("in the app after your passkey, or at the terminal"), ""),
    row("secret unset", Waits(Secret), "a secret removed"),
    row("status", Read, ""),
    row("doctor", Read, "--fix is write"),
    row("daemon", NotATool("run by systemd"), ""),
    row("uninstall", NotATool("it removes the connector itself"), ""),
    row("ssh", Read, ""),
    row("ssh up", Waits(Access), "a way in to this server from outside"),
    row("ssh status", Read, ""),
    row("ssh connect", Read, ""),
    row("ssh authorize", Waits(Root), "the key it adds can log in"),
    row("ssh confirm", Write, ""),
    row("ssh down", Waits(Removal), ""),
    row("cloudflare", Read, ""),
    row("cloudflare status", Read, ""),
    row("cloudflare r2", Write, ""),
    row("route", Read, ""),
    row("route add", Write, ""),
    row("route list", Read, ""),
    row("route edit", Write, ""),
    row("route remove", Waits(Removal), ""),
    row("route test", Read, "follows a name and changes nothing"),
    row("route proxy", Read, ""),
    row("route proxy install", Write, ""),
    row("route proxy remove", Waits(Removal), ""),
    row("certificate", Read, ""),
    row("certificate status", Read, ""),
    row("certificate renew", Write, ""),
    row("certificate dns", NotATool("run by the ACME client during a renewal"), ""),
    row("devbox", Read, ""),
    row("devbox up", Write, "--dotfiles and the server's own shell wait: they reach root"),
    row("devbox down", Waits(Removal), ""),
    row("devbox update", Write, ""),
    row("devbox status", Read, ""),
    row("devbox sleep", Write, ""),
    row("devbox wake", Write, ""),
    row("devbox doctor", Read, ""),
    row("devbox pair", Waits(Access), "a device comes in"),
    row("devbox ssh", Read, ""),
    row("devbox ssh keys", Read, "the list"),
    row("devbox ssh keys add", Waits(Access), "a key comes in"),
    row("devbox ssh keys pair", Waits(Access), "a key comes in"),
    row("devbox ssh keys remove", Waits(Access), "a key goes"),
    row("devbox ssh connect", Read, ""),
    row("devbox ssh status", Read, ""),
    row("devbox ssh unban", Waits(Access), "a ban lifted"),
    row("devbox ntfy", Read, ""),
    row("devbox ntfy show", Read, ""),
    row("devbox ntfy test", Write, ""),
    row("devbox ntfy rotate", Write, ""),
    row("devbox archive", Read, "the list"),
    row("devbox archive clean", Waits(Data), "data gone for good"),
    row("devbox log", Read, ""),
    row("devbox password", Waits(Access), "how the devbox wakes"),
    row("completions", NotATool("for your shell"), ""),
    row("man", NotATool("for your shell"), ""),
    row("screen", Read, "moi's screen"),
    row("mcp", Read, ""),
    row("mcp commands", Read, "this table"),
    row("mcp grants", Read, "who holds which grant"),
    row("mcp revoke", Waits(Access), "any grant can be named"),
    row("mcp passkey", NotATool("at the terminal only: a one-time link to add a passkey"), ""),
    row("mcp pin", NotATool("at the terminal only: the PIN is typed there"), ""),
    row("app", Read, ""),
    row("app devices", Read, "the devices that ring"),
    row("app devices test", Write, ""),
    row("app devices remove", Waits(Access), "a device goes out"),
    row("app demo", Waits(Access), "one path of the app opens to everybody"),
    row("app serve", NotATool("run by systemd as moi-app"), ""),
    row("terminal", NotATool("run by systemd as the server's user"), ""),
    row("terminal serve", NotATool("run by systemd as the server's user"), ""),
    row("apps", Read, "every app: state, last day, version"),
    row("apps restart", Write, ""),
    row("apps start", Write, ""),
    row("apps stop", Write, "it stays off until it is started"),
    row("metrics", Read, "the numbers behind the graphs"),
    row("adguard", Read, ""),
    row("adguard status", Read, ""),
];

/// Flags never offered over the connector, whatever the command: they name a file on the server that
/// moi would read as root, or a program to install. A secret is typed on the approval page instead.
fn refused_flag(flag: &str) -> Option<&'static str> {
    if flag.ends_with("-file") {
        return Some("a file on the server: a secret is typed on your approval page instead");
    }
    match flag {
        "--binaries" => Some("installs programs from a directory on the server"),
        "--state" | "--inner" | "--rollback" => Some("moi's own, for what it starts itself"),
        "--ssh-keys" | "--github-token-from" | "--keys-from" => Some("reads credentials on the server"),
        "--show-secrets" => Some("a session is never shown a secret"),
        "--config" | "--secrets" => Some("moi's own configuration is the one used"),
        "--help" | "--version" => Some("`moi_commands` tells what each command takes"),
        _ => None,
    }
}

/// Why a flag of the command at `path` makes it wait for the user, whatever its row says: with the
/// value it was given, empty when it takes none. What the terminal would ask with another default waits
/// as its answer does (`plan::answered`): a flag is no way round it.
fn waiting_flag(path: &str, flag: &str, value: &str) -> Option<Why> {
    let route = matches!(path, "route add" | "route edit");
    match flag {
        "--dotfiles" | "--host-shell" | "--host-shell-key" | "--host-user" | "--release" | "--image" => Some(Root),
        // a yes to history gone for good, which its question asks with no as its default
        "--beszel-remove" => Some(Data),
        "--ntfy-url" | "--ntfy-topic" | "--kuma-updates-url" => Some(SendsOut),
        // where what moi sends goes, the approvals' links with it
        "--email-provider" | "--email-user" | "--email-from" | "--email-to" | "--smtp-host" | "--smtp-port" => {
            Some(SendsOut)
        }
        "--router-port" => Some(Firewall),
        "--metrics-key" => Some(Access),
        "--who" if route && value != "me" => Some(Access),
        "--email" if route => Some(Access),
        // each opens a path to everybody
        "--public" | "--health" if route && value != "none" => Some(Access),
        // a path the name refused may open with it
        "--block" | "--only" if route && (path == "route edit" || value == "none") => Some(Access),
        // another port of the app than the one the user opened
        "--port" if path == "route edit" => Some(Access),
        "--status-name" => Some(Access),
        "--alerts" | "--notification" => Some(SendsOut),
        // each flag of `init` is the answer to one of its questions about the server
        _ if path == "init" && !matches!(flag, "--yes" | "--verbose" | "--no-start") => Some(Answer),
        "--video" if route && value != "home" => Some(Answer),
        _ => None,
    }
}

/// What a waiting command line asks of the user, as the title of its page and its push say it:
/// "Remove the name photos", to end in a question mark or to follow "wants to".
#[must_use]
pub fn asks(words: &[String]) -> String {
    let said = |words: &[String]| format!("Run moi {}", words.join(" "));
    let Ok((row, _)) = classify(words) else { return said(words) };
    let of = argument(words);
    let about = |start: &str, end: &str| of.as_ref().map_or_else(|| said(words), |of| format!("{start}{of}{end}"));
    // the devbox, or the server's own shell, which some of devbox's commands reach too
    let reach = flag(words, "--to").or_else(|| flag(words, "--from")).map(devbox_core::setup::pair::Reach::parse);
    let place = match reach {
        Some(Ok(devbox_core::setup::pair::Reach::Devbox)) => "the devbox",
        Some(Ok(devbox_core::setup::pair::Reach::Server)) => "the server itself",
        _ if words.iter().any(|w| w == "--host") => "the server itself",
        // both, or what the command asks: then as far as it can reach
        _ if matches!(row.path, "devbox pair" | "devbox ssh keys pair" | "devbox ssh keys remove") => {
            "the devbox and the server itself"
        }
        _ => "the devbox",
    };
    match row.path {
        "archive clean" => "Empty moi's archive".into(),
        "context share" => "Share what moi knows of this server".into(),
        "clean" => "Clean up what is left over".into(),
        "data fungible" => about("Never back up ", ""),
        "data forget" => about("Stop backing up ", ""),
        "pull" => "Put back what a bundle holds".into(),
        "restore" => "Rebuild this server from a bundle".into(),
        "firewall apply" => "Turn on moi's firewall rules".into(),
        "firewall restore" => "Put the firewall's old rules back".into(),
        "firewall open" => about("Open port ", " in the firewall"),
        "secret set" => about("Save a new secret, ", ""),
        "secret unset" => about("Remove the secret ", ""),
        "ssh authorize" => "Let a new key log in to the server".into(),
        "ssh up" => "Open SSH from outside".into(),
        "ssh down" => "Take down SSH from outside".into(),
        "route remove" => about("Remove the name ", ""),
        "route proxy remove" => "Remove the proxy of the names".into(),
        "devbox down" => "Take down the devbox".into(),
        "devbox pair" => format!("Let a new device into {place}"),
        "devbox ssh keys add" | "devbox ssh keys pair" => format!("Let a new key into {place}"),
        "devbox ssh keys remove" => about("Remove the key ", &format!(" from {place}")),
        "devbox ssh unban" => about("Let ", " try the devbox again"),
        "devbox archive clean" => "Empty the devbox's archive".into(),
        "undo" => "Take back one of moi's changes".into(),
        "mcp revoke" => "End a grant of moi's".into(),
        "app devices remove" => "Stop a device from ringing".into(),
        "app demo" => "Turn the app's demo on or off".into(),
        "devbox password" => "Change the devbox's password".into(),
        _ => said(words),
    }
}

/// The value of a flag, as `--to server` or `--to=server`.
fn flag<'a>(words: &'a [String], name: &str) -> Option<&'a str> {
    words.iter().enumerate().find_map(|(i, w)| {
        let rest = w.strip_prefix(name)?;
        if rest.is_empty() { words.get(i + 1).map(String::as_str) } else { rest.strip_prefix('=') }
    })
}

/// What a command line names: its first argument that is no flag's value, as the command line itself is
/// read.
fn argument(words: &[String]) -> Option<String> {
    let mut cmd = <crate::cli::Cli as clap::CommandFactory>::command();
    let argv = std::iter::once("moi").chain(words.iter().map(String::as_str));
    let mut found = cmd.try_get_matches_from_mut(argv).ok()?;
    while let Some((name, inner)) = found.remove_subcommand() {
        cmd = cmd.find_subcommand(&name)?.clone();
        found = inner;
    }
    let first = cmd.get_positionals().next()?.get_id().as_str().to_string();
    found.get_raw(&first)?.next().map(|v| v.to_string_lossy().into_owned())
}

/// The row of a path. `None` when the table has none.
#[must_use]
pub fn row_of(path: &str) -> Option<&'static Row> {
    TABLE.iter().find(|r| r.path == path)
}

/// The commands a command line comes to, as it is read when it runs, and whether it was given the
/// `--dry-run` they take: `None` when it is not a command line.
fn path_of(words: &[String]) -> Option<(String, bool)> {
    let mut cmd = <crate::cli::Cli as clap::CommandFactory>::command();
    let mut found =
        cmd.try_get_matches_from_mut(std::iter::once("moi").chain(words.iter().map(String::as_str))).ok()?;
    let mut path = Vec::new();
    while let Some((name, inner)) = found.remove_subcommand() {
        cmd = cmd.find_subcommand(&name)?.clone();
        path.push(name);
        found = inner;
    }
    let dry = cmd.get_arguments().find(|a| a.get_long() == Some("dry-run"));
    let dry = dry.is_some_and(|a| found.try_get_one::<bool>(a.get_id().as_str()).ok().flatten() == Some(&true));
    Some((path.join(" "), dry))
}

/// The row of the longest run of words the table knows, flags aside.
fn walked(words: &[String]) -> Option<&'static Row> {
    let mut path = String::new();
    let mut found = None;
    for word in words.iter().filter(|w| !w.starts_with('-')) {
        let candidate = if path.is_empty() { word.clone() } else { format!("{path} {word}") };
        let Some(row) = row_of(&candidate) else { break };
        found = Some(row);
        path = candidate;
    }
    found
}

/// What a command line (the words after `moi`, without global flags) is to a session.
///
/// The path is the one the command line itself comes to, wherever its flags stand (`data --json forget
/// x` is `data forget`); its flags can make it wait, read only, or refuse it.
///
/// # Errors
/// The words of the refusal when the command line is not offered: an unknown command, a command that is
/// not a tool, or a flag that is refused.
pub fn classify(words: &[String]) -> Result<(&'static Row, Tier), String> {
    let (found, dry) = match path_of(words) {
        Some((path, dry)) => (row_of(&path), dry),
        // it does not read as a command line, so it cannot run either: its words say what it was to be
        None => (walked(words), false),
    };
    let row = found.ok_or_else(|| {
        let first = words.first().map_or("", String::as_str);
        format!("`{first}` is not a moi command: `moi_commands` lists what this grant may run")
    })?;
    if let NotATool(why) = row.tier {
        return Err(format!("`moi {}` is not offered here: {why}", row.path));
    }
    let flags: Vec<&str> =
        words.iter().filter(|w| w.starts_with("--")).map(|w| w.split('=').next().unwrap_or(w)).collect();
    // it prints the one-time link that makes a passkey, as `mcp passkey` does
    if row.path == "init" && words.iter().flat_map(|w| w.split(',')).any(|w| w.trim().eq_ignore_ascii_case("mcp")) {
        return Err(
            "`moi init mcp` is not offered here: at the terminal only, it prints a link that adds a passkey".into()
        );
    }
    if words.iter().any(|w| w == "-h") {
        return Err("`-h` is not offered here: `moi_commands` tells what each command takes".into());
    }
    // after it a flag is only a word: `updates watch x -- --dry-run` would read as one that changes nothing
    if words.iter().any(|w| w == "--") {
        return Err("`--` is not offered here: write each name as it is".into());
    }
    for flag in &flags {
        if let Some(why) = refused_flag(flag) {
            return Err(format!("`{flag}` is not offered here: {why}"));
        }
    }
    let mut tier = row.tier;
    // the drill makes and starts containers, whatever else is asked for
    let dry = dry && !flags.contains(&"--drill");
    match (row.path, tier) {
        ("doctor" | "devbox doctor", _) if flags.contains(&"--fix") => tier = Write,
        // the list of what can be undone
        ("undo", _) if words.iter().filter(|w| !w.starts_with('-')).count() == 1 => tier = Read,
        ("audit", _) if flags.contains(&"--forget") => tier = Waits(Data),
        ("check", _) if flags.contains(&"--ack") => tier = Write,
        ("context share", _) if flags.contains(&"--list") => tier = Read,
        ("context share", _) if flags.contains(&"--revoke") => tier = Write,
        (_, Write | Waits(_)) if dry => tier = Read,
        _ => {}
    }
    if !dry {
        for (n, word) in words.iter().enumerate().filter(|(_, w)| w.starts_with("--")) {
            let next = words.get(n + 1).map_or("", String::as_str);
            let (flag, value) = word.split_once('=').unwrap_or((word, next));
            // a reason that no window lets through stays the reason
            if let Some(why) = waiting_flag(row.path, flag, value)
                && !matches!(tier, Waits(now) if !now.window_lets_through())
            {
                tier = Waits(why);
            }
        }
    }
    Ok((row, tier))
}
