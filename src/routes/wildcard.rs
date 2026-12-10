//! The wildcard record of the public domain (ARCHITECTURE.md § Routes, The wildcard record).
//!
//! `moi init` makes it when it learns the domain: a proxied CNAME `*.<domain>` to moi's tunnel, whose
//! two rules for the domain lead to the proxy. It is how a name the proxy answers for without a
//! record of its own (a Dokploy project's) is reached. A name with a record of its own keeps going
//! where that record says: DNS takes the exact name before the wildcard.

use std::time::Duration;

use serde_json::Value;

use super::{Cx, unix};
use crate::cloudflare::pieces::{self, Account, Domain, Pieces, Route, Was, Wildcard};
use crate::cloudflare::{Api, ApiError, token, tunnel};
use crate::docker::Docker;
use crate::error::Error;

/// How making it ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// It is moi's and right; what was done for it, if anything.
    Stands(Vec<String>),
    /// A wildcard record somebody else made is there and stays: what it is.
    Theirs(String),
    /// It could not be made yet, and why.
    Open(String),
}

pub fn name(domain: &str) -> String {
    format!("*.{domain}")
}

fn describe(record: &Value) -> String {
    let text = |key: &str| record[key].as_str().unwrap_or_default().to_string();
    format!(
        "{} {} → {}{}",
        text("type"),
        text("name"),
        text("content"),
        if record["proxied"] == true { " (proxied)" } else { "" }
    )
}

