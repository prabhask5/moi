//! `moi ssh`: reaching the server with `ssh <name>` from any computer, through moi's own Cloudflare
//! Tunnel and behind Cloudflare Access, on a path that does not depend on Docker or the reverse
//! proxy (ARCHITECTURE.md § SSH).
//!
//! `up` is a plan and its apply over the pieces of `crate::cloudflare`: the tunnel and its connector,
//! the Access application, the rule, the DNS record, then sshd. `down` removes what moi made and puts
//! nothing back. A change made through the tunnel itself runs behind a timer that undoes it unless
//! it is confirmed from a new connection.

pub mod session;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};

use crate::cloudflare::pieces::{Account, Foreign, Pieces, Was};
use crate::cloudflare::{Api, ApiError, Zone, pieces, token, tunnel};
use crate::config::{Loaded, Secret};
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::net::Client;
use crate::state::StateDir;
use crate::state::db::Db;
use crate::system::names::Tool;
use crate::talk::{Change, Place, Question, Steps};

/// Where the rule sends connections: the host's own sshd.
pub const SERVICE: &str = "ssh://localhost:22";
/// How long the user has to confirm a change made over the tunnel.
pub const CONFIRM: Duration = Duration::from_secs(300);
pub const ROLLBACK_UNIT: &str = "moi-ssh-rollback";
pub const APPLY_UNIT: &str = "moi-ssh-apply";
const PENDING: &str = "ssh.pending";
/// Password logins off. First in its directory: sshd takes the first value it reads.
pub const SSHD_DROP_IN: &str = "/etc/ssh/sshd_config.d/00-moi-keys-only.conf";
/// The certificate authority of the terminal in a browser, and the drop-in that makes sshd trust it.
pub const ACCESS_CA: &str = "/etc/ssh/moi-access-ca.pub";
pub const ACCESS_DROP_IN: &str = "/etc/ssh/sshd_config.d/00-moi-access.conf";
/// The comment of a second name moi gives the user's account, by which `down` knows it again.
pub const ALIAS_MARK: &str = "signing in through Cloudflare Access (moi)";

/// Whether an account's comment (`/etc/passwd`'s fifth field) marks it as moi's second name for the
/// user's account, for Cloudflare Access's sign-in: it is moi's, made again by `moi ssh up`, and no
/// account of the user's, so a restore does not list it as a second user with the same home.
pub fn is_access_alias(comment: &str) -> bool {
    comment.ends_with(ALIAS_MARK)
}

const BLOCK_BEGIN: &str = "# >>> moi ssh up (managed block: `moi ssh down` removes it)";
const BLOCK_END: &str = "# <<< moi ssh up";

/// What `[ssh]` says, with every default filled in.
#[derive(Debug, Clone)]
pub struct Settings {
    pub hostname: String,
    pub alias: String,
    pub user: String,
    pub metrics: String,
    pub monitor: Option<String>,
    /// Whether `up` turns password logins off.
    pub keys_only: bool,
    /// Whether the Access application opens a terminal in the browser.
    pub browser: bool,
    /// Whether that terminal comes back to its session.
    pub lasting_session: bool,
    /// Whether `[ssh]` in `moi.toml` already says all of this.
    pub recorded: bool,
}

fn settings_for(host: &dyn Host, config: &crate::config::Config, hostname: String) -> Settings {
    let ssh = &config.ssh;
    Settings {
        recorded: ssh.enabled && ssh.hostname.as_deref() == Some(hostname.as_str()),
        hostname,
        alias: ssh.alias.clone().unwrap_or_else(|| config.server.name.clone()),
        user: ssh
            .user
            .clone()
            .or_else(|| host.env("SUDO_USER"))
            .filter(|u| !u.is_empty())
            .unwrap_or_else(|| "root".to_string()),
        metrics: crate::cloudflare::tunnel::metrics(host),
        monitor: crate::monitors::check_monitor(config, "ssh"),
        keys_only: ssh.keys_only,
        browser: ssh.browser,
        lasting_session: ssh.lasting_session,
    }
}

/// What `[ssh]` says, for everything but `up`. `None` when the section is absent, switched off or
/// has no hostname.
pub fn settings_of(host: &dyn Host, config: &crate::config::Config) -> Option<Settings> {
    let hostname = config.ssh.hostname.clone().filter(|_| config.ssh.enabled)?;
    Some(settings_for(host, config, hostname))
}

pub fn settings(host: &dyn Host, loaded: &Loaded) -> Result<Settings, Error> {
    settings_of(host, &loaded.config).ok_or_else(|| {
        Error::Usage("SSH from anywhere is not set up on this server: `moi ssh up` sets it up".to_string())
    })
}

/// What a step of the plan amounts to.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Action {
    /// As it should be.
    Ok,
    /// Will be made, changed or replaced.
    Change,
    /// Said, not done: something for the user.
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

/// Who may be asked while the plan is made.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Asking {
    /// Nobody: a dry run, a rebuild.
    Nobody,
    /// The person at the terminal: for the token, the address, and what sits on the name.
    Owner,
    /// Nobody, and what sits on the name was agreed to: the unit behind the rollback timer.
    Agreed,
}

/// What `moi ssh up` would do, and everything the apply needs to do it.
#[derive(Debug, Clone)]
pub struct Plan {
    pub settings: Settings,
    pub steps: Vec<Step>,
    token: Option<Secret>,
    zone: Zone,
    email: String,
    /// What sits on the name, is not moi's, and goes: the user said yes.
    replace: Vec<Foreign>,
    /// The application's type: `ssh` with the terminal in a browser, else `self_hosted`.
    app_kind: &'static str,
    /// Second names to create for the user: Cloudflare's terminal logs in as the name before `@`.
    alias_user: Option<String>,
    /// The second name whose terminal keeps its session.
    session: Option<String>,
    /// Password logins are on and can be turned off without locking the user out.
    close_passwords: bool,
    /// The name answers already (somebody's record, or moi's) and this run changes the way to it.
    touches_the_path: bool,
    /// Where `up` keeps what it replaces, chosen with the plan so the question can name its way back.
    archive: PathBuf,
}

impl Plan {
    fn new(settings: Settings) -> Self {
        Self {
            settings,
            steps: Vec::new(),
            token: None,
            zone: Zone::default(),
            email: String::new(),
            replace: Vec::new(),
            app_kind: "ssh",
            alias_user: None,
            session: None,
            close_passwords: false,
            touches_the_path: false,
            archive: PathBuf::new(),
        }
    }

    fn step(&mut self, name: &'static str, action: Action, text: impl Into<String>) {
        self.steps.push(Step { name, action, text: text.into() });
    }

    fn stop(mut self, name: &'static str, text: impl Into<String>) -> Self {
        self.step(name, Action::Stop, text);
        self
    }

    /// Why nothing can be applied, if so.
    pub fn stopped(&self) -> Option<&Step> {
        self.steps.iter().find(|s| s.action == Action::Stop)
    }

    pub fn changes(&self) -> usize {
        self.steps.iter().filter(|s| s.action == Action::Change).count()
    }

    /// Settings the command line chose (`--user`, `--no-browser`, `--passwords`) that `[ssh]` does not
    /// say yet: moi's block is written again, with them.
    pub fn record_again(&mut self) {
        if !self.settings.recorded {
            return;
        }
        self.settings.recorded = false;
        for step in self.steps.iter_mut().filter(|s| s.name == "records") {
            step.action = Action::Change;
            step.text = "write the settings this run chose into [ssh] in moi.toml; snapshot and CONTEXT.md".to_string();
        }
    }
}

#[derive(Debug)]
pub struct Cx<'a> {
    pub host: &'a Arc<dyn Host>,
    pub loaded: &'a Loaded,
    pub state: &'a StateDir,
    pub db: &'a Db,
}

impl Cx<'_> {
    fn run(&self, program: &str, args: &[&str]) -> Result<(), String> {
        let line = format!("{program} {}", args.join(" "));
        match self.host.run(&Cmd::new(program).args(args.iter().copied()).timeout(Duration::from_secs(600))) {
            Ok(out) if out.status == 0 => Ok(()),
            Ok(out) => Err(format!("`{line}` failed: {}", self.loaded.masker.mask(out.stderr_str().trim()))),
            Err(e) => Err(format!("`{line}` could not run: {e}")),
        }
    }

    fn server(&self) -> &str {
        &self.loaded.config.server.name
    }
}

/// The steps a fresh account needs at Cloudflare before Access can be used, with the values to type
/// (Cloudflare's documentation, "Create a Zero Trust organization").
pub(crate) fn organisation(server: &str) -> Steps {
    organisation_then(
        server,
        "moi asks Cloudflare for the organisation again as soon as you press Enter below.",
        "Cloudflare can take a minute after the last click: press Enter again.",
    )
}

/// [`organisation`], with what shows it worked and what to do when it did not.
fn organisation_then(server: &str, check: &str, again: &str) -> Steps {
    Steps::new(
        "At Cloudflare: make the account's Zero Trust organisation (free, a few minutes)",
        check,
        format!("{again} If the onboarding stopped at the payment step, finish it: the Free plan needs that step and charges nothing."),
    )
    .why("The sign-in in front of a name (Cloudflare Access) is part of Zero Trust, and this Cloudflare account has no Zero Trust organisation yet. What moi uses there is in the Free plan.")
    .open("Cloudflare dashboard", "https://dash.cloudflare.com/")
    .step("Sign in, choose the account your domain is in, then select Zero Trust in the menu on the left.")
    .step(format!(
        "On the onboarding screen, type a team name: any name not taken, for example {server}. It becomes {server}.cloudflareaccess.com, the address of the sign-in page."
    ))
    .careful(
        "Choose the Zero Trust Free plan, and go through the step that asks for payment details.",
        "Cloudflare asks for them even for the Free plan and charges nothing for it; a paid plan chosen here costs money.",
    )
    .step("Finish the onboarding, until Zero Trust's overview opens.")
}

/// [`organisation`] as text, for a message that stops a command: `again` is the command that goes on
/// once the organisation is there.
pub(crate) fn organisation_steps(server: &str, again: &str) -> String {
    let steps = organisation_then(
        server,
        &format!("{again} finds the organisation and goes on."),
        &format!("Cloudflare can take a minute after the last click: run {again} again."),
    );
    format!(
        "This Cloudflare account has no Zero Trust organisation yet: make it, then run {again} again.\n{}",
        steps.render(crate::talk::width())
    )
}

