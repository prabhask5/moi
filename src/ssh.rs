//! `moi ssh`: reaching the server with `ssh <name>` from any computer, through a path that does not
//! depend on Docker or the reverse proxy (ARCHITECTURE.md § SSH).
//!
//! The way in is a [`Provider`]: `cloudflare` (a tunnel connector as a host service, its ingress rule
//! and DNS record) or `none` (the server is reachable already). Everything that is not the provider's
//! — the client command, authorizing keys, the look at sshd — is here.

pub mod apply;
pub mod cloudflare;

use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use serde_json::Value;

use crate::config::{Loaded, Secret, SshProvider};
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{Cmd, Host};

use cloudflare::{Api, ApiError, Connector, Dns, Merge, Tunnel};

/// The secrets `moi ssh up` looks for before `[ssh]` exists, and writes references to.
pub const API_TOKEN_SECRET: &str = "cloudflare_api_token";
pub const TUNNEL_TOKEN_SECRET: &str = "cloudflare_tunnel_token";

/// What `[ssh]` says, with every default filled in.
#[derive(Debug, Clone)]
pub struct Settings {
    pub provider: SshProvider,
    pub hostname: String,
    pub alias: String,
    pub user: String,
    pub api_token: Option<Secret>,
    pub tunnel_token: Option<Secret>,
    pub metrics: String,
    pub monitor: Option<String>,
    /// Whether `up` turns password logins off.
    pub keys_only: bool,
    /// Whether `up` turns on the terminal in a browser (Cloudflare Access, short-lived certificates).
    pub browser: bool,
    /// Whether `[ssh]` in `moi.toml` already says all of this.
    pub recorded: bool,
}

/// What `[ssh]` says, for the parts of moi that only read (the check, the snapshot, the context).
/// `None` when the section is absent, switched off or has no hostname.
pub fn settings_of(host: &dyn Host, config: &crate::config::Config) -> Option<Settings> {
    let ssh = &config.ssh;
    let hostname = ssh.hostname.clone().filter(|_| ssh.enabled)?;
    Some(Settings {
        provider: ssh.provider,
        hostname,
        alias: ssh.alias.clone().unwrap_or_else(|| config.server.name.clone()),
        user: ssh
            .user
            .clone()
            .or_else(|| host.env("SUDO_USER"))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "root".to_string()),
        api_token: ssh.api_token.clone(),
        tunnel_token: ssh.tunnel_token.clone(),
        metrics: ssh.metrics.clone(),
        monitor: ssh.monitor.clone(),
        keys_only: ssh.keys_only,
        browser: ssh.browser,
        recorded: true,
    })
}

/// The settings of this run: the command line, then `[ssh]`, then what can be found out.
pub fn settings(host: &dyn Host, loaded: &Loaded, hostname: Option<&str>) -> Result<Settings, Error> {
    let ssh = &loaded.config.ssh;
    let Some(name) = hostname.map(str::to_string).or_else(|| ssh.hostname.clone()) else {
        return Err(Error::Usage("which host name should answer SSH? `moi ssh up --hostname ssh.example.com` (a name in a zone of your Cloudflare account)".to_string()));
    };
    let secret = |configured: &Option<Secret>, name: &str| {
        configured.clone().or_else(|| crate::config::secret_named(host, &loaded.paths, name))
    };
    Ok(Settings {
        provider: ssh.provider,
        recorded: ssh.enabled && ssh.hostname.as_deref() == Some(name.as_str()),
        hostname: name,
        alias: ssh.alias.clone().unwrap_or_else(|| loaded.config.server.name.clone()),
        user: ssh
            .user
            .clone()
            .or_else(|| host.env("SUDO_USER"))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "root".to_string()),
        api_token: secret(&ssh.api_token, API_TOKEN_SECRET),
        tunnel_token: secret(&ssh.tunnel_token, TUNNEL_TOKEN_SECRET),
        metrics: ssh.metrics.clone(),
        monitor: if ssh.enabled { ssh.monitor.clone() } else { Some(crate::config::SSH_MONITOR.to_string()) },
        keys_only: ssh.keys_only,
        browser: ssh.browser,
    })
}

/// What a step of the plan amounts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// As it should be.
    Ok,
    /// Exists and becomes moi's to look after; nothing changes.
    Adopt,
    /// Will be created or changed.
    Change,
    /// Said, not done: something for the owner.
    Note,
    /// The run cannot go on.
    Stop,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Step {
    pub name: &'static str,
    pub action: Action,
    pub text: String,
}

/// What `moi ssh up` would do, and everything the apply needs to do it.
#[derive(Debug, Clone)]
pub struct Plan {
    pub settings: Settings,
    pub steps: Vec<Step>,
    pub tunnel: Option<Tunnel>,
    /// The zone of the hostname: id and name.
    pub zone: Option<(String, String)>,
    /// What has to happen on the host: install the binary, the service, the drop-in.
    pub install_binary: bool,
    pub install_service: bool,
    pub write_drop_in: bool,
    /// Containers to stop.
    pub retire: Vec<Connector>,
    /// The ingress to put (remote), or the new `config.yml` (local), when it changes.
    pub ingress: Option<Vec<Value>>,
    pub local_config: Option<String>,
    pub create_dns: bool,
    /// Password logins are on and can be turned off without locking the owner out.
    pub close_passwords: bool,
    /// SSH on a tunnel of its own, the server's tunnel left as it is (its rules need its container).
    pub own: Option<Own>,
    /// The terminal in a browser, when `up` changes something of it.
    pub browser: Option<Browser>,
    /// The secret the run stopped for: asked for, and the plan made again with it.
    pub wants: Option<Want>,
}

/// The terminal in a browser: Cloudflare Access renders SSH at the hostname, and signs a short-lived
/// certificate for each session, which sshd trusts through the application's certificate authority.
#[derive(Debug, Clone)]
pub struct Browser {
    pub account: String,
    pub app: AccessApp,
    /// The certificate authority's public key, when the application has one.
    pub ca_key: Option<String>,
    /// Second names to create for `[ssh] user` (same uid, groups and home): the names before `@` of
    /// the addresses that may sign in, where they are not the user's. Cloudflare's terminal logs in
    /// as that name and as no other.
    pub aliases: Vec<String>,
    /// The principals directory of an earlier moi is there and goes.
    pub old_principals: bool,
}

/// The Access application that is to render SSH.
#[derive(Debug, Clone)]
pub enum AccessApp {
    /// It does already.
    Ready { id: String, name: String },
    /// It names the hostname and is turned to render SSH: its type was `from`.
    Turn { id: String, name: String, from: String },
    /// One for the hostname alone, with the policies of `from` (an application for `*.` the zone).
    Create { name: String, from: String, body: Value },
}

/// The file sshd reads the certificate authority from, the drop-in that names it, and the
/// directory of principals moi 0.3.8 wrote (taken away: a name that differs is a second user name now).
pub const ACCESS_CA: &str = "/etc/ssh/moi-access-ca.pub";
pub const ACCESS_DROP_IN: &str = "/etc/ssh/sshd_config.d/00-moi-access.conf";
pub const ACCESS_PRINCIPALS: &str = "/etc/ssh/moi-access-principals";

/// What moi's drop-in for the terminal in a browser says.
pub fn access_drop_in() -> String {
    format!(
        "# Written by `moi ssh up`; removed by `moi ssh down`. Cloudflare Access signs a short-lived certificate for each\n# terminal opened in a browser; `[ssh] browser = false` in moi.toml leaves this out.\nTrustedUserCAKeys {ACCESS_CA}\n"
    )
}

/// One line of `/etc/passwd`: (uid, gid, home, shell).
pub fn passwd_entry(host: &dyn Host, name: &str) -> Option<(String, String, String, String)> {
    let passwd = host.read_to_string(Path::new("/etc/passwd")).ok()?;
    passwd.lines().find_map(|line| {
        let f: Vec<&str> = line.split(':').collect();
        (f.len() >= 7 && f[0] == name).then(|| (f[2].to_string(), f[3].to_string(), f[5].to_string(), f[6].to_string()))
    })
}

