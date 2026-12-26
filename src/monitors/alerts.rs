//! Where alerts go: the notifications in Uptime Kuma that every monitor of moi's carries
//! (ARCHITECTURE.md § Alerts). moi makes at most one of its own, for email, knows it by the id it wrote
//! down, and never changes one it did not make. A phone is rung by moi's app, not through Uptime Kuma: once
//! one rings, ntfy comes off moi's monitors ([`ntfy_leaves`]).

use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::kuma::{Kuma, Notification};
use crate::app::devices;
use crate::config::{Config, Paths};
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{Change, Place};

/// The name of moi's own notification in Kuma.
pub const EMAIL: &str = "Email (moi)";

/// Who a mail service wants as the SMTP user.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum User {
    /// The same word for everybody.
    Fixed(&'static str),
    /// The address mail is sent from.
    Sender,
    /// Something of the user's account, asked for under this name.
    Asked(&'static str),
}

/// A mail service moi knows: where its SMTP server is, and what the user has to bring from it.
#[derive(Debug, Clone, Copy)]
pub struct Provider {
    /// What `--email-provider` and the question take.
    pub key: &'static str,
    pub name: &'static str,
    pub host: &'static str,
    pub port: u16,
    pub user: User,
    /// What the password is called there.
    pub password: &'static str,
    /// Where it is made.
    pub made_at: &'static str,
    /// What must be done there before mail goes out.
    pub first: &'static str,
    /// Where the service says what it costs: plans change, so moi states no numbers.
    pub plans: &'static str,
}

/// The services, in the order they are offered. Each row is from the service's own documentation.
pub const PROVIDERS: [Provider; 5] = [
    Provider {
        key: "resend",
        name: "Resend",
        host: "smtp.resend.com",
        port: 465,
        user: User::Fixed("resend"),
        password: "API key",
        made_at: "https://resend.com/api-keys (Create API Key, permission: Sending access)",
        first: "add the domain you send from at https://resend.com/domains and wait until it shows as verified: the sender must be an address on it",
        plans: "https://resend.com/pricing",
    },
    Provider {
        key: "brevo",
        name: "Brevo",
        host: "smtp-relay.brevo.com",
        port: 587,
        user: User::Asked(
            "SMTP login (the Login on the SMTP tab: your account's email, or an address ending in @smtp-brevo.com)",
        ),
        password: "SMTP key (not the API key)",
        made_at: "https://app.brevo.com/settings/keys/smtp (Generate a new SMTP key)",
        first: "add the sender under Senders, Domains, IPs (on older pages: Senders, Domains & Dedicated IPs) and confirm it: the sender must be one that is verified there",
        plans: "https://www.brevo.com/pricing/",
    },
    Provider {
        key: "smtp2go",
        name: "SMTP2GO",
        host: "mail.smtp2go.com",
        port: 465,
        user: User::Asked("SMTP username (Sending → SMTP Users)"),
        password: "SMTP user's password",
        made_at: "https://app.smtp2go.com, under Sending → SMTP Users",
        first: "verify the sender's domain, or the one address, under Sending → Verified Senders",
        plans: "https://www.smtp2go.com/pricing/",
    },
    Provider {
        key: "mailjet",
        name: "Mailjet",
        host: "in-v3.mailjet.com",
        port: 465,
        user: User::Asked("API key (the first of the two)"),
        password: "secret key",
        made_at: "https://app.mailjet.com/account/relay (SMTP and SEND API settings)",
        first: "validate the sender's address or domain under Sender domains & addresses",
        plans: "https://www.mailjet.com/pricing/",
    },
    Provider {
        key: "gmail",
        name: "Gmail",
        host: "smtp.gmail.com",
        port: 465,
        user: User::Sender,
        password: "app password (16 letters; not the account's password)",
        made_at: "https://myaccount.google.com/apppasswords",
        first: "turn on 2-Step Verification for the account: app passwords exist only with it. Mail is sent from the Gmail address itself",
        plans: "https://support.google.com/a/answer/166852",
    },
];

/// The word for a mail server that is not in the table.
pub const OTHER: &str = "other";

pub fn provider(key: &str) -> Option<&'static Provider> {
    PROVIDERS.iter().find(|p| p.key.eq_ignore_ascii_case(key.trim()))
}

