//! OAuth 2.1 for the connector: an app signs itself up (RFC 7591), sends the user to moi's sign-in
//! and grant page, and gets tokens for the grant the user gave (PKCE with S256 only).
//!
//! Spec: ARCHITECTURE.md § The connector (Signing in). The user's yes is a passkey's signature on
//! the grant page; the app never sees it. An access token lasts an hour; a refresh token is used
//! once, and one used twice ends every token of its grant.

use std::collections::BTreeMap;

use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::app::{Here, fields, refuse};
use super::http::{self, Response};
use super::pages;
use super::store::{self, Level};

/// How long an access token lasts.
pub const ACCESS: i64 = 3600;
/// How long an authorization code may be swapped for tokens.
const CODE: i64 = 5 * 60;
/// The most apps that may sign up.
const CLIENTS: usize = 200;

pub fn handle(here: &Here<'_>, segments: &[&str]) -> Response {
    let origin = here.party.origin.as_str();
    match (here.req.method.as_str(), segments) {
        ("GET", [".well-known", "oauth-protected-resource", ..]) => Response::json(
            200,
            &json!({
                "resource": format!("{origin}/mcp"),
                "authorization_servers": [origin],
                "bearer_methods_supported": ["header"],
                "scopes_supported": ["moi"],
                "resource_name": "moi"
            }),
        ),
        ("GET", [".well-known", "oauth-authorization-server" | "openid-configuration", ..]) => Response::json(
            200,
            &json!({
                "issuer": origin,
                "authorization_endpoint": format!("{origin}/oauth/authorize"),
                "token_endpoint": format!("{origin}/oauth/token"),
                "registration_endpoint": format!("{origin}/oauth/register"),
                "response_types_supported": ["code"],
                "grant_types_supported": ["authorization_code", "refresh_token"],
                "code_challenge_methods_supported": ["S256"],
                "token_endpoint_auth_methods_supported": ["none"],
                "scopes_supported": ["moi"]
            }),
        ),
        ("POST", ["oauth", "register"]) => register(here),
        ("GET", ["oauth", "authorize"]) => authorize_page(here),
        ("POST", ["oauth", "authorize"]) => {
            // only a cancel comes as a form: allowing is a passkey's answer, through /api/webauthn
            let f = fields(here.req);
            match check_request(here, &f) {
                // the page's script goes there itself: its `form-action` lets no form end on another site
                Ok(_) => {
                    Response::json(200, &json!({ "ok": true, "go": sent_back(&f, &[("error", "access_denied")]) }))
                }
                Err(e) => refuse(400, &e),
            }
        }
        ("POST", ["oauth", "token"]) => token(here),
        _ => refuse(404, "no such OAuth address"),
    }
}

fn oauth_error(status: u16, error: &str, words: &str) -> Response {
    Response::json(status, &json!({ "error": error, "error_description": words }))
}

/// A redirect address an app may give: https, or http to this computer (an app on it).
fn redirect_ok(uri: &str) -> bool {
    let Ok(url) = crate::net::Url::parse(uri) else { return false };
    if uri.contains('#') {
        return false;
    }
    url.https || matches!(url.host.as_str(), "localhost" | "127.0.0.1" | "[::1]" | "::1")
}

fn register(here: &Here<'_>) -> Response {
    let body = here.req.json();
    let redirects: Vec<String> =
        body["redirect_uris"].as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
    if redirects.is_empty() || redirects.len() > 10 || !redirects.iter().all(|r| r.len() <= 2000 && redirect_ok(r)) {
        return oauth_error(400, "invalid_redirect_uri", "each redirect_uri must be https, or http to localhost");
    }
    let name: String =
        body["client_name"].as_str().unwrap_or("An app").chars().filter(|c| !c.is_control()).take(60).collect();
    let s = here.store();
    if s.clients().unwrap_or(0) >= CLIENTS {
        return oauth_error(400, "invalid_client_metadata", "too many apps signed up to this moi");
    }
    let Ok(id) = store::random(here.host(), 16) else { return oauth_error(503, "server_error", "no random bytes") };
    if s.add_client(&id, &name, &redirects, here.now).is_err() {
        return oauth_error(503, "server_error", "the app could not be kept");
    }
    Response::json(
        201,
        &json!({
            "client_id": id,
            "client_name": name,
            "redirect_uris": redirects,
            "token_endpoint_auth_method": "none",
            "grant_types": ["authorization_code", "refresh_token"],
            "response_types": ["code"],
            "client_id_issued_at": here.now
        }),
    )
}

