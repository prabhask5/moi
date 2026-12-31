//! The context link of a server with moi's app: one address that stays, and shows CONTEXT.md for a while
//! after each time it was copied, with an ending that is new each time.
//!
//! Spec: ARCHITECTURE.md § Context (The context link). Everything of it is in moi.db: the word in the
//! address, the copy it shows, until when, and how often it was read. The copy is a masked CONTEXT.md, as
//! it was when the link was copied, and is gone as soon as its time is up.

use std::sync::Arc;

use super::share::{Active, Shared, fail, rfc3339};
use crate::config::{Config, Dur};
use crate::error::Error;
use crate::host::{self, Host};
use crate::mcp::http::Response;
use crate::mcp::{b64, store};
use crate::redact::Masker;
use crate::state::StateDir;
use crate::state::db::Db;

/// What the address ends in: [`Link`].
const LINK: &str = "context_link";
/// The copy it shows while it is open.
const COPY: &str = "context_link_copy";
/// How often the copy was read.
const READ: &str = "context_link_read";

/// The link as moi.db keeps it.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Link {
    /// The word nobody can guess, 22 characters.
    pub word: String,
    /// When it was copied last; 0 where it never was.
    pub made: i64,
    /// Until when it shows the copy, or showed it.
    pub until: i64,
}

/// The app's address where it has one: there the link is a name of its own, and needs no bucket.
#[must_use]
pub fn place(config: &Config) -> Option<String> {
    config.app.enabled.then(|| crate::mcp::app::name_of(config)).flatten().map(|name| format!("https://{name}"))
}

/// The link, once there is one.
#[must_use]
pub fn now(db: &Db) -> Option<Link> {
    serde_json::from_str::<Link>(&db.setting(LINK)?).ok().filter(|l| !l.word.is_empty())
}

/// The address as a plan names it: a chat that waits for a yes does not have the link yet.
#[must_use]
pub fn hidden(place: &str) -> String {
    format!("{place}/context/{}", crate::redact::MASK)
}

impl Link {
    /// Its whole address. The ending is of the moment it was copied last: what fetches pages for an AI chat keeps
    /// what an address answered, "closed" included, and gives that again for as long as the address is the same.
    /// It needs a name and a value, since an ending without a value is dropped by some of them.
    #[must_use]
    pub fn address(&self, place: &str) -> String {
        let address = format!("{place}/context/{}", self.word);
        if self.made > 0 { format!("{address}?v={}", self.made) } else { address }
    }

    /// Whether it shows something now.
    #[must_use]
    pub fn open(&self, now: i64) -> bool {
        self.until > now
    }

    /// What it is called where links are listed. The word itself would be the way in.
    #[must_use]
    pub fn id(&self) -> String {
        store::hash(&self.word)[..12].to_string()
    }
}

/// How often what it shows was read.
#[must_use]
pub fn read(db: &Db) -> i64 {
    db.setting(READ).and_then(|n| n.parse().ok()).unwrap_or(0)
}

fn keep(db: &Db, link: &Link) -> Result<(), Error> {
    let text = serde_json::to_string(link).map_err(|e| fail(e.to_string()))?;
    db.set_setting(LINK, &text);
    // what the page shows as the address has to be the one that is kept
    if now(db).as_ref() == Some(link) { Ok(()) } else { Err(fail("moi.db did not keep the link")) }
}

fn new_word(host: &dyn Host) -> Result<String, Error> {
    let random = host.random_bytes(16).map_err(|e| Error::host("cannot get random bytes for the link", e))?;
    Ok(b64::url(&random))
}

/// Put CONTEXT.md as it is now at the address, for `ttl` from now.
///
/// # Errors
/// When the time asked for is not allowed, or CONTEXT.md cannot be written.
pub fn open(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    db: &Db,
    masker: &Masker,
    ttl: Option<Dur>,
    place: &str,
) -> Result<Shared, Error> {
    let ttl = super::share::lasting(&config.context.share, ttl)?;
    let written = super::write(host.as_ref(), config, state, masker)?;
    let copy = host
        .read_to_string(&written.path)
        .map_err(|e| Error::host(format!("cannot read {}", written.path.display()), e))?;
    let made = host::unix_seconds(host.now());
    let word = match now(db) {
        Some(link) => link.word,
        None => new_word(host.as_ref())?,
    };
    let link = Link { word, made, until: made + i64::try_from(ttl.as_secs()).unwrap_or(0) };
    db.set_setting(COPY, &copy);
    db.set_setting(READ, "0");
    keep(db, &link)?;
    Ok(Shared {
        url: link.address(place),
        key: link.id(),
        expires: rfc3339(link.until),
        ttl: ttl.to_string(),
        lifecycle: None,
    })
}

/// End it now: the address stays, and shows nothing until it is copied again. Whether it was open.
///
/// # Errors
/// When moi.db does not keep it.
pub fn close(db: &Db, at: i64) -> Result<bool, Error> {
    db.unset_setting(COPY);
    let Some(link) = now(db).filter(|l| l.open(at)) else { return Ok(false) };
    keep(db, &Link { until: at, ..link })?;
    Ok(true)
}

/// Give it another address, closed: the one before never shows anything again.
///
/// # Errors
/// When moi.db does not keep it.
pub fn renew(host: &dyn Host, db: &Db) -> Result<Link, Error> {
    db.unset_setting(COPY);
    db.unset_setting(READ);
    let link = Link { word: new_word(host)?, ..Link::default() };
    keep(db, &link)?;
    Ok(link)
}

/// Remove the copy of a link whose time is up.
pub fn expire(db: &Db, at: i64) {
    if now(db).is_none_or(|l| !l.open(at)) && db.setting(COPY).is_some() {
        db.unset_setting(COPY);
    }
}

/// The link as one of the open ones.
#[must_use]
pub fn active(db: &Db, at: i64) -> Option<Active> {
    let link = now(db).filter(|l| l.open(at))?;
    Some(Active { key: link.id(), created: rfc3339(link.made), expires: rfc3339(link.until) })
}

/// Every link that is open: this one, and those from a bucket whose time is not up.
#[must_use]
pub fn all_open(db: &Db, at: i64) -> Vec<Active> {
    active(db, at).into_iter().chain(super::share::open_links(db, at)).collect()
}

/// What `/context/<word>` answers. An address that was never one, one that was replaced and one whose hour is
/// over all get the same page, so that nobody learns from it whether a guess was near.
#[must_use]
pub fn answer(db: &Db, at: i64, word: &str, head: bool) -> Response {
    // compared by their hashes: how long that takes says nothing of the word
    let ours = now(db).filter(|l| store::hash(&l.word) == store::hash(word) && l.open(at));
    let Some(copy) = ours.and_then(|_| db.setting(COPY)) else {
        expire(db, at);
        return crate::web::closed_link();
    };
    if !head {
        db.change_setting(READ, |n| Some((n.and_then(|n| n.parse::<i64>().ok()).unwrap_or(0) + 1).to_string()));
    }
    // plain text: a browser shows it, where it would save a file of Markdown
    Response::with(200, "text/plain; charset=utf-8", copy)
        .header("cache-control", "no-store")
        .header("x-robots-tag", "noindex, nofollow")
}