/// Look at everything and say what `up` would do. Changes nothing but what a question's answer is:
/// a token that was asked for is stored.
pub fn plan(cx: &Cx<'_>, hostname: Option<&str>, asking: Asking) -> Result<Plan, Error> {
    let host = cx.host;
    let config = &cx.loaded.config;
    let server = cx.server();
    let mut pieces = Pieces::load(cx.db);
    let name = hostname.map(str::to_string).or_else(|| config.ssh.hostname.clone());
    let label = |l: &str| !l.is_empty() && l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    if let Some(name) = name.as_deref().filter(|n| !n.contains('.') || !n.split('.').all(label)) {
        return Err(Error::Usage(format!("`{name}` is not a host name: give one in your zone, like ssh.example.com")));
    }
    let domain = name.clone().or_else(|| config.cloudflare.domain.clone());
    let mut plan = Plan::new(settings_for(host.as_ref(), config, name.clone().unwrap_or_default()));
    plan.archive = new_archive(host.as_ref(), cx.state);

    // 1. the token, tried at once
    let mut found = match token::stored(host.as_ref(), cx.loaded) {
        Some(secret) => match token::try_it(host, &Api::new(host, secret.clone()), &secret, domain.as_deref()) {
            Ok(trial) => Ok((secret, trial)),
            Err(ApiError::Unauthorized) => {
                Err(format!("Cloudflare does not accept the API token (secret {})", token::SECRET))
            }
            Err(e) => return Ok(plan.stop("token", e.to_string())),
        },
        None => Err("`moi ssh up` needs a Cloudflare API token".to_string()),
    };
    if let Ok((_, trial)) = &found
        && let Some(why) = trial.why_not_for(&[token::Scope::Ssh], domain.as_deref())
    {
        found = Err(why);
    }
    let (secret, trial) = match found {
        Ok(found) => found,
        Err(why) => {
            let asked = if asking == Asking::Owner {
                token::request_for(host, &cx.loaded.paths, server, domain.as_deref(), &why, &[token::Scope::Ssh])?
            } else {
                None
            };
            match asked {
                Some(found) => found,
                None => {
                    return Ok(plan.stop(
                        "token",
                        format!("{why}. Nothing was changed. At a terminal on this server, `moi ssh up` shows how to give the token what it lacks (an edit keeps its value) or make a new one; it needs:\n{}", token::permissions()),
                    ));
                }
            }
        }
    };
    let api = Api::new(host, secret.clone());
    let Some(first) = trial.zone.clone() else {
        return Ok(plan.stop(
            "token",
            "the API token sees no domain at Cloudflare: add your domain to the account (https://dash.cloudflare.com → Add a domain), or include it in the token's Zone Resources; then `moi ssh up` again",
        ));
    };
    // the name: given, else `ssh.` the domain of `[cloudflare]`, else of the one zone there is
    let hostname = match name {
        Some(name) => name,
        None => {
            let zones = api.zones().map_err(|e| Error::Usage(e.to_string()))?;
            if config.cloudflare.domain.is_none() && zones.len() > 1 {
                let names: Vec<&str> = zones.iter().map(|z| z.name.as_str()).collect();
                return Ok(plan.stop(
                    "name",
                    format!(
                        "which name should SSH to this server go through? Your Cloudflare account has the domains {}: choose with {}",
                        names.join(", "),
                        names.iter().map(|n| format!("`moi ssh up --hostname ssh.{n}`")).collect::<Vec<_>>().join(" or ")
                    ),
                ));
            }
            format!("ssh.{}", first.name)
        }
    };
    plan.settings = settings_for(host.as_ref(), config, hostname.clone());
    plan.token = Some(secret.clone());
    plan.zone = first;
    let zone = plan.zone.clone();
    let mut said = format!("the Cloudflare API token may do what moi needs in {}", zone.name);
    let other: Vec<String> = trial
        .missing()
        .iter()
        .filter(|p| !trial.lacks_for(&[token::Scope::Ssh]).contains(&p.name))
        .map(|p| p.name.to_string())
        .collect();
    if !other.is_empty() {
        said.push_str(&format!("; for the backups' bucket it will also need {}", other.join(" and ")));
    }
    plan.step("token", Action::Ok, said);
    if !pieces.account.is_empty() && pieces.account != zone.account {
        return Ok(plan.stop("token", format!("{} is in another Cloudflare account than the one this server's tunnel is in: `moi ssh down` removes what moi made in that one first, or give a name in that account with --hostname", zone.name)));
    }
    pieces.account.clone_from(&zone.account);
    let account = Account { api: &api, id: &zone.account, server };
    let stop = |plan: Plan, name: &'static str, why: String| Ok(plan.stop(name, why));

    // the Zero Trust organisation: a few clicks at Cloudflare on a fresh account
    let mut tries = 0;
    while let Err(e) = api.organization(account.id) {
        if !matches!(e, ApiError::NotFound | ApiError::Other(_)) {
            return stop(
                plan,
                "access",
                format!(
                    "Cloudflare's Zero Trust (where the sign-in in front of the name lives) cannot be looked at: {e}"
                ),
            );
        }
        tries += 1;
        if asking != Asking::Owner || tries > 5 {
            return stop(plan, "access", organisation_steps(server, "`moi ssh up`"));
        }
        let question = Question::text(
            "Cloudflare Zero Trust, for the sign-in in front of the name",
            "Press Enter when it is done, or type no to stop",
            "moi asks Cloudflare again whether the organisation is there.",
        )
        .after_steps(organisation(server))
        .now(format!("the account of {} has no Zero Trust organisation yet: nothing was changed so far.", zone.name))
        .yes("typing no stops `moi ssh up`, and nothing is changed.");
        if !crate::talk::ask_line(host.as_ref(), &question).is_some_and(|a| a.is_empty()) {
            return stop(plan, "access", "no Zero Trust organisation yet: nothing was changed".to_string());
        }
    }

    // what sits on the name and is not moi's: replaced only after a yes, which `--yes` never gives
    let foreign = match account.on_the_name(&pieces, &zone.id, &hostname) {
        Ok(foreign) => foreign,
        Err(why) => return stop(plan, "name", why),
    };
    let answers_already = pieces.route(&hostname).is_some_and(|r| r.record.is_some()) || !foreign.is_empty();
    if !foreign.is_empty() {
        let list: Vec<String> = foreign.iter().map(|f| format!("    {}", f.describe())).collect();
        let list = list.join("\n");
        let label = hostname.split('.').next().unwrap_or_default();
        let other = if label == format!("ssh-{server}") {
            format!("ssh2.{}", zone.name)
        } else {
            format!("ssh-{server}.{}", zone.name)
        };
        let agreed = match asking {
            Asking::Agreed => true,
            Asking::Nobody => false,
            Asking::Owner => {
                let things: Vec<String> = foreign.iter().map(Foreign::describe).collect();
                let question = Question::yes_no(
                    format!("{hostname} is in use at Cloudflare, by something moi did not make"),
                    "Replace it with moi's?",
                    format!(
                        "nothing changes at Cloudflare, and `moi ssh up` stops. Another name works at once: `moi ssh up --hostname {other}`."
                    ),
                )
                .now(format!("{}. Whatever it leads to is reached through {hostname} today.", things.join("; ")))
                .yes(format!(
                    "moi makes this server's tunnel and the sign-in for {hostname} first; only when they stand does it delete or change what is listed, at Cloudflare, so that {hostname} leads to this server's SSH. What it led to before is no longer reached through {hostname}."
                ))
                .undo(format!(
                    "`moi ssh down --rollback {}` puts back each thing replaced, as Cloudflare had it (kept in its record.json); made over an SSH connection and not confirmed, it comes back by itself. `moi ssh down` alone removes moi's and puts nothing back",
                    plan.archive.display()
                ));
                crate::talk::ask_yes_no(host.as_ref(), &question, false) == Some(true)
            }
        };
        if agreed {
            plan.step(
                "name",
                Action::Change,
                format!("{hostname} is in use; replaced, as you said, once moi's own way in works:\n{list}"),
            );
            plan.replace = foreign;
        } else {
            return stop(
                plan,
                "name",
                format!(
                    "{hostname} is in use, by something moi did not make:\n{list}\n      moi replaces it only when you say yes to its question at a terminal; nothing was changed. Another name works at once: `moi ssh up --hostname {other}`"
                ),
            );
        }
    }
    let mut path_changes = !plan.replace.is_empty();

    // 2. the tunnel and its connector on this machine
    let had_tunnel = match account.ensure_tunnel(&mut pieces, false) {
        Ok(was) => was == Was::Right,
        Err(why) => return stop(plan, "tunnel", why),
    };
    let tunnel_name = pieces::tunnel_name(server);
    match &pieces.tunnel {
        Some(id) => plan.step("tunnel", Action::Ok, format!("{tunnel_name} ({id}), this server's own")),
        None => plan.step(
            "tunnel",
            Action::Change,
            format!(
                "create the tunnel {tunnel_name}: a connection this server makes out to Cloudflare, so that SSH reaches it with no port open on your router; other tunnels of the account stay as they are"
            ),
        ),
    }
    let tunnel_token = match &pieces.tunnel {
        Some(id) => Some(
            api.tunnel_token(account.id, id)
                .map_err(|e| Error::Usage(format!("the tunnel's secret cannot be read: {e}")))?,
        ),
        None => None,
    };
    let todo = tunnel::needs(host.as_ref(), tunnel_token.as_ref());
    if todo.is_empty() {
        plan.step(
            "connector",
            Action::Ok,
            format!(
                "{} runs cloudflared {} on the server, metrics on {}",
                tunnel::SERVICE,
                tunnel::PROGRAM.version,
                tunnel::metrics(host.as_ref())
            ),
        );
    } else {
        path_changes |= had_tunnel && host.exists(Path::new(tunnel::UNIT));
        plan.step(
            "connector",
            Action::Change,
            format!("{}; then wait until it is connected to Cloudflare", todo.join("; ")),
        );
    }

    // 3. who may sign in, and the application in front of the name
    if pieces.email.is_none() {
        pieces.email = match account.only_me_email(pieces.only_me.as_deref()) {
            Ok(email) => email,
            Err(why) => return stop(plan, "access", why),
        };
    }
    if pieces.email.is_none() && asking == Asking::Owner {
        let question = Question::text(
            format!("Your e-mail address, for the sign-in in front of {hostname}"),
            "E-mail address",
            "nothing is made: moi must know whose address may pass the sign-in. `moi ssh up` asks again.",
        )
        .now(format!(
            "Cloudflare Access is to stand in front of {hostname}: whoever connects signs in first, before anything reaches this server's SSH. moi does not know your address yet."
        ))
        .yes("only this address passes the sign-in. At each sign-in (once a month) Cloudflare e-mails a code to it, from noreply@notify.cloudflare.com, which is typed on the sign-in page.")
        .undo("`moi ssh down` removes the sign-in with the rest.");
        pieces.email = crate::talk::ask_line(host.as_ref(), &question).filter(|a| a.contains('@'));
    }
    let Some(email) = pieces.email.clone() else {
        return stop(
            plan,
            "access",
            "moi does not know yet whose e-mail address may pass the sign-in: `moi ssh up` at a terminal asks for it once"
                .to_string(),
        );
    };
    plan.email.clone_from(&email);
    let browser = browser(host.as_ref(), &plan.settings, &email);
    let (kind, alias_user) = match &browser {
        Ok(alias) => ("ssh", alias.clone()),
        Err(_) => ("self_hosted", None),
    };
    plan.app_kind = kind;
    let mut route = pieces.route(&hostname).cloned().unwrap_or_default();
    route.hostname.clone_from(&hostname);
    route.zone.clone_from(&zone.id);
    let looked = account.ensure_only_me(&mut pieces, false).and_then(|policy| {
        let (pin, method) = account.ensure_otp(&mut pieces, false)?;
        let app = account.ensure_app(
            &hostname,
            kind,
            &mut route.app,
            pieces.only_me.as_deref().unwrap_or_default(),
            &pin,
            false,
        )?;
        Ok((policy, method, app))
    });
    let (policy, method, app) = match looked {
        Ok(looked) => looked,
        Err(why) => return stop(plan, "access", why),
    };
    let ca = match (&route.app, kind) {
        (Some(id), "ssh") => api.access_ca(account.id, id, false).unwrap_or_default(),
        _ => None,
    };
    let on_disk = |path: &str| host.read_to_string(Path::new(path)).unwrap_or_default();
    let sshd_trusts = kind != "ssh"
        || (ca.as_deref().is_some_and(|key| on_disk(ACCESS_CA).trim() == key)
            && trusts_access(&on_disk(ACCESS_DROP_IN)));
    // the second name that is there already, as moi makes it, is right
    let alias_right =
        alias_user.as_deref().is_none_or(|alias| alias_is_right(host.as_ref(), alias, &plan.settings.user));
    let who = format!("only {email} passes, with a code Cloudflare e-mails there at each sign-in (once a month)");
    let terminal = match (&browser, &alias_user) {
        (Ok(_), Some(alias)) => format!(
            "; https://{hostname}/ opens a terminal in the browser, where {email} logs in as {alias}, a second name made for the account {}",
            plan.settings.user
        ),
        (Ok(_), None) => format!("; https://{hostname}/ opens a terminal in the browser"),
        (Err(_), _) => String::new(),
    };
    if [&policy, &method, &app].iter().all(|was| **was == Was::Right) && sshd_trusts && alias_right {
        plan.step(
            "access",
            Action::Ok,
            format!("Access application \"{}\": {who}{terminal}", pieces::app_name(&hostname)),
        );
    } else {
        path_changes |= matches!(app, Was::Wrong(_));
        let mut what = vec![match &app {
            Was::Missing => format!(
                "the Access application \"{}\" in front of the name, before anything leads to it",
                pieces::app_name(&hostname)
            ),
            Was::Wrong(how) => format!("the Access application \"{}\" put right ({how})", pieces::app_name(&hostname)),
            Was::Right => format!("the Access application \"{}\" is there", pieces::app_name(&hostname)),
        }];
        if policy != Was::Right {
            what.push(format!("the policy \"{}\"", pieces::ONLY_ME));
        }
        if method != Was::Right {
            what.push("sign-in by a code sent by e-mail (one-time PIN) switched on for the account".to_string());
        }
        if !sshd_trusts {
            what.push(format!(
                "sshd trusts the short-lived certificates of the terminal in the browser ({ACCESS_DROP_IN}; sshd is reloaded, open sessions stay)"
            ));
        }
        plan.step("access", Action::Change, format!("{}: {who}{terminal}", what.join("; ")));
    }
    let made = alias_user.is_some();
    plan.alias_user = alias_user;
    match browser {
        Err(why) => plan.step("access", Action::Note, why),
        Ok(_) => session_step(host.as_ref(), &mut plan, &email, made),
    }

    // 4. the rule, then the record
    let rule = match &pieces.tunnel {
        Some(id) => account.put_rule(host.as_ref(), id, &hostname, SERVICE, false).map_err(Error::Usage)?,
        None => true,
    };
    if rule {
        path_changes |= had_tunnel && route.record.is_some();
        plan.step("rule", Action::Change, format!("the tunnel's rule {hostname} → {SERVICE}: connections for {hostname} go to this server's SSH (the tunnel's other rules stay)"));
    } else {
        plan.step("rule", Action::Ok, format!("the tunnel's rule {hostname} → {SERVICE}"));
    }
    let record = match (&pieces.tunnel, plan.replace.iter().any(|f| matches!(f, Foreign::Record(_)))) {
        (Some(id), false) => account.ensure_record(&mut route, id, false).map_err(Error::Usage)?,
        _ => Was::Missing,
    };
    match record {
        Was::Right => plan.step("dns", Action::Ok, format!("DNS record {hostname} → the tunnel {tunnel_name}, proxied")),
        Was::Missing => plan.step(
            "dns",
            Action::Change,
            format!(
                "the DNS record {hostname} → the tunnel {tunnel_name} (a proxied CNAME), made last: the name leads nowhere before the sign-in stands"
            ),
        ),
        Was::Wrong(was) => {
            path_changes = true;
            plan.step(
                "dns",
                Action::Change,
                format!("the DNS record {hostname} points at the tunnel {tunnel_name} again (it is {was})"),
            );
        }
    }
    plan.touches_the_path = answers_already && path_changes;

    sshd_step(host.as_ref(), &mut plan);
    plan.step(
        "verify",
        Action::Note,
        format!("afterwards: moi connects to https://{hostname}/ from outside, as a computer would"),
    );
    let monitor = plan
        .settings
        .monitor
        .clone()
        .map(|m| format!(", the `ssh` check and its monitor \"{m}\""))
        .unwrap_or_else(|| ", the `ssh` check".to_string());
    if plan.settings.recorded {
        plan.step("records", Action::Ok, format!("[ssh] is in moi.toml{monitor}"));
    } else {
        plan.step("records", Action::Change, format!("write [ssh] into moi.toml; snapshot and CONTEXT.md{monitor}"));
    }
    Ok(plan)
}