/// The supplementary groups `name` is listed in, from `/etc/group`.
pub fn groups_of(host: &dyn Host, name: &str) -> Vec<String> {
    let group = host.read_to_string(Path::new("/etc/group")).unwrap_or_default();
    group
        .lines()
        .filter_map(|line| {
            let f: Vec<&str> = line.split(':').collect();
            (f.len() >= 4 && f[3].split(',').any(|m| m == name)).then(|| f[0].to_string())
        })
        .collect()
}

/// A secret `moi ssh up` cannot go on without.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Want {
    ApiToken,
    TunnelToken,
}

impl Want {
    /// The setting that refers to it, and the secret's usual name.
    pub fn secret(self) -> (&'static str, &'static str) {
        match self {
            Want::ApiToken => ("ssh.api_token", API_TOKEN_SECRET),
            Want::TunnelToken => ("ssh.tunnel_token", TUNNEL_TOKEN_SECRET),
        }
    }
}

/// Where a Cloudflare API token is made and what it may do. One token serves `moi ssh up` and
/// `moi devbox up`, so whichever asks first says what both need.
/// Where the tunnel's token is, said when it is asked for.
pub const TUNNEL_HOWTO: &str = "Cloudflare dashboard: Zero Trust → Networks → Tunnels → your tunnel → Configure (Edit) → Install and run a connector: the token is the long value after `--token` in the command shown there.";
pub const TOKEN_HOWTO: &str = "Create it in the Cloudflare dashboard: My Profile → API Tokens → Create Token → Custom token, with\n  Account → Cloudflare Tunnel → Edit\n  Account → Access: Apps and Policies → Edit (the terminal in a browser)\n  Zone → DNS → Edit (Zone Resources: your domain)\n";

/// The plan, made again with each secret it stopped for: asked for at the terminal, and stored once it
/// works. Nobody answering leaves the plan as it is, with its STOP.
pub fn ask_for_what_is_wanted(
    host: &Arc<dyn Host>,
    paths: &crate::config::Paths,
    mut plan: Plan,
) -> Result<Plan, Error> {
    // both secrets may be wanted, one after the other
    for _ in 0..2 * crate::secret::TRIES {
        let Some(want) = plan.wants else { break };
        let why = plan.stopped().map(|s| s.text.clone()).unwrap_or_default();
        let question = match want {
            Want::ApiToken if plan.settings.api_token.is_none() => format!(
                "`moi ssh up` needs a Cloudflare API token.\n{TOKEN_HOWTO}Cloudflare API token (not shown as you type): "
            ),
            Want::ApiToken => {
                format!("{why}.\n{TOKEN_HOWTO}Cloudflare API token (not shown as you type): ")
            }
            Want::TunnelToken => format!("{why}.\n{TUNNEL_HOWTO}\nCloudflare Tunnel token (not shown as you type): "),
        };
        let Some(value) = crate::secret::ask(host.as_ref(), &question) else { break };
        let mut settings = plan.settings.clone();
        match want {
            Want::ApiToken => settings.api_token = Some(Secret::new(value.clone())),
            Want::TunnelToken => settings.tunnel_token = Some(Secret::new(value.clone())),
        }
        plan = provider(settings.provider).plan(host, settings);
        if plan.wants != Some(want) {
            let (key, usual) = want.secret();
            let name = crate::secret::name_for(host.as_ref(), paths, key, usual);
            crate::secret::set(host.as_ref(), paths, &name, &value)?;
        }
    }
    Ok(plan)
}

/// SSH on a tunnel of moi's: the server's tunnel has rules that reach containers by name, which only
/// a connector inside Docker resolves, so it cannot move to the host's connector.
#[derive(Debug, Clone)]
pub struct Own {
    /// `moi-ssh-<hostname>`.
    pub name: String,
    /// It exists already (an earlier `up` made it): adopted.
    pub id: Option<String>,
    /// The server's tunnel: it keeps its container and its other rules.
    pub shared: Tunnel,
    /// The shared tunnel's rule for the hostname goes (remote configuration only).
    pub remove_rule: bool,
    /// The id of the hostname's CNAME to the shared tunnel, pointed at the own one.
    pub repoint: Option<String>,
}

impl Plan {
    fn new(settings: Settings) -> Self {
        Self {
            settings,
            steps: Vec::new(),
            tunnel: None,
            zone: None,
            install_binary: false,
            install_service: false,
            write_drop_in: false,
            retire: Vec::new(),
            ingress: None,
            local_config: None,
            create_dns: false,
            close_passwords: false,
            own: None,
            browser: None,
            wants: None,
        }
    }

    fn step(&mut self, name: &'static str, action: Action, text: impl Into<String>) {
        self.steps.push(Step { name, action, text: text.into() });
    }

    /// Why nothing can be applied, if so.
    pub fn stopped(&self) -> Option<&Step> {
        self.steps.iter().find(|s| s.action == Action::Stop)
    }

    pub fn changes(&self) -> usize {
        self.steps.iter().filter(|s| s.action == Action::Change).count()
    }

    /// Whether applying it touches the path a session over the tunnel runs on.
    pub fn touches_the_path(&self) -> bool {
        self.install_service
            || self.write_drop_in
            || !self.retire.is_empty()
            || self.ingress.is_some()
            || self.local_config.is_some()
            || self.own.is_some()
    }
}

/// A way into the server. Another one (Tailscale, a plain public port) is another implementation;
/// nothing else in `moi ssh` knows which it is.
pub trait Provider {
    /// Look at everything and say what `up` would do. Reads only.
    fn plan(&self, host: &Arc<dyn Host>, settings: Settings) -> Plan;

    /// Do the provider's part of a plan, every change recorded in `archive` before it is made.
    fn apply(&self, cx: &apply::Cx<'_>, plan: &Plan, archive: &Path) -> Result<Vec<String>, String>;

    /// Put back what the record in `archive` says was changed.
    fn down(
        &self,
        cx: &apply::Cx<'_>,
        archive: &Path,
        api_token: Option<Secret>,
        dry_run: bool,
    ) -> Result<Vec<String>, String>;

    /// Whether the way in works right now, in the `ssh` check's words.
    fn status(&self, host: &Arc<dyn Host>, settings: &Settings, probe: bool) -> (bool, String);
}

pub fn provider(kind: SshProvider) -> Box<dyn Provider> {
    match kind {
        SshProvider::Cloudflare => Box::new(Cloudflare),
        SshProvider::None => Box::new(Reachable),
    }
}

/// What moi's drop-in for cloudflared's unit says: the metrics address, through the variable
/// cloudflared reads for `--metrics`, so that the unit cloudflared wrote stays as it is.
pub fn drop_in(metrics: &str) -> String {
    format!("# Written by `moi ssh up`; removed by `moi ssh down`.\n[Service]\nEnvironment=TUNNEL_METRICS={metrics}\n")
}

/// sshd's effective settings, as `sshd -T` prints them, in lower case.
struct Sshd(String);

impl Sshd {
    /// `None`: sshd could not be asked.
    fn ask(host: &dyn Host) -> Option<Self> {
        let out = host.run(&Cmd::new("sshd").arg("-T")).ok().filter(|o| o.status == 0)?;
        Some(Self(out.stdout_str().to_lowercase()))
    }

    fn value(&self, key: &str) -> &str {
        self.0.lines().filter_map(|l| l.split_once(' ')).find(|(k, _)| *k == key).map_or("", |(_, v)| v.trim())
    }

    /// Whether a password gets anyone in: asked for directly, or through PAM's questions.
    fn takes_passwords(&self) -> bool {
        self.value("passwordauthentication") != "no" || self.value("kbdinteractiveauthentication") == "yes"
    }

