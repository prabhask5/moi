//! The pieces moi keeps at Cloudflare: one tunnel per server, and for every name it serves a rule in
//! the tunnel, a DNS record to the tunnel and an Access application with a reusable policy
//! (ARCHITECTURE.md § Cloudflare (Pieces, Knowing its own)).
//!
//! Every piece carries a mark (the tunnel's and the application's name, the record's comment, the
//! policy's name) and its id is written into `moi.db`. A piece is moi's when its id is written down
//! or it carries the mark exactly; with an empty `moi.db` everything is found again by the mark and
//! nothing is made twice. Whatever carries no mark is somebody else's and is not touched here.
//!
//! Each `ensure_*` looks (`act = false`: what `status` and a plan need) or puts right (`act = true`).

use std::path::Path;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Api, ApiError, text};
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{Change, Place};

const KEY: &str = "cloudflare.pieces";
/// Held while a tunnel's rules are read, changed and written: two runs on this server take turns.
const LOCK: &str = "/run/moi-cloudflare.lock";
/// The policy's and the applications' session: one month.
pub const SESSION: &str = "720h";
pub const ONLY_ME: &str = "Only me (moi)";
/// The reusable policy that lets everybody through to a path other programs need (a Bypass).
pub const PUBLIC_API: &str = "Public API (moi)";
/// How many addresses one bypass application holds; more paths than that get a second application.
pub const DESTINATIONS: usize = 5;
/// What a tunnel answers for a name it has no rule for.
const CATCH_ALL: &str = "http_status:404";

/// A change to a tunnel's rules: the new list, and whether it differs.
type Edit<'a> = &'a dyn Fn(&[Value]) -> (Vec<Value>, bool);

thread_local! {
    /// Why the pieces are being changed on this thread: the user's answer, the command, the job.
    static BECAUSE: std::cell::RefCell<Vec<String>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// While the guard lives, what is changed at Cloudflare on this thread is recorded as done because
/// of `why` (ARCHITECTURE.md § How moi talks).
pub fn because(why: impl Into<String>) -> Because {
    BECAUSE.with(|b| b.borrow_mut().push(why.into()));
    Because(())
}

/// Ends what [`because`] began.
#[derive(Debug)]
pub struct Because(());

impl Drop for Because {
    fn drop(&mut self) {
        BECAUSE.with(|b| b.borrow_mut().pop());
    }
}

/// The reason set with [`because`], else `seen`: what moi saw.
fn reason(seen: &str) -> String {
    BECAUSE.with(|b| b.borrow().last().cloned()).unwrap_or_else(|| seen.to_string())
}

/// The undo of a piece moi made for one name: the command that takes the name away.
fn away(name: &str, ssh: bool) -> String {
    if ssh {
        "`moi ssh down` takes it away, with the SSH name".to_string()
    } else {
        format!("`moi route remove {name}` takes it away, with the name")
    }
}

/// The undo of a piece every name of moi's shares.
const SHARED: &str = "`moi uninstall` takes it away once nothing of moi's uses it";

/// The undo of a piece of moi's put back as moi made it.
const PUT_RIGHT: &str = "none needed: moi keeps its own pieces at Cloudflare as it made them, and would put it right again at its next look";

/// The undo of a rule that went: the command that makes it, by where it led.
fn rule_back(service: &str, ours: bool) -> String {
    match service.split_once("://").map(|(how, _)| how) {
        _ if !ours => "none: a copy of it is in moi's archive, to be added again at Cloudflare by hand",
        Some("ssh") => "`moi ssh up` makes it again",
        Some("http") => "`moi init app` makes it again",
        _ => "none needed: the next `moi route add` makes it again",
    }
    .to_string()
}

/// What a `want` that was found `Wrong` makes the reason say.
fn wrong_reason(how: &str) -> String {
    reason(&format!("it was not as moi made it ({how}), and moi puts its own pieces right"))
}

/// A rule of a tunnel in words: `photos.example.com → https://127.0.0.1:443`.
pub fn describe_rule(rule: &Value) -> String {
    let name = text(&rule["hostname"]);
    let name = if name.is_empty() { "every other name" } else { name };
    format!("{name} → {}", text(&rule["service"]))
}

/// A DNS record in words: `CNAME photos.example.com → … (proxied)`.
pub fn describe_record(record: &Value) -> String {
    format!(
        "{} {} → {}{}",
        text(&record["type"]),
        text(&record["name"]),
        text(&record["content"]),
        if record["proxied"] == true { " (proxied through Cloudflare)" } else { "" }
    )
}

/// The type of every Access application of moi's: a sign-in, and what is behind it as it is.
pub const SIGN_IN: &str = "self_hosted";

/// A name moi serves through the tunnel.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Route {
    pub hostname: String,
    /// Where the tunnel sends it, as cloudflared names it (`ssh://localhost:22`).
    pub service: String,
    pub zone: String,
    pub record: Option<String>,
    pub app: Option<String>,
    /// The type of the application in front of it ([`SIGN_IN`]); empty where everybody passes.
    #[serde(default)]
    pub app_kind: String,
    /// It has no rule of its own in the tunnel: its domain's two rules lead to the proxy
    /// ([`Pieces::domains`]).
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub through_proxy: bool,
    /// The applications that let everybody through to some of its paths.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub open: Vec<Open>,
}

impl Route {
    /// A public name of an app, and not the way in for SSH, which `moi ssh` alone makes and takes away.
    #[must_use]
    pub fn web(&self) -> bool {
        !self.service.starts_with("ssh://")
    }
}

