//! moi's routes in Nginx Proxy Manager: proxy hosts made through its API, with a login the caller
//! gives. An entry is moi's when the first line of its custom nginx configuration records a route of
//! moi's; that field is kept by the API and comes back unchanged when a person saves the entry in the
//! page.
//!
//! Spec: ARCHITECTURE.md § Proxy routes (Nginx Proxy Manager).

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::{
    Applied, Doors, Entry, Error, Found, Kind, Login, Name, Owner, PROBE_STATUS, Paths, Result, Route, Scheme, To,
    Write,
};
use crate::docker::Docker;
use crate::host::Host;
use crate::net::Client;
use crate::traefik::container_of;

/// The image of Nginx Proxy Manager, without its registry and tag.
const IMAGE: &str = "nginx-proxy-manager";

/// The port its page and API listen on inside the container.
const ADMIN: u16 = 81;

/// The fields of a proxy host that moi sets, and puts back when a change is refused.
const FIELDS: [&str; 14] = [
    "domain_names",
    "forward_scheme",
    "forward_host",
    "forward_port",
    "certificate_id",
    "ssl_forced",
    "allow_websocket_upgrade",
    "block_exploits",
    "caching_enabled",
    "access_list_id",
    "http2_support",
    "hsts_enabled",
    "hsts_subdomains",
    "advanced_config",
];

/// The Nginx Proxy Manager that runs here, and where its API is.
pub(super) fn found(docker: &Docker) -> Option<Found> {
    let container = container_of(docker, IMAGE)?;
    let name = container["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
    let write = match super::published(&container, ADMIN) {
        Some((ip, port)) => Write::WithLogin { api: format!("http://{ip}:{port}") },
        None => Write::No(format!(
            "{name} does not publish its admin port {ADMIN} on this server, so moi cannot reach its API to write routes: publish it (ports: - \"{ADMIN}:{ADMIN}\" in its compose file) and run this again"
        )),
    };
    Some(Found { kind: Kind::NginxProxyManager, container: name, write })
}

pub struct Npm {
    host: Arc<dyn Host>,
    docker: Docker,
    /// The container, inspected.
    container: Value,
    api: String,
    token: String,
}

impl std::fmt::Debug for Npm {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Npm({})", self.api)
    }
}

/// What the API says is wrong, in its own words.
fn said(status: u16, body: &Value) -> String {
    match body["error"]["message"].as_str() {
        Some(message) => message.to_string(),
        None => format!("HTTP {status}"),
    }
}

/// One request to the API. A server that does not answer, or answers without JSON (its nginx says 502
/// while the application behind it starts), is told apart from an answer.
fn call(
    host: &Arc<dyn Host>,
    api: &str,
    token: Option<&str>,
    method: &str,
    path: &str,
    body: Option<&Value>,
) -> Result<(u16, Value)> {
    let mut headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    if let Some(token) = token {
        headers.push(("Authorization".to_string(), format!("Bearer {token}")));
    }
    let body = body.map(|b| b.to_string().into_bytes());
    let response = Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(60))
        .send(method, &format!("{api}/api{path}"), &headers, body.as_deref())
        .map_err(|e| Error::NoAnswer(format!("{api} ({e})")))?;
    let json = match serde_json::from_slice::<Value>(&response.body) {
        Ok(json) => json,
        Err(_) if response.body.is_empty() && response.is_success() => Value::Null,
        Err(_) => {
            return Err(Error::NoAnswer(format!("{api} (HTTP {} without an answer of its API)", response.status)));
        }
    };
    Ok((response.status, json))
}