    /// Why turning password logins off could lock the owner out, if it could.
    fn needs_passwords(&self, host: &dyn Host, user: &str) -> Option<String> {
        if !matches!(self.value("authenticationmethods"), "" | "any") {
            return Some("AuthenticationMethods asks for a combination of its own".to_string());
        }
        if self.value("pubkeyauthentication") == "no" {
            return Some("PubkeyAuthentication is `no`".to_string());
        }
        let files = self.value("authorizedkeysfile");
        if !files.is_empty() && !files.split_whitespace().any(|f| f.trim_start_matches("%h/") == ".ssh/authorized_keys")
        {
            return Some(format!("keys are read from {files}, where moi does not look"));
        }
        // a key with options may be for one command only, or from one address: it is no way in
        if !authorized_key_lines(host, user).iter().any(|line| valid_key(line).is_ok()) {
            return Some(format!(
                "no key may log in as {user} yet: `moi ssh authorize` with your computer's key, then `moi ssh up` again"
            ));
        }
        None
    }
}

/// sshd's own settings that matter once it has a public name. `None`: sshd could not be asked.
pub fn sshd_findings(host: &dyn Host) -> Option<Vec<String>> {
    Sshd::ask(host).map(|sshd| findings(&sshd))
}

fn findings(sshd: &Sshd) -> Vec<String> {
    let mut found = Vec::new();
    if sshd.value("passwordauthentication") != "no" {
        found.push("sshd accepts passwords (PasswordAuthentication is not `no`)".to_string());
    } else if sshd.takes_passwords() {
        found.push("sshd accepts passwords (KbdInteractiveAuthentication is `yes`)".to_string());
    }
    if sshd.value("permitrootlogin") == "yes" {
        found.push("sshd lets root log in with a password (PermitRootLogin yes)".to_string());
    }
    found
}

fn sshd_step(host: &dyn Host, plan: &mut Plan) {
    let Some(sshd) = Sshd::ask(host) else {
        return plan.step(
            "sshd",
            Action::Note,
            "could not be asked (`sshd -T`): check that passwords and root logins are off",
        );
    };
    let found = findings(&sshd);
    if found.is_empty() {
        return plan.step("sshd", Action::Ok, "public keys only, no root login with a password");
    }
    let kept = if !sshd.takes_passwords() {
        Some("moi turns off passwords only; with a public name this is worth fixing".to_string())
    } else if !plan.settings.keys_only {
        Some("left as it is ([ssh] keys_only = false)".to_string())
    } else {
        sshd.needs_passwords(host, &plan.settings.user).map(|why| format!("not turned off: {why}"))
    };
    if let Some(why) = kept {
        return plan.step("sshd", Action::Note, format!("{} — {why}", found.join("; ")));
    }
    plan.close_passwords = true;
    plan.step(
        "sshd",
        Action::Change,
        format!(
            "turn password logins off, for every user ({}; sshd is reloaded, open sessions stay): keys only from then on",
            apply::SSHD_DROP_IN
        ),
    );
}

/// Step 8: the terminal in a browser. Only where Cloudflare Access already stands in front of the
/// hostname: moi never puts a terminal on the internet without a sign-in in front of it, and never
/// changes who may sign in.
fn browser_step(host: &dyn Host, plan: &mut Plan, api: &Api, account: &str) {
    if !plan.settings.browser {
        return;
    }
    let hostname = plan.settings.hostname.clone();
    let user = plan.settings.user.clone();
    let apps = match api.access_apps(account) {
        // a token without Access's permission is answered an empty list, not a refusal (measured
        // 2026-12-07): an empty list cannot tell "no applications" from "may not see them"
        Ok(apps) if apps.is_empty() => {
            return plan.step(
                "browser",
                Action::Note,
                format!("Cloudflare lists no Access application in this account: either none guards {hostname}, or the API token lacks Account → Access: Apps and Policies → Edit (a token without it is shown an empty list). For a terminal in the browser, add that permission to the token in the Cloudflare dashboard (My Profile → API Tokens → the token → Edit; its value stays the same) or add an Access application for {hostname}, then `moi ssh up` again"),
            );
        }
        Ok(apps) => apps,
        Err(ApiError::Forbidden) => {
            return plan.step(
                "browser",
                Action::Note,
                format!("a terminal in the browser at https://{hostname}/ needs the API token to have Account → Access: Apps and Policies → Edit as well: add it to the token in the Cloudflare dashboard (My Profile → API Tokens → the token → Edit; its value stays the same), then `moi ssh up` again. Until then nothing of Access is changed"),
            );
        }
        Err(e) => {
            return plan.step(
                "browser",
                Action::Note,
                format!("Cloudflare Access cannot be asked ({e}): no terminal in the browser this time"),
            );
        }
    };
    let Some((app, exact)) = cloudflare::access_app_for(&apps, &hostname) else {
        return plan.step(
            "browser",
            Action::Note,
            format!("{hostname} is not behind Cloudflare Access, so moi opens no terminal in the browser there: add an Access application for it (Zero Trust → Access → Applications), then `moi ssh up` again"),
        );
    };
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let (id, name, kind) = (text(&app["id"]), text(&app["name"]), text(&app["type"]));
    let refused = cloudflare::unrenderable_policies(app);
    if !refused.is_empty() {
        return plan.step(
            "browser",
            Action::Note,
            format!(
                "the Access application \"{name}\" has policies a terminal in the browser cannot take (only Allow and Block): {} — moi leaves it as it is",
                refused.join(", ")
            ),
        );
    }
    let names = cloudflare::allowed_names(app);
    let others: Vec<String> = names.clone().unwrap_or_default().into_iter().filter(|n| *n != user).collect();
    // Cloudflare's terminal logs in as the name before `@` (measured 2026-12-07: "Invalid user
    // prabhas.kurapati"), so an address that is not the user's needs that name as a second name of
    // the user's account, Cloudflare's documented way. A name that is someone else's is left alone.
    let Some((uid, ..)) = passwd_entry(host, &user) else {
        return plan.step(
            "browser",
            Action::Note,
            format!("there is no user {user} on this machine: no terminal in the browser"),
        );
    };
    let mut aliases = Vec::new();
    for other in &others {
        match passwd_entry(host, other) {
            None => aliases.push(other.clone()),
            Some((their_uid, ..)) if their_uid == uid => {}
            Some(_) => {
                return plan.step(
                    "browser",
                    Action::Note,
                    format!("{other}@… would sign in as the user {other}, who is someone else on this machine: moi leaves that as it is, so no terminal in the browser"),
                );
            }
        }
    }
    // certificates sshd already trusts are the owner's, and so is a principals file of theirs
    if let Some(sshd) = Sshd::ask(host) {
        let ca = sshd.value("trustedusercakeys");
        if !matches!(ca, "" | "none" | ACCESS_CA) {
            return plan.step(
                "browser",
                Action::Note,
                format!("sshd trusts certificates from {ca} already: moi leaves sshd's certificates as they are, so no terminal in the browser"),
            );
        }
        let file = sshd.value("authorizedprincipalsfile");
        if !matches!(file, "" | "none") && !file.starts_with(ACCESS_PRINCIPALS) {
            return plan.step(
                "browser",
                Action::Note,
                format!(
                    "sshd reads principals from {file} already: moi does not change it, so no terminal in the browser"
                ),
            );
        }
    }
    let app_kind = if exact && kind == "ssh" {
        AccessApp::Ready { id: id.clone(), name: name.clone() }
    } else if exact {
        let domains = cloudflare::app_domains(app);
        if domains.len() > 1 {
            return plan.step(
                "browser",
                Action::Note,
                format!("the Access application \"{name}\" covers other names too ({}): turn on browser rendering for SSH in it by hand if you want it for all of them", domains.join(", ")),
            );
        }
        AccessApp::Turn { id: id.clone(), name: name.clone(), from: kind }
    } else {
        let mut body = serde_json::json!({
            "name": format!("SSH {hostname} (moi)"),
            "domain": hostname,
            "type": "ssh",
            "policies": cloudflare::policy_links(app),
        });
        for key in ["allowed_idps", "auto_redirect_to_identity", "session_duration"] {
            if let Some(value) = app.get(key).filter(|v| !v.is_null()) {
                body[key] = value.clone();
            }
        }
        AccessApp::Create { name: format!("SSH {hostname} (moi)"), from: name.clone(), body }
    };
    let ca_key = match &app_kind {
        AccessApp::Create { .. } => None,
        AccessApp::Ready { .. } | AccessApp::Turn { .. } => match api.access_ca(account, &id) {
            Ok(key) if !key.trim().is_empty() => Some(key.trim().to_string()),
            Ok(_) | Err(ApiError::NotFound) => None,
            Err(e) => {
                return plan.step(
                    "browser",
                    Action::Note,
                    format!("the certificate authority of \"{name}\" cannot be read ({e}): no terminal in the browser this time"),
                );
            }
        },
    };
    let who = match &names {
        Some(_) if others.is_empty() => format!("you sign in as {user}"),
        Some(_) => others
            .iter()
            .map(|n| {
                let new = if aliases.contains(n) { " (a second name of the account, created)" } else { "" };
                format!("{n}@… signs in as {n}, which is {user}{new}")
            })
            .collect::<Vec<_>>()
            .join(", "),
        None => format!("an address whose name before @ is {user} signs in as {user}"),
    };
    let on_disk = |path: &str| host.read_to_string(Path::new(path)).unwrap_or_default();
    let old_principals = host.exists(Path::new(ACCESS_PRINCIPALS));
    let files_ready = ca_key.as_deref().is_some_and(|key| on_disk(ACCESS_CA).trim() == key)
        && on_disk(ACCESS_DROP_IN) == access_drop_in()
        && aliases.is_empty()
        && !old_principals;
    if let (AccessApp::Ready { name, .. }, true) = (&app_kind, files_ready) {
        return plan.step(
            "browser",
            Action::Ok,
            format!("https://{hostname}/ opens a terminal: Access application \"{name}\", short-lived certificates trusted by sshd; {who}"),
        );
    }
    let what = match &app_kind {
        AccessApp::Ready { name, .. } => format!("the Access application \"{name}\" renders SSH already"),
        AccessApp::Turn { name, from, .. } => {
            format!(
                "the Access application \"{name}\" renders SSH in the browser (its type {from} → ssh; its policies stay)"
            )
        }
        AccessApp::Create { name, from, .. } => format!(
            "a new Access application \"{name}\" for {hostname} alone, rendering SSH, with the policies of \"{from}\""
        ),
    };
    plan.browser = Some(Browser { account: account.to_string(), app: app_kind, ca_key, aliases, old_principals });
    plan.step(
        "browser",
        Action::Change,
        format!("a terminal in the browser at https://{hostname}/: {what}; its short-lived certificate authority trusted by sshd ({ACCESS_DROP_IN}; sshd is reloaded, open sessions stay); {who}"),
    );
}

fn records_step(plan: &mut Plan) {
    let monitor = plan
        .settings
        .monitor
        .clone()
        .map(|m| format!(", the `ssh` check and its monitor \"{m}\""))
        .unwrap_or_else(|| ", the `ssh` check".to_string());
    if plan.settings.recorded {
        plan.step("records", Action::Ok, format!("[ssh] is in moi.toml{monitor}"));
    } else {
        plan.step("records", Action::Change, format!("write [ssh] to moi.toml; snapshot, CONTEXT.md{monitor}"));
    }
}

/// The server is reachable already: nothing to set up but the records.
struct Reachable;

impl Provider for Reachable {
    fn plan(&self, host: &Arc<dyn Host>, settings: Settings) -> Plan {
        let mut plan = Plan::new(settings);
        plan.step(
            "path",
            Action::Ok,
            format!("provider `none`: {} is reachable as it is; moi sets up nothing", plan.settings.hostname),
        );
        sshd_step(host.as_ref(), &mut plan);
        records_step(&mut plan);
        plan
    }