/// An Access application of moi's that bypasses the sign-in for paths of a name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Open {
    /// `<App> Healthcheck (moi)`, `<App> API (moi)`.
    pub name: String,
    /// `host/path`, each.
    pub addresses: Vec<String>,
    pub id: Option<String>,
}

/// A domain whose names the tunnel hands to the reverse proxy.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Domain {
    pub name: String,
    /// The proxy's HTTPS port as the connector reaches it (`https://127.0.0.1:443`).
    pub service: String,
}

/// The record `*.<domain>` of a public domain, which `moi init` makes: the way to every name the
/// proxy answers for that has no record of its own.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Wildcard {
    pub domain: String,
    pub zone: String,
    /// moi's record.
    pub record: Option<String>,
    /// A wildcard record somebody else made stands there, and the user did not have it replaced.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub theirs: bool,
    /// When the user said, at a terminal, that it stays theirs (Unix seconds): not asked again until
    /// `moi init domain --ask-catch-all`. `None`: nobody was there to answer, so it is asked.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub said: Option<i64>,
    /// Where the copy of the record that was there before moi's is kept: put back when moi's goes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kept: Option<String>,
}

/// What `moi.db` remembers of the pieces: ids, never a secret.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pieces {
    pub account: String,
    pub tunnel: Option<String>,
    /// The user's address, which "Only me" lets in.
    pub email: Option<String>,
    pub only_me: Option<String>,
    /// The one-time PIN, when moi switched it on.
    pub otp: Option<String>,
    pub routes: Vec<Route>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub public_api: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub domains: Vec<Domain>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub wildcards: Vec<Wildcard>,
    /// What `moi.db` held when this was loaded (`state::record`): no part of the record.
    #[serde(skip)]
    pub base: crate::state::record::Base,
}

impl Pieces {
    pub fn load(db: &Db) -> Self {
        crate::state::record::load(db, KEY, |pieces: &Self| &pieces.base)
    }

    /// The daemon's look at Cloudflare and the user's commands both save it: what another saved
    /// since this one was loaded stays (`state::record::save`).
    pub fn save(&self, db: &Db) {
        crate::state::record::save(db, KEY, self, &self.base);
    }

    pub fn route(&self, hostname: &str) -> Option<&Route> {
        self.routes.iter().find(|r| r.hostname == hostname)
    }

    /// Whether something of moi's still goes through the two rules of `domain`: a public name in
    /// it, or its wildcard record.
    pub fn uses_domain(&self, domain: &str) -> bool {
        self.wildcards.iter().any(|w| w.domain == domain && !w.theirs)
            || self
                .routes
                .iter()
                .any(|r| r.through_proxy && (r.hostname == domain || r.hostname.ends_with(&format!(".{domain}"))))
    }

    /// Whether the tunnel has a use: a name, or a wildcard record that leads to it.
    pub fn uses_tunnel(&self) -> bool {
        !self.routes.is_empty() || self.wildcards.iter().any(|w| !w.theirs)
    }

    /// The route of a name, added when it is new.
    pub fn route_mut(&mut self, hostname: &str) -> &mut Route {
        let at = self.routes.iter().position(|r| r.hostname == hostname).unwrap_or_else(|| {
            self.routes.push(Route { hostname: hostname.to_string(), ..Route::default() });
            self.routes.len() - 1
        });
        &mut self.routes[at]
    }
}

/// The account, the token and whose server this is.
#[derive(Debug, Clone, Copy)]
pub struct Account<'a> {
    pub api: &'a Api,
    pub id: &'a str,
    pub server: &'a str,
}

/// What an `ensure_*` found, and with `act` did about it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Was {
    Right,
    /// Not there: made (or to be made).
    Missing,
    /// There, and not as it should be: what differs.
    Wrong(String),
}

fn said(e: ApiError) -> String {
    e.to_string()
}

pub fn tunnel_name(server: &str) -> String {
    format!("moi-{server}")
}

pub fn tunnel_target(id: &str) -> String {
    format!("{id}.cfargotunnel.com")
}

pub fn record_comment(server: &str) -> String {
    format!("moi: to the tunnel {}", tunnel_name(server))
}

pub fn app_name(domain: &str) -> String {
    format!("{domain} (moi)")
}

