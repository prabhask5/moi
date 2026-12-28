//! A fake Cloudflare API for `FixtureHost`: an account with zones and DNS records, tunnels with their
//! remote configuration and connectors, a Zero Trust organisation with Access applications, reusable
//! policies and sign-in methods, R2 with its buckets and the numbers its analytics give, and a token
//! that has or lacks each permission. As the real API does, Access answers a token without its
//! permission an **empty list**, and refuses its writes; R2's list of buckets does the same. Everything
//! a test wants to assert afterwards is in its state; every request is kept in order.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::sync::{Arc, Mutex};

use cestmoi::host::{FixtureHost, HttpHandler};
use serde_json::{Value, json};

pub const ACCOUNT: &str = "FAKEaccount0000000000000000000001";
pub const API_TOKEN: &str = "FAKEcloudflareapitoken0000000000000000";
pub const ZONE: &str = "FAKEzone000000000000000000000001";

/// A tunnel of the account.
#[derive(Debug, Clone)]
pub struct Tunnel {
    pub id: String,
    pub name: String,
    /// `cloudflare` (its rules are kept here) or `local`.
    pub config_src: String,
    pub config: Value,
    pub deleted: bool,
    /// What `…/connections` lists: the connectors that serve it now.
    pub connectors: Vec<Value>,
}

#[derive(Debug)]
pub struct State {
    /// The token that is accepted.
    pub token: String,
    /// The permissions the token lacks: `zone`, `dns`, `tunnel`, `access`, `access_org`, `r2`, `analytics`,
    /// `workers_scripts`.
    pub lacks: Vec<&'static str>,
    /// `false`: everything under `/zones` is refused.
    pub may_edit_dns: bool,
    /// Zone names this account has (all under the id [`ZONE`]).
    pub zones: Vec<String>,
    pub records: Vec<Value>,
    pub tunnels: Vec<Tunnel>,
    /// The account has a Zero Trust organisation.
    pub organisation: bool,
    pub apps: Vec<Value>,
    pub policies: Vec<Value>,
    pub sign_ins: Vec<Value>,
    /// Certificate authorities: application id and public key.
    pub cas: Vec<(String, String)>,
    /// R2 is switched on for the account. `false`: every R2 call is answered "Please enable R2".
    pub r2: bool,
    /// The user switches R2 on after this many calls were refused for it.
    pub r2_on_after: Option<u32>,
    /// The account's buckets (`name`, `creation_date`).
    pub buckets: Vec<Value>,
    /// Buckets that hold objects: Cloudflare does not delete those.
    pub not_empty: Vec<String>,
    /// What the analytics count: operations by action, and bytes by bucket.
    pub operations: Vec<(&'static str, u64)>,
    pub stored: Vec<(String, u64)>,
    /// `METHOD /path?query`, in order.
    pub requests: Vec<String>,
    /// The next request that starts like this is answered with a 500, once.
    pub fail: Option<String>,
    /// Another writer: right after the next write of a tunnel's rules, these replace them, once.
    pub overwrite: Option<Value>,
    /// How many requests that `fail` matches are answered before the one that fails.
    pub fail_after: usize,
    /// So many changes are made, and from then on every change is answered with a 500.
    pub fail_from: Option<usize>,
    /// The next change that starts like this is made, and its answer is lost on the way: a 500, once.
    pub lose: Option<String>,
    /// Whether a second application may be made on a domain that has one. Not known of the real API,
    /// so both are played: `false` answers a conflict.
    pub two_on_a_domain: bool,
    /// Called after every request that is no question, with the state as it then is: what a test
    /// wants to hold at every moment.
    pub watch: Option<Watch>,
    /// The account's Workers: name and what was uploaded.
    pub workers: Vec<(String, String)>,
    /// The account's workers.dev address (`<it>.workers.dev`); `None`: it has none yet.
    pub workers_subdomain: Option<String>,
    next: u32,
}

/// What a test holds at every moment: called with the state after each change, and the request.
#[derive(Clone)]
pub struct Watch(pub Arc<Watching>);

pub type Watching = dyn Fn(&State, &str) + Send + Sync;

impl std::fmt::Debug for Watch {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Watch")
    }
}

impl State {
    fn id(&mut self, kind: &str) -> String {
        self.next += 1;
        format!("FAKE{kind}{:04}", self.next)
    }

