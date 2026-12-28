//! Cloudflare, with one API token: the client every part of moi uses, and under it the token and
//! what it may do (`token`), the pieces moi keeps there (`pieces`: one tunnel per server, its rules,
//! DNS records, Access applications and policies), the tunnel's connector on this machine
//! (`tunnel`) and moi's R2 buckets with the guard of the free limits (`r2`).
//! ARCHITECTURE.md § Cloudflare.
//!
//! Nothing here looks for something to reuse: moi makes its own pieces, knows them again by their
//! mark and by the ids in `moi.db`, and touches nothing else in the account.

/// What a request that found no way to Cloudflare says first: the daemon's daily look that ends so
/// tries again a minute later (a server that has just started may not reach the internet yet).
pub const UNREACHABLE: &str = "Cloudflare's API cannot be reached";

pub mod pieces;
pub mod r2;
pub mod reach;
pub mod rivals;
pub mod token;
pub mod tunnel;

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::config::Secret;
use crate::host::Host;
use crate::net::Client;

pub const API: &str = "https://api.cloudflare.com/client/v4";
/// The error code of an account that has not switched R2 on.
const R2_NOT_ENABLED: u64 = 10042;

pub(crate) fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

/// Why a call to Cloudflare did not give an answer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ApiError {
    /// The token may not do this.
    Forbidden,
    /// The token itself is not accepted.
    Unauthorized,
    NotFound,
    /// The account has not switched R2 on: Cloudflare wants that done in its dashboard.
    R2NotEnabled,
    /// Cloudflare was not reached, or did not answer as an API does.
    Unreachable(String),
    /// Cloudflare answered, and refused for a reason of its own.
    Other(String),
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            ApiError::Forbidden => f.write_str("the API token is not allowed to do this"),
            ApiError::Unauthorized => f.write_str("the API token is not valid"),
            ApiError::NotFound => f.write_str("not found"),
            ApiError::R2NotEnabled => f.write_str("R2 is not switched on for this Cloudflare account"),
            ApiError::Unreachable(why) | ApiError::Other(why) => f.write_str(why),
        }
    }
}

/// A zone of the account: where a host name's records live, and whose account it is.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Zone {
    pub id: String,
    pub name: String,
    pub account: String,
}

fn zone_of(v: &Value) -> Zone {
    Zone {
        id: text(&v["id"]).to_string(),
        name: text(&v["name"]).to_string(),
        account: text(&v["account"]["id"]).to_string(),
    }
}

/// Cloudflare's API, with one token.
#[derive(Debug, Clone)]
pub struct Api {
    client: Client,
    token: Secret,
    base: String,
    /// Where the changes made through it are recorded (ARCHITECTURE.md § How moi talks).
    host: Arc<dyn Host>,
}