impl Npm {
    /// Log in to the Nginx Proxy Manager that runs here.
    pub fn open(host: &Arc<dyn Host>, docker: &Docker, login: &Login) -> Result<Self> {
        let container = container_of(docker, IMAGE)
            .ok_or_else(|| Error::Missing("no Nginx Proxy Manager container runs on this machine".into()))?;
        let name = container["Name"].as_str().unwrap_or_default().trim_start_matches('/');
        let (ip, port) = super::published(&container, ADMIN).ok_or_else(|| {
            Error::Missing(format!(
                "{name} does not publish its port {ADMIN} on this machine, so its API cannot be asked"
            ))
        })?;
        let api = format!("http://{ip}:{port}");
        let body = json!({ "identity": login.email, "secret": login.password });
        let (status, answer) = call(host, &api, None, "POST", "/tokens", Some(&body))?;
        let token = match answer["token"].as_str() {
            Some(token) if (200..300).contains(&status) => token.to_string(),
            _ if (200..300).contains(&status) => {
                return Err(Error::Login(format!(
                    "{} is asked for a second factor: give moi a user of its own without one",
                    login.email
                )));
            }
            _ if (400..500).contains(&status) => return Err(Error::Login(said(status, &answer))),
            _ => return Err(Error::NoAnswer(format!("{api} ({})", said(status, &answer)))),
        };
        Ok(Self { host: Arc::clone(host), docker: docker.clone(), container, api, token })
    }

    fn api(&self, method: &str, path: &str, body: Option<&Value>) -> Result<Value> {
        let (status, answer) = call(&self.host, &self.api, Some(&self.token), method, path, body)?;
        if (200..300).contains(&status) { Ok(answer) } else { Err(Error::Api(said(status, &answer))) }
    }

    fn rows(&self, path: &str) -> Result<Vec<Value>> {
        Ok(self.api("GET", path, None)?.as_array().cloned().unwrap_or_default())
    }

    /// The proxy host that is moi's for a name, with the route it records.
    fn mine(&self, hosts: &[Value], name: &str) -> Option<(Value, Entry)> {
        hosts.iter().find_map(|h| {
            let entry = recorded(h)?;
            (entry.route.host == name).then(|| (h.clone(), entry))
        })
    }

    fn doors(&self) -> Doors {
        Doors { plain: super::published(&self.container, 80), tls: super::published(&self.container, 443) }
    }

    /// The certificate Nginx Proxy Manager has for a name: moi's newest that names it, else one that
    /// names it or a wildcard over it.
    fn certificate_for(&self, name: &str) -> Result<u64> {
        let rows = self.rows("/nginx/certificates")?;
        let mine = rows
            .iter()
            .filter(|c| moi_names(c).is_some_and(|names| names.iter().any(|n| n == name)))
            .filter_map(|c| c["id"].as_u64())
            .max();
        mine.or_else(|| rows.iter().find(|c| names(c, name)).and_then(|c| c["id"].as_u64())).ok_or_else(|| {
            Error::Missing(format!(
                "Nginx Proxy Manager has no certificate for {name}: make one there (Certificates), then moi uses it"
            ))
        })
    }

    /// Send a certificate's files to the entry made for them.
    fn upload(&self, id: u64, certificate: &crate::certificate::Certificate) -> Result<()> {
        const BOUNDARY: &str = "----moi-certificate-7f3a9c1e5b2d";
        let (leaf, rest) = match certificate.chain.find("-----END CERTIFICATE-----") {
            Some(at) => certificate.chain.split_at(at + "-----END CERTIFICATE-----".len()),
            None => (certificate.chain.as_str(), ""),
        };
        let mut body = String::new();
        let mut part = |field: &str, text: &str| {
            if !text.trim().is_empty() {
                body.push_str(&format!(
                    "--{BOUNDARY}\r\nContent-Disposition: form-data; name=\"{field}\"; filename=\"{field}.pem\"\r\nContent-Type: application/x-pem-file\r\n\r\n{}\n\r\n",
                    text.trim()
                ));
            }
        };
        part("certificate", leaf);
        part("certificate_key", &certificate.key);
        part("intermediate_certificate", rest);
        body.push_str(&format!("--{BOUNDARY}--\r\n"));
        let headers = vec![
            ("Content-Type".to_string(), format!("multipart/form-data; boundary={BOUNDARY}")),
            ("Authorization".to_string(), format!("Bearer {}", self.token)),
        ];
        let url = format!("{}/api/nginx/certificates/{id}/upload", self.api);
        let response = Client::new(Arc::clone(&self.host))
            .with_timeout(Duration::from_secs(60))
            .send("POST", &url, &headers, Some(body.as_bytes()))
            .map_err(|e| Error::NoAnswer(format!("{} ({e})", self.api)))?;
        if response.is_success() {
            return Ok(());
        }
        let answer = serde_json::from_slice::<Value>(&response.body).unwrap_or(Value::Null);
        Err(Error::Api(format!("the certificate was not taken: {}", said(response.status, &answer))))
    }
}

