//! The wildcard record of the public domain (ARCHITECTURE.md § Routes, The wildcard record).
//!
//! `moi init` makes it when it learns the domain: a proxied CNAME `*.<domain>` to moi's tunnel, whose
//! two rules for the domain lead to the proxy. It is how a name the proxy answers for without a
//! record of its own (an app another tool deploys) is reached. A name with a record of its own keeps going
//! where that record says: DNS takes the exact name before the wildcard.

use serde_json::Value;

use super::{Cx, unix};
use crate::cloudflare::pieces::{self, Account, Domain, Pieces, Route, Was, Wildcard};
use crate::cloudflare::{Api, ApiError, token, tunnel};
use crate::docker::Docker;
use crate::error::Error;
use crate::talk::{Change, Place, Question};

/// How making it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It is moi's and right; what is left to say (each change was recorded as it was made).
    Stands(Vec<String>),
    /// A wildcard record somebody else made is there and stays: what it is.
    Theirs(String),
    /// The user said, at this moment (Unix seconds), that the record that is there stays theirs:
    /// nothing was asked or looked at.
    Yours(i64),
    /// It could not be made yet, and why.
    Open(String),
}

pub fn name(domain: &str) -> String {
    format!("*.{domain}")
}

/// The names in use in `domain` that have no record of their own, and those that have one: the
/// first go wherever the catch-all record says. The names in use are those the reverse proxy here
/// answers for (Traefik is read without a login) and moi's public names; the records are the zone's.
fn through_catch_all(cx: &Cx<'_>, docker: &Docker, api: &Api, zone: &str, domain: &str) -> (Vec<String>, Vec<String>) {
    let inside = |name: &str| name == domain || name.ends_with(&format!(".{domain}"));
    let mut used: Vec<String> = Vec::new();
    for found in crate::proxy::find(cx.host, docker) {
        if found.kind != crate::proxy::Kind::Traefik {
            continue;
        }
        if let Ok(proxy) = crate::proxy::open(cx.host, docker, found.kind, None)
            && let Ok(names) = proxy.list()
        {
            used.extend(names.into_iter().map(|n| n.host).filter(|h| inside(h) && !h.starts_with('*')));
        }
    }
    used.extend(Pieces::load(cx.db).routes.into_iter().map(|r| r.hostname).filter(|h| inside(h)));
    used.sort();
    used.dedup();
    let records = api.zone_records(zone).unwrap_or_default();
    let mut own: Vec<String> = records
        .iter()
        .map(|r| r["name"].as_str().unwrap_or_default().to_string())
        .filter(|n| inside(n) && !n.starts_with('*') && n != domain)
        .collect();
    own.sort();
    own.dedup();
    let without: Vec<String> = used.into_iter().filter(|n| !own.contains(n) && n != domain).collect();
    (without, own)
}

/// The first label of each name: `photos` for `photos.example.com`.
fn short(names: &[String], domain: &str) -> String {
    let labels: Vec<&str> = names.iter().map(|n| n.strip_suffix(&format!(".{domain}")).unwrap_or(n)).collect();
    labels.join(", ")
}

/// The question about a catch-all record that is not moi's (ARCHITECTURE.md § How moi talks).
fn question(
    domain: &str,
    theirs: &[&Value],
    (without, own): (&[String], &[String]),
    door: Option<&(String, String)>,
    tunnel: &str,
    kept: &std::path::Path,
) -> Question {
    let wildcard = name(domain);
    let now_points = theirs.iter().map(|r| pieces::describe_record(r)).collect::<Vec<_>>().join(", and ");
    let here = if without.is_empty() {
        "here: none that the reverse proxy on this server answers for".to_string()
    } else {
        format!("here: {}", short(without, domain))
    };
    let except = if own.is_empty() {
        String::new()
    } else {
        format!("; {} have records of their own and keep them", short(own, domain))
    };
    let proxy = door.map_or_else(|| "the reverse proxy on this server".to_string(), |(container, _)| container.clone());
    let address = theirs
        .iter()
        .find(|r| r["type"] == "A" || r["type"] == "AAAA")
        .and_then(|r| r["content"].as_str())
        .map(|ip| format!(" If {ip} is your home's address, your router passes these visitors on (usually from its port 443) to {proxy}."))
        .unwrap_or_default();
    let undo_file = kept.join("record-0.json");
    Question::yes_no(
        format!("The catch-all record {wildcard} (the DNS record for every name in {domain} that has none of its own)"),
        "Change it?",
        format!(
            "nothing changes: those names keep going where {wildcard} says. Public names moi makes later (`moi route add`) still work, through records of their own."
        ),
    )
    .now(format!("every name in {domain} that has no record of its own ({here}{except}) goes by {now_points}.{address}"))
    .yes(format!(
        "the same names go to {proxy} through this server's Cloudflare tunnel {tunnel} instead: same {proxy}, same sites; visitors notice nothing, and nothing on your router needs to be open for them. First moi starts the tunnel and points it at {proxy}; only then is the record changed in place, so there is no moment without an answer."
    ))
    .undo(format!(
        "`moi init domain`, answered with `none`, takes moi's record away and puts the old one back: it is saved in {} first",
        undo_file.display()
    ))
}

