//! Who is at moi's pages: passkeys, the PIN, the one-time setup link, and what each proves.
//!
//! Spec: ARCHITECTURE.md § The connector (Passkeys). Everything that changes something on behalf of
//! the user goes through one of two checks, made for that one thing: a passkey's signature over a
//! challenge moi made for that purpose, or the PIN, where no passkey works on the device. The
//! purpose is kept with the challenge in moi.db, so a signature made to sign in cannot approve, an
//! approval's cannot approve another, and none can be used twice.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::app::{Here, fields, refuse, session_cookie};
use super::http::Response;
use super::pages;
use super::store::{self, Level};
use super::webauthn;

/// How long a challenge may be answered.
const CHALLENGE: i64 = 5 * 60;
/// How long the one-time setup link works.
pub const SETUP: i64 = 15 * 60;
/// Wrong PINs before it locks, and for how long.
pub const PIN_TRIES: i64 = 5;
pub const PIN_LOCK: i64 = 15 * 60;

/// Whether a purpose may be asked for by this request: what it needs besides the passkey.
fn allowed(here: &Here<'_>, purpose: &str) -> Result<(), String> {
    let s = here.store();
    let (kind, arg) = purpose.split_once(':').unwrap_or((purpose, ""));
    match kind {
        "signin" | "grant" => Ok(()),
        "approve" | "deny" => match s.approval(arg).ok().flatten() {
            Some(a) if a.answer.is_none() && a.until > here.now => Ok(()),
            Some(_) => Err("it was answered already, or ran out".into()),
            None => Err("no approval has this id".into()),
        },
        "setup" => match s.secret("setup").ok().flatten() {
            Some((hash, Some(until), ..)) if hash == store::hash(arg) && until > here.now => Ok(()),
            _ => Err("this setup link was used or ran out: run `moi mcp passkey` on the server".into()),
        },
        "add" | "root" | "more" | "remove" if here.signed_in() => Ok(()),
        "add" | "root" | "more" | "remove" => Err("sign in first".into()),
        _ => Err("moi does not know what this is for".into()),
    }
}

/// `GET /api/webauthn?purpose=…`: the options for `navigator.credentials` to make or use a passkey.
pub fn begin(here: &Here<'_>) -> Response {
    let purpose = here.req.query.get("purpose").cloned().unwrap_or_default();
    if let Err(e) = allowed(here, &purpose) {
        return refuse(403, &e);
    }
    let s = here.store();
    let Ok(challenge) = store::random(here.host(), 32) else { return refuse(503, "no random bytes") };
    if s.add_challenge(&challenge, &purpose, here.now + CHALLENGE).is_err() {
        return refuse(503, "the challenge could not be kept");
    }
    let keys = s.passkeys().unwrap_or_default();
    let registering = purpose.starts_with("setup:") || purpose == "add";
    if registering {
        let user = store::random(here.host(), 16).unwrap_or_default();
        return Response::json(
            200,
            &json!({
                "ok": true,
                "create": {
                    "challenge": challenge,
                    "rp": { "id": here.party.id, "name": "moi" },
                    "user": { "id": user, "name": "moi", "displayName": "moi" },
                    "pubKeyCredParams": [ { "type": "public-key", "alg": -7 }, { "type": "public-key", "alg": -8 }, { "type": "public-key", "alg": -257 } ],
                    "authenticatorSelection": { "residentKey": "preferred", "userVerification": "required" },
                    "attestation": "none",
                    "excludeCredentials": keys.iter().map(|k| json!({ "type": "public-key", "id": k.credential.id })).collect::<Vec<_>>(),
                    "timeout": 120_000
                }
            }),
        );
    }
    if keys.is_empty() {
        return refuse(409, "moi has no passkey yet: run `moi mcp passkey` on the server for a link that makes one");
    }
    Response::json(
        200,
        &json!({
            "ok": true,
            "get": {
                "challenge": challenge,
                "rpId": here.party.id,
                "allowCredentials": keys.iter().map(|k| json!({ "type": "public-key", "id": k.credential.id })).collect::<Vec<_>>(),
                "userVerification": "required",
                "timeout": 120_000
            }
        }),
    )
}