    fn apply(&self, _cx: &apply::Cx<'_>, _plan: &Plan, _archive: &Path) -> Result<Vec<String>, String> {
        Ok(Vec::new())
    }

    fn down(
        &self,
        cx: &apply::Cx<'_>,
        archive: &Path,
        _api_token: Option<Secret>,
        dry_run: bool,
    ) -> Result<Vec<String>, String> {
        // only the records were written
        apply::down(cx, archive, None, dry_run)
    }

    fn status(&self, _host: &Arc<dyn Host>, _settings: &Settings, _probe: bool) -> (bool, String) {
        (true, "provider `none`: nothing of moi's is in the path".to_string())
    }
}

struct Cloudflare;

impl Provider for Cloudflare {
    fn apply(&self, cx: &apply::Cx<'_>, plan: &Plan, archive: &Path) -> Result<Vec<String>, String> {
        apply::apply(cx, plan, archive)
    }

    fn down(
        &self,
        cx: &apply::Cx<'_>,
        archive: &Path,
        api_token: Option<Secret>,
        dry_run: bool,
    ) -> Result<Vec<String>, String> {
        apply::down(cx, archive, api_token, dry_run)
    }

    fn status(&self, host: &Arc<dyn Host>, settings: &Settings, probe: bool) -> (bool, String) {
        health(host, settings, probe)
    }

