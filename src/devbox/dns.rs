//! The DNS record of devbox's SSH host, kept by moi through Cloudflare (ARCHITECTURE.md § devbox (DNS)).
//!
//! devbox leaves this record to the owner ("at your DNS provider: an A record … DNS only (not proxied)"). With
//! a Cloudflare API token that may edit DNS, moi owns that one record instead: `moi devbox up` creates
//! it, the daemon's `devbox:dns` job keeps it pointing at the public address, `moi devbox down` deletes
//! it. moi edits only records that are its own (they carry [`COMMENT`], or are written down in
//! `moi.db`); a record on the name that is somebody else's is shown and asked about, and stays as it is
//! unless the owner says that moi may replace it. Nothing of a replaced record is remembered.

use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::cloudflare::{Api, ApiError};
use crate::config::{Loaded, Secret};
use crate::host::{Cmd, Host};
use crate::state::db::Db;
use crate::talk::{Change as Changed, Place, Question};

/// The comment on every record moi keeps for devbox; the only records it ever changes.
pub const COMMENT: &str = "managed by moi (devbox)";
/// Where in `moi.db` the records moi keeps are written down.
const SETTING: &str = "devbox.dns";
/// How often the daemon looks at the public address: twice in the ten minutes its monitor allows.
pub const EVERY: Duration = Duration::from_secs(300);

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
}

pub fn kept(db: &Db) -> Option<Kept> {
    db.setting(SETTING).and_then(|text| serde_json::from_str(&text).ok())
}

/// Whether moi wrote down records of devbox's at all, whether or not what it wrote still reads.
pub fn recorded(db: &Db) -> bool {
    db.setting(SETTING).is_some()
}

fn keep(db: &Db, kept: &Kept) {
    db.set_setting(SETTING, &serde_json::to_string(kept).unwrap_or_default());
}

/// The API token moi keeps the record with: `[cloudflare] api_token`, else the secret `cloudflare_api_token`.
/// Whether it is used is `[devbox] dns`'s to say; `down` uses it whatever that says now.
pub fn token(host: &dyn Host, loaded: &Loaded) -> Option<Secret> {
    crate::cloudflare::token::stored(host, loaded)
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
    /// Point a record at `content`, DNS only, with moi's comment: it is moi's from then on.
    Patch {
        id: String,
        kind: String,
        content: String,
    },
    /// Delete a record that is not moi's and stands in the way; `what` is the record in words.
    Delete {
        id: String,
        what: String,
    },
}

/// What `moi devbox up` would do about the SSH host's record.
#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub host: String,
    pub zone: Option<String>,
    pub changes: Vec<Change>,
    /// The plan's lines, in moi's words, in place of devbox's "left to you: at your DNS provider: an A record …".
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

/// A DDNS tool also writing `name`: a container whose image keeps DNS records and whose settings
/// name it explicitly (`cloudflare::rivals::names_in`, the one reader of them). `containers` are
/// `(name, image, env)`.
pub fn other_writers<'a>(
    containers: impl IntoIterator<Item = (&'a str, &'a str, Vec<&'a str>)>,
    name: &str,
) -> Vec<String> {
    containers
        .into_iter()
        .filter(|(_, image, env)| {
            crate::cloudflare::rivals::names_in(image, env).is_some_and(|names| names.contains(&name.to_lowercase()))
        })
        .map(|(container, ..)| container.trim_start_matches('/').to_string())
        .collect()
}

/// The DDNS containers on this machine that write `name`, from Docker.
pub fn ddns_containers(host: &Arc<dyn Host>, name: &str) -> Vec<String> {
    let docker = crate::docker::Docker::new(Arc::clone(host));
    crate::cloudflare::rivals::keepers(host.as_ref(), &docker)
        .into_iter()
        .filter(|k| k.names.contains(&name.to_lowercase()))
        .filter_map(|k| match k.kind {
            crate::cloudflare::rivals::Kind::Container(name) => Some(name),
            _ => None,
        })
        .collect()
}

/// What the owner is asked about records on `name` that are not moi's: `theirs` is each in words,
/// `would` what moi would do to each.
pub fn question(name: &str, theirs: &[String], would: &[String]) -> Question {
    let (it, record) = if theirs.len() == 1 { ("it", "a DNS record") } else { ("them", "DNS records") };
    Question::yes_no(
        format!("{name} has {record} that moi did not make"),
        format!("Replace {it}?"),
        "the record stays yours, as it is, and devbox is set up all the same: keep it on this server's address yourself (the plan says what it should be). `moi devbox up` asks again.",
    )
    .now(format!("{name} answers with {} today: computers that `ssh devbox` go where it points.", theirs.join("; ")))
    .yes(format!(
        "moi changes {it} at Cloudflare, and the daemon keeps it on this server's public address from then on:\n{}",
        would.join("\n")
    ))
    .undo(format!("{}: it puts the record back as Cloudflare has it now; `moi devbox down` deletes moi's", crate::undo::LISTED))
}