/// `POST /api/webauthn`: the passkey's answer, and what it was for, done.
pub fn finish(here: &Here<'_>) -> Response {
    let body = here.req.json();
    let challenge = body["challenge"].as_str().unwrap_or_default();
    let s = here.store();
    let Some(purpose) = s.take_challenge(challenge, here.now).ok().flatten() else {
        return refuse(403, "this passkey's answer is for a request moi no longer waits for: try again");
    };
    if body["purpose"].as_str() != Some(purpose.as_str()) {
        return refuse(403, "this passkey's answer was made for something else");
    }
    if let Err(e) = allowed(here, &purpose) {
        return refuse(403, &e);
    }
    let credential = &body["credential"];
    let registering = purpose.starts_with("setup:") || purpose == "add";
    if registering {
        let made = match webauthn::register(credential, challenge, &here.party) {
            Ok(c) => c,
            Err(e) => return refuse(403, &format!("the passkey was not made: {e}")),
        };
        let name = device_name(here.req.header("user-agent").unwrap_or_default());
        if s.add_passkey(&made, &name, here.now).is_err() {
            return refuse(409, "this device has a passkey for moi already");
        }
        if purpose.starts_with("setup:") {
            let _ = s.remove_secret("setup");
        }
        let _ = s.call(here.now, "", "passkey", Some(&name), "you added a passkey", None);
        return done(here, &json!({ "ok": true, "go": "/" }));
    }
    let keys: Vec<webauthn::Credential> = s.passkeys().unwrap_or_default().into_iter().map(|k| k.credential).collect();
    let proved = match webauthn::verify(credential, challenge, &here.party, &keys) {
        Ok(p) => p,
        Err(e) => return refuse(403, &format!("the passkey's answer does not hold: {e}")),
    };
    let _ = s.used_passkey(&proved.id, proved.sign_count, here.now);
    act(here, &purpose, &body)
}

/// Do what a passkey's or the PIN's answer was for.
fn act(here: &Here<'_>, purpose: &str, body: &Value) -> Response {
    let (kind, arg) = purpose.split_once(':').unwrap_or((purpose, ""));
    let form: BTreeMap<String, String> = match &body["form"] {
        Value::Object(map) => {
            map.iter().map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string))).collect()
        }
        _ => BTreeMap::new(),
    };
    let result = match kind {
        "signin" => Ok(json!({ "ok": true, "go": safe_then(body["then"].as_str().unwrap_or("/")) })),
        "approve" => super::approvals::approve(here, arg, &form).map(|job| json!({ "ok": true, "job": job })),
        "deny" => {
            super::approvals::deny(here, arg, form.get("reason").map(String::as_str).filter(|r| !r.trim().is_empty()))
                .map(|()| json!({ "ok": true, "go": format!("/approve/{arg}") }))
        }
        "grant" => super::oauth::allow(here, &form),
        "root" => {
            let hours = form.get("hours").and_then(|h| h.parse().ok()).unwrap_or(0);
            super::approvals::open_root(here, arg, hours)
                .map(|_| json!({ "ok": true, "go": format!("/grants/{arg}/root") }))
        }
        "more" => super::approvals::more(here, arg).map(|()| json!({ "ok": true, "reload": true })),
        "remove" => {
            let s = here.store();
            if s.passkeys().map_or(0, |k| k.len()) <= 1 {
                Err("this is your only passkey: add another before you remove it".into())
            } else {
                s.remove_passkey(arg).map(|_| json!({ "ok": true, "reload": true })).map_err(|e| e.to_string())
            }
        }
        _ => Err("moi does not know what this is for".into()),
    };
    match result {
        Ok(v) => done(here, &v),
        Err(e) => refuse(409, &e),
    }
}

/// A success, which also signs the browser in.
fn done(here: &Here<'_>, value: &Value) -> Response {
    let mut r = Response::json(200, value);
    if let Some(cookie) = session_cookie(here) {
        r = r.header("set-cookie", cookie);
    }
    r
}

/// Only moi's own paths are gone to after signing in.
fn safe_then(then: &str) -> String {
    if then.starts_with('/') && !then.starts_with("//") && !then.contains('\\') { then.to_string() } else { "/".into() }
}

/// What a device is called on Passkeys, from how its browser names itself.
fn device_name(agent: &str) -> String {
    let name = if agent.contains("iPhone") {
        "iPhone"
    } else if agent.contains("iPad") {
        "iPad"
    } else if agent.contains("Macintosh") {
        "Mac"
    } else if agent.contains("Android") {
        "Android"
    } else if agent.contains("Windows") {
        "Windows"
    } else if agent.contains("Linux") {
        "Linux"
    } else {
        "A device"
    };
    name.to_string()
}

/// The setup page from the one-time link.
pub fn setup_page(here: &Here<'_>, code: &str) -> Response {
    let left = allowed(here, &format!("setup:{code}"))
        .ok()
        .and_then(|()| here.store().secret("setup").ok().flatten())
        .and_then(|(_, until, ..)| Some(until? - here.now));
    let html = pages::setup(&here.look(), left.map(|l| (code, l)));
    if left.is_some() { Response::html(html) } else { Response::with(410, "text/html; charset=utf-8", html) }
}

