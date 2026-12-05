//! The DNS record of devbox's SSH host, kept by moi through Cloudflare (ARCHITECTURE.md § devbox (DNS)).
//!
//! devbox leaves this record to the owner ("a DNS record … DNS only; keep it current with DDNS"). With
//! a Cloudflare API token that may edit DNS, moi owns that one record instead: `moi devbox up` creates
//! or adopts it, the daemon's `devbox:dns` job keeps it pointing at the public address, `moi devbox
//! down` takes it away again or puts back the record it adopted. moi edits only records that carry
//! [`COMMENT`]; one of somebody else's that says something else is a STOP until `--adopt-dns`.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::config::{Loaded, Secret};
use crate::host::{Cmd, Host};
use crate::ssh::cloudflare::{Api, ApiError};
use crate::state::db::Db;

/// The comment on every record moi keeps for devbox; the only records it ever changes.
pub const COMMENT: &str = "managed by moi (devbox)";
/// Where in `moi.db` the records moi keeps are written down, with what an adopted one was before.
const SETTING: &str = "devbox.dns";
/// How often the daemon looks at the public address.
pub const EVERY: Duration = Duration::from_secs(600);

/// The records moi keeps for devbox, as written down in `moi.db`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Kept {
    pub zone: String,
    pub host: String,
    pub records: Vec<KeptRecord>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct KeptRecord {
    pub id: String,
    /// `A` or `AAAA`.
    pub kind: String,
    /// Made by moi: `down` deletes it. Otherwise it was adopted, and `before` is what it was.
    pub created: bool,
    pub before: Option<Value>,
}

pub fn kept(db: &Db) -> Option<Kept> {
    db.setting(SETTING).and_then(|text| serde_json::from_str(&text).ok())
}

fn keep(db: &Db, kept: &Kept) {
    db.set_setting(SETTING, &serde_json::to_string(kept).unwrap_or_default());
}

/// The API token moi keeps the record with: `[ssh] api_token`, else the secret `cloudflare_api_token`.
/// Whether it is used is `[devbox] dns`'s to say; `down` uses it whatever that says now.
pub fn token(host: &dyn Host, loaded: &Loaded) -> Option<Secret> {
    loaded
        .config
        .ssh
        .api_token
        .clone()
        .or_else(|| crate::config::secret_named(host, &loaded.paths, crate::ssh::API_TOKEN_SECRET))
}

/// This server's addresses on the internet, as a service out there sees them: asked the way
/// `devbox doctor` asks (`curl https://api.ipify.org`), and `api6.ipify.org` for IPv6.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Public {
    pub v4: Option<String>,
    pub v6: Option<String>,
}

pub fn public(host: &dyn Host) -> Public {
    let ask = |url: &str| -> Option<String> {
        let mut cmd = Cmd::new("curl").args(["--silent", "--fail", "--max-time", "10", url]);
        cmd.timeout = Some(Duration::from_secs(15));
        let out = host.run(&cmd).ok().filter(crate::host::CmdOutput::success)?;
        Some(out.stdout_str().trim().to_string())
    };
    Public {
        v4: ask("https://api.ipify.org").filter(|a| a.parse::<std::net::Ipv4Addr>().is_ok()),
        v6: ask("https://api6.ipify.org").filter(|a| a.parse::<std::net::Ipv6Addr>().is_ok()),
    }
}

/// `(kind, address)` of each record the host should have.
fn wanted(public: &Public) -> Vec<(&'static str, String)> {
    [("A", &public.v4), ("AAAA", &public.v6)].into_iter().filter_map(|(k, a)| a.clone().map(|a| (k, a))).collect()
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn ours(record: &Value) -> bool {
    text(&record["comment"]) == COMMENT
}

/// A record in words: `A 203.0.113.7 (proxied)`.
fn shown(record: &Value) -> String {
    let proxied = if record["proxied"] == true { ", proxied" } else { "" };
    let comment = match text(&record["comment"]) {
        "" => String::new(),
        c => format!(", comment \"{c}\""),
    };
    format!("{} {}{proxied}{comment}", text(&record["type"]), text(&record["content"]))
}

/// One thing `up` would do to a record.
#[derive(Debug, Clone, PartialEq)]
pub enum Change {
    Create {
        kind: String,
        content: String,
    },
    /// Point a record at `content`, DNS only, with moi's comment. `adopted` keeps what it was before.
    Patch {
        id: String,
        kind: String,
        content: String,
        before: Value,
        adopted: bool,
    },
}

/// What `moi devbox up` would do about the SSH host's record.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub host: String,
    pub zone: Option<String>,
    pub changes: Vec<Change>,
    /// The plan's lines, in moi's words, in place of devbox's "left to you: a DNS record …".
    pub lines: Vec<String>,
    /// Why it cannot go on: applying is refused.
    pub stop: Option<String>,
}