/// What `up` would do about the record of `name`, with a token that may edit its zone
/// ([`Api::lacks_dns`]). A record of moi's is kept right. Any other address record or CNAME on the
/// name is put to the owner through `replace` (the question; whether the answer was yes): replaced
/// when agreed to, and otherwise nothing at Cloudflare is changed, which stops `up` only when
/// `explicit` (`[devbox] dns = "cloudflare"`).
pub fn plan(
    api: &Api,
    name: &str,
    public: &Public,
    (explicit, writers): (bool, &[String]),
    db: &Db,
    replace: &mut dyn FnMut(&Question) -> bool,
) -> Plan {
    let mut plan = Plan { host: name.to_string(), ..Plan::default() };
    let zone = match api.zone(name) {
        Ok(Some(zone)) => zone,
        Ok(None) => {
            return plan.stop(format!(
                "{name} is in no domain the Cloudflare API token can see: include it in the token's Zone Resources (https://dash.cloudflare.com/profile/api-tokens → ⋯ → Edit)"
            ));
        }
        Err(e) => return plan.stop(format!("Cloudflare: {e}")),
    };
    plan.zone = Some(zone.id.clone());
    let records = match api.dns_records(&zone.id, name) {
        Ok(records) => records,
        Err(e) => return plan.stop(format!("the records of {name} cannot be read: {e}")),
    };
    let wanted = wanted(public);
    if wanted.is_empty() {
        return plan.stop(
            "this server's public address could not be found (https://api.ipify.org does not answer): is the server online? `moi devbox up` again tries again".to_string(),
        );
    }
    let kept = kept(db).filter(|k| k.host == name);
    let mine = |record: &Value| {
        matches!(text(&record["type"]), "A" | "AAAA")
            && (ours(record) || kept.as_ref().is_some_and(|k| k.records.iter().any(|r| r.id == text(&record["id"]))))
    };
    // what answers for the name and is not moi's: every other address record, and a CNAME
    let mut theirs: Vec<&Value> =
        records.iter().filter(|r| matches!(text(&r["type"]), "A" | "AAAA" | "CNAME") && !mine(r)).collect();
    let all_theirs: Vec<String> = theirs.iter().map(|r| shown(r)).collect();
    // moi's own first, then what would happen to the others if the owner agrees: a patch changes a
    // record in place (the name never stops resolving), a delete comes before any create
    let (mut patches, mut creates, mut lines) = (Vec::new(), Vec::new(), Vec::new());
    let mut would = Vec::new();
    for (kind, address) in &wanted {
        let patch = |record: &Value| Change::Patch {
            id: text(&record["id"]).to_string(),
            kind: kind.to_string(),
            content: address.clone(),
        };
        if let Some(record) = records.iter().find(|r| text(&r["type"]) == *kind && mine(r)) {
            if text(&record["content"]) == address && record["proxied"] != true && ours(record) {
                lines.push(format!("ok: moi: {kind} {name} → {address}, DNS only, kept current by moi's daemon"));
            } else {
                lines.push(format!("~ moi: point {kind} {name} at {address}, DNS only (it is {})", shown(record)));
                patches.push(patch(record));
            }
        } else if let Some(at) = theirs.iter().position(|r| text(&r["type"]) == *kind) {
            let record = theirs.remove(at);
            would.push(format!("~ moi: replace {kind} {name} ({}), as you agreed: DNS only → {address}, commented \"{COMMENT}\"; it is moi's from then on, and the daemon keeps it current", shown(record)));
            patches.push(patch(record));
        } else {
            creates.push((format!("+ moi: create {kind} {name} → {address} in the Cloudflare zone {}, DNS only (not proxied), commented \"{COMMENT}\"; the daemon keeps it current", zone.name), Change::Create { kind: kind.to_string(), content: address.clone() }));
        }
    }
    let mut deletes = Vec::new();
    for record in theirs {
        let why = if text(&record["type"]) == "CNAME" {
            "an address record cannot stand next to a CNAME"
        } else {
            "the name would still answer with it"
        };
        would.push(format!("- moi: delete {} {name} ({}), as you agreed: {why}", text(&record["type"]), shown(record)));
        deletes.push(Change::Delete { id: text(&record["id"]).to_string(), what: shown(record) });
    }
    if !all_theirs.is_empty() {
        let asked: Vec<String> = would.iter().map(|line| line.replace(", as you agreed", "")).collect();
        if !replace(&question(name, &all_theirs, &asked)) {
            let should: Vec<String> = wanted.iter().map(|(kind, address)| format!("{kind} {address}")).collect();
            let (is, should) = (all_theirs.join("; "), should.join(" and "));
            if explicit {
                return plan.stop(format!(
                    "{name} has a record that is not moi's ({is}), and [devbox] dns = \"cloudflare\" says that moi keeps it ({should}, DNS only): `moi devbox up` at a terminal asks whether moi may replace it; or set [devbox] dns = \"off\""
                ));
            }
            plan.say(format!("left to you: the DNS record of {name} stays yours, because moi did not make it: it is {is}; it should be {should}, DNS only (not proxied), and follow this server's address"));
            plan.say("  moi keeps it for you once it may replace it: `moi devbox up` at a terminal asks, and Enter there leaves it to you");
            return plan;
        }
    }
    plan.lines.append(&mut lines);
    plan.lines.append(&mut would);
    plan.lines.extend(creates.iter().map(|(line, _)| line.clone()));
    plan.changes = patches.into_iter().chain(deletes).chain(creates.into_iter().map(|(_, change)| change)).collect();
    // a name covered only by a proxied wildcard gets a record of its own: it wins for this name alone
    if records.is_empty()
        && let Some((_, parent)) = name.split_once('.')
        && let Ok(wild) = api.dns_records(&zone.id, &format!("*.{parent}"))
        && let Some(w) = wild.iter().find(|r| r["proxied"] == true)
    {
        plan.say(format!("  the proxied wildcard *.{parent} ({}) answers for {name} now; the record of its own overrides it for {name} alone", shown(w)));
    }
    for container in writers {
        plan.say(format!("warning: the DDNS container {container} also writes {name}: two programs would change the same record back and forth; take {name} out of {container}'s settings (its DOMAINS)"));
    }
    plan
}

