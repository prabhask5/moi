//! The groups "app" and "mcp" of `moi init` (ARCHITECTURE.md § The app (Setting it up)): moi's app on a
//! phone and in a browser, and the connector for Claude and ChatGPT.
//!
//! Both are one service, moi-app, behind one public name. A yes to either makes its user and unit and
//! gives it the name through moi's tunnel, with Cloudflare's sign-in in front of everything but what an
//! app or a chat calls with a token of its own; "mcp" alone turns on only the pages its sessions need. Then
//! it prints the one-time link, with a code to scan, that makes the first passkey. A no is kept: it is not
//! asked again unless the group is named.

use std::path::Path;
use std::sync::Arc;

use super::groups::{Reply, Session, Standing};
use crate::config::Pages;
use crate::error::Error;
use crate::host::{Cmd, Host};
use crate::system::names::Tool;
use crate::talk::{Change, Place, Question};

/// The answer to the app's question that a flag gives.
#[derive(Debug, Clone, Default, clap::Args)]
#[group(id = "app_answers")]
pub struct Answers {
    /// The public name of moi's app and of its connector (`moi init app`); asked when left out
    #[arg(long, value_name = "NAME")]
    pub app_name: Option<String>,
}

/// What moi's app is called where names are listed.
pub const APP: &str = "moi's app";

/// The settings of `moi.db` that say the questions were answered.
pub const ASKED: &str = "app.asked";
pub const ASKED_MCP: &str = "mcp.asked";
/// moi.db: the paths moi opened last without the sign-in.
const OPENED: &str = "app.opened";
/// moi-app's unit.
pub const UNIT: &str = "moi-app.service";
/// Where its unit file is.
pub const UNIT_FILE: &str = "/etc/systemd/system/moi-app.service";

/// The shell's: the socket moi-app reaches it at, and the service systemd starts when somebody does.
pub const SHELL_SOCKET: &str = "moi-terminal.socket";
pub const SHELL_SOCKET_FILE: &str = "/etc/systemd/system/moi-terminal.socket";
pub const SHELL: &str = "moi-terminal.service";
pub const SHELL_FILE: &str = "/etc/systemd/system/moi-terminal.service";
/// The version of moi that moi-app and moi-terminal were started as last (`moi.db`).
const RUNS: &str = "app.runs";

/// What is called with a token of its own, or holds nothing of the server, and so stands in front of
/// Cloudflare's sign-in: the connector and its tokens, an app that was let in, moi's own monitor, and the
/// app's files (the same for everybody: a phone fetches the icon for its Home Screen without the sign-in).
/// Every address of the API checks for itself who asks. The pages are behind the sign-in.
#[must_use]
pub fn open_paths(app: &crate::config::App) -> String {
    let mut paths =
        String::from("/mcp /oauth/token /oauth/register /.well-known /api /health /app /manifest.webmanifest /context");
    if app.demo {
        paths.push_str(" /demo");
    }
    paths
}

/// moi-app's unit: its own user, no root, nothing of the machine it does not need.
#[must_use]
pub fn unit(binary: &str, listen: &str) -> String {
    format!(
        "[Unit]
Description=moi's app, and its connector for Claude and ChatGPT (moi-app)
After=network-online.target moi.service
Wants=moi.service

[Service]
User={user}
Group={user}
ExecStart={binary} app serve --listen {listen}
Restart=on-failure
RestartSec=2
NoNewPrivileges=yes
ProtectSystem=strict
ProtectHome=yes
PrivateTmp=yes
PrivateDevices=yes
ProtectKernelTunables=yes
ProtectKernelModules=yes
ProtectControlGroups=yes
RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX
RestrictNamespaces=yes
LockPersonality=yes
MemoryDenyWriteExecute=yes
CapabilityBoundingSet=
MemoryMax=64M

[Install]
WantedBy=multi-user.target
",
        user = crate::mcp::serve::USER
    )
}

/// The socket of the shell: only moi-app may open it.
#[must_use]
pub fn shell_socket() -> String {
    format!(
        "[Unit]
Description=The shell of moi's app: the socket moi-app reaches it at

[Socket]
ListenStream={}
SocketUser=root
SocketGroup={}
SocketMode=0660
RemoveOnStop=yes

[Install]
WantedBy=sockets.target
",
        crate::app::terminal::SOCKET,
        crate::mcp::serve::USER
    )
}

