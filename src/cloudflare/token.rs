//! The one API token: what it must be allowed to do, the link that opens Cloudflare's "create
//! token" page with all of it filled in, the trial that names what a token lacks, and the question
//! that is asked when a command needs the token (ARCHITECTURE.md § Cloudflare (The token)).

use std::sync::Arc;

use super::{Api, ApiError, Zone};
use crate::config::{Loaded, Paths, Secret};
use crate::error::Error;
use crate::host::Host;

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
    /// Needed by what moi does today; the others are for the backups' bucket, so that one token is
    /// made once, and a token without them is only told so.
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
    permission("Account → Workers R2 Storage → Edit", "workers_r2", "edit", "the backups' bucket", false);
pub const ANALYTICS: Permission = permission(
    "Account → Account Analytics → Read",
    "account_analytics",
    "read",
    "R2's usage, to stay inside the free tier",
    false,
);
pub const PERMISSIONS: [&Permission; 7] = [&ZONE, &DNS, &TUNNEL, &ACCESS, &ACCESS_ORG, &R2, &ANALYTICS];

/// Cloudflare's "create token" page with every permission filled in (its documented template
/// link: developers.cloudflare.com/fundamentals/api/how-to/account-owned-token-template/). A key
/// the page does not know is left out by it without a word, so the question lists them all.
pub fn link(server: &str) -> String {
    let keys: Vec<String> =
        PERMISSIONS.iter().map(|p| format!("{{\"key\":\"{}\",\"type\":\"{}\"}}", p.key, p.kind)).collect();
    format!(
        "https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys={}&accountId=%2A&zoneId=all&name={}",
        crate::net::encode(&format!("[{}]", keys.join(","))),
        crate::net::encode(&format!("moi ({server})"))
    )
}

/// The permissions, one a line, with what each is for.
pub fn permissions() -> String {
    PERMISSIONS.iter().map(|p| format!("  {}  ({})\n", p.name, p.why)).collect()
}

/// Where the token is made and what it may do: said with every question for it.
pub fn howto(server: &str) -> String {
    format!(
        "Open this link: it is Cloudflare's \"Create Token\" page with the permissions filled in.\n  {}\nCheck that all of these are there (add what the link left out), then Continue → Create Token:\n{}Zone Resources: your domain, or all zones. Everything used with it is on Cloudflare's free plan.\n",
        link(server),
        permissions()
    )
}

/// What a trial of the token found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Trial {
    /// The zone of the domain, when the token sees it.
    pub zone: Option<Zone>,
    /// What it lacks of what moi does today.
    pub lacks: Vec<&'static str>,
    /// What it lacks of what the backups' bucket will need.
    pub later: Vec<&'static str>,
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
        Ok(zone) => zone,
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
        if !api.may_write(&path)? {
            if permission.now { &mut trial.lacks } else { &mut trial.later }.push(permission.name);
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
    if crate::backup::offsite::r2_usage(host, &account, token.expose()).is_err_and(|why| why.contains("query failed")) {
        trial.later.push(ANALYTICS.name);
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

/// Ask for the token at the terminal until one passes the trial, and store it. `why` says what is
/// wrong with the one there is. `None`: no terminal, or nothing that works was typed.
pub fn ask(
    host: &Arc<dyn Host>,
    paths: &Paths,
    server: &str,
    name: Option<&str>,
    why: &str,
) -> Result<Option<(Secret, Trial)>, Error> {
    let question = format!(
        "{why}.\n{}(Changing the permissions of a token you have works too: then type the same one.)\nCloudflare API token (not shown as you type): ",
        howto(server)
    );
    let found = std::cell::RefCell::new(None);
    let refused = |token: &Secret| match try_it(host, &Api::new(host, token.clone()), token, name) {
        Ok(trial) => trial.why_not(name).or_else(|| {
            *found.borrow_mut() = Some(trial);
            None
        }),
        Err(ApiError::Unauthorized) => Some("Cloudflare does not accept it".to_string()),
        Err(e) => Some(e.to_string()),
    };
    let key = secret_name(host.as_ref(), paths);
    let token = crate::secret::ask_until_it_works(host.as_ref(), paths, &key, &question, &refused)?;
    Ok(token.zip(found.into_inner()))
}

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
        .map_err(|e| format!("cannot write {}: {e}", paths.config.display()))
}
