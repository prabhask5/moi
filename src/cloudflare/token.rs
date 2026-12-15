//! The one API token: what it must be allowed to do, the link that opens Cloudflare's "create
//! token" page with all of it filled in, the trial that names what a token lacks, and the question
//! that is asked when a command needs the token (ARCHITECTURE.md § Cloudflare (The token)).

use std::sync::Arc;

use super::{Api, ApiError, Zone};
use crate::config::{Loaded, Paths, Secret};
use crate::error::Error;
use crate::host::Host;
use crate::talk::{Question, Steps};

/// The secret the token is kept as, and what `[cloudflare] api_token` refers to.
pub const SECRET: &str = "cloudflare_api_token";

/// One permission of the token, in the words of Cloudflare's page.
#[derive(Debug, PartialEq, Eq)]
pub struct Permission {
    pub name: &'static str,
    /// What the template link calls it (`permissionGroupKeys`).
    key: &'static str,
    kind: &'static str,
    pub why: &'static str,
    /// Needed for public names (the group `domain`, `moi route add`, `moi ssh up`); the others only
    /// for moi's buckets (the group `r2`).
    pub now: bool,
}

const fn permission(
    name: &'static str,
    key: &'static str,
    kind: &'static str,
    why: &'static str,
    now: bool,
) -> Permission {
    Permission { name, key, kind, why, now }
}

/// What a run needs the token for: the permissions it asks for, and nothing else (ARCHITECTURE.md §
/// Cloudflare (The token)). `moi init <group>` and every command that needs the token pass theirs;
/// `moi init` alone passes those of every group it sets up or keeps using.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Scope {
    /// `moi init domain`: the zone, its records, the tunnel and the sign-in in front of names.
    Domain,
    /// `moi route add`: the same as the domain.
    Route,
    /// `moi ssh up`: the same as the domain.
    Ssh,
    /// `moi init r2`, `moi cloudflare r2`: the buckets and their usage.
    R2,
    /// `moi devbox up`: the record of the devbox's name.
    Devbox,
    /// Everything moi uses.
    All,
}

const NAMES: [&Permission; 5] = [&ZONE, &DNS, &TUNNEL, &ACCESS, &ACCESS_ORG];
const BUCKETS: [&Permission; 2] = [&R2, &ANALYTICS];
const RECORD: [&Permission; 3] = [&ZONE, &DNS, &WORKERS];

impl Scope {
    /// The permissions it needs.
    pub fn permissions(self) -> &'static [&'static Permission] {
        match self {
            Self::Domain | Self::Route | Self::Ssh => &NAMES,
            Self::R2 => &BUCKETS,
            Self::Devbox => &RECORD,
            Self::All => &PERMISSIONS,
        }
    }

    /// Its word in the token's name (`moi (atlas): r2`) and next to what a token lacks for it.
    pub fn word(self) -> Option<&'static str> {
        match self {
            Self::Domain => Some("domain"),
            Self::Route => Some("route"),
            Self::Ssh => Some("ssh"),
            Self::R2 => Some("r2"),
            Self::Devbox => Some("devbox"),
            Self::All => None,
        }
    }

    /// The command that sets it up, and asks for the token's permissions for it.
    pub fn command(self) -> &'static str {
        match self {
            Self::Domain => "moi init domain",
            Self::Route => "moi route add",
            Self::Ssh => "moi ssh up",
            Self::R2 => "moi init r2",
            Self::Devbox => "moi devbox up",
            Self::All => "moi init",
        }
    }
}

/// The permissions `scopes` need together, in the order of Cloudflare's page.
pub fn needed(scopes: &[Scope]) -> Vec<&'static Permission> {
    PERMISSIONS.iter().copied().filter(|p| scopes.iter().any(|s| s.permissions().contains(p))).collect()
}

/// The group of `moi init` a permission is for: what a lack is marked with.
pub fn group_of(permission: &Permission) -> &'static str {
    if permission == &WORKERS {
        "devbox"
    } else if permission.now {
        "domain"
    } else {
        "r2"
    }
}