/// The app and the redirect of an authorization request, checked.
fn check_request(here: &Here<'_>, f: &BTreeMap<String, String>) -> Result<store::Client, String> {
    let client = f
        .get("client_id")
        .and_then(|id| here.store().client(id).ok().flatten())
        .ok_or("an app moi does not know: it must sign up first")?;
    let redirect = f.get("redirect_uri").ok_or("no redirect_uri")?;
    if !client.redirect_uris.iter().any(|r| r == redirect) {
        return Err("a redirect_uri the app did not sign up with".into());
    }
    if f.get("response_type").map(String::as_str) != Some("code") {
        return Err("response_type must be code".into());
    }
    if f.get("code_challenge_method").map(String::as_str) != Some("S256")
        || f.get("code_challenge").is_none_or(|c| c.len() < 43)
    {
        return Err("PKCE with S256 is needed".into());
    }
    Ok(client)
}

/// The app's address with what the user answered.
fn sent_back(f: &BTreeMap<String, String>, params: &[(&str, &str)]) -> String {
    let base = f.get("redirect_uri").cloned().unwrap_or_default();
    let mut url = base.clone();
    url.push(if base.contains('?') { '&' } else { '?' });
    let mut parts: Vec<String> = params.iter().map(|(k, v)| format!("{k}={}", http::encode(v))).collect();
    if let Some(state) = f.get("state") {
        parts.push(format!("state={}", http::encode(state)));
    }
    url.push_str(&parts.join("&"));
    url
}

const KEPT: [&str; 7] =
    ["client_id", "redirect_uri", "response_type", "code_challenge", "code_challenge_method", "state", "resource"];

fn authorize_page(here: &Here<'_>) -> Response {
    let f = &here.req.query;
    let client = match check_request(here, f) {
        Ok(c) => c,
        Err(e) => {
            return Response::with(
                400,
                "text/html; charset=utf-8",
                pages::trouble(&here.look(), "This app's request is not right", &e),
            );
        }
    };
    let fields: Vec<(String, String)> =
        KEPT.iter().filter_map(|k| f.get(*k).map(|v| ((*k).to_string(), v.clone()))).collect();
    let servers = vec!["real".to_string()];
    let html = pages::authorize(
        &here.look(),
        &client.name,
        here.signed_in(),
        &fields,
        &servers,
        &super::auth::levels(&here.loaded.config),
    );
    Response::html(html)
}

/// The user allowed the grant with their passkey: keep it, and send the app on with a code.
///
/// # Errors
/// When the request or the choices are not right.
pub fn allow(here: &Here<'_>, f: &BTreeMap<String, String>) -> Result<Value, String> {
    let client = check_request(here, f)?;
    let level = f.get("level").and_then(|l| Level::parse(l)).ok_or("choose what it may do")?;
    let server = f.get("server").cloned().unwrap_or_else(|| "real".into());
    if server != "real" {
        return Err("a grant to a test server is given by that test server's own moi".into());
    }
    let most = super::auth::levels(&here.loaded.config).into_iter().find(|(l, _)| *l == level).map_or(7, |(_, d)| d);
    let days = f.get("days").and_then(|d| d.parse::<u64>().ok()).unwrap_or(most).clamp(1, most.max(1));
    let name: String =
        f.get("name").map_or_else(|| client.name.clone(), |n| n.chars().filter(|c| !c.is_control()).take(60).collect());
    let name = if name.trim().is_empty() { client.name.clone() } else { name.trim().to_string() };
    let s = here.store();
    let id = store::random(here.host(), 9).map_err(|e| e.to_string())?;
    let until = here.now + i64::try_from(days * 86_400).unwrap_or(86_400);
    s.add_grant(&id, &client.id, &name, level, &server, here.now, until).map_err(|e| e.to_string())?;
    let code = store::random(here.host(), 32).map_err(|e| e.to_string())?;
    let redirect = f.get("redirect_uri").cloned().unwrap_or_default();
    s.add_code(&code, &client.id, &redirect, f.get("code_challenge").map_or("", String::as_str), &id, here.now + CODE)
        .map_err(|e| e.to_string())?;
    let _ = s.call(here.now, &id, "grant", None, &format!("you gave {} {}", name, level.name()), None);
    let go = sent_back(f, &[("code", &code)]);
    Ok(json!({ "ok": true, "go": go }))
}

