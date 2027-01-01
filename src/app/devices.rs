//! Who may use the app: the browsers that are signed in, the devices that ring, and the tokens that the
//! iPhone app or a script comes with.
//!
//! Spec: ARCHITECTURE.md § The app (Getting in). A cookie and a token are kept as their hash only. A
//! browser stays signed in until it was not used for `[app] signed_in`, a token until it is stopped.

use crate::host::Host;
use crate::mcp::store::{hash, random};
use crate::state::db::Db;
use rusqlite::OptionalExtension;

/// What every token of moi's begins with.
pub const TOKEN: &str = "moi_";

/// A signed-in browser.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Session {
    pub hash: String,
    /// What it is: `iPhone`, `Mac`.
    pub device: String,
    /// Which browser: `Safari`; `moi` where it is on the Home Screen; nothing where that is not known.
    pub browser: String,
    /// The passkey it signed in with; none: the passcode.
    pub passkey: Option<String>,
    pub made: i64,
    pub used: i64,
}

impl Session {
    /// What the user knows it by: `Safari on iPhone`.
    #[must_use]
    pub fn name(&self) -> String {
        if self.browser.is_empty() { self.device.clone() } else { format!("{} on {}", self.browser, self.device) }
    }

    /// What it is called in an address: part of its hash, which opens nothing.
    #[must_use]
    pub fn id(&self) -> &str {
        &self.hash[..12]
    }
}

fn session_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Session> {
    Ok(Session {
        hash: r.get(0)?,
        device: r.get(1)?,
        browser: r.get(2)?,
        passkey: r.get(3)?,
        made: r.get(4)?,
        used: r.get(5)?,
    })
}

/// Sign a browser in: the cookie it keeps, and what is kept of it here.
///
/// # Errors
/// When there are no random bytes, or moi.db cannot be written.
pub fn sign_in(
    host: &dyn Host,
    db: &Db,
    agent: &str,
    passkey: Option<&str>,
    now: i64,
) -> Result<(String, Session), String> {
    let cookie = random(host, 32).map_err(|e| e.to_string())?;
    let session = Session {
        hash: hash(&cookie),
        device: named(agent).into(),
        browser: browser(agent).into(),
        passkey: passkey.map(str::to_string),
        made: now,
        used: now,
    };
    db.conn()
        .execute(
            "INSERT INTO app_sessions (hash, device, browser, passkey, made, used) VALUES (?1, ?2, ?3, ?4, ?5, ?5)",
            (&session.hash, &session.device, &session.browser, &session.passkey, now),
        )
        .map_err(|e| e.to_string())?;
    Ok((cookie, session))
}

/// The browser a cookie belongs to, if it was used within `days`. Using it counts.
///
/// # Errors
/// When moi.db cannot say it, which is not that it is nobody's.
pub fn session(db: &Db, cookie: &str, days: u64, now: i64) -> rusqlite::Result<Option<Session>> {
    let oldest = now - i64::try_from(days).unwrap_or(30) * 86_400;
    let found = db
        .conn()
        .query_row(
            "SELECT hash, device, browser, passkey, made, used FROM app_sessions WHERE hash = ?1 AND used > ?2",
            (hash(cookie), oldest),
            session_of,
        )
        .optional()?;
    let Some(found) = found else { return Ok(None) };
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
    Ok(Some(found))
}

/// Every signed-in browser, the one used last first.
#[must_use]
pub fn sessions(db: &Db) -> Vec<Session> {
    db.conn()
        .prepare("SELECT hash, device, browser, passkey, made, used FROM app_sessions ORDER BY used DESC")
        .and_then(|mut s| s.query_map([], session_of).map(|rows| rows.flatten().collect()))
        .unwrap_or_default()
}

/// The browser of an old cookie has a new one: what rings on it goes along.
pub fn moved(db: &Db, old: &str, cookie: &str) {
    let _ = db.conn().execute("UPDATE app_devices SET session = ?2 WHERE session = ?1", (old, hash(cookie)));
    let _ = db.conn().execute("DELETE FROM app_sessions WHERE hash = ?1", [old]);
}

/// Sign a browser out: its cookie is worth nothing, and it doesn't ring any more.
///
/// # Errors
/// When moi.db cannot be written: it is still signed in.
pub fn sign_out(db: &Db, session: &str) -> Result<(), String> {
    let out = db.conn().execute("DELETE FROM app_sessions WHERE hash = ?1", [session]);
    out.map_err(|e| format!("nobody was signed out: {e}"))?;
    let _ = db.conn().execute("DELETE FROM app_devices WHERE session = ?1", [session]);
    Ok(())
}