/// The name a token for `scopes` gets: `moi (atlas)` for everything, `moi (atlas): r2` for one part.
pub fn token_name(server: &str, scopes: &[Scope]) -> String {
    let mut words: Vec<&str> = Vec::new();
    for word in scopes.iter().filter_map(|s| s.word()) {
        if !words.contains(&word) {
            words.push(word);
        }
    }
    if scopes.contains(&Scope::All) || words.is_empty() || needed(scopes).len() == PERMISSIONS.len() {
        format!("moi ({server})")
    } else {
        format!("moi ({server}): {}", words.join(", "))
    }
}

pub const ZONE: Permission = permission("Zone → Zone → Read", "zone", "read", "finding your domain", true);
pub const DNS: Permission = permission("Zone → DNS → Edit", "dns", "edit", "the records of the names moi serves", true);
pub const TUNNEL: Permission =
    permission("Account → Cloudflare Tunnel → Edit", "argotunnel", "edit", "this server's tunnel and its rules", true);
pub const ACCESS: Permission = permission(
    "Account → Access: Apps and Policies → Edit",
    "access",
    "edit",
    "the sign-in in front of every name",
    true,
);
pub const ACCESS_ORG: Permission = permission(
    "Account → Access: Organizations, Identity Providers, and Groups → Edit",
    "access_acct",
    "edit",
    "seeing the Zero Trust organisation, and switching on the one-time PIN",
    true,
);
pub const R2: Permission =
    permission("Account → Workers R2 Storage → Edit", "workers_r2", "edit", "moi's two buckets", false);
pub const ANALYTICS: Permission = permission(
    "Account → Account Analytics → Read",
    "account_analytics",
    "read",
    "R2's usage, to stay inside the free limits",
    false,
);
pub const WORKERS: Permission = permission(
    "Account → Workers Scripts → Edit",
    "workers_scripts",
    "edit",
    "a small Worker that tries devbox's SSH port from outside your home",
    false,
);
pub const PERMISSIONS: [&Permission; 8] = [&ZONE, &DNS, &TUNNEL, &ACCESS, &ACCESS_ORG, &R2, &ANALYTICS, &WORKERS];

/// Cloudflare's "create token" page with every permission filled in (its documented template
/// link: developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template/). A key
/// the page does not know is left out by it without a word, so the steps list them all.
pub fn link(server: &str) -> String {
    link_for(server, &[Scope::All])
}

/// The same page with only what `scopes` need filled in, and the token named after them.
pub fn link_for(server: &str, scopes: &[Scope]) -> String {
    let keys: Vec<String> =
        needed(scopes).iter().map(|p| format!("{{\"key\":\"{}\",\"type\":\"{}\"}}", p.key, p.kind)).collect();
    format!(
        "https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys={}&accountId=%2A&zoneId=all&name={}",
        crate::net::encode(&format!("[{}]", keys.join(","))),
        crate::net::encode(&token_name(server, scopes))
    )
}

/// The page where the owner's API tokens are listed: short enough to type on a phone.
pub const TOKENS_PAGE: &str = "https://dash.cloudflare.com/profile/api-tokens";

/// The permissions, one a line, with what each is for.
pub fn permissions() -> String {
    PERMISSIONS.iter().map(|p| format!("  {}  ({})\n", p.name, p.why)).collect()
}

impl Permission {
    /// The three choices of its row on Cloudflare's page: "Account", "Cloudflare Tunnel", "Edit".
    pub fn row(&self) -> (&'static str, &'static str, &'static str) {
        let mut parts = self.name.split(" → ");
        let scope = parts.next().unwrap_or_default();
        let group = parts.next().unwrap_or_default();
        let level = parts.next().unwrap_or_default();
        (scope, group, level)
    }

    /// The row in words: `Account · Cloudflare Tunnel · Edit (this server's tunnel …)`.
    fn choose(&self) -> String {
        let (scope, group, level) = self.row();
        format!("{scope} · {group} · {level} (for {})", self.why)
    }
}

fn by_name(name: &str) -> Option<&'static Permission> {
    PERMISSIONS.iter().copied().find(|p| p.name == name)
}

