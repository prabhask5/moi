//! Who is at moi's pages: the passcode, passkeys, the one-time link of `moi app passcode`, and what each
//! proves.
//!
//! Spec: ARCHITECTURE.md § The app (Getting in) and § The connector (Passkeys). Whatever is risky goes
//! through one check, made for that one thing ([`proven`]): the passcode, typed for it and sent with the
//! request that does it, or a passkey's signature over a challenge moi made for that purpose. The
//! purpose is kept with the challenge in moi.db, so a signature made to sign in cannot approve, an
//! approval's cannot approve another, and none can be used twice.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::app::{Here, refuse};
use super::http::Response;
use super::store::{self, Level};
use super::webauthn;
use crate::app::api::{cookie_line, who};
use crate::app::{devices, passcode};

/// How long a challenge may be answered.
const CHALLENGE: i64 = 5 * 60;
/// How long the one-time link works.
pub const SETUP: i64 = 10 * 60;

/// Whether a purpose may be asked for by this request: what it needs besides the passkey.
fn allowed(here: &Here<'_>, purpose: &str) -> Result<(), String> {
    let s = here.store();
    let (kind, arg) = purpose.split_once(':').unwrap_or((purpose, ""));
    if matches!(kind, "signin" | "grant") {
        return Ok(());
    }
    if who(here)?.is_none() {
        return Err("sign in first".into());
    }
    if kind == "approve" {
        return match s.approval(arg).ok().flatten() {
            Some(a) if a.answer.is_none() && a.until > here.now => Ok(()),
            Some(_) => Err("it was answered already, or ran out".into()),
            None => Err("no approval has this id".into()),
        };
    }
    // the purposes of the buttons, as `acts::risky` names them, a new passkey and another passcode
    const KINDS: [&str; 10] = [
        "add",
        "passcode",
        "answer",
        "window more",
        "window root",
        "secret show",
        "secret set",
        "passkey remove",
        "undo",
        "token make",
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

/// `GET …/challenge?purpose=…`: the options for `navigator.credentials` to make or use a passkey.
pub fn challenge(here: &Here<'_>) -> Response {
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
    let known: Vec<Value> = keys.iter().map(|k| json!({ "type": "public-key", "id": k.credential.id })).collect();
    if purpose == "add" {
        let user = store::random(here.host(), 16).unwrap_or_default();
        // whoever has only a passkey proves with it that another may be added
        let prove = store::random(here.host(), 32).ok().filter(|_| !keys.is_empty());
        let prove = prove.filter(|c| s.add_challenge(c, &purpose, here.now + CHALLENGE).is_ok());
        return Response::json(
            200,
            &json!({ "get": prove.map(|c| asked(here, &c, &known)), "create": {
                "challenge": challenge,
                "rp": { "id": here.party.id, "name": "moi" },
                "user": { "id": user, "name": "moi", "displayName": "moi" },
                "pubKeyCredParams": [ { "type": "public-key", "alg": -7 }, { "type": "public-key", "alg": -8 }, { "type": "public-key", "alg": -257 } ],
                "authenticatorSelection": { "residentKey": "preferred", "userVerification": "required" },
                "attestation": "none",
                "excludeCredentials": known,
                "timeout": 120_000
            } }),
        );
    }
    if keys.is_empty() {
        return Response::refused(409, "no_passkey", "there is no passkey for this address: the passcode opens moi");
    }
    Response::json(200, &json!({ "get": asked(here, &challenge, &known) }))
}

/// What a browser gives to `navigator.credentials.get`.
fn asked(here: &Here<'_>, challenge: &str, known: &[Value]) -> Value {
    json!({ "challenge": challenge, "rpId": here.party.id, "allowCredentials": known, "userVerification": "required", "timeout": 120_000 })
}

/// `POST …/signin`: the passcode, or a passkey's answer.
pub fn signin(here: &Here<'_>) -> Response {
    let body = here.req.json();
    let by = if body["passcode"].is_string() {
        typed(here, &body["passcode"]).map(|()| None)
    } else {
        signature(here, "signin", &body).map(Some)
    };
    match by {
        Ok(key) => signed_in(here, key.as_deref(), &json!({ "ok": true })),
        Err(refused) => refused,
    }
}

/// `POST …/grant`: a chat may use moi, with what the user chose for it.
pub fn grant(here: &Here<'_>) -> Response {
    let body = here.req.json();
    let form: BTreeMap<String, String> = body["form"]
        .as_object()
        .into_iter()
        .flatten()
        .map(|(k, v)| (k.clone(), v.as_str().map_or_else(|| v.to_string(), str::to_string)))
        .collect();
    let purpose = format!("grant:{}", form.get("client_id").map_or("", String::as_str));
    let key = match proof(here, &purpose, &body["proof"]) {
        Ok(key) => key,
        Err(refused) => return refused,
    };
    match super::oauth::allow(here, &form) {
        Ok(value) if matches!(who(here), Ok(Some(_))) => Response::json(200, &value),
        Ok(value) => signed_in(here, key.as_deref(), &value),
        Err(e) => refuse(409, &e),
    }
}

/// The passcode as it was typed: whether it is the one. Everybody's wrong tries count together, and
/// after too many none is taken for a while.
fn typed(here: &Here<'_>, passcode: &Value) -> Result<(), Response> {
    let given = passcode.as_str().unwrap_or_default();
    answered(here, passcode::check(&here.db, given, here.now, &|| still(here)))
}

/// What became of a try, as its answer.
fn answered(here: &Here<'_>, tried: Result<(), passcode::No>) -> Result<(), Response> {
    match tried {
        Ok(()) => Ok(()),
        Err(passcode::No::Stopped) => Err(stopped()),
        Err(passcode::No::Failed(why)) => Err(untold(&why)),
        Err(passcode::No::Misfit(why)) => Err(refuse(400, &why)),
        Err(passcode::No::Wrong) => Err(Response::refused(403, "wrong_passcode", "not that one")),
        Err(passcode::No::None) => Err(Response::refused(
            409,
            "no_passcode",
            "moi has no passcode yet: `moi app passcode` on the server prints a link that sets one",
        )),
        Err(passcode::No::Wait { until, wrong }) => {
            if wrong == passcode::Wrong::First {
                super::push::locked(here);
            }
            let left = until - here.now;
            let mut r = Response::refused(
                429,
                "wait",
                &format!("too many wrong tries: moi takes a passcode again in {}", super::words::left(left)),
            );
            // a page counts down to it
            if let Ok(mut body) = serde_json::from_slice::<Value>(&r.body) {
                body["error"]["until"] = json!(until);
                body["error"]["wrong"] = json!(wrong != passcode::Wrong::Early);
                r.body = body.to_string().into_bytes();
            }
            Err(r.header("retry-after", left.max(1).to_string()))
        }
    }
}

/// Whether a token that came with this request is still one. (Whoever comes without one is looked at by
/// the page that asks.)
///
/// # Errors
/// When moi.db cannot say it.
pub fn still(here: &Here<'_>) -> Result<bool, String> {
    Ok(here.req.header("authorization").is_none() || who(here)?.is_some())
}

/// The answer while nobody can say who asks, or what came of it. It is no 401: an app forgets its token
/// for that.
#[must_use]
pub fn untold(why: &str) -> Response {
    refuse(503, &format!("moi can't look that up right now, try again in a moment: {why}")).header("retry-after", "5")
}

/// The answer to a token that is none any more.
#[must_use]
pub fn stopped() -> Response {
    refuse(401, "this token is no good any more: make another in moi, Settings, API tokens")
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

/// Proof of who asks, for `purpose`: the passkey it was, or none where it was the passcode.
fn proof(here: &Here<'_>, purpose: &str, proof: &Value) -> Result<Option<String>, Response> {
    if proof["passcode"].is_string() {
        return typed(here, &proof["passcode"]).map(|()| None);
    }
    if proof["credential"].is_null() {
        return Err(Response::refused(403, "needs_proof", "this needs your passcode, or a passkey"));
    }
    let key = signature(here, purpose, proof)?;
    match still(here) {
        Ok(true) => Ok(Some(key)),
        Ok(false) => Err(stopped()),
        Err(why) => Err(untold(&why)),
    }
}

/// Whether whoever asks proved who they are for `purpose`: with the passcode, sent with this very
/// request, or with a passkey asked for just that.
///
/// # Errors
/// The answer that refuses it.
pub fn proven(here: &Here<'_>, purpose: &str, given: &Value) -> Result<(), Response> {
    proof(here, purpose, given).map(|_| ())
}

/// The passcode, sent by a token with this very request, for what the token alone may not do.
///
/// # Errors
/// The answer that refuses it.
pub fn by_passcode(here: &Here<'_>, given: &Value) -> Result<(), Response> {
    if given["passcode"].is_string() {
        return typed(here, &given["passcode"]);
    }
    Err(Response::refused(403, "needs_proof", "this needs your passcode with it"))
}

/// `POST …/setup`: the one-time link's page chose a passcode. It signs this browser in; what else is
/// signed in, and every passkey, stays.
pub fn setup(here: &Here<'_>) -> Response {
    let body = here.req.json();
    let code = body["code"].as_str().unwrap_or_default();
    if setup_until(here, code).is_none() {
        return refuse(410, "this link was used or ran out: `moi app passcode` on the server prints another");
    }
    match chosen(here, &body["new"], None) {
        Ok(()) => {
            let _ = here.store().remove_secret("setup");
            signed_in(here, None, &json!({ "ok": true }))
        }
        Err(refused) => refused,
    }
}

/// `POST …/passcode`: another passcode, or the first for whoever has only a passkey.
/// `proven_already`: a token's passcode was looked at before.
pub fn change(here: &Here<'_>, proven_already: bool) -> Response {
    let body = here.req.json();
    if !proven_already && let Err(refused) = proven(here, "passcode", &body["proof"]) {
        return refused;
    }
    // what it was proven with is held to the one there is once more, in the very turn that replaces it: of two
    // changes at once the second has the wrong one by then
    match chosen(here, &body["new"], body["proof"]["passcode"].as_str()) {
        Ok(()) => Response::json(200, &json!({ "ok": true })),
        Err(refused) => refused,
    }
}

fn chosen(here: &Here<'_>, new: &Value, now: Option<&str>) -> Result<(), Response> {
    let new = new.as_str().unwrap_or_default();
    answered(here, passcode::change(here.host(), &here.db, now, new, here.now, &|| still(here)))?;
    let _ = here.store().call(here.now, "", "passkey", None, "you chose a passcode", None);
    here.cx.live.stir();
    Ok(())
}

/// `POST …/passkeys`: a passkey of this device, beside the passcode and those there are.
pub fn passkey(here: &Here<'_>) -> Response {
    let body = here.req.json();
    // asked for first: a wrong passcode does not use up what the device made
    if let Err(refused) = proven(here, "add", &body["proof"]) {
        return refused;
    }
    let challenge = body["challenge"].as_str().unwrap_or_default();
    let s = here.store();
    if s.take_challenge(challenge, here.now).ok().flatten().as_deref() != Some("add") {
        return refuse(403, "this passkey's answer is for a request moi no longer waits for: try again");
    }
    let new = match webauthn::register(&body["credential"], challenge, &here.party) {
        Ok(c) => c,
        Err(e) => return refuse(403, &format!("the passkey was not made: {e}")),
    };
    let name = devices::named(here.req.header("user-agent").unwrap_or_default());
    if s.add_passkey(&new, name, here.now).is_err() {
        return refuse(409, "this device has a passkey for moi already");
    }
    let _ = s.call(here.now, "", "passkey", Some(name), "you added a passkey", None);
    here.keys_changed();
    here.cx.live.stir();
    Response::json(200, &json!({ "ok": true, "id": new.id }))
}

/// A success that signs the browser in.
fn signed_in(here: &Here<'_>, passkey: Option<&str>, value: &Value) -> Response {
    // the browser's old cookie is worth nothing from here on, and what rang on it rings on
    let old = who(here).ok().flatten().and_then(|w| w.session().map(str::to_string));
    let agent = here.req.header("user-agent").unwrap_or_default();
    match devices::sign_in(here.host(), &here.db, agent, passkey, here.now) {
        Ok((cookie, new)) => {
            match old {
                Some(old) => devices::moved(&here.db, &old, &cookie),
                // a browser that was not signed in: if that was not the user, they hear of it now
                None => super::push::signed_in(here, &new),
            }
            here.cx.live.stir();
            Response::json(200, value).header("set-cookie", cookie_line(&cookie, here.loaded.config.app.signed_in))
        }
        Err(e) => refuse(503, &e),
    }
}

/// A one-time link where a passcode is chosen: its code, kept hashed for ten minutes.
///
/// # Errors
/// When it cannot be stored, or a session asks for it: whoever opens it can approve everything.
pub fn setup_link(host: &dyn crate::host::Host, db: &crate::state::db::Db) -> Result<String, String> {
    if host.session() {
        return Err("a link that sets the passcode is made at the server's terminal only: `moi app passcode`".into());
    }
    let code = store::random(host, 24).map_err(|e| e.to_string())?;
    let now = store::now(host);
    store::Store::new(db).set_secret("setup", &store::hash(&code), Some(now + SETUP)).map_err(|e| e.to_string())?;
    Ok(code)
}

/// The whole address of such a link, at the app's public name.
///
/// # Errors
/// As [`setup_link`].
pub fn link(host: &dyn crate::host::Host, db: &crate::state::db::Db, name: &str) -> Result<String, String> {
    Ok(format!("https://{name}/setup/{}", setup_link(host, db)?))
}

/// The levels a grant may be given, with their default lengths.
pub fn levels(config: &crate::config::Config) -> Vec<(Level, u64)> {
    let d = &config.mcp.grant_days;
    vec![(Level::Read, d.read), (Level::Plan, d.plan), (Level::Write, d.write), (Level::Exec, d.exec)]
}