/// The shell's service, as the server's user. systemd starts it for the first page and hands it the
/// socket. `KillMode=process`: the session in tmux is the user's, and goes on when the service starts again.
#[must_use]
pub fn shell_unit(binary: &str, user: &str) -> String {
    format!(
        "[Unit]
Description=The shell of moi's app, as {user} (moi-terminal)
Requires={SHELL_SOCKET}
After={SHELL_SOCKET}

[Service]
User={user}
WorkingDirectory=~
ExecStart={binary} terminal serve
StandardInput=socket
StandardOutput=journal
StandardError=journal
KillMode=process
Restart=on-failure
RestartSec=2
"
    )
}

/// Whose shell it is: the one who runs moi, else the one it was before, else the server's only
/// person; root where there is nobody else.
#[must_use]
pub fn shell_user(host: &dyn Host) -> String {
    let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap_or_default();
    let people: Vec<&str> = passwd
        .lines()
        .filter_map(|l| {
            let f: Vec<&str> = l.split(':').collect();
            let id = f.get(2)?.parse::<u32>().ok()?;
            let shell = f.get(6)?;
            let person = (1000..60_000).contains(&id) && !shell.ends_with("nologin") && !shell.ends_with("false");
            person.then_some(f[0])
        })
        .collect();
    let known = |name: &String| name == "root" || people.contains(&name.as_str());
    let kept = || {
        let unit = host.read_to_string(Path::new(SHELL_FILE)).ok()?;
        unit.lines().find_map(|l| l.strip_prefix("User=")).map(str::to_string)
    };
    host.env("SUDO_USER")
        .filter(known)
        .or_else(|| kept().filter(known))
        .or_else(|| people.first().filter(|_| people.len() == 1).map(ToString::to_string))
        .unwrap_or_else(|| "root".into())
}

/// The units this configuration needs, each with its text.
fn units(host: &dyn Host, config: &crate::config::Config, binary: &str) -> Vec<(&'static str, String)> {
    let mut all = vec![(UNIT_FILE, unit(binary, &config.app.listen))];
    if config.app.pages == Pages::All {
        all.push((SHELL_SOCKET_FILE, shell_socket()));
        all.push((SHELL_FILE, shell_unit(binary, &shell_user(host))));
    }
    all
}

/// Write the units that are not as they should be, take away the shell's where it is off, and start what
/// is not running. What was done, file by file.
fn settle(host: &dyn Host, config: &crate::config::Config, binary: &str) -> Result<Vec<&'static str>, String> {
    let wanted = units(host, config, binary);
    let mut done = Vec::new();
    for (path, text) in &wanted {
        if host.read_to_string(Path::new(path)).ok().as_deref() != Some(text.as_str()) {
            host.write(Path::new(path), text.as_bytes(), 0o644).map_err(|e| format!("cannot write {path}: {e}"))?;
            done.push(*path);
        }
    }
    if config.app.pages != Pages::All {
        remove_shell(host);
    }
    let ctl = |args: &[&str]| {
        let out = host
            .run(&Cmd::new("systemctl").args(args.iter().copied()))
            .map_err(|e| format!("cannot run systemctl: {e}"))?;
        if out.success() {
            Ok(())
        } else {
            Err(format!("systemctl {} did not work: {}", args.join(" "), out.stderr_str().trim()))
        }
    };
    if !done.is_empty() {
        ctl(&["daemon-reload"])?;
    }
    ctl(&["enable", "--now", UNIT])?;
    if config.app.pages == Pages::All {
        ctl(&["enable", "--now", SHELL_SOCKET])?;
    }
    if !done.is_empty() {
        // what runs was started from the unit as it was; the session in the shell goes on
        ctl(&["try-restart", UNIT, SHELL])?;
    }
    Ok(done)
}