/// The steps to make a token for moi at Cloudflare: by hand from the short address first, the long
/// link that fills everything in as the other way.
pub fn new_token(server: &str) -> Steps {
    new_token_for(server, &[Scope::All])
}

/// The steps to make a token with what `scopes` need, named after them (`moi (atlas): r2`).
pub fn new_token_for(server: &str, scopes: &[Scope]) -> Steps {
    let wanted = needed(scopes);
    let named = token_name(server, scopes);
    let rows: Vec<String> = wanted.iter().map(|p| p.choose()).collect();
    let check = "moi tries the token at once on everything it must be allowed to do (reads, and writes Cloudflare refuses because they are empty: nothing changes while it tries).";
    let fails = "moi names the permission that is missing. Add it to the same token (⋯ next to it → Edit → + Add more → Continue to summary → Update token) and type the same value again: an edit keeps the value.";
    let uses: Vec<String> = wanted.iter().map(|p| p.why.to_string()).collect();
    let by_hand = Steps::new(format!("At Cloudflare: make an API token called \u{201c}{named}\u{201d}"), check, fails)
        .why(format!(
            "moi makes and keeps this server's things at Cloudflare with this one token; for this run: {}. Everything it uses is on Cloudflare's free plan.",
            uses.join("; ")
        ))
        .open("My Profile → API Tokens", TOKENS_PAGE)
        .step(format!("Click Create token. Token name: {named}. Then, below the templates, click Start from scratch."))
        .step(format!(
            "Under Permissions, make one row for each of these, choosing the three parts of the row in this order (+ Add more gives the next row):\n{}",
            rows.iter().map(|r| format!("- {r}")).collect::<Vec<_>>().join("\n")
        ))
        .step("Under Account Resources: Include · All accounts (or only the account your domain is in). Under Zone Resources: Include · All zones, or Specific zone · your domain.")
        .careful(
            "Click Continue to summary, then Create token, and copy the value Cloudflare shows.",
            "Cloudflare shows the value only this once. If it is lost, ⋯ → Roll → Confirm on the token makes a new one (the old value stops working).",
        );
    // the link's own way can go wrong in its own way: a row the page left out
    let filled = Steps::new(
        "At Cloudflare: the same page with these permissions filled in",
        "paste the value at the question below: moi tries it at once on everything the rows above allow, and nothing changes while it tries.",
        "moi names the permission that is missing: the page the link opens leaves out without a word a row it does not know. Add that row to the same token (⋯ next to it → Edit → + Add more → Continue to summary → Update token) and paste the same value again.",
    )
        .at("Open this link in a browser and sign in to Cloudflare (it is long: on a phone, copy all of it, or type dash.cloudflare.com/profile/api-tokens and make the rows by hand as above):", link_for(server, scopes))
        .step("Check that all the permissions above are listed (the page leaves out without a word one it does not know: add that one with + Add more), then Continue to summary → Create token, and copy the value.");
    by_hand.instead(filled)
}

/// Where the token is made and what it may do: said wherever a token is asked for.
pub fn howto(server: &str) -> String {
    new_token(server).render(crate::talk::width())
}

/// What Cloudflare tells a token about itself: its name only when it may read API tokens.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Identity {
    pub name: Option<String>,
    /// `active`, `disabled` or `expired`.
    pub status: String,
}

/// Ask Cloudflare about the token: verify it, then try to read its name (which needs User → API
/// Tokens → Read, so most tokens moi has cannot learn it).
pub fn identity(api: &Api) -> Result<Identity, ApiError> {
    let verified = api.call("GET", "/user/tokens/verify", None)?;
    let id = super::text(&verified["id"]).to_string();
    let name = if id.is_empty() {
        None
    } else {
        api.call("GET", &format!("/user/tokens/{id}"), None)
            .ok()
            .map(|t| super::text(&t["name"]).to_string())
            .filter(|n| !n.is_empty())
    };
    Ok(Identity { name, status: super::text(&verified["status"]).to_string() })
}

