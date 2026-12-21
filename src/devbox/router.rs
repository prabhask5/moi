//! The router's port for devbox's SSH, opened through UPnP and kept open
//! (ARCHITECTURE.md § The house (The router port)). What moi opened is written down in `moi.db`; a mapping that is not the
//! one written down is somebody else's and is never changed.

use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{Change, Place};
use crate::upnp::{self, Mapping, Router};

const SETTING: &str = "devbox.router";
/// What moi's mapping says it is, on the router's own page.
pub const DESCRIPTION: &str = "moi: devbox SSH";
/// The port on the router that devbox's SSH host is reached at.
pub const EXTERNAL: u16 = 22;
/// How long the router is asked to keep the mapping: a day. The daemon asks again long before.
pub const LEASE: u32 = 86_400;
/// With less than this left, the mapping is made again.
const RENEW_BELOW: u32 = LEASE / 2;
/// How often the daemon looks.
pub const EVERY: std::time::Duration = std::time::Duration::from_secs(600);

/// What the owner said about the router's port, and what moi made of it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Kept {
    /// The owner's answer: `Some(false)` is "no, I forward it myself", not asked again.
    #[serde(default)]
    pub agreed: Option<bool>,
    /// The mapping moi made: the router it is on, and where it leads. `None`: moi made none.
    #[serde(default)]
    pub made: Option<Made>,
    /// Why the port could not be kept at the last look, and since when (seconds since 1970).
    #[serde(default)]
    pub problem: Option<(String, i64)>,
    /// The last try from outside the home: when, and what it found.
    #[serde(default)]
    pub proof: Option<Proof>,
    /// What `moi.db` held when this was loaded (`state::record`): no part of the record.
    #[serde(skip)]
    pub base: crate::state::record::Base,
}

/// A try of port [`EXTERNAL`] from outside the home ([`crate::cloudflare::reach`]).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Proof {
    pub at: i64,
    /// `Some(true)`: reached; `Some(false)`: nothing answered from outside; `None`: no try could be had.
    pub reached: Option<bool>,
    pub said: String,
    /// devbox's gateway port the forwarding leads to.
    #[serde(default)]
    pub port: u16,
}

/// How often the daemon tries the port from outside.
pub const PROVE_EVERY: i64 = 86_400;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Made {
    pub router: String,
    pub external: u16,
    pub client: String,
    pub port: u16,
}

impl Kept {
    /// How port [`EXTERNAL`] reaches devbox, from the last try from outside: whose forwarding it is
    /// and when it was last reached. `None` before a try, or when the last one did not get through
    /// (that is [`Kept::problem`]).
    pub fn reached_line(&self, zone: &crate::daemon::zone::Zone) -> Option<String> {
        let proof = self.proof.as_ref().filter(|proof| proof.reached == Some(true))?;
        let when = crate::monitors::clock(zone, proof.at);
        let whose = if self.made.is_some() {
            "moi forwards it on your router over UPnP"
        } else {
            "it is forwarded by your router, not moi"
        };
        Some(format!("port {EXTERNAL} reaches devbox: {whose}; last reached from outside at {when}"))
    }
}

pub fn kept(db: &Db) -> Kept {
    crate::state::record::load(db, SETTING, |kept: &Kept| &kept.base)
}

/// The daemon's job and `moi devbox up` both keep it: what another kept since this one was read
/// stays (`state::record::save`).
fn keep(db: &Db, kept: &Kept) {
    crate::state::record::save(db, SETTING, kept, &kept.base);
}

/// Write down what the owner answered.
pub fn answer(db: &Db, agreed: bool) {
    let mut record = kept(db);
    record.agreed = Some(agreed);
    keep(db, &record);
}

/// How the router's port stands.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// No router here offers UPnP, or this server's own address is not known.
    NoUpnp,
    /// Nothing is forwarded: the port is free to open.
    Free,
    /// Forwarded to devbox's gateway by the mapping moi made.
    Ours(Mapping),
    /// Forwarded to devbox's gateway by a mapping moi did not make: it works, and is not moi's.
    Already(Mapping),
    /// Forwarded somewhere else by something else.
    Theirs(Mapping),
    /// The router did not say.
    Unknown(String),
}