/// Whether the application can open a terminal in the browser, where Access signs a short-lived
/// certificate for each session and logs in as the name before `@` of the address. `Ok` with the
/// second name the user's account needs for that, if any; `Err` says why there is no terminal (the
/// sign-in stands in front of the name all the same).
fn browser(host: &dyn Host, settings: &Settings, email: &str) -> Result<Option<String>, String> {
    if !settings.browser {
        return Err("no terminal in the browser ([ssh] browser = false)".to_string());
    }
    let user = &settings.user;
    let Some((uid, ..)) = passwd_entry(host, user) else {
        return Err(format!("there is no user {user} on this server: no terminal in the browser"));
    };
    if let Some(sshd) = Sshd::ask(host) {
        let ca = sshd.value("trustedusercakeys");
        if !matches!(ca, "" | "none" | ACCESS_CA) {
            return Err(format!(
                "sshd trusts certificates from {ca} already: moi leaves sshd's certificates as they are, so no terminal in the browser"
            ));
        }
        let file = sshd.value("authorizedprincipalsfile");
        if !matches!(file, "" | "none") {
            return Err(format!(
                "sshd reads principals from {file}: moi does not change that, so no terminal in the browser"
            ));
        }
    }
    let name = email.split('@').next().unwrap_or_default();
    let plain = !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c));
    match passwd_entry(host, name) {
        _ if name == user => Ok(None),
        Some((their_uid, ..)) if their_uid == uid => Ok(None),
        Some(_) => Err(format!(
            "{email} would sign in as the user {name}, who is someone else on this server: no terminal in the browser"
        )),
        None if plain => Ok(Some(name.to_string())),
        None => Err(format!("the name before @ of {email} cannot be a user name: no terminal in the browser")),
    }
}

/// Whose terminal can keep its session, or why none can: only a second name moi made has one, because
/// what sshd starts for it is not started for anybody's `ssh`.
fn session_for(host: &dyn Host, settings: &Settings, email: &str, made: bool) -> Result<String, String> {
    if !settings.lasting_session {
        return Err("switched off ([ssh] lasting_session = false)".to_string());
    }
    let name = email.split('@').next().unwrap_or_default();
    if !made && !alias_users(host).iter().any(|alias| alias == name) {
        return Err(format!(
            "it signs in as {name}, a name moi did not make for it: what moi set up for that name would also meet everything else that logs in with it"
        ));
    }
    if let Err(why) = crate::init::binary(host) {
        return Err(why.to_string());
    }
    session::impossible(host).map_or_else(|| Ok(name.to_string()), Err)
}

/// Whether everything of the session is there for `alias`.
fn session_is_right(host: &dyn Host, alias: &str) -> bool {
    let on_disk = |path: &str| host.read_to_string(Path::new(path)).unwrap_or_default();
    session::set_up_for(&on_disk(ACCESS_DROP_IN)).as_deref() == Some(alias)
        && crate::init::binary(host).is_ok_and(|moi| on_disk(session::SCRIPT) == session::script(moi))
        && crate::system::has(host, Tool::Tmux.program())
}

fn session_step(host: &dyn Host, plan: &mut Plan, email: &str, made: bool) {
    let had = host.exists(Path::new(session::SCRIPT));
    match session_for(host, &plan.settings, email, made) {
        Ok(alias) => {
            let what = "the terminal in the browser keeps its session: a refresh, a closed tab or another device comes back to it, with everything still running";
            if session_is_right(host, &alias) {
                plan.step("session", Action::Ok, what);
            } else {
                let system = crate::system::detect(host);
                let tmux = if crate::system::has(host, Tool::Tmux.program()) {
                    String::new()
                } else {
                    let commands = crate::system::parts::install_commands(host, &system, &[Tool::Tmux]);
                    let lines: Vec<String> = commands.iter().map(Cmd::line).collect();
                    format!("; tmux, which keeps it, is installed: {}", lines.join("; then "))
                };
                plan.step("session", Action::Change, format!("{what} (only for {alias}: `ssh` from a computer stays as it is; sshd is reloaded, open sessions stay){tmux}"));
            }
            plan.session = Some(alias);
        }
        Err(why) if had => plan.step(
            "session",
            Action::Change,
            format!(
                "the terminal in the browser no longer keeps its session: {why}. One that is open stays until `exit`"
            ),
        ),
        Err(why) => plan.step(
            "session",
            Action::Note,
            format!("each opening of the terminal in the browser is a new session: {why}"),
        ),
    }
}

/// Whether a drop-in of moi's trusts Access's certificates as it should, whatever it says of a session.
fn trusts_access(text: &str) -> bool {
    same_settings(text, &access_drop_in(session::set_up_for(text).as_deref()))
}

/// What moi's drop-in for the terminal in a browser says; `session`: the second name that keeps one.
pub fn access_drop_in(session: Option<&str>) -> String {
    let session = session.map(session::drop_in).unwrap_or_default();
    format!(
        "# Written by `moi ssh up`; removed by `moi ssh down`. Cloudflare Access signs a short-lived certificate for each\n# terminal opened in a browser; `moi ssh up --no-browser` leaves this out.\nTrustedUserCAKeys {ACCESS_CA}\n{session}"
    )
}

/// Whether two sshd configuration texts say the same: their settings, in order, without comments,
/// blank lines, or how the words are spaced or the keywords written (sshd reads keywords in any case).
/// A drop-in that differs from moi's only in its comments is right.
#[must_use]
pub fn same_settings(a: &str, b: &str) -> bool {
    let said = |text: &str| -> Vec<String> {
        text.lines()
            .map(str::trim)
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(|l| {
                let mut words = l.split_whitespace();
                let key = words.next().unwrap_or_default().to_lowercase();
                std::iter::once(key).chain(words.map(str::to_string)).collect::<Vec<_>>().join(" ")
            })
            .collect()
    };
    said(a) == said(b)
}

/// Whether `alias` is a second name of `user` as moi makes it: the same id, group and home.
fn alias_is_right(host: &dyn Host, alias: &str, user: &str) -> bool {
    match (passwd_entry(host, alias), passwd_entry(host, user)) {
        (Some((uid, gid, home, _)), Some((u, g, h, _))) => (uid, gid, home) == (u, g, h),
        _ => false,
    }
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

    /// Why turning password logins off could lock the user out, if it could.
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
                "no key may log in as {user} yet, and without passwords nobody could: on this server, moi ssh connect prints the command for your computer; run it there, then the line it ends with here, then moi ssh up again"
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
            "sshd could not be asked (`sshd -T`): check yourself that passwords and root logins are off",
        );
    };
    let found = findings(&sshd);
    if found.is_empty() {
        return plan.step("sshd", Action::Ok, "keys only: no password logins, no root login with a password");
    }
    let kept = if !sshd.takes_passwords() {
        Some("moi turns off passwords only; with a public name this is worth fixing in sshd's own settings".to_string())
    } else if !plan.settings.keys_only {
        Some("left as it is (`moi ssh up --passwords` chose so; `moi ssh up --keys-only` turns them off)".to_string())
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
            "turn password logins off for every user ({}; sshd is reloaded, open sessions stay): from then on only a computer whose key is let in (`moi ssh authorize`) logs in",
            SSHD_DROP_IN
        ),
    );
}

// ------------------------------------------------------------------------------------------------ doing it

/// What an `up` made and replaced: what the timer needs to undo a change made over the tunnel
/// that nobody confirmed. `down` by hand does not read it: it removes what is moi's.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Record {
    pub hostname: String,
    /// The user said yes to replacing what sat on the name.
    pub agreed: bool,
    /// The name was not moi's before this run.
    pub made_route: bool,
    /// What was replaced, as it was.
    pub replaced: Vec<Foreign>,
    /// `SSHD_DROP_IN` was written.
    pub passwords_closed: bool,
    pub undone: bool,
}

pub fn archive_root(state: &StateDir) -> PathBuf {
    state.archive().join("ssh")
}

/// A new archive directory, named by the time.
pub fn new_archive(host: &dyn Host, state: &StateDir) -> PathBuf {
    let stamp: String = host::format_rfc3339(host.now()).chars().filter(|c| c.is_ascii_alphanumeric()).collect();
    archive_root(state).join(stamp)
}

fn save(host: &dyn Host, archive: &Path, record: &Record) -> Result<(), String> {
    host.create_dir_all(archive, 0o700).map_err(|e| format!("cannot create {}: {e}", archive.display()))?;
    let text = serde_json::to_string_pretty(record).unwrap_or_default();
    host.write(&archive.join("record.json"), text.as_bytes(), 0o600)
        .map_err(|e| format!("cannot write the record in {}: {e}", archive.display()))
}

pub fn load(host: &dyn Host, archive: &Path) -> Option<Record> {
    serde_json::from_slice(&host.read(&archive.join("record.json")).ok()?).ok()
}