/// Make the wildcard record of `domain`, with the tunnel and the domain's rules it needs. `ask`: a
/// person is there for the token and for the question about a record that is not moi's; without one
/// such a record is kept and the token is not asked for. Every change is recorded as it is made;
/// `Stands` carries only what is left to say.
pub fn make(cx: &Cx<'_>, docker: &Docker, domain: &str, ask: bool, again: bool) -> Result<Outcome, Error> {
    let host = cx.host;
    let server = cx.loaded.config.server.name.as_str();
    let wildcard = name(domain);
    // the user said the record stays theirs: said once, and not asked again unless they ask for it
    if !again
        && let Some(said) =
            Pieces::load(cx.db).wildcards.iter().find(|w| w.domain == domain && w.theirs).and_then(|w| w.said)
    {
        return Ok(Outcome::Yours(said));
    }
    let mut found = match token::stored(host.as_ref(), cx.loaded) {
        Some(secret) => match token::try_it(host, &Api::new(host, secret.clone()), &secret, Some(domain)) {
            Ok(trial) => match trial.why_not(Some(domain)) {
                Some(why) => Err(why),
                None => Ok((secret, trial)),
            },
            Err(ApiError::Unauthorized) => Err(format!(
                "Cloudflare does not accept the API token moi has (the secret {}): it was deleted, rolled or has expired",
                token::SECRET
            )),
            Err(e) => return Ok(Outcome::Open(format!("Cloudflare could not be asked ({e})"))),
        },
        None => Err(format!("the record {wildcard} is made with a Cloudflare API token, and moi has none yet")),
    };
    if let (Err(why), true) = (&found, ask)
        && let Some(typed) =
            token::request_for(host, &cx.loaded.paths, server, Some(domain), why, &[token::Scope::Domain])?
    {
        found = Ok(typed);
    }
    let (secret, trial) = match found {
        Ok(found) => found,
        Err(why) => return Ok(Outcome::Open(why)),
    };
    let Some(zone) = trial.zone else {
        return Ok(Outcome::Open(format!(
            "the token sees no zone for {domain}: add {domain} to Cloudflare first (dash.cloudflare.com → Domains → Onboard a domain), or include it in the token's Zone Resources"
        )));
    };
    let api = Api::new(host, secret);
    let mut pieces = Pieces::load(cx.db);
    let account = Account { api: &api, id: &zone.account, server };
    let usage = Error::Usage;
    let tunnel_name = pieces::tunnel_name(server);

    // whose the record is, before anything is made for it
    let records = api.dns_records(&zone.id, &wildcard).map_err(|e| Error::Usage(e.to_string()))?;
    let known = pieces.wildcards.iter().find(|w| w.domain == domain).and_then(|w| w.record.clone());
    let comment = pieces::record_comment(server);
    let mine = |r: &Value| r["id"].as_str() == known.as_deref() && known.is_some() || r["comment"] == comment.as_str();
    let theirs: Vec<&Value> = records.iter().filter(|r| !mine(r)).collect();
    let mut record = records.iter().find(|r| mine(r)).and_then(|r| r["id"].as_str()).map(str::to_string);
    let mut notes = Vec::new();
    let door = crate::proxy::find(host, docker).into_iter().find_map(|found| {
        crate::proxy::https_door(docker, &found)
            .map(|(address, port)| (found.container.clone(), format!("https://{address}:{port}")))
    });
    let mut kept_dir = None;
    let mut replaced: Vec<Value> = Vec::new();
    let _because = pieces::because(format!("the catch-all record {wildcard} leads to this server"));
    // another program that keeps the same record would undo moi's all night: asked about first
    if record.is_none()
        && let Err(why) = crate::cloudflare::rivals::settle(host, docker, &cx.state.archive(), &wildcard, ask)
    {
        return Ok(Outcome::Open(why));
    }
    if record.is_none() && !theirs.is_empty() {
        let what = theirs.iter().map(|r| pieces::describe_record(r)).collect::<Vec<_>>().join(", ");
        let kept = cx
            .state
            .archive()
            .join("routes")
            .join(format!("{}-wildcard", crate::archive::stamp_at(unix(host.as_ref()))));
        let names = through_catch_all(cx, docker, &api, &zone.id, domain);
        let question = question(domain, &theirs, (&names.0, &names.1), door.as_ref(), &tunnel_name, &kept);
        let answer = if ask { crate::talk::ask_yes_no(host.as_ref(), &question, false) } else { None };
        let yes = answer == Some(true);
        if !yes {
            pieces.wildcards.retain(|w| w.domain != domain);
            pieces.wildcards.push(Wildcard {
                domain: domain.to_string(),
                zone: zone.id,
                record: None,
                theirs: true,
                kept: None,
                // only a no somebody said is kept as theirs; without a person it is asked next time
                said: (answer == Some(false)).then(|| unix(host.as_ref())),
            });
            pieces.save(cx.db);
            return Ok(Outcome::Theirs(what));
        }
        host.create_dir_all(&kept, 0o700).map_err(|e| Error::host(format!("cannot create {}", kept.display()), e))?;
        for (n, theirs) in theirs.iter().enumerate() {
            let text = serde_json::to_vec_pretty(theirs).unwrap_or_default();
            let file = kept.join(format!("record-{n}.json"));
            host.write(&file, &text, 0o600).map_err(|e| Error::host(format!("cannot write {}", file.display()), e))?;
        }
        record = theirs[0]["id"].as_str().map(str::to_string);
        replaced = theirs.iter().map(|r| (*r).clone()).collect();
        kept_dir = Some(kept);
    }
    let _because = pieces::because(if kept_dir.is_some() {
        format!("you said yes to {wildcard} going through this server's tunnel")
    } else {
        format!(
            "{domain} is the public domain, and {wildcard} had no record: names without one of their own now reach this server"
        )
    });

    // the tunnel and its connector first
    pieces.account.clone_from(&zone.account);
    if !pieces.wildcards.iter().any(|w| w.domain == domain) {
        pieces.wildcards.push(Wildcard { domain: domain.to_string(), zone: zone.id.clone(), ..Wildcard::default() });
    }
    pieces.save(cx.db);
    account.ensure_tunnel(&mut pieces, true).map_err(usage)?;
    pieces.save(cx.db);
    let tunnel_id = pieces.tunnel.clone().unwrap_or_default();
    let tunnel_secret = api
        .tunnel_token(account.id, &tunnel_id)
        .map_err(|e| Error::Usage(format!("the tunnel's secret cannot be read: {e}")))?;
    tunnel::connect(host, &tunnel_secret).map_err(usage)?;
    // started is not connected: nothing points at the tunnel before it is
    tunnel::wait_connected(host).map_err(usage)?;

    // the domain's two rules, to the proxy: before the record, so that a name leads somewhere the
    // moment it resolves
    match &door {
        Some((_, service)) => {
            let rules = Domain { name: domain.to_string(), service: service.clone() };
            pieces.domains.retain(|d| d.name != domain);
            pieces.domains.push(rules.clone());
            pieces.save(cx.db);
            account.put_domain(host.as_ref(), &tunnel_id, &rules, true).map_err(usage)?;
        }
        None if pieces.domains.iter().any(|d| d.name == domain) => {}
        None => notes.push(format!(
            "no reverse proxy on this server publishes an HTTPS port (443) yet, so the tunnel has nowhere to send {wildcard}: the first `moi route add` makes its rules"
        )),
    }

    // a CNAME stands alone on a name: the other records that were there go just before it changes
    for other in replaced.iter().skip(1) {
        let id = other["id"].as_str().unwrap_or_default();
        crate::cloudflare::leave::gone(api.delete_record(&zone.id, id)).map_err(usage)?;
        let mut change = Change::new(
            Place::Cloudflare,
            format!("DNS record {wildcard}"),
            format!(
                "you said yes to {wildcard} going through this server's tunnel, and a CNAME stands alone on a name"
            ),
        )
        .before(pieces::describe_record(other));
        if let Some(kept) = &kept_dir {
            change =
                change.copy(kept.display().to_string()).undo("`moi init domain`, answered with `none`, puts it back");
        }
        crate::talk::changed(host.as_ref(), change);
    }

    // the record last, changed in place
    let mut route = Route { hostname: wildcard.clone(), zone: zone.id.clone(), record, ..Route::default() };
    let before = replaced.first().cloned();
    let was = account.ensure_record(&mut route, &tunnel_id, true).map_err(usage)?;
    if let (Some(kept), Some(before), Was::Wrong(_)) = (&kept_dir, &before, &was) {
        notes.push(format!(
            "{} was {}; the copy is in {}",
            wildcard,
            pieces::describe_record(before),
            kept.join("record-0.json").display()
        ));
    }
    pieces.wildcards.retain(|w| w.domain != domain);
    pieces.wildcards.push(Wildcard {
        domain: domain.to_string(),
        zone: zone.id,
        record: route.record,
        theirs: false,
        kept: kept_dir.map(|k| k.display().to_string()),
        said: None,
    });
    pieces.save(cx.db);
    Ok(Outcome::Stands(notes))
}

