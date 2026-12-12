//! The domain alerts are sent from, at the mail service: the DNS records it asks for, read from its
//! API, added at Cloudflare where the domain is there, and checked by the service.
//! ARCHITECTURE.md § Alerts (The sender's domain).
//! Each service's API is used as its documentation has it (read 2026-12-12; docs/cli-text.md, Vendor
//! labels). Where the documentation leaves a name relative or full, both are taken.

use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use crate::host::Host;
use crate::net::Client;

const TIMEOUT: Duration = Duration::from_secs(20);

/// How moi reaches a service's API.
#[derive(Clone)]
pub enum Access {
    /// Resend, Brevo, SMTP2GO: an API key the owner makes for this, used now and not kept.
    Key(&'static str, String),
    /// Mailjet: its SMTP login is its API key and secret.
    Mailjet(String, String),
}

impl std::fmt::Debug for Access {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Access::Key(service, _) => write!(f, "Access::Key({service})"),
            Access::Mailjet(..) => write!(f, "Access::Mailjet"),
        }
    }
}

/// One DNS record the service asks for, its name in full.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Record {
    pub kind: String,
    pub name: String,
    pub value: String,
    pub priority: Option<u64>,
    /// The service says it sees it.
    pub seen: bool,
}

impl Record {
    /// As a person adds it: `TXT resend._domainkey.example.com  p=…`.
    pub fn line(&self) -> String {
        let priority = self.priority.map_or_else(String::new, |p| format!(" (priority {p})"));
        format!("{} {} → {}{priority}", self.kind, self.name, self.value)
    }

    /// An SPF record, which a name may have only one of.
    pub fn spf(&self) -> bool {
        self.kind == "TXT" && self.value.trim_matches('"').starts_with("v=spf1")
    }
}

/// A name as the service gives it, in full: `@` is the domain, a name that does not end in the domain
/// is under it.
pub fn full(name: &str, domain: &str) -> String {
    let name = name.trim().trim_end_matches('.');
    if name.is_empty() || name == "@" || name == domain {
        domain.to_string()
    } else if name.ends_with(&format!(".{domain}")) {
        name.to_string()
    } else {
        format!("{name}.{domain}")
    }
}

/// What the service asked and answered, for its API.
fn call(host: &Arc<dyn Host>, access: &Access, method: &str, url: &str, body: Option<&Value>) -> Result<Value, String> {
    let client = Client::new(Arc::clone(host)).with_timeout(TIMEOUT);
    let mut headers = Vec::new();
    match access {
        Access::Key("resend", key) => headers.push(("Authorization".to_string(), format!("Bearer {key}"))),
        Access::Key("brevo", key) => headers.push(("api-key".to_string(), key.clone())),
        Access::Key(_, key) => headers.push(("X-Smtp2go-Api-Key".to_string(), key.clone())),
        Access::Mailjet(user, secret) => {
            let pair = crate::context::share::base64(format!("{user}:{secret}").as_bytes());
            headers.push(("Authorization".to_string(), format!("Basic {pair}")));
        }
    }
    headers.push(("Accept".to_string(), "application/json".to_string()));
    let body = body.map(Value::to_string);
    if body.is_some() {
        headers.push(("Content-Type".to_string(), "application/json".to_string()));
    }
    let answer = client
        .send(method, url, &headers, body.as_deref().map(str::as_bytes))
        .map_err(|e| format!("it does not answer ({e})"))?;
    let value: Value = serde_json::from_slice(&answer.body).unwrap_or(Value::Null);
    match answer.status {
        200..=299 => Ok(value),
        401 | 403 => Err(format!("it refuses the key (HTTP {})", answer.status)),
        404 => Err("not found".to_string()),
        status => {
            let said = value["message"].as_str().or(value["ErrorMessage"].as_str()).unwrap_or_default();
            Err(format!(
                "it answers HTTP {status}{}",
                if said.is_empty() { String::new() } else { format!(": {said}") }
            ))
        }
    }
}