pub(crate) fn gone(done: Result<(), ApiError>) -> Result<(), String> {
    match done {
        Ok(()) | Err(ApiError::NotFound) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

/// The way in, in the order that never leaves the name open: the tunnel and its connector,
/// connected; the sign-in; the rule; the record last. What sat on the name goes only when moi's own
/// stands, each piece written into the record first. Every id is in `moi.db` as soon as it exists,
/// so a run that fails is finished by the next one and removed whole by `down`. Each change is
/// recorded as it is made (at Cloudflare by `pieces`, the rest here); nothing is returned to say.
pub fn apply_path(cx: &Cx<'_>, plan: &Plan, archive: &Path) -> Result<Vec<String>, String> {
    let host = cx.host;
    let Some(secret) = plan.token.clone() else { return Err("no API token".to_string()) };
    let api = Api::new(host, secret);
    let account = Account { api: &api, id: &plan.zone.account, server: cx.server() };
    let hostname = plan.settings.hostname.as_str();
    let mut pieces = Pieces::load(cx.db);
    // another program that keeps the same record would undo moi's: asked about before anything changes
    if pieces.route(hostname).and_then(|r| r.record.as_ref()).is_none() {
        let docker = crate::docker::Docker::new(Arc::clone(host));
        crate::cloudflare::rivals::settle(host, &docker, &cx.state.archive(), hostname, host.at_terminal())?;
    }
    let mut record = load(host.as_ref(), archive).unwrap_or_default();
    record.hostname = hostname.to_string();
    record.made_route |= pieces.route(hostname).is_none();
    save(host.as_ref(), archive, &record)?;
    pieces.account.clone_from(&plan.zone.account);
    pieces.email = Some(plan.email.clone());
    let _because = pieces::because(format!("you ran `moi ssh up` for {hostname}"));
    let copy = archive.join("record.json").display().to_string();
    let replaced = |what: String, before: String| {
        crate::talk::changed(
            host.as_ref(),
            Change::new(Place::Cloudflare, what, format!("you said yes to replacing what was on {hostname}"))
                .before(before)
                .copy(copy.clone())
                .undo(format!("`moi ssh down --rollback {}` puts back what this replaced", archive.display())),
        );
    };
    // the name first: whatever is made from here on, `down` knows what it was for
    let mut route = pieces.route_mut(hostname).clone();
    route.service = SERVICE.to_string();
    route.zone.clone_from(&plan.zone.id);
    route.app_kind = plan.app_kind.to_string();
    let keep = |pieces: &mut Pieces, route: &Route| {
        *pieces.route_mut(hostname) = route.clone();
        pieces.save(cx.db);
    };
    keep(&mut pieces, &route);

    account.ensure_tunnel(&mut pieces, true)?;
    pieces.save(cx.db);
    let tunnel_id = pieces.tunnel.clone().unwrap_or_default();
    // connected before anything leads to it
    let tunnel_secret =
        api.tunnel_token(account.id, &tunnel_id).map_err(|e| format!("the tunnel's secret cannot be read: {e}"))?;
    let task = crate::ui::current()
        .task("Connecting this server to Cloudflare's tunnel")
        .explain("cloudflared starts and opens its connections to Cloudflare");
    // connected before the sign-in, the rule or the record lead anything to it
    match tunnel::connect(host, &tunnel_secret).and_then(|_| tunnel::wait_connected(host)) {
        Ok(_) => task.end(true, ""),
        Err(why) => {
            task.end(false, "no connection");
            return Err(why);
        }
    }

    // the sign-in, before the name leads anywhere
    let (pin, _) = account.ensure_otp(&mut pieces, true)?;
    pieces.save(cx.db);
    account.ensure_only_me(&mut pieces, true)?;
    pieces.save(cx.db);
    for foreign in &plan.replace {
        if let Foreign::App(app) = foreign {
            record.replaced.push(foreign.clone());
            save(host.as_ref(), archive, &record)?;
            gone(api.delete_access(account.id, "apps", app["id"].as_str().unwrap_or_default()))?;
            replaced(foreign.describe(), "there, and not moi's".to_string());
        }
    }
    let only_me = pieces.only_me.clone().unwrap_or_default();
    let app = account.ensure_app(hostname, plan.app_kind, &mut route.app, &only_me, &pin, true);
    keep(&mut pieces, &route);
    app?;

    account.put_rule(host.as_ref(), &tunnel_id, hostname, SERVICE, true)?;

    // the record: one that was somebody's CNAME becomes moi's in place, so the name never stops
    // resolving; anything else on the name is deleted first, because nothing stands beside a CNAME
    let mut in_place = false;
    for foreign in &plan.replace {
        if let Foreign::Record(old) = foreign {
            record.replaced.push(foreign.clone());
            save(host.as_ref(), archive, &record)?;
            let id = old["id"].as_str().unwrap_or_default();
            if old["type"] == "CNAME" && !in_place {
                // changed in place below, and recorded there
                in_place = true;
                route.record = Some(id.to_string());
            } else {
                gone(api.delete_record(&route.zone, id))?;
                replaced(foreign.describe(), pieces::describe_record(old));
            }
        }
    }
    let made = account.ensure_record(&mut route, &tunnel_id, true);
    keep(&mut pieces, &route);
    made?;

    // last: the old way stays until the name is answered by the new one
    for foreign in &plan.replace {
        if let Foreign::Rule { tunnel: other, .. } = foreign {
            record.replaced.push(foreign.clone());
            save(host.as_ref(), archive, &record)?;
            account.remove_rule(host.as_ref(), other, hostname, true)?;
        }
    }
    Ok(Vec::new())
}

use pieces::Route;

/// sshd and the terminal in a browser: the application's certificate authority is trusted, and
/// the name Cloudflare's terminal logs in as is a second name of the user's account. sshd checks
/// the configuration before it is told about it; otherwise the files go again.
pub fn trust_access(cx: &Cx<'_>, plan: &Plan) -> Result<Option<String>, String> {
    let host = cx.host.as_ref();
    let hostname = &plan.settings.hostname;
    if plan.app_kind != "ssh" {
        if remove_access_files(host)? {
            reload_sshd(cx)?;
        }
        return Ok(None);
    }
    let (Some(secret), Some(app)) =
        (plan.token.clone(), Pieces::load(cx.db).route(hostname).and_then(|r| r.app.clone()))
    else {
        return Ok(None);
    };
    let key = Api::new(cx.host, secret)
        .access_ca(&plan.zone.account, &app, true)
        .map_err(|e| format!("the certificate authority for short-lived certificates cannot be made: {e}"))?
        .filter(|key| key.starts_with("ecdsa-") || key.starts_with("ssh-"))
        .ok_or("Cloudflare gave no public key for the certificate authority")?;
    if let Some(alias) = plan.alias_user.as_deref().filter(|a| passwd_entry(host, a).is_none()) {
        let user = &plan.settings.user;
        let Some((uid, gid, home, shell)) = passwd_entry(host, user) else {
            return Err(format!("there is no user {user} on this server"));
        };
        let groups = groups_of(host, user).join(",");
        let comment = format!("{user}, {ALIAS_MARK}");
        let mut args = vec!["-o", "-u", &uid, "-g", &gid, "-d", &home, "-M", "-s", &shell, "-c", &comment];
        if !groups.is_empty() {
            args.extend(["-G", &groups]);
        }
        args.push(alias);
        cx.run("useradd", &args).and_then(|()| cx.run("passwd", &["-q", "-l", alias]))?;
        crate::talk::changed(
            host,
            Change::new(
                Place::Server,
                format!("user name {alias} (a second name of {user}: the same account, the same home)"),
                format!("Cloudflare's terminal in the browser logs in as the part before @ of {}", plan.email),
            )
            .before(format!("none: /etc/passwd has no user {alias}"))
            .after(format!("{alias}, with {user}'s id {uid}, its password locked"))
            .undo(crate::undo::command(crate::undo::Action::UserGone { user: alias.to_string() })),
        );
    }
    let on_disk = |path: &str| host.read_to_string(Path::new(path)).ok();
    let ca_was_right = on_disk(ACCESS_CA).is_some_and(|ca| ca.trim() == key)
        && on_disk(ACCESS_DROP_IN).is_some_and(|t| trusts_access(&t));
    // tmux missing and not to be had is no reason to be without a terminal
    let mut without = None;
    let session = plan.session.as_deref().filter(|_| {
        if crate::system::has(host, Tool::Tmux.program()) {
            return true;
        }
        let why = "you said yes to `moi ssh up`: tmux keeps the session of the terminal in the browser";
        without = crate::system::parts::install_for(host, &[Tool::Tmux], why).err();
        without.is_none()
    });
    let moi = session.and_then(|_| crate::init::binary(host).ok());
    let session = session.filter(|_| moi.is_some());
    let session_was_right = match session {
        Some(alias) => session_is_right(host, alias),
        None => {
            !host.exists(Path::new(session::SCRIPT))
                && session::set_up_for(&on_disk(ACCESS_DROP_IN).unwrap_or_default()).is_none()
        }
    };
    let new_each_time = without.map(|why| {
        format!("each opening of the terminal in the browser is a new session, because tmux could not be installed: {why}. `moi ssh up` tries again")
    });
    if ca_was_right && session_was_right {
        return Ok(new_each_time);
    }
    // what is there now, for a configuration sshd refuses
    let before: Vec<(&str, Option<String>)> =
        [ACCESS_CA, ACCESS_DROP_IN, session::SCRIPT].into_iter().map(|path| (path, on_disk(path))).collect();
    let had = match (before[0].1.is_some(), before[1].1.is_some()) {
        (false, false) => "none: neither file was there".to_string(),
        _ => "sshd trusted another key or other settings for the terminal in the browser".to_string(),
    };
    let write = |path: &str, text: &str| {
        let mode = if path == session::SCRIPT { 0o755 } else { 0o644 };
        let path = Path::new(path);
        host.create_dir_all(path.parent().unwrap_or(Path::new("/")), 0o755)
            .and_then(|()| host.write(path, text.as_bytes(), mode))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    };
    let done = write(ACCESS_CA, &format!("{key}\n"))
        .and_then(|()| moi.map_or(Ok(()), |moi| write(session::SCRIPT, &session::script(moi))))
        .and_then(|()| write(ACCESS_DROP_IN, &access_drop_in(session)))
        .and_then(|()| cx.run("sshd", &["-t"]))
        .and_then(|()| reload_sshd(cx));
    if let Err(why) = done {
        if ca_was_right {
            // the terminal that worked goes on working
            for (path, text) in &before {
                match text {
                    Some(text) => write(path, text)?,
                    None => drop(host.remove_file(Path::new(path))),
                }
            }
            return Err(format!(
                "the terminal in the browser stays as it was, without the change to its session: {why}. {ACCESS_DROP_IN} was put back"
            ));
        }
        let _ = remove_access_files(host);
        return Err(format!(
            "the terminal in the browser is not on: {why}. {ACCESS_DROP_IN} and {ACCESS_CA} were taken away again; SSH through cloudflared works all the same"
        ));
    }
    if session.is_none() {
        let _ = host.remove_file(Path::new(session::SCRIPT));
    }
    if !ca_was_right {
        crate::talk::changed(
            host,
            Change::new(
                Place::Server,
                format!("sshd: {ACCESS_DROP_IN} and {ACCESS_CA}"),
                format!("the terminal in the browser at https://{hostname}/ logs in with a short-lived certificate Cloudflare Access signs"),
            )
            .before(had)
            .after("sshd trusts certificates from Cloudflare Access for this name (reloaded; open sessions stayed)")
            .undo("`moi ssh up --no-browser` takes the terminal in the browser away again; `moi ssh down` takes all of it away"),
        );
    }
    if !session_was_right {
        let what = format!("the session of the terminal in the browser ({} and {ACCESS_DROP_IN})", session::SCRIPT);
        let change = match session {
            Some(alias) => {
                Change::new(Place::Server, what, "a refresh of the page would end what runs in the terminal")
                    .before("none: each opening of the terminal was a new session")
                    .after(format!(
                        "one session for {alias}, kept by tmux until `exit`; every other login is as before"
                    ))
                    .undo("`moi ssh up --no-lasting-session`")
            }
            None => Change::new(
                Place::Server,
                what,
                "you ran `moi ssh up`, and the terminal in the browser is to keep none",
            )
            .before("one session, kept until `exit`")
            .after("none: each opening of the terminal is a new session; one that is open runs until it ends")
            .undo("`moi ssh up --lasting-session`"),
        };
        crate::talk::changed(host, change);
    }
    let kept = if session.is_some() { "; a refresh or a closed tab comes back to the same session" } else { "" };
    let mut line = format!(
        "a terminal in the browser: open https://{hostname}/ and sign in with the code Cloudflare e-mails you{kept}"
    );
    if let Some(why) = new_each_time {
        line.push_str(&format!("\n  {why}"));
    }
    Ok(Some(line))
}

/// The files of the terminal in a browser, gone. Whether one was there.
fn remove_access_files(host: &dyn Host) -> Result<bool, String> {
    let mut was = false;
    for path in [ACCESS_DROP_IN, ACCESS_CA, session::SCRIPT] {
        match host.remove_file(Path::new(path)) {
            Ok(()) => was = true,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(format!("cannot remove {path}: {e}")),
        }
    }
    Ok(was)
}

/// Whether `name` is a second name moi gave an account. userdel refuses such a name while any process of
/// the account runs, because it goes by the id; `-f` takes the name alone away, and leaves the account,
/// its processes and its home (only `-r` removes a home).
pub fn is_second_name(host: &dyn Host, name: &str) -> bool {
    alias_users(host).iter().any(|alias| alias == name)
}

/// The second names moi gave accounts: known again by their comment in `/etc/passwd`.
fn alias_users(host: &dyn Host) -> Vec<String> {
    let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap_or_default();
    passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .filter(|f| f.len() >= 7 && f[4].ends_with(ALIAS_MARK))
        .map(|f| f[0].to_string())
        .collect()
}

/// The other names of `owner`'s account, for `moi ssh status`: moi's (marked), and any other name with
/// the same id and home, which is how Cloudflare's sign-in may reach the account: one without moi's
/// mark is named too. Whether each is moi's.
fn account_aliases(host: &dyn Host, owner: &str) -> Vec<(String, bool)> {
    let Some((uid, _, home, _)) = passwd_entry(host, owner) else { return Vec::new() };
    let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap_or_default();
    passwd
        .lines()
        .map(|l| l.split(':').collect::<Vec<_>>())
        .filter(|f| f.len() >= 7 && f[0] != owner && uid != "0")
        .filter(|f| f[4].ends_with(ALIAS_MARK) || (f[2] == uid && f[5] == home))
        .map(|f| (f[0].to_string(), f[4].ends_with(ALIAS_MARK)))
        .collect()
}

/// `[cloudflare]` and `[ssh]` in `moi.toml`: the first once, the second as a marked block that
/// `down` removes. A `[ssh]` the user wrote by hand is never rewritten.
pub fn write_records(cx: &Cx<'_>, plan: &Plan) -> Result<Vec<String>, String> {
    let host = cx.host.as_ref();
    let settings = &plan.settings;
    let paths = &cx.loaded.paths;
    token::write_section(host, paths, Some(&plan.zone.name))?;
    if settings.recorded {
        return Ok(Vec::new());
    }
    let config_path = paths.config.display();
    let existing = host.read_to_string(&paths.config).unwrap_or_default();
    let mut text = remove_block(&existing);
    if cx.loaded.config.ssh.enabled && text == existing {
        return Err(format!(
            "{config_path} has an [ssh] section you wrote, which has another `hostname`: moi does not rewrite a section it did not write. Change `hostname` there to the new name, then `moi ssh up` again"
        ));
    }
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    let quote = |s: &str| toml::Value::String(s.to_string()).to_string();
    // what `--no-browser`, `--passwords` and `--no-lasting-session` chose; the defaults are not written
    let chosen = format!(
        "{}{}{}",
        if settings.browser { "" } else { "browser = false\n" },
        if settings.keys_only { "" } else { "keys_only = false\n" },
        if settings.lasting_session { "" } else { "lasting_session = false\n" }
    );
    text.push_str(&format!(
        "\n{BLOCK_BEGIN}\n[ssh]\nhostname = {}\nalias = {}\nuser = {}\n{chosen}{BLOCK_END}\n",
        quote(&settings.hostname),
        quote(&settings.alias),
        quote(&settings.user)
    ));
    host.write(&paths.config, text.as_bytes(), 0o644).map_err(|e| format!("cannot write {config_path}: {e}"))?;
    crate::talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("[ssh] in {config_path}"),
            "moi's daemon, check and monitor follow what is set up for SSH",
        )
        .before(if remove_block(&existing) == existing {
            "none: no [ssh] of moi's".to_string()
        } else {
            "moi's [ssh], with the settings of before".to_string()
        })
        .after(format!(
            "hostname {}, alias {}, user {}, {}{}, {}",
            settings.hostname,
            settings.alias,
            settings.user,
            if settings.browser { "a terminal in the browser" } else { "no terminal in the browser" },
            if settings.browser && !settings.lasting_session { " (a new session each time)" } else { "" },
            if settings.keys_only { "keys only" } else { "password logins as they are" }
        ))
        .undo("`moi ssh down` takes it out with the rest"),
    );
    Ok(Vec::new())
}

