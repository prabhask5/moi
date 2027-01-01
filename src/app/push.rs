//! Pushes to the devices that asked for them: Web Push, from moi itself, encrypted for each device.
//!
//! Spec: ARCHITECTURE.md § The app (Pushes). Apple's and Google's push services carry them and cannot
//! read them (RFC 8291); moi signs each with a key of its own (RFC 8292), so nobody else can push to
//! these devices. A push says what happened and which page to open, nothing more. A device whose push
//! service says that it is gone rings no more, and Settings says so.

use std::sync::Arc;
use std::time::Duration;

use ring::signature::{ECDSA_P256_SHA256_FIXED_SIGNING, EcdsaKeyPair, KeyPair};
use ring::{aead, agreement, rand};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::api::Who;
use super::devices::{self, Device};
use crate::context::share::hmac_sha256;
use crate::host::Host;
use crate::mcp::app::Here;
use crate::mcp::b64;
use crate::state::db::Db;

/// Where moi's own key for pushes is kept (`moi.db`, which only root reads).
const KEY: &str = "app.push_key";
/// The pushes sent lately (`moi.db`): what rang when nobody can say what it was.
const SENT: &str = "app.pushes";
const SENT_KEPT: usize = 30;
/// The push services browsers use. An address anywhere else is not one, and moi would only be made to
/// ask it.
const SERVICES: [&str; 4] =
    ["fcm.googleapis.com", ".push.apple.com", ".push.services.mozilla.com", ".notify.windows.com"];

/// What a push says.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Push {
    pub title: String,
    pub words: String,
    /// The page a tap opens (`/approve/…`).
    pub go: String,
    /// What it is about: a newer one takes its place on the lock screen.
    pub about: String,
    /// How long it is worth delivering, in seconds.
    pub lasts: i64,
    /// Whether it is lost when it is read late: on an iPhone it breaks through a Focus.
    #[serde(default)]
    pub urgent: bool,
}

/// The test: what a device gets to show that it rings.
#[must_use]
pub fn the_test() -> Push {
    Push {
        title: "moi".into(),
        words: "This is the test. It works.".into(),
        go: "/settings".into(),
        about: "test".into(),
        lasts: 300,
        urgent: false,
    }
}

fn key_pair(db: &Db) -> Result<EcdsaKeyPair, String> {
    let rng = rand::SystemRandom::new();
    let read = |text: &str| {
        let bytes = b64::decode(text).ok()?;
        EcdsaKeyPair::from_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &bytes, &rng).ok()
    };
    if let Some(pair) = db.setting(KEY).as_deref().and_then(read) {
        return Ok(pair);
    }
    let made = EcdsaKeyPair::generate_pkcs8(&ECDSA_P256_SHA256_FIXED_SIGNING, &rng)
        .map_err(|_| "moi's key for pushes could not be made")?;
    let text = b64::encode(made.as_ref());
    // two that make one at once keep the first
    db.change_setting(KEY, |have| Some(have.map_or(text, str::to_string)));
    db.setting(KEY).as_deref().and_then(read).ok_or_else(|| "moi's key for pushes could not be kept".into())
}

/// moi's own key, as a browser asks its push service with it, and an app its relay.
///
/// # Errors
/// It could not be made or kept.
pub fn public(db: &Db) -> Result<String, String> {
    key_pair(db).map(|pair| b64::url(pair.public_key().as_ref()))
}

/// `GET /api/push`: the key a browser asks its push service with.
pub fn key(here: &Here<'_>) -> Result<Value, String> {
    public(&here.db).map(|key| json!({ "key": key }))
}

/// Whether an address is one of a push service.
#[must_use]
pub fn is_service(endpoint: &str) -> bool {
    let Some(rest) = endpoint.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    !host.contains(['@', ':'])
        && SERVICES.iter().any(|s| {
            host == s.trim_start_matches('.') && !s.starts_with('.') || (s.starts_with('.') && host.ends_with(s))
        })
}