/// How the owner finds the token on Cloudflare's list: by its name when Cloudflare told it, else by
/// the name moi's link gives and by what it may do.
pub fn recognise(identity: &Identity, trial: &Trial, server: &str) -> String {
    match &identity.name {
        Some(name) => format!("the token called \u{201c}{name}\u{201d}"),
        None => {
            let has = if trial.has.is_empty() {
                String::new()
            } else {
                format!("; otherwise it is the one whose permissions list {}", trial.has.join(", "))
            };
            format!(
                "moi's token (Cloudflare tells a token its own name only when it may read API tokens): made from moi's link it is called \u{201c}moi ({server})\u{201d}{has}"
            )
        }
    }
}

/// The steps to give the token moi has what it lacks, keeping its value: the simplest way, so it
/// comes first; a new token is the other way.
pub fn add_permissions(server: &str, which: &str, lacks: &[&'static str], domain: Option<&str>) -> Steps {
    add_permissions_for(server, which, lacks, domain, &[Scope::All])
}

/// Like [`add_permissions`], with a new token for `scopes` as the other way.
pub fn add_permissions_for(
    server: &str,
    which: &str,
    lacks: &[&'static str],
    domain: Option<&str>,
    scopes: &[Scope],
) -> Steps {
    let missing: Vec<&Permission> = lacks.iter().filter_map(|name| by_name(name)).collect();
    let rows: Vec<String> = missing.iter().map(|p| format!("- {}", p.choose())).collect();
    let one = missing.len() == 1;
    let title = format!(
        "At Cloudflare: give the token moi has {} (its value stays the same)",
        if one { "one more permission".to_string() } else { format!("{} more permissions", missing.len()) }
    );
    let zone = domain.map_or_else(|| "your domain".to_string(), str::to_string);
    let mut steps = Steps::new(
        title,
        "press Enter at the question below: moi keeps the value it has and tests the token again, on everything this run needs it for.",
        format!(
            "Cloudflare can take a minute to apply an edit: press Enter once more. If moi still names a permission, check that its row says exactly what is above (Edit, not Read), that Account Resources include the account {zone} is in, and Zone Resources include {zone}."
        ),
    )
    .why(missing.iter().map(|p| format!("moi needs {} for {}.", p.name, p.why)).collect::<Vec<_>>().join(" "))
    .open("My Profile → API Tokens", TOKENS_PAGE)
    .step(format!("In the list of User API Tokens, find {which}."))
    .careful(
        "Click ⋯ (three dots) at the end of its row, then Edit.",
        "not Roll: Roll makes a new value, and the one moi has stops working at once. Edit keeps the value.",
    )
    .step(format!(
        "Under Permissions, click + Add more, and choose the three parts of the new row in this order{}:\n{}",
        if one { "" } else { " (one row for each)" },
        rows.join("\n")
    ));
    if missing.iter().any(|p| p.row().0 == "Zone") {
        steps = steps.step(format!("Under Zone Resources: Include · Specific zone · {zone}, or Include · All zones."));
    }
    steps =
        steps.step("Click Continue to summary, check that the new permission is in the list, then click Update token.");
    steps.instead(new_token_for(server, scopes))
}

/// What a trial of the token found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trial {
    /// The zone of the domain, when the token sees it.
    pub zone: Option<Zone>,
    /// What it lacks of what public names need ([`Scope::Domain`]). [`Trial::missing`] is
    /// everything it lacks; [`Trial::why_not_for`] says it for a run.
    pub lacks: Vec<&'static str>,
    /// What it lacks of what moi's buckets need ([`Scope::R2`]).
    pub later: Vec<&'static str>,
    /// What it was tried on and may do.
    pub has: Vec<&'static str>,
}

impl Trial {
    /// Everything the token lacks, whatever needs it, in the order of Cloudflare's page.
    pub fn missing(&self) -> Vec<&'static Permission> {
        PERMISSIONS.iter().copied().filter(|p| self.lacks.contains(&p.name) || self.later.contains(&p.name)).collect()
    }

    /// What it lacks of what `scopes` need.
    pub fn lacks_for(&self, scopes: &[Scope]) -> Vec<&'static str> {
        let wanted = needed(scopes);
        self.missing().into_iter().filter(|p| wanted.contains(p)).map(|p| p.name).collect()
    }

    /// Everything it lacks, each marked with what needs it: `Account → … → Edit (for r2)`.
    pub fn marked(&self) -> Vec<String> {
        self.missing().iter().map(|p| format!("{} (for {})", p.name, group_of(p))).collect()
    }

    /// The sentence for what is lacking of what `scopes` need, `None` when nothing is. What it lacks
    /// for something else is said too, marked with what needs it, so that one edit at Cloudflare can
    /// add it all.
    pub fn why_not_for(&self, scopes: &[Scope], name: Option<&str>) -> Option<String> {
        let lacks = self.lacks_for(scopes);
        if lacks.is_empty() {
            return None;
        }
        let zone = match (&self.zone, name) {
            (None, Some(name)) if lacks.contains(&ZONE.name) => {
                format!(
                    " (it does not see the zone of {name}: is it among the token's Zone Resources, and in this account?)"
                )
            }
            (None, None) if lacks.contains(&ZONE.name) => " (it sees no zone at all)".to_string(),
            _ => String::new(),
        };
        let wanted = needed(scopes);
        let marked = |p: &&Permission| {
            let words: Vec<&str> =
                scopes.iter().filter(|s| s.permissions().contains(p)).filter_map(|s| s.word()).collect();
            let word = if words.is_empty() { group_of(p).to_string() } else { words.join(", ") };
            format!("{} (for {word})", p.name)
        };
        let missing = self.missing();
        let (now, other): (Vec<&&Permission>, Vec<&&Permission>) = missing.iter().partition(|p| wanted.contains(p));
        let mut said =
            format!("the token lacks {}{zone}", now.iter().map(|p| marked(p)).collect::<Vec<_>>().join(", and "));
        if !other.is_empty() {
            said.push_str(&format!(
                "; it also lacks {}, which this run does not need",
                other.iter().map(|p| format!("{} (for {})", p.name, group_of(p))).collect::<Vec<_>>().join(", and ")
            ));
        }
        Some(said)
    }

    /// The sentence for what is lacking of what public names need, `None` when nothing is.
    pub fn why_not(&self, name: Option<&str>) -> Option<String> {
        if self.lacks.is_empty() {
            return None;
        }
        let zone = match (&self.zone, name) {
            (None, Some(name)) => {
                format!(
                    " (it does not see the zone of {name}: is it among the token's Zone Resources, and in this account?)"
                )
            }
            (None, None) => " (it sees no zone at all)".to_string(),
            _ => String::new(),
        };
        Some(format!("the token lacks {}{zone}", self.lacks.join(", and ")))
    }
}