impl Plan {
    fn say(&mut self, line: impl Into<String>) {
        self.lines.push(line.into());
    }

    fn stop(mut self, why: String) -> Self {
        self.say(format!("STOP: {why}"));
        self.stop = Some(why);
        self
    }
}

/// A DDNS tool also writing `name`: a container (running or not) whose image is a DDNS client and
/// whose settings name it explicitly (favonia's `DOMAINS`/`IP4_DOMAINS`/`IP6_DOMAINS`, oznu's
/// `SUBDOMAIN` + `ZONE`, a plain `DOMAIN`). `containers` are `(name, image, env)`.
pub fn other_writers<'a>(
    containers: impl IntoIterator<Item = (&'a str, &'a str, Vec<&'a str>)>,
    name: &str,
) -> Vec<String> {
    let mut out = Vec::new();
    for (container, image, env) in containers {
        if !image.to_lowercase().contains("ddns") {
            continue;
        }
        let get = |key: &str| env.iter().find_map(|e| e.strip_prefix(key)?.strip_prefix('=')).unwrap_or_default();
        let mut names: Vec<String> = ["DOMAINS", "IP4_DOMAINS", "IP6_DOMAINS", "DOMAIN"]
            .iter()
            .flat_map(|key| get(key).split([',', ' ']).map(|n| n.trim().to_lowercase()).collect::<Vec<_>>())
            .collect();
        let (sub, zone) = (get("SUBDOMAIN"), get("ZONE"));
        if !zone.is_empty() {
            names.push(if sub.is_empty() { zone.to_lowercase() } else { format!("{sub}.{zone}").to_lowercase() });
        }
        if names.iter().any(|n| n == &name.to_lowercase()) {
            out.push(container.trim_start_matches('/').to_string());
        }
    }
    out
}