/// Stop the shell's service and take its units away; a session that runs stays its user's. What was there.
pub fn remove_shell(host: &dyn Host) -> Vec<&'static str> {
    let there: Vec<&'static str> =
        [SHELL_SOCKET_FILE, SHELL_FILE].into_iter().filter(|f| host.exists(Path::new(f))).collect();
    if !there.is_empty() {
        let _ = host.run(&Cmd::new("systemctl").args(["disable", "--now", SHELL_SOCKET]));
        let _ = host.run(&Cmd::new("systemctl").args(["stop", SHELL]));
        for file in &there {
            let _ = host.remove_file(Path::new(file));
        }
        let _ = host.run(&Cmd::new("systemctl").args(["daemon-reload"]));
    }
    for left in [crate::app::terminal::KEYS, "/var/lib/moi-terminal", "/run/moi-terminal"] {
        let _ = crate::init::remove_tree(host, Path::new(left));
    }
    there
}

/// moi starts, perhaps as another version than before: its services are as this one has them, and run
/// this one. The daemon calls it.
///
/// # Errors
/// What systemd said, or why a unit could not be written.
pub fn keep(host: &dyn Host, config: &crate::config::Config, db: &crate::state::db::Db) -> Result<(), String> {
    if !config.app.enabled || !host.exists(Path::new(UNIT_FILE)) {
        return Ok(());
    }
    let binary = crate::init::binary(host).unwrap_or("/usr/local/bin/moi").to_string();
    let now = env!("CARGO_PKG_VERSION");
    if settle(host, config, &binary)?.is_empty() && db.setting(RUNS).as_deref() != Some(now) {
        let _ = host.run(&Cmd::new("systemctl").args(["try-restart", UNIT, SHELL]));
    }
    db.set_setting(RUNS, now);
    Ok(())
}

pub fn look(s: &Session<'_>) -> Standing {
    let Ok((loaded, _, db)) = s.state() else { return Standing::default() };
    let app = &loaded.config.app;
    if app.enabled && app.pages == Pages::All {
        let name = crate::mcp::app::hostname(&loaded).unwrap_or_else(|| "server.<domain>".into());
        let rings = crate::app::devices::all(&db).iter().any(|d| d.pushed.is_some() && d.failed.is_none());
        let set = vec![format!("moi's app is at https://{name}")];
        let missing = if rings { Vec::new() } else { vec!["a device that rings: open moi's app on your phone".into()] };
        return Standing { set, missing };
    }
    if db.setting(ASKED).is_some() {
        return Standing { set: vec!["moi's app is off, as you said".into()], missing: Vec::new() };
    }
    Standing { set: Vec::new(), missing: vec!["moi's app on your phone and in your browser".into()] }
}

pub fn look_mcp(s: &Session<'_>) -> Standing {
    let Ok((loaded, _, db)) = s.state() else { return Standing::default() };
    if loaded.config.mcp.enabled && loaded.config.app.enabled {
        let name = crate::mcp::app::hostname(&loaded).unwrap_or_else(|| "server.<domain>".into());
        return Standing { set: vec![format!("moi's connector answers at https://{name}/mcp")], missing: Vec::new() };
    }
    if db.setting(ASKED_MCP).is_some() {
        return Standing { set: vec!["moi's connector is off, as you said".into()], missing: Vec::new() };
    }
    Standing { set: Vec::new(), missing: vec!["moi's connector for Claude and ChatGPT".into()] }
}

fn question(name: &str, on: bool) -> Question {
    Question::yes_no(
        "moi's app",
        "Set it up?",
        if on {
            "it is turned off, and everything is done at the terminal again; `moi init app` asks again"
        } else {
            "nothing changes: everything stays at the terminal, and `moi init app` asks again"
        },
    )
    .now(if on { format!("it is on, at https://{name}") } else { "this server is run at its terminal only".to_string() })
    .yes(format!(
        "https://{name} shows this server on your phone and in your browser, with a button for what you do often, and rings your phone when something is down. It is behind Cloudflare's sign-in and your passkey, and does nothing the terminal can't. It runs as its own user with no root"
    ))
    .undo("`moi init app` and a no turns it off again")
}

fn question_mcp(name: &str, on: bool) -> Question {
    Question::yes_no(
        "moi's connector for Claude and ChatGPT",
        "Set it up?",
        if on {
            "it is turned off, and no session can use moi; `moi init mcp` asks again"
        } else {
            "nothing changes: no session can use moi, and `moi init mcp` asks again"
        },
    )
    .now(if on {
        format!("it is on, at https://{name}/mcp")
    } else {
        "no Claude or ChatGPT session can use moi".to_string()
    })
    .yes(format!(
        "a session you allow, on https://{name}/mcp, can read this server, plan changes and make them; what is risky (removals, root, secrets, the firewall) waits for your yes on your phone, with your passkey"
    ))
    .undo("`moi init mcp` and a no turns it off again; `moi mcp revoke` ends one session's grant")
}