/// How an `up` ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    /// Done and kept.
    Applied(Vec<String>),
    /// Done over the tunnel: kept only after `moi ssh confirm` from a new connection.
    AwaitingConfirmation(Vec<String>),
}

/// Apply a plan's way in: directly, or — when the session runs over SSH and the name it may have
/// come in by changes — behind the rollback timer and in a unit of its own.
pub fn up(cx: &Cx<'_>, plan: &Plan) -> Result<(Outcome, PathBuf), Error> {
    let host = cx.host.as_ref();
    let archive = plan.archive.clone();
    let usage = Error::Usage;
    if !(crate::firewall::over_ssh(host) && plan.touches_the_path) {
        let done = apply_path(cx, plan, &archive).map_err(|why| {
            usage(format!(
                "{why}\n`moi ssh up` again goes on from where this stopped; `moi ssh down` removes what was made so far"
            ))
        })?;
        return Ok((Outcome::Applied(done), archive));
    }
    let moi = crate::init::binary(host)?;
    // what the unit cannot ask for: the address, and the yes to what sits on the name
    let mut pieces = Pieces::load(cx.db);
    pieces.email = Some(plan.email.clone());
    pieces.save(cx.db);
    let record =
        Record { hostname: plan.settings.hostname.clone(), agreed: !plan.replace.is_empty(), ..Record::default() };
    save(host, &archive, &record).map_err(usage)?;
    let archive_text = archive.to_string_lossy().into_owned();
    // the way back first, outside this session
    let seconds = format!("--on-active={}s", CONFIRM.as_secs());
    let timer = Cmd::new("systemd-run").args([
        "--quiet",
        "--collect",
        &format!("--unit={ROLLBACK_UNIT}"),
        seconds.as_str(),
        moi,
        "ssh",
        "down",
        "--rollback",
        archive_text.as_str(),
    ]);
    if !host.run(&timer).is_ok_and(|o| o.status == 0) {
        return Err(usage("nothing was changed: you are connected through the way in this changes, and moi changes it only with a way back, but systemd-run could not schedule the automatic rollback. Run `moi ssh up` at the server's own console instead".to_string()));
    }
    crate::talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("timer {ROLLBACK_UNIT}"),
            "you are connected over SSH, through the way in this changes: if the change cuts you off, it undoes itself",
        )
        .before(format!(
            "none: the timer {ROLLBACK_UNIT} is made for this change, and goes once it has run or is stopped"
        ))
        .after(format!(
            "armed: in {} minutes it puts back what was there, unless `moi ssh confirm` is run from a new connection",
            CONFIRM.as_secs() / 60
        ))
        .undo("`moi ssh confirm` stops it, keeping the change"),
    );
    // the change in a unit of its own: a session that drops does not stop it halfway
    let inner = Cmd::new("systemd-run")
        .args([
            "--quiet",
            "--collect",
            "--wait",
            &format!("--unit={APPLY_UNIT}"),
            moi,
            "ssh",
            "up",
            "--hostname",
            plan.settings.hostname.as_str(),
            "--yes",
            "--inner",
            archive_text.as_str(),
        ])
        .timeout(Duration::from_secs(900));
    if !host.run(&inner).is_ok_and(|o| o.status == 0) {
        let put_back = rollback(cx, &archive, false);
        let _ = host.run(&Cmd::new("systemctl").args(["stop", &format!("{ROLLBACK_UNIT}.timer")]));
        return Err(usage(format!(
            "the change failed (`journalctl -u {APPLY_UNIT}` says why); {}",
            match put_back {
                Ok(_) => "everything is as it was".to_string(),
                Err(e) => format!("putting it back failed too: {e} — run `moi ssh down --rollback {archive_text}`"),
            }
        )));
    }
    cx.db.set_setting(PENDING, &archive_text);
    let done = vec![format!(
        "the way in was changed, in the unit {APPLY_UNIT} so that a dropped connection does not stop it halfway"
    )];
    Ok((Outcome::AwaitingConfirmation(done), archive))
}

/// The archive of a change that still waits for `moi ssh confirm`.
pub fn pending(db: &Db) -> Option<PathBuf> {
    db.setting(PENDING).map(PathBuf::from)
}

/// Keep a change made over the tunnel: the rollback is called off.
pub fn confirm(cx: &Cx<'_>) -> Result<String, Error> {
    let Some(archive) = pending(cx.db) else {
        return Ok("nothing waits for confirmation: no change made over SSH is pending".to_string());
    };
    // tried twice before the user is told: it is urgent, and stopping it loses nothing
    let stop = || {
        cx.host
            .run(&Cmd::new("systemctl").args(["stop", &format!("{ROLLBACK_UNIT}.timer")]))
            .is_ok_and(|o| o.status == 0)
    };
    if !(stop() || stop()) {
        return Err(Error::Usage(format!(
            "the timer that undoes the change could not be stopped ({ROLLBACK_UNIT}.timer): `moi ssh confirm` tries again; if it cannot, the change is undone when the timer fires, and `moi ssh up` makes it again"
        )));
    }
    cx.db.unset_setting(PENDING);
    crate::talk::changed(
        cx.host.as_ref(),
        Change::new(Place::Server, format!("timer {ROLLBACK_UNIT}"), "you ran `moi ssh confirm` from a new connection")
            .before("armed, to undo the change made over SSH")
            .after("stopped: the change is kept")
            .copy(archive.join("record.json").display().to_string())
            .undo(format!("`moi ssh down --rollback {}` puts back what that change replaced", archive.display())),
    );
    Ok("kept: the change stays as it is".to_string())
}

/// Words for what is done, or with a dry run would be.
pub(crate) struct Saying {
    pub(crate) dry_run: bool,
    pub(crate) said: Vec<String>,
}

impl Saying {
    /// A change moi makes: on a dry run, its "would" line is said; otherwise it is made and recorded.
    pub(crate) fn change(
        &mut self,
        host: &dyn Host,
        change: Change,
        doing: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if self.dry_run {
            self.said.push(change.would());
            return Ok(());
        }
        doing()?;
        crate::talk::changed(host, change);
        Ok(())
    }

    /// Work whose own code records what it changes: on a dry run, `what` is said; otherwise only done.
    pub(crate) fn records_itself(
        &mut self,
        what: String,
        doing: impl FnOnce() -> Result<(), String>,
    ) -> Result<(), String> {
        if self.dry_run {
            self.said.push(format!("would {what}"));
            return Ok(());
        }
        doing()
    }

    pub(crate) fn act(&mut self, what: String, doing: impl FnOnce() -> Result<(), String>) -> Result<(), String> {
        if self.dry_run {
            self.said.push(format!("would {what}"));
            return Ok(());
        }
        doing()?;
        self.said.push(what);
        Ok(())
    }
}

