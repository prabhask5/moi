//! The passcode: 6 to 12 digits that open moi's app everywhere, and answer for what is risky.
//!
//! Spec: ARCHITECTURE.md § The app (Getting in). It is kept as its Argon2id hash, a PHC string
//! (`$argon2id$v=19$m=65536,t=3,p=1$<salt>$<hash>`), so that what is kept says how it was made, with how
//! many digits it has, because the last one sends it. After five wrong tries moi takes none for 30
//! seconds, and after each further one twice as long, up to an hour. Everybody's tries count together,
//! because anybody can reach the page, and a restart forgets none of them.

use std::sync::{Mutex, PoisonError};

use argon2::{Algorithm, Argon2, Params, Version};
use rusqlite::OptionalExtension;

use crate::host::Host;
use crate::mcp::b64;
use crate::state::db::Db;

/// How many digits it has.
pub const LEAST: usize = 6;
pub const MOST: usize = 12;
/// The first wrong tries cost nothing.
pub const FREE: i64 = 5;
const FIRST_WAIT: i64 = 30;
const LONGEST_WAIT: i64 = 3600;

/// How long nobody's try is taken after so many wrong ones in a row, in seconds.
#[must_use]
pub fn wait_after(wrong: i64) -> i64 {
    if wrong < FREE { 0 } else { (FIRST_WAIT << (wrong - FREE).min(20)).min(LONGEST_WAIT) }
}

/// Whether it can be a passcode.
#[must_use]
pub fn is_one(typed: &str) -> bool {
    (LEAST..=MOST).contains(&typed.len()) && typed.bytes().all(|b| b.is_ascii_digit())
}

/// What is known of the passcode without knowing it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Shape {
    pub digits: usize,
    /// Until when no try is taken.
    pub wait: Option<i64>,
}

/// The passcode there is; `None` where none was chosen yet.
#[must_use]
pub fn shape(db: &Db, now: i64) -> Option<Shape> {
    db.conn()
        .query_row("SELECT digits, locked_until FROM mcp_secrets WHERE name = 'passcode'", [], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, Option<i64>>(1)?))
        })
        .ok()
        .map(|(digits, until)| Shape {
            digits: usize::try_from(digits).unwrap_or(LEAST),
            wait: until.filter(|until| *until > now),
        })
}

/// Which passcode it is, for a device that checks its own lock: another one each time one is chosen, and
/// nothing that helps to guess it.
#[must_use]
pub fn mark(db: &Db) -> Option<String> {
    let hash =
        db.conn().query_row("SELECT value FROM mcp_secrets WHERE name = 'passcode'", [], |r| r.get::<_, String>(0));
    hash.ok().map(|h| crate::mcp::store::hash(&h)[..12].to_string())
}

/// Why a try did not open anything.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum No {
    /// moi.db could not be read or written.
    Failed(String),
    /// The new one is none that can be.
    Misfit(String),
    /// Whoever sent it may not ask any more: their token was stopped. It is no try.
    Stopped,
    /// Nobody chose one yet.
    None,
    Wrong,
    /// No try is taken until then: too many were wrong.
    Wait {
        until: i64,
        wrong: Wrong,
    },
}

/// What the try was that is answered with a wait.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Wrong {
    /// It came too early, and was not looked at.
    Early,
    /// It was wrong, and the first one that costs a wait.
    First,
    /// It was wrong, and made the wait longer.
    Again,
}

/// Try a passcode. `asks`: whether whoever sent it may still ask, which is looked at right before and right
/// after: a try takes its time, and waits for those before it.
///
/// # Errors
/// When it is not the one, or none is taken now.
pub fn check(db: &Db, typed: &str, now: i64, asks: Asks<'_>) -> Result<(), No> {
    let seen = kept(db)?.map(|(hash, _)| hash);
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    tried(db, typed, now, asks, seen.as_deref())
}