/// `moi init app`.
pub fn ask(s: &mut Session<'_>) -> Result<(), Error> {
    set_up(s, false)
}

/// `moi init mcp`.
pub fn ask_mcp(s: &mut Session<'_>) -> Result<(), Error> {
    set_up(s, true)
}

fn set_up(s: &mut Session<'_>, mcp: bool) -> Result<(), Error> {
    let (word, what) = if mcp { ("mcp", "moi's connector") } else { ("app", "moi's app") };
    if s.host.session() {
        s.say(&format!("{what} is set up and changed at the server's terminal only, never by a session that uses it: `moi init {word}`."));
        return Ok(());
    }
    let (loaded, _, db) = s.state()?;
    let Some((had, domain)) = crate::mcp::app::hostname(&loaded).zip(loaded.config.cloudflare.domain.clone()) else {
        s.say(&format!("{what} needs your domain at Cloudflare first: `moi init domain`."));
        s.leave_open(format!("{what}: `moi init domain`, then `moi init {word}`"));
        return Ok(());
    };
    let (app, connector) = (loaded.config.app.clone(), loaded.config.mcp.enabled);
    let on = app.enabled && if mcp { connector } else { app.pages == Pages::All };
    if on && !s.change && s.flags.app_flags.app_name.is_none() {
        return Ok(());
    }
    // the name of an app that is on is the one it has; a new one is proposed its own
    let proposed = if app.enabled || app.hostname.is_some() { had.clone() } else { format!("server.{domain}") };
    // asked with yes as its default only when the group was named: it is never set up unasked
    let question = if mcp { question_mcp(&proposed, on) } else { question(&proposed, on) };
    let Some(yes) = s.confirm(&question, s.change) else {
        s.leave_open(format!("{what}: `moi init {word}` at a terminal asks"));
        return Ok(());
    };
    db.set_setting(if mcp { ASKED_MCP } else { ASKED }, "yes");
    if !yes {
        return if on { turn_off(s, mcp, &app, connector) } else { Ok(()) };
    }
    let name = name(s, &proposed, &domain, app.enabled)?;
    let listen = app.listen.clone();
    let renamed = app.enabled && name != had;
    // the new name leads here before anything belongs to it; without it the app stays where it is
    if renamed && !route(s, &name, &listen)? {
        return Ok(());
    }
    user(s)?;
    s.set("app", "hostname", &crate::secret::quote(&name))?;
    let pages = if !mcp || (app.enabled && app.pages == Pages::All) { "all" } else { "mcp" };
    s.set("app", "enabled", "true")?;
    s.set("app", "pages", &crate::secret::quote(pages))?;
    if mcp {
        s.set("mcp", "enabled", "true")?;
    }
    s.changed(
        Change::new(
            Place::Server,
            format!("[{word}] in {}", s.paths.config.display()),
            format!("you said yes in `moi init {word}`"),
        )
        .before(match (on, renamed) {
            (true, true) => format!("on: https://{had}"),
            (true, false) => "on".to_string(),
            (false, _) => "off".to_string(),
        })
        .after(if mcp { format!("on: https://{name}/mcp") } else { format!("on: https://{name}") })
        .undo(format!("`moi init {word}` and a no turns it off")),
    );
    services(s, word)?;
    if renamed {
        left(s, &db, &had, &name)?;
    } else {
        route(s, &name, &listen)?;
    }
    let has_one = crate::app::passcode::shape(&db, crate::host::unix_seconds(s.host.now())).is_some();
    // one link in a run: making another ends the one before it
    if (!has_one || s.change) && !s.linked {
        s.linked = true;
        let link = crate::mcp::auth::link(s.host.as_ref(), &db, &name).map_err(Error::Usage)?;
        s.tell(&format!(
            "Open this link on your phone within ten minutes; it works once. It puts moi on the Home Screen, asks you for a passcode and lets the phone ring:\n\n  {link}\n"
        ));
        // as it is drawn, never wrapped: every space in it is a part of the code
        if let Some(code) = crate::qr::encode(&link) {
            s.say(&crate::qr::drawn(&code));
        }
    }
    if !mcp {
        s.tell("`moi app demo on` shows every page of it on an invented server, for anybody who has the address.");
    }
    if mcp {
        s.tell(&format!(
            "Then add moi in Claude (Settings → Connectors → Add custom connector) or ChatGPT (Settings → Apps → Create) with the address https://{name}/mcp."
        ));
    }
    Ok(())
}