/// Everything a mail notification needs.
#[derive(Clone, PartialEq, Eq)]
pub struct Mail {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub password: String,
    pub from: String,
    pub to: String,
}

impl std::fmt::Debug for Mail {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Mail")
            .field("host", &self.host)
            .field("from", &self.from)
            .field("to", &self.to)
            .finish_non_exhaustive()
    }
}

/// A mail notification as Kuma's own form saves it. Port 465 is TLS from the first byte; every other
/// port starts plain and upgrades (STARTTLS), which is how the services in the table listen.
pub fn email(name: &str, mail: &Mail) -> Value {
    json!({
        "name": name,
        "type": "smtp",
        "isDefault": false,
        "applyExisting": false,
        "smtpHost": mail.host,
        "smtpPort": mail.port,
        "smtpSecure": mail.port == 465,
        "smtpIgnoreTLSError": false,
        "smtpUsername": mail.user,
        "smtpPassword": mail.password,
        "smtpFrom": mail.from,
        "smtpTo": mail.to,
    })
}

/// A password for Kuma's first user: 144 bits, letters and digits (Kuma refuses a weak one).
pub fn password(host: &dyn Host) -> Result<String, String> {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let bytes = host.random_bytes(24).map_err(|e| format!("cannot read random bytes: {e}"))?;
    Ok(bytes.iter().map(|b| char::from(LETTERS[usize::from(b & 63)])).collect())
}

/// The notifications moi made, by Kuma's id: the only thing that makes one moi's.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Made {
    pub email: Option<i64>,
    /// The push through ntfy, until a phone rings through moi's app.
    pub phone: Option<i64>,
}

/// The notifications moi made in Uptime Kuma, by their ids there.
pub const MADE: &str = "alerts.made";