fn verifier_matches(verifier: &str, challenge: &str) -> bool {
    verifier.len() >= 43 && verifier.len() <= 128 && super::b64::url(&Sha256::digest(verifier.as_bytes())) == challenge
}

fn tokens(here: &Here<'_>, grant: &store::Grant) -> Response {
    let s = here.store();
    let (Ok(access), Ok(refresh)) = (store::random(here.host(), 32), store::random(here.host(), 32)) else {
        return oauth_error(503, "server_error", "no random bytes");
    };
    let expires = ACCESS.min(grant.until - here.now).max(1);
    if s.add_token(&access, &grant.id, "access", here.now + expires).is_err()
        || s.add_token(&refresh, &grant.id, "refresh", grant.until).is_err()
    {
        return oauth_error(503, "server_error", "the tokens could not be kept");
    }
    Response::json(
        200,
        &json!({ "access_token": access, "token_type": "Bearer", "expires_in": expires, "refresh_token": refresh, "scope": "moi" }),
    )
}

fn token(here: &Here<'_>) -> Response {
    let f = here.req.form();
    let s = here.store();
    match f.get("grant_type").map(String::as_str) {
        Some("authorization_code") => {
            let Some((client, redirect, challenge, grant)) =
                f.get("code").and_then(|c| s.take_code(c, here.now).ok().flatten())
            else {
                return oauth_error(400, "invalid_grant", "the code was used, ran out, or is not moi's");
            };
            if f.get("client_id") != Some(&client) || f.get("redirect_uri") != Some(&redirect) {
                return oauth_error(400, "invalid_grant", "the code was given to another app or address");
            }
            if !f.get("code_verifier").is_some_and(|v| verifier_matches(v, &challenge)) {
                return oauth_error(400, "invalid_grant", "the PKCE verifier does not match");
            }
            match s.grant(&grant).ok().flatten().filter(|g| g.live(here.now)) {
                Some(g) => tokens(here, &g),
                None => oauth_error(400, "invalid_grant", "the grant ended"),
            }
        }
        Some("refresh_token") => {
            let Some(refresh) = f.get("refresh_token") else {
                return oauth_error(400, "invalid_request", "no refresh_token");
            };
            let grant = s.token_grant(refresh, "refresh", here.now).ok().flatten();
            if !s.use_refresh(refresh, here.now).unwrap_or(false) {
                return oauth_error(
                    400,
                    "invalid_grant",
                    "the refresh token was used already: every token of its grant ended",
                );
            }
            match grant {
                Some(g) if f.get("client_id").is_none_or(|c| *c == g.client) => tokens(here, &g),
                _ => oauth_error(400, "invalid_grant", "the grant ended"),
            }
        }
        _ => oauth_error(400, "unsupported_grant_type", "authorization_code or refresh_token"),
    }
}

/// The grant a request's bearer token is for.
pub fn bearer(here: &Here<'_>) -> Option<store::Grant> {
    let token = here.req.header("authorization")?.strip_prefix("Bearer ")?.trim();
    here.store().token_grant(token, "access", here.now).ok().flatten()
}