/// moi-app's service, and with the whole app the shell's too; then moi itself, which opens the socket.
fn services(s: &mut Session<'_>, word: &str) -> Result<(), Error> {
    let (loaded, ..) = s.state()?;
    let all = loaded.config.app.pages == Pages::All;
    if all && !crate::system::has(s.host.as_ref(), Tool::Tmux.program()) {
        let why = "you said yes to moi's app: tmux keeps the session of its Terminal";
        if let Err(why) = crate::system::parts::install_for(s.host.as_ref(), &[Tool::Tmux], why) {
            s.say(&format!(
                "Terminal has no shell to show yet: tmux could not be installed: {why}. `moi init app` tries again"
            ));
        }
    }
    let had: Vec<&str> =
        [UNIT_FILE, SHELL_SOCKET_FILE, SHELL_FILE].into_iter().filter(|f| s.host.exists(Path::new(f))).collect();
    let binary = s.host.env("MOI_BINARY").unwrap_or_else(|| "/usr/local/bin/moi".into());
    match settle(s.host.as_ref(), &loaded.config, &binary) {
        Ok(done) => {
            let user = shell_user(s.host.as_ref());
            for file in done {
                let (why, after) = match file {
                    UNIT_FILE => (
                        "the app's front door, as its own user with no root",
                        format!("moi app serve, as {}, on {} only", crate::mcp::serve::USER, loaded.config.app.listen),
                    ),
                    SHELL_FILE => {
                        ("Terminal in the app is this server's own shell", format!("moi terminal serve, as {user}"))
                    }
                    _ => ("Terminal in the app is this server's own shell", "only moi-app may open it".to_string()),
                };
                s.changed(
                    Change::new(Place::Server, file.to_string(), why)
                        .before(if had.contains(&file) { "there, with other settings" } else { "none" })
                        .after(after)
                        .undo(format!("`moi init {word}` and a no takes it away")),
                );
            }
        }
        Err(why) => s.say(&why),
    }
    let _ = s.host.run(&Cmd::new("systemctl").args(["restart", "moi.service"]));
    Ok(())
}

/// The public name: the flag's, the one typed, or what is proposed. A word alone is a name in the domain.
fn name(s: &mut Session<'_>, proposed: &str, domain: &str, on: bool) -> Result<String, Error> {
    let typed = match s.flags.app_flags.app_name.clone() {
        Some(name) => name,
        // the app is on, and the group was not named to change it: the name is settled
        None if on && !s.change => return Ok(proposed.to_string()),
        None => {
            let question = Question::text(
                "The public name of moi's app",
                format!("Name [{proposed}]:"),
                format!("it is {proposed}"),
            )
            .now(if on { format!("it is {proposed}") } else { "none yet".to_string() })
            .yes(if on {
                format!("a name in {domain}; a word alone gets .{domain} added. With another name than now, passkeys, signed-in devices and connectors end, because they belong to {proposed}: moi prints a new link for your phone")
            } else {
                format!("a name in {domain}; a word alone gets .{domain} added. Passkeys, the Home Screen and connectors belong to this name")
            })
            .undo("`moi init app` asks for the name again");
            match s.answer(&question) {
                Reply::Said(name) => name,
                Reply::Default | Reply::Nobody => String::new(),
            }
        }
    };
    let typed = typed.trim().to_lowercase();
    if typed.is_empty() || typed == proposed {
        return Ok(proposed.to_string());
    }
    let name = if typed.contains('.') { typed } else { format!("{typed}.{domain}") };
    let label = |l: &str| {
        (1..=63).contains(&l.len())
            && l.chars().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
            && !l.starts_with('-')
            && !l.ends_with('-')
    };
    if !name.ends_with(&format!(".{domain}")) || !name.split('.').all(label) {
        return Err(Error::Usage(format!(
            "`{name}` is not a name in {domain}, so nothing was changed: use letters, digits and -, like server.{domain}"
        )));
    }
    Ok(name)
}