/// What a certificate of moi's is called in Nginx Proxy Manager: the mark, then its names. The API
/// keeps the name of a certificate that is uploaded, and lists of such a one only its first name.
const CERTIFICATE_MARK: &str = "moi: ";

/// Whether a certificate is for a name: it lists the name, or a wildcard over it.
fn names(certificate: &Value, name: &str) -> bool {
    let covers = |pattern: &str| {
        let pattern = pattern.to_ascii_lowercase();
        pattern == name
            || pattern.strip_prefix("*.").is_some_and(|zone| name.split_once('.').is_some_and(|(_, rest)| rest == zone))
    };
    certificate["domain_names"].as_array().is_some_and(|d| d.iter().filter_map(Value::as_str).any(covers))
}

/// The names of a certificate moi uploaded; `None` for anybody else's.
fn moi_names(certificate: &Value) -> Option<Vec<String>> {
    let names = certificate["nice_name"].as_str()?.strip_prefix(CERTIFICATE_MARK)?;
    (certificate["provider"] == "other").then(|| names.split_whitespace().map(str::to_string).collect())
}

/// The route an entry records in the first line of its custom configuration, when it is moi's.
fn recorded(entry: &Value) -> Option<Entry> {
    Entry::of(entry["advanced_config"].as_str()?.lines().next()?)?.ok()
}

