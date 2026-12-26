//! Who is at moi's pages: passkeys, the PIN, the one-time setup link, and what each proves.
//!
//! Spec: ARCHITECTURE.md § The connector (Passkeys) and § The app (Getting in). Everything that changes
//! something on behalf of the user goes through one of two checks, made for that one thing: a
//! passkey's signature over a challenge moi made for that purpose, or the PIN, typed a moment ago,
//! where no passkey works on the device. The purpose is kept with the challenge in moi.db, so a
//! signature made to sign in cannot approve, an approval's cannot approve another, and none can be used
//! twice.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::app::{Here, refuse};
use super::http::Response;
use super::store::{self, Level};
use super::webauthn;
use crate::app::api::{Who, cookie_line, who};
use crate::app::devices;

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
        "signin" | "grant" => return Ok(()),
        "setup" => {
            return setup_until(here, arg)
                .map(|_| ())
                .ok_or_else(|| "this setup link was used or ran out: run `moi mcp passkey` on the server".into());
        }
        _ => {}
    }
    if who(here).is_none() {
        return Err("sign in first".into());
    }
    if kind == "approve" {
        return match s.approval(arg).ok().flatten() {
            Some(a) if a.answer.is_none() && a.until > here.now => Ok(()),
            Some(_) => Err("it was answered already, or ran out".into()),
            None => Err("no approval has this id".into()),
        };
    }
    // the purposes of the buttons, as `acts::sensitive` names them, and a new device
    const KINDS: [&str; 10] = [
        "add",
        "answer",
        "window more",
        "window root",
        "secret show",
        "secret set",
        "passkey remove",
        "undo",
        "pin set",
        "pair",
    ];
    if KINDS.contains(&kind) { Ok(()) } else { Err("moi does not know what this is for".into()) }
}