/// The one there is, as it is kept, with its wrong tries.
fn kept(db: &Db) -> Result<Option<(String, i64)>, No> {
    db.conn()
        .query_row("SELECT value, tries FROM mcp_secrets WHERE name = 'passcode'", [], |r| Ok((r.get(0)?, r.get(1)?)))
        .optional()
        .map_err(|e| No::Failed(e.to_string()))
}

/// Whether whoever sent something may still ask; nobody can say it: why.
pub type Asks<'a> = &'a dyn Fn() -> Result<bool, String>;

/// One at a time: tries that come together are counted one after another, and a passcode is changed in
/// its turn among them.
static ONE: Mutex<()> = Mutex::new(());

fn may(asks: Asks<'_>) -> Result<(), No> {
    if asks().map_err(No::Failed)? { Ok(()) } else { Err(No::Stopped) }
}

/// Keep another passcode, in one turn: whoever asks is looked at once more after the slow part, and
/// `typed`, where the one there is proved it, is held to the one there is now.
///
/// # Errors
/// As [`check`], and when it is none that can be.
pub fn change(host: &dyn Host, db: &Db, typed: Option<&str>, new: &str, now: i64, asks: Asks<'_>) -> Result<(), No> {
    let seen = kept(db)?.map(|(hash, _)| hash);
    let made = made(host, new).map_err(No::Misfit)?;
    let _one = ONE.lock().unwrap_or_else(PoisonError::into_inner);
    if let Some(typed) = typed {
        tried(db, typed, now, asks, seen.as_deref())?;
    }
    may(asks)?;
    keep(db, &made, new.len()).map_err(No::Failed)
}

/// `seen`: the hash of the one there was when it was sent. What was right then is no wrong try: another was
/// chosen while it waited for its turn.
fn tried(db: &Db, typed: &str, now: i64, asks: Asks<'_>, seen: Option<&str>) -> Result<(), No> {
    // whoever waited for their turn here may have been shut out meanwhile
    may(asks)?;
    let c = db.conn();
    let (kept, wrong) = kept(db)?.ok_or(No::None)?;
    if let Some(until) = shape(db, now).and_then(|s| s.wait) {
        return Err(No::Wait { until, wrong: Wrong::Early });
    }
    if seen.is_some_and(|was| was != kept && !verify(&kept, typed) && verify(was, typed)) {
        may(asks)?;
        return Err(No::Wrong);
    }
    // counted before it is looked at: one that ends moi in the middle was a try too
    let wrong = wrong + 1;
    let wait = wait_after(wrong);
    let until = (wait > 0).then_some(now + wait);
    let set = "UPDATE mcp_secrets SET tries = ?1, locked_until = ?2 WHERE name = 'passcode'";
    c.execute(set, (wrong, until)).map_err(|e| No::Failed(e.to_string()))?;
    let right = is_one(typed) && verify(&kept, typed);
    if let Err(no) = may(asks) {
        let _ = c.execute(set, (wrong - 1, None::<i64>));
        return Err(no);
    }
    if right {
        let _ = c.execute(set, (0, None::<i64>));
        return Ok(());
    }
    let first = if wrong == FREE { Wrong::First } else { Wrong::Again };
    Err(until.map_or(No::Wrong, |until| No::Wait { until, wrong: first }))
}

/// Keep a new passcode; the wrong tries at the one before are forgotten with it.
///
/// # Errors
/// When it is not 6 to 12 digits, or cannot be stored.
pub fn set(host: &dyn Host, db: &Db, passcode: &str) -> Result<(), String> {
    keep(db, &made(host, passcode)?, passcode.len())
}

fn made(host: &dyn Host, passcode: &str) -> Result<String, String> {
    if !is_one(passcode) {
        return Err("a passcode is 6 to 12 digits".into());
    }
    let salt = host.random_bytes(16).map_err(|e| e.to_string())?;
    hash(passcode, &salt)
}