impl Api {
    pub fn new(host: &Arc<dyn Host>, token: Secret) -> Self {
        let base = host.env("MOI_CF_API_URL").unwrap_or_else(|| API.to_string());
        Self {
            client: Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(30)),
            token,
            base,
            host: Arc::clone(host),
        }
    }

    /// The host the calls go out from, whose record keeps what they changed.
    pub fn host(&self) -> &dyn Host {
        self.host.as_ref()
    }

    pub(crate) fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, ApiError> {
        let mut headers = vec![("Authorization".to_string(), format!("Bearer {}", self.token.expose()))];
        let raw = body.map(Value::to_string);
        if raw.is_some() {
            headers.push(("Content-Type".to_string(), "application/json".to_string()));
        }
        let response = self
            .client
            .send(method, &format!("{}{path}", self.base), &headers, raw.as_deref().map(str::as_bytes))
            .map_err(|e| ApiError::Unreachable(format!("{UNREACHABLE}: {e}")))?;
        let answer: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
        let errors = || answer["errors"].as_array().into_iter().flatten();
        match response.status {
            200..=299 if answer["success"] != false => Ok(answer["result"].clone()),
            // "Please enable R2 through the Cloudflare Dashboard": not a missing permission
            _ if errors().any(|e| e["code"] == R2_NOT_ENABLED) => Err(ApiError::R2NotEnabled),
            401 => Err(ApiError::Unauthorized),
            403 => Err(ApiError::Forbidden),
            404 => Err(ApiError::NotFound),
            // 10000 is Cloudflare's "Authentication error": a token without the permission
            _ if errors().any(|e| e["code"] == 10000) => Err(ApiError::Forbidden),
            status @ 500..=599 => Err(ApiError::Unreachable(format!("Cloudflare answered {status}"))),
            status => {
                let said: Vec<&str> = errors().map(|e| text(&e["message"])).collect();
                Err(ApiError::Other(format!(
                    "Cloudflare answered {status}: {}",
                    if said.is_empty() { "no explanation".to_string() } else { said.join("; ") }
                )))
            }
        }
    }

    /// Upload a Worker as one ES module, with its metadata (Cloudflare's multipart form).
    pub(crate) fn put_module(&self, path: &str, metadata: &Value, name: &str, script: &str) -> Result<Value, ApiError> {
        const BOUNDARY: &str = "moi-worker-upload";
        let body = format!(
            "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"metadata\"\r\nContent-Type: application/json\r\n\r\n{metadata}\r\n--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{name}\"; filename=\"{name}\"\r\nContent-Type: application/javascript+module\r\n\r\n{script}\r\n--{BOUNDARY}--\r\n"
        );
        let headers = vec![
            ("Authorization".to_string(), format!("Bearer {}", self.token.expose())),
            ("Content-Type".to_string(), format!("multipart/form-data; boundary={BOUNDARY}")),
        ];
        let response = self
            .client
            .send("PUT", &format!("{}{path}", self.base), &headers, Some(body.as_bytes()))
            .map_err(|e| ApiError::Unreachable(format!("{UNREACHABLE}: {e}")))?;
        let answer: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
        match response.status {
            200..=299 if answer["success"] != false => Ok(answer["result"].clone()),
            401 => Err(ApiError::Unauthorized),
            403 => Err(ApiError::Forbidden),
            _ if answer["errors"].as_array().into_iter().flatten().any(|e| e["code"] == 10000) => {
                Err(ApiError::Forbidden)
            }
            status => Err(ApiError::Other(format!("Cloudflare answered {status} to the Worker's upload"))),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<Value>, ApiError> {
        self.call("GET", path, None).map(|r| r.as_array().cloned().unwrap_or_default())
    }

    /// Whether the token may create things at `path`. Asked with an empty body, which Cloudflare has
    /// to refuse whoever sends it: a token that may write is told what the body lacks, one that may
    /// not is told so. Nothing is made either way. This is how "none" is told from "not allowed to
    /// see": Access answers a token without its permission an **empty list**, never a refusal.
    pub fn may_write(&self, path: &str) -> Result<bool, ApiError> {
        match self.call("POST", path, Some(&json!({}))) {
            // an account without R2 says so to a token that may write there
            Ok(_) | Err(ApiError::Other(_) | ApiError::NotFound | ApiError::R2NotEnabled) => Ok(true),
            Err(ApiError::Forbidden) => Ok(false),
            Err(e) => Err(e),
        }
    }

    // -------------------------------------------------------------------------------------------- zones and DNS

    /// The zone a hostname is in: the longest suffix that is a zone this token sees.
    pub fn zone(&self, hostname: &str) -> Result<Option<Zone>, ApiError> {
        let labels: Vec<&str> = hostname.split('.').collect();
        for start in 0..labels.len().saturating_sub(1) {
            let name = labels[start..].join(".");
            if let Some(zone) = self.list(&format!("/zones?name={}", crate::net::encode(&name)))?.first() {
                return Ok(Some(zone_of(zone)));
            }
        }
        Ok(None)
    }

    /// Every zone the token sees.
    pub fn zones(&self) -> Result<Vec<Zone>, ApiError> {
        Ok(self.list("/zones?per_page=50")?.iter().map(zone_of).collect())
    }

    /// What is wrong with the token for the DNS of `hostname`: `Ok(None)` when it can read its records,
    /// `Ok(Some(why))` when the token is at fault, `Err` when Cloudflare could not be asked.
    pub fn lacks_dns(&self, hostname: &str) -> Result<Option<String>, ApiError> {
        let read = self.zone(hostname).and_then(|zone| match zone {
            Some(zone) => self.dns_records(&zone.id, hostname).map(|_| true),
            None => Ok(false),
        });
        match read {
            Ok(true) => Ok(None),
            Ok(false) | Err(ApiError::Forbidden) => Ok(Some(format!(
                "the token cannot see the zone of {hostname}: it needs Zone → DNS → Edit, with that zone among its Zone Resources"
            ))),
            Err(ApiError::Unauthorized) => Ok(Some("Cloudflare does not accept the token".to_string())),
            Err(e) => Err(e),
        }
    }

    pub fn dns_records(&self, zone: &str, hostname: &str) -> Result<Vec<Value>, ApiError> {
        self.list(&format!("/zones/{zone}/dns_records?name={}", crate::net::encode(hostname)))
    }

    /// Every record of a zone (up to 5000), to tell which names have a record of their own.
    pub fn zone_records(&self, zone: &str) -> Result<Vec<Value>, ApiError> {
        self.list(&format!("/zones/{zone}/dns_records?per_page=5000"))
    }

    /// Any record, as Cloudflare takes it (`type`, `name`, `content`, `proxied`, `ttl`, `comment`). Returns it
    /// as created, its id among it.
    pub fn create_record(&self, zone: &str, record: &Value) -> Result<Value, ApiError> {
        self.call("POST", &format!("/zones/{zone}/dns_records"), Some(record))
    }

    /// Change the fields `change` names of a record; the others stay.
    pub fn patch_record(&self, zone: &str, id: &str, change: &Value) -> Result<Value, ApiError> {
        self.call("PATCH", &format!("/zones/{zone}/dns_records/{id}"), Some(change))
    }

    pub fn delete_record(&self, zone: &str, id: &str) -> Result<(), ApiError> {
        self.call("DELETE", &format!("/zones/{zone}/dns_records/{id}"), None).map(|_| ())
    }

    // -------------------------------------------------------------------------------------------- tunnels

    /// The account's tunnels that are not deleted; with a name, those of that name.
    pub fn tunnels(&self, account: &str, name: Option<&str>) -> Result<Vec<Value>, ApiError> {
        let name = name.map(|n| format!("&name={}", crate::net::encode(n))).unwrap_or_default();
        self.list(&format!("/accounts/{account}/cfd_tunnel?is_deleted=false&per_page=1000{name}"))
    }

    pub fn tunnel(&self, account: &str, id: &str) -> Result<Value, ApiError> {
        self.call("GET", &format!("/accounts/{account}/cfd_tunnel/{id}"), None)
    }

    /// A remotely managed tunnel (its rules kept by Cloudflare). Returns its id.
    pub fn create_tunnel(&self, account: &str, name: &str) -> Result<String, ApiError> {
        let body = json!({ "name": name, "config_src": "cloudflare" });
        self.call("POST", &format!("/accounts/{account}/cfd_tunnel"), Some(&body)).map(|t| text(&t["id"]).to_string())
    }

    /// The token a connector runs the tunnel with.
    pub fn tunnel_token(&self, account: &str, id: &str) -> Result<Secret, ApiError> {
        let token = self.call("GET", &format!("/accounts/{account}/cfd_tunnel/{id}/token"), None)?;
        Ok(Secret::new(text(&token).to_string()))
    }

    /// The connectors that serve the tunnel right now, as Cloudflare lists them (`id`, `version`,
    /// `conns` with `origin_ip` and `colo_name`).
    pub fn tunnel_connectors(&self, account: &str, id: &str) -> Result<Vec<Value>, ApiError> {
        self.list(&format!("/accounts/{account}/cfd_tunnel/{id}/connections"))
    }

    /// The whole remote configuration of a tunnel (`ingress` among it).
    pub fn configuration(&self, account: &str, id: &str) -> Result<Value, ApiError> {
        self.call("GET", &format!("/accounts/{account}/cfd_tunnel/{id}/configurations"), None)
            .map(|r| r["config"].clone())
    }

    /// Replace the tunnel's configuration: a full replace, so `config` is everything that was read
    /// (keys moi does not know included) with the one change made.
    pub fn put_configuration(&self, account: &str, id: &str, config: &Value) -> Result<(), ApiError> {
        let path = format!("/accounts/{account}/cfd_tunnel/{id}/configurations");
        self.call("PUT", &path, Some(&json!({ "config": config }))).map(|_| ())
    }

    /// Delete a tunnel: its stale connections first, which Cloudflare requires.
    pub fn delete_tunnel(&self, account: &str, id: &str) -> Result<(), ApiError> {
        match self.call("DELETE", &format!("/accounts/{account}/cfd_tunnel/{id}/connections"), None) {
            Ok(_) | Err(ApiError::NotFound) => {}
            Err(e) => return Err(e),
        }
        self.call("DELETE", &format!("/accounts/{account}/cfd_tunnel/{id}"), None).map(|_| ())
    }

    // -------------------------------------------------------------------------------------------- R2

    /// Every bucket of the account, as Cloudflare lists them (`name`, `creation_date`). An empty list
    /// is "none, or not allowed to see": see [`Api::may_write`].
    pub fn r2_buckets(&self, account: &str) -> Result<Vec<Value>, ApiError> {
        let mut found: Vec<Value> = Vec::new();
        loop {
            let after = found.last().map(|b| format!("&start_after={}", crate::net::encode(text(&b["name"]))));
            let path = format!("/accounts/{account}/r2/buckets?per_page=1000{}", after.unwrap_or_default());
            let page = self.call("GET", &path, None)?["buckets"].as_array().cloned().unwrap_or_default();
            let full = page.len() >= 1000;
            found.extend(page);
            if !full {
                return Ok(found);
            }
        }
    }

    /// One bucket by its name. `NotFound`: the account has none of that name.
    pub fn r2_bucket(&self, account: &str, name: &str) -> Result<Value, ApiError> {
        self.call("GET", &format!("/accounts/{account}/r2/buckets/{}", crate::net::encode(name)), None)
    }

    /// A private bucket (R2 has no other kind until somebody opens one), where Cloudflare places it.
    /// Returns it as created, its `creation_date` among it.
    pub fn create_r2_bucket(&self, account: &str, name: &str) -> Result<Value, ApiError> {
        self.call("POST", &format!("/accounts/{account}/r2/buckets"), Some(&json!({ "name": name })))
    }

    /// Delete a bucket, which Cloudflare does only when it is empty.
    pub fn delete_r2_bucket(&self, account: &str, name: &str) -> Result<(), ApiError> {
        self.call("DELETE", &format!("/accounts/{account}/r2/buckets/{}", crate::net::encode(name)), None).map(|_| ())
    }

    /// The first account the token sees: where moi's buckets go when nothing else says which.
    pub fn first_account(&self) -> Result<Option<String>, ApiError> {
        Ok(self.list("/accounts")?.first().map(|a| text(&a["id"]).to_string()).filter(|id| !id.is_empty()))
    }

    // -------------------------------------------------------------------------------------------- Access

    /// The account's Zero Trust organisation (`auth_domain`, `name`). `NotFound`: it has none yet.
    pub fn organization(&self, account: &str) -> Result<Value, ApiError> {
        self.call("GET", &format!("/accounts/{account}/access/organizations"), None)
    }

    /// What Access has of a kind (`apps`, `policies`, `identity_providers`). An empty list is "none,
    /// or not allowed to see": see [`Api::may_write`].
    pub fn access(&self, account: &str, kind: &str) -> Result<Vec<Value>, ApiError> {
        self.list(&format!("/accounts/{account}/access/{kind}?per_page=1000"))
    }

    /// Returns the piece as created, its id among it.
    pub fn create_access(&self, account: &str, kind: &str, body: &Value) -> Result<Value, ApiError> {
        self.call("POST", &format!("/accounts/{account}/access/{kind}"), Some(body))
    }

    /// Replace a piece: `body` is all of it.
    pub fn put_access(&self, account: &str, kind: &str, id: &str, body: &Value) -> Result<Value, ApiError> {
        self.call("PUT", &format!("/accounts/{account}/access/{kind}/{id}"), Some(body))
    }

    pub fn delete_access(&self, account: &str, kind: &str, id: &str) -> Result<(), ApiError> {
        self.call("DELETE", &format!("/accounts/{account}/access/{kind}/{id}"), None).map(|_| ())
    }
}

// ------------------------------------------------------------------------------------------------ looking after it

/// One piece moi has at Cloudflare or for it on this machine, and how it stands.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Piece {
    pub kind: &'static str,
    pub name: String,
    pub ok: bool,
    /// `ok`, what is wrong with it, or what was done about it.
    pub state: String,
}

