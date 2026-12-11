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
    /// Needed whatever moi does at Cloudflare; the others only once moi has buckets
    /// (`cloudflare::r2`), and a token without them is only told so until then.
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
pub const PERMISSIONS: [&Permission; 7] = [&ZONE, &DNS, &TUNNEL, &ACCESS, &ACCESS_ORG, &R2, &ANALYTICS];

/// Cloudflare's "create token" page with every permission filled in (its documented template
/// link: developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template/). A key
/// the page does not know is left out by it without a word, so the steps list them all.
pub fn link(server: &str) -> String {
    let keys: Vec<String> =
        PERMISSIONS.iter().map(|p| format!("{{\"key\":\"{}\",\"type\":\"{}\"}}", p.key, p.kind)).collect();
    format!(
        "https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys={}&accountId=%2A&zoneId=all&name={}",
        crate::net::encode(&format!("[{}]", keys.join(","))),
        crate::net::encode(&format!("moi ({server})"))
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
    let rows: Vec<String> = PERMISSIONS.iter().map(|p| p.choose()).collect();
    let check = "moi tries the token at once on everything it must be allowed to do (reads, and writes Cloudflare refuses because they are empty: nothing changes while it tries).";
    let fails = "moi names the permission that is missing. Add it to the same token (⋯ next to it → Edit → + Add more → Continue to summary → Update token) and type the same value again: an edit keeps the value.";
    let by_hand = Steps::new(format!("At Cloudflare: make an API token for moi ({server})"), check, fails)
        .why("moi makes and keeps this server's pieces at Cloudflare (the tunnel, DNS records, the sign-in in front of names, R2 buckets) with this one token. Everything it uses is on Cloudflare's free plan.")
        .open("My Profile → API Tokens", TOKENS_PAGE)
        .step(format!("Click Create token, then start from scratch (no template). Token name: moi ({server})."))
        .step(format!(
            "Under Permissions, make one row for each of these, choosing the three parts of the row in this order (+ Add more gives the next row):\n{}",
            rows.iter().map(|r| format!("- {r}")).collect::<Vec<_>>().join("\n")
        ))
        .step("Under Account Resources: Include · All accounts (or only the account your domain is in). Under Zone Resources: Include · All zones, or Specific zone · your domain.")
        .careful(
            "Click Continue to summary, then Create token, and copy the value Cloudflare shows.",
            "Cloudflare shows the value only this once. If it is lost, ⋯ → Roll on the token makes a new one (the old value stops working).",
        );
    let filled = Steps::new("At Cloudflare: the same page with every permission filled in", check, fails)
        .at("Open this link in a browser and sign in to Cloudflare (it is long: on a phone, copy all of it):", link(server))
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
        "press Enter at the question below: moi keeps the value it has and tries the token again, on everything it must be allowed to do.",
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
    steps.instead(new_token(server))
}

/// What a trial of the token found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trial {
    /// The zone of the domain, when the token sees it.
    pub zone: Option<Zone>,
    /// What it lacks of what moi does today.
    pub lacks: Vec<&'static str>,
    /// What it lacks of what moi's buckets need.
    pub later: Vec<&'static str>,
    /// What it was tried on and may do.
    pub has: Vec<&'static str>,
}

impl Trial {
    /// The sentence for what is lacking, `None` when nothing is.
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
    // a read cannot be asked for with a write: the usage query itself is the trial
    if super::r2::usage(host, &account, token.expose()).is_err_and(|why| why.contains("query failed")) {
        trial.later.push(ANALYTICS.name);
    } else {
        trial.has.push(ANALYTICS.name);
    }
    Ok(trial)
}

/// The token that is stored: `[cloudflare] api_token`, else the secret by its usual name.
pub fn stored(host: &dyn Host, loaded: &Loaded) -> Option<Secret> {
    loaded.config.cloudflare.api_token.clone().or_else(|| crate::config::secret_named(host, &loaded.paths, SECRET))
}

/// What the token is called among the secrets.
pub fn secret_name(host: &dyn Host, paths: &Paths) -> String {
    crate::secret::name_for(host, paths, "cloudflare.api_token", SECRET)
}

/// Ask for the token at the terminal until one passes the trial, and store it (ARCHITECTURE.md §
/// How moi talks). `why` says what is wrong with the one there is. With a token stored, the steps
/// first give that token what it lacks, which keeps its value: Enter tries it again. `None`: no
/// terminal, or nothing that works was typed.
pub fn request(
    host: &Arc<dyn Host>,
    paths: &Paths,
    server: &str,
    name: Option<&str>,
    why: &str,
) -> Result<Option<(Secret, Trial)>, Error> {
    if !host.at_terminal() {
        return Ok(None);
    }
    let key = secret_name(host.as_ref(), paths);
    let tried = |token: &Secret| -> Result<Trial, String> {
        match try_it(host, &Api::new(host, token.clone()), token, name) {
            Ok(trial) => trial.why_not(name).map_or(Ok(trial), Err),
            Err(ApiError::Unauthorized) => {
                Err("Cloudflare does not accept it (it was deleted, rolled or has expired)".to_string())
            }
            Err(e) => Err(e.to_string()),
        }
    };
    let mut said = format!("{why}.");
    for _ in 0..crate::secret::TRIES {
        let stored = crate::config::secret_named(host.as_ref(), paths, &key);
        let question = question(host, paths, server, name, &key, stored.as_ref(), &said);
        let Some(typed) = crate::talk::ask_line(host.as_ref(), &question) else { return Ok(None) };
        let (token, new) = match (typed.is_empty(), stored) {
            (false, _) => (Secret::new(typed), true),
            (true, Some(stored)) => (stored, false),
            (true, None) => return Ok(None),
        };
        match tried(&token) {
            Ok(trial) => {
                if new {
                    crate::secret::set(host.as_ref(), paths, &key, token.expose())?;
                    crate::talk::changed(
                        host.as_ref(),
                        crate::talk::Change::new(
                            crate::talk::Place::Server,
                            format!("secret {key} in {}", paths.secrets.display()),
                            "the token typed passed moi's trial",
                        )
                        .before("the token before, or none")
                        .after("the token typed (not shown)"),
                    );
                }
                return Ok(Some((token, trial)));
            }
            Err(refused) => {
                said = format!(
                    "{} still does not work: {refused}.",
                    if new { "The token typed" } else { "The token moi has" }
                );
            }
        }
    }
    Ok(None)
}