/// What a look found: the router, this server's address, and the standing.
#[derive(Debug, Clone)]
pub struct Looked {
    pub router: Option<Router>,
    pub client: String,
    pub standing: Standing,
}

/// Look at the router: whether it offers UPnP, and what it does with the port.
pub fn look(host: &Arc<dyn Host>, db: &Db, gateway_port: u16) -> Looked {
    let Some(lan) = crate::lan::look(host.as_ref()) else {
        return Looked { router: None, client: String::new(), standing: Standing::NoUpnp };
    };
    let client = lan.address.to_string();
    let gateway = lan.gateway.map(|g| g.to_string());
    let Some(router) = upnp::find(host, gateway.as_deref()) else {
        return Looked { router: None, client, standing: Standing::NoUpnp };
    };
    let made = kept(db).made;
    let standing = match router.mapping(EXTERNAL) {
        Err(why) => Standing::Unknown(why),
        Ok(None) => Standing::Free,
        Ok(Some(mapping)) => {
            let leads_here = mapping.client == client && mapping.port == gateway_port;
            let recorded = made.as_ref().is_some_and(|m| {
                m.router == router.address
                    && m.external == EXTERNAL
                    && m.client == mapping.client
                    && m.port == mapping.port
            });
            // a router that gives a description back must give moi's: one without is taken by the record
            let marked = mapping.description.is_empty() || mapping.description == DESCRIPTION;
            match (leads_here, recorded && marked) {
                (true, true) => Standing::Ours(mapping),
                (true, false) => Standing::Already(mapping),
                (false, _) => Standing::Theirs(mapping),
            }
        }
    };
    Looked { router: Some(router), client, standing }
}

/// How a mapping of somebody else's reads.
pub fn theirs(mapping: &Mapping) -> String {
    let what = if mapping.description.is_empty() { String::new() } else { format!(" (\"{}\")", mapping.description) };
    format!("{}:{}{what}", mapping.client, mapping.port)
}

/// Open the port (it is free, or moi's own and to be made again) and write it down. `why` is
/// recorded as the reason of the change; `None` for a lease that is only renewed, which changes
/// nothing the owner sees.
///
/// # Errors
/// The router refused, in its words. Nothing is written down then.
pub fn open(host: &dyn Host, db: &Db, looked: &Looked, gateway_port: u16, why: Option<&str>) -> Result<String, String> {
    let Some(router) = &looked.router else { return Err("no router here offers UPnP".to_string()) };
    if !matches!(looked.standing, Standing::Free | Standing::Ours(_)) {
        return Err(format!("port {EXTERNAL} on the router is not moi's to open"));
    }
    router.map(EXTERNAL, &looked.client, gateway_port, DESCRIPTION, LEASE)?;
    let mut record = kept(db);
    record.made = Some(Made {
        router: router.address.clone(),
        external: EXTERNAL,
        client: looked.client.clone(),
        port: gateway_port,
    });
    record.problem = None;
    keep(db, &record);
    if let Some(why) = why {
        crate::talk::changed(
            host,
            Change::new(Place::Router, format!("port {EXTERNAL} on the router ({})", router.address), why)
                .before("not forwarded")
                .after(format!(
                    "forwarded to this server ({}) port {gateway_port}, devbox's SSH, as \"{DESCRIPTION}\": opened on the router, not yet proven from outside",
                    looked.client
                ))
                .undo("`moi devbox up --no-router-port` closes it and stops keeping it"),
        );
    }
    Ok(format!(
        "the router ({}) forwards port {EXTERNAL} to this server's port {gateway_port}: opened on the router, not yet proven from outside",
        router.address
    ))
}

