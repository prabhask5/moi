//! The push that brings the user to moi's page: by ntfy (the topic Uptime Kuma pushes to), e-mail,
//! or DevRex's gateway. It carries only who asks, what, and the link: the plan, its record and the
//! approval itself stay on moi's page.
//!
//! Spec: ARCHITECTURE.md § The connector (The push).

use std::sync::Arc;

use serde_json::Value;

use super::app::Here;
use super::store::{Approval, Grant};

/// What a push says.
#[derive(Debug, Clone)]
pub struct Push {
    pub title: String,
    pub body: String,
    /// The page a tap opens.
    pub link: Option<String>,
    pub urgent: bool,
}

/// Push an approval by every channel set; the channels it went by.
pub fn approval(here: &Here<'_>, a: &Approval, plan: &Value, grant: &Grant) -> Vec<String> {
    let changes = plan["changes"].as_array().map_or(0, Vec::len);
    let mut asks = super::pages::asks(plan);
    if let Some(first) = asks.get_mut(0..1) {
        first.make_ascii_lowercase();
    }
    let what = match changes {
        _ if plan["tier"] == "exec" => format!("wants to {asks}"),
        0 => format!("wants to {asks}"),
        1 => format!("wants to {asks}: 1 change"),
        n => format!("wants to {asks}: {n} changes"),
    };
    let push = Push {
        title: "moi needs you".into(),
        body: format!("{} {what}. Tap to see it.", grant.name),
        link: Some(format!("{}/approve/{}", here.party.origin, a.id)),
        urgent: true,
    };
    send(here, &push)
}

/// Tell the user their PIN locked.
pub fn locked(here: &Here<'_>) {
    let push = Push {
        title: "moi's PIN is locked".into(),
        body: "5 wrong tries of your moi PIN: it is locked for 15 minutes. If that was not you, end every grant on Grants.".into(),
        link: Some(format!("{}/grants", here.party.origin)),
        urgent: true,
    };
    send(here, &push);
}

/// Send `push` by each channel set in `[mcp] approvals`; the ones it went by.
pub fn send(here: &Here<'_>, push: &Push) -> Vec<String> {
    let mut sent = Vec::new();
    for channel in &here.loaded.config.mcp.approvals {
        let ok = match channel.as_str() {
            "ntfy" => here
                .loaded
                .config
                .mcp
                .ntfy
                .as_ref()
                .is_some_and(|topic| ntfy(&here.cx.host, topic.expose(), push).is_ok()),
            "email" => email(here, push).is_ok(),
            _ => false,
        };
        if ok {
            sent.push(channel.clone());
        }
    }
    sent
}

/// One push to an ntfy topic's URL (`https://ntfy.sh/<topic>`), with its title, priority and the
/// link a tap opens.
///
/// # Errors
/// When ntfy does not take it.
pub fn ntfy(host: &Arc<dyn crate::host::Host>, topic: &str, push: &Push) -> Result<(), String> {
    let client = crate::net::Client::new(Arc::clone(host)).with_timeout(std::time::Duration::from_secs(10));
    let mut headers = vec![
        ("Title".to_string(), push.title.clone()),
        ("Priority".to_string(), if push.urgent { "high" } else { "default" }.to_string()),
        ("Tags".to_string(), "moi".to_string()),
    ];
    if let Some(link) = &push.link {
        headers.push(("Click".to_string(), link.clone()));
    }
    let answer = client.send("POST", topic, &headers, Some(push.body.as_bytes())).map_err(|e| e.to_string())?;
    if answer.is_success() { Ok(()) } else { Err(format!("ntfy answered {}", answer.status)) }
}

/// The push by e-mail: to `[mcp] email`, through the mail service of Uptime Kuma's e-mail
/// notification (`[mcp] smtp`).
///
/// # Errors
/// When either is not set, or the mail service does not take it.
pub fn email(here: &Here<'_>, push: &Push) -> Result<(), String> {
    let mcp = &here.loaded.config.mcp;
    let to = mcp.email.as_deref().ok_or("no [mcp] email")?;
    let smtp: super::mail::Smtp = mcp
        .smtp
        .as_ref()
        .and_then(|s| serde_json::from_str(s.expose()).ok())
        .ok_or("no [mcp] smtp: `moi init mcp` copies Uptime Kuma's e-mail settings")?;
    let body = match &push.link {
        Some(link) => format!("{}\n\n{link}\n\nmoi", push.body),
        None => format!("{}\n\nmoi", push.body),
    };
    super::mail::send(&here.cx.host, &smtp, &super::mail::Mail { to, subject: &push.title, body: &body })
}

/// The push a write or root window owes 10 minutes before it ends, sent once.
pub fn windows(here: &Here<'_>) {
    let s = here.store();
    let Ok(open) = s.windows(i64::MIN) else { return };
    for w in open {
        let what = if w.kind == "root" { "root window" } else { "write window" };
        let name = s.grant(&w.grant).ok().flatten().map_or_else(|| "a session".to_string(), |g| g.name);
        let link = Some(format!(
            "{}/grants/{}/{}",
            here.party.origin,
            w.grant,
            if w.kind == "root" { "root" } else { "writes" }
        ));
        let soon = w.until - here.now <= 10 * 60 && w.until > here.now;
        if soon && s.warn_window(&w.id, here.now).unwrap_or(false) {
            let push = Push {
                title: format!("{name}'s {what} ends in 10 minutes"),
                body: if w.kind == "root" {
                    format!("{name} runs as root on this server until it ends.")
                } else {
                    format!("{name}'s writes go through without asking until it ends. 1 hour more is on its page.")
                },
                link,
                urgent: false,
            };
            send(here, &push);
        }
    }
}

/// The push when a window has ended by its time.
pub fn ended(here: &Here<'_>, w: &super::store::Window) {
    let s = here.store();
    let name = s.grant(&w.grant).ok().flatten().map_or_else(|| "a session".to_string(), |g| g.name);
    let push = Push {
        title: format!("{name}'s {} ended", if w.kind == "root" { "root window" } else { "write window" }),
        body: if w.kind == "root" {
            format!("{name} no longer runs as root; what it ran is on Activity.")
        } else {
            format!("{name}'s writes ask you again; what went through is on Activity.")
        },
        link: Some(format!("{}/activity", here.party.origin)),
        urgent: false,
    };
    send(here, &push);
}