/// Everything moi has at Cloudflare: `moi cloudflare status`, and what the daemon's daily look found.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Report {
    pub account: String,
    pub pieces: Vec<Piece>,
    /// What the token lacks of what moi does today, and of what moi's buckets will need.
    pub token_lacks: Vec<&'static str>,
    pub token_lacks_later: Vec<&'static str>,
    /// What was put right (the daemon), and what could not be.
    pub fixed: Vec<String>,
    pub problems: Vec<String>,
}

/// Look at every piece (`act = false`) or put moi's own right (`act = true`, the daemon's daily
/// job): the tunnel, its connector here, and for every name its sign-in, rule and record. A piece
/// that cannot be put right is a problem, said and never worked around.
pub fn keep(host: &Arc<dyn Host>, loaded: &crate::config::Loaded, db: &crate::state::db::Db, act: bool) -> Report {
    let report = look(host, loaded, db, act);
    // for the screen, which never asks Cloudflare: what this look found, and since when
    if report.account.is_empty() && report.problems.is_empty() {
        db.unset_setting(STANDING);
    } else {
        let now = crate::host::unix_seconds(host.now());
        let since = (!report.problems.is_empty()).then(|| standing(db).and_then(|before| before.since).unwrap_or(now));
        let found = Standing { at: now, since, problems: report.problems.clone() };
        db.set_setting(STANDING, &serde_json::to_string(&found).unwrap_or_default());
    }
    report
}