/// Try the token on everything it has to be allowed to do, for the zone of `name` (a domain or a
/// host name in it; without one, the first zone the token sees). Reads, and writes that Cloudflare
/// must refuse ([`Api::may_write`]): nothing changes.
pub fn try_it(host: &Arc<dyn Host>, api: &Api, token: &Secret, name: Option<&str>) -> Result<Trial, ApiError> {
    api.call("GET", "/user/tokens/verify", None)?;
    let mut trial = Trial::default();
    let zone = match name {
        Some(name) => api.zone(name),
        None => api.zones().map(|zones| zones.into_iter().next()),
    };
    trial.zone = match zone {
        Ok(Some(zone)) => {
            trial.has.push(ZONE.name);
            Some(zone)
        }
        Ok(None) => None,
        Err(ApiError::Forbidden) => None,
        Err(e) => return Err(e),
    };
    // without the zone the account is the first the token sees
    let account = match &trial.zone {
        Some(zone) => zone.account.clone(),
        None => {
            trial.lacks.push(ZONE.name);
            let accounts = api.call("GET", "/accounts", None).unwrap_or_default();
            super::text(&accounts[0]["id"]).to_string()
        }
    };
    let mut lacking = |permission: &'static Permission, path: String| -> Result<(), ApiError> {
        if api.may_write(&path)? {
            trial.has.push(permission.name);
        } else if permission.now {
            trial.lacks.push(permission.name);
        } else {
            trial.later.push(permission.name);
        }
        Ok(())
    };
    if let Some(zone) = &trial.zone {
        lacking(&DNS, format!("/zones/{}/dns_records", zone.id))?;
    }
    if account.is_empty() {
        trial.lacks.extend([TUNNEL.name, ACCESS.name, ACCESS_ORG.name]);
        return Ok(trial);
    }
    lacking(&TUNNEL, format!("/accounts/{account}/cfd_tunnel"))?;
    lacking(&ACCESS, format!("/accounts/{account}/access/policies"))?;
    lacking(&ACCESS_ORG, format!("/accounts/{account}/access/identity_providers"))?;
    lacking(&R2, format!("/accounts/{account}/r2/buckets"))?;
    // Workers are made with a PUT, which an empty body cannot try: reading the list is the trial
    match api.call("GET", &format!("/accounts/{account}/workers/scripts"), None) {
        Err(ApiError::Forbidden) => trial.later.push(WORKERS.name),
        Err(ApiError::Unauthorized) => return Err(ApiError::Unauthorized),
        _ => trial.has.push(WORKERS.name),
    }
    // a read cannot be asked for with a write: the usage query itself is the trial
    if super::r2::usage(host, &account, token.expose()).is_err_and(|why| why.contains("query failed")) {
        trial.later.push(ANALYTICS.name);
    } else {
        trial.has.push(ANALYTICS.name);
    }
    Ok(trial)
}