/// The app has another name: the old one goes, and with it what belongs to it alone. A browser gives a
/// passkey and a cookie only to the name they were made for, and a session's connector has the old address.
fn left(s: &mut Session<'_>, db: &crate::state::db::Db, had: &str, name: &str) -> Result<(), Error> {
    unroute(s, had)?;
    let store = crate::mcp::store::Store::new(db);
    let now = crate::mcp::store::now(s.host.as_ref());
    let kept = |e: Error| Error::Usage(format!("moi.db could not be changed: {e}"));
    let (passkeys, grants) = (store.passkeys().map_err(kept)?, store.grants(now).map_err(kept)?);
    for passkey in &passkeys {
        store.remove_passkey(&passkey.credential.id).map_err(kept)?;
    }
    for grant in &grants {
        store.end_grant(&grant.id, now).map_err(kept)?;
    }
    let (sessions, tokens) = (crate::app::devices::sessions(db), crate::app::devices::tokens(db));
    for session in &sessions {
        crate::app::devices::sign_out(db, &session.hash).map_err(Error::Usage)?;
    }
    for token in &tokens {
        crate::app::devices::remove_token(db, &token.id).map_err(Error::Usage)?;
    }
    let devices = sessions.len() + tokens.len();
    if !passkeys.is_empty() || !grants.is_empty() || devices > 0 {
        s.changed(
            Change::new(
                Place::Server,
                format!("what belonged to {had}"),
                format!("moi's app is at {name} now, and none of it works under another name"),
            )
            .before(format!(
                "{}, {}, {}",
                crate::init::count(passkeys.len(), "passkey", "passkeys"),
                crate::init::count(devices, "device signed in", "devices signed in"),
                crate::init::count(grants.len(), "session's grant", "sessions' grants")
            ))
            .after("gone")
            .undo("none: the link moi prints makes a new passkey, and a connector is added again with the new address"),
        );
    }
    s.tell(&format!(
        "moi's app is at {name} now, and {had} is gone. Take the old moi off your Home Screen, and in Claude or ChatGPT remove the old connector and add https://{name}/mcp."
    ));
    Ok(())
}

/// Take a public name of the app away; a failure is said, with the command that tries again.
fn unroute(s: &mut Session<'_>, name: &str) -> Result<(), Error> {
    let (loaded, state, db) = s.state()?;
    if crate::routes::Book::load(&db).entry(name).is_none() {
        return Ok(());
    }
    let cx = crate::routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let docker = crate::docker::Docker::new(Arc::clone(s.host));
    let removed = crate::routes::open(&cx, &docker, false)
        .and_then(|opened| crate::routes::public::remove(&cx, &opened, name, false).map_err(|e| e.to_string()));
    if let Err(why) = removed {
        s.say(&format!(
            "{name} still leads here: {}. `moi route remove {name}` tries again.",
            loaded.masker.mask(&why)
        ));
    }
    Ok(())
}

/// Turn the app or the connector off. The other one stays as it is; with neither, moi-app stops and
/// the public name goes.
fn turn_off(s: &mut Session<'_>, mcp: bool, app: &crate::config::App, connector: bool) -> Result<(), Error> {
    let word = if mcp { "mcp" } else { "app" };
    let other = if mcp { app.pages == Pages::All } else { connector };
    if mcp {
        s.set("mcp", "enabled", "false")?;
    } else if connector {
        s.set("app", "pages", &crate::secret::quote("mcp"))?;
        remove_shell(s.host.as_ref());
    }
    if !other {
        s.set("app", "enabled", "false")?;
        let _ = s.host.run(&Cmd::new("systemctl").args(["disable", "--now", UNIT]));
        remove_shell(s.host.as_ref());
        if let Some(name) = crate::mcp::app::hostname(&s.loaded()?) {
            unroute(s, &name)?;
        }
    }
    let _ = s.host.run(&Cmd::new("systemctl").args(["restart", "moi.service"]));
    s.changed(
        Change::new(
            Place::Server,
            format!("[{word}] in {}", s.paths.config.display()),
            format!("you said no in `moi init {word}`"),
        )
        .before("on")
        .after(match (mcp, other) {
            (true, true) => "off: no session can use moi; the app stays",
            (true, false) => "off: no session can use moi; moi-app is stopped and its name gone",
            (false, true) => "off: only what the connector needs stays",
            (false, false) => "off: moi-app is stopped and its name gone",
        })
        .undo(format!("`moi init {word}` and a yes")),
    );
    Ok(())
}

