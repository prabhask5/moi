//! A fake Beszel hub for `FixtureHost`: the calls moi makes, answered as hub 0.21.2 answers them
//! (read from its source: `internal/hub/api.go`, `internal/users/users.go`, the `systems` collection
//! and its rules in `internal/hub/collections.go`). Everything a test wants to assert afterwards is
//! in its state.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use cestmoi::host::{FixtureHost, HttpHandler};
use serde_json::{Value, json};

pub const KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKEFAKE";
pub const OTHER_KEY: &str = "ssh-ed25519 AAAAC3NzaC1lZDI1NTE5AAAAIOTHEROTHEROTHEROTHEROTHEROTHEROTHEROTHERFAKE";

#[derive(Debug)]
pub struct State {
    pub version: String,
    pub key: String,
    /// Email, password, id.
    pub users: Vec<(String, String, String)>,
    /// Token → user id.
    pub tokens: Vec<(String, String)>,
    /// Sign-ins that were tried, right or wrong.
    pub logins: u32,
    pub systems: Vec<Value>,
    /// The `fingerprints` records: each system's token for its agent to dial with.
    pub fingerprints: Vec<Value>,
    /// `METHOD /path`, in order.
    pub requests: Vec<String>,
    /// Answer every call with 500.
    pub broken: bool,
    next: u32,
}

/// A query as a server reads it: `%XX` and `+` decoded.
fn decoded(query: &str) -> String {
    let bytes = query.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'%' if i + 2 < bytes.len() => {
                let hex = std::str::from_utf8(&bytes[i + 1..i + 3]).unwrap_or("00");
                out.push(u8::from_str_radix(hex, 16).unwrap_or(b'?'));
                i += 3;
            }
            b'+' => {
                out.push(b' ');
                i += 1;
            }
            other => {
                out.push(other);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Clone)]
pub struct FakeHub(Arc<Mutex<State>>);

fn respond(status: u16, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        .into_bytes()
}

impl FakeHub {
    /// A hub that was just started: no user, no system.
    pub fn fresh() -> Self {
        Self(Arc::new(Mutex::new(State {
            version: "0.21.2".to_string(),
            key: KEY.to_string(),
            users: Vec::new(),
            tokens: Vec::new(),
            logins: 0,
            systems: Vec::new(),
            fingerprints: Vec::new(),
            requests: Vec::new(),
            broken: false,
            next: 1,
        })))
    }

    /// A hub its owner set up: one user.
    pub fn with_user(email: &str, password: &str) -> Self {
        let hub = Self::fresh();
        hub.state().users.push((email.to_string(), password.to_string(), "user00000000001".to_string()));
        hub
    }