fn keep(db: &Db, hash: &str, digits: usize) -> Result<(), String> {
    let digits = i64::try_from(digits).unwrap_or(0);
    db.conn()
        .execute(
            "INSERT INTO mcp_secrets (name, value, tries, digits) VALUES ('passcode', ?1, 0, ?2)
             ON CONFLICT(name) DO UPDATE SET value = ?1, digits = ?2, tries = 0, locked_until = NULL",
            (hash, digits),
        )
        .map(|_| ())
        .map_err(|e| e.to_string())
}

const MEMORY_KIB: u32 = 64 * 1024;
const PASSES: u32 = 3;
const LANES: u32 = 1;
const LEN: usize = 32;

/// The hash of `passcode` with `salt`, of 8 bytes or more.
///
/// # Errors
/// When the salt is shorter.
pub fn hash(passcode: &str, salt: &[u8]) -> Result<String, String> {
    let hash = derive(passcode, salt, (MEMORY_KIB, PASSES, LANES), LEN).ok_or("the passcode could not be hashed")?;
    let plain = |data: &[u8]| b64::encode(data).trim_end_matches('=').to_string();
    Ok(format!("$argon2id$v=19$m={MEMORY_KIB},t={PASSES},p={LANES}${}${}", plain(salt), plain(&hash)))
}

/// Whether `passcode` is the one `kept` was made from. A text that is no such hash is nobody's.
pub fn verify(kept: &str, passcode: &str) -> bool {
    let parts: Vec<&str> = kept.split('$').collect();
    let ["", "argon2id", "v=19", params, salt, want] = parts[..] else { return false };
    let mut fields = params.split(',');
    let mut field = |name: &str| fields.next()?.strip_prefix(name)?.parse::<u32>().ok();
    let (Some(memory), Some(passes), Some(lanes)) = (field("m="), field("t="), field("p=")) else { return false };
    // bounds what a damaged entry can cost
    if memory > 1024 * 1024 || passes > 16 || lanes > 16 {
        return false;
    }
    let (Ok(salt), Ok(want)) = (b64::decode(salt), b64::decode(want)) else { return false };
    if want.len() < 16 {
        return false;
    }
    let Some(got) = derive(passcode, &salt, (memory, passes, lanes), want.len()) else { return false };
    // every byte is compared, whatever the outcome
    got.iter().zip(&want).fold(0u8, |differs, (a, b)| differs | (a ^ b)) == 0
}

fn derive(passcode: &str, salt: &[u8], (memory, passes, lanes): (u32, u32, u32), len: usize) -> Option<Vec<u8>> {
    let params = Params::new(memory, passes, lanes, Some(len)).ok()?;
    let mut out = vec![0u8; len];
    Argon2::new(Algorithm::Argon2id, Version::V0x13, params)
        .hash_password_into(passcode.as_bytes(), salt, &mut out)
        .ok()?;
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::{hash, is_one, verify, wait_after};

    #[test]
    fn a_passcode_is_known_by_its_hash_and_nothing_else_is() {
        let kept = hash("402711", b"FAKEsaltFAKEsalt").unwrap_or_default();
        assert!(kept.starts_with("$argon2id$v=19$m=65536,t=3,p=1$RkFLRXNhbHRGQUtFc2FsdA$"), "{kept}");
        assert!(verify(&kept, "402711"));
        assert!(!verify(&kept, "402712"));
        for damaged in ["", "402711", "$argon2id$v=19$m=65536,t=3,p=1$RkFL$", &kept.replace("t=3", "t=99")] {
            assert!(!verify(damaged, "402711"), "{damaged}");
        }
    }

    #[test]
    fn five_tries_are_free_then_the_wait_doubles_up_to_an_hour() {
        let waits: Vec<i64> = (0..16).map(wait_after).collect();
        assert_eq!(waits[..5], [0; 5]);
        assert_eq!(waits[5..13], [30, 60, 120, 240, 480, 960, 1920, 3600]);
        assert_eq!((waits[15], wait_after(i64::MAX)), (3600, 3600));
        assert!(is_one("123456") && is_one("123456789012"));
        assert!(!is_one("12345") && !is_one("1234567890123") && !is_one("12345a") && !is_one("１２３４５６"));
    }
}