/// The token that is stored: `[cloudflare] api_token`, else the secret by its usual name. The one
/// place moi reads the token (docs/sources.md): a server whose token is a stored secret with no
/// `[cloudflare]` line, as `moi init domain` once left it, has its token everywhere.
pub fn stored(host: &dyn Host, loaded: &Loaded) -> Option<Secret> {
    of(host, &loaded.config, &loaded.paths)
}

/// [`stored`], where the configuration and its files are held apart (the daemon, a backup, verify).
pub fn of(host: &dyn Host, config: &crate::config::Config, paths: &Paths) -> Option<Secret> {
    config.cloudflare.api_token.clone().or_else(|| crate::config::secret_named(host, paths, SECRET))
}

/// Where the token is stored as a secret, `moi.toml` says so ([`write_section`]): called where moi
/// stored it or found it stored, and nothing writes the section after. Nothing is written without a
/// `moi.toml` or without the secret.
///
/// # Errors
/// `moi.toml` could not be changed.
pub fn kept(host: &dyn Host, paths: &Paths) -> Result<(), Error> {
    if !host.exists(&paths.config) || crate::config::secret_named(host, paths, &secret_name(host, paths)).is_none() {
        return Ok(());
    }
    write_section(host, paths, None).map_err(Error::Usage)
}

/// What the token is called among the secrets.
pub fn secret_name(host: &dyn Host, paths: &Paths) -> String {
    crate::secret::name_for(host, paths, "cloudflare.api_token", SECRET)
}

/// What the owner types to leave the token as it is for now.
pub const SKIP: &str = "skip";