/// What the daemon's look at moi's DNS records did.
#[derive(Debug, Clone, Default)]
pub struct Records {
    pub looked: usize,
    /// Each record something else had changed, put back: the name, how it was, who probably did it.
    pub put_back: Vec<String>,
    pub problem: Option<String>,
}

/// The daemon's look at moi's DNS records (the catch-all and every public name), every ten minutes:
/// a record something else changed is put back, and that is written down with who probably did it
/// (`rivals::overwritten`). Twice within the hour is a problem on the screen and in `moi status`.
pub fn keep_records(host: &Arc<dyn Host>, loaded: &crate::config::Loaded, db: &crate::state::db::Db) -> Records {
    use pieces::{Account, Pieces, Route, Was};
    let mut done = Records::default();
    let pieces = Pieces::load(db);
    let Some(tunnel) = pieces.tunnel.clone() else { return done };
    let Some(secret) = token::stored(host.as_ref(), loaded) else { return done };
    let api = Api::new(host, secret);
    let server = loaded.config.server.name.clone();
    let account = Account { api: &api, id: &pieces.account, server: &server };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    // what was left halfway is not made whole again: whether it is wanted, only the user knows
    let half = half_made(db);
    done.problem = half.first().map(|name| halfway(name));
    let whole = |r: &&Route| r.record.is_some() && !half.contains(&r.hostname);
    let mut routes: Vec<Route> = pieces.routes.iter().filter(whole).cloned().collect();
    routes.extend(pieces.wildcards.iter().filter(|w| !w.theirs && w.record.is_some()).map(|w| Route {
        hostname: format!("*.{}", w.domain),
        zone: w.zone.clone(),
        record: w.record.clone(),
        ..Route::default()
    }));
    for mut route in routes {
        done.looked += 1;
        match account.ensure_record(&mut route, &tunnel, true) {
            Ok(Was::Right) => {}
            Ok(Was::Wrong(how)) => {
                let who = rivals::overwritten(host.as_ref(), &docker, db, &route.hostname, &how);
                done.put_back.push(match who {
                    Some(who) => format!("{} had been changed to {how}, probably by {who}: put back", route.hostname),
                    None => format!("{} had been changed to {how} by something else: put back", route.hostname),
                });
            }
            Ok(Was::Missing) => done.put_back.push(format!("{} had been deleted: made again", route.hostname)),
            Err(why) => {
                done.problem.get_or_insert(why);
            }
        }
    }
    done
}