/// Until when the one-time link with this code works; `None` where it does not.
pub fn setup_until(here: &Here<'_>, code: &str) -> Option<i64> {
    match here.store().secret("setup").ok().flatten() {
        Some((hash, Some(until), ..)) if hash == store::hash(code) && until > here.now => Some(until),
        _ => None,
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

/// `POST /api/webauthn`: the passkey's answer where it lets somebody in: signing in, a new passkey, a
/// chat that may use moi.
pub fn finish(here: &Here<'_>) -> Response {
    let body = here.req.json();
    let purpose = body["purpose"].as_str().unwrap_or_default().to_string();
    let (kind, _) = purpose.split_once(':').unwrap_or((purpose.as_str(), ""));
    match kind {
        "setup" | "add" => made(here, &purpose, &body),
        "signin" => match signature(here, &purpose, &body) {
            Ok(key) => signed_in(here, Some(&key), &json!({ "ok": true })),
            Err(refused) => refused,
        },
        "grant" => {
            let form: BTreeMap<String, String> = body["form"]
                .as_object()
                .into_iter()
                .flatten()
                .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
                .collect();
            if purpose != format!("grant:{}", form.get("client_id").map_or("", String::as_str)) {
                return refuse(403, "this passkey's answer was made for something else");
            }
            // on a browser that has no passkey the PIN, typed a moment ago, answers
            let by = who(here);
            let key = match (&by, body["proof"]["pin"] == true) {
                (Some(w), true) => proven(here, w, &purpose, &body["proof"]).map(|()| None),
                _ => signature(here, &purpose, &body).map(Some),
            };
            match key {
                Err(refused) => refused,
                Ok(key) => match super::oauth::allow(here, &form) {
                    Ok(value) if by.is_some() => Response::json(200, &value),
                    Ok(value) => signed_in(here, key.as_deref(), &value),
                    Err(e) => refuse(409, &e),
                },
            }
        }
        _ => refuse(403, "moi does not know what this is for"),
    }
}

/// A passkey's answer over the challenge moi made for `purpose`: which passkey it was.
fn signature(here: &Here<'_>, purpose: &str, proof: &Value) -> Result<String, Response> {
    let challenge = proof["challenge"].as_str().unwrap_or_default();
    let s = here.store();
    let Some(kept) = s.take_challenge(challenge, here.now).ok().flatten() else {
        return Err(refuse(403, "this passkey's answer is for a request moi no longer waits for: try again"));
    };
    if kept != purpose {
        return Err(refuse(403, "this passkey's answer was made for something else"));
    }
    allowed(here, purpose).map_err(|e| refuse(403, &e))?;
    let keys: Vec<webauthn::Credential> = s.passkeys().unwrap_or_default().into_iter().map(|k| k.credential).collect();
    let proved = webauthn::verify(&proof["credential"], challenge, &here.party, &keys)
        .map_err(|e| refuse(403, &format!("the passkey's answer does not hold: {e}")))?;
    let _ = s.used_passkey(&proved.id, proved.sign_count, here.now);
    Ok(proved.id)
}

/// Whether whoever asks proved who they are for `purpose`: with a passkey asked for just that, or,
/// where they came in with the PIN because no passkey works there, with the PIN typed a moment ago.
///
/// # Errors
/// The answer that refuses it.
pub fn proven(here: &Here<'_>, by: &Who, purpose: &str, proof: &Value) -> Result<(), Response> {
    if let Who::Browser(session) = by
        && session.passkey.is_none()
        && proof["credential"].is_null()
    {
        if here.now - session.made < devices::PIN_FOR {
            return Ok(());
        }
        let words = "type your PIN again: this one is sensitive";
        return Err(Response::json(403, &json!({ "ok": false, "error": words, "pin": true })));
    }
    if proof["credential"].is_null() {
        return Err(refuse(403, "this one is sensitive: it needs your passkey"));
    }
    signature(here, purpose, proof).map(|_| ())
}

/// A new passkey: from the one-time link, or beside those there are.
fn made(here: &Here<'_>, purpose: &str, body: &Value) -> Response {
    let challenge = body["challenge"].as_str().unwrap_or_default();
    let s = here.store();
    if s.take_challenge(challenge, here.now).ok().flatten().as_deref() != Some(purpose) {
        return refuse(403, "this passkey's answer is for a request moi no longer waits for: try again");
    }
    if let Err(e) = allowed(here, purpose) {
        return refuse(403, &e);
    }
    let by = who(here);
    // a passkey is made with a passkey or the link, never with the PIN
    if purpose == "add" && !matches!(&by, Some(Who::Browser(b)) if b.passkey.is_some()) {
        return refuse(403, "a passkey is added from a device that has one, or with the link of `moi mcp passkey`");
    }
    let new = match webauthn::register(&body["credential"], challenge, &here.party) {
        Ok(c) => c,
        Err(e) => return refuse(403, &format!("the passkey was not made: {e}")),
    };
    let name = devices::named(here.req.header("user-agent").unwrap_or_default());
    if s.add_passkey(&new, name, here.now).is_err() {
        return refuse(409, "this device has a passkey for moi already");
    }
    if purpose.starts_with("setup:") {
        let _ = s.remove_secret("setup");
    }
    let _ = s.call(here.now, "", "passkey", Some(name), "you added a passkey", None);
    here.keys_changed();
    here.cx.live.stir();
    signed_in(here, Some(&new.id), &json!({ "ok": true }))
}

/// A success that signs the browser in.
fn signed_in(here: &Here<'_>, passkey: Option<&str>, value: &Value) -> Response {
    let device = devices::named(here.req.header("user-agent").unwrap_or_default());
    // the browser's old cookie is worth nothing from here on, and what rang on it rings on
    let old = who(here).and_then(|w| w.session().map(str::to_string));
    let r = Response::json(200, value);
    match devices::sign_in(here.host(), &here.db, device, passkey, here.now) {
        Ok(cookie) => {
            if let Some(old) = old {
                devices::moved(&here.db, &old, &cookie);
            }
            r.header("set-cookie", cookie_line(&cookie, here.loaded.config.app.signed_in))
        }
        Err(e) => refuse(503, &e),
    }
}

/// `GET /api/pin`: how many tries are left, and until when it is locked.
pub fn pin_now(here: &Here<'_>) -> Response {
    let Some((_, _, tries, locked)) = here.store().secret("pin").ok().flatten() else {
        return refuse(409, "moi has no PIN: `moi mcp pin` on the server sets one");
    };
    let locked = locked.filter(|until| *until > here.now);
    Response::json(200, &json!({ "ok": true, "left": PIN_TRIES - tries, "locked": locked }))
}

/// `POST /api/pin`: the PIN, where no passkey works. It signs in, and answers for a moment for what is
/// sensitive.
pub fn pin(here: &Here<'_>) -> Response {
    let typed = here.req.json()["pin"].as_str().unwrap_or_default().to_string();
    let s = here.store();
    let Some((hash, _, tries, locked)) = s.secret("pin").ok().flatten() else {
        return refuse(409, "moi has no PIN: `moi mcp pin` on the server sets one");
    };
    let locked_out = |until: i64| {
        let words = "5 wrong tries: the PIN is locked for 15 minutes";
        Response::json(423, &json!({ "ok": false, "error": words, "left": 0, "locked": until }))
    };
    if let Some(until) = locked.filter(|l| *l > here.now) {
        return locked_out(until);
    }
    let right = typed.len() == 6
        && typed.chars().all(|c| c.is_ascii_digit())
        && devbox_core::password::verify(&hash, &typed).unwrap_or(false);
    if !right {
        let tries = tries + 1;
        let until = (tries >= PIN_TRIES).then_some(here.now + PIN_LOCK);
        let _ = s.set_tries("pin", if until.is_some() { 0 } else { tries }, until);
        if let Some(until) = until {
            super::push::locked(here);
            return locked_out(until);
        }
        return Response::json(403, &json!({ "ok": false, "error": "that is not the PIN", "left": PIN_TRIES - tries }));
    }
    let _ = s.set_tries("pin", 0, None);
    signed_in(here, None, &json!({ "ok": true }))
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