/// Ask for the token until one may do what `scopes` need, and store it. The stored token is tested
/// first, every time: good enough, it is returned without a question. Not good enough, the steps
/// first give that token what it lacks, which keeps its value, and Enter tests it again, as often
/// as the owner likes; a new token from a link with only what `scopes` need is the other way.
/// `why` says what the token is needed for. `None`: no terminal, nobody answered, or the owner left
/// it (Enter with no token stored, or `skip`).
pub fn request_for(
    host: &Arc<dyn Host>,
    paths: &Paths,
    server: &str,
    name: Option<&str>,
    why: &str,
    scopes: &[Scope],
) -> Result<Option<(Secret, Trial)>, Error> {
    let key = secret_name(host.as_ref(), paths);
    let mut said = format!("{why}.");
    loop {
        let stored = crate::config::secret_named(host.as_ref(), paths, &key);
        // the stored one first, every time: after an edit at Cloudflare it may do what it lacked
        let found = stored.as_ref().map(|token| (token.clone(), test(host, token, name, scopes)));
        if let Some((token, Tested::Good(trial))) = &found {
            return Ok(Some((token.clone(), trial.clone())));
        }
        if !host.at_terminal() {
            return Ok(None);
        }
        let question = match &found {
            None => missing_question(paths, server, &key, &said, scopes),
            Some((_, tested)) => stored_question(paths, server, name, &key, &said, scopes, tested),
        };
        let Some(typed) = crate::talk::ask_line(host.as_ref(), &question) else { return Ok(None) };
        if typed.eq_ignore_ascii_case(SKIP) || (typed.is_empty() && stored.is_none()) {
            return Ok(None);
        }
        if typed.is_empty() {
            said = format!("{why}. Tested again just now:");
            continue;
        }
        let token = Secret::new(typed);
        match test(host, &token, name, scopes) {
            Tested::Good(trial) => {
                crate::secret::set(host.as_ref(), paths, &key, token.expose())?;
                crate::talk::changed(
                    host.as_ref(),
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("secret {key} in {}", paths.secrets.display()),
                        "the token typed passed moi's trial",
                    )
                    .before(if stored.is_some() { "the token before (not shown)" } else { "none" })
                    .after("the token typed (not shown)")
                    .undo(format!("`moi secret set {key}` puts another value in its place")),
                );
                return Ok(Some((token, trial)));
            }
            Tested::Lacks { why: refused, .. } | Tested::Refused(refused) => {
                said = format!("{why}. The token typed does not work: {refused}.");
            }
        }
    }
}

/// What a test of a token for a run found.
#[derive(Debug, Clone)]
pub enum Tested {
    /// It may do what the run needs.
    Good(Trial),
    /// It works and lacks something the run needs: `why` says what, marked with what needs it.
    Lacks { identity: Identity, trial: Trial, why: String },
    /// Cloudflare does not take it, or could not be asked.
    Refused(String),
}

/// Test `token` on everything, for what `scopes` need.
pub fn test(host: &Arc<dyn Host>, token: &Secret, name: Option<&str>, scopes: &[Scope]) -> Tested {
    let api = Api::new(host, token.clone());
    match try_it(host, &api, token, name) {
        Ok(trial) => match trial.why_not_for(scopes, name) {
            None => Tested::Good(trial),
            Some(why) => Tested::Lacks { identity: identity(&api).unwrap_or_default(), trial, why },
        },
        Err(ApiError::Unauthorized) => {
            Tested::Refused("Cloudflare does not accept it (it was deleted, rolled or has expired)".to_string())
        }
        Err(e) => Tested::Refused(e.to_string()),
    }
}

/// The question when no token is stored: the steps to make one for `scopes`.
fn missing_question(paths: &Paths, server: &str, key: &str, said: &str, scopes: &[Scope]) -> Question {
    let place = paths.secrets.display();
    Question::secret(
        "A Cloudflare API token for moi",
        "Cloudflare API token:",
        "nothing is stored and nothing changes at Cloudflare; what needs the token is left open, and moi says which.",
    )
    .after_steps(new_token_for(server, scopes))
    .now(format!("{said} moi has no Cloudflare API token on this server."))
    .yes(format!("moi tests the token, and only when it works keeps it as the secret {key} in {place}."))
    .undo(format!("`moi secret unset {key}` forgets it; the token itself is deleted at {TOKENS_PAGE} (⋯ → Delete)."))
}