const RESEND: &str = "https://api.resend.com";
const BREVO: &str = "https://api.brevo.com/v3";
const SMTP2GO: &str = "https://api.smtp2go.com/v3";
const MAILJET: &str = "https://api.mailjet.com/v3/REST";

/// The records the service asks for `domain`, adding the domain there first where it is not (Mailjet
/// adds it with its sender). `Err`: why they could not be read.
///
/// # Errors
/// What the service answered.
pub fn records(host: &Arc<dyn Host>, access: &Access, domain: &str) -> Result<Vec<Record>, String> {
    let text = |v: &Value| match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    };
    match access {
        Access::Key("resend", _) => {
            let id = resend_id(host, access, domain)?;
            let one = match id {
                Some(id) => call(host, access, "GET", &format!("{RESEND}/domains/{id}"), None)?,
                None => call(host, access, "POST", &format!("{RESEND}/domains"), Some(&json!({ "name": domain })))?,
            };
            Ok(one["records"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| Record {
                    kind: text(&r["type"]),
                    name: full(&text(&r["name"]), domain),
                    value: text(&r["value"]),
                    priority: r["priority"].as_u64(),
                    seen: r["status"] == "verified",
                })
                .collect())
        }
        Access::Key("brevo", _) => {
            let url = format!("{BREVO}/senders/domains/{domain}");
            let one = match call(host, access, "GET", &url, None) {
                Err(why) if why == "not found" => {
                    call(host, access, "POST", &format!("{BREVO}/senders/domains"), Some(&json!({ "name": domain })))?
                }
                other => other?,
            };
            let mut out = Vec::new();
            for key in ["brevo_code", "dkim_record", "dmarc_record"] {
                let r = &one["dns_records"][key];
                if r.is_object() {
                    out.push(Record {
                        kind: text(&r["type"]),
                        name: full(&text(&r["host_name"]), domain),
                        value: text(&r["value"]),
                        priority: None,
                        seen: r["status"] == true,
                    });
                }
            }
            Ok(out)
        }
        Access::Key(_, _) => {
            let view =
                call(host, access, "POST", &format!("{SMTP2GO}/domain/view"), Some(&json!({ "domain": domain })))?;
            let found = smtp2go_entry(&view, domain);
            let entry = match found {
                Some(entry) => entry,
                None => {
                    let added = call(
                        host,
                        access,
                        "POST",
                        &format!("{SMTP2GO}/domain/add"),
                        Some(&json!({ "domain": domain })),
                    )?;
                    smtp2go_entry(&added, domain).ok_or("SMTP2GO did not say which records it wants")?
                }
            };
            Ok(smtp2go_records(&entry, domain))
        }
        Access::Mailjet(..) => {
            let list = call(host, access, "GET", &format!("{MAILJET}/dns?Limit=1000"), None)?;
            let one = list["Data"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|d| d["Domain"].as_str().is_some_and(|d| d.eq_ignore_ascii_case(domain)))
                .cloned()
                .ok_or_else(|| format!("Mailjet does not know {domain} yet: add the sender in its page first"))?;
            let ok = |v: &Value| v == "OK";
            let mut out = vec![Record {
                kind: "TXT".to_string(),
                name: full(&text(&one["DKIMRecordName"]), domain),
                value: text(&one["DKIMRecordValue"]),
                priority: None,
                seen: ok(&one["DKIMStatus"]),
            }];
            let spf = text(&one["SPFRecordValue"]);
            if !spf.is_empty() {
                out.push(Record {
                    kind: "TXT".to_string(),
                    name: domain.to_string(),
                    value: spf,
                    priority: None,
                    seen: ok(&one["SPFStatus"]),
                });
            }
            let token = text(&one["OwnerShipToken"]);
            if !token.is_empty() {
                out.push(Record {
                    kind: "TXT".to_string(),
                    name: full(&text(&one["OwnerShipTokenRecordName"]), domain),
                    value: token,
                    priority: None,
                    seen: false,
                });
            }
            Ok(out.into_iter().filter(|r| !r.value.is_empty()).collect())
        }
    }
}