impl Account<'_> {
    /// Record a change made at Cloudflare.
    fn changed(&self, change: Change) {
        crate::talk::changed(self.api.host(), change);
    }

    /// What Access has of a kind. An empty list is never taken on trust: Access answers a token
    /// without its permission an empty list, so the list counts as empty only when the token may write.
    fn access(&self, kind: &str) -> Result<Vec<Value>, String> {
        let list = self.api.access(self.id, kind).map_err(said)?;
        if list.is_empty() && !self.api.may_write(&format!("/accounts/{}/access/{kind}", self.id)).map_err(said)? {
            return Err(format!(
                "Cloudflare shows this token no Access {}, as it does a token that may not see them: moi makes nothing when it cannot see what is there (`moi cloudflare status` says what the token lacks)",
                kind.replace('_', " ")
            ));
        }
        Ok(list)
    }

    // ---------------------------------------------------------------------------------------- the tunnel

    /// moi's tunnel: the one written down, else the one with this server's name whose rules
    /// Cloudflare keeps. A tunnel of that name configured on some machine is not moi's.
    pub fn find_tunnel(&self, known: Option<&str>) -> Result<Option<String>, String> {
        let name = tunnel_name(self.server);
        if let Some(id) = known {
            match self.api.tunnel(self.id, id) {
                Ok(t) if t["deleted_at"].is_null() => return Ok(Some(id.to_string())),
                Ok(_) | Err(ApiError::NotFound) => {}
                Err(e) => return Err(said(e)),
            }
        }
        let found = self.api.tunnels(self.id, Some(&name)).map_err(said)?;
        Ok(found
            .iter()
            .find(|t| text(&t["name"]) == name && text(&t["config_src"]) != "local")
            .map(|t| text(&t["id"]).to_string()))
    }

    pub fn ensure_tunnel(&self, pieces: &mut Pieces, act: bool) -> Result<Was, String> {
        if let Some(id) = self.find_tunnel(pieces.tunnel.as_deref())? {
            pieces.tunnel = Some(id);
            return Ok(Was::Right);
        }
        pieces.tunnel = None;
        if act {
            let name = tunnel_name(self.server);
            let id =
                self.api.create_tunnel(self.id, &name).map_err(|e| format!("cannot create the tunnel {name}: {e}"))?;
            self.changed(
                Change::new(Place::Cloudflare, format!("tunnel {name}"), reason("this server had no tunnel of moi's"))
                    .before("none: this server had no tunnel of moi's")
                    .after(format!("made (id {id}); Cloudflare keeps its rules, and this server connects to it"))
                    .undo("`moi uninstall` deletes it once nothing of moi's uses it"),
            );
            pieces.tunnel = Some(id);
        }
        Ok(Was::Missing)
    }

    /// Read the tunnel's rules, change them and write them. Cloudflare replaces the whole list on a
    /// write, so they are read just before it, everything that was read is sent back, and they are
    /// read once more afterwards: a rule another writer's list did not have is put again.
    fn change_rules(&self, host: &dyn Host, tunnel: &str, act: bool, change: Edit<'_>) -> Result<bool, String> {
        let mut guard = None;
        for _ in 0..30 {
            guard = host.lock(Path::new(LOCK)).map_err(|e| format!("cannot lock {LOCK}: {e}"))?;
            if guard.is_some() || !act {
                break;
            }
            host.sleep(Duration::from_secs(1));
        }
        if act && guard.is_none() {
            return Err("another moi is changing the tunnel's rules and did not finish within 30 seconds".to_string());
        }
        let cannot = |e: ApiError| format!("the tunnel's rules cannot be read: {e}");
        let mut written = false;
        for _ in 0..3 {
            let mut config = self.api.configuration(self.id, tunnel).map_err(cannot)?;
            let rules = config["ingress"].as_array().cloned().unwrap_or_default();
            let (new, changed) = change(&rules);
            if !changed || !act {
                return Ok(changed || written);
            }
            if !config.is_object() {
                config = json!({});
            }
            config["ingress"] = Value::Array(new.clone());
            self.api
                .put_configuration(self.id, tunnel, &config)
                .map_err(|e| format!("the tunnel's rules cannot be written: {e}"))?;
            self.rules_changed(tunnel, &rules, &new);
            if host.planning() {
                // a plan sent nothing that could be read once more
                return Ok(true);
            }
            written = true;
        }
        Err("the tunnel's rules keep being replaced by another writer: try again when it is done".to_string())
    }

    /// Record each rule that differs between `old` and `new`, by the name it answers for.
    fn rules_changed(&self, id: &str, old: &[Value], new: &[Value]) {
        // the tunnel by its own name at Cloudflare: the rules changed may be another tunnel's
        let tunnel = self
            .api
            .tunnel(self.id, id)
            .ok()
            .map(|t| text(&t["name"]).to_string())
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| id.to_string());
        let find = |rules: &[Value], name: &str| rules.iter().find(|r| text(&r["hostname"]) == name).cloned();
        let mut names: Vec<String> = old.iter().chain(new).map(|r| text(&r["hostname"]).to_string()).collect();
        names.dedup();
        let mut seen: Vec<String> = Vec::new();
        for name in names {
            if seen.contains(&name) {
                continue;
            }
            seen.push(name.clone());
            let (before, after) = (find(old, &name), find(new, &name));
            if before == after {
                continue;
            }
            let label = if name.is_empty() { "every other name".to_string() } else { name.clone() };
            let mut change = Change::new(
                Place::Cloudflare,
                format!("rule for {label} in the tunnel {tunnel} (where the tunnel sends a visitor of that name)"),
                reason("moi's names need it"),
            );
            // two rules that read the same differ in a setting the words leave out: said, so that
            // what changed is not shown as nothing
            let same = matches!((&before, &after), (Some(b), Some(a)) if describe_rule(b) == describe_rule(a));
            if let Some(before) = &before {
                let was = describe_rule(before);
                change =
                    change.before(if same { format!("{was}, with other settings for the connection") } else { was });
            }
            if let Some(after) = &after {
                let is = describe_rule(after);
                change =
                    change.after(if same { format!("{is}, with the settings moi gives the connection") } else { is });
            }
            let ssh = before.iter().chain(after.iter()).any(|r| text(&r["service"]).starts_with("ssh://"));
            change = change.undo(match (&before, &after) {
                _ if name.is_empty() => SHARED.to_string(),
                (Some(gone), None) => rule_back(text(&gone["service"]), tunnel == tunnel_name(self.server)),
                (Some(_), Some(_)) => PUT_RIGHT.to_string(),
                (None, _) => away(&name, ssh),
            });
            self.changed(change);
        }
    }

    /// The rule `hostname → service` in the tunnel. Whether it had to be put.
    pub fn put_rule(
        &self,
        host: &dyn Host,
        tunnel: &str,
        hostname: &str,
        service: &str,
        act: bool,
    ) -> Result<bool, String> {
        self.change_rules(host, tunnel, act, &|rules| with_rule(rules, hostname, service))
    }

    /// The two rules of a domain whose names go to the reverse proxy: the domain itself and every
    /// name below it, to the proxy's HTTPS port, with the visitor's name in the handshake
    /// ([`proxy_origin`]). Whether one had to be put or changed.
    pub fn put_domain(&self, host: &dyn Host, tunnel: &str, domain: &Domain, act: bool) -> Result<bool, String> {
        self.change_rules(host, tunnel, act, &|rules| {
            let (rules, one) = with_origin(rules, &domain.name, &domain.service, &proxy_origin());
            let (rules, two) = with_origin(&rules, &format!("*.{}", domain.name), &domain.service, &proxy_origin());
            (rules, one || two)
        })
    }

    /// A domain's two rules out of the tunnel. Whether one was there.
    pub fn remove_domain(&self, host: &dyn Host, tunnel: &str, domain: &str, act: bool) -> Result<bool, String> {
        self.change_rules(host, tunnel, act, &|rules| {
            let (rules, one) = without_rule(rules, domain);
            let (rules, two) = without_rule(&rules, &format!("*.{domain}"));
            (rules, one || two)
        })
    }

    /// The rule of `hostname` out of the tunnel. Whether it was there.
    pub fn remove_rule(&self, host: &dyn Host, tunnel: &str, hostname: &str, act: bool) -> Result<bool, String> {
        self.change_rules(host, tunnel, act, &|rules| without_rule(rules, hostname))
    }

    /// A rule as it was, back in a tunnel that no longer has one for its name.
    pub fn put_back_rule(&self, host: &dyn Host, tunnel: &str, rule: &Value) -> Result<(), String> {
        let name = text(&rule["hostname"]);
        self.change_rules(host, tunnel, true, &|rules| {
            let (mut out, changed) = with_rule(rules, name, text(&rule["service"]));
            if let Some(put) = out.iter_mut().find(|r| text(&r["hostname"]) == name).filter(|_| changed) {
                *put = rule.clone();
            }
            (out, changed)
        })
        .map(|_| ())
    }

    // ---------------------------------------------------------------------------------------- DNS

    /// The proxied CNAME of `hostname` to the tunnel. The record is moi's by its id or its comment;
    /// another record on the name is an error here (the caller asks about it first).
    pub fn ensure_record(&self, route: &mut Route, tunnel: &str, act: bool) -> Result<Was, String> {
        let records = self.api.dns_records(&route.zone, &route.hostname).map_err(said)?;
        let comment = record_comment(self.server);
        let target = tunnel_target(tunnel);
        let want = json!({ "type": "CNAME", "name": route.hostname, "content": target, "proxied": true, "ttl": 1, "comment": comment });
        let mine =
            records.iter().find(|r| Some(text(&r["id"])) == route.record.as_deref() || text(&r["comment"]) == comment);
        let Some(mine) = mine else {
            if let Some(other) = records.first() {
                return Err(format!(
                    "{} has a record that is not moi's ({} {})",
                    route.hostname,
                    text(&other["type"]),
                    text(&other["content"])
                ));
            }
            route.record = None;
            if act {
                let made = self
                    .api
                    .create_record(&route.zone, &want)
                    .map_err(|e| format!("cannot create the DNS record: {e}"))?;
                route.record = Some(text(&made["id"]).to_string());
                self.changed(
                    Change::new(
                        Place::Cloudflare,
                        format!("DNS record {}", route.hostname),
                        reason(&format!("{} had no record, and moi serves it", route.hostname)),
                    )
                    .before("none: the zone had none")
                    .after(format!("CNAME → the tunnel {} (proxied through Cloudflare)", tunnel_name(self.server)))
                    .undo(away(&route.hostname, route.service.starts_with("ssh://"))),
                );
            }
            return Ok(Was::Missing);
        };
        let id = text(&mine["id"]).to_string();
        route.record = Some(id.clone());
        let right = text(&mine["type"]) == "CNAME"
            && text(&mine["content"]).trim_end_matches('.') == target
            && mine["proxied"] == true
            && text(&mine["comment"]) == comment;
        if right {
            return Ok(Was::Right);
        }
        let how = format!("{} {}", text(&mine["type"]), text(&mine["content"]));
        if act {
            self.api.patch_record(&route.zone, &id, &want).map_err(|e| format!("cannot change the DNS record: {e}"))?;
            self.changed(
                Change::new(Place::Cloudflare, format!("DNS record {}", route.hostname), wrong_reason(&how))
                    .before(describe_record(mine))
                    .after(format!("CNAME → the tunnel {} (proxied through Cloudflare)", tunnel_name(self.server)))
                    // there is no keeping a change to it: the name is moi's, or it is given up
                    .undo(format!(
                        "{} gives the name up, record and all; then it is yours to set. A change made to it on purpose cannot be kept while {} is a name of moi's: moi puts it back",
                        if route.service.starts_with("ssh://") {
                            "`moi ssh down`".to_string()
                        } else {
                            format!("`moi route remove {}`", route.hostname)
                        },
                        route.hostname,
                    )),
            );
        }
        Ok(Was::Wrong(how))
    }

    /// What moi made for a name at Cloudflare and never noted, because it stopped or the answer was lost in
    /// between: its record, by its comment, and its applications, by their name on this name. Whatever
    /// takes a name away asks first, or it would leave them there for good.
    ///
    /// # Errors
    /// Cloudflare could not be asked.
    pub fn find_unnoted(&self, route: &mut Route) -> Result<(), String> {
        if route.record.is_none() && !route.zone.is_empty() {
            let comment = record_comment(self.server);
            let records = self.api.dns_records(&route.zone, &route.hostname).map_err(said)?;
            route.record = records.iter().find(|r| text(&r["comment"]) == comment).map(|r| text(&r["id"]).to_string());
        }
        for app in self.access("apps")? {
            let (id, name) = (text(&app["id"]).to_string(), text(&app["name"]).to_string());
            let noted = route.app.as_ref() == Some(&id) || route.open.iter().any(|o| o.id.as_ref() == Some(&id));
            if noted || !name.ends_with(" (moi)") || app_hosts(&app) != [route.hostname.to_lowercase()] {
                continue;
            }
            if name == app_name(&route.hostname) {
                route.app = Some(id);
            } else if let Some(open) = route.open.iter_mut().find(|o| o.name == name) {
                open.id = Some(id);
            } else {
                route.open.push(Open { name, addresses: app_addresses(&app), id: Some(id) });
            }
        }
        Ok(())
    }

    // ---------------------------------------------------------------------------------------- Access

    /// The address "Only me" lets in at Cloudflare, when the policy is there: how an empty `moi.db`
    /// learns it again.
    pub fn only_me_email(&self, known: Option<&str>) -> Result<Option<String>, String> {
        let policies = self.access("policies")?;
        Ok(policies
            .iter()
            .find(|p| Some(text(&p["id"])) == known || text(&p["name"]) == ONLY_ME)
            .and_then(|p| p["include"][0]["email"]["email"].as_str())
            .map(str::to_string))
    }

    /// The reusable policy "Only me": allow the user's address, for a month.
    pub fn ensure_only_me(&self, pieces: &mut Pieces, act: bool) -> Result<Was, String> {
        let email = pieces.email.clone().unwrap_or_default();
        let want = json!({ "name": ONLY_ME, "decision": "allow", "include": [{ "email": { "email": email } }], "session_duration": SESSION });
        let policies = self.access("policies")?;
        let mine =
            policies.iter().find(|p| Some(text(&p["id"])) == pieces.only_me.as_deref() || text(&p["name"]) == ONLY_ME);
        let Some(mine) = mine else {
            pieces.only_me = None;
            if act {
                let made = self
                    .api
                    .create_access(self.id, "policies", &want)
                    .map_err(|e| format!("cannot create the policy \"{ONLY_ME}\": {e}"))?;
                pieces.only_me = Some(text(&made["id"]).to_string());
                self.changed(
                    Change::new(
                        Place::Cloudflare,
                        format!("Access policy \"{ONLY_ME}\" (who may pass the sign-in in front of moi's names)"),
                        reason("moi's names need a sign-in that lets only you in"),
                    )
                    .before("none: the account had none")
                    .after(format!("only {email}, signed in for {SESSION}"))
                    .undo(SHARED),
                );
            }
            return Ok(Was::Missing);
        };
        let id = text(&mine["id"]).to_string();
        pieces.only_me = Some(id.clone());
        if ["name", "decision", "include", "session_duration"].iter().all(|k| mine[*k] == want[*k]) {
            return Ok(Was::Right);
        }
        if act {
            self.api
                .put_access(self.id, "policies", &id, &want)
                .map_err(|e| format!("cannot change the policy \"{ONLY_ME}\": {e}"))?;
            let was = mine["include"][0]["email"]["email"].as_str().unwrap_or("someone else");
            self.changed(
                Change::new(
                    Place::Cloudflare,
                    format!("Access policy \"{ONLY_ME}\""),
                    wrong_reason("it let in someone else, or for another time"),
                )
                .before(format!("{was}, for {}", text(&mine["session_duration"])))
                .after(format!("only {email}, signed in for {SESSION}"))
                .undo(PUT_RIGHT),
            );
        }
        Ok(Was::Wrong("it lets in someone else, or for another time".to_string()))
    }

    /// The reusable policy "Public API": everybody, without a sign-in. Only bypass applications
    /// for single paths carry it.
    pub fn ensure_public_api(&self, pieces: &mut Pieces, act: bool) -> Result<Was, String> {
        let want = json!({ "name": PUBLIC_API, "decision": "bypass", "include": [{ "everyone": {} }] });
        let policies = self.access("policies")?;
        let mine = policies
            .iter()
            .find(|p| Some(text(&p["id"])) == pieces.public_api.as_deref() || text(&p["name"]) == PUBLIC_API);
        let Some(mine) = mine else {
            pieces.public_api = None;
            if act {
                let made = self
                    .api
                    .create_access(self.id, "policies", &want)
                    .map_err(|e| format!("cannot create the policy \"{PUBLIC_API}\": {e}"))?;
                pieces.public_api = Some(text(&made["id"]).to_string());
                self.changed(
                    Change::new(
                        Place::Cloudflare,
                        format!("Access policy \"{PUBLIC_API}\" (lets everybody through, without a sign-in)"),
                        reason("paths that other programs call must be open to everybody"),
                    )
                    .before("none: the account had none")
                    .after("everybody, no sign-in; used only for the paths you opened")
                    .undo(SHARED),
                );
            }
            return Ok(Was::Missing);
        };
        let id = text(&mine["id"]).to_string();
        pieces.public_api = Some(id.clone());
        if ["name", "decision", "include"].iter().all(|k| mine[*k] == want[*k]) {
            return Ok(Was::Right);
        }
        if act {
            self.api
                .put_access(self.id, "policies", &id, &want)
                .map_err(|e| format!("cannot change the policy \"{PUBLIC_API}\": {e}"))?;
            self.changed(
                Change::new(
                    Place::Cloudflare,
                    format!("Access policy \"{PUBLIC_API}\""),
                    wrong_reason("it was no bypass for everybody"),
                )
                .before(format!("{} for {}", text(&mine["decision"]), mine["include"]))
                .after("everybody, no sign-in")
                .undo(PUT_RIGHT),
            );
        }
        Ok(Was::Wrong("it is no bypass for everybody".to_string()))
    }

    /// An application that lets everybody through to some paths of a name (`host/path` each), with
    /// the policy "Public API". It is moi's by its id, or by its name and first address.
    pub fn ensure_open(&self, open: &mut Open, policy: &str, act: bool) -> Result<Was, String> {
        let name = open.name.clone();
        let first = open.addresses.first().cloned().unwrap_or_default();
        let destinations: Vec<Value> = open.addresses.iter().map(|a| json!({ "type": "public", "uri": a })).collect();
        let want = json!({
            "name": name,
            "domain": first,
            "destinations": destinations,
            "type": SIGN_IN,
            "session_duration": SESSION,
            "app_launcher_visible": false,
            "policies": [{ "id": policy, "precedence": 1 }],
        });
        let apps = self.access("apps")?;
        let mine = apps.iter().find(|a| {
            Some(text(&a["id"])) == open.id.as_deref() || (text(&a["name"]) == name && text(&a["domain"]) == first)
        });
        let Some(mine) = mine else {
            open.id = None;
            if act {
                let made = self
                    .api
                    .create_access(self.id, "apps", &want)
                    .map_err(|e| format!("cannot create the Access application \"{name}\": {e}"))?;
                open.id = Some(text(&made["id"]).to_string());
                self.changed(
                    Change::new(
                        Place::Cloudflare,
                        format!("Access application \"{name}\" (paths open to everybody)"),
                        reason("you opened these paths to everybody"),
                    )
                    .before("none: the account had none")
                    .after(format!("no sign-in for {}", open.addresses.join(", ")))
                    .undo(format!(
                        "`moi route edit {} --public none` puts the sign-in back in front of these paths",
                        first.split('/').next().unwrap_or_default()
                    )),
                );
            }
            return Ok(Was::Missing);
        };
        let id = text(&mine["id"]).to_string();
        open.id = Some(id.clone());
        let policies: Vec<&str> = mine["policies"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p["id"].as_str().or(p.as_str()).unwrap_or_default())
            .collect();
        let mut have = app_addresses(mine);
        let mut wanted = open.addresses.clone();
        have.sort();
        wanted.sort();
        let mut wrong = Vec::new();
        if mine["name"] != want["name"] || mine["type"] != want["type"] {
            wrong.push("name or type");
        }
        if have != wanted {
            wrong.push("paths");
        }
        if !policy.is_empty() && policies != [policy] {
            wrong.push("policies");
        }
        if wrong.is_empty() {
            return Ok(Was::Right);
        }
        if act {
            self.api
                .put_access(self.id, "apps", &id, &want)
                .map_err(|e| format!("cannot change the Access application \"{name}\": {e}"))?;
            let mut was = app_addresses(mine);
            was.sort();
            // the same addresses before and after: what else was wrong is what changed, and is said
            let mut now = open.addresses.clone();
            now.sort();
            let other = if was == now {
                let what = wrong.join(", ");
                (format!("; its {what} not as moi makes them"), format!("; its {what} as moi makes them"))
            } else {
                (String::new(), String::new())
            };
            self.changed(
                Change::new(
                    Place::Cloudflare,
                    format!("Access application \"{name}\""),
                    wrong_reason(&wrong.join(", ")),
                )
                .before(format!("no sign-in for {}{}", was.join(", "), other.0))
                .after(format!("no sign-in for {}{}", open.addresses.join(", "), other.1))
                .undo(PUT_RIGHT),
            );
        }
        Ok(Was::Wrong(wrong.join(", ")))
    }

    /// The account's one-time PIN, the sign-in that needs nothing but the address: its id. Switched
    /// on when the account has none, and remembered as moi's.
    pub fn ensure_otp(&self, pieces: &mut Pieces, act: bool) -> Result<(String, Was), String> {
        let methods = self.access("identity_providers")?;
        if let Some(pin) = methods.iter().find(|m| text(&m["type"]) == "onetimepin") {
            return Ok((text(&pin["id"]).to_string(), Was::Right));
        }
        pieces.otp = None;
        if !act {
            return Ok((String::new(), Was::Missing));
        }
        let body = json!({ "name": "One-time PIN", "type": "onetimepin", "config": {} });
        let made = self
            .api
            .create_access(self.id, "identity_providers", &body)
            .map_err(|e| format!("cannot switch on the one-time PIN: {e}"))?;
        let id = text(&made["id"]).to_string();
        self.changed(
            Change::new(
                Place::Cloudflare,
                "Zero Trust sign-in method One-time PIN",
                reason("the account had no way to sign in by e-mail, which moi's sign-in uses"),
            )
            .before("none: the account had no way to sign in by e-mail")
            .after("switched on: Cloudflare e-mails a code to the address that signs in")
            .undo("none needed: it changes nothing until an application asks for it, and other applications of yours may use it"),
        );
        pieces.otp = Some(id.clone());
        Ok((id, Was::Missing))
    }

    /// The Access application of a name (or of a path of it, `host/path`): policy "Only me",
    /// sign-in by one-time PIN and straight to it, for a month. Without the policy's or the
    /// sign-in's id (a look before they exist) only its presence is looked at. `ssh`: it is SSH's name.
    pub fn ensure_app(
        &self,
        domain: &str,
        ssh: bool,
        known: &mut Option<String>,
        policy: &str,
        otp: &str,
        act: bool,
    ) -> Result<Was, String> {
        let name = app_name(domain);
        let want = json!({
            "name": name,
            "domain": domain,
            "type": SIGN_IN,
            "session_duration": SESSION,
            "allowed_idps": [otp],
            "auto_redirect_to_identity": true,
            "app_launcher_visible": false,
            "policies": [{ "id": policy, "precedence": 1 }],
        });
        let apps = self.access("apps")?;
        let mine = apps.iter().find(|a| {
            Some(text(&a["id"])) == known.as_deref() || (text(&a["name"]) == name && text(&a["domain"]) == domain)
        });
        let Some(mine) = mine else {
            *known = None;
            if act {
                let made = self
                    .api
                    .create_access(self.id, "apps", &want)
                    .map_err(|e| format!("cannot create the Access application \"{name}\": {e}"))?;
                *known = Some(text(&made["id"]).to_string());
                self.changed(
                    Change::new(
                        Place::Cloudflare,
                        format!("Access application \"{name}\" (the sign-in in front of {domain})"),
                        reason(&format!("{domain} is to be reached only after a sign-in")),
                    )
                    .before("none: the account had none")
                    .after(format!("a visitor of {domain} signs in first, with a code e-mailed to the allowed address"))
                    .undo(away(domain.split('/').next().unwrap_or(domain), ssh)),
                );
            }
            return Ok(Was::Missing);
        };
        let id = text(&mine["id"]).to_string();
        *known = Some(id.clone());
        let policies: Vec<&str> = mine["policies"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|p| p["id"].as_str().or(p.as_str()).unwrap_or_default())
            .collect();
        let mut wrong = Vec::new();
        for key in ["name", "domain", "type", "session_duration", "auto_redirect_to_identity"] {
            if mine[key] != want[key] {
                wrong.push(key);
            }
        }
        if !policy.is_empty() && policies != [policy] {
            wrong.push("policies");
        }
        if !otp.is_empty() && mine["allowed_idps"] != want["allowed_idps"] {
            wrong.push("allowed_idps");
        }
        if wrong.is_empty() {
            return Ok(Was::Right);
        }
        if act {
            self.api
                .put_access(self.id, "apps", &id, &want)
                .map_err(|e| format!("cannot change the Access application \"{name}\": {e}"))?;
            self.changed(
                Change::new(
                    Place::Cloudflare,
                    format!("Access application \"{name}\""),
                    wrong_reason(&wrong.join(", ")),
                )
                .before(format!("differed in: {}", wrong.join(", ")))
                .after(format!("a visitor of {domain} signs in first, as moi made it"))
                .undo(PUT_RIGHT),
            );
        }
        Ok(Was::Wrong(wrong.join(", ")))
    }

    /// What sits on a name and is not moi's: its DNS records, the Access applications that name it,
    /// and its rule in another tunnel of the account whose rules Cloudflare keeps.
    pub fn on_the_name(&self, pieces: &Pieces, zone: &str, hostname: &str) -> Result<Vec<Foreign>, String> {
        let mut found = Vec::new();
        let route = pieces.route(hostname);
        let comment = record_comment(self.server);
        for record in self.api.dns_records(zone, hostname).map_err(said)? {
            let mine = Some(text(&record["id"])) == route.and_then(|r| r.record.as_deref())
                || text(&record["comment"]) == comment;
            if !mine {
                found.push(Foreign::Record(record));
            }
        }
        for app in self.access("apps")? {
            let open = |o: &Open| {
                Some(text(&app["id"])) == o.id.as_deref()
                    || (text(&app["name"]) == o.name
                        && Some(text(&app["domain"])) == o.addresses.first().map(String::as_str))
            };
            let mine = Some(text(&app["id"])) == route.and_then(|r| r.app.as_deref())
                || (text(&app["name"]) == app_name(hostname) && text(&app["domain"]) == hostname)
                || route.is_some_and(|r| r.open.iter().any(open));
            if !mine && app_hosts(&app).iter().any(|h| h == hostname) {
                found.push(Foreign::App(app));
            }
        }
        let own = self.find_tunnel(pieces.tunnel.as_deref())?;
        for tunnel in self.api.tunnels(self.id, None).map_err(said)? {
            let id = text(&tunnel["id"]);
            if Some(id) == own.as_deref() || text(&tunnel["config_src"]) == "local" {
                continue;
            }
            let config = match self.api.configuration(self.id, id) {
                Ok(config) => config,
                Err(ApiError::NotFound) => continue,
                Err(e) => return Err(said(e)),
            };
            for rule in config["ingress"].as_array().into_iter().flatten().filter(|r| r["hostname"] == hostname) {
                found.push(Foreign::Rule {
                    tunnel: id.to_string(),
                    name: text(&tunnel["name"]).to_string(),
                    rule: rule.clone(),
                });
            }
        }
        Ok(found)
    }
}