/// moi-app's user: a system user with no home and no shell, and its own group.
fn user(s: &mut Session<'_>) -> Result<(), Error> {
    let user = crate::mcp::serve::USER;
    if !make_user(s.host.as_ref()).map_err(Error::Usage)? {
        return Ok(());
    }
    s.changed(
        Change::new(Place::Server, format!("the user {user}"), "moi-app runs as its own user, with no root")
            .before(format!("none: /etc/passwd has no {user}"))
            .after("a system user with no home and no shell, and its group")
            .undo(format!("none needed: `moi uninstall` removes it (userdel {user})")),
    );
    Ok(())
}

/// moi-app's system user, where there is none; whether it was made.
fn make_user(host: &dyn Host) -> Result<bool, String> {
    let user = crate::mcp::serve::USER;
    let there = host
        .read_to_string(Path::new("/etc/passwd"))
        .is_ok_and(|p| p.lines().any(|l| l.split(':').next() == Some(user)));
    if there {
        return Ok(false);
    }
    let made = host
        .run(&Cmd::new("useradd").args([
            "--system",
            "--user-group",
            "--no-create-home",
            "--home-dir",
            "/nonexistent",
            "--shell",
            "/usr/sbin/nologin",
            user,
        ]))
        .map_err(|e| format!("cannot run useradd: {e}"))?;
    if !made.success() {
        return Err(format!("useradd {user} did not work: {}", made.stderr_str().trim()));
    }
    Ok(true)
}

/// The app's user and unit made again on a rebuilt server whose configuration has it on
/// (`moi restore`, phase `moi`): what it put back.
///
/// # Errors
/// When the user or the unit cannot be made.
pub fn put_back(host: &dyn Host, binary: &str, config: &crate::config::Config) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    if make_user(host)? {
        done.push(format!("the user {}", crate::mcp::serve::USER));
    }
    done.extend(settle(host, config, binary)?.into_iter().map(str::to_string));
    Ok(done)
}

/// Turn the demo on or off (`moi app demo`): the key, and the one path that is then open to everybody in
/// front of Cloudflare's sign-in.
///
/// # Errors
/// moi.toml cannot be written, or the name's path could not be changed at Cloudflare.
pub fn demo(
    host: &Arc<dyn Host>,
    paths: &crate::config::Paths,
    db: &crate::state::db::Db,
    name: &str,
    on: bool,
) -> Result<(), Error> {
    use crate::routes::{self, public};
    let was = crate::config::load(host.as_ref(), paths)?.config.app.demo;
    let (word, back) = if on { ("on", "off") } else { ("off", "on") };
    if was != on {
        super::edit::apply(host.as_ref(), paths, |text| super::edit::set(text, "app", "demo", &on.to_string()))?;
        crate::talk::changed(
            host.as_ref(),
            Change::new(
                Place::Server,
                format!("[app] demo in {}", paths.config.display()),
                format!("you ran `moi app demo {word}`"),
            )
            .before(back)
            .after(word)
            .undo(if on { "`moi app demo off`" } else { "`moi app demo on`" }),
        );
    }
    let loaded = crate::config::load(host.as_ref(), paths)?;
    let Some(entry) = routes::Book::load(db).entry(name).cloned() else { return Ok(()) };
    let state = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
    let cx = routes::Cx { host, loaded: &loaded, state: &state, db };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let open = open_paths(&loaded.config.app);
    let asked = public::Asked { open: Some(open.clone()), editing: Some(entry), yes: true, ..public::Asked::default() };
    match public::plan(&cx, &docker, &asked)? {
        public::Planned::Go(plan) => routes::open(&cx, &docker, false)
            .and_then(|opened| public::apply(&cx, &opened, &plan))
            .map(|_| ())
            .map_err(|why| Error::Usage(format!("{}. `moi app demo {word}` tries again", loaded.masker.mask(&why))))?,
        // its path is as asked already: it was opened or closed by hand (`moi route edit`)
        public::Planned::Stop(_, true) => {}
        public::Planned::Stop(why, false) => return Err(Error::Usage(loaded.masker.mask(&why).to_string())),
    }
    // said here, or the daemon's next look would take what the user opens or closes until then for moi's own to say
    db.set_setting(OPENED, &open);
    Ok(())
}