fn domains(entry: &Value) -> Vec<String> {
    entry["domain_names"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .map(str::to_ascii_lowercase)
        .collect()
}

/// The custom nginx configuration of a route: its record, then the locations that refuse. nginx
/// matches a location against the path with its escapes decoded, its dot segments resolved and its
/// doubled slashes merged, and a regular expression before the entry's own `location /`.
fn advanced(entry: &Entry) -> String {
    let route = &entry.route;
    let mut text = format!("{}\n", entry.line());
    if route.paths != Paths::All {
        // what nginx leaves as it came and an application may read as a slash or cut the path at
        text.push_str("location ~ [\\x3b\\x5c] { return 403; }\n");
    }
    text.push_str(&format!("location = {} {{ return {PROBE_STATUS}; }}\n", entry.probe()));
    if route.scheme == Scheme::Https {
        // an entry always listens on port 80 too; its switch for that would redirect, and a visitor
        // who comes through a tunnel that speaks HTTP to the proxy would go in circles
        text.push_str("if ($scheme = http) { return 403; }\n");
    }
    let alternatives = route.alternatives();
    match &route.paths {
        Paths::All => {}
        Paths::Refuse(_) => text.push_str(&format!("location ~* ^/+({alternatives})(/|$) {{ return 403; }}\n")),
        Paths::Only(_) => text.push_str(&format!("location ~ ^(?!/+({alternatives})(/|$)) {{ return 403; }}\n")),
    }
    if let To::Redirect(address) = &route.to {
        text.push_str(&format!("location ~ ^ {{ return 302 {address}; }}\n"));
    }
    text
}

impl super::Proxy for Npm {
    /// A new entry each time: Nginx Proxy Manager reads a certificate's files into nginx only when a
    /// proxy host that uses it is written, so a renewed one is a new entry that the routes move to.
    fn certificate_put(&self, certificate: &crate::certificate::Certificate) -> Result<String> {
        let name = format!("{CERTIFICATE_MARK}{}", certificate.names.join(" "));
        let made = self.api("POST", "/nginx/certificates", Some(&json!({ "provider": "other", "nice_name": name })))?;
        let id = made["id"].as_u64().ok_or_else(|| Error::Api("no certificate was made".into()))?;
        if let Err(e) = self.upload(id, certificate) {
            let _ = self.api("DELETE", &format!("/nginx/certificates/{id}"), None);
            return Err(e);
        }
        Ok(id.to_string())
    }

    fn certificate_remove(&self, place: &str) -> Result<()> {
        let rows = self.rows("/nginx/certificates")?;
        let Some(mine) =
            rows.iter().find(|c| c["id"].as_u64().is_some_and(|id| id.to_string() == place) && moi_names(c).is_some())
        else {
            return Ok(());
        };
        // what it is served with moves to a certificate of the owner's for the same name, where there
        // is one; a name that has no other keeps this one, and is said
        let mut used: Vec<String> = Vec::new();
        for entry in self.rows("/nginx/proxy-hosts")?.iter().filter(|h| h["certificate_id"] == mine["id"]) {
            let served = domains(entry);
            let other = rows
                .iter()
                .filter(|c| c["id"] != mine["id"] && moi_names(c).is_none())
                .find(|c| served.iter().all(|name| names(c, name)));
            match other.and_then(|c| c["id"].as_u64()) {
                Some(id) => {
                    let moved = json!({ "certificate_id": id });
                    self.api("PUT", &format!("/nginx/proxy-hosts/{}", entry["id"]), Some(&moved))?;
                }
                None => used.extend(served),
            }
        }
        if !used.is_empty() {
            return Err(Error::Refused(format!(
                "the certificate is still what {} is served with in Nginx Proxy Manager",
                used.join(", ")
            )));
        }
        self.api("DELETE", &format!("/nginx/certificates/{place}"), None).map(|_| ())
    }

    fn list(&self) -> Result<Vec<Name>> {
        let mut names = Vec::new();
        for (path, kind) in [
            ("/nginx/proxy-hosts", "proxy host"),
            ("/nginx/redirection-hosts", "redirection host"),
            ("/nginx/dead-hosts", "404 host"),
        ] {
            for entry in self.rows(path)? {
                let mine = recorded(&entry);
                let to = match (&mine, kind) {
                    (Some(mine), _) => mine.to(),
                    (None, "proxy host") => format!(
                        "{}://{}:{}",
                        entry["forward_scheme"].as_str().unwrap_or("http"),
                        entry["forward_host"].as_str().unwrap_or_default(),
                        entry["forward_port"]
                    ),
                    (None, "redirection host") => {
                        format!("redirect to {}", entry["forward_domain_name"].as_str().unwrap_or_default())
                    }
                    _ => "404".to_string(),
                };
                let source = format!("{kind} {}", entry["id"]);
                for host in domains(&entry) {
                    // moi's entry is moi's for the name of its record; a name a person added to it is theirs
                    let owner = match &mine {
                        Some(mine) if mine.route.host == host => Owner::Moi(mine.route.key.clone()),
                        _ => Owner::Other,
                    };
                    names.push(Name { host, to: to.clone(), owner, source: source.clone(), port: None });
                }
            }
        }
        names.sort_by(|a, b| (&a.host, &a.source).cmp(&(&b.host, &b.source)));
        Ok(names)
    }

    fn put_over(&self, route: &Route, keep: &std::path::Path) -> Result<Applied> {
        route.check()?;
        let kinds =
            [("proxy-hosts", "proxy host"), ("redirection-hosts", "redirection host"), ("dead-hosts", "404 host")];
        for (path, kind) in kinds {
            for entry in self.rows(&format!("/nginx/{path}"))? {
                if !domains(&entry).contains(&route.host) || recorded(&entry).is_some() {
                    continue;
                }
                // what it was, before it goes
                let id = &entry["id"];
                self.host.create_dir_all(keep, 0o700)?;
                let text = serde_json::to_vec_pretty(&json!({ "kind": kind, "entry": entry })).unwrap_or_default();
                self.host.write(&keep.join(format!("nginx-proxy-manager-{path}-{id}.json")), &text, 0o600)?;
                self.api("DELETE", &format!("/nginx/{path}/{id}"), None)?;
            }
        }
        self.put(route)
    }

    fn put(&self, route: &Route) -> Result<Applied> {
        route.check()?;
        let hosts = self.rows("/nginx/proxy-hosts")?;
        let existing = self.mine(&hosts, &route.host);
        let id = existing.as_ref().map(|(h, _)| h["id"].clone());
        let mut others = hosts.clone();
        others.retain(|h| Some(&h["id"]) != id.as_ref());
        let mut taken: Vec<(String, Value)> = others.into_iter().map(|h| ("proxy host".to_string(), h)).collect();
        for (path, kind) in [("/nginx/redirection-hosts", "redirection host"), ("/nginx/dead-hosts", "404 host")] {
            taken.extend(self.rows(path)?.into_iter().map(|h| (kind.to_string(), h)));
        }
        if let Some((kind, entry)) = taken.iter().find(|(_, h)| domains(h).contains(&route.host)) {
            return Err(Error::Taken { host: route.host.clone(), by: format!("{kind} {}", entry["id"]) });
        }
        let entry =
            Entry { route: route.clone(), at: super::reach(&self.docker, &self.container, &route.to)?, over: false };
        let certificate = if route.scheme.tls() { self.certificate_for(&route.host)? } else { 0 };
        let (forward_host, forward_port) = match &route.to {
            To::Container { port, .. } | To::Host { port } => (entry.at.clone(), *port),
            // never asked: the redirect answers first
            To::Redirect(_) => ("127.0.0.1".to_string(), 80),
        };
        let wanted = json!({
            "domain_names": [route.host],
            "forward_scheme": "http",
            "forward_host": forward_host,
            "forward_port": forward_port,
            "certificate_id": certificate,
            "ssl_forced": false,
            "allow_websocket_upgrade": true,
            "block_exploits": false,
            "caching_enabled": false,
            "access_list_id": 0,
            "http2_support": false,
            "hsts_enabled": false,
            "hsts_subdomains": false,
            "advanced_config": advanced(&entry),
        });
        let probe = entry.probe();
        let doors = self.doors();
        let ask = || super::probed(&self.host, &doors, route, &probe, |status| status == PROBE_STATUS);
        let before: Option<Value> = existing.as_ref().map(|(h, _)| {
            Value::Object(FIELDS.iter().filter_map(|f| h.get(*f).map(|v| ((*f).to_string(), v.clone()))).collect())
        });
        let enabled = existing.as_ref().is_none_or(|(h, _)| h["enabled"] != json!(false) && h["enabled"] != json!(0));
        if before.as_ref().is_some_and(|b| same(b, &wanted)) && enabled {
            let why_not = ask().err();
            return Ok(Applied { changed: false, in_force: why_not.is_none(), why_not });
        }
        let answer = match &id {
            Some(id) => self.api("PUT", &format!("/nginx/proxy-hosts/{id}"), Some(&wanted)),
            None => self.api("POST", "/nginx/proxy-hosts", Some(&wanted)),
        };
        let answer = match answer {
            // somebody made an entry for the name in between
            Err(Error::Api(message)) if message.contains("already in use") => {
                return Err(Error::Taken { host: route.host.clone(), by: "another entry".into() });
            }
            other => other?,
        };
        let id = answer["id"].clone();
        if answer["meta"]["nginx_online"] == json!(false) {
            // nginx would not take the entry: what was there goes back, what was not goes away
            match &before {
                Some(before) => self.api("PUT", &format!("/nginx/proxy-hosts/{id}"), Some(before))?,
                None => self.api("DELETE", &format!("/nginx/proxy-hosts/{id}"), None)?,
            };
            let error =
                answer["meta"]["nginx_err"].as_str().unwrap_or("nginx did not take the entry").trim().to_string();
            return Err(Error::Refused(error));
        }
        if !enabled {
            self.api("POST", &format!("/nginx/proxy-hosts/{id}/enable"), None)?;
        }
        let why_not = super::settled(&self.host, ask).err();
        Ok(Applied { changed: true, in_force: why_not.is_none(), why_not })
    }

    fn remove(&self, host: &str) -> Result<Applied> {
        let hosts = self.rows("/nginx/proxy-hosts")?;
        let Some((entry, recorded)) = self.mine(&hosts, host) else {
            return Ok(Applied { changed: false, in_force: true, why_not: None });
        };
        self.api("DELETE", &format!("/nginx/proxy-hosts/{}", entry["id"]), None)?;
        let (doors, probe) = (self.doors(), recorded.probe());
        let ask = || super::probed(&self.host, &doors, &recorded.route, &probe, |status| status != PROBE_STATUS);
        let why_not = super::settled(&self.host, ask).err();
        Ok(Applied { changed: true, in_force: why_not.is_none(), why_not })
    }
}

/// Whether an entry already holds what moi wants in every field moi sets (the API gives some numbers
/// and switches back as it stores them, `1` for `true`).
fn same(have: &Value, want: &Value) -> bool {
    let plain = |v: &Value| match v {
        Value::Bool(b) => json!(u8::from(*b)),
        other => other.clone(),
    };
    FIELDS.iter().all(|f| plain(&have[*f]) == plain(&want[*f]))
}