/// Something on a name that moi did not make.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum Foreign {
    Record(Value),
    App(Value),
    Rule { tunnel: String, name: String, rule: Value },
}

impl Foreign {
    pub fn describe(&self) -> String {
        match self {
            Foreign::Record(r) => format!(
                "the DNS record {} {} → {}{}",
                text(&r["type"]),
                text(&r["name"]),
                text(&r["content"]),
                if r["proxied"] == true { " (proxied)" } else { "" }
            ),
            Foreign::App(a) => format!("the Access application \"{}\" ({})", text(&a["name"]), text(&a["type"])),
            Foreign::Rule { name, rule, .. } => {
                format!("the rule {} → {} in the tunnel {name}", text(&rule["hostname"]), text(&rule["service"]))
            }
        }
    }
}

/// The host names an Access application covers: its domain and its public destinations, without paths.
fn app_hosts(app: &Value) -> Vec<String> {
    let mut names: Vec<String> = Vec::new();
    let mut add = |v: &Value| {
        let name = text(v).trim().split('/').next().unwrap_or_default().to_lowercase();
        if !name.is_empty() && !names.contains(&name) {
            names.push(name);
        }
    };
    add(&app["domain"]);
    for domain in app["self_hosted_domains"].as_array().into_iter().flatten() {
        add(domain);
    }
    for destination in app["destinations"].as_array().into_iter().flatten() {
        if destination["type"].as_str().is_none_or(|t| t == "public") {
            add(&destination["uri"]);
        }
    }
    names
}