    fn plan(&self, host: &Arc<dyn Host>, settings: Settings) -> Plan {
        let docker = Docker::new(Arc::clone(host));
        let mut plan = Plan::new(settings);
        let hostname = plan.settings.hostname.clone();

        // 1. the tunnel
        let tunnel = match cloudflare::discover(host.as_ref(), &docker, plan.settings.tunnel_token.as_ref()) {
            Ok(tunnel) => tunnel,
            Err(why) => {
                if why == cloudflare::NO_TUNNEL || plan.settings.tunnel_token.is_some() {
                    plan.wants = Some(Want::TunnelToken);
                }
                plan.step("tunnel", Action::Stop, why);
                return plan;
            }
        };
        let stored = if tunnel.token.is_some() && plan.settings.tunnel_token.is_none() {
            format!("; its token is stored as secret {TUNNEL_TOKEN_SECRET}")
        } else {
            String::new()
        };
        plan.step(
            "tunnel",
            Action::Ok,
            format!("{} of account {}, found in {}{stored}", tunnel.id, tunnel.account, tunnel.source.describe()),
        );
        plan.tunnel = Some(tunnel.clone());

        // 2. what the API token may do
        let Some(token) = plan.settings.api_token.clone() else {
            plan.wants = Some(Want::ApiToken);
            plan.step(
                "credentials",
                Action::Stop,
                format!("an API token is needed: create one in the Cloudflare dashboard (My Profile → API Tokens) with Account → Cloudflare Tunnel → Edit and Zone → DNS → Edit for the zone of {hostname}; `moi ssh up` asks for it and keeps it as the secret {API_TOKEN_SECRET}"),
            );
            return plan;
        };
        let api = Api::new(host, token);
        let mut missing: Vec<String> = Vec::new();
        let mut trouble: Option<String> = None;
        match api.tunnel(&tunnel) {
            Ok(_) => {}
            Err(ApiError::Forbidden) => missing.push("Account → Cloudflare Tunnel → Edit".to_string()),
            Err(ApiError::Unauthorized) => {
                plan.wants = Some(Want::ApiToken);
                trouble = Some(format!(
                    "Cloudflare does not accept the API token (secret {API_TOKEN_SECRET}): create a new one"
                ))
            }
            Err(ApiError::NotFound) => {
                trouble = Some(format!(
                    "Cloudflare knows no tunnel {} in account {}: was it deleted?",
                    tunnel.id, tunnel.account
                ))
            }
            Err(e) => trouble = Some(e.to_string()),
        }
        if trouble.is_none() {
            match api.zone(&hostname) {
                Ok(Some(zone)) => plan.zone = Some(zone),
                Ok(None) | Err(ApiError::Forbidden) => {
                    missing.push(format!("Zone → DNS → Edit for the zone of {hostname}"))
                }
                Err(e) => trouble = Some(e.to_string()),
            }
        }
        if let Some(why) = trouble {
            plan.step("credentials", Action::Stop, why);
            return plan;
        }
        if !missing.is_empty() {
            plan.wants = Some(Want::ApiToken);
            plan.step(
                "credentials",
                Action::Stop,
                format!(
                    "the API token lacks: {} — add {} to the token (secret {API_TOKEN_SECRET})",
                    missing.join(" and "),
                    if missing.len() == 1 { "it" } else { "them" }
                ),
            );
            return plan;
        }
        let zone = plan.zone.clone().unwrap_or_default();
        plan.step("credentials", Action::Ok, format!("the API token may edit the tunnel and the DNS of {}", zone.1));

        // can the host serve every rule of the tunnel? A rule that reaches a container by name cannot
        let rules = match tunnel.local_config() {
            Some(path) => Ok(cloudflare::local_ingress(&host.read_to_string(Path::new(path)).unwrap_or_default())),
            None => api.configuration(&tunnel).map(|c| c["ingress"].as_array().cloned().unwrap_or_default()),
        };
        let rules = match rules {
            Ok(rules) => rules,
            Err(e) => {
                plan.step("ingress", Action::Stop, format!("the tunnel's configuration cannot be read: {e}"));
                return plan;
            }
        };
        let bound = cloudflare::container_rules(&rules, &hostname);
        if !bound.is_empty() {
            return plan_own(host, &docker, plan, &api, &rules, &bound);
        }

        // 3. the connector as a service of the host
        let unit = host.read_to_string(Path::new(cloudflare::UNIT)).unwrap_or_default();
        let serves_this = match tunnel.local_config() {
            Some(_) => !unit.is_empty(),
            None => cloudflare::unit_token(host.as_ref(), &unit)
                .as_deref()
                .and_then(cloudflare::decode_token)
                .is_some_and(|(_, id)| id == tunnel.id),
        };
        if !connector_step(host, &mut plan, serves_this) {
            return plan;
        }

        // 4. a container that serves the same tunnel
        for connector in cloudflare::connectors(&docker) {
            let same =
                connector.token.as_deref().and_then(cloudflare::decode_token).is_some_and(|(_, id)| id == tunnel.id);
            if !same || (!connector.running && connector.restart == "no") {
                continue;
            }
            match &connector.orchestrator {
                // it would be brought back: said, never stopped
                Some(how) => plan.step("container", Action::Note, format!("{} also serves this tunnel and is managed by {how} — moi does not stop it; `moi ssh status` shows the second connector until it is gone", connector.name)),
                None => {
                    let boot = connector.compose_dir.as_ref().map(|dir| format!("; its stack {dir} is left out of moi's boot.compose_up from now on, and its compose file is renamed `.pre-moi` so that no other `docker compose up` starts it")).unwrap_or_default();
                    plan.step("container", Action::Change, format!("stop {} and set its restart policy to `no` (was `{}`){boot}. Nothing is deleted", connector.name, connector.restart));
                    plan.retire.push(connector);
                }
            }
        }

        // 5. the ingress rule
        let merged = match tunnel.local_config() {
            Some(path) => {
                let yaml = host.read_to_string(Path::new(path)).unwrap_or_default();
                let (new, merge) = cloudflare::local_config_with(&yaml, &hostname, cloudflare::SERVICE);
                if merge != Merge::Unchanged {
                    plan.local_config = Some(new);
                }
                Ok(merge)
            }
            None => api.configuration(&tunnel).map(|config| {
                let rules = config["ingress"].as_array().cloned().unwrap_or_default();
                let (new, merge) = cloudflare::merge_ingress(&rules, &hostname, cloudflare::SERVICE);
                if merge != Merge::Unchanged {
                    plan.ingress = Some(new);
                }
                merge
            }),
        };
        match merged {
            Ok(Merge::Unchanged) => plan.step("ingress", Action::Adopt, format!("{hostname} → {} is there already: adopted, unchanged", cloudflare::SERVICE)),
            Ok(Merge::Service(old)) => plan.step("ingress", Action::Change, format!("{hostname} exists: adopted, its service changes from {old} to {} (every other rule stays as it is)", cloudflare::SERVICE)),
            Ok(Merge::Added) => plan.step("ingress", Action::Change, format!("add {hostname} → {} (every other rule stays, the catch-all stays last)", cloudflare::SERVICE)),
            Err(e) => {
                plan.step("ingress", Action::Stop, format!("the tunnel's configuration cannot be read: {e}"));
                return plan;
            }
        }

        // 6. DNS
        match api.dns_records(&zone.0, &hostname).map(|records| cloudflare::dns_action(&records, &tunnel.target())) {
            Ok(Dns::Adopt) => plan.step(
                "dns",
                Action::Adopt,
                format!("CNAME {hostname} → {} is there already: adopted", tunnel.target()),
            ),
            Ok(Dns::Create) => {
                plan.create_dns = true;
                plan.step("dns", Action::Change, format!("create a proxied CNAME {hostname} → {}", tunnel.target()));
            }
            Ok(Dns::Elsewhere(what)) => {
                plan.step("dns", Action::Stop, format!("{hostname} already points somewhere else ({what}). moi does not overwrite DNS it did not create: remove that record or choose another name"));
                return plan;
            }
            Err(e) => {
                plan.step("dns", Action::Stop, format!("the DNS records of {} cannot be read: {e}", zone.1));
                return plan;
            }
        }

        // 7–10
        sshd_step(host.as_ref(), &mut plan);
        browser_step(host.as_ref(), &mut plan, &api, &tunnel.account);
        plan.step("verify", Action::Note, format!("afterwards: an SSH handshake through https://{hostname}/"));
        records_step(&mut plan);
        plan
    }
}

/// The plan when the server's tunnel must stay with its container: SSH on a tunnel of moi's
/// (created, or adopted from an earlier `up`), the host's connector for it alone, the SSH rule moved
/// over and the hostname's DNS pointed at it. The server's tunnel, its container and its other rules
/// stay as they are.
fn plan_own(
    host: &Arc<dyn Host>,
    docker: &Docker,
    mut plan: Plan,
    api: &Api,
    rules: &[Value],
    bound: &[String],
) -> Plan {
    let hostname = plan.settings.hostname.clone();
    let Some(shared) = plan.tunnel.clone() else { return plan };
    let zone = plan.zone.clone().unwrap_or_default();
    let name = cloudflare::own_tunnel_name(&hostname);
    if plan.settings.tunnel_token.is_some() {
        plan.step("tunnel", Action::Stop, format!(
            "the tunnel in secret {TUNNEL_TOKEN_SECRET} has rules that reach containers by name ({}), which a connector on the host cannot serve. Remove that secret and run `moi ssh up` again: moi then gives SSH a tunnel of its own and leaves that one as it is",
            bound.join(", ")
        ));
        return plan;
    }
    let id = match api.find_tunnel(&shared.account, &name) {
        Ok(id) => id,
        Err(e) => {
            plan.step("own tunnel", Action::Stop, format!("the account's tunnels cannot be listed: {e}"));
            return plan;
        }
    };
    let why = format!(
        "the rules of {} reach containers by name ({}), which only a connector inside Docker resolves",
        shared.id,
        bound.join(", ")
    );
    match &id {
        Some(id) => plan.step("own tunnel", Action::Adopt, format!("{name} ({id}) carries SSH alone: adopted ({why})")),
        None => plan.step(
            "own tunnel",
            Action::Change,
            format!("create {name}, a tunnel for SSH alone: {why}. That tunnel, its other rules and its container stay as they are"),
        ),
    }
    let own_tunnel = |id: &str| Tunnel {
        account: shared.account.clone(),
        id: id.to_string(),
        token: None,
        source: cloudflare::Source::Config,
    };

    // 3. the connector, for the own tunnel
    let unit = host.read_to_string(Path::new(cloudflare::UNIT)).unwrap_or_default();
    let serves_this = id.as_deref().is_some_and(|id| {
        cloudflare::unit_token(host.as_ref(), &unit)
            .as_deref()
            .and_then(cloudflare::decode_token)
            .is_some_and(|(_, t)| t == id)
    });
    if !connector_step(host, &mut plan, serves_this) {
        return plan;
    }

    // 4. the container keeps the server's tunnel
    for connector in cloudflare::connectors(docker) {
        let same = connector.token.as_deref().and_then(cloudflare::decode_token).is_some_and(|(_, t)| t == shared.id);
        if same && (connector.running || connector.restart != "no") {
            plan.step(
                "container",
                Action::Note,
                format!("{} keeps serving {} and its other rules: it stays as it is", connector.name, shared.id),
            );
        }
    }

    // 5. the ingress: the rule on the own tunnel, and off the server's
    let own_rules = id
        .as_deref()
        .and_then(|id| api.configuration(&own_tunnel(id)).ok())
        .and_then(|c| c["ingress"].as_array().cloned())
        .unwrap_or_default();
    let (merged, merge) = cloudflare::merge_ingress(&own_rules, &hostname, cloudflare::SERVICE);
    if merge == Merge::Unchanged {
        plan.step("ingress", Action::Adopt, format!("{name}: {hostname} → {} is there already", cloudflare::SERVICE));
    } else {
        plan.ingress = Some(merged);
        plan.step(
            "ingress",
            Action::Change,
            format!("{name}: {hostname} → {}, then the catch-all", cloudflare::SERVICE),
        );
    }
    let mut remove_rule = false;
    if let Some(rule) = rules.iter().find(|r| r["hostname"] == hostname.as_str()) {
        match shared.local_config() {
            Some(path) => plan.step(
                "ingress",
                Action::Note,
                format!("{path} keeps its rule for {hostname}, which nothing reaches once DNS points at {name}: take it out when convenient"),
            ),
            None => {
                remove_rule = true;
                plan.step(
                    "ingress",
                    Action::Change,
                    format!(
                        "remove the rule {hostname} → {} from {} once DNS points at {name} (every other rule stays)",
                        rule["service"].as_str().unwrap_or_default(),
                        shared.id
                    ),
                );
            }
        }
    }

    // 6. DNS: at the own tunnel
    let records = match api.dns_records(&zone.0, &hostname) {
        Ok(records) => records,
        Err(e) => {
            plan.step("dns", Action::Stop, format!("the DNS records of {} cannot be read: {e}", zone.1));
            return plan;
        }
    };
    let cname_to = |target: &str| {
        records
            .iter()
            .find(|r| r["type"] == "CNAME" && r["content"].as_str().unwrap_or_default().trim_end_matches('.') == target)
    };
    let mut repoint = None;
    if let Some(id) = id.as_deref()
        && cname_to(&own_tunnel(id).target()).is_some()
    {
        plan.step("dns", Action::Adopt, format!("CNAME {hostname} → {name} is there already: adopted"));
    } else if let Some(record) = cname_to(&shared.target()) {
        repoint = Some(record["id"].as_str().unwrap_or_default().to_string());
        plan.step("dns", Action::Change, format!("point CNAME {hostname} from {} to {name}", shared.target()));
    } else if records.is_empty() {
        plan.create_dns = true;
        plan.step("dns", Action::Change, format!("create a proxied CNAME {hostname} → {name}"));
    } else {
        let what: Vec<String> = records
            .iter()
            .map(|r| {
                format!("{} {}", r["type"].as_str().unwrap_or_default(), r["content"].as_str().unwrap_or_default())
            })
            .collect();
        plan.step("dns", Action::Stop, format!("{hostname} already points somewhere else ({}). moi does not overwrite DNS it did not create: remove that record or choose another name", what.join(", ")));
        return plan;
    }
    plan.own = Some(Own { name, id, shared, remove_rule, repoint });

    // 7–10
    sshd_step(host.as_ref(), &mut plan);
    let account = plan.own.as_ref().map(|o| o.shared.account.clone()).unwrap_or_default();
    browser_step(host.as_ref(), &mut plan, api, &account);
    plan.step("verify", Action::Note, format!("afterwards: an SSH handshake through https://{hostname}/"));
    records_step(&mut plan);
    plan
}

/// Step 3: the connector as a service of the host, for the tunnel the unit should serve
/// (`serves_this`: the unit there serves it already). False when the plan stops here.
fn connector_step(host: &Arc<dyn Host>, plan: &mut Plan, serves_this: bool) -> bool {
    let have = |tool: &str| {
        ["/usr/bin", "/usr/local/bin", "/usr/sbin", "/bin"].iter().any(|dir| host.exists(&Path::new(dir).join(tool)))
    };
    let mut todo: Vec<String> = Vec::new();
    if !have("cloudflared") {
        if !have("apt-get") {
            plan.step("connector", Action::Stop, "cloudflared is not installed and this system has no apt: install it (https://pkg.cloudflare.com), then run `moi ssh up` again");
            return false;
        }
        plan.install_binary = true;
        todo.push(
            "install cloudflared from Cloudflare's apt repository (signing key checked against the one moi knows)"
                .to_string(),
        );
    }
    let active = serves_this
        && host
            .run(&Cmd::new("systemctl").args(["is-active", "--quiet", "cloudflared.service"]))
            .is_ok_and(|o| o.status == 0);
    if !active {
        plan.install_service = true;
        todo.push(if serves_this {
            "start cloudflared.service".to_string()
        } else {
            "`cloudflared service install` (its own unit, started at boot)".to_string()
        });
    }
    if host.read_to_string(Path::new(cloudflare::DROP_IN)).ok().as_deref()
        != Some(drop_in(&plan.settings.metrics).as_str())
    {
        plan.write_drop_in = true;
        todo.push(format!("drop-in {} (metrics on {})", cloudflare::DROP_IN, plan.settings.metrics));
    }
    if todo.is_empty() {
        plan.step(
            "connector",
            Action::Ok,
            format!("cloudflared.service runs this tunnel on the host, metrics on {}", plan.settings.metrics),
        );
    } else {
        plan.step("connector", Action::Change, format!("{}; then wait for an edge connection", todo.join("; ")));
    }
    true
}

/// The plan as people read it.
pub fn render(plan: &Plan) -> String {
    let mut out = format!(
        "moi ssh up — {} ({})\n",
        plan.settings.hostname,
        if plan.settings.provider == SshProvider::None { "provider none" } else { "Cloudflare Tunnel" }
    );
    for step in &plan.steps {
        let mark = match step.action {
            Action::Ok => "ok    ",
            Action::Adopt => "adopt ",
            Action::Change => "change",
            Action::Note => "note  ",
            Action::Stop => "STOP  ",
        };
        out.push_str(&format!("  {mark}  {:<12} {}\n", step.name, step.text));
    }
    if plan.stopped().is_some() {
        out.push_str("nothing was changed: the run cannot go on (see STOP above)\n");
    } else if plan.changes() == 0 {
        out.push_str("everything already up to date\n");
    }
    out
}

// ------------------------------------------------------------------------------------------------ the client side

/// Quote for a POSIX shell.
fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// The one command for a computer, and what to say below it. The computer connects with Cloudflare's
/// own client, `cloudflared access ssh`, as a `ProxyCommand` (ARCHITECTURE.md § SSH (The client)): the command
/// checks it is there, pins the server's host key in a file of its own, and puts one marked `Host`
/// block in front of `~/.ssh/config`, replacing an earlier one. Running it again changes nothing.
/// The block names cloudflared by its full path, for programs that start `ssh` without the shell's `PATH`.
pub fn connect(host: &dyn Host, settings: &Settings) -> Result<String, Error> {
    let key_file = "/etc/ssh/ssh_host_ed25519_key.pub";
    let key = host
        .read_to_string(Path::new(key_file))
        .map_err(|e| Error::host(format!("cannot read the host key {key_file} (is sshd installed?)"), e))?;
    // type and key, without the comment (it names the machine, not the key)
    let host_key: Vec<&str> = key.split_whitespace().take(2).collect();
    if host_key.len() != 2 {
        return Err(Error::Usage(format!("{key_file} is not a public key")));
    }
    let alias = &settings.alias;
    let plain = |s: &str| !s.is_empty() && s.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    if !plain(alias) || !plain(&settings.user) {
        return Err(Error::Usage(format!(
            "`{alias}` and `{}` must be plain names (letters, digits, `.`, `_`, `-`) to go into an SSH configuration: set [ssh] alias and user",
            settings.user
        )));
    }
    let hostname = &settings.hostname;
    let known = format!("~/.ssh/known_hosts_{alias}");
    let (begin, end) = (format!("# >>> moi ssh {alias}"), format!("# <<< moi ssh {alias}"));
    Ok(format!(
        "(\n\
         set -e\n\
         cf=$(command -v cloudflared) || {{ echo 'First install cloudflared: brew install cloudflared (macOS), or from https://pkg.cloudflare.com (Linux).' >&2; exit 1; }}\n\
         case $cf in (*' '*) cf=cloudflared ;; (/*) ;; (*) cf=cloudflared ;; esac\n\
         mkdir -p ~/.ssh && chmod 700 ~/.ssh && touch ~/.ssh/config\n\
         printf '%s\\n' {pin} > {known}\n\
         {{ cat <<EOF\n\
         {begin}\n\
         Host {alias}\n\
         \x20 HostName {hostname}\n\
         \x20 User {user}\n\
         \x20 ProxyCommand $cf access ssh --hostname %h\n\
         \x20 UserKnownHostsFile {known}\n\
         \x20 StrictHostKeyChecking yes\n\
         \x20 ServerAliveInterval 15\n\
         \x20 ServerAliveCountMax 3\n\
         \x20 SendEnv COLORTERM\n\
         Match all\n\
         {end}\n\
         EOF\n\
         sed '/^{begin}$/,/^{end}$/d' ~/.ssh/config; }} > ~/.ssh/config.moi-new\n\
         cat ~/.ssh/config.moi-new > ~/.ssh/config && rm ~/.ssh/config.moi-new\n\
         echo 'Done. Connect with: ssh {alias}'\n\
         )\n\n\
         Run this on each computer (macOS or Linux) that should reach the server with `ssh {alias}`.\n\
         It needs Cloudflare's `cloudflared` there, which carries SSH through the tunnel (`cloudflared access ssh`),\n\
         and writes one block at the top of ~/.ssh/config and the server's host key to {known}, so the first\n\
         connection already checks it. Undo: delete that block and {known}.\n\
         If the computer's key is not allowed yet: on the server, run `sudo moi ssh authorize '<the line of ~/.ssh/id_ed25519.pub>'`.\n",
        pin = quoted(&format!("{hostname} {}", host_key.join(" "))),
        user = settings.user,
    ))
}

/// What happened to a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Authorized {
    Added(String),
    AlreadyThere(String),
}