/// Make the plan's changes and write down what moi keeps.
pub fn apply(api: &Api, plan: &Plan, db: &Db) -> Result<Vec<String>, String> {
    let Some(zone) = &plan.zone else { return Ok(Vec::new()) };
    let host = api.host();
    let why = format!("`moi devbox up`: devbox's SSH ({}) is reached at this server's public address", plan.host);
    let undo = "`moi devbox down` deletes moi's record".to_string();
    let before: Vec<Value> = api.dns_records(zone, &plan.host).unwrap_or_default();
    let was = |id: &str| before.iter().find(|r| text(&r["id"]) == id).map(shown);
    let mut kept = kept(db).filter(|k| k.host == plan.host && &k.zone == zone).unwrap_or(Kept {
        zone: zone.clone(),
        host: plan.host.clone(),
        records: Vec::new(),
    });
    let done = Vec::new();
    for change in &plan.changes {
        match change {
            Change::Create { kind, content } => {
                let record = json!({ "type": kind, "name": plan.host, "content": content, "proxied": false, "ttl": 1, "comment": COMMENT });
                let made =
                    api.create_record(zone, &record).map_err(|e| format!("cannot create {kind} {}: {e}", plan.host))?;
                kept.records.retain(|r| r.kind != *kind);
                kept.records.push(KeptRecord { id: text(&made["id"]).to_string(), kind: kind.clone() });
                crate::talk::changed(
                    host,
                    Changed::new(Place::Cloudflare, format!("DNS record {kind} {}", plan.host), why.clone())
                        .before("none: the zone had none")
                        .after(format!("{kind} {content}, DNS only (not proxied), kept current by moi's daemon"))
                        .undo(undo.clone()),
                );
            }
            Change::Patch { id, kind, content } => {
                let change = json!({ "content": content, "proxied": false, "comment": COMMENT });
                api.patch_record(zone, id, &change).map_err(|e| format!("cannot change {kind} {}: {e}", plan.host))?;
                if !kept.records.iter().any(|r| r.id == *id) {
                    kept.records.retain(|r| r.kind != *kind);
                    kept.records.push(KeptRecord { id: id.clone(), kind: kind.clone() });
                }
                // what it said before, by its id: the way back sets it again
                let back = before.iter().find(|r| text(&r["id"]) == id).map_or_else(
                    || undo.clone(),
                    |r| {
                        crate::undo::command(crate::undo::Action::CloudflarePatch {
                            zone: zone.clone(),
                            id: id.clone(),
                            fields: json!({ "content": r["content"], "proxied": r["proxied"], "comment": r["comment"] }),
                        })
                    },
                );
                let mut change =
                    Changed::new(Place::Cloudflare, format!("DNS record {kind} {}", plan.host), why.clone())
                        .before("none: the zone had none")
                        .after(format!("{kind} {content}, DNS only (not proxied), moi's, kept current by its daemon"))
                        .undo(back);
                if let Some(was) = was(id) {
                    change = change.before(was);
                }
                crate::talk::changed(host, change);
            }
            Change::Delete { id, what } => {
                match api.delete_record(zone, id) {
                    Ok(()) | Err(ApiError::NotFound) => {}
                    Err(e) => return Err(format!("cannot delete {what} of {}: {e}", plan.host)),
                }
                crate::talk::changed(
                    host,
                    Changed::new(
                        Place::Cloudflare,
                        format!("DNS record {}", plan.host),
                        format!(
                            "you agreed to moi's record in its place: {}",
                            if what.starts_with("CNAME") {
                                "an address record cannot stand next to a CNAME"
                            } else {
                                "the name would still answer with it"
                            }
                        ),
                    )
                    .before(what.clone())
                    .undo(match before.iter().find(|r| text(&r["id"]) == id) {
                        Some(r) => crate::undo::command(crate::undo::Action::CloudflareRecord {
                            zone: zone.clone(),
                            made: None,
                            before: Some(r.clone()),
                        }),
                        None => format!("none from moi: Cloudflare did not show the record before; it was {what}"),
                    }),
                );
            }
        }
        keep(db, &kept);
    }
    Ok(done)
}