/// Every address (`host/path`) an Access application covers, as written.
pub fn app_addresses(app: &Value) -> Vec<String> {
    let destinations = app["destinations"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|d| d["type"].as_str().is_none_or(|t| t == "public"))
        .map(|d| &d["uri"]);
    let listed = destinations.chain(app["self_hosted_domains"].as_array().into_iter().flatten());
    let mut found: Vec<String> = Vec::new();
    for address in listed.chain([&app["domain"]]).map(|v| text(v).trim()) {
        if !address.is_empty() && !found.iter().any(|f| f == address) {
            found.push(address.to_string());
        }
    }
    found
}

/// How the connector speaks to the reverse proxy: the visitor's name in the TLS handshake, as the
/// proxy's routers and certificates are chosen by it, and no check of the certificate, which for a
/// name behind the tunnel the proxy may never have been issued (ARCHITECTURE.md § Routes, The tunnel).
pub fn proxy_origin() -> Value {
    json!({ "matchSNItoHost": true, "noTLSVerify": true })
}

/// [`with_rule`], and the rule's `originRequest` is exactly `origin`.
pub fn with_origin(rules: &[Value], hostname: &str, service: &str, origin: &Value) -> (Vec<Value>, bool) {
    let (mut out, mut changed) = with_rule(rules, hostname, service);
    if let Some(rule) = out.iter_mut().find(|r| text(&r["hostname"]) == hostname)
        && rule["originRequest"] != *origin
    {
        rule["originRequest"] = origin.clone();
        changed = true;
    }
    (out, changed)
}