/// The PIN pad.
pub fn pin_page(here: &Here<'_>) -> Response {
    let s = here.store();
    let then = here.req.query.get("then").cloned().unwrap_or_else(|| "/".into());
    match s.secret("pin").ok().flatten() {
        None => Response::html(pages::trouble(
            &here.look(),
            "No moi PIN",
            "moi has no PIN: `moi mcp pin` on the server sets one, for devices where no passkey works.",
        )),
        Some((_, _, tries, locked)) => {
            let locked = locked.filter(|l| *l > here.now);
            Response::html(pages::pin(&here.look(), &then, PIN_TRIES - tries, locked))
        }
    }
}

/// `POST /pin`: the PIN, and what it is for (`then`: sign in and go there, or a purpose).
pub fn pin(here: &Here<'_>) -> Response {
    let body = here.req.json();
    let f = fields(here.req);
    let typed = f.get("pin").cloned().unwrap_or_default();
    let s = here.store();
    let Some((hash, _, tries, locked)) = s.secret("pin").ok().flatten() else {
        return refuse(409, "moi has no PIN: `moi mcp pin` on the server sets one");
    };
    if locked.is_some_and(|l| l > here.now) {
        return locked_out("the PIN is locked for 15 minutes after 5 wrong tries");
    }
    let right = typed.len() == 6
        && typed.chars().all(|c| c.is_ascii_digit())
        && devbox_core::password::verify(&hash, &typed).unwrap_or(false);
    if !right {
        let tries = tries + 1;
        let locks = tries >= PIN_TRIES;
        let _ = s.set_tries("pin", if locks { 0 } else { tries }, locks.then_some(here.now + PIN_LOCK));
        if locks {
            super::push::locked(here);
            return locked_out("5 wrong tries: the PIN is locked for 15 minutes, and the push told you");
        }
        return Response::json(403, &json!({ "ok": false, "error": "that is not the PIN", "left": PIN_TRIES - tries }));
    }
    let _ = s.set_tries("pin", 0, None);
    let purpose = body["purpose"].as_str().map(str::to_string).or_else(|| f.get("purpose").cloned());
    match purpose {
        Some(purpose) => {
            if let Err(e) = allowed_by_pin(here, &purpose) {
                return refuse(403, &e);
            }
            act(here, &purpose, &body)
        }
        None => done(here, &json!({ "ok": true, "go": safe_then(f.get("then").map_or("/", String::as_str)) })),
    }
}

fn locked_out(words: &str) -> Response {
    Response::json(423, &json!({ "ok": false, "error": words, "locked": true }))
}

/// What the PIN may do: what a passkey may, but make a passkey.
fn allowed_by_pin(here: &Here<'_>, purpose: &str) -> Result<(), String> {
    if purpose.starts_with("setup:") || purpose == "add" {
        return Err("a passkey is made with a passkey, not the PIN".into());
    }
    allowed(here, purpose)
}

/// The PIN, set or changed at the terminal: six digits, hashed with Argon2id.
///
/// # Errors
/// When it is not six digits, or cannot be stored.
pub fn set_pin(host: &dyn crate::host::Host, db: &crate::state::db::Db, pin: &str) -> Result<(), String> {
    if pin.len() != 6 || !pin.chars().all(|c| c.is_ascii_digit()) {
        return Err("a moi PIN is 6 digits".into());
    }
    let salt = host.random_bytes(16).map_err(|e| e.to_string())?;
    let hash = devbox_core::password::hash_with_salt(pin, &salt).map_err(|e| e.to_string())?;
    store::Store::new(db).set_secret("pin", &hash, None).map_err(|e| e.to_string())
}

/// A one-time link that makes a passkey: its code, kept hashed for 15 minutes.
///
/// # Errors
/// When it cannot be stored, or a session asks for it: whoever opens it can approve everything.
pub fn setup_link(host: &dyn crate::host::Host, db: &crate::state::db::Db) -> Result<String, String> {
    if host.session() {
        return Err("a link that adds a passkey is made at the server's terminal only: `moi mcp passkey`".into());
    }
    let code = store::random(host, 24).map_err(|e| e.to_string())?;
    let now = store::now(host);
    store::Store::new(db).set_secret("setup", &store::hash(&code), Some(now + SETUP)).map_err(|e| e.to_string())?;
    Ok(code)
}

/// The levels a grant may be given, with their default lengths.
pub fn levels(config: &crate::config::Config) -> Vec<(Level, u64)> {
    let d = &config.mcp.grant_days;
    vec![(Level::Read, d.read), (Level::Plan, d.plan), (Level::Write, d.write), (Level::Exec, d.exec)]
}