/// The daemon's look: the mapping moi made is there, or made again; a lease that runs out is renewed.
/// `Ok(None)`: moi keeps no port. The problem, with what to do, is written down for the screen.
pub fn keep_open(host: &Arc<dyn Host>, db: &Db, now: i64) -> Result<Option<String>, String> {
    let mut record = kept(db);
    let Some(made) = record.made.clone() else { return Ok(None) };
    let looked = look(host, db, made.port);
    let outcome = match &looked.standing {
        Standing::Ours(mapping) if mapping.lease == 0 || mapping.lease >= RENEW_BELOW => {
            Ok(format!("the router forwards port {EXTERNAL} to devbox"))
        }
        Standing::Ours(_) => {
            open(host.as_ref(), db, &looked, made.port, None).map(|said| format!("opened again: {said}"))
        }
        Standing::Free => open(
            host.as_ref(),
            db,
            &looked,
            made.port,
            Some("the router had dropped the forwarding moi made (after a restart, or a lease that ran out)"),
        )
        .map(|said| format!("opened again: {said}")),
        Standing::Already(_) => {
            Ok(format!("the router forwards port {EXTERNAL} to devbox (a mapping that is not moi's)"))
        }
        Standing::Theirs(mapping) => Err(format!(
            "port {EXTERNAL} on the router now leads to {}, which moi did not make and does not change: devbox's SSH is not reached from outside. Remove that forwarding {}; moi opens the port again by itself",
            theirs(mapping),
            crate::lan::router_page(host.as_ref())
        )),
        Standing::NoUpnp => Err(format!(
            "the router no longer lets programs open ports (UPnP), so moi cannot keep port {EXTERNAL} open: forward TCP port {EXTERNAL} to {}:{} yourself, {}, then on this server: moi devbox up --no-router-port",
            made.client,
            made.port,
            crate::lan::router_page(host.as_ref())
        )),
        Standing::Unknown(why) => Err(why.clone()),
    };
    // `open` wrote its own record
    let mut record_now = kept(db);
    record_now.problem = match &outcome {
        Ok(_) => None,
        Err(why) => Some((why.clone(), record.problem.take().map_or(now, |(_, since)| since))),
    };
    keep(db, &record_now);
    outcome.map(Some)
}

/// `moi devbox down`: the mapping moi made goes; one that is not the one written down stays.
pub fn close(host: &Arc<dyn Host>, db: &Db, dry_run: bool) -> Vec<String> {
    let record = kept(db);
    let Some(made) = record.made.clone() else {
        if !dry_run {
            db.unset_setting(SETTING);
        }
        return Vec::new();
    };
    let looked = look(host, db, made.port);
    let change = |router: &Router| {
        Change::new(
            Place::Router,
            format!("port {EXTERNAL} on the router ({})", router.address),
            "moi no longer keeps it: devbox was taken down, or you said you forward it yourself",
        )
        .before(format!("forwarded to this server ({}) port {}, by moi", made.client, made.port))
        .after("not forwarded")
        .undo("`moi devbox up --router-port` opens it again")
    };
    let line = match (&looked.standing, &looked.router) {
        (Standing::Ours(_), Some(router)) if dry_run => return vec![change(router).would()],
        (Standing::Ours(_), Some(router)) => match router.unmap(EXTERNAL) {
            Ok(()) => {
                crate::talk::changed(host.as_ref(), change(router));
                if !dry_run {
                    db.unset_setting(SETTING);
                }
                return Vec::new();
            }
            Err(why) => format!("NOT closed: {why}"),
        },
        (Standing::Free, _) => format!("port {EXTERNAL} on the router was closed already"),
        (Standing::Already(m) | Standing::Theirs(m), _) => {
            format!("port {EXTERNAL} on the router leads to {}, which is not moi's mapping: left as it is", theirs(m))
        }
        _ => format!(
            "the router does not answer over UPnP: if it still forwards port {EXTERNAL} to {}:{}, that forwarding ends by itself within a day",
            made.client, made.port
        ),
    };
    if !dry_run {
        db.unset_setting(SETTING);
    }
    vec![line]
}

/// What a try from outside found, in words for the owner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Proved {
    /// Reached from outside: what answered.
    Reached(String),
    /// Opened on the router, and no try from outside could be had: why.
    NotYet(String),
    /// moi's forwarding was accepted and nothing answered from outside: it was removed, and the
    /// forwarding to make by hand leads to `client`:`port`.
    Removed { why: String, client: String, port: u16 },
    /// A forwarding that is not moi's, and nothing answers from outside.
    Unreached(String),
}