/// The question when the stored token is not good enough: what it is and what it may do, the steps
/// to give it exactly what this run lacks (a new token for the run the other way), and what Enter,
/// a typed value and `skip` do.
fn stored_question(
    paths: &Paths,
    server: &str,
    name: Option<&str>,
    key: &str,
    said: &str,
    scopes: &[Scope],
    tested: &Tested,
) -> Question {
    let place = paths.secrets.display();
    let (now, steps) = match tested {
        Tested::Lacks { identity, trial, why } => {
            let which = recognise(identity, trial, server);
            let can = if trial.has.is_empty() { "nothing moi needs".to_string() } else { trial.has.join(", ") };
            let lacks = trial.lacks_for(scopes);
            let zone = name.or(trial.zone.as_ref().map(|z| z.name.as_str()));
            (
                format!("{said} The token moi has: {which}. It may: {can}. But {why}."),
                add_permissions_for(server, &which, &lacks, zone, scopes),
            )
        }
        Tested::Refused(refused) => (
            format!("{said} The token moi has does not work: {refused}. A new value is needed."),
            new_token_for(server, scopes),
        ),
        Tested::Good(_) => {
            (format!("{said} The token moi has may do what this run needs."), new_token_for(server, scopes))
        }
    };
    Question::secret(
        "The Cloudflare API token moi has",
        format!("Cloudflare API token (Enter: test the one moi has again; {SKIP}: leave it for now):"),
        "moi tests the token it has again, and asks again while it still lacks something: after an Edit at Cloudflare its value is the same, so nothing needs typing.",
    )
    .after_steps(steps)
    .now(now)
    .yes(format!(
        "moi tests the token typed and, when it works, keeps it as the secret {key} in {place} instead of the one there. {SKIP}: nothing changes, and what needs the token is left open. Cloudflare shows a token's value only when it is made or rolled; the one moi has is in that file (`sudo grep {key} {place}` shows it)."
    ))
    .undo(format!("`moi secret set {key}` puts another value in its place."))
}

/// `[cloudflare]` in `moi.toml`: the domain and the reference to the token. A section that is there
/// is the owner's and keeps what it holds; it gains only the lines it lacks (`domain` where one is
/// given, `api_token = "secret:cloudflare_api_token"`), so that the file says where the token is
/// (docs/sources.md). Called wherever moi stores the token, and by what makes a domain moi's.
pub fn write_section(host: &dyn Host, paths: &Paths, domain: Option<&str>) -> Result<(), String> {
    use crate::init::edit;
    let before =
        host.read_to_string(&paths.config).map_err(|e| format!("cannot read {}: {e}", paths.config.display()))?;
    let key = secret_name(host, paths);
    let reference = toml::Value::String(format!("secret:{key}")).to_string();
    let domain = domain.filter(|d| !d.is_empty());
    let (after, what) = if edit::section(&before, "cloudflare") == before {
        let mut after = before.clone();
        let mut what = Vec::new();
        if let Some(d) = domain.filter(|_| edit::has(&before, "cloudflare", "domain").is_none()) {
            after = edit::set(&after, "cloudflare", "domain", &toml::Value::String(d.to_string()).to_string());
            what.push(format!("domain = {d}"));
        }
        if edit::has(&before, "cloudflare", "api_token").is_none() {
            after = edit::set(&after, "cloudflare", "api_token", &reference);
            what.push(format!("the token as the secret {key}"));
        }
        if what.is_empty() {
            return Ok(());
        }
        (after, what.join(", "))
    } else {
        let gap = if before.is_empty() || before.ends_with("\n\n") {
            ""
        } else if before.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        let domain_line =
            domain.map(|d| format!("domain = {}\n", toml::Value::String(d.to_string()))).unwrap_or_default();
        (
            format!(
                "{before}{gap}# Written by moi: the Cloudflare account this server uses (`moi cloudflare status`).\n[cloudflare]\n{domain_line}api_token = {reference}\n"
            ),
            match domain {
                Some(d) => format!("domain = {d}, the token as the secret {key}"),
                None => format!("the token as the secret {key}"),
            },
        )
    };
    edit::write(host, paths, &before, &after).map_err(|e| e.to_string())?;
    let back = crate::undo::keep_text(host, &crate::undo::archive(host, paths), &paths.config, &before);
    crate::talk::changed(
        host,
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("[cloudflare] in {}", paths.config.display()),
            match domain {
                Some(d) => format!("the API token works for {d}"),
                None => "moi keeps the Cloudflare API token: the file now says where it is".to_string(),
            },
        )
        .after(what)
        .undo(back),
    );
    Ok(())
}