/// A public key line as `authorized_keys` takes it: type, key, optional comment. The same types and
/// RSA minimum as devbox's pairing: Ed25519, ECDSA (NIST curves), their security-key forms, RSA from
/// 3072 bits.
pub fn valid_key(line: &str) -> Result<(String, String, String), String> {
    let mut parts = line.split_whitespace();
    let (Some(kind), Some(blob)) = (parts.next(), parts.next()) else {
        return Err("a public key line looks like `ssh-ed25519 AAAA… comment` (the content of a .pub file)".to_string());
    };
    let comment = parts.collect::<Vec<_>>().join(" ");
    let allowed = [
        "ssh-ed25519",
        "sk-ssh-ed25519@openssh.com",
        "ecdsa-sha2-nistp256",
        "ecdsa-sha2-nistp384",
        "ecdsa-sha2-nistp521",
        "sk-ecdsa-sha2-nistp256@openssh.com",
        "ssh-rsa",
    ];
    if !allowed.contains(&kind) {
        return Err(format!(
            "`{kind}` is not a key type moi accepts (Ed25519, ECDSA or RSA of 3072 bits and more); is this a private key or an options line?"
        ));
    }
    let raw = cloudflare::base64_decode(blob)
        .filter(|raw| blob.len() >= 16 && raw.len() > 4)
        .ok_or_else(|| "the key itself is not base64: copy the whole line of the .pub file".to_string())?;
    // the blob begins with its own type: length, then the name
    let field = |at: usize| -> Option<(&[u8], usize)> {
        let len = usize::try_from(u32::from_be_bytes(raw.get(at..at + 4)?.try_into().ok()?)).ok()?;
        Some((raw.get(at + 4..at + 4 + len)?, at + 4 + len))
    };
    let (inner, mut at) = field(0).ok_or_else(|| "the key is cut off".to_string())?;
    if inner != kind.as_bytes() {
        return Err("the key does not match the type written in front of it".to_string());
    }
    if kind == "ssh-rsa" {
        // exponent, then the modulus: its length is the key's size
        let modulus = field(at).and_then(|(_, next)| {
            at = next;
            field(at)
        });
        let bits = modulus.map_or(0, |(m, _)| m.iter().skip_while(|b| **b == 0).count() * 8);
        if bits < 3072 {
            return Err(format!(
                "this RSA key has {bits} bits; moi accepts RSA from 3072 bits (better: `ssh-keygen -t ed25519`)"
            ));
        }
    }
    Ok((kind.to_string(), blob.to_string(), comment))
}

