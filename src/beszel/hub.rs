//! Beszel's hub, through its own API (ARCHITECTURE.md § Beszel (The hub)): the first user, the
//! login, the hub's public key and the `systems` collection. moi writes nothing else of a hub: never
//! its `config.yml`, never an alert.
//!
//! The hub is PocketBase with Beszel's routes beside it. It lets a client sign in ten times a minute,
//! so a session is kept for the life of the process and used again ([`Hub::open`]).

use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde_json::{Value, json};

use crate::host::Host;
use crate::net::Client;

const TIMEOUT: Duration = Duration::from_secs(10);

/// Why the hub could not be worked with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// The hub answered and does not take the login moi has.
    Refused(String),
    /// Anything else: it does not answer, or not as a hub does.
    Other(String),
}

impl std::fmt::Display for Trouble {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Refused(why) | Self::Other(why) => f.write_str(why),
        }
    }
}

/// A system as the hub holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct System {
    pub id: String,
    pub name: String,
    /// An address, or the path of a socket as the hub sees it.
    pub host: String,
    /// `up`, `down`, `paused` or `pending`.
    pub status: String,
    /// When the hub last wrote the record, in Unix seconds: each reading it takes from the agent,
    /// and each change of its status. `None` where the hub does not say.
    pub updated: Option<i64>,
}

/// What the hub says of itself to somebody signed in.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Info {
    /// The public key its agents let in, as a line of `authorized_keys`.
    pub key: String,
    pub version: String,
}

/// A session with a hub.
pub struct Hub {
    client: Client,
    base: String,
    token: String,
    /// The id of the user moi is signed in as: a system belongs to the users it names.
    user: String,
}

impl std::fmt::Debug for Hub {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Hub").field("base", &self.base).field("user", &self.user).finish_non_exhaustive()
    }
}

/// The session of the call before: whose it is (the host, the hub, the user), the token, the user's id.
static SESSION: Mutex<Option<(String, String, String)>> = Mutex::new(None);

fn client(host: &Arc<dyn Host>) -> Client {
    Client::new(Arc::clone(host)).with_timeout(TIMEOUT)
}

fn json_headers(token: Option<&str>) -> Vec<(String, String)> {
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    if let Some(token) = token {
        headers.push(("Authorization".to_string(), token.to_string()));
    }
    headers
}

/// What an answer that is not the expected one says, shortly.
fn said(status: u16, body: &[u8]) -> String {
    let answer: Value = serde_json::from_slice(body).unwrap_or(Value::Null);
    let words = answer["err"].as_str().or_else(|| answer["message"].as_str()).unwrap_or_default();
    if words.is_empty() { format!("HTTP {status}") } else { format!("HTTP {status}: {words}") }
}

/// Whether the hub at `base` answers as a healthy one.
///
/// # Errors
/// Why not, in words.
pub fn healthy(host: &Arc<dyn Host>, base: &str) -> Result<(), String> {
    match client(host).send("GET", &format!("{base}/api/health"), &[], None) {
        Ok(response) if response.status == 200 => Ok(()),
        Ok(response) => Err(format!("it answers HTTP {}", response.status)),
        Err(e) => Err(format!("it does not answer ({e})")),
    }
}

/// Whether the hub has no user yet.
///
/// # Errors
/// The hub does not answer, or not as Beszel does.
pub fn first_run(host: &Arc<dyn Host>, base: &str) -> Result<bool, String> {
    let response =
        client(host).send("GET", &format!("{base}/api/beszel/first-run"), &[], None).map_err(|e| e.to_string())?;
    let answer: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    answer["firstRun"].as_bool().ok_or_else(|| said(response.status, &response.body))
}

/// Make the hub's first user, through the call its own first page makes. It works only while the hub
/// has no user at all.
///
/// # Errors
/// The hub's own words when it refuses.
pub fn create_user(host: &Arc<dyn Host>, base: &str, email: &str, password: &str) -> Result<(), String> {
    let body = json!({"email": email, "password": password}).to_string();
    let response = client(host)
        .send("POST", &format!("{base}/api/beszel/create-user"), &json_headers(None), Some(body.as_bytes()))
        .map_err(|e| e.to_string())?;
    if response.status == 200 { Ok(()) } else { Err(said(response.status, &response.body)) }
}