/// The record that was on `*.<domain>` before moi's, from its copy, as Cloudflare takes one.
fn kept_record(host: &dyn crate::host::Host, kept: &str) -> Option<Value> {
    let text = host.read_to_string(&std::path::Path::new(kept).join("record-0.json")).ok()?;
    let old: Value = serde_json::from_str(&text).ok()?;
    let mut record = serde_json::json!({});
    for key in ["type", "name", "content", "proxied", "ttl", "comment"] {
        if !old[key].is_null() {
            record[key] = old[key].clone();
        }
    }
    Some(record)
}

/// Take the wildcard record of `domain` away: the record, the domain's rules when no name of moi's
/// needs them, and the tunnel when it was its last use. Only what moi made.
pub fn remove(cx: &Cx<'_>, domain: &str) -> Result<Vec<String>, String> {
    let host = cx.host;
    let server = cx.loaded.config.server.name.as_str();
    let mut pieces = Pieces::load(cx.db);
    let Some(known) = pieces.wildcards.iter().find(|w| w.domain == domain).cloned() else {
        return Ok(Vec::new());
    };
    if known.theirs || known.record.is_none() {
        pieces.wildcards.retain(|w| w.domain != domain);
        pieces.save(cx.db);
        return Ok(Vec::new());
    }
    let Some(secret) = token::stored(host.as_ref(), cx.loaded) else {
        return Err(format!("the record {} is moi's, and there is no API token to delete it with", name(domain)));
    };
    let api = Api::new(host, secret);
    let account = Account { api: &api, id: &pieces.account.clone(), server };
    let mut say = crate::cloudflare::leave::Saying { dry_run: false, said: Vec::new() };
    if let Some(id) = &known.record {
        crate::cloudflare::leave::gone(api.delete_record(&known.zone, id))?;
        let mut change = Change::new(
            Place::Cloudflare,
            format!("DNS record {}", name(domain)),
            format!("{domain} is no longer this server's public domain"),
        )
        .before(format!("CNAME → the tunnel {} (moi's)", pieces::tunnel_name(server)));
        if let Some(old) = known.kept.as_deref().and_then(|kept| kept_record(host.as_ref(), kept)) {
            api.create_record(&known.zone, &old)
                .map_err(|e| format!("moi's record went, and the one before it could not be put back: {e}"))?;
            change = change.after(format!("{} (the record before moi's, put back)", pieces::describe_record(&old)));
            if let Some(kept) = &known.kept {
                change = change.copy(kept.clone());
            }
        }
        crate::talk::changed(
            host.as_ref(),
            change.undo(format!("`moi init domain --domain {domain}` makes moi's record again, after asking")),
        );
    }
    pieces.wildcards.retain(|w| w.domain != domain);
    pieces.save(cx.db);
    if !pieces.uses_domain(domain) {
        if let Some(tunnel) = pieces.tunnel.clone()
            && pieces.domains.iter().any(|d| d.name == domain)
        {
            // the rules' removal is recorded where they are written (pieces::change_rules)
            say.records_itself(format!("remove the tunnel's rules for {domain} and {}", name(domain)), || {
                account.remove_domain(host.as_ref(), &tunnel, domain, true).map(|_| ())
            })?;
        }
        pieces.domains.retain(|d| d.name != domain);
        pieces.save(cx.db);
    }
    crate::cloudflare::leave::leave_tunnel(cx, &account, &mut pieces, &mut say)?;
    Ok(say.said)
}