/// Allow a key to log in as `user`: appended to the user's `authorized_keys`, once.
pub fn authorize(host: &dyn Host, user: &str, key: &str, name: Option<&str>) -> Result<Authorized, Error> {
    // a file with the key in it, or the line itself
    let line = match host.read_to_string(Path::new(key.trim())) {
        Ok(content) if !key.trim().contains(' ') => content,
        _ => key.to_string(),
    };
    let line = line.lines().map(str::trim).find(|l| !l.is_empty() && !l.starts_with('#')).unwrap_or_default();
    let (kind, blob, comment) = valid_key(line).map_err(Error::Usage)?;
    let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap_or_default();
    let account: Vec<&str> =
        passwd.lines().map(|l| l.split(':').collect::<Vec<_>>()).find(|f| f.first() == Some(&user)).unwrap_or_default();
    let (Some(uid), Some(gid), Some(home)) = (
        account.get(2).and_then(|v| v.parse::<u32>().ok()),
        account.get(3).and_then(|v| v.parse::<u32>().ok()),
        account.get(5),
    ) else {
        return Err(Error::Usage(format!(
            "there is no user {user} on this machine ([ssh] user in moi.toml says who logs in)"
        )));
    };
    let dir = Path::new(home).join(".ssh");
    let file = dir.join("authorized_keys");
    let label = name.map(str::to_string).filter(|n| !n.is_empty()).unwrap_or(comment);
    let existing = host.read_to_string(&file).unwrap_or_default();
    if existing.lines().any(|l| l.split_whitespace().any(|word| word == blob)) {
        return Ok(Authorized::AlreadyThere(label));
    }
    host.create_dir_all(&dir, 0o700).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
    let _ = host.set_mode(&dir, 0o700);
    let _ = host.set_owner(&dir, uid, gid);
    let mut text = existing;
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(format!("{kind} {blob} {label}").trim_end());
    text.push('\n');
    host.write(&file, text.as_bytes(), 0o600)
        .map_err(|e| Error::host(format!("cannot write {}", file.display()), e))?;
    let _ = host.set_mode(&file, 0o600);
    let _ = host.set_owner(&file, uid, gid);
    Ok(Authorized::Added(label))
}