/// An application as it is sent back to Cloudflare: what Cloudflare fills in itself left out, the
/// policies as links.
pub fn app_to_send(app: &Value) -> Value {
    let mut sent = app.clone();
    if let Some(fields) = sent.as_object_mut() {
        for key in ["id", "aud", "created_at", "updated_at"] {
            fields.remove(key);
        }
    }
    let links: Vec<Value> = app["policies"]
        .as_array()
        .into_iter()
        .flatten()
        .enumerate()
        .map(|(i, p)| json!({ "id": p["id"].as_str().or(p.as_str()).unwrap_or_default(), "precedence": p["precedence"].as_u64().unwrap_or(i as u64 + 1) }))
        .collect();
    sent["policies"] = Value::Array(links);
    sent
}

fn kind(rule: &Value) -> u8 {
    match text(&rule["hostname"]) {
        "" => 2,
        name if name.starts_with('*') => 1,
        _ => 0,
    }
}

/// The rules with `hostname → service` among them: exact names before wildcards, the catch-all
/// last (one is added when the tunnel has none, because Cloudflare refuses a list without it).
/// Every other rule stays as it is and where it is; a rule of the name keeps all but its service.
pub fn with_rule(rules: &[Value], hostname: &str, service: &str) -> (Vec<Value>, bool) {
    let mut out: Vec<Value> = rules.to_vec();
    let mut changed = false;
    if out.last().is_none_or(|last| kind(last) != 2) {
        out.push(json!({ "service": CATCH_ALL }));
        changed = true;
    }
    if let Some(rule) = out.iter_mut().find(|r| text(&r["hostname"]) == hostname) {
        if text(&rule["service"]) != service {
            rule["service"] = json!(service);
            changed = true;
        }
        return (out, changed);
    }
    let rule = json!({ "hostname": hostname, "service": service });
    // in front of the first rule that must come after it
    let at = out.iter().position(|r| kind(r) > kind(&rule)).unwrap_or(out.len());
    out.insert(at, rule);
    (out, true)
}

pub fn without_rule(rules: &[Value], hostname: &str) -> (Vec<Value>, bool) {
    let out: Vec<Value> = rules.iter().filter(|r| text(&r["hostname"]) != hostname).cloned().collect();
    let changed = out.len() != rules.len();
    (out, changed)
}