/// The daemon's `devbox:dns`: the records moi keeps follow the public address. The message says
/// what changed (`devbox dns: <old> → <new>`); `Err` when a record could not be read or changed.
pub fn keep_current(shared: &Arc<dyn Host>, api: &Api, db: &Db) -> Result<String, String> {
    let host = shared.as_ref();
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
                "devbox dns: the {} record of {} no longer says \"{COMMENT}\" and is left alone; `moi devbox up` makes it moi's again",
                mine.kind, kept.host
            ));
        }
        let old = text(&record["content"]).to_string();
        let last = format!("devbox.dns.wrote.{}", mine.id);
        if old == address && record["proxied"] != true {
            db.set_setting(&last, &address);
            continue;
        }
        // the address moi wrote last is still this server's: somebody else changed the record
        let overwritten = db.setting(&last).is_some_and(|wrote| wrote == address);
        db.set_setting(&last, &address);
        api.patch_record(&kept.zone, &mine.id, &json!({ "content": address, "proxied": false }))
            .map_err(|e| format!("devbox dns: cannot point {} at {address}: {e}", kept.host))?;
        crate::talk::changed(
            host,
            Changed::new(
                Place::Cloudflare,
                format!("DNS record {} {}", mine.kind, kept.host),
                "this server's public address changed, and moi keeps devbox's SSH host on it",
            )
            .before(shown(record))
            .after(format!("{} {address}, DNS only", mine.kind))
            .undo("none needed: it follows the address; `moi devbox down` deletes it"),
        );
        if overwritten {
            let docker = crate::docker::Docker::new(Arc::clone(shared));
            let who = crate::cloudflare::rivals::overwritten(host, &docker, db, &kept.host, &shown(record));
            said.push(format!(
                "devbox dns: {} had been changed to {old} by {}: put back to {address}. A change made on purpose cannot be kept while devbox's SSH host is moi's: `moi devbox down` gives it up",
                kept.host,
                who.unwrap_or_else(|| "something else".to_string())
            ));
            continue;
        }
        said.push(format!("devbox dns: {old} → {address}"));
    }
    Ok(if said.is_empty() { format!("{} points at this server", kept.host) } else { said.join("; ") })
}

/// `moi devbox down`: moi's records are deleted. Nothing is put back.
pub fn undo(api: &Api, db: &Db, dry_run: bool) -> Result<Vec<String>, String> {
    let Some(kept) = kept(db) else { return Ok(Vec::new()) };
    let mut done = Vec::new();
    for record in &kept.records {
        let change = Changed::new(
            Place::Cloudflare,
            format!("DNS record {} {}", record.kind, kept.host),
            "you took devbox down (`moi devbox down`): its SSH host has no address of moi's any more",
        )
        .before("moi's, on this server's public address")
        .undo("`moi devbox up` makes it again");
        if dry_run {
            done.push(change.would());
            continue;
        }
        match api.delete_record(&kept.zone, &record.id) {
            Ok(()) | Err(ApiError::NotFound) => {}
            Err(e) => return Err(format!("cannot delete {} {}: {e}", record.kind, kept.host)),
        }
        crate::talk::changed(api.host(), change);
    }
    if !dry_run {
        db.unset_setting(SETTING);
    }
    Ok(done)
}