// ------------------------------------------------------------------------------------------------ health and status

/// The tunnel's health as the `ssh` check reports it: up or down, and the message (stable: monitors
/// and people read it). `probe` adds the handshake through the public name.
pub fn health(host: &Arc<dyn Host>, settings: &Settings, probe: bool) -> (bool, String) {
    let running = host
        .run(&Cmd::new("systemctl").args(["is-active", "--quiet", "cloudflared.service"]))
        .is_ok_and(|o| o.status == 0);
    if !running {
        return (false, "SSH tunnel down: cloudflared not running".to_string());
    }
    let connections = match apply::ready(host, &settings.metrics) {
        Ok(0) => return (false, "SSH tunnel down: no edge connections".to_string()),
        Ok(n) => n,
        Err(error) => return (false, format!("SSH tunnel down: metrics not answering ({error})")),
    };
    let hostname = &settings.hostname;
    if !probe {
        return (true, format!("SSH tunnel up: {connections} edge connections ({hostname})"));
    }
    match apply::handshake(host, hostname) {
        Ok(ms) => (true, format!("SSH tunnel up: {connections} edge connections ({hostname}), handshake {ms} ms")),
        // the tunnel answers; the client's `cloudflared access ssh` signs in before SSH goes through
        Err(e) if e.stage == "access" => {
            (true, format!("SSH tunnel up: {connections} edge connections ({hostname}), behind Cloudflare Access"))
        }
        Err(e) => (false, format!("SSH tunnel down: public handshake failed ({}: {})", e.stage, e.error)),
    }
}

/// `SHA256:…` of a public key, as `ssh-keygen -l` prints it.
pub fn fingerprint(blob: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let raw = cloudflare::base64_decode(blob)?;
    Some(format!("SHA256:{}", crate::context::share::base64(&Sha256::digest(&raw)).trim_end_matches('=')))
}

/// The lines of `user`'s `authorized_keys`, without comments and empty ones.
fn authorized_key_lines(host: &dyn Host, user: &str) -> Vec<String> {
    let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap_or_default();
    let Some(home) = passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .find(|f| f.first() == Some(&user))
        .and_then(|f| f.get(5).map(|h| (*h).to_string()))
    else {
        return Vec::new();
    };
    let file = host.read_to_string(&Path::new(&home).join(".ssh/authorized_keys")).unwrap_or_default();
    file.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')).map(str::to_string).collect()
}

/// The keys that may log in as `user`: fingerprint and comment, never the key.
pub fn authorized_keys(host: &dyn Host, user: &str) -> Vec<(String, String)> {
    authorized_key_lines(host, user)
        .iter()
        .filter_map(|line| {
            // options may come first: the key is the word after its type
            let words: Vec<&str> = line.split_whitespace().collect();
            let at =
                words.iter().position(|w| w.starts_with("ssh-") || w.starts_with("ecdsa-") || w.starts_with("sk-"))?;
            Some((fingerprint(words.get(at + 1)?)?, words.get(at + 2..).unwrap_or_default().join(" ")))
        })
        .collect()
}

/// Everything `moi ssh status` shows.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub hostname: String,
    pub alias: String,
    pub provider: SshProvider,
    /// The tunnel's health: the check's message, with the public handshake.
    pub up: bool,
    pub message: String,
    pub connector_version: Option<String>,
    /// Containers that connect the same tunnel besides the host's service.
    pub other_connectors: Vec<String>,
    /// The ingress rule's service, when Cloudflare could be asked.
    pub ingress: Option<String>,
    pub dns: Option<String>,
    pub sshd: Vec<String>,
    pub keys: Vec<(String, String)>,
    /// A change made over the tunnel waits for `moi ssh confirm`.
    pub awaiting_confirmation: bool,
}

pub fn status(host: &Arc<dyn Host>, settings: &Settings, awaiting_confirmation: bool) -> Status {
    let docker = Docker::new(Arc::clone(host));
    let mut status = Status {
        hostname: settings.hostname.clone(),
        alias: settings.alias.clone(),
        provider: settings.provider,
        up: true,
        message: "provider `none`: nothing of moi's is in the path".to_string(),
        connector_version: None,
        other_connectors: Vec::new(),
        ingress: None,
        dns: None,
        sshd: sshd_findings(host.as_ref()).unwrap_or_default(),
        keys: authorized_keys(host.as_ref(), &settings.user),
        awaiting_confirmation,
    };
    (status.up, status.message) = provider(settings.provider).status(host, settings, true);
    if settings.provider == SshProvider::None {
        return status;
    }
    status.connector_version = host
        .run(&Cmd::new("cloudflared").arg("--version"))
        .ok()
        .filter(|o| o.status == 0)
        .map(|o| o.stdout_str().trim().to_string());
    if let Ok(tunnel) = cloudflare::discover(host.as_ref(), &docker, settings.tunnel_token.as_ref()) {
        status.other_connectors = cloudflare::connectors(&docker)
            .into_iter()
            .filter(|c| {
                c.running
                    && c.token.as_deref().and_then(cloudflare::decode_token).is_some_and(|(_, id)| id == tunnel.id)
            })
            .map(|c| c.name)
            .collect();
        if let Some(token) = settings.api_token.clone() {
            let api = Api::new(host, token);
            let rules = match tunnel.local_config() {
                Some(path) => {
                    Some(cloudflare::local_ingress(&host.read_to_string(Path::new(path)).unwrap_or_default()))
                }
                None => api.configuration(&tunnel).ok().map(|c| c["ingress"].as_array().cloned().unwrap_or_default()),
            };
            status.ingress = rules.map(|rules| {
                rules.iter().find(|r| r["hostname"] == settings.hostname.as_str()).map_or_else(
                    || "no rule for this name".to_string(),
                    |r| r["service"].as_str().unwrap_or_default().to_string(),
                )
            });
            status.dns = api
                .zone(&settings.hostname)
                .ok()
                .flatten()
                .and_then(|zone| api.dns_records(&zone.0, &settings.hostname).ok())
                .map(|records| match cloudflare::dns_action(&records, &tunnel.target()) {
                    Dns::Adopt => format!("CNAME → {}", tunnel.target()),
                    Dns::Create => "no record".to_string(),
                    Dns::Elsewhere(what) => format!("points elsewhere: {what}"),
                });
        }
    }
    status
}

pub fn render_status(status: &Status) -> String {
    let mut out = format!(
        "ssh {} — {}\n  {} {}\n",
        status.alias,
        status.hostname,
        if status.up { "✓" } else { "✗" },
        status.message
    );
    if let Some(version) = &status.connector_version {
        out.push_str(&format!("  connector  {version}\n"));
    }
    for name in &status.other_connectors {
        out.push_str(&format!("  ⚠ container {name} still connects the same tunnel: stop it where it is managed\n"));
    }
    if let Some(ingress) = &status.ingress {
        out.push_str(&format!("  ingress    {} → {ingress}\n", status.hostname));
    }
    if let Some(dns) = &status.dns {
        out.push_str(&format!("  dns        {dns}\n"));
    }
    for finding in &status.sshd {
        out.push_str(&format!("  ⚠ {finding}\n"));
    }
    out.push_str(&format!("  keys       {} allowed to log in\n", status.keys.len()));
    for (fingerprint, comment) in &status.keys {
        out.push_str(&format!("             {fingerprint} {comment}\n"));
    }
    if status.awaiting_confirmation {
        out.push_str("  ⚠ a change made over the tunnel waits for `moi ssh confirm` (from a new connection); without it, it is undone\n");
    }
    out
}