impl Proved {
    /// The line said after `moi devbox up` and by the daemon.
    pub fn line(&self) -> String {
        match self {
            Proved::Reached(banner) if banner.is_empty() => {
                format!("port {EXTERNAL} is reached from outside your home (tried from Cloudflare)")
            }
            Proved::Reached(banner) => {
                format!("port {EXTERNAL} is reached from outside your home: {banner} answers (tried from Cloudflare)")
            }
            Proved::NotYet(why) => format!("port {EXTERNAL}: opened on the router, not yet proven ({why})"),
            Proved::Removed { why, client, port } => format!(
                "the router took moi's forwarding of port {EXTERNAL} over UPnP, but from outside nothing answers ({why}), so moi removed its forwarding: forward TCP port {EXTERNAL} to {client}:{port} on the router by hand; moi tries it from outside every day"
            ),
            Proved::Unreached(why) => format!(
                "port {EXTERNAL} is forwarded to devbox by a forwarding of yours, which is the one to keep, but from outside nothing answers ({why}): check that it leads to this server and is switched on; moi tries it from outside every day"
            ),
        }
    }
}

/// Try port [`EXTERNAL`] from outside the home, where it is meant to reach devbox: moi opened it, or
/// the owner forwards it. `None` where nothing is meant to reach it. What was found is written down;
/// nothing answering is a problem until it does, and moi's own forwarding is removed then, never a
/// forwarding of somebody else's.
pub fn prove(
    host: &Arc<dyn Host>,
    config: &crate::config::Config,
    paths: &crate::config::Paths,
    db: &Db,
    gateway_port: u16,
    now: i64,
) -> Option<Proved> {
    let record = kept(db);
    let port = record.made.as_ref().map_or(gateway_port, |m| m.port);
    let looked = look(host, db, port);
    let theirs = matches!(looked.standing, Standing::Already(_));
    if record.made.is_none() && record.agreed != Some(false) && !theirs {
        return None;
    }
    // the address the router has on the internet; without UPnP the Worker uses the one asking
    let address = looked.router.as_ref().and_then(|r| r.external_address().ok()).unwrap_or_default();
    let reach = crate::cloudflare::reach::try_from_outside(host, config, paths, db, &address, EXTERNAL);
    use crate::cloudflare::reach::Reach;
    let proved = match reach {
        Reach::Reached(banner) => Proved::Reached(banner),
        Reach::Cannot(why) => Proved::NotYet(why),
        Reach::Unreached(why) if record.made.is_some() => {
            let client = record.made.as_ref().map(|m| m.client.clone()).unwrap_or_default();
            // only moi's own forwarding goes: one of the owner's stays where it is
            close(host, db, false);
            Proved::Removed { why, client, port }
        }
        Reach::Unreached(why) => Proved::Unreached(why),
    };
    let mut after = kept(db);
    after.proof = Some(Proof {
        at: now,
        reached: match &proved {
            Proved::Reached(_) => Some(true),
            Proved::NotYet(_) => None,
            _ => Some(false),
        },
        said: proved.line(),
        port,
    });
    match &proved {
        Proved::Removed { .. } => {
            // the owner forwards it from now on: moi does not open it again, and tries it daily
            after.agreed = Some(false);
            after.problem = Some((proved.line(), now));
        }
        Proved::Unreached(_) => {
            let since = after.problem.as_ref().map_or(now, |(_, since)| *since);
            after.problem = Some((proved.line(), since));
        }
        Proved::Reached(_) => after.problem = None,
        Proved::NotYet(_) => {}
    }
    keep(db, &after);
    Some(proved)
}

/// The daemon's try from outside, once a day ([`PROVE_EVERY`]); `None` until the day is up, or where
/// nothing is meant to reach devbox.
pub fn prove_daily(
    host: &Arc<dyn Host>,
    config: &crate::config::Config,
    paths: &crate::config::Paths,
    db: &Db,
    now: i64,
) -> Option<Proved> {
    let record = kept(db);
    if record.proof.as_ref().is_some_and(|p| now - p.at < PROVE_EVERY) {
        return None;
    }
    let port = record.made.as_ref().map(|m| m.port).or(record.proof.as_ref().map(|p| p.port).filter(|p| *p > 0))?;
    prove(host, config, paths, db, port, now)
}