/// Take a name away, in the reverse of how it came: the record, the rule, then the sign-in and what
/// sshd trusts of it; and with the tunnel's last rule the tunnel, its connector and the policy.
fn remove_route(
    cx: &Cx<'_>,
    account: &Account<'_>,
    pieces: &mut Pieces,
    (hostname, why): (&str, &str),
    say: &mut Saying,
) -> Result<(), String> {
    let host = cx.host.as_ref();
    let api = account.api;
    let dry_run = say.dry_run;
    let _because = pieces::because(why);
    let route = pieces.route(hostname).cloned().unwrap_or_default();
    let tunnel_name = pieces::tunnel_name(cx.server());
    if let Some(id) = &route.record {
        let change = Change::new(Place::Cloudflare, format!("DNS record {hostname}"), why)
            .before(format!("CNAME → the tunnel {tunnel_name} (proxied through Cloudflare)"))
            .undo("`moi ssh up` makes it again");
        say.change(host, change, || gone(api.delete_record(&route.zone, id)))?;
    }
    if let Some(tunnel) = &pieces.tunnel
        && account.remove_rule(host, tunnel, hostname, false)?
    {
        say.records_itself(format!("remove the tunnel's rule for {hostname}"), || {
            account.remove_rule(host, tunnel, hostname, true).map(|_| ())
        })?;
    }
    if let Some(id) = &route.app {
        let change =
            Change::new(Place::Cloudflare, format!("Access application \"{}\"", pieces::app_name(hostname)), why)
                .before(format!("the sign-in in front of {hostname}"))
                .undo("`moi ssh up` makes it again");
        say.change(host, change, || gone(api.delete_access(account.id, "apps", id)))?;
    }
    if host.exists(Path::new(ACCESS_DROP_IN)) || host.exists(Path::new(ACCESS_CA)) {
        let change = Change::new(Place::Server, format!("sshd: {ACCESS_DROP_IN} and {ACCESS_CA}"), why)
            .before("sshd trusts certificates from Cloudflare Access (the terminal in the browser)")
            .undo("`moi ssh up` writes them again");
        say.change(host, change, || remove_access_files(host).and_then(|_| reload_sshd(cx)))?;
    }
    for alias in alias_users(host) {
        let change = Change::new(
            Place::Server,
            format!("user name {alias} (a second name moi gave an account; its home stays)"),
            why,
        )
        .before("there, for the terminal in the browser")
        .undo("`moi ssh up` makes it again");
        say.change(host, change, || cx.run("userdel", &["-f", alias.as_str()]))?;
    }
    // in the caller's copy also on a dry run, which then says what goes with the last name
    pieces.routes.retain(|r| r.hostname != hostname);
    if !dry_run {
        pieces.save(cx.db);
    }
    leave_tunnel(cx, account, pieces, say)
}

/// With the tunnel's last name the tunnel goes, and with it its connector, the secret, the program
/// and the policies. Nothing happens while a name is left, or a wildcard record of moi's leads to it.
pub(crate) fn leave_tunnel(
    cx: &Cx<'_>,
    account: &Account<'_>,
    pieces: &mut Pieces,
    say: &mut Saying,
) -> Result<(), String> {
    let host = cx.host.as_ref();
    let api = account.api;
    let dry_run = say.dry_run;
    if pieces.uses_tunnel() {
        return Ok(());
    }
    // the last rule went, and no wildcard record leads here: the tunnel goes
    let why = "nothing of moi's goes through this server's tunnel any more";
    if tunnel::there(host) {
        say.records_itself(
            format!(
                "stop and remove {}, the tunnel's secret and cloudflared {}",
                tunnel::SERVICE,
                tunnel::PROGRAM.version
            ),
            || tunnel::down(host),
        )?;
    }
    if let Some(id) = pieces.tunnel.clone() {
        let change = Change::new(Place::Cloudflare, format!("tunnel {}", pieces::tunnel_name(cx.server())), why)
            .before(format!("there (id {id}), with this server connected to it"))
            .undo("`moi ssh up` makes it again");
        say.change(host, change, || gone(api.delete_tunnel(account.id, &id)))?;
    }
    for (id, name, what) in [
        (pieces.only_me.clone(), pieces::ONLY_ME, "lets only your address through moi's sign-ins"),
        (pieces.public_api.clone(), pieces::PUBLIC_API, "lets everybody through to the paths other programs need"),
    ] {
        if let Some(id) = id {
            let change = Change::new(Place::Cloudflare, format!("Access policy \"{name}\""), why)
                .before(what)
                .undo("`moi ssh up` makes it again");
            say.change(host, change, || gone(api.delete_access(account.id, "policies", &id)))?;
        }
    }
    if pieces.otp.is_some() {
        say.said.push(
            "sign-in by a code sent by e-mail (one-time PIN) stays switched on for the Cloudflare account: other applications of yours may use it"
                .to_string(),
        );
    }
    *pieces = Pieces::default();
    if !dry_run {
        pieces.save(cx.db);
        cx.db.unset_setting(crate::cloudflare::STANDING);
    }
    Ok(())
}

/// moi's pieces of a name, found again at Cloudflare by their marks where `moi.db` does not have them.
fn find_again(account: &Account<'_>, pieces: &mut Pieces, zone: &Zone, hostname: &str) -> Result<(), String> {
    pieces.account.clone_from(&zone.account);
    account.ensure_tunnel(pieces, false)?;
    let mut route = pieces.route(hostname).cloned().unwrap_or_default();
    (route.hostname, route.zone) = (hostname.to_string(), zone.id.clone());
    if let Some(tunnel) = pieces.tunnel.clone() {
        // a record that is somebody's is not moi's to find
        let _ = account.ensure_record(&mut route, &tunnel, false);
    }
    account.ensure_app(hostname, "ssh", &mut route.app, "", "", false)?;
    account.ensure_only_me(pieces, false)?;
    let found = route.record.is_some() || route.app.is_some() || pieces.tunnel.is_some();
    if found || pieces.route(hostname).is_some() {
        *pieces.route_mut(hostname) = route;
    }
    Ok(())
}

/// The name `down` is about: `[ssh]`'s, else the one `moi.db` has a route to sshd for.
pub fn hostname_of(cx: &Cx<'_>) -> Option<String> {
    let known = Pieces::load(cx.db).routes.into_iter().find(|r| r.service == SERVICE).map(|r| r.hostname);
    cx.loaded.config.ssh.hostname.clone().or(known)
}

/// `moi ssh down`: what moi made for the name goes, and nothing is put back. sshd stays on keys
/// only unless the user says otherwise: turning passwords on again is not a cleanup.
pub fn down(cx: &Cx<'_>, secret: Option<Secret>, dry_run: bool) -> Result<Vec<String>, String> {
    let host = cx.host.as_ref();
    let Some(hostname) = hostname_of(cx) else { return Ok(Vec::new()) };
    let mut say = Saying { dry_run, said: Vec::new() };
    let api = Api::new(
        cx.host,
        secret.ok_or_else(|| {
            format!(
                "the Cloudflare API token is needed to remove what moi made there (the secret {}): `moi ssh down` at a terminal asks for it",
                token::SECRET
            )
        })?,
    );
    let mut pieces = Pieces::load(cx.db);
    let zone = match api.zone(&hostname).map_err(|e| e.to_string())? {
        Some(zone) => zone,
        None => {
            return Err(format!(
                "the API token does not see the domain of {hostname}: what moi made there cannot be removed with it. Include the domain in the token's Zone Resources (https://dash.cloudflare.com/profile/api-tokens → ⋯ → Edit), then `moi ssh down` again"
            ));
        }
    };
    let account = Account { api: &api, id: &zone.account, server: cx.server() };
    find_again(&account, &mut pieces, &zone, &hostname)?;
    // a session that came in through the tunnel ends with it
    let through = host.env("SSH_CONNECTION").is_some_and(|c| c.starts_with("127.0.0.1 ") || c.starts_with("::1 "));
    if through && !dry_run && pieces.route(&hostname).is_some() {
        let question = Question::text(
            format!("You are connected through {hostname}, the way in this removes"),
            format!("Type \"{hostname}\" to remove it"),
            "nothing is removed.",
        )
        .now(format!("this session came in through this server's tunnel, by {hostname}."))
        .yes(format!(
            "the tunnel, its sign-in and the DNS record of {hostname} go: this session ends with them, and `ssh` through {hostname} stops working. Reach the server another way (at home, or its console) afterwards."
        ))
        .undo("`moi ssh up`, from another way in, makes it all again.");
        if !crate::typed::word(host, &question, &hostname) {
            return Err(format!(
                "nothing was removed: this session came in through {hostname}, and removing it ends the session. `moi ssh down` at a terminal removes it once {hostname} is typed"
            ));
        }
    }
    // a name an earlier `up` served SSH on goes too: the server has one way in of this kind
    let earlier: Vec<String> = pieces
        .routes
        .iter()
        .filter(|r| r.service == SERVICE && r.hostname != hostname)
        .map(|r| r.hostname.clone())
        .collect();
    let why = "you ran `moi ssh down`";
    for name in earlier.iter().chain([&hostname]) {
        remove_route(cx, &account, &mut pieces, (name, why), &mut say)?;
    }
    if host.exists(Path::new(SSHD_DROP_IN)) {
        let question = Question::yes_no(
            "Password logins to this server",
            "Turn password logins on again?",
            "sshd stays on keys only; `moi ssh down` asks again while moi's setting is there.",
        )
        .now(format!("sshd lets in only computers whose key is let in: `moi ssh up` turned passwords off ({SSHD_DROP_IN})."))
        .yes(format!(
            "{SSHD_DROP_IN} is deleted and sshd reloaded: passwords work as they did before `moi ssh up` (open sessions stay)."
        ))
        .undo("`moi ssh up` turns them off again.");
        if !dry_run && crate::talk::ask_yes_no(host, &question, false) == Some(true) {
            let change = Change::new(
                Place::Server,
                format!("sshd: password logins ({SSHD_DROP_IN})"),
                "you said yes to turning them on again",
            )
            .before("keys only")
            .after("passwords accepted, as before `moi ssh up` (sshd reloaded)")
            .undo("`moi ssh up` turns them off again");
            say.change(host, change, || {
                host.remove_file(Path::new(SSHD_DROP_IN))
                    .map_err(|e| format!("cannot remove {SSHD_DROP_IN}: {e}"))
                    .and_then(|()| reload_sshd(cx))
            })?;
        } else if dry_run {
            // the dry run names the command that asks, never a file to delete or a reload by hand
            say.said.push(
                "sshd is on keys only: `moi ssh down` at a terminal asks whether to turn password logins on again"
                    .to_string(),
            );
        } else {
            say.said
                .push("sshd stays on keys only: `moi ssh down` asks again whether to turn passwords on".to_string());
        }
    }
    let path = cx.loaded.paths.config.clone();
    let text = host.read_to_string(&path).unwrap_or_default();
    if remove_block(&text) != text {
        let change = Change::new(Place::Server, format!("[ssh] in {}", path.display()), why)
            .before("the block `moi ssh up` wrote")
            .undo("`moi ssh up` writes it again");
        say.change(host, change, || {
            host.write(&path, remove_block(&text).as_bytes(), 0o644).map_err(|e| e.to_string())
        })?;
    }
    if !dry_run {
        cx.db.unset_setting(PENDING);
    }
    Ok(say.said)
}