/// The app's public name: a route of moi's that the tunnel leads straight to moi-app, which listens on this
/// machine only; only for the user but for what is called with a token, and Uptime Kuma's monitor on
/// `/health`. Whether it leads here now; a failure is said and does not undo the rest.
fn route(s: &mut Session<'_>, name: &str, listen: &str) -> Result<bool, Error> {
    let (loaded, state, db) = s.state()?;
    if crate::routes::Book::load(&db).entry(name).is_some_and(|e| e.direct) {
        return Ok(true);
    }
    let cx = crate::routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    // at a terminal the e-mail address for the sign-in is asked, where moi does not know it yet
    match lead(&cx, name, listen, !s.answered() || s.flags.yes) {
        Ok(()) => {
            s.say(&format!(
                "{name} leads to moi's app, only for you but for what is called with a token of its own (`moi route test {name}`)."
            ));
            Ok(true)
        }
        Err(why) => {
            s.say(&format!("{name} has no route yet: {}", loaded.masker.mask(&why)));
            s.leave_open(format!("the public name {name}: `moi init app` tries again"));
            Ok(false)
        }
    }
}

/// Make the app's name, or put the one that is there right.
fn lead(cx: &crate::routes::Cx<'_>, name: &str, listen: &str, yes: bool) -> Result<(), String> {
    use crate::routes::{self, public};
    let docker = crate::docker::Docker::new(Arc::clone(cx.host));
    let port = listen.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).unwrap_or(8471);
    let direct = Some(format!("http://{listen}"));
    let asked = match routes::Book::load(cx.db).entry(name).cloned() {
        Some(entry) => public::Asked {
            direct,
            open: Some(open_paths(&cx.loaded.config.app)),
            editing: Some(entry),
            yes: true,
            why: Some("moi's app is reached as this moi has it".to_string()),
            ..public::Asked::default()
        },
        None => public::Asked {
            name: Some(name.to_string()),
            on_host: Some((port, APP.to_string())),
            direct,
            who: Some(routes::Who::Me),
            health: Some("/health".to_string()),
            open: Some(open_paths(&cx.loaded.config.app)),
            blocked: Some("none".to_string()),
            only: Some("none".to_string()),
            domain: name.split_once('.').map(|(_, domain)| domain.to_string()),
            yes,
            ..public::Asked::default()
        },
    };
    match public::plan(cx, &docker, &asked).map_err(|e| e.to_string())? {
        public::Planned::Go(plan) => {
            let opened = routes::open(cx, &docker, false)?;
            public::apply(cx, &opened, &plan)?;
            cx.db.set_setting(OPENED, &open_paths(&cx.loaded.config.app));
            Ok(())
        }
        public::Planned::Stop(why, _) => Err(why),
    }
}

/// The app's name as the daemon keeps it: led straight to moi-app, which no proxy in a container reaches.
/// Nothing is asked where it is so already.
///
/// # Errors
/// Why it could not be put right; the next look tries again.
pub fn keep_name(cx: &crate::routes::Cx<'_>) -> Result<(), String> {
    let app = &cx.loaded.config.app;
    let Some(name) = crate::mcp::app::hostname(cx.loaded).filter(|_| app.enabled) else { return Ok(()) };
    let book = crate::routes::Book::load(cx.db);
    let Some(entry) = book.entry(&name).filter(|e| e.container.is_empty() && e.app == APP) else { return Ok(()) };
    // what is open without the sign-in is moi's to say, once for each time it changes: what the user
    // opened or closed since (`moi route edit`) stays
    let open = open_paths(app);
    let settled = cx.db.setting(OPENED).as_deref() == Some(open.as_str());
    if entry.direct && settled {
        return Ok(());
    }
    if !(entry.direct && entry.open == open.split(' ').collect::<Vec<_>>()) {
        lead(cx, &name, &app.listen, true)?;
    }
    cx.db.set_setting(OPENED, &open);
    Ok(())
}