/// A system's `fingerprints` record: the token its agent dials with, and the fingerprint of the
/// machine the hub took it from (empty until an agent dialed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Token {
    pub id: String,
    pub token: String,
    pub fingerprint: String,
}

impl Hub {
    /// Sign in.
    ///
    /// # Errors
    /// [`Trouble::Refused`] when the hub answers and does not take the login.
    pub fn login(host: &Arc<dyn Host>, base: &str, email: &str, password: &str) -> Result<Self, Trouble> {
        let client = client(host);
        let body = json!({"identity": email, "password": password}).to_string();
        let url = format!("{base}/api/collections/users/auth-with-password");
        let response = client
            .send("POST", &url, &json_headers(None), Some(body.as_bytes()))
            .map_err(|e| Trouble::Other(format!("the hub does not answer ({e})")))?;
        let answer: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
        match (response.status, answer["token"].as_str(), answer["record"]["id"].as_str()) {
            (200, Some(token), Some(user)) => {
                Ok(Self { client, base: base.to_string(), token: token.to_string(), user: user.to_string() })
            }
            (400 | 401 | 403, ..) => Err(Trouble::Refused(said(response.status, &response.body))),
            _ => Err(Trouble::Other(format!("the hub answers {}", said(response.status, &response.body)))),
        }
    }

    /// The session of the call before when it is still good, else a new one: the hub lets a client sign
    /// in only ten times a minute. Returns the session and what the hub says of itself.
    ///
    /// # Errors
    /// As [`Hub::login`].
    pub fn open(host: &Arc<dyn Host>, base: &str, email: &str, password: &str) -> Result<(Self, Info), Trouble> {
        let whose = format!("{:p} {base} {email}", Arc::as_ptr(host));
        let kept = SESSION.lock().ok().and_then(|mut kept| kept.take());
        if let Some((theirs, token, user)) = kept
            && theirs == whose
        {
            let hub = Self { client: client(host), base: base.to_string(), token, user };
            if let Ok(info) = hub.info() {
                hub.keep(whose);
                return Ok((hub, info));
            }
        }
        let hub = Self::login(host, base, email, password)?;
        let info = hub.info().map_err(Trouble::Other)?;
        hub.keep(whose);
        Ok((hub, info))
    }

    fn keep(&self, whose: String) {
        if let Ok(mut kept) = SESSION.lock() {
            *kept = Some((whose, self.token.clone(), self.user.clone()));
        }
    }

    fn call(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, String> {
        let text = body.map(Value::to_string);
        let response = self
            .client
            .send(
                method,
                &format!("{}{path}", self.base),
                &json_headers(Some(&self.token)),
                text.as_ref().map(String::as_bytes),
            )
            .map_err(|e| format!("the hub does not answer ({e})"))?;
        if !(200..300).contains(&response.status) {
            return Err(format!("the hub answers {} to {method} {path}", said(response.status, &response.body)));
        }
        Ok(serde_json::from_slice(&response.body).unwrap_or(Value::Null))
    }

    /// The hub's public key and version.
    ///
    /// # Errors
    /// The hub does not answer, or the session is no longer good.
    pub fn info(&self) -> Result<Info, String> {
        let answer = self.call("GET", "/api/beszel/info", None)?;
        match (answer["key"].as_str(), answer["v"].as_str()) {
            (Some(key), Some(version)) if !key.trim().is_empty() => {
                Ok(Info { key: key.trim().to_string(), version: version.to_string() })
            }
            _ => Err("the hub gave no public key".to_string()),
        }
    }

    /// Every system the user moi is signed in as may see.
    ///
    /// # Errors
    /// The hub does not answer as expected.
    pub fn systems(&self) -> Result<Vec<System>, String> {
        let answer =
            self.call("GET", "/api/collections/systems/records?perPage=500&fields=id,name,host,status,updated", None)?;
        let text = |value: &Value| value.as_str().unwrap_or_default().to_string();
        let items = answer["items"].as_array().ok_or("the hub gave no list of systems")?;
        Ok(items
            .iter()
            .map(|item| System {
                id: text(&item["id"]),
                name: text(&item["name"]),
                host: text(&item["host"]),
                status: text(&item["status"]),
                // PocketBase writes `2026-12-11 22:20:00.123Z`
                updated: item["updated"].as_str().and_then(crate::host::parse_rfc3339).map(crate::host::unix_seconds),
            })
            .collect())
    }

    /// What the hub recorded of a system since `from`: `of` is `system_stats` or `container_stats`,
    /// `kind` how much time one record stands for (`1m`, `10m`, `20m`, `120m`, `480m`). Oldest first.
    ///
    /// # Errors
    /// The hub does not answer as expected.
    pub fn records(&self, of: &str, system: &str, kind: &str, from: i64) -> Result<Vec<(i64, Value)>, String> {
        let at = crate::host::format_rfc3339(
            std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(from).unwrap_or(0)),
        );
        // PocketBase compares times as it writes them
        let since = at.replace('T', " ");
        let filter = format!("system='{system}' && type='{kind}' && created>'{since}'");
        let answer = self.call(
            "GET",
            &format!(
                "/api/collections/{of}/records?perPage=1000&skipTotal=1&sort=created&fields=created,stats&filter={}",
                crate::net::encode(&filter)
            ),
            None,
        )?;
        let items = answer["items"].as_array().ok_or("the hub gave no list of records")?;
        Ok(items
            .iter()
            .filter_map(|item| {
                let at = item["created"].as_str().and_then(crate::host::parse_rfc3339)?;
                Some((crate::host::unix_seconds(at), item["stats"].clone()))
            })
            .collect())
    }