/// What the timer runs when a change made over the tunnel was not confirmed (`down --rollback`):
/// what the run replaced is put back first, as it was, so that the old way in works again; then
/// what the run made is removed.
pub fn rollback(cx: &Cx<'_>, archive: &Path, dry_run: bool) -> Result<Vec<String>, String> {
    let host = cx.host.as_ref();
    let Some(mut record) = load(host, archive) else {
        return Err(format!("{} holds no record of a `moi ssh up`: nothing to put back from there", archive.display()));
    };
    let mut say = Saying { dry_run, said: Vec::new() };
    if record.undone {
        return Ok(say.said);
    }
    let hostname = record.hostname.clone();
    let secret = token::stored(host, cx.loaded)
        .ok_or("the Cloudflare API token is needed to put back what was replaced, and this server has none stored")?;
    let api = Api::new(cx.host, secret);
    let mut pieces = Pieces::load(cx.db);
    let account_id = pieces.account.clone();
    let account = Account { api: &api, id: &account_id, server: cx.server() };
    let mut route = pieces.route(&hostname).cloned().unwrap_or_default();
    let why = "a change made over SSH was not confirmed in time (`moi ssh confirm`), so it is undone";
    let _because = pieces::because(why);
    for foreign in &record.replaced {
        // a rule is recorded where the tunnel's rules are written
        if let Foreign::Rule { tunnel: other, rule, .. } = foreign {
            say.records_itself(format!("put back {}", foreign.describe()), || {
                account.put_back_rule(host, other, rule)
            })?;
            continue;
        }
        let change = Change::new(Place::Cloudflare, foreign.describe(), why)
            .before(format!("moi's, for {hostname}"))
            .after("put back as it was")
            .copy(archive.join("record.json").display().to_string())
            .undo(format!("`moi ssh up` asks again before it takes {hostname}"));
        say.change(host, change, || match foreign {
            Foreign::Record(old) => {
                let mut as_it_was = serde_json::json!({ "comment": "" });
                for key in ["type", "name", "content", "proxied", "ttl", "comment"] {
                    if !old[key].is_null() {
                        as_it_was[key] = old[key].clone();
                    }
                }
                // the one moi took over in place goes back in place; another needs moi's out of its way
                if route.record.as_deref() == old["id"].as_str() {
                    route.record = None;
                    return api
                        .patch_record(&route.zone, old["id"].as_str().unwrap_or_default(), &as_it_was)
                        .map(|_| ())
                        .map_err(|e| e.to_string());
                }
                if let Some(mine) = route.record.take() {
                    gone(api.delete_record(&route.zone, &mine))?;
                }
                api.create_record(&route.zone, &as_it_was).map(|_| ()).map_err(|e| e.to_string())
            }
            Foreign::Rule { .. } => Ok(()),
            Foreign::App(old) => {
                if let Some(mine) = route.app.take() {
                    gone(api.delete_access(account.id, "apps", &mine))?;
                }
                api.create_access(account.id, "apps", &pieces::app_to_send(old)).map(|_| ()).map_err(|e| e.to_string())
            }
        })?;
    }
    if !dry_run && pieces.route(&hostname).is_some() {
        *pieces.route_mut(&hostname) = route;
        pieces.save(cx.db);
    }
    if record.made_route {
        remove_route(cx, &account, &mut pieces, (&hostname, why), &mut say)?;
    }
    if record.passwords_closed {
        let change = Change::new(Place::Server, format!("sshd: password logins ({SSHD_DROP_IN})"), why)
            .before("keys only")
            .after("passwords accepted, as before (sshd reloaded)")
            .undo("`moi ssh up` turns password logins off again");
        say.change(host, change, || match host.remove_file(Path::new(SSHD_DROP_IN)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(format!("cannot remove {SSHD_DROP_IN}: {e}")),
            _ => reload_sshd(cx),
        })?;
    }
    if !dry_run {
        cx.db.unset_setting(PENDING);
        record.undone = true;
        save(host, archive, &record)?;
    }
    Ok(say.said)
}

/// Tell the running sshd about its configuration. One that is not running (it is started by its
/// socket) reads it when it starts.
fn reload_sshd(cx: &Cx<'_>) -> Result<(), String> {
    // Debian's unit, then everyone else's
    cx.run("systemctl", &["try-reload-or-restart", "ssh.service"])
        .or_else(|_| cx.run("systemctl", &["try-reload-or-restart", "sshd.service"]))
}

/// Step 7: password logins off, when the plan says so. sshd checks the configuration before it is
/// told about it, and has to say that passwords are off; otherwise the file goes again.
pub fn close_passwords(cx: &Cx<'_>, plan: &Plan, archive: &Path) -> Result<Option<String>, String> {
    if !plan.close_passwords {
        return Ok(None);
    }
    let host = cx.host.as_ref();
    let file = Path::new(SSHD_DROP_IN);
    let mut record = load(host, archive).unwrap_or_default();
    record.hostname.clone_from(&plan.settings.hostname);
    record.passwords_closed = true;
    save(host, archive, &record)?;
    let text = "# Written by `moi ssh up`; removed by `moi ssh down`. `moi ssh up --passwords` keeps passwords.\nPasswordAuthentication no\nKbdInteractiveAuthentication no\n";
    let done = host
        .create_dir_all(file.parent().unwrap_or(Path::new("/")), 0o755)
        .and_then(|()| host.write(file, text.as_bytes(), 0o644))
        .map_err(|e| format!("cannot write {SSHD_DROP_IN}: {e}"))
        .and_then(|()| cx.run("sshd", &["-t"]))
        .and_then(|()| match Sshd::ask(host) {
            Some(sshd) if !sshd.takes_passwords() => Ok(()),
            // `sshd -T` is the truth; the file it starts from is the system's own where the user
            // wrote none (openSUSE ships it under /usr/etc)
            _ => Err(format!(
                "another setting of sshd's wins (does {} include /etc/ssh/sshd_config.d/*.conf at its top?)",
                ["/etc/ssh/sshd_config", "/usr/etc/ssh/sshd_config"]
                    .into_iter()
                    .find(|file| host.exists(Path::new(file)))
                    .unwrap_or("/etc/ssh/sshd_config")
            )),
        })
        .and_then(|()| reload_sshd(cx));
    if let Err(why) = done {
        let _ = host.remove_file(file);
        record.passwords_closed = false;
        save(host, archive, &record)?;
        return Err(format!("password logins are still on: {why}. {SSHD_DROP_IN} was taken away again"));
    }
    crate::talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("sshd: password logins ({SSHD_DROP_IN})"),
            format!(
                "{} has a public name now, and a key may log in as {}, so nobody is locked out (`moi ssh up --passwords` keeps them)",
                plan.settings.hostname, plan.settings.user
            ),
        )
        .before("passwords accepted")
        .after("keys only, for every user (sshd reloaded; open sessions stayed)")
        .undo(format!("`moi ssh down` asks whether to turn passwords on again (it deletes {SSHD_DROP_IN})")),
    );
    Ok(None)
}

/// `moi.toml` without moi's `[ssh]` block.
fn remove_block(text: &str) -> String {
    let (Some(begin), Some(end)) = (text.find(BLOCK_BEGIN), text.find(BLOCK_END)) else { return text.to_string() };
    if end < begin {
        return text.to_string();
    }
    let before = text[..begin].trim_end_matches('\n');
    let after = text[end + BLOCK_END.len()..].trim_start_matches('\n');
    match (before.is_empty(), after.is_empty()) {
        (true, _) => after.to_string(),
        (false, true) => format!("{before}\n"),
        (false, false) => format!("{before}\n\n{after}"),
    }
}

/// The SSH handshake through the public name: how long it took, in milliseconds.
pub fn handshake(host: &Arc<dyn Host>, hostname: &str) -> Result<u64, crate::net::HandshakeError> {
    let started = host.monotonic();
    let first = Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(15))
        .websocket_first_bytes(&format!("https://{hostname}/"), 8)?;
    if !first.starts_with(b"SSH-2.0-") {
        let shown: String = String::from_utf8_lossy(&first).chars().take(40).filter(|c| !c.is_control()).collect();
        return Err(crate::net::HandshakeError {
            stage: "banner",
            error: format!("what answers is not an SSH server (\"{shown}\")"),
        });
    }
    Ok(u64::try_from(host.monotonic().saturating_sub(started).as_millis()).unwrap_or(u64::MAX))
}

// ------------------------------------------------------------------------------------------------ the client side

/// Quote for a POSIX shell.
pub(crate) fn quoted(value: &str) -> String {
    format!("'{}'", value.replace('\'', "'\\''"))
}

/// The one command for a computer, and what to say below it. The computer connects with Cloudflare's
/// own client, `cloudflared access ssh`, as a `ProxyCommand` (ARCHITECTURE.md § SSH (The client)): the command
/// checks it is there, pins the server's host key in a file of its own, and puts one marked `Host`
/// block in front of `~/.ssh/config`, replacing an earlier one. Running it again changes nothing.
/// Every option of the block is one portable OpenSSH has (nothing of Apple's ssh alone, like
/// `UseKeychain`, so no `IgnoreUnknown` is needed for it), and the command asks ssh itself whether it
/// still reads the file (`ssh -G`): when it does not, the file is put back as it was and ssh's own
/// words are shown.
/// The block names cloudflared by its full path, for programs that start `ssh` without the shell's `PATH`.
pub fn connect(host: &dyn Host, settings: &Settings) -> Result<String, Error> {
    let key_file = "/etc/ssh/ssh_host_ed25519_key.pub";
    let key = host
        .read_to_string(Path::new(key_file))
        .map_err(|e| Error::host(format!("cannot read the server's SSH key {key_file} (is sshd installed?)"), e))?;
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
         cp -p ~/.ssh/config ~/.ssh/config.moi-was\n\
         cat ~/.ssh/config.moi-new > ~/.ssh/config && rm ~/.ssh/config.moi-new\n\
         if ! why=$(ssh -G {alias} 2>&1 >/dev/null </dev/null); then\n\
         \x20 cat ~/.ssh/config.moi-was > ~/.ssh/config && rm ~/.ssh/config.moi-was\n\
         \x20 printf '%s\\n' \"ssh does not read ~/.ssh/config with moi's entry in it, so the file was put back as it was. It said:\" \"$why\" >&2\n\
         \x20 echo 'Take the line ssh names out of ~/.ssh/config, or put it under the Host it is for, then paste this command again.' >&2\n\
         \x20 exit 1\n\
         fi\n\
         rm -f ~/.ssh/config.moi-was\n\
         pub=; for k in id_ed25519 id_ecdsa id_rsa; do [ -f ~/.ssh/$k.pub ] && {{ pub=~/.ssh/$k.pub; break; }}; done\n\
         [ -n \"$pub\" ] || {{ ssh-keygen -q -t ed25519 -N '' -f ~/.ssh/id_ed25519 && pub=~/.ssh/id_ed25519.pub; }} || pub=\n\
         echo 'Done. Connect with: ssh {alias}'\n\
         if [ -n \"$pub\" ]; then\n\
         echo 'If this computer is not let in yet, run this on the server, then ssh {alias} here:'\n\
         echo \"  moi ssh authorize '$(cat \"$pub\")'\"\n\
         fi\n\
         )\n{steps}\n\
         To undo it on a computer, paste this there: it takes out exactly what the command above wrote (the key, if it made one, stays).\n\
         (\n\
         touch ~/.ssh/config\n\
         sed '/^{begin}$/,/^{end}$/d' ~/.ssh/config > ~/.ssh/config.moi-new\n\
         cat ~/.ssh/config.moi-new > ~/.ssh/config && rm ~/.ssh/config.moi-new\n\
         rm -f {known}\n\
         echo 'Removed: ssh {alias} no longer goes to this server from here'\n\
         )\n",
        steps =
            connect_steps(alias, hostname, &known, &settings.user, &host_key.join(" ")).render(crate::talk::width()),
        pin = quoted(&format!("{hostname} {}", host_key.join(" "))),
        user = settings.user,
    ))
}

