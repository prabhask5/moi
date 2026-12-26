//! Who may use the app: the browsers that are signed in, the devices that ring, and the apps that were
//! let in with a token of their own.
//!
//! Spec: ARCHITECTURE.md § The app (Getting in). A cookie, a token and what pairs an app are kept as
//! their hash only. A browser stays signed in until it was not used for `[app] signed_in`; an app is
//! let in once, after the user compared six signs, and until they take it away.

use serde_json::{Value, json};
use sha2::Digest;

use crate::host::Host;
use crate::mcp::store::{hash, random};
use crate::state::db::Db;

/// How long an app may ask to be let in, and fetch its token after the yes.
pub const PAIRING: i64 = 10 * 60;
/// How long the PIN that signed a browser in also answers for what is sensitive.
pub const PIN_FOR: i64 = 10 * 60;

/// A signed-in browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub hash: String,
    /// What it is: `iPhone`, `Mac`.
    pub device: String,
    /// The passkey it signed in with; none: the PIN.
    pub passkey: Option<String>,
    pub made: i64,
    pub used: i64,
}

/// Sign a browser in: the cookie it keeps.
///
/// # Errors
/// When there are no random bytes, or moi.db cannot be written.
pub fn sign_in(host: &dyn Host, db: &Db, device: &str, passkey: Option<&str>, now: i64) -> Result<String, String> {
    let cookie = random(host, 32).map_err(|e| e.to_string())?;
    db.conn()
        .execute(
            "INSERT INTO app_sessions (hash, device, passkey, made, used) VALUES (?1, ?2, ?3, ?4, ?4)",
            (hash(&cookie), device, passkey, now),
        )
        .map_err(|e| e.to_string())?;
    Ok(cookie)
}

/// The browser a cookie belongs to, if it was used within `days`. Using it counts.
pub fn session(db: &Db, cookie: &str, days: u64, now: i64) -> Option<Session> {
    let oldest = now - i64::try_from(days).unwrap_or(30) * 86_400;
    let found = db
        .conn()
        .query_row(
            "SELECT hash, device, passkey, made, used FROM app_sessions WHERE hash = ?1 AND used > ?2",
            (hash(cookie), oldest),
            |r| {
                Ok(Session { hash: r.get(0)?, device: r.get(1)?, passkey: r.get(2)?, made: r.get(3)?, used: r.get(4)? })
            },
        )
        .ok()?;
    if now - found.used > 300 {
        let c = db.conn();
        let _ = c.execute("UPDATE app_sessions SET used = ?2 WHERE hash = ?1", (&found.hash, now));
        // those that were not used for so long are gone, with what rang on them
        let _ = c.execute(
            "DELETE FROM app_devices WHERE session IN (SELECT hash FROM app_sessions WHERE used <= ?1)",
            [oldest],
        );
        let _ = c.execute("DELETE FROM app_sessions WHERE used <= ?1", [oldest]);
    }
    Some(found)
}

