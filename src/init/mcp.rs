//! The group "the connector" of `moi init` (ARCHITECTURE.md § The connector (Setting it up)): moi's
//! connector for Claude and ChatGPT, with the push that brings an approval to the phone, in one go.
//!
//! A yes turns `[mcp]` on, makes moi-mcp's user and unit, gives moi's pages their public name through
//! moi's tunnel (Cloudflare's sign-in in front of every page but those an app and a push need), points
//! the approvals at the ntfy topic Uptime Kuma pushes to, prints the one-time link that makes the
//! first passkey, and sends it to the phone as a test of the push. A no is kept: it is not asked again
//! unless the group is named.

use std::path::Path;
use std::sync::Arc;

use super::groups::{Session, Standing};
use crate::error::Error;
use crate::host::{Cmd, Host};
use crate::talk::{Change, Place, Question};

/// The setting of `moi.db` that says the question was answered.
pub const ASKED: &str = "mcp.asked";
/// moi-mcp's unit.
pub const UNIT: &str = "moi-mcp.service";
/// Where its unit file is.
pub const UNIT_FILE: &str = "/etc/systemd/system/moi-mcp.service";
/// The secret that holds the ntfy topic's address.
pub const NTFY_SECRET: &str = "mcp_ntfy";

/// The secret that holds the SMTP settings of Uptime Kuma's e-mail notification.
pub const SMTP_SECRET: &str = "mcp_smtp";
/// What an app and a push open without Cloudflare's sign-in: the connector, signing in, an approval,
/// the first passkey and what those pages load. Every other page has the sign-in and the passkey.
pub const OPEN_PATHS: &str =
    "/mcp /oauth /.well-known /approve /setup /signin /pin /api /assets /sw.js /manifest.webmanifest /health";

