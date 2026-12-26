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

use super::groups::{Session, Standing};
use crate::config::Pages;
use crate::error::Error;
use crate::host::{Cmd, Host};
use crate::talk::{Change, Place, Question};

/// The settings of `moi.db` that say the questions were answered.
pub const ASKED: &str = "app.asked";
pub const ASKED_MCP: &str = "mcp.asked";
/// moi-app's unit.
pub const UNIT: &str = "moi-app.service";
/// Where its unit file is.
pub const UNIT_FILE: &str = "/etc/systemd/system/moi-app.service";

/// What is called with a token of its own, or holds nothing of the server, and so stands in front of
/// Cloudflare's sign-in: the connector and its tokens, an app that was let in, moi's own monitor, and the
/// app's files (the same for everybody: a phone fetches the icon for its Home Screen without the sign-in).
/// The pages, and everything a browser asks, are behind the sign-in and the passkey.
#[must_use]
pub fn open_paths(app: &crate::config::App) -> String {
    let mut paths = String::from("/mcp /oauth/token /oauth/register /.well-known /api/v1 /health /app /manifest.webmanifest");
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

pub fn look(s: &Session<'_>) -> Standing {
    let Ok((loaded, _, db)) = s.state() else { return Standing::default() };
    let app = &loaded.config.app;
    if app.enabled && app.pages == Pages::All {
        let name = crate::mcp::app::hostname(&loaded).unwrap_or_else(|| "moi.<domain>".into());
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
        let name = crate::mcp::app::hostname(&loaded).unwrap_or_else(|| "moi.<domain>".into());
        return Standing { set: vec![format!("moi's connector answers at https://{name}/mcp")], missing: Vec::new() };
    }
    if db.setting(ASKED_MCP).is_some() {
        return Standing { set: vec!["moi's connector is off, as you said".into()], missing: Vec::new() };
    }
    Standing { set: Vec::new(), missing: vec!["moi's connector for Claude and ChatGPT".into()] }
}

fn question(name: &str) -> Question {
    Question::yes_no(
        "moi's app",
        "Set it up?",
        "nothing changes: everything stays at the terminal, and `moi init app` asks again",
    )
    .now("this server is run at its terminal only")
    .yes(format!(
        "https://{name} shows this server on your phone and in your browser, with a button for what you do often, and rings your phone when something is down. It is behind Cloudflare's sign-in and your passkey, and does nothing the terminal can't. It runs as its own user with no root"
    ))
    .undo("`moi init app` and a no turns it off again")
}

fn question_mcp(name: &str) -> Question {
    Question::yes_no(
        "moi's connector for Claude and ChatGPT",
        "Set it up?",
        "nothing changes: no session can use moi, and `moi init mcp` asks again",
    )
    .now("no Claude or ChatGPT session can use moi")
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
    let Some(name) = crate::mcp::app::hostname(&loaded) else {
        s.say(&format!("{what} needs your domain at Cloudflare first: `moi init domain`."));
        s.leave_open(format!("{what}: `moi init domain`, then `moi init {word}`"));
        return Ok(());
    };
    let (app, connector) = (loaded.config.app.clone(), loaded.config.mcp.enabled);
    let on = app.enabled && if mcp { connector } else { app.pages == Pages::All };
    if on && !s.change {
        return Ok(());
    }
    // asked with yes as its default only when the group was named: it is never set up unasked
    let question = if mcp { question_mcp(&name) } else { question(&name) };
    let Some(yes) = s.confirm(&question, s.change) else {
        s.leave_open(format!("{what}: `moi init {word}` at a terminal asks"));
        return Ok(());
    };
    db.set_setting(if mcp { ASKED_MCP } else { ASKED }, "yes");
    if !yes {
        return if on { turn_off(s, mcp, &app, connector) } else { Ok(()) };
    }
    let listen = app.listen.clone();
    user(s)?;
    let binary = s.host.env("MOI_BINARY").unwrap_or_else(|| "/usr/local/bin/moi".into());
    let wanted = unit(&binary, &listen);
    let had = s.host.read_to_string(Path::new(UNIT_FILE)).ok();
    if had.as_deref() != Some(wanted.as_str()) {
        s.host
            .write(Path::new(UNIT_FILE), wanted.as_bytes(), 0o644)
            .map_err(|e| Error::host(format!("cannot write {UNIT_FILE}"), e))?;
        s.changed(
            Change::new(Place::Server, UNIT_FILE.to_string(), "the app's front door, as its own user with no root")
                .before(if had.is_some() { "another moi-app.service" } else { "none" })
                .after(format!("moi app serve, as {}, on {listen} only", crate::mcp::serve::USER))
                .undo(format!("`moi init {word}` and a no stops it")),
        );
    }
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
        .before(if on { "on" } else { "off" })
        .after(if mcp { format!("on: https://{name}/mcp") } else { format!("on: https://{name}") })
        .undo(format!("`moi init {word}` and a no turns it off")),
    );
    for args in [vec!["daemon-reload"], vec!["enable", "--now", UNIT], vec!["restart", "moi.service"]] {
        let done = s
            .host
            .run(&Cmd::new("systemctl").args(args.iter().copied()))
            .map_err(|e| Error::host("cannot run systemctl", e))?;
        if !done.success() {
            s.say(&format!("systemctl {} did not work: {}", args.join(" "), done.stderr_str().trim()));
        }
    }
    route(s, &name, &listen)?;
    let keys = crate::mcp::store::Store::new(&db).passkeys().map_or(0, |k| k.len());
    if keys == 0 || s.change {
        let code = crate::mcp::auth::setup_link(s.host.as_ref(), &db).map_err(Error::Usage)?;
        let link = format!("https://{name}/setup/{code}");
        let drawn = crate::qr::encode(&link).map(|c| crate::qr::terminal(&c)).unwrap_or_default();
        s.tell(&format!(
            "Open this link on your phone within 15 minutes; it works once. It puts moi on the Home Screen, makes your passkey and lets the phone ring:\n\n  {link}\n\n{drawn}"
        ));
    }
    if mcp {
        s.tell(&format!(
            "Then add moi in Claude (Settings → Connectors → Add custom connector) or ChatGPT (Settings → Apps → Create) with the address https://{name}/mcp. `moi mcp pin` sets a PIN for devices where no passkey works."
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
    }
    if !other {
        s.set("app", "enabled", "false")?;
        let _ = s.host.run(&Cmd::new("systemctl").args(["disable", "--now", UNIT]));
        let (loaded, state, db) = s.state()?;
        if let Some(name) = crate::mcp::app::hostname(&loaded)
            && crate::routes::Book::load(&db).entry(&name).is_some()
        {
            let cx = crate::routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
            let docker = crate::docker::Docker::new(Arc::clone(s.host));
            let removed = crate::routes::open(&cx, &docker, false)
                .and_then(|opened| crate::routes::public::remove(&cx, &opened, &name, false).map_err(|e| e.to_string()));
            if let Err(why) = removed {
                s.say(&format!("{name} still leads here: {}. `moi route remove {name}` tries again.", loaded.masker.mask(&why)));
            }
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
pub fn put_back(host: &dyn Host, binary: &str, listen: &str) -> Result<Vec<String>, String> {
    let mut done = Vec::new();
    if make_user(host)? {
        done.push(format!("the user {}", crate::mcp::serve::USER));
    }
    let wanted = unit(binary, listen);
    if host.read_to_string(Path::new(UNIT_FILE)).ok().as_deref() != Some(wanted.as_str()) {
        host.write(Path::new(UNIT_FILE), wanted.as_bytes(), 0o644)
            .map_err(|e| format!("cannot write {UNIT_FILE}: {e}"))?;
        done.push(UNIT_FILE.to_string());
    }
    for args in [vec!["daemon-reload"], vec!["enable", "--now", UNIT]] {
        let _ = host.run(&Cmd::new("systemctl").args(args.iter().copied()));
    }
    Ok(done)
}

/// The app's public name: a route of moi's to moi-app's port, only for the user but for what is called
/// with a token, and Uptime Kuma's monitor on `/health`. Made once; a failure is said and
/// does not undo the rest.
fn route(s: &mut Session<'_>, name: &str, listen: &str) -> Result<(), Error> {
    use crate::routes::{self, public};
    let (loaded, state, db) = s.state()?;
    if routes::Book::load(&db).entry(name).is_some() {
        return Ok(());
    }
    let port = listen.rsplit_once(':').and_then(|(_, p)| p.parse().ok()).unwrap_or(8471);
    let cx = routes::Cx { host: s.host, loaded: &loaded, state: &state, db: &db };
    let docker = crate::docker::Docker::new(Arc::clone(s.host));
    let asked = public::Asked {
        name: Some(name.to_string()),
        on_host: Some((port, "moi's app".to_string())),
        who: Some(routes::Who::Me),
        health: Some("/health".to_string()),
        open: Some(open_paths(&loaded.config.app)),
        domain: name.split_once('.').map(|(_, domain)| domain.to_string()),
        // at a terminal the e-mail address for the sign-in is asked, where moi does not know it yet
        yes: !s.answered() || s.flags.yes,
        ..public::Asked::default()
    };
    let made = match public::plan(&cx, &docker, &asked) {
        Ok(public::Planned::Go(plan)) => {
            routes::open(&cx, &docker, false).and_then(|opened| public::apply(&cx, &opened, &plan)).map(|_| ())
        }
        Ok(public::Planned::Stop(why, _)) => Err(why),
        Err(e) => Err(e.to_string()),
    };
    match made {
        Ok(()) => s.say(&format!(
            "{name} leads to moi's app, only for you but for what is called with a token of its own (`moi route test {name}`)."
        )),
        Err(why) => {
            s.say(&format!("{name} has no route yet: {}", loaded.masker.mask(&why)));
            s.leave_open(format!("the public name {name}: `moi init app` tries again"));
        }
    }
    Ok(())
}