/// Sign every browser out.
///
/// # Errors
/// When moi.db cannot be written: they are still signed in.
pub fn sign_out_all(db: &Db) -> Result<(), String> {
    let out = db.conn().execute_batch("BEGIN; DELETE FROM app_devices; DELETE FROM app_sessions; COMMIT;");
    out.map_err(|e| {
        let _ = db.conn().execute_batch("ROLLBACK");
        format!("nobody was signed out: {e}")
    })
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

/// Which browser it is, from how it names itself. On an iPhone's Home Screen it names none: that is moi.
#[must_use]
pub fn browser(agent: &str) -> &'static str {
    let known = [
        ("Edg", "Edge"),
        ("FxiOS", "Firefox"),
        ("Firefox", "Firefox"),
        ("CriOS", "Chrome"),
        ("Chrome", "Chrome"),
        ("Safari/", "Safari"),
    ];
    let found = known.iter().find(|(word, _)| agent.contains(word)).map(|(_, name)| *name);
    found.unwrap_or(if agent.contains("iPhone") || agent.contains("iPad") { "moi" } else { "" })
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

// ------------------------------------------------------------------------------- tokens

/// A token: what the iPhone app or a script comes with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub id: String,
    pub name: String,
    /// How it begins, which is what is shown of it.
    pub starts: String,
    pub made: i64,
    pub used: Option<i64>,
}

const TOKENS: &str = "SELECT id, name, starts, made, used FROM app_tokens";

fn token_of(r: &rusqlite::Row<'_>) -> rusqlite::Result<Token> {
    Ok(Token { id: r.get(0)?, name: r.get(1)?, starts: r.get(2)?, made: r.get(3)?, used: r.get(4)? })
}

#[must_use]
pub fn tokens(db: &Db) -> Vec<Token> {
    db.conn()
        .prepare(&format!("{TOKENS} ORDER BY made, id"))
        .and_then(|mut s| s.query_map([], token_of).map(|rows| rows.flatten().collect()))
        .unwrap_or_default()
}

/// Make a token for something the user names: the token itself, which is told once.
///
/// # Errors
/// When there are no random bytes, or moi.db cannot be written.
pub fn make_token(host: &dyn Host, db: &Db, name: &str, now: i64) -> Result<(Token, String), String> {
    let name: String = name.chars().filter(|c| !c.is_control()).take(60).collect();
    let name = if name.trim().is_empty() { "iPhone app".to_string() } else { name.trim().to_string() };
    let id = random(host, 9).map_err(|e| e.to_string())?;
    let token = format!("{TOKEN}{}", random(host, 32).map_err(|e| e.to_string())?);
    let starts = token[..TOKEN.len() + 4].to_string();
    db.conn()
        .execute(
            "INSERT INTO app_tokens (id, name, hash, starts, made) VALUES (?1, ?2, ?3, ?4, ?5)",
            (&id, &name, hash(&token), &starts, now),
        )
        .map_err(|e| e.to_string())?;
    Ok((Token { id, name, starts, made: now, used: None }, token))
}

/// Which token this is. Using it counts.
///
/// # Errors
/// When moi.db cannot say it, which is not that it is none: an app forgets a token that is refused.
pub fn token(db: &Db, token: &str, now: i64) -> rusqlite::Result<Option<Token>> {
    let hash = hash(token);
    let found = db.conn().query_row(&format!("{TOKENS} WHERE hash = ?1"), [&hash], token_of).optional()?;
    let Some(found) = found else { return Ok(None) };
    if found.used.is_none_or(|used| now - used > 60) {
        let _ = db.conn().execute("UPDATE app_tokens SET used = ?2 WHERE hash = ?1", (&hash, now));
    }
    Ok(Some(found))
}

/// Stop a token: whatever comes with it is shut out from here on. Whether there was one.
///
/// # Errors
/// When moi.db cannot be written: it goes on.
pub fn remove_token(db: &Db, id: &str) -> Result<bool, String> {
    let there = db.conn().execute("DELETE FROM app_tokens WHERE id = ?1", [id]);
    let there = there.map_err(|e| format!("the token was not stopped, and still works: {e}"))?;
    // the iPhones of its app ring no more: without their token nothing finds them, whatever becomes of this
    let _ = db.conn().execute("DELETE FROM app_phones WHERE app = ?1", [id]);
    Ok(there > 0)
}