/// The public names that were left halfway, by a stop in the middle of making one or taking one away: moi
/// has pieces for them at Cloudflare, and no settings.
#[must_use]
pub fn half_made(db: &crate::state::db::Db) -> Vec<String> {
    let book = crate::routes::Book::load(db);
    let pieces = pieces::Pieces::load(db);
    pieces
        .routes
        .into_iter()
        .filter(|r| r.through_proxy && book.entry(&r.hostname).is_none())
        .map(|r| r.hostname)
        .collect()
}

/// What is said of a name that was left halfway.
fn halfway(name: &str) -> String {
    format!(
        "the public name {name} was left halfway, made or taken away: `moi route remove {name}` takes away what there is of it, and `moi route add` makes it again"
    )
}

/// The setting in `moi.db` that holds what the last look found.
pub const STANDING: &str = "cloudflare.standing";

/// What the last look at Cloudflare found wrong (`moi cloudflare status` or the daemon's), and
/// since when something has been: the screen's problem.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub struct Standing {
    pub at: i64,
    pub since: Option<i64>,
    pub problems: Vec<String>,
}

pub fn standing(db: &crate::state::db::Db) -> Option<Standing> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}

fn look(host: &Arc<dyn Host>, loaded: &crate::config::Loaded, db: &crate::state::db::Db, act: bool) -> Report {
    use pieces::Pieces;
    let pieces = Pieces::load(db);
    let mut report = Report { account: pieces.account.clone(), ..Report::default() };
    let Some(secret) = token::stored(host.as_ref(), loaded) else {
        if pieces != Pieces::default() {
            report
                .problems
                .push(format!(
                    "moi has a tunnel, records or buckets at Cloudflare, and no API token (the secret {}) to look at them with: `moi route add` or `moi cloudflare r2` at a terminal asks for it",
                    token::SECRET
                ));
        }
        return report;
    };
    let api = Api::new(host, secret.clone());
    let buckets = r2::Buckets::load(db) != r2::Buckets::default() || loaded.config.backup.offsite.r2_guard.enabled;
    // the daily look tries the token as well, where moi has something there: a permission that was
    // taken away is said before it is needed
    if !act || !pieces.account.is_empty() || buckets {
        match token::try_it(host, &api, &secret, loaded.config.cloudflare.domain.as_deref()) {
            Ok(trial) => {
                // what public names need first; what only other parts of moi need (the buckets) after
                let later = trial.missing().into_iter().map(|p| p.name).filter(|n| !trial.lacks.contains(n)).collect();
                (report.token_lacks, report.token_lacks_later) = (trial.lacks, later);
            }
            Err(e) => report.problems.push(format!("the API token cannot be tried: {e}")),
        }
        report.problems.extend(report.token_lacks.iter().map(|p| format!("the API token lacks {p}")));
    }
    if !pieces.account.is_empty() {
        tunnel_pieces(host, loaded, db, &api, pieces, act, &mut report);
    }
    r2::status(host, &loaded.config, db, &api, &secret, &mut report);
    report
}