    /// Be the hub at `address` (`172.20.64.2:8090`) of this fixture host.
    pub fn serve(&self, fixture: &FixtureHost, address: &str) {
        let fake = self.clone();
        let handler: HttpHandler = Arc::new(move |_authority, raw| fake.answer(raw));
        fixture.set_http_at(address, handler);
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// How often `METHOD /path` was asked.
    pub fn asked(&self, request: &str) -> usize {
        self.state().requests.iter().filter(|r| r.as_str() == request).count()
    }

    /// The systems as `(name, host, status)`.
    pub fn systems(&self) -> Vec<(String, String, String)> {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        self.state().systems.iter().map(|s| (text(&s["name"]), text(&s["host"]), text(&s["status"]))).collect()
    }

    /// A system somebody added by hand, or the hub's own change of a status.
    pub fn add_system(&self, name: &str, host: &str, status: &str) -> String {
        let mut state = self.state();
        let id = format!("sys{:012}", state.next);
        state.next += 1;
        let users: Vec<String> = state.users.iter().map(|(_, _, id)| id.clone()).collect();
        state
            .systems
            .push(json!({"id": id, "name": name, "host": host, "port": "45876", "status": status, "users": users}));
        id
    }

    pub fn set_status(&self, host: &str, status: &str) {
        for system in &mut self.state().systems {
            if system["host"] == host {
                system["status"] = json!(status);
            }
        }
    }

    fn answer(&self, raw: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(raw);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        let path = target.split('?').next().unwrap_or_default();
        let token = lines.find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("authorization").then(|| value.trim().to_string())
        });
        let body: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let mut state = self.state();
        state.requests.push(format!("{method} {path}"));
        if state.broken {
            return respond(500, &json!({"message": "Something went wrong."}));
        }
        let user = token.and_then(|token| state.tokens.iter().find(|(t, _)| *t == token).map(|(_, id)| id.clone()));
        match (method, path) {
            ("GET", "/api/health") => respond(200, &json!({"message": "API is healthy.", "code": 200, "data": {}})),
            ("GET", "/api/beszel/first-run") => respond(200, &json!({"firstRun": state.users.is_empty()})),
            ("POST", "/api/beszel/create-user") => {
                let (email, password) =
                    (body["email"].as_str().unwrap_or_default(), body["password"].as_str().unwrap_or_default());
                if !state.users.is_empty() {
                    return respond(403, &json!({"err": "Forbidden"}));
                }
                if email.is_empty() || password.is_empty() {
                    return respond(400, &json!({"err": "Bad request"}));
                }
                if password.len() < 8 {
                    return respond(500, &json!({"err": "password: Must be at least 8 character(s)."}));
                }
                state.users.push((email.to_string(), password.to_string(), "user00000000001".to_string()));
                respond(200, &json!({"msg": "User created"}))
            }
            ("POST", "/api/collections/users/auth-with-password") => {
                state.logins += 1;
                let (identity, password) =
                    (body["identity"].as_str().unwrap_or_default(), body["password"].as_str().unwrap_or_default());
                let found =
                    state.users.iter().find(|(e, p, _)| e == identity && p == password).map(|(_, _, id)| id.clone());
                match found {
                    Some(id) => {
                        let token = format!("FAKE-token-{}", state.next);
                        state.next += 1;
                        state.tokens.push((token.clone(), id.clone()));
                        respond(200, &json!({"token": token, "record": {"id": id, "email": identity, "role": "admin"}}))
                    }
                    None => respond(400, &json!({"message": "Failed to authenticate.", "status": 400, "data": {}})),
                }
            }
            _ if user.is_none() => respond(
                401,
                &json!({"message": "The request requires valid record authorization token.", "status": 401, "data": {}}),
            ),
            ("GET", "/api/beszel/info") => respond(200, &json!({"key": state.key, "v": state.version, "cu": false})),
            ("GET", "/api/collections/systems/records") => {
                let user = user.unwrap();
                let items: Vec<Value> = state
                    .systems
                    .iter()
                    .filter(|s| s["users"].as_array().is_some_and(|users| users.contains(&json!(user))))
                    .cloned()
                    .collect();
                respond(
                    200,
                    &json!({"page": 1, "perPage": 500, "totalItems": items.len(), "totalPages": 1, "items": items}),
                )
            }
            ("POST", "/api/collections/systems/records") => {
                let user = user.unwrap();
                let named = |key: &str| body[key].as_str().is_some_and(|text| !text.is_empty());
                // the collection's rule: the caller is one of the system's users
                if !named("name")
                    || !named("host")
                    || !body["users"].as_array().is_some_and(|u| u.contains(&json!(user)))
                {
                    return respond(400, &json!({"message": "Failed to create record.", "status": 400, "data": {}}));
                }
                let id = format!("sys{:012}", state.next);
                state.next += 1;
                // the hub's hook: whatever was sent, a new system is `pending`
                let record = json!({"id": id, "name": body["name"], "host": body["host"], "port": body["port"], "status": "pending", "users": body["users"]});
                state.systems.push(record.clone());
                respond(200, &record)
            }
            ("GET", "/api/collections/fingerprints/records") => {
                // `filter=system%20%3D%20%22<id>%22`, as the hub's own page asks
                let query = decoded(target.split_once('?').map_or("", |(_, q)| q));
                let items: Vec<Value> = state
                    .fingerprints
                    .iter()
                    .filter(|f| query.contains(&format!("system = \"{}\"", f["system"].as_str().unwrap_or_default())))
                    // `fields=`, as PocketBase answers it: only those named
                    .map(|f| {
                        let fields = query
                            .split('&')
                            .find_map(|p| p.strip_prefix("fields="))
                            .unwrap_or("id,system,token,fingerprint");
                        fields
                            .split(',')
                            .map(|name| (name.to_string(), f[name].clone()))
                            .collect::<serde_json::Map<_, _>>()
                            .into()
                    })
                    .collect();
                respond(
                    200,
                    &json!({"page": 1, "perPage": 1, "totalItems": items.len(), "totalPages": 1, "items": items}),
                )
            }
            ("POST", "/api/collections/fingerprints/records") => {
                let token = body["token"].as_str().unwrap_or_default();
                let system = body["system"].as_str().unwrap_or_default();
                // the collection: one record a system, a token of 9 to 255 characters
                if token.len() < 9 || state.fingerprints.iter().any(|f| f["system"] == system) {
                    return respond(400, &json!({"message": "Failed to create record.", "status": 400, "data": {}}));
                }
                let record =
                    json!({"id": format!("fp{:013}", state.next), "system": system, "token": token, "fingerprint": ""});
                state.next += 1;
                state.fingerprints.push(record.clone());
                respond(200, &record)
            }
            ("PATCH", path) if path.starts_with("/api/collections/fingerprints/records/") => {
                let id = path.rsplit('/').next().unwrap_or_default();
                let Some(at) = state.fingerprints.iter().position(|f| f["id"] == id) else {
                    return respond(
                        404,
                        &json!({"message": "The requested resource wasn't found.", "status": 404, "data": {}}),
                    );
                };
                for key in ["fingerprint", "token"] {
                    if let Some(value) = body[key].as_str() {
                        state.fingerprints[at][key] = json!(value);
                    }
                }
                respond(200, &state.fingerprints[at])
            }
            (method @ ("PATCH" | "DELETE"), path) if path.starts_with("/api/collections/systems/records/") => {
                let id = path.rsplit('/').next().unwrap_or_default();
                let Some(at) = state.systems.iter().position(|s| s["id"] == id) else {
                    return respond(
                        404,
                        &json!({"message": "The requested resource wasn't found.", "status": 404, "data": {}}),
                    );
                };
                if method == "DELETE" {
                    state.systems.remove(at);
                    return b"HTTP/1.1 204 X\r\nContent-Length: 0\r\n\r\n".to_vec();
                }
                if let Some(status) = body["status"].as_str() {
                    state.systems[at]["status"] = json!(status);
                }
                respond(200, &state.systems[at])
            }
            _ => respond(404, &json!({"message": "The requested resource wasn't found.", "status": 404, "data": {}})),
        }
    }
}