/// `POST /api/push`: this browser wants to ring. It is sent the test at once.
pub fn subscribe(here: &Here<'_>, who: &Who) -> Result<Value, String> {
    let session = who.session().ok_or("only a browser that is signed in rings")?;
    let body = here.req.json();
    let of = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let (endpoint, p256dh, auth) = (of(&body["endpoint"]), of(&body["keys"]["p256dh"]), of(&body["keys"]["auth"]));
    if !is_service(&endpoint) || endpoint.len() > 1024 {
        return Err("that is no push service moi knows".into());
    }
    if b64::from_url(&p256dh).is_none_or(|k| k.len() != 65) || b64::from_url(&auth).is_none_or(|k| k.len() != 16) {
        return Err("the browser's keys are not right".into());
    }
    let id = crate::mcp::store::random(here.host(), 9).map_err(|e| e.to_string())?;
    let name = devices::named(here.req.header("user-agent").unwrap_or_default());
    let c = here.db.conn();
    let _ = c.execute("DELETE FROM app_devices WHERE session = ?1 OR endpoint = ?2", (session, &endpoint));
    c.execute(
        "INSERT INTO app_devices (id, name, endpoint, p256dh, auth, session, made) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
        (&id, name, &endpoint, &p256dh, &auth, session, here.now),
    )
    .map_err(|e| e.to_string())?;
    let sent = test(&here.cx.host, &here.db, &here.party.origin, &id);
    here.cx.live.stir();
    sent.map(|()| json!({ "ok": true, "device": id }))
}

/// `DELETE /api/push`: this browser rings no more.
pub fn hush(here: &Here<'_>, who: &Who) -> Result<Value, String> {
    let session = who.session().ok_or("only a browser that is signed in rings")?;
    here.db
        .conn()
        .execute("DELETE FROM app_devices WHERE session = ?1", [session])
        .map_err(|e| format!("that was not kept: {e}"))?;
    here.cx.live.stir();
    Ok(json!({ "ok": true }))
}

/// `POST /api/rang`: the test arrived on this device.
pub fn rang(here: &Here<'_>, who: &Who) -> Result<Value, String> {
    let session = who.session().ok_or("only a browser that is signed in rings")?;
    let _ = here
        .db
        .conn()
        .execute("UPDATE app_devices SET pushed = ?2, failed = NULL WHERE session = ?1", (session, here.now));
    here.cx.live.stir();
    // what rang the phone before has nothing left to do; asking Uptime Kuma takes longer than the page waits
    let (cx, config) = (here.cx.clone(), here.loaded.config.clone());
    here.db.set_setting(crate::monitors::alerts::NTFY_LEAVES, "yes");
    std::thread::spawn(move || {
        let state = crate::state::StateDir::new(std::path::PathBuf::from(&config.state.dir));
        let Ok(db) = state.open_db(cx.host.as_ref()) else { return };
        // where Uptime Kuma did not answer, the next look at the monitors does it
        if crate::monitors::alerts::ntfy_leaves(&cx.host, &cx.paths, &config, &db).is_ok_and(|left| !left.is_empty()) {
            cx.live.stale(&[]);
        }
    });
    Ok(json!({ "ok": true }))
}

/// Send a device the test.
///
/// # Errors
/// When there is no such device, or its push service does not take it.
pub fn test(host: &Arc<dyn Host>, db: &Db, origin: &str, device: &str) -> Result<(), String> {
    let all = devices::all(db);
    let one = all.iter().find(|d| d.id == device).ok_or("that device doesn't ring any more")?;
    deliver(host, db, origin, one, &the_test(), 0)
}

/// The pushes sent lately, the last one last.
#[must_use]
pub fn sent(db: &Db) -> Vec<Push> {
    db.setting(SENT).and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
}

/// Send a push to every device that rings, `down` only to those that want to hear that something is
/// down; the names of those it went to. `needs` is the number on the app's icon.
pub fn send(host: &Arc<dyn Host>, db: &Db, origin: &str, push: &Push, down: bool, needs: usize) -> Vec<String> {
    noted(db, push);
    ring(host, db, origin, push, down, needs)
}

/// Put a push on the record of those sent lately.
pub fn noted(db: &Db, push: &Push) {
    db.change_json(SENT, |all: &mut Vec<Push>| {
        all.push(push.clone());
        let surplus = all.len().saturating_sub(SENT_KEPT);
        all.drain(..surplus);
    });
}

/// [`send`] of a push that is on the record already. Each device's push service has 10 seconds to answer.
pub fn ring(host: &Arc<dyn Host>, db: &Db, origin: &str, push: &Push, down: bool, needs: usize) -> Vec<String> {
    let all: Vec<Device> = devices::all(db).into_iter().filter(|d| !down || d.down).collect();
    all.iter().filter(|d| deliver(host, db, origin, d, push, needs).is_ok()).map(|d| d.name.clone()).collect()
}