/// Every signed-in browser, the one used last first.
#[must_use]
pub fn sessions(db: &Db) -> Vec<Session> {
    db.conn()
        .prepare("SELECT hash, device, passkey, made, used FROM app_sessions ORDER BY used DESC")
        .and_then(|mut s| {
            s.query_map([], |r| {
                Ok(Session { hash: r.get(0)?, device: r.get(1)?, passkey: r.get(2)?, made: r.get(3)?, used: r.get(4)? })
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default()
}

/// The browser of an old cookie has a new one: what rings on it goes along.
pub fn moved(db: &Db, old: &str, cookie: &str) {
    let _ = db.conn().execute("UPDATE app_devices SET session = ?2 WHERE session = ?1", (old, hash(cookie)));
    let _ = db.conn().execute("DELETE FROM app_sessions WHERE hash = ?1", [old]);
}

/// Sign a browser out: its cookie is worth nothing, and it doesn't ring any more.
pub fn sign_out(db: &Db, session: &str) {
    let _ = db.conn().execute("DELETE FROM app_devices WHERE session = ?1", [session]);
    let _ = db.conn().execute("DELETE FROM app_sessions WHERE hash = ?1", [session]);
}

/// Sign out every browser that came in with a passkey that is removed.
pub fn passkey_gone(db: &Db, passkey: &str) {
    let of = "SELECT hash FROM app_sessions WHERE passkey = ?1";
    let _ = db.conn().execute(&format!("DELETE FROM app_devices WHERE session IN ({of})"), [passkey]);
    let _ = db.conn().execute("DELETE FROM app_sessions WHERE passkey = ?1", [passkey]);
}

/// What a device is called, from how its browser names itself.
#[must_use]
pub fn named(agent: &str) -> &'static str {
    [
        ("iPhone", "iPhone"),
        ("iPad", "iPad"),
        ("Macintosh", "Mac"),
        ("Android", "Android"),
        ("Windows", "Windows"),
        ("Linux", "Linux"),
    ]
    .iter()
    .find(|(word, _)| agent.contains(word))
    .map_or("A device", |(_, name)| name)
}

// ------------------------------------------------------------------------------- what rings

/// A device that gets pushes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Device {
    pub id: String,
    pub name: String,
    pub endpoint: String,
    /// Its keys, as its browser gave them (base64url).
    pub p256dh: String,
    pub auth: String,
    pub session: String,
    /// Whether it wants to hear that something is down.
    pub down: bool,
    pub pushed: Option<i64>,
    pub failed: Option<i64>,
}

impl Device {
    /// A push reached it, the last one too, and it wants to hear when something is down.
    #[must_use]
    pub fn rings(&self) -> bool {
        self.down && self.pushed.is_some() && self.failed.is_none()
    }
}

/// Every device that asked for pushes, the first one first.
#[must_use]
pub fn all(db: &Db) -> Vec<Device> {
    db.conn()
        .prepare(
            "SELECT id, name, endpoint, p256dh, auth, session, down, pushed, failed FROM app_devices ORDER BY made, id",
        )
        .and_then(|mut s| {
            s.query_map([], |r| {
                Ok(Device {
                    id: r.get(0)?,
                    name: r.get(1)?,
                    endpoint: r.get(2)?,
                    p256dh: r.get(3)?,
                    auth: r.get(4)?,
                    session: r.get(5)?,
                    down: r.get(6)?,
                    pushed: r.get(7)?,
                    failed: r.get(8)?,
                })
            })
            .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default()
}

// ------------------------------------------------------------------------- apps let in

/// An app that was let in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub id: String,
    pub name: String,
    pub used: Option<i64>,
}

#[must_use]
pub fn tokens(db: &Db) -> Vec<Token> {
    db.conn()
        .prepare("SELECT id, name, used FROM app_tokens ORDER BY made")
        .and_then(|mut s| {
            s.query_map([], |r| Ok(Token { id: r.get(0)?, name: r.get(1)?, used: r.get(2)? }))
                .map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default()
}

/// The app a token belongs to. Using it counts.
pub fn token(db: &Db, token: &str, now: i64) -> Option<Token> {
    let hash = hash(token);
    let found = db
        .conn()
        .query_row("SELECT id, name, used FROM app_tokens WHERE hash = ?1", [&hash], |r| {
            Ok(Token { id: r.get(0)?, name: r.get(1)?, used: r.get(2)? })
        })
        .ok()?;
    if found.used.is_none_or(|used| now - used > 60) {
        let _ = db.conn().execute("UPDATE app_tokens SET used = ?2 WHERE hash = ?1", (&hash, now));
    }
    Some(found)
}

/// Take an app's token away.
pub fn remove_token(db: &Db, id: &str) -> bool {
    db.conn().execute("DELETE FROM app_tokens WHERE id = ?1", [id]).is_ok_and(|n| n > 0)
}

/// The pictures the six signs are drawn from, in the order `asking.js` has them.
pub const SIGNS: [&str; 16] = [
    "phone", "key", "lock", "pencil", "match", "loupe", "scissors", "envelope", "plug", "bell", "computer", "sign",
    "tag", "door", "bulb", "safe",
];

/// The six signs of an app that asks to be let in: both sides work them out from the challenge, so two
/// that differ are not the same app.
#[must_use]
pub fn signs(challenge: &str) -> Vec<&'static str> {
    let digest = sha2::Sha256::digest(format!("moi signs {challenge}").as_bytes());
    digest.iter().take(6).map(|b| SIGNS[usize::from(*b) % SIGNS.len()]).collect()
}

/// A challenge is the SHA-256 of what the app keeps to itself, as base64url.
fn is_challenge(text: &str) -> bool {
    text.len() == 43 && text.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

/// An app asks to be let in: what the page shows of it.
///
/// # Errors
/// When what it sent is not how an app asks.
pub fn asks(db: &Db, name: &str, challenge: &str, now: i64) -> Result<Value, String> {
    if !is_challenge(challenge) {
        return Err("this app's request is not right: open it again from the app".into());
    }
    let name: String = name.chars().filter(|c| !c.is_control()).take(40).collect();
    let name = if name.trim().is_empty() { "An app".to_string() } else { name.trim().to_string() };
    let c = db.conn();
    let _ = c.execute("DELETE FROM app_pairs WHERE until <= ?1", [now]);
    // one that was answered stays answered: the page read again shows the same
    c.execute(
        "INSERT OR IGNORE INTO app_pairs (challenge, name, until) VALUES (?1, ?2, ?3)",
        (challenge, &name, now + PAIRING),
    )
    .map_err(|e| e.to_string())?;
    let (name, answer): (String, Option<String>) = c
        .query_row("SELECT name, answer FROM app_pairs WHERE challenge = ?1", [challenge], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .map_err(|e| e.to_string())?;
    let state = match answer.as_deref() {
        Some("yes") => "in",
        Some(_) => "no",
        None => "asks",
    };
    Ok(json!({ "id": challenge, "name": name, "state": state, "signs": signs(challenge) }))
}

/// The user's answer to an app that asks.
///
/// # Errors
/// When it no longer waits.
pub fn answer(db: &Db, challenge: &str, yes: bool, now: i64) -> Result<(), String> {
    let n = db
        .conn()
        .execute(
            "UPDATE app_pairs SET answer = ?2, until = ?3 WHERE challenge = ?1 AND answer IS NULL AND until > ?4",
            (challenge, if yes { "yes" } else { "no" }, now + PAIRING, now),
        )
        .map_err(|e| e.to_string())?;
    if n == 1 { Ok(()) } else { Err("that app no longer waits: open it again from the app".into()) }
}

/// The app fetches its token with what it kept to itself: once, after the yes. `None` while the user
/// has not answered.
///
/// # Errors
/// When nobody let it in.
pub fn fetch(host: &dyn Host, db: &Db, verifier: &str, now: i64) -> Result<Option<(String, String)>, String> {
    if !(43..=128).contains(&verifier.len()) {
        return Err("not let in".into());
    }
    let challenge = crate::mcp::b64::url(&sha2::Sha256::digest(verifier.as_bytes()));
    let c = db.conn();
    let found: Option<(String, Option<String>)> = c
        .query_row("SELECT name, answer FROM app_pairs WHERE challenge = ?1 AND until > ?2", (&challenge, now), |r| {
            Ok((r.get(0)?, r.get(1)?))
        })
        .ok();
    let Some((name, answer)) = found else { return Err("not let in".into()) };
    match answer.as_deref() {
        None => Ok(None),
        Some("yes") => {
            let (id, token) =
                (random(host, 9).map_err(|e| e.to_string())?, random(host, 32).map_err(|e| e.to_string())?);
            // the pair is gone before the token exists, so it is given once
            if c.execute("DELETE FROM app_pairs WHERE challenge = ?1", [&challenge]).unwrap_or(0) != 1 {
                return Err("not let in".into());
            }
            c.execute(
                "INSERT INTO app_tokens (id, name, hash, made) VALUES (?1, ?2, ?3, ?4)",
                (&id, &name, hash(&token), now),
            )
            .map_err(|e| e.to_string())?;
            Ok(Some((name, token)))
        }
        Some(_) => Err("not let in".into()),
    }
}