    /// Add a system the hub reaches at `host`. The hub starts it as `pending` and dials by itself. No
    /// port is given: the hub uses none for a socket.
    ///
    /// # Errors
    /// The hub's own words when it refuses.
    pub fn add(&self, name: &str, host: &str) -> Result<String, String> {
        let record = json!({"name": name, "host": host, "port": "", "users": [self.user]});
        let made = self.call("POST", "/api/collections/systems/records", Some(&record))?;
        made["id"].as_str().map(str::to_string).ok_or_else(|| "the hub made a system without an id".to_string())
    }

    /// The token a system's agent dials the hub with: the one in its `fingerprints` record, else
    /// `new`, kept there for it, as the hub's own page does when a system is added. The agent's first
    /// call fills in its fingerprint, and the hub takes no other machine with the token after that.
    ///
    /// # Errors
    /// The hub's own words when it refuses.
    pub fn token(&self, system: &str, new: &str) -> Result<Token, String> {
        let filter = crate::net::encode(&format!("system = \"{system}\""));
        let answer = self.call(
            "GET",
            &format!("/api/collections/fingerprints/records?perPage=1&fields=id,token,fingerprint&filter={filter}"),
            None,
        )?;
        let found = &answer["items"][0];
        if let Some(token) = found["token"].as_str().filter(|t| !t.is_empty()) {
            return Ok(Token {
                id: found["id"].as_str().unwrap_or_default().to_string(),
                token: token.to_string(),
                fingerprint: found["fingerprint"].as_str().unwrap_or_default().to_string(),
            });
        }
        let made =
            self.call("POST", "/api/collections/fingerprints/records", Some(&json!({"system": system, "token": new})))?;
        Ok(Token {
            id: made["id"].as_str().unwrap_or_default().to_string(),
            token: new.to_string(),
            fingerprint: String::new(),
        })
    }

    /// Forget the fingerprint of the machine that last dialed with a token, as the hub's own page
    /// ("Reset fingerprint") does: the next agent that dials with it is taken, and its fingerprint kept.
    ///
    /// # Errors
    /// The hub's own words when it refuses.
    pub fn forget_fingerprint(&self, record: &str) -> Result<(), String> {
        self.call(
            "PATCH",
            &format!("/api/collections/fingerprints/records/{record}"),
            Some(&json!({"fingerprint": ""})),
        )
        .map(|_| ())
    }

    /// Set a system's status: `paused` stops the hub from asking it, `pending` makes it dial again.
    ///
    /// # Errors
    /// The hub's own words when it refuses.
    pub fn set_status(&self, id: &str, status: &str) -> Result<(), String> {
        self.call("PATCH", &format!("/api/collections/systems/records/{id}"), Some(&json!({"status": status})))
            .map(|_| ())
    }

    /// Delete a system; the hub deletes what it recorded of it.
    ///
    /// # Errors
    /// The hub's own words when it refuses.
    pub fn remove(&self, id: &str) -> Result<(), String> {
        self.call("DELETE", &format!("/api/collections/systems/records/{id}"), None).map(|_| ())
    }
}