/// What the user does on each computer, around the command [`connect`] prints: install cloudflared,
/// run the command, let the computer's key in (Cloudflare's documentation, "SSH with client-side
/// cloudflared" and "Downloads"; macOS and Linux first, Windows through WSL as the other way).
fn connect_steps(alias: &str, hostname: &str, known: &str, user: &str, host_key: &str) -> Steps {
    let check = format!(
        "the command ends with `Done. Connect with: ssh {alias}`. Then `ssh {alias}` opens a browser at Cloudflare's sign-in for {hostname} (the first time, then once a month): type your e-mail address, select Send login code, and type the code Cloudflare e-mails you (from noreply@notify.cloudflare.com), then Sign in."
    );
    let fails = format!(
        "`cloudflared: command not found`: step 1 is missing, or the terminal was open before it (open a new one). `Permission denied (publickey)`: run on the server the line the command printed last, then `ssh {alias}` again. `That account does not have access.` at the sign-in: the address typed is not the one let in (`moi ssh status` on the server names it)."
    );
    let unix = Steps::new(format!("On each computer that should reach the server with `ssh {alias}`"), check, fails)
        .why("SSH reaches this server only through its Cloudflare tunnel, behind Cloudflare's sign-in; Cloudflare's program cloudflared carries it there from the computer.")
        .at(
            "Install cloudflared. macOS: `brew install cloudflared`. Linux: add Cloudflare's package repository as its page shows for your distribution, then install the package cloudflared:",
            "https://pkg.cloudflare.com/",
        )
        .step("Open a terminal and paste the whole command above, from its first ( to its last ), then Enter.")
        .step(format!(
            "It writes one block at the top of ~/.ssh/config (between `# >>> moi ssh {alias}` and `# <<< moi ssh {alias}`) and the server's key to {known}; a computer without an SSH key gets one (~/.ssh/id_ed25519). The command at the very end undoes it, pasted the same way."
        ))
        .step("If this computer is not let in yet, its last line is a `moi ssh authorize '…'`: run that on the server.")
        .step(format!("Then type `ssh {alias}`."));
    // Windows 10 and 11 have OpenSSH's client; cloudflared comes from winget (Cloudflare's "Downloads").
    // There is no command there: the steps are typed one by one, so they end in their own words, and
    // the server's key is pinned as the command pins it, never trusted by typing yes
    let file = known.trim_start_matches("~/.ssh/");
    let windows_check = format!(
        "`ssh {alias}` opens a browser at Cloudflare's sign-in for {hostname} (the first time, then once a month): type your e-mail address, select Send login code, and type the code Cloudflare e-mails you (from noreply@notify.cloudflare.com), then Sign in. No question about the server's key comes: step 6 told this computer which key is the server's."
    );
    let windows_fails = format!(
        "`'cloudflared' is not recognized`: step 2 is missing, or PowerShell was open before it (close it and open it again). `Permission denied (publickey)`: step 8 is missing; run it on the server, then `ssh {alias}` again. `Host key verification failed`: the line of step 6 is not in {file} exactly as shown. `That account does not have access.` at the sign-in: the address typed is not the one let in (`moi ssh status` on the server names it)."
    );
    let windows = Steps::new("On Windows", windows_check, windows_fails)
        .step("Open PowerShell (Start, type PowerShell, Enter). Type `ssh -V`: it shows OpenSSH's version. If it says ssh is not recognised: Settings → System → Optional features → View features, find OpenSSH Client, Add.")
        .at("Install cloudflared, then close PowerShell and open it again:", "winget install --id Cloudflare.cloudflared")
        .at("Make this computer's key, if it has none (press Enter at each question):", "ssh-keygen -t ed25519")
        .at(
            "Open the SSH settings in Notepad (say yes if it asks to make the file):",
            "notepad $env:USERPROFILE\\.ssh\\config",
        )
        .at(
            "Paste this block at the top, then save and close Notepad:",
            // the address is indented by the steps' own margin on its first line only
            format!(
                "Host {alias}\n       HostName {hostname}\n       User {user}\n       ProxyCommand cloudflared access ssh --hostname %h\n       UserKnownHostsFile {known}\n       StrictHostKeyChecking yes\n       ServerAliveInterval 15"
            ),
        )
        .at(
            "Open the file of the server's key in Notepad (say yes if it asks to make it), paste this one line, then save and close Notepad:",
            format!("notepad $env:USERPROFILE\\.ssh\\{file}\n       {hostname} {host_key}"),
        )
        .at("Show this computer's key:", "type $env:USERPROFILE\\.ssh\\id_ed25519.pub")
        .step("On the server, type moi ssh authorize, a space and a single quote ('), paste that whole line, type another single quote and press Enter.")
        .step(format!("Then type `ssh {alias}`. Or use WSL (Windows Subsystem for Linux) and the command above, as on Linux."));
    unix.instead(windows)
}

/// What happened to a key.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Authorized {
    /// The key's name, and the undo of adding its line.
    Added(String, String),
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
    let raw = base64_decode(blob)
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
            "there is no user {user} on this server: `moi ssh up --user` with the name of a user here says who logs in"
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
    let line = format!("{kind} {blob} {label}").trim_end().to_string();
    text.push_str(&line);
    text.push('\n');
    host.write(&file, text.as_bytes(), 0o600)
        .map_err(|e| Error::host(format!("cannot write {}", file.display()), e))?;
    let _ = host.set_mode(&file, 0o600);
    let _ = host.set_owner(&file, uid, gid);
    let undo = crate::undo::command(crate::undo::Action::LineGone { path: file.display().to_string(), line });
    Ok(Authorized::Added(label, undo))
}

/// Standard or URL-safe base64, padded or not.
pub fn base64_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let (mut buffer, mut bits) = (0_u32, 0_u8);
    for c in input.bytes().filter(|c| *c != b'=') {
        let value = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            _ => return None,
        };
        buffer = (buffer << 6) | u32::from(value);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(u8::try_from((buffer >> bits) & 0xff).ok()?);
        }
    }
    Some(out)
}

/// `SHA256:…` of a public key, as `ssh-keygen -l` prints it.
pub fn fingerprint(blob: &str) -> Option<String> {
    use sha2::{Digest, Sha256};
    let raw = base64_decode(blob)?;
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

// ------------------------------------------------------------------------------------------------ health and status

/// The tunnel's health as the `ssh` check reports it: up or down, and the message (stable: monitors
/// and people read it). `probe` adds the look from outside, through the public name.
pub fn health(host: &Arc<dyn Host>, settings: &Settings, probe: bool) -> (bool, String) {
    if !tunnel::running(host.as_ref()) {
        return (false, "SSH tunnel down: cloudflared not running".to_string());
    }
    let connections = match tunnel::ready(host, &settings.metrics) {
        Ok(0) => return (false, "SSH tunnel down: no edge connections".to_string()),
        Ok(n) => n,
        Err(error) => return (false, format!("SSH tunnel down: metrics not answering ({error})")),
    };
    let hostname = &settings.hostname;
    if !probe {
        return (true, format!("SSH tunnel up: {connections} edge connections ({hostname})"));
    }
    match handshake(host, hostname) {
        Ok(ms) => (true, format!("SSH tunnel up: {connections} edge connections ({hostname}), handshake {ms} ms")),
        // the tunnel answers; the client's `cloudflared access ssh` signs in before SSH goes through
        Err(e) if e.stage == "access" => {
            (true, format!("SSH tunnel up: {connections} edge connections ({hostname}), behind Cloudflare Access"))
        }
        Err(e) => (false, format!("SSH tunnel down: public handshake failed ({}: {})", e.stage, e.error)),
    }
}

/// Everything `moi ssh status` shows.
#[derive(Debug, Clone, Serialize)]
pub struct Status {
    pub hostname: String,
    pub alias: String,
    /// The tunnel's health: the check's message, with the look from outside.
    pub up: bool,
    pub message: String,
    pub connector_version: Option<String>,
    /// The rule's service, and the record, when Cloudflare could be asked.
    pub ingress: Option<String>,
    pub dns: Option<String>,
    pub sshd: Vec<String>,
    pub keys: Vec<(String, String)>,
    /// A change made over the tunnel waits for `moi ssh confirm`.
    pub awaiting_confirmation: bool,
    /// The second names moi gave the user's account, for Cloudflare Access's sign-in.
    pub aliases: Vec<String>,
    /// Other names of the user's account (the same id and home) that moi did not make.
    pub other_names: Vec<String>,
    /// The session of the terminal in the browser; `None` where there is no such terminal.
    pub session: Option<session::Session>,
}

pub fn status(cx: &Cx<'_>, settings: &Settings) -> Status {
    let host = cx.host;
    let (up, message) = health(host, settings, true);
    let mut status = Status {
        hostname: settings.hostname.clone(),
        alias: settings.alias.clone(),
        up,
        message,
        connector_version: tunnel::PROGRAM
            .started_by(host.as_ref(), tunnel::UNIT)
            .map(|version| format!("cloudflared {version}")),
        ingress: None,
        dns: None,
        sshd: sshd_findings(host.as_ref()).unwrap_or_default(),
        keys: authorized_keys(host.as_ref(), &settings.user),
        awaiting_confirmation: pending(cx.db).is_some(),
        aliases: account_aliases(host.as_ref(), &settings.user)
            .into_iter()
            .filter(|(_, mois)| *mois)
            .map(|(name, _)| name)
            .collect(),
        other_names: account_aliases(host.as_ref(), &settings.user)
            .into_iter()
            .filter(|(_, mois)| !*mois)
            .map(|(name, _)| name)
            .collect(),
        session: None,
    };
    let pieces = Pieces::load(cx.db);
    status.session = session_now(host.as_ref(), settings, pieces.email.as_deref().unwrap_or_default());
    if let (Some(secret), Some(tunnel), Some(mut route)) =
        (token::stored(host.as_ref(), cx.loaded), pieces.tunnel.clone(), pieces.route(&settings.hostname).cloned())
    {
        let api = Api::new(host, secret);
        let account = Account { api: &api, id: &pieces.account, server: cx.server() };
        status.ingress = account
            .put_rule(host.as_ref(), &tunnel, &route.hostname, SERVICE, false)
            .ok()
            .map(|missing| if missing { "no rule for this name".to_string() } else { SERVICE.to_string() });
        status.dns = Some(match account.ensure_record(&mut route, &tunnel, false) {
            Ok(Was::Right) => format!("CNAME → {}", pieces::tunnel_name(cx.server())),
            Ok(Was::Missing) => "no record".to_string(),
            Ok(Was::Wrong(what)) => format!("points elsewhere: {what}"),
            Err(why) => why,
        });
    }
    status
}

/// The browser terminal's session as it is on this server, where there is such a terminal.
fn session_now(host: &dyn Host, settings: &Settings, email: &str) -> Option<session::Session> {
    let text = host.read_to_string(Path::new(ACCESS_DROP_IN)).ok()?;
    let why = match session::set_up_for(&text) {
        Some(_) if !crate::system::has(host, Tool::Tmux.program()) => {
            Some("tmux, which keeps it, is gone (`moi ssh up` installs it again)".to_string())
        }
        Some(alias) if !session_is_right(host, &alias) => {
            Some("its files are not as moi writes them (`moi ssh up` writes them again)".to_string())
        }
        Some(_) => session::impossible(host),
        None => Some(match session_for(host, settings, email, false) {
            Ok(_) => "`moi ssh up` makes it last".to_string(),
            Err(why) => why,
        }),
    };
    Some(session::Session::now(host, &settings.user, why))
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
        out.push_str(&format!("  program    {version}\n"));
    }
    if let Some(ingress) = &status.ingress {
        out.push_str(&format!("  rule       {} → {ingress}\n", status.hostname));
    }
    if let Some(dns) = &status.dns {
        out.push_str(&format!("  dns        {dns}\n"));
    }
    for alias in &status.aliases {
        out.push_str(&format!(
            "  account    Cloudflare's sign-in logs in as {alias}, a second name moi made for your account (the same user); `moi ssh down` removes it\n"
        ));
    }
    for name in &status.other_names {
        out.push_str(&format!(
            "  account    {name}: another name of your account (the same id and home), not made by moi; `moi ssh down` leaves it\n"
        ));
    }
    if let Some(session) = &status.session {
        out.push_str(&format!("  session    {}\n", session.line));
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
    out.push_str("  everything moi has at Cloudflare: `moi cloudflare status`\n");
    out
}

/// The plan as people read it.
pub fn render(plan: &Plan) -> String {
    let name = if plan.settings.hostname.is_empty() { "the name is not known yet" } else { &plan.settings.hostname };
    let mut out = format!("moi ssh up — {name} (Cloudflare Tunnel, behind Cloudflare Access)\n");
    for step in &plan.steps {
        let mark = match step.action {
            Action::Ok => "ok    ",
            Action::Change => "change",
            Action::Note => "note  ",
            Action::Stop => "STOP  ",
        };
        out.push_str(&format!("  {mark}  {:<12} {}\n", step.name, step.text));
    }
    if plan.stopped().is_some() {
        out.push_str("nothing was changed: the run cannot go on (see STOP above)\n");
    } else if plan.changes() == 0 {
        out.push_str("everything is already as it should be: nothing to change\n");
    }
    out
}