fn deliver(host: &Arc<dyn Host>, db: &Db, origin: &str, to: &Device, push: &Push, needs: usize) -> Result<(), String> {
    let now = crate::host::unix_seconds(host.now());
    let body = json!({ "title": push.title, "words": push.words, "go": push.go, "about": push.about, "needs": needs });
    let sealed = seal(body.to_string().as_bytes(), &to.p256dh, &to.auth).ok_or("the push could not be sealed")?;
    let headers = vec![
        ("Authorization".to_string(), signed(db, origin, &to.endpoint, now)?),
        ("Content-Encoding".to_string(), "aes128gcm".to_string()),
        ("Content-Type".to_string(), "application/octet-stream".to_string()),
        ("TTL".to_string(), push.lasts.max(0).to_string()),
        ("Urgency".to_string(), "high".to_string()),
        // the same thing said again takes the place of the first, also where neither was delivered yet
        ("Topic".to_string(), topic(&push.about)),
    ];
    let client = crate::net::Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(10));
    let answer = client.send("POST", &to.endpoint, &headers, Some(&sealed));
    let c = db.conn();
    match answer {
        Ok(a) if a.is_success() => {
            let _ = c.execute("UPDATE app_devices SET pushed = ?2, failed = NULL WHERE id = ?1", (&to.id, now));
            Ok(())
        }
        // gone: the app was removed, or its notifications were turned off
        Ok(a) if matches!(a.status, 403 | 404 | 410) => {
            let _ = c.execute("UPDATE app_devices SET failed = IFNULL(failed, ?2) WHERE id = ?1", (&to.id, now));
            Err(format!("{} takes no pushes any more: turn them on again there", to.name))
        }
        Ok(a) => Err(format!("the push service answered {}", a.status)),
        Err(e) => Err(format!("the push service could not be reached: {e}")),
    }
}

/// What a push is about, as a push service takes it (RFC 8030): 32 signs at the most.
pub(super) fn topic(about: &str) -> String {
    crate::mcp::store::hash(about)[..32].to_string()
}

/// Who sends it (RFC 8292): a token for this push service, signed with moi's key.
pub(super) fn signed(db: &Db, origin: &str, endpoint: &str, now: i64) -> Result<String, String> {
    let pair = key_pair(db)?;
    let service: String = endpoint.splitn(4, '/').take(3).collect::<Vec<_>>().join("/");
    let head = b64::url(br#"{"typ":"JWT","alg":"ES256"}"#);
    let claims = b64::url(json!({ "aud": service, "exp": now + 12 * 3600, "sub": origin }).to_string().as_bytes());
    let text = format!("{head}.{claims}");
    let mark = pair.sign(&rand::SystemRandom::new(), text.as_bytes()).map_err(|_| "the push could not be signed")?;
    Ok(format!("vapid t={text}.{}, k={}", b64::url(mark.as_ref()), b64::url(pair.public_key().as_ref())))
}

/// Encrypt for one device (RFC 8291): only its browser, with the keys it made, reads it.
#[must_use]
pub fn seal(plain: &[u8], p256dh: &str, auth: &str) -> Option<Vec<u8>> {
    let rng = rand::SystemRandom::new();
    let theirs = b64::from_url(p256dh)?;
    let mine = agreement::EphemeralPrivateKey::generate(&agreement::ECDH_P256, &rng).ok()?;
    let my_public = mine.compute_public_key().ok()?;
    let peer = agreement::UnparsedPublicKey::new(&agreement::ECDH_P256, &theirs);
    let shared = agreement::agree_ephemeral(mine, &peer, <[u8]>::to_vec).ok()?;
    let salt: [u8; 16] = rand::generate(&rng).ok()?.expose();
    let (key, nonce) = keys(&shared, &b64::from_url(auth)?, &theirs, my_public.as_ref(), &salt);
    let mut sealed = plain.to_vec();
    // the last record, with nothing after it
    sealed.push(2);
    let key = aead::LessSafeKey::new(aead::UnboundKey::new(&aead::AES_128_GCM, &key).ok()?);
    key.seal_in_place_append_tag(aead::Nonce::assume_unique_for_key(nonce), aead::Aad::empty(), &mut sealed).ok()?;
    let mut out = salt.to_vec();
    out.extend(4096_u32.to_be_bytes());
    out.push(65);
    out.extend(my_public.as_ref());
    out.extend(sealed);
    Some(out)
}

/// The key and the nonce of a message, from what both sides know.
#[must_use]
pub fn keys(shared: &[u8], auth: &[u8], device: &[u8], sender: &[u8], salt: &[u8]) -> ([u8; 16], [u8; 12]) {
    let info = [b"WebPush: info\0".as_slice(), device, sender, &[1]].concat();
    let input = hmac_sha256(&hmac_sha256(auth, shared), &info);
    let start = hmac_sha256(salt, &input);
    let (key, nonce) = (
        hmac_sha256(&start, b"Content-Encoding: aes128gcm\0\x01"),
        hmac_sha256(&start, b"Content-Encoding: nonce\0\x01"),
    );
    let mut out = ([0; 16], [0; 12]);
    out.0.copy_from_slice(&key[..16]);
    out.1.copy_from_slice(&nonce[..12]);
    out
}