pub fn made(db: &Db) -> Made {
    db.setting(MADE).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

fn remember(db: &Db, made: Made) {
    db.set_setting(MADE, &serde_json::to_string(&made).unwrap_or_default());
}

/// Save moi's own notification: the one moi made before is changed in place, so the monitors that carry
/// it keep it; otherwise a new one is made, under a name no other has. Returns its name. A
/// notification moi did not make is never written to, whatever it is called.
pub fn save(kuma: &mut Kuma, db: &Db, mut settings: Value) -> Result<String, String> {
    let have = kuma.notifications()?;
    let mut made = made(db);
    let mine = made.email.and_then(|id| have.iter().find(|n| n.id == id));
    let name = match mine {
        Some(mine) => mine.name.clone(),
        None => {
            let mut name = EMAIL.to_string();
            let mut n = 2;
            while have.iter().any(|other| other.name == name) {
                name = format!("{EMAIL} {n}");
                n += 1;
            }
            name
        }
    };
    settings["name"] = json!(name);
    // whether Kuma's form ticks it on new monitors is the user's decision, made elsewhere
    settings["isDefault"] = json!(mine.is_some_and(|m| m.is_default));
    let id = kuma.save_notification(&settings, mine.map(|m| m.id))?;
    made.email = Some(id);
    remember(db, made);
    Ok(name)
}

/// ntfy is to come off moi's monitors, and did not yet (`moi.db`).
pub const NTFY_LEAVES: &str = "alerts.ntfy_leaves";

/// Whether a phone or a computer rings through moi's app when something is down.
pub fn rings(db: &Db) -> bool {
    devices::all(db).iter().any(devices::Device::rings)
}

/// A phone rings through moi's app: ntfy comes off moi's monitors, so that nothing rings twice. The one moi
/// made goes, with its topic and its token; one of the user's stays in Uptime Kuma, on their own monitors.
/// Their names.
///
/// # Errors
/// Uptime Kuma did not answer or refused, or moi.toml could not be written.
pub fn ntfy_leaves(host: &Arc<dyn Host>, paths: &Paths, config: &Config, db: &Db) -> Result<Vec<String>, String> {
    let (mut made, listed) = (made(db), &config.monitors.kuma.notifications);
    if db.setting(NTFY_LEAVES).is_none() || !rings(db) {
        return Ok(Vec::new());
    }
    if !config.monitors.kuma.enabled || (made.phone.is_none() && listed.is_empty()) {
        db.unset_setting(NTFY_LEAVES);
        return Ok(Vec::new());
    }
    let mut kuma = super::connect(host, config).map_err(|e| e.to_string())?;
    let leaving: Vec<Notification> = kuma
        .notifications()?
        .into_iter()
        .filter(|n| n.kind == "ntfy" && (Some(n.id) == made.phone || listed.contains(&n.name)))
        .collect();
    let gone = |name: &String| leaving.iter().any(|n| n.name == *name);
    if listed.iter().any(gone) {
        let rest: Vec<String> = listed.iter().filter(|name| !gone(name)).map(|n| crate::secret::quote(n)).collect();
        crate::init::edit::apply(host.as_ref(), paths, |text| {
            crate::init::edit::set(text, "monitors.kuma", "notifications", &format!("[{}]", rest.join(", ")))
        })
        .map_err(|e| e.to_string())?;
    }
    let inventory = if leaving.is_empty() { super::Inventory::default() } else { kuma.inventory()? };
    let ours: Vec<i64> = super::bindings(db).map_err(|e| e.to_string())?.iter().filter_map(|b| b.kuma_id).collect();
    for n in &leaving {
        let change = Change::new(
            Place::Kuma,
            format!("the notification \"{}\"", n.name),
            "your phone rings through moi's app now, and once is enough",
        )
        .before("a push through ntfy, on moi's monitors");
        if Some(n.id) == made.phone {
            kuma.delete_notification(n.id)?;
            made.phone = None;
            remember(db, made);
            crate::talk::changed(
                host.as_ref(),
                change
                    .after("deleted, with its topic: the app ntfy can leave the phone")
                    .undo("none: moi's app rings in its place"),
            );
            continue;
        }
        for m in inventory.monitors.iter().filter(|m| ours.contains(&m.id) && m.notifications.contains(&n.name)) {
            let mut monitor = kuma.monitor(m.id)?;
            if let Some(list) = monitor["notificationIDList"].as_object_mut() {
                list.remove(&n.id.to_string());
            }
            kuma.edit_monitor(&monitor)?;
        }
        crate::talk::changed(
            host.as_ref(),
            change
                .after("off moi's monitors; it stays in Uptime Kuma, and on yours")
                .undo(format!("`moi init monitors --notification \"{}\"` puts it on moi's monitors again", n.name)),
        );
    }
    db.unset_setting(NTFY_LEAVES);
    Ok(leaving.into_iter().map(|n| n.name).collect())
}

/// Send the app's test push to every device that rings, for `moi monitors test` and `moi init`.
pub fn test_devices(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Vec<Tested> {
    let origin = format!("https://{}", crate::mcp::app::name_of(config).unwrap_or_default());
    devices::all(db)
        .iter()
        .filter(|d| d.rings())
        .map(|d| {
            let sent = crate::app::push::test(host, db, &origin, &d.id);
            Tested {
                notification: format!("moi's app on {}", d.name),
                place: "phone".to_string(),
                ok: sent.is_ok(),
                error: sent.err(),
            }
        })
        .collect()
}

/// Make moi's own notifications the ones Kuma's form ticks on every new monitor. Only those moi made.
pub fn make_default(kuma: &mut Kuma, db: &Db) -> Result<Vec<String>, String> {
    let made = made(db);
    let mut done = Vec::new();
    for notification in kuma.notifications()? {
        if (Some(notification.id) == made.email || Some(notification.id) == made.phone) && !notification.is_default {
            let mut settings = notification.config.clone();
            settings["isDefault"] = json!(true);
            settings["applyExisting"] = json!(false);
            kuma.save_notification(&settings, Some(notification.id))?;
            done.push(notification.name);
        }
    }
    Ok(done)
}

/// Turn Kuma's "Default enabled" on or off for one notification, by its name (`moi undo`).
///
/// # Errors
/// Kuma has no notification of that name, or refused the change.
pub fn set_default(kuma: &mut Kuma, name: &str, on: bool) -> Result<(), String> {
    let notification = kuma
        .notifications()?
        .into_iter()
        .find(|n| n.name == name)
        .ok_or_else(|| format!("Uptime Kuma has no notification \"{name}\""))?;
    if notification.is_default != on {
        let mut settings = notification.config.clone();
        settings["isDefault"] = json!(on);
        settings["applyExisting"] = json!(false);
        kuma.save_notification(&settings, Some(notification.id))?;
    }
    Ok(())
}

/// What kind of place a notification of this Kuma type is: mail, a phone, or something else.
pub fn place(kind: &str, name: &str) -> String {
    match kind {
        "smtp" => "email".to_string(),
        "ntfy" | "pushover" | "gotify" | "pushbullet" | "bark" | "telegram" | "signal" | "PushByTechulus" | "pushy"
        | "PushDeer" | "lunasea" | "twilio" => "phone".to_string(),
        _ => format!("\"{name}\""),
    }
}

/// `email`, `email and phone`, `email, phone and "Team chat"`.
pub fn sentence(places: &[String]) -> String {
    match places {
        [] => String::new(),
        [one] => one.clone(),
        [first @ .., last] => format!("{} and {last}", first.join(", ")),
    }
}

/// What a test through one place came to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Tested {
    pub notification: String,
    /// `email`, `phone`, or the notification's name.
    pub place: String,
    pub ok: bool,
    /// Why not, in the words of the mail server or the push service.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

/// What a test through moi's alerts is titled, where the place has a title moi can give.
pub const TEST_TITLE: &str = "moi: test of where alerts go";

/// A notification's settings for one test, titled as moi's: Kuma's test fills a subject of its own
/// with words for a monitor that is not there. An email's subject and a push through ntfy's title can
/// be given (the settings Kuma keeps are not changed: these go with the test only).
fn titled(kind: &str, settings: &Value) -> Value {
    let mut settings = settings.clone();
    match kind {
        "smtp" => settings["customSubject"] = json!(TEST_TITLE),
        // one of the user's own
        "ntfy" => {
            settings["ntfyUseTemplate"] = json!(true);
            settings["ntfyCustomTitle"] = json!(TEST_TITLE);
        }
        _ => {}
    }
    settings
}

/// Send Kuma's test message through each of these notifications, by name. A name Kuma does not have
/// is a failed test, not a skipped one.
pub fn test(kuma: &mut Kuma, names: &[String]) -> Result<Vec<Tested>, String> {
    let have: Vec<Notification> = kuma.notifications()?;
    let mut out = Vec::new();
    for name in names {
        let Some(notification) = have.iter().find(|n| n.name == *name) else {
            out.push(Tested {
                notification: name.clone(),
                place: format!("\"{name}\""),
                ok: false,
                error: Some("Uptime Kuma has no notification of this name".to_string()),
            });
            continue;
        };
        let result = kuma.test_notification(&titled(&notification.kind, &notification.config));
        out.push(Tested {
            notification: name.clone(),
            place: place(&notification.kind, name),
            ok: result.is_ok(),
            error: result.err(),
        });
    }
    Ok(out)
}

/// The address a watchdog monitor pings, tried once: `None` when it answers as a ping address does.
pub fn try_ping(host: &Arc<dyn Host>, url: &str) -> Option<String> {
    if !(url.starts_with("https://") || url.starts_with("http://")) {
        return Some("it is not an address (one starts with https://)".to_string());
    }
    let client = crate::net::Client::new(Arc::clone(host)).with_timeout(std::time::Duration::from_secs(20));
    match client.send("GET", url, &[], None) {
        Ok(response) if response.is_success() => None,
        Ok(response) => Some(format!("it answers HTTP {}", response.status)),
        Err(e) => Some(e.to_string()),
    }
}