    fn lacks(&self, permission: &str) -> bool {
        self.lacks.contains(&permission)
    }
}

#[derive(Debug, Clone)]
pub struct FakeCloudflare(Arc<Mutex<State>>);

fn respond(status: u16, body: &Value) -> Vec<u8> {
    let body = body.to_string();
    format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        .into_bytes()
}

fn ok(result: Value) -> Vec<u8> {
    respond(200, &json!({ "success": true, "errors": [], "messages": [], "result": result }))
}

fn error(status: u16, code: u32, message: &str) -> Vec<u8> {
    respond(status, &json!({ "success": false, "errors": [{ "code": code, "message": message }], "result": null }))
}

fn refused() -> Vec<u8> {
    error(403, 10000, "Authentication error")
}

fn invalid() -> Vec<u8> {
    error(400, 9005, "Bad request: a required field is missing")
}

impl FakeCloudflare {
    /// An account with the zone `example.com`, a Zero Trust organisation with the one-time PIN on, and
    /// nothing else: no records, no tunnels, no applications. The token may do everything.
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            token: API_TOKEN.to_string(),
            lacks: Vec::new(),
            may_edit_dns: true,
            zones: vec!["example.com".to_string()],
            records: Vec::new(),
            tunnels: Vec::new(),
            organisation: true,
            apps: Vec::new(),
            policies: Vec::new(),
            sign_ins: vec![json!({ "id": "FAKEpin", "name": "One-time PIN", "type": "onetimepin", "config": {} })],
            cas: Vec::new(),
            r2: true,
            r2_on_after: None,
            buckets: Vec::new(),
            not_empty: Vec::new(),
            operations: Vec::new(),
            stored: Vec::new(),
            requests: Vec::new(),
            fail: None,
            overwrite: None,
            fail_after: 0,
            fail_from: None,
            lose: None,
            two_on_a_domain: false,
            watch: None,
            workers: Vec::new(),
            workers_subdomain: Some("FAKEsub".to_string()),
            next: 0,
        })))
    }

    /// Be `api.cloudflare.com` for this fixture host.
    pub fn serve(&self, fixture: &FixtureHost) {
        let fake = self.clone();
        let handler: HttpHandler = Arc::new(move |_authority, raw| fake.answer(raw));
        fixture.set_http_at("api.cloudflare.com:443", handler);
    }

    /// The API as a handler, for a test that serves it somewhere else than on a fixture host.
    pub fn handler(&self) -> HttpHandler {
        let fake = self.clone();
        Arc::new(move |_authority, raw| fake.answer(raw))
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// A tunnel somebody else made, with these rules; returns its id.
    pub fn add_tunnel(&self, name: &str, config_src: &str, ingress: Value) -> String {
        let mut state = self.state();
        let id = state.id("tunn-");
        state.tunnels.push(Tunnel {
            id: id.clone(),
            name: name.to_string(),
            config_src: config_src.to_string(),
            config: json!({ "ingress": ingress, "warp-routing": { "enabled": false } }),
            deleted: false,
            connectors: Vec::new(),
        });
        id
    }

    /// The tunnel of this name that is not deleted.
    pub fn tunnel(&self, name: &str) -> Option<Tunnel> {
        self.state().tunnels.iter().find(|t| t.name == name && !t.deleted).cloned()
    }

    /// The rules of the tunnel of this name.
    pub fn rules(&self, name: &str) -> Vec<Value> {
        self.tunnel(name).and_then(|t| t.config["ingress"].as_array().cloned()).unwrap_or_default()
    }

    /// A record as given (with an id added); returns the id.
    pub fn add(&self, mut record: Value) -> String {
        let mut state = self.state();
        let id = state.id("record");
        record["id"] = json!(id);
        state.records.push(record);
        id
    }

    /// An Access application as given (with an id added); returns the id.
    pub fn add_app(&self, mut app: Value) -> String {
        let mut state = self.state();
        let id = state.id("app-");
        app["id"] = json!(id);
        state.apps.push(app);
        id
    }

    /// The application with this name.
    pub fn app(&self, name: &str) -> Option<Value> {
        self.state().apps.iter().find(|a| a["name"] == name).cloned()
    }

    /// A bucket somebody else made, holding `bytes`.
    pub fn add_bucket(&self, name: &str, bytes: u64) {
        let mut state = self.state();
        state.buckets.push(json!({ "name": name, "creation_date": "2025-01-01T00:00:00.000Z", "location": "weur" }));
        state.stored.push((name.to_string(), bytes));
        state.not_empty.push(name.to_string());
    }

    /// The names of the account's buckets.
    pub fn buckets(&self) -> Vec<String> {
        self.state().buckets.iter().map(|b| b["name"].as_str().unwrap_or_default().to_string()).collect()
    }

    /// The records of a name.
    pub fn records_of(&self, name: &str) -> Vec<Value> {
        self.state().records.iter().filter(|r| r["name"] == name).cloned().collect()
    }

    /// Requests that change something. A write with an empty body is a question (may the token
    /// write here?) that the API refuses either way, and the analytics query is a read: neither changes
    /// anything and both are left out.
    pub fn changes(&self) -> Vec<String> {
        let question = |r: &String| r.starts_with("GET ") || r.ends_with(" {}") || r.ends_with("/graphql");
        self.state().requests.iter().filter(|r| !question(r)).cloned().collect()
    }

    /// Everything the account holds that a test may compare before and after.
    pub fn everything(&self) -> Value {
        let state = self.state();
        let tunnels: Vec<Value> = state
            .tunnels
            .iter()
            .filter(|t| !t.deleted)
            .map(|t| json!({ "id": t.id, "name": t.name, "config": t.config }))
            .collect();
        json!({ "records": state.records, "tunnels": tunnels, "apps": state.apps, "policies": state.policies, "sign_ins": state.sign_ins, "buckets": state.buckets })
    }

    fn answer(&self, raw: &[u8]) -> Vec<u8> {
        let mut answer = self.handle(raw);
        let mut state = self.state();
        let last = state.requests.last().filter(|r| !r.ends_with(" {}")).cloned().unwrap_or_default();
        if state.lose.as_ref().is_some_and(|prefix| last.starts_with(prefix.as_str())) {
            state.lose = None;
            answer = error(500, 1, "Internal error");
        }
        if let (Some(watch), Some(last)) = (&state.watch, state.requests.last())
            && !last.starts_with("GET ")
        {
            (watch.0)(&state, last);
        }
        answer
    }

    fn handle(&self, raw: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(raw).into_owned();
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let mut first = head.lines().next().unwrap_or_default().split_whitespace();
        let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        let bearer = head
            .lines()
            .find_map(|l| l.strip_prefix("Authorization: Bearer ").or_else(|| l.strip_prefix("authorization: Bearer ")))
            .unwrap_or_default()
            .trim();
        let mut state = self.state();
        let sent: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let question = method == "POST" && sent == json!({});
        state.requests.push(format!("{method} {target}{}", if question { " {}" } else { "" }));
        if bearer != state.token {
            return error(401, 1000, "Invalid API Token");
        }
        if !question
            && state.fail.as_ref().is_some_and(|prefix| format!("{method} {target}").starts_with(prefix.as_str()))
        {
            if state.fail_after == 0 {
                state.fail = None;
                return error(500, 1, "Internal error");
            }
            state.fail_after -= 1;
        }
        if !question && method != "GET" {
            match state.fail_from.as_mut() {
                Some(0) => return error(500, 1, "Internal error"),
                Some(left) => *left -= 1,
                None => {}
            }
        }
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let segments: Vec<&str> = path.trim_start_matches("/client/v4/").split('/').collect();
        let wanted = query
            .split('&')
            .find_map(|pair| pair.strip_prefix("name="))
            .unwrap_or_default()
            .replace("%2A", "*")
            .replace("%2a", "*");
        let zone =
            |name: &str| json!({ "id": ZONE, "name": name, "account": { "id": ACCOUNT, "name": "FAKE account" } });
        match (method, segments.as_slice()) {
            ("GET", ["user", "tokens", "verify"]) => ok(json!({ "id": "FAKEtokenid", "status": "active" })),
            ("GET", ["accounts"]) => ok(json!([{ "id": ACCOUNT, "name": "FAKE account" }])),
            ("POST", ["graphql"]) => {
                if state.lacks("analytics") {
                    respond(200, &json!({ "data": null, "errors": [{ "message": "not authorized for that account" }] }))
                } else {
                    let ops: Vec<Value> = state
                        .operations
                        .iter()
                        .map(|(action, n)| json!({ "sum": { "requests": n }, "dimensions": { "actionType": action } }))
                        .collect();
                    let sto: Vec<Value> = state
                        .stored
                        .iter()
                        .map(|(bucket, bytes)| json!({ "max": { "payloadSize": bytes, "metadataSize": 0 }, "dimensions": { "bucketName": bucket } }))
                        .collect();
                    respond(
                        200,
                        &json!({ "data": { "viewer": { "accounts": [{ "ops": ops, "sto": sto }] } }, "errors": null }),
                    )
                }
            }

            // ------------------------------------------------------------------------------------ Workers
            (_, ["accounts", _, "workers", ..]) if state.lacks("workers_scripts") => refused(),
            ("GET", ["accounts", _, "workers", "subdomain"]) => match &state.workers_subdomain {
                Some(sub) => ok(json!({ "subdomain": sub })),
                None => error(404, 10007, "This account does not have a workers.dev subdomain"),
            },
            ("GET", ["accounts", _, "workers", "scripts"]) => {
                ok(Value::Array(state.workers.iter().map(|(name, _)| json!({ "id": name })).collect()))
            }
            ("PUT", ["accounts", _, "workers", "scripts", name]) => {
                let name = (*name).to_string();
                state.workers.retain(|(n, _)| *n != name);
                state.workers.push((name.clone(), body.to_string()));
                ok(json!({ "id": name }))
            }
            ("POST", ["accounts", _, "workers", "scripts", name, "subdomain"]) => {
                if state.workers.iter().any(|(n, _)| n == name) {
                    ok(json!({ "enabled": true }))
                } else {
                    error(404, 10007, "workers.api.error.script_not_found")
                }
            }
            ("DELETE", ["accounts", _, "workers", "scripts", name]) => {
                let before = state.workers.len();
                state.workers.retain(|(n, _)| n != name);
                if state.workers.len() == before {
                    error(404, 10007, "workers.api.error.script_not_found")
                } else {
                    ok(Value::Null)
                }
            }

            // ------------------------------------------------------------------------------------ R2
            // a token without the permission: an empty list, and its writes refused
            ("GET", ["accounts", _, "r2", "buckets"]) if state.lacks("r2") => ok(json!({ "buckets": [] })),
            (_, ["accounts", _, "r2", ..]) if state.lacks("r2") => refused(),
            (_, ["accounts", _, "r2", ..]) if !state.r2 => {
                if let Some(left) = state.r2_on_after {
                    state.r2 = left <= 1;
                    state.r2_on_after = Some(left.saturating_sub(1));
                }
                error(403, 10042, "Please enable R2 through the Cloudflare Dashboard.")
            }
            ("GET", ["accounts", _, "r2", "buckets"]) => {
                let after = query.split('&').find_map(|pair| pair.strip_prefix("start_after=")).unwrap_or_default();
                let mut listed: Vec<Value> =
                    state.buckets.iter().filter(|b| b["name"].as_str().unwrap_or_default() > after).cloned().collect();
                listed.sort_by_key(|b| b["name"].as_str().unwrap_or_default().to_string());
                ok(json!({ "buckets": listed }))
            }
            ("POST", ["accounts", _, "r2", "buckets"]) => {
                let Some(name) = sent["name"].as_str() else { return invalid() };
                if state.buckets.iter().any(|b| b["name"] == name) {
                    return error(409, 10073, "The bucket you tried to create already exists, and you own it.");
                }
                let n = state.buckets.len();
                let made = json!({ "name": name, "creation_date": format!("2026-12-09T10:00:{n:02}.000Z"), "location": "weur", "storage_class": "Standard" });
                state.buckets.push(made.clone());
                ok(made)
            }
            ("GET", ["accounts", _, "r2", "buckets", name]) => {
                match state.buckets.iter().find(|b| b["name"] == *name) {
                    Some(bucket) => ok(bucket.clone()),
                    None => error(404, 10006, "The specified bucket does not exist."),
                }
            }
            ("DELETE", ["accounts", _, "r2", "buckets", name]) => {
                if state.not_empty.iter().any(|b| b == name) {
                    return error(409, 10008, "The bucket you tried to delete is not empty.");
                }
                let before = state.buckets.len();
                state.buckets.retain(|b| b["name"] != *name);
                state.stored.retain(|(b, _)| b != name);
                if state.buckets.len() == before {
                    error(404, 10006, "The specified bucket does not exist.")
                } else {
                    ok(json!({}))
                }
            }

            // ------------------------------------------------------------------------------------ zones and DNS
            (_, ["zones", ..]) if !state.may_edit_dns => refused(),
            ("GET", ["zones"]) => {
                // a token without Zone Read sees no zone
                let seen = state.zones.iter().filter(|z| !state.lacks("zone") && (wanted.is_empty() || **z == wanted));
                ok(Value::Array(seen.map(|z| zone(z)).collect()))
            }
            ("GET", ["zones", _, "dns_records"]) => {
                ok(Value::Array(state.records.iter().filter(|r| r["name"] == wanted.as_str()).cloned().collect()))
            }
            (_, ["zones", _, "dns_records", ..]) if state.lacks("dns") => refused(),
            ("POST", ["zones", _, "dns_records"]) => {
                let mut record = sent;
                if record["type"].is_null() || record["name"].is_null() {
                    return invalid();
                }
                // text records stand beside each other and beside anything else
                let text = |r: &Value| r["type"] == "TXT";
                if !text(&record) && state.records.iter().any(|r| r["name"] == record["name"] && !text(r)) {
                    return error(400, 81053, "An A, AAAA, or CNAME record with that host already exists.");
                }
                record["id"] = json!(state.id("record"));
                state.records.push(record.clone());
                ok(record)
            }
            ("PATCH", ["zones", _, "dns_records", id]) => {
                let Some(record) = state.records.iter_mut().find(|r| r["id"] == *id) else {
                    return error(404, 81044, "Record does not exist.");
                };
                for (key, value) in sent.as_object().into_iter().flatten() {
                    record[key.as_str()] = value.clone();
                }
                ok(record.clone())
            }
            ("DELETE", ["zones", _, "dns_records", id]) => {
                let before = state.records.len();
                state.records.retain(|r| r["id"] != *id);
                if state.records.len() == before {
                    error(404, 81044, "Record does not exist.")
                } else {
                    ok(json!({ "id": id }))
                }
            }

            // ------------------------------------------------------------------------------------ tunnels
            (_, ["accounts", _, "cfd_tunnel", ..]) if state.lacks("tunnel") => refused(),
            ("GET", ["accounts", _, "cfd_tunnel"]) => {
                // the name filter also finds names that only begin alike: the caller has to compare
                let found = state.tunnels.iter().filter(|t| !t.deleted && t.name.starts_with(&wanted));
                ok(Value::Array(
                    found
                        .map(|t| json!({ "id": t.id, "name": t.name, "config_src": t.config_src, "deleted_at": null }))
                        .collect(),
                ))
            }
            ("POST", ["accounts", _, "cfd_tunnel"]) => {
                let Some(name) = sent["name"].as_str() else { return invalid() };
                if state.tunnels.iter().any(|t| !t.deleted && t.name == name) {
                    return error(409, 1013, "You already have a tunnel with that name");
                }
                assert_eq!(sent["config_src"], "cloudflare", "a tunnel moi creates is remotely managed");
                let id = state.id("tunn-moi-");
                state.tunnels.push(Tunnel {
                    id: id.clone(),
                    name: name.to_string(),
                    config_src: "cloudflare".to_string(),
                    config: Value::Null,
                    deleted: false,
                    connectors: Vec::new(),
                });
                ok(json!({ "id": id, "name": name }))
            }
            (_, ["accounts", _, "cfd_tunnel", id, rest @ ..]) => {
                let Some(at) = state.tunnels.iter().position(|t| t.id == *id) else {
                    return error(404, 1003, "Tunnel not found");
                };
                let tunnel = state.tunnels[at].clone();
                match (method, rest) {
                    ("GET", []) => ok(json!({
                        "id": id, "name": tunnel.name, "config_src": tunnel.config_src, "status": "healthy",
                        "deleted_at": if tunnel.deleted { json!("2026-12-01T00:00:00Z") } else { Value::Null },
                    })),
                    _ if tunnel.deleted => error(404, 1003, "Tunnel not found"),
                    ("GET", ["token"]) => ok(json!(format!("FAKEtunnelsecret-of-{id}"))),
                    ("GET", ["connections"]) => ok(Value::Array(tunnel.connectors)),
                    ("DELETE", ["connections"]) => ok(Value::Null),
                    ("GET", ["configurations"]) => {
                        ok(json!({ "tunnel_id": id, "version": 1, "config": tunnel.config }))
                    }
                    ("PUT", ["configurations"]) => {
                        // what the real API insists on: a catch-all, and it comes last
                        let rules = sent["config"]["ingress"].as_array().cloned().unwrap_or_default();
                        if rules.last().is_none_or(|r| r.get("hostname").is_some())
                            || rules.iter().rev().skip(1).any(|r| r.get("hostname").is_none())
                        {
                            return error(
                                400,
                                1056,
                                "The last ingress rule must match all URLs (i.e. it should not have a hostname or path filter)",
                            );
                        }
                        state.tunnels[at].config = sent["config"].clone();
                        if let Some(other) = state.overwrite.take() {
                            state.tunnels[at].config = json!({ "ingress": other });
                        }
                        ok(json!({ "tunnel_id": id, "version": 2, "config": sent["config"] }))
                    }
                    ("DELETE", []) => {
                        state.tunnels[at].deleted = true;
                        ok(json!({ "id": id }))
                    }
                    _ => error(404, 7003, "No route for that URI"),
                }
            }

            // ------------------------------------------------------------------------------------ Access
            (_, ["accounts", _, "access", "organizations"]) if state.lacks("access_org") => refused(),
            ("GET", ["accounts", _, "access", "organizations"]) => {
                if state.organisation {
                    ok(json!({ "name": "FAKE team", "auth_domain": "fake-team.cloudflareaccess.com" }))
                } else {
                    error(404, 9999, "access.api.error.not_found")
                }
            }
            (_, ["accounts", _, "access", ..]) if !state.organisation => {
                error(400, 9999, "access.api.error.not_enabled")
            }
            (_, ["accounts", _, "access", kind @ ("apps" | "policies" | "identity_providers"), rest @ ..]) => {
                let permission = if *kind == "identity_providers" { "access_org" } else { "access" };
                if state.lacks(permission) {
                    // as measured: an empty list, not a refusal; the rest is refused
                    return if method == "GET" && rest.is_empty() { ok(json!([])) } else { refused() };
                }
                let ca = rest.first().and_then(|id| state.cas.iter().position(|c| c.0 == *id));
                let in_use = |state: &State, id: &str| {
                    state.apps.iter().any(|a| a["policies"].as_array().into_iter().flatten().any(|p| p["id"] == id))
                };
                let prefix = match *kind {
                    "apps" => "app-",
                    "policies" => "policy-",
                    _ => "signin-",
                };
                let new_id = if method == "POST" && rest.is_empty() { state.id(prefix) } else { String::new() };
                let two = state.two_on_a_domain;
                let list = match *kind {
                    "apps" => &mut state.apps,
                    "policies" => &mut state.policies,
                    _ => &mut state.sign_ins,
                };
                match (method, rest) {
                    ("GET", []) => ok(Value::Array(list.clone())),
                    ("POST", []) => {
                        let mut made = sent;
                        if made["name"].is_null() {
                            return invalid();
                        }
                        if *kind == "apps" {
                            assert!(
                                made["policies"].as_array().is_some_and(|p| !p.is_empty()),
                                "an application without policies"
                            );
                            if !two && list.iter().any(|a| a["domain"] == made["domain"]) {
                                return error(400, 12130, "access.api.error.conflict: domain already in use");
                            }
                        }
                        if *kind == "policies" {
                            made["reusable"] = json!(true);
                        }
                        made["id"] = json!(new_id);
                        list.push(made.clone());
                        ok(made)
                    }
                    (_, [id, "ca"]) if *kind == "apps" && list.iter().any(|a| a["id"] == *id) => match (method, ca) {
                        ("GET", Some(i)) => ok(json!({ "id": "FAKEca", "public_key": state.cas[i].1 })),
                        ("POST", None) => {
                            let key = format!("ecdsa-sha2-nistp256 AAAAFAKEca{id} open-ssh-ca@cloudflareaccess.org");
                            state.cas.push(((*id).to_string(), key.clone()));
                            ok(json!({ "id": "FAKEca", "public_key": key }))
                        }
                        ("POST", Some(_)) => error(400, 12130, "access.api.error.conflict"),
                        _ => error(404, 12130, "access.api.error.not_found"),
                    },
                    (_, [id]) => {
                        let Some(at) = list.iter().position(|a| a["id"] == *id) else {
                            return error(404, 12130, "access.api.error.not_found");
                        };
                        match method {
                            "GET" => ok(list[at].clone()),
                            "PUT" => {
                                let mut put = sent;
                                assert!(put.get("id").is_none(), "read-only fields sent back");
                                put["id"] = json!(id);
                                if *kind == "policies" {
                                    put["reusable"] = json!(true);
                                }
                                list[at] = put.clone();
                                ok(put)
                            }
                            "DELETE" => {
                                if *kind == "policies" && in_use(&state, id) {
                                    return error(400, 12131, "access.api.error.policy_in_use");
                                }
                                let list = match *kind {
                                    "apps" => &mut state.apps,
                                    "policies" => &mut state.policies,
                                    _ => &mut state.sign_ins,
                                };
                                list.remove(at);
                                state.cas.retain(|c| c.0 != *id);
                                ok(json!({ "id": id }))
                            }
                            _ => error(404, 7003, "No route for that URI"),
                        }
                    }
                    _ => error(404, 7003, "No route for that URI"),
                }
            }
            _ => error(404, 7003, "No route for that URI"),
        }
    }
}