/// The DDNS containers on this machine that write `name`, from Docker.
pub fn ddns_containers(host: &Arc<dyn Host>, name: &str) -> Vec<String> {
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let inspected: Vec<Value> = docker
        .containers(true)
        .unwrap_or_default()
        .iter()
        .filter_map(|c| c["Id"].as_str().and_then(|id| docker.container(id).ok()))
        .collect();
    other_writers(
        inspected.iter().map(|c| {
            let env = c["Config"]["Env"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
            (text(&c["Name"]), text(&c["Config"]["Image"]), env)
        }),
        name,
    )
}

/// What `up` would do about the record of `name`. `explicit`: `[devbox] dns = "cloudflare"`, where
/// anything in the way is a STOP; with `"auto"` a token that cannot see the zone leaves the record
/// to the owner, as devbox does. `None`: nothing for moi to do (the plan keeps devbox's line).
pub fn plan(
    api: &Api,
    name: &str,
    public: &Public,
    adopt: bool,
    explicit: bool,
    writers: &[String],
    db: &Db,
) -> Option<Plan> {
    let mut plan = Plan { host: name.to_string(), ..Plan::default() };
    let zone = match api.zone(name) {
        Ok(Some((id, zone))) => {
            plan.zone = Some(id.clone());
            (id, zone)
        }
        Ok(None) if explicit => {
            return Some(plan.stop(format!("{name} is in no zone the Cloudflare API token can see: give the token Zone → DNS → Edit for its zone, or set [devbox] dns = \"off\" and keep the record yourself")));
        }
        Ok(None) => return None,
        Err(ApiError::Forbidden) if explicit => {
            return Some(plan.stop(format!("the Cloudflare API token may not read DNS: give it Zone → DNS → Edit for the zone of {name}, or set [devbox] dns = \"off\"")));
        }
        Err(ApiError::Forbidden) => return None,
        Err(e) => return Some(plan.stop(format!("Cloudflare: {e}"))),
    };
    let records = match api.dns_records(&zone.0, name) {
        Ok(records) => records,
        Err(e) => return Some(plan.stop(format!("the records of {name} cannot be read: {e}"))),
    };
    let wanted = wanted(public);
    if wanted.is_empty() {
        return Some(plan.stop(
            "this server's public address could not be found (https://api.ipify.org does not answer)".to_string(),
        ));
    }
    if let Some(cname) = records.iter().find(|r| text(&r["type"]) == "CNAME") {
        return Some(plan.stop(format!(
            "{name} is a CNAME ({}): an address record cannot stand next to it; delete it in Cloudflare, or set [devbox] dns = \"off\"",
            shown(cname)
        )));
    }
    let kept = kept(db).filter(|k| k.host == name);
    let mut blocked: Vec<String> = Vec::new();
    for (kind, address) in &wanted {
        let existing: Vec<&Value> = records.iter().filter(|r| text(&r["type"]) == *kind).collect();
        let Some(record) = existing.first() else {
            plan.say(format!("+ moi: create {kind} {name} → {address} in the Cloudflare zone {}, DNS only (not proxied), commented \"{COMMENT}\"; the daemon keeps it current", zone.1));
            plan.changes.push(Change::Create { kind: kind.to_string(), content: address.clone() });
            continue;
        };
        let right = text(&record["content"]) == address && record["proxied"] != true;
        let id = text(&record["id"]).to_string();
        let mine = ours(record) || kept.as_ref().is_some_and(|k| k.records.iter().any(|r| r.id == id));
        if mine && right {
            plan.say(format!("ok: moi: {kind} {name} → {address}, DNS only, kept current by moi's daemon"));
        } else if mine {
            plan.say(format!("~ moi: point {kind} {name} at {address}, DNS only (it is {})", shown(record)));
            plan.changes.push(Change::Patch {
                id,
                kind: kind.to_string(),
                content: address.clone(),
                before: (*record).clone(),
                adopted: false,
            });
        } else if right || adopt {
            let what = if right { "adopt" } else { "take over (--adopt-dns)" };
            plan.say(format!("~ moi: {what} {kind} {name} ({}): DNS only → {address}, commented \"{COMMENT}\"; `moi devbox down` puts it back as it was", shown(record)));
            plan.changes.push(Change::Patch {
                id,
                kind: kind.to_string(),
                content: address.clone(),
                before: (*record).clone(),
                adopted: true,
            });
        } else {
            blocked.push(shown(record));
        }
    }
    if !blocked.is_empty() {
        return Some(plan.stop(format!(
            "{name} already has a record that is not moi's ({}): moi never changes another tool's record by itself; `moi devbox up --adopt-dns` takes it over (and `down` puts it back), or set [devbox] dns = \"off\"",
            blocked.join("; ")
        )));
    }
    // a name covered only by a proxied wildcard gets a record of its own: it wins for this name alone
    if records.is_empty()
        && let Some((_, parent)) = name.split_once('.')
        && let Ok(wild) = api.dns_records(&zone.0, &format!("*.{parent}"))
        && let Some(w) = wild.iter().find(|r| r["proxied"] == true)
    {
        plan.say(format!("  the proxied wildcard *.{parent} ({}) answers for {name} now; the record of its own overrides it for {name} alone", shown(w)));
    }
    for container in writers {
        plan.say(format!("warning: the DDNS container {container} also writes {name}: two writers fight over the record; take {name} out of its settings"));
    }
    Some(plan)
}

/// Make the plan's changes and write down what moi keeps.
pub fn apply(api: &Api, plan: &Plan, db: &Db) -> Result<Vec<String>, String> {
    let Some(zone) = &plan.zone else { return Ok(Vec::new()) };
    let mut kept = kept(db).filter(|k| k.host == plan.host && &k.zone == zone).unwrap_or(Kept {
        zone: zone.clone(),
        host: plan.host.clone(),
        records: Vec::new(),
    });
    let mut done = Vec::new();
    for change in &plan.changes {
        match change {
            Change::Create { kind, content } => {
                let record = json!({ "type": kind, "name": plan.host, "content": content, "proxied": false, "ttl": 1, "comment": COMMENT });
                let made =
                    api.create_record(zone, &record).map_err(|e| format!("cannot create {kind} {}: {e}", plan.host))?;
                kept.records.retain(|r| r.kind != *kind);
                kept.records.push(KeptRecord {
                    id: text(&made["id"]).to_string(),
                    kind: kind.clone(),
                    created: true,
                    before: None,
                });
                done.push(format!("created {kind} {} → {content}, DNS only", plan.host));
            }
            Change::Patch { id, kind, content, before, adopted } => {
                let change = json!({ "content": content, "proxied": false, "comment": COMMENT });
                api.patch_record(zone, id, &change).map_err(|e| format!("cannot change {kind} {}: {e}", plan.host))?;
                if *adopted {
                    kept.records.retain(|r| r.kind != *kind);
                    kept.records.push(KeptRecord {
                        id: id.clone(),
                        kind: kind.clone(),
                        created: false,
                        before: Some(before.clone()),
                    });
                } else if !kept.records.iter().any(|r| r.id == *id) {
                    // moi's comment, but not written down (a moi.db from before): moi made it
                    kept.records.push(KeptRecord { id: id.clone(), kind: kind.clone(), created: true, before: None });
                }
                done.push(format!("pointed {kind} {} at {content}, DNS only", plan.host));
            }
        }
        keep(db, &kept);
    }
    Ok(done)
}

/// The daemon's `devbox:dns`: the records moi keeps follow the public address. The message says
/// what changed (`devbox dns: <old> → <new>`); `Err` when a record could not be read or changed.
pub fn keep_current(host: &dyn Host, api: &Api, db: &Db) -> Result<String, String> {
    let Some(kept) = kept(db) else { return Ok("no record of devbox's is moi's to keep".to_string()) };
    let public = public(host);
    let records = api.dns_records(&kept.zone, &kept.host).map_err(|e| match e {
        ApiError::Forbidden => format!(
            "devbox dns: the Cloudflare API token may no longer edit DNS ({}): give it Zone → DNS → Edit",
            kept.host
        ),
        e => format!("devbox dns: the records of {} cannot be read: {e}", kept.host),
    })?;
    let mut said = Vec::new();
    for mine in &kept.records {
        let address = match mine.kind.as_str() {
            "AAAA" => public.v6.clone(),
            _ => public.v4.clone(),
        };
        let Some(address) = address else {
            return Err(format!(
                "devbox dns: this server's public address could not be found; {} not checked",
                kept.host
            ));
        };
        let Some(record) = records.iter().find(|r| text(&r["id"]) == mine.id) else {
            return Err(format!(
                "devbox dns: the {} record of {} is gone from Cloudflare; `moi devbox up` makes it again",
                mine.kind, kept.host
            ));
        };
        if !ours(record) {
            return Err(format!(
                "devbox dns: the {} record of {} no longer says \"{COMMENT}\" and is left alone; `moi devbox up --adopt-dns` takes it back",
                mine.kind, kept.host
            ));
        }
        let old = text(&record["content"]).to_string();
        if old == address && record["proxied"] != true {
            continue;
        }
        api.patch_record(&kept.zone, &mine.id, &json!({ "content": address, "proxied": false }))
            .map_err(|e| format!("devbox dns: cannot point {} at {address}: {e}", kept.host))?;
        said.push(format!("devbox dns: {old} → {address}"));
    }
    Ok(if said.is_empty() { format!("{} points at this server", kept.host) } else { said.join("; ") })
}

/// `moi devbox down`: a record moi made is deleted, one it adopted is put back as it was.
pub fn undo(api: &Api, db: &Db, dry_run: bool) -> Result<Vec<String>, String> {
    let Some(kept) = kept(db) else { return Ok(Vec::new()) };
    let mut done = Vec::new();
    for record in &kept.records {
        match (&record.before, record.created) {
            (Some(before), false) => {
                if !dry_run {
                    let back = json!({ "content": before["content"], "proxied": before["proxied"], "ttl": before["ttl"], "comment": before["comment"] });
                    api.patch_record(&kept.zone, &record.id, &back)
                        .map_err(|e| format!("cannot put back {} {}: {e}", record.kind, kept.host))?;
                }
                done.push(format!(
                    "put back {} {} as it was before moi adopted it ({})",
                    record.kind,
                    kept.host,
                    shown(before)
                ));
            }
            _ => {
                if !dry_run {
                    match api.delete_record(&kept.zone, &record.id) {
                        Ok(()) | Err(ApiError::NotFound) => {}
                        Err(e) => return Err(format!("cannot delete {} {}: {e}", record.kind, kept.host)),
                    }
                }
                done.push(format!("deleted {} {}, which moi made", record.kind, kept.host));
            }
        }
    }
    if !dry_run {
        db.unset_setting(SETTING);
    }
    Ok(done)
}