/// The question for the token: what moi has now and what it can do, the steps at Cloudflare, and
/// what typing a value or Enter alone does.
fn question(
    host: &Arc<dyn Host>,
    paths: &Paths,
    server: &str,
    name: Option<&str>,
    key: &str,
    stored: Option<&Secret>,
    why: &str,
) -> Question {
    let place = paths.secrets.display();
    let Some(stored) = stored else {
        let steps = new_token(server).render(crate::talk::width());
        return Question::secret(
            "A Cloudflare API token for moi",
            format!("{steps}Cloudflare API token:"),
            "nothing is stored and nothing changes at Cloudflare; the command says what is left undone.",
        )
        .now(format!("{why} moi has no Cloudflare API token on this server."))
        .yes(format!("moi tries the token, and only when it works keeps it as the secret {key} in {place}."))
        .undo(format!(
            "`sudo moi secret unset {key}` forgets it; the token itself is deleted at {TOKENS_PAGE} (⋯ → Delete)."
        ));
    };
    let api = Api::new(host, stored.clone());
    let identity = identity(&api).ok();
    let trial = try_it(host, &api, stored, name).ok();
    let (now, steps) = match (&identity, &trial) {
        (Some(identity), Some(trial)) if !trial.lacks.is_empty() => {
            let which = recognise(identity, trial, server);
            let can = if trial.has.is_empty() { "nothing moi needs".to_string() } else { trial.has.join(", ") };
            (
                format!("{why} moi has {which}. It may: {can}. It lacks: {}.", trial.lacks.join(", ")),
                add_permissions(server, &which, &trial.lacks, name.or(trial.zone.as_ref().map(|z| z.name.as_str()))),
            )
        }
        (Some(identity), Some(trial)) => (
            format!("{why} moi has {}, and it may do what moi needs.", recognise(identity, trial, server)),
            new_token(server),
        ),
        _ => (
            format!(
                "{why} Cloudflare does not accept the token moi has (it was deleted, rolled or has expired): a new value is needed."
            ),
            new_token(server),
        ),
    };
    let steps = steps.render(crate::talk::width());
    Question::secret(
        "The Cloudflare API token moi has",
        format!("{steps}Cloudflare API token (Enter keeps the one moi has):"),
        "moi keeps the value it has and tries the token again: after an Edit at Cloudflare the value is the same.",
    )
    .now(now)
    .yes(format!(
        "moi tries the token typed and, when it works, keeps it as the secret {key} in {place} instead of the one there. Cloudflare shows a token's value only when it is made or rolled; the one moi has is in that file (`sudo grep {key} {place}` shows it)."
    ))
    .undo(format!("`sudo moi secret set {key}` puts another value in its place."))
}

/// What callers outside this module still call it: [`request`].
pub use self::request as ask;

/// `[cloudflare]` in `moi.toml`, once: the domain and the reference to the token. A section that is
/// there is the owner's and stays as it is.
pub fn write_section(host: &dyn Host, paths: &Paths, domain: &str) -> Result<(), String> {
    let before =
        host.read_to_string(&paths.config).map_err(|e| format!("cannot read {}: {e}", paths.config.display()))?;
    if before.lines().any(|l| l.trim() == "[cloudflare]") {
        return Ok(());
    }
    let mode = host.metadata(&paths.config).map_or(0o644, |m| m.mode & 0o777);
    let gap = if before.is_empty() || before.ends_with("\n\n") {
        ""
    } else if before.ends_with('\n') {
        "\n"
    } else {
        "\n\n"
    };
    let section = format!(
        "{before}{gap}# Written by moi: the Cloudflare account this server uses (`moi cloudflare status`).\n[cloudflare]\ndomain = {}\napi_token = \"secret:{}\"\n",
        toml::Value::String(domain.to_string()),
        secret_name(host, paths)
    );
    host.write(&paths.config, section.as_bytes(), mode)
        .map_err(|e| format!("cannot write {}: {e}", paths.config.display()))?;
    crate::talk::changed(
        host,
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("[cloudflare] in {}", paths.config.display()),
            format!("the API token works for {domain}"),
        )
        .after(format!("domain = {domain}, the token as the secret {}", secret_name(host, paths))),
    );
    Ok(())
}