/// moi-mcp's unit: its own user, no root, nothing of the machine it does not need.
#[must_use]
pub fn unit(binary: &str, listen: &str) -> String {
    format!(
        "[Unit]
Description=moi's connector for Claude and ChatGPT (moi-mcp)
After=network-online.target moi.service
Wants=moi.service

[Service]
User={user}
Group={user}
ExecStart={binary} mcp serve --listen {listen}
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
    let mcp = &loaded.config.mcp;
    if mcp.enabled {
        let name = crate::mcp::app::hostname(&loaded).unwrap_or_else(|| "moi.<domain>".into());
        let mut set = vec![format!("moi's connector answers at https://{name}/mcp")];
        set.push(if mcp.ntfy.is_some() {
            "approvals reach your phone by the ntfy topic Uptime Kuma pushes to".to_string()
        } else {
            "approvals wait on moi's page Needs you: no push is set".to_string()
        });
        return Standing { set, missing: Vec::new() };
    }
    if db.setting(ASKED).is_some() {
        return Standing { set: vec!["moi's connector is off, as you said".into()], missing: Vec::new() };
    }
    Standing { set: Vec::new(), missing: vec!["moi's connector for Claude and ChatGPT".into()] }
}

fn question(name: &str) -> Question {
    Question::yes_no(
        "moi's connector for Claude and ChatGPT",
        "Set it up?",
        "nothing changes: no session can use moi, and `moi init mcp` asks again",
    )
    .now("no Claude or ChatGPT session can use moi")
    .yes(format!(
        "a session you allow, on https://{name}/mcp, can read this server, plan changes and make them; what is risky (removals, root, secrets, the firewall) waits for your yes on your phone, with your passkey. moi-mcp runs as its own user with no root"
    ))
    .undo("`moi init mcp` and a no turns it off again; `moi mcp revoke` ends one session's grant")
}

pub fn ask(s: &mut Session<'_>) -> Result<(), Error> {
    if s.host.session() {
        s.say("moi's connector is set up and changed at the server's terminal only, never by a session that uses it: `moi init mcp`.");
        return Ok(());
    }
    let (loaded, state, db) = s.state()?;
    let Some(name) = crate::mcp::app::hostname(&loaded) else {
        s.say("moi's connector needs your domain at Cloudflare first: `moi init domain`.");
        s.leave_open("moi's connector: `moi init domain`, then `moi init mcp`");
        return Ok(());
    };
    if loaded.config.mcp.enabled && !s.change {
        return Ok(());
    }
    // asked with yes as its default only when the group was named: it is never set up unasked
    let Some(yes) = s.confirm(&question(&name), s.change) else {
        s.leave_open("moi's connector: `moi init mcp` at a terminal asks");
        return Ok(());
    };
    db.set_setting(ASKED, "yes");
    if !yes {
        if loaded.config.mcp.enabled {
            s.set("mcp", "enabled", "false")?;
            let _ = s.host.run(&Cmd::new("systemctl").args(["disable", "--now", UNIT]));
            s.changed(
                Change::new(
                    Place::Server,
                    format!("[mcp] enabled in {}", s.paths.config.display()),
                    "you said no in `moi init mcp`",
                )
                .before("true")
                .after("false: no session can use moi; moi-mcp is stopped")
                .undo("`moi init mcp` and a yes"),
            );
        }
        return Ok(());
    }
    let listen = loaded.config.mcp.listen.clone();
    user(s)?;
    let binary = s.host.env("MOI_BINARY").unwrap_or_else(|| "/usr/local/bin/moi".into());
    let wanted = unit(&binary, &listen);
    let had = s.host.read_to_string(Path::new(UNIT_FILE)).ok();
    if had.as_deref() != Some(wanted.as_str()) {
        s.host
            .write(Path::new(UNIT_FILE), wanted.as_bytes(), 0o644)
            .map_err(|e| Error::host(format!("cannot write {UNIT_FILE}"), e))?;
        s.changed(
            Change::new(
                Place::Server,
                UNIT_FILE.to_string(),
                "the connector's front door, as its own user with no root",
            )
            .before(if had.is_some() { "another moi-mcp.service" } else { "none" })
            .after(format!("moi mcp serve, as {}, on {listen} only", crate::mcp::serve::USER))
            .undo("`moi init mcp` and a no stops it"),
        );
    }
    // the push: the topic Uptime Kuma pushes to, else none
    let topic =
        super::monitors::phone_topic(s).map(|(server, topic)| format!("{}/{topic}", server.trim_end_matches('/')));
    let mail = super::monitors::mail_settings(s);
    let mut channels = Vec::new();
    if let Some(address) = &topic {
        crate::secret::set(s.host.as_ref(), s.paths, NTFY_SECRET, address, "the ntfy topic Uptime Kuma pushes to")?;
        s.set("mcp", "ntfy", &crate::secret::quote(&format!("secret:{NTFY_SECRET}")))?;
        channels.push("\"ntfy\"");
        s.say("Approvals reach your phone by the ntfy topic Uptime Kuma pushes to.");
    }
    if let Some((smtp, to)) = &mail {
        let settings = serde_json::to_string(smtp).map_err(|e| Error::Usage(e.to_string()))?;
        crate::secret::set(s.host.as_ref(), s.paths, SMTP_SECRET, &settings, "Uptime Kuma's e-mail settings")?;
        s.set("mcp", "smtp", &crate::secret::quote(&format!("secret:{SMTP_SECRET}")))?;
        s.set("mcp", "email", &crate::secret::quote(to))?;
        channels.push("\"email\"");
        s.say(&format!("Approvals are e-mailed to {to} too, by the mail service Uptime Kuma sends with."));
    }
    if channels.is_empty() {
        s.say("Uptime Kuma has no ntfy topic or e-mail yet, so approvals wait on moi's page Needs you: `moi init monitors` sets up the phone or e-mail, then `moi init mcp` uses them.");
        s.leave_open("pushes for approvals: `moi init monitors` (the phone or e-mail), then `moi init mcp`");
    } else {
        s.set("mcp", "approvals", &format!("[{}]", channels.join(", ")))?;
    }
    let was = loaded.config.mcp.enabled;
    s.set("mcp", "enabled", "true")?;
    s.changed(
        Change::new(Place::Server, format!("[mcp] in {}", s.paths.config.display()), "you said yes in `moi init mcp`")
            .before(if was { "on" } else { "off" })
            .after(format!(
                "on: https://{name}/mcp; approvals {}",
                match (topic.is_some(), mail.is_some()) {
                    (true, true) => "by ntfy and e-mail",
                    (true, false) => "by ntfy",
                    (false, true) => "by e-mail",
                    (false, false) => "on Needs you",
                }
            ))
            .undo("`moi init mcp` and a no turns it off"),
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
    let code = crate::mcp::auth::setup_link(s.host.as_ref(), &db).map_err(Error::Usage)?;
    let link = format!("https://{name}/setup/{code}");
    s.tell(&format!(
        "The connector is on. Open this link within 15 minutes on the device that approves (your phone), to make the passkey moi's pages are signed in with; it works once:\n\n  {link}\n\nThen add it in Claude (Settings → Connectors → Add custom connector) or ChatGPT (Settings → Apps → Create) with the address https://{name}/mcp. `moi mcp pin` sets a PIN for devices where no passkey works."
    ));
    let push = crate::mcp::push::Push {
        title: "moi's connector is set up".into(),
        body: "Tap to make the passkey that approves what Claude and ChatGPT ask for. The link works once, for 15 minutes.".into(),
        link: Some(link.clone()),
        urgent: false,
    };
    if let Some(address) = &topic {
        match crate::mcp::push::ntfy(s.host, address, &push) {
            Ok(()) => s.say("A test push with the link went to your phone."),
            Err(why) => s.say(&format!("The test push did not go: {why}. Approvals still wait on Needs you.")),
        }
    }
    if let Some((smtp, to)) = &mail {
        let body = format!("{}\n\n{link}\n\nmoi", push.body);
        let mail = crate::mcp::mail::Mail { to, subject: &push.title, body: &body };
        match crate::mcp::mail::send(s.host, smtp, &mail) {
            Ok(()) => s.say(&format!("A test e-mail with the link went to {to}.")),
            Err(why) => s.say(&format!("The test e-mail did not go: {why}.")),
        }
    }
    let _ = state;
    Ok(())
}

/// moi-mcp's user: a system user with no home and no shell, and its own group.
fn user(s: &mut Session<'_>) -> Result<(), Error> {
    let user = crate::mcp::serve::USER;
    if !make_user(s.host.as_ref()).map_err(Error::Usage)? {
        return Ok(());
    }
    s.changed(
        Change::new(Place::Server, format!("the user {user}"), "moi-mcp runs as its own user, with no root")
            .before(format!("none: /etc/passwd has no {user}"))
            .after("a system user with no home and no shell, and its group")
            .undo(format!("none needed: `moi uninstall` removes it (userdel {user})")),
    );
    Ok(())
}

/// moi-mcp's system user, where there is none; whether it was made.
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

/// The connector's user and unit made again on a rebuilt server whose configuration has it on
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

/// moi's pages' public name: a route of moi's to moi-mcp's port, only for the user but for the paths
/// an app and a push need, and Uptime Kuma's monitor on `/health`. Made once; a failure is said and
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
        on_host: Some((port, "moi's connector".to_string())),
        who: Some(routes::Who::Me),
        health: Some("/health".to_string()),
        open: Some(OPEN_PATHS.to_string()),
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
            "{name} leads to moi's pages, only for you but for what an app and a push open (`moi route test {name}`)."
        )),
        Err(why) => {
            s.say(&format!("{name} has no route yet: {}", loaded.masker.mask(&why)));
            s.leave_open(format!("the public name {name}: `moi init mcp` tries again"));
        }
    }
    Ok(())
}