/// Make the wildcard record of `domain`, with the tunnel and the domain's rules it needs. `ask`: a
/// person is there for the token and for the question about a record that is not moi's; without one
/// such a record is kept and the token is not asked for.
pub fn make(cx: &Cx<'_>, docker: &Docker, domain: &str, ask: bool) -> Result<Outcome, Error> {
    let host = cx.host;
    let server = cx.loaded.config.server.name.as_str();
    let wildcard = name(domain);
    let mut found = match token::stored(host.as_ref(), cx.loaded) {
        Some(secret) => match token::try_it(host, &Api::new(host, secret.clone()), &secret, Some(domain)) {
            Ok(trial) => match trial.why_not(Some(domain)) {
                Some(why) => Err(why),
                None => Ok((secret, trial)),
            },
            Err(ApiError::Unauthorized) => {
                Err(format!("Cloudflare does not accept the API token (secret {})", token::SECRET))
            }
            Err(e) => return Ok(Outcome::Open(format!("Cloudflare could not be asked ({e})"))),
        },
        None => Err(format!("the record {wildcard} needs a Cloudflare API token")),
    };
    if let (Err(why), true) = (&found, ask)
        && let Some(typed) = token::ask(host, &cx.loaded.paths, server, Some(domain), why)?
    {
        found = Ok(typed);
    }
    let (secret, trial) = match found {
        Ok(found) => found,
        Err(why) => return Ok(Outcome::Open(why)),
    };
    let Some(zone) = trial.zone else {
        return Ok(Outcome::Open(format!("the token sees no zone for {domain}: add the domain to Cloudflare first")));
    };
    let api = Api::new(host, secret);
    let mut pieces = Pieces::load(cx.db);
    let account = Account { api: &api, id: &zone.account, server };
    let usage = Error::Usage;

    // whose the record is, before anything is made for it
    let records = api.dns_records(&zone.id, &wildcard).map_err(|e| Error::Usage(e.to_string()))?;
    let known = pieces.wildcards.iter().find(|w| w.domain == domain).and_then(|w| w.record.clone());
    let comment = pieces::record_comment(server);
    let mine = |r: &Value| r["id"].as_str() == known.as_deref() && known.is_some() || r["comment"] == comment.as_str();
    let theirs: Vec<&Value> = records.iter().filter(|r| !mine(r)).collect();
    let mut record = records.iter().find(|r| mine(r)).and_then(|r| r["id"].as_str()).map(str::to_string);
    let mut done = Vec::new();
    if record.is_none() && !theirs.is_empty() {
        let list: Vec<String> = theirs.iter().map(|r| describe(r)).collect();
        let what = list.join(", ");
        let question = format!(
            "{wildcard} has a record already, and not moi's: {what}.\nEvery name in {domain} without a record of its own goes where it says. Replace it with one to this server? (A copy is kept.) [y/N] "
        );
        let yes = ask
            && host.at_terminal()
            && host
                .ask(&question, Duration::from_secs(600))
                .ok()
                .flatten()
                .is_some_and(|a| a.trim().starts_with(['y', 'Y']));
        if !yes {
            pieces.wildcards.retain(|w| w.domain != domain);
            pieces.wildcards.push(Wildcard { domain: domain.to_string(), zone: zone.id, record: None, theirs: true });
            pieces.save(cx.db);
            return Ok(Outcome::Theirs(what));
        }
        let kept = cx.state.archive().join("routes").join(format!("{}-wildcard", unix(host.as_ref())));
        host.create_dir_all(&kept, 0o700).map_err(|e| Error::host(format!("cannot create {}", kept.display()), e))?;
        for (n, theirs) in theirs.iter().enumerate() {
            let text = serde_json::to_vec_pretty(theirs).unwrap_or_default();
            let file = kept.join(format!("record-{n}.json"));
            host.write(&file, &text, 0o600).map_err(|e| Error::host(format!("cannot write {}", file.display()), e))?;
        }
        // the first becomes moi's where it stands, so the names never stop resolving; a CNAME stands
        // alone on a name, so the others go before it
        for other in &theirs[1..] {
            let id = other["id"].as_str().unwrap_or_default();
            crate::ssh::gone(api.delete_record(&zone.id, id)).map_err(usage)?;
        }
        record = theirs[0]["id"].as_str().map(str::to_string);
        done.push(format!("the record that was there is kept in {}", kept.display()));
    }

    // the tunnel and its connector
    pieces.account.clone_from(&zone.account);
    if !pieces.wildcards.iter().any(|w| w.domain == domain) {
        pieces.wildcards.push(Wildcard { domain: domain.to_string(), zone: zone.id.clone(), ..Wildcard::default() });
    }
    pieces.save(cx.db);
    if account.ensure_tunnel(&mut pieces, true).map_err(usage)? == Was::Missing {
        done.push(format!("tunnel {} created", pieces::tunnel_name(server)));
    }
    pieces.save(cx.db);
    let tunnel_id = pieces.tunnel.clone().unwrap_or_default();
    let tunnel_secret = api
        .tunnel_token(account.id, &tunnel_id)
        .map_err(|e| Error::Usage(format!("the tunnel's secret cannot be read: {e}")))?;
    done.extend(tunnel::up(host, &cx.loaded.config.cloudflare.metrics, &tunnel_secret).map_err(usage)?);

    // the domain's two rules, to the proxy: before the record, so that a name leads somewhere the
    // moment it resolves
    let door = crate::proxy::find(host, docker).into_iter().find_map(|found| crate::proxy::https_door(docker, &found));
    match door {
        Some((address, port)) => {
            let rules = Domain { name: domain.to_string(), service: format!("https://{address}:{port}") };
            pieces.domains.retain(|d| d.name != domain);
            pieces.domains.push(rules.clone());
            pieces.save(cx.db);
            if account.put_domain(host.as_ref(), &tunnel_id, &rules, true).map_err(usage)? {
                done.push(format!(
                    "rules {domain} and {wildcard} → {} (the visitor's name in the handshake)",
                    rules.service
                ));
            }
        }
        None if pieces.domains.iter().any(|d| d.name == domain) => {}
        None => done.push(format!(
            "no reverse proxy publishes an HTTPS port on this server yet: the tunnel's rules for {domain} are made with the first `moi route add`"
        )),
    }

    // the record last
    let mut route = Route { hostname: wildcard.clone(), zone: zone.id.clone(), record, ..Route::default() };
    match account.ensure_record(&mut route, &tunnel_id, true).map_err(usage)? {
        Was::Right => {}
        Was::Missing => done.push(format!("DNS record {wildcard} → the tunnel (proxied)")),
        Was::Wrong(how) => done.push(format!("DNS record {wildcard} leads to the tunnel now (it was {how})")),
    }
    pieces.wildcards.retain(|w| w.domain != domain);
    pieces.wildcards.push(Wildcard { domain: domain.to_string(), zone: zone.id, record: route.record, theirs: false });
    pieces.save(cx.db);
    Ok(Outcome::Stands(done))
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
    let mut say = crate::ssh::Saying { dry_run: false, said: Vec::new() };
    if let Some(id) = &known.record {
        say.act(format!("DNS record {} deleted", name(domain)), || {
            crate::ssh::gone(api.delete_record(&known.zone, id))
        })?;
    }
    pieces.wildcards.retain(|w| w.domain != domain);
    pieces.save(cx.db);
    if !pieces.uses_domain(domain) {
        if let Some(tunnel) = pieces.tunnel.clone()
            && pieces.domains.iter().any(|d| d.name == domain)
        {
            say.act(format!("the tunnel's rules for {domain} and {} removed", name(domain)), || {
                account.remove_domain(host.as_ref(), &tunnel, domain, true).map(|_| ())
            })?;
        }
        pieces.domains.retain(|d| d.name != domain);
        pieces.save(cx.db);
    }
    crate::ssh::leave_tunnel(cx, &account, &mut pieces, &mut say)?;
    Ok(say.said)
}