/// The tunnel, its connector here, and for every name its sign-in, rule and record.
fn tunnel_pieces(
    host: &Arc<dyn Host>,
    loaded: &crate::config::Loaded,
    db: &crate::state::db::Db,
    api: &Api,
    mut pieces: pieces::Pieces,
    act: bool,
    report: &mut Report,
) {
    use pieces::{Account, Was};
    let server = loaded.config.server.name.clone();
    let account = Account { api, id: &pieces.account.clone(), server: &server };
    let note = |report: &mut Report, kind: &'static str, name: String, was: Result<Was, String>| {
        let (ok, state) = match was {
            Ok(Was::Right) => (true, "ok".to_string()),
            Ok(Was::Missing) if act => (true, "was gone: made again".to_string()),
            Ok(Was::Wrong(how)) if act => (true, format!("was wrong ({how}): put right")),
            Ok(Was::Missing) => (false, "gone".to_string()),
            Ok(Was::Wrong(how)) => (false, format!("wrong ({how})")),
            Err(why) => (false, why),
        };
        match (ok, state.as_str()) {
            (true, "ok") => {}
            (true, _) => report.fixed.push(format!("{kind} {name} {state}")),
            (false, _) => report.problems.push(format!("{kind} {name}: {state}")),
        }
        report.pieces.push(Piece { kind, name, ok, state });
    };
    let tunnel_name = pieces::tunnel_name(&server);
    let tunnel = account.ensure_tunnel(&mut pieces, act);
    note(report, "tunnel", tunnel_name, tunnel);
    pieces.save(db);
    let Some(id) = pieces.tunnel.clone() else { return };

    // its connector on this machine: the pinned program, the secret, the service, connected
    let connector = api
        .tunnel_token(account.id, &id)
        .map_err(|e| format!("the tunnel's secret cannot be read: {e}"))
        .and_then(|secret| {
            let todo = tunnel::needs(host.as_ref(), Some(&secret));
            match (todo.is_empty(), act) {
                (true, _) => match tunnel::standing(host) {
                    tunnel::Standing::Connected(_) => Ok(Was::Right),
                    tunnel::Standing::NotConnected(why) => Err(why),
                    tunnel::Standing::Absent => Err(format!("{} is not on this server", tunnel::SERVICE)),
                },
                (false, true) => tunnel::connect(host, &secret).map(|_| Was::Wrong(todo.join("; "))),
                (false, false) => Ok(Was::Wrong(todo.join("; "))),
            }
        });
    let runs =
        tunnel::PROGRAM.started_by(host.as_ref(), tunnel::UNIT).unwrap_or_else(|| tunnel::PROGRAM.version.to_string());
    note(report, "connector", format!("{} (cloudflared {runs})", tunnel::SERVICE), connector);

    let with_access = pieces.routes.iter().any(|r| !r.app_kind.is_empty());
    let mut pin = String::new();
    if with_access {
        let policy = account.ensure_only_me(&mut pieces, act);
        note(report, "policy", format!("{} ({})", pieces::ONLY_ME, pieces.email.clone().unwrap_or_default()), policy);
        match account.ensure_otp(&mut pieces, act) {
            Ok((id, was)) => {
                pin = id;
                note(report, "sign-in", "one-time PIN".to_string(), Ok(was));
            }
            Err(why) => note(report, "sign-in", "one-time PIN".to_string(), Err(why)),
        }
    }
    let only_me = pieces.only_me.clone().unwrap_or_default();
    let book = crate::routes::Book::load(db);
    let half = half_made(db);
    report.problems.extend(half.iter().map(|name| halfway(name)));
    for mut route in pieces.routes.clone().into_iter().filter(|r| !half.contains(&r.hostname)) {
        let name = route.hostname.clone();
        // the paths the name's settings open to everybody: one that has no application yet (a path
        // added to the settings since they were made) gets it here
        for want in book.entry(&name).map(crate::routes::public::open_apps).unwrap_or_default() {
            match route.open.iter_mut().find(|open| open.name == want.name) {
                Some(open) => open.addresses = want.addresses,
                None => route.open.push(want),
            }
        }
        if !route.app_kind.is_empty() {
            let ssh = route.service.starts_with("ssh://");
            let app = account.ensure_app(&name, ssh, &mut route.app, &only_me, &pin, act);
            note(report, "application", pieces::app_name(&name), app);
        }
        if !route.open.is_empty() {
            let policy = account.ensure_public_api(&mut pieces, act);
            if policy != Ok(Was::Right) {
                note(report, "policy", pieces::PUBLIC_API.to_string(), policy);
            }
            let everybody = pieces.public_api.clone().unwrap_or_default();
            for open in &mut route.open {
                let app = account.ensure_open(open, &everybody, act);
                note(report, "application", open.name.clone(), app);
            }
        }
        // a name that goes to the proxy has no rule of its own: its domain's two rules carry it
        if !route.through_proxy {
            let rule = account
                .put_rule(host.as_ref(), &id, &name, &route.service, act)
                .map(|missing| if missing { Was::Missing } else { Was::Right });
            note(report, "rule", format!("{name} → {}", route.service), rule);
        }
        let record = account.ensure_record(&mut route, &id, act);
        note(report, "record", format!("CNAME {name}"), record);
        *pieces.route_mut(&name) = route;
    }
    for mut wildcard in pieces.wildcards.clone().into_iter().filter(|w| !w.theirs) {
        let name = format!("*.{}", wildcard.domain);
        let mut route = pieces::Route {
            hostname: name.clone(),
            zone: wildcard.zone.clone(),
            record: wildcard.record.clone(),
            ..pieces::Route::default()
        };
        let record = account.ensure_record(&mut route, &id, act);
        note(report, "record", format!("CNAME {name}"), record);
        wildcard.record = route.record;
        pieces.wildcards.retain(|w| w.domain != wildcard.domain);
        pieces.wildcards.push(wildcard);
    }
    for domain in pieces.domains.clone() {
        let rules = account
            .put_domain(host.as_ref(), &id, &domain, act)
            .map(|missing| if missing { Was::Missing } else { Was::Right });
        note(report, "rule", format!("{0} and *.{0} → {1}", domain.name, domain.service), rules);
    }
    pieces.save(db);
}