/// What a connected cloudflared answers on its metrics address.
pub fn serve_metrics(fixture: &FixtureHost, address: &str, connections: u64) {
    let handler: HttpHandler = Arc::new(move |_authority, _raw| {
        let status = if connections > 0 { 200 } else { 503 };
        let body =
            json!({ "status": status, "readyConnections": connections, "connectorId": "FAKEconnector" }).to_string();
        format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}", body.len())
            .into_bytes()
    });
    fixture.set_http_at(address, handler);
}

/// The public name answering as a tunnel with an SSH origin does: a WebSocket whose first message is
/// the server's banner.
pub fn serve_ssh_over_websocket(fixture: &FixtureHost, hostname: &str, banner: &'static str) {
    let handler: HttpHandler = Arc::new(move |_authority, raw| {
        let head = String::from_utf8_lossy(raw).to_lowercase();
        assert!(
            head.contains("upgrade: websocket")
                && head.contains("sec-websocket-key:")
                && head.contains("sec-websocket-version: 13"),
            "not a WebSocket handshake:\n{head}"
        );
        let mut out = b"HTTP/1.1 101 Switching Protocols\r\nUpgrade: websocket\r\nConnection: Upgrade\r\nSec-WebSocket-Accept: unchecked\r\n\r\n".to_vec();
        out.extend([0x82, u8::try_from(banner.len()).unwrap()]);
        out.extend(banner.as_bytes());
        out
    });
    fixture.set_http_at(&format!("{hostname}:443"), handler);
}

/// Be moi's Worker `script` at `<script>.FAKEsub.workers.dev`: what it found when it connected
/// to the address it was asked for, `Some(banner)` when something answered. A request without moi's
/// key is refused, as the Worker does.
pub fn serve_worker(fixture: &FixtureHost, script: &str, reached: Option<&'static str>) {
    let handler: HttpHandler = Arc::new(move |_authority, raw| {
        let head = String::from_utf8_lossy(raw).to_lowercase();
        if !head.lines().any(|l| l.starts_with("x-moi-key: ") && l.len() > "x-moi-key: ".len()) {
            return respond(403, &json!({ "error": "not moi" }));
        }
        let target = head.lines().next().unwrap_or_default().split_whitespace().nth(1).unwrap_or_default().to_string();
        let address = target.split("host=").nth(1).and_then(|r| r.split('&').next()).unwrap_or("198.51.100.9");
        match reached {
            Some(banner) => respond(200, &json!({ "address": address, "port": 22, "reached": true, "banner": banner })),
            None => respond(
                200,
                &json!({ "address": address, "port": 22, "reached": false, "error": "Network connection lost." }),
            ),
        }
    });
    fixture.set_http_at(&format!("{script}.FAKEsub.workers.dev:443"), handler);
}