fn resend_id(host: &Arc<dyn Host>, access: &Access, domain: &str) -> Result<Option<String>, String> {
    let list = call(host, access, "GET", &format!("{RESEND}/domains?limit=100"), None)?;
    Ok(list["data"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|d| d["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(domain)))
        .and_then(|d| d["id"].as_str().map(str::to_string)))
}

fn smtp2go_entry(answer: &Value, domain: &str) -> Option<Value> {
    answer["data"]["domains"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|d| d["domain"]["fulldomain"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(domain)))
        .cloned()
}

/// SMTP2GO's records are CNAMEs, as its setup page shows them: the DKIM key at
/// `<selector>._domainkey`, the return path at its selector, and each tracker's own name.
fn smtp2go_records(entry: &Value, domain: &str) -> Vec<Record> {
    let d = &entry["domain"];
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let mut out = vec![
        Record {
            kind: "CNAME".to_string(),
            name: full(&format!("{}._domainkey", text(&d["dkim_selector"])), domain),
            value: text(&d["dkim_value"]),
            priority: None,
            seen: d["dkim_verified"] == true,
        },
        Record {
            kind: "CNAME".to_string(),
            name: full(&text(&d["rpath_selector"]), domain),
            value: text(&d["rpath_value"]),
            priority: None,
            seen: d["rpath_verified"] == true,
        },
    ];
    for t in entry["trackers"].as_array().into_iter().flatten().filter(|t| t["enabled"] != false) {
        out.push(Record {
            kind: "CNAME".to_string(),
            name: full(&text(&t["fulldomain"]), domain),
            value: text(&t["cname_value"]),
            priority: None,
            seen: t["cname_verified"] == true,
        });
    }
    out.into_iter().filter(|r| !r.value.is_empty() && !r.name.starts_with('.')).collect()
}

/// Ask the service to look at the records now. Its answer comes later for some: read them again.
///
/// # Errors
/// What the service answered.
pub fn check(host: &Arc<dyn Host>, access: &Access, domain: &str) -> Result<(), String> {
    match access {
        Access::Key("resend", _) => {
            let id = resend_id(host, access, domain)?.ok_or_else(|| format!("Resend does not know {domain}"))?;
            call(host, access, "POST", &format!("{RESEND}/domains/{id}/verify"), Some(&json!({}))).map(|_| ())
        }
        Access::Key("brevo", _) => {
            call(host, access, "PUT", &format!("{BREVO}/senders/domains/{domain}/authenticate"), None).map(|_| ())
        }
        Access::Key(_, _) => {
            call(host, access, "POST", &format!("{SMTP2GO}/domain/verify"), Some(&json!({ "domain": domain })))
                .map(|_| ())
        }
        Access::Mailjet(..) => {
            let list = call(host, access, "GET", &format!("{MAILJET}/dns?Limit=1000"), None)?;
            let id = list["Data"]
                .as_array()
                .into_iter()
                .flatten()
                .find(|d| d["Domain"].as_str().is_some_and(|d| d.eq_ignore_ascii_case(domain)))
                .and_then(|d| d["ID"].as_u64())
                .ok_or_else(|| format!("Mailjet does not know {domain}"))?;
            call(host, access, "POST", &format!("{MAILJET}/dns/{id}/check"), Some(&json!({}))).map(|_| ())
        }
    }
}

/// An SPF record with the `include:` terms of `wanted` that `have` lacks, before its last `all`:
/// a name may hold one SPF record, so the service's is merged into the one there. `None`: nothing to add.
pub fn merged_spf(have: &str, wanted: &str) -> Option<String> {
    let have = have.trim_matches('"');
    let terms: Vec<&str> = have.split_whitespace().collect();
    let new: Vec<&str> = wanted
        .trim_matches('"')
        .split_whitespace()
        .filter(|t| t.starts_with("include:") && !terms.contains(t))
        .collect();
    if new.is_empty() {
        return None;
    }
    let at = terms.iter().position(|t| t.trim_start_matches(['+', '-', '~', '?']) == "all").unwrap_or(terms.len());
    let mut out: Vec<&str> = terms[..at].to_vec();
    out.extend(new);
    out.extend(&terms[at..]);
    Some(out.join(" "))
}