pub fn render(report: &Report) -> String {
    if report.account.is_empty() && report.problems.is_empty() {
        return "moi has nothing at Cloudflare yet: `moi ssh up` makes this server's tunnel for SSH, `moi route add` a public name for an app, `moi cloudflare r2` the buckets for backups and shared links\n".to_string();
    }
    let mut out = format!("What moi has in the Cloudflare account {}\n", report.account);
    for piece in &report.pieces {
        out.push_str(&format!(
            "  {} {:<12} {}{}\n",
            if piece.ok { "✓" } else { "✗" },
            piece.kind,
            piece.name,
            if piece.state == "ok" { String::new() } else { format!(": {}", piece.state) }
        ));
    }
    for lack in &report.token_lacks {
        out.push_str(&format!("  ✗ the API token lacks {lack}\n"));
    }
    for lack in &report.token_lacks_later {
        out.push_str(&format!("  · the API token will need {lack} (for moi's R2 buckets)\n"));
    }
    if !report.token_lacks.is_empty() || !report.token_lacks_later.is_empty() {
        out.push_str(&format!(
            "  To add a permission and keep the token's value: {} → ⋯ next to the token → Edit → + Add more → Continue to summary → Update token\n",
            token::TOKENS_PAGE
        ));
    }
    if report.token_lacks.is_empty() && !report.account.is_empty() {
        out.push_str("  ✓ the API token may do what moi needs\n");
    }
    out
}
