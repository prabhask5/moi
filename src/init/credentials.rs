//! The passwords and keys moi keeps, as the first step of `moi init`
//! (ARCHITECTURE.md § Init (Passwords and keys first)): every one, with everything it is used for across moi and the group each use
//! belongs to, tested before anything is set up. The Cloudflare token is tested for what this run
//! needs and nothing else ([`crate::cloudflare::token::Scope`]); what it lacks is fixed here, in one
//! go, before a group needs it.

use std::sync::Arc;

use super::groups::{Planned, Session};
use crate::cloudflare::token::{self, Scope};
use crate::error::Error;

/// One use of a credential, and where in moi it is: the group of `moi init`, and commands.
#[derive(Debug, Clone, Copy)]
pub struct Use {
    pub what: &'static str,
    /// The group of `moi init` that sets it up.
    pub group: &'static str,
    /// Commands that use it too.
    pub also: &'static str,
}

/// A password or key moi keeps.
#[derive(Debug, Clone, Copy)]
pub struct Credential {
    pub title: &'static str,
    /// The settings of `moi.toml` that refer to it.
    pub settings: &'static [&'static str],
    pub uses: &'static [Use],
}

const fn used(what: &'static str, group: &'static str, also: &'static str) -> Use {
    Use { what, group, also }
}

/// Every password and key moi keeps, in the order the section lists them.
pub const CREDENTIALS: &[Credential] = &[
    Credential {
        title: "The Cloudflare API token",
        settings: &["cloudflare.api_token"],
        uses: &[
            used(
                "this server's tunnel and its connector (moi-tunnel.service), which bring your public names here",
                "domain",
                "moi route add, moi ssh up",
            ),
            used(
                "the DNS records of your public names (the catch-all record, ssh., devbox.)",
                "domain",
                "moi route add, moi ssh up, moi devbox up",
            ),
            used(
                "the sign-in in front of your public names (Cloudflare Access), so that only you open what is yours",
                "domain",
                "moi route add, moi ssh up",
            ),
            used("moi's R2 buckets: the copy of the backups, and the links for AI chats", "r2", "moi cloudflare r2"),
            used("reading R2's usage, to stay inside Cloudflare's free limits", "r2", "moi backup"),
        ],
    },
    Credential {
        title: "The R2 access keys",
        settings: &[
            "backup.offsite.env.AWS_ACCESS_KEY_ID",
            "backup.offsite.env.AWS_SECRET_ACCESS_KEY",
            "context.share.access_key_id",
            "context.share.secret_access_key",
        ],
        uses: &[
            used(
                "the copy of the backups in moi's R2 bucket: written every night, read to restore",
                "r2",
                "moi backup, moi restore",
            ),
            used("the links to this server's description for AI chats", "r2", "moi context share"),
        ],
    },
    Credential {
        title: "The Uptime Kuma login",
        settings: &["monitors.kuma.username", "monitors.kuma.password"],
        uses: &[
            used(
                "making and keeping Uptime Kuma's monitors of your apps, checks and backups",
                "monitors",
                "moi monitors sync",
            ),
            used("where alerts go, the watchdog and the status page in Uptime Kuma", "monitors", "moi monitors test"),
        ],
    },
    Credential {
        title: "The AdGuard Home login",
        settings: &["adguard.username", "adguard.password"],
        uses: &[used(
            "the names of your apps at home (like jellyfin.home), kept as DNS rewrites in AdGuard Home",
            "adguard",
            "moi route",
        )],
    },
    Credential {
        title: "The Beszel login",
        settings: &["beszel.email", "beszel.password"],
        uses: &[used("adding this server and the devbox to Beszel's graphs", "beszel", "moi devbox up")],
    },
    Credential {
        title: "The healthchecks.io ping address",
        settings: &["monitors.healthchecks.ping_url"],
        uses: &[used(
            "the watchdog: Uptime Kuma pings it every minute, and healthchecks.io tells you when the whole server is down",
            "monitors",
            "",
        )],
    },
    Credential {
        title: "The mail service's key",
        settings: &[],
        uses: &[used(
            "sending alerts by email, through Uptime Kuma's email notification",
            "monitors",
            "moi monitors test",
        )],
    },
];

/// The group of `moi init` a setting belongs to: what a secret left out leaves open.
fn group_of_setting(key: &str) -> &'static str {
    match key.split('.').next().unwrap_or_default() {
        "cloudflare" => "domain",
        "backup" | "context" => "r2",
        "adguard" => "adguard",
        "beszel" => "beszel",
        "routes" => "domain",
        _ => "monitors",
    }
}

/// What the Cloudflare token is needed for in this run: the groups it sets up (`plan`), and in a run
/// that names no group, also what is in use and not asked about again (public names in a domain,
/// backups that go to R2).
pub fn scopes(s: &Session<'_>, plan: &[Planned], named: bool) -> Vec<Scope> {
    let Ok((loaded, _, db)) = s.state() else { return Vec::new() };
    let asked = |key: &str| plan.iter().any(|p| p.only.is_none() && p.group.key == key);
    let mut scopes = Vec::new();
    if loaded.config.cloudflare.domain.is_some() && (asked("domain") || !named) {
        scopes.push(Scope::Domain);
    }
    if asked("r2") || (!named && crate::cloudflare::r2::guarded(&loaded.config, &db)) {
        scopes.push(Scope::R2);
    }
    scopes
}

/// How a credential stands.
enum State {
    /// Stored, and tested: good enough.
    Good(String),
    /// Stored, and not tested here: where it is.
    Kept(String),
    /// Not good enough, or not there although something uses it.
    Wanting(String),
    /// Nothing uses it on this server, and this run sets up nothing that would.
    Unused(String),
}

/// The step of passwords and keys: each with its uses and its state, then the Cloudflare token put
/// right for this run, then every secret `moi.toml` refers to that is not stored. Nothing is set up
/// before this step is through.
pub fn section(s: &mut Session<'_>, plan: &[Planned], named: bool, n: usize, of: usize) -> Result<(), Error> {
    if s.flags.json {
        return Ok(());
    }
    let title = "Passwords and keys moi keeps";
    let _ = write!(s.out, "{}", crate::talk::step_header(n, of, title));
    let scopes = scopes(s, plan, named);
    // public names in a domain, or backups at R2: the token is needed whatever this run asks
    let in_use = s.state().is_ok_and(|(loaded, _, db)| {
        loaded.config.cloudflare.domain.is_some() || crate::cloudflare::r2::guarded(&loaded.config, &db)
    }) && !scopes.is_empty();
    let step_of = |key: &str| -> Option<usize> {
        plan.iter().position(|p| p.group.key == key && p.only.is_none()).map(|at| at + n + 1)
    };
    let loaded = s.loaded()?;
    let entries = crate::secret::list(s.host.as_ref(), s.paths).unwrap_or_default();
    let mut token_tested: Option<token::Tested> = None;
    for credential in CREDENTIALS {
        // a run of named groups shows the passwords and keys those groups use, and no others (R)
        if named && !credential.uses.iter().any(|u| plan.iter().any(|p| p.group.key == u.group)) {
            continue;
        }
        let refs: Vec<&crate::secret::Entry> =
            entries.iter().filter(|e| e.used_by.iter().any(|u| credential.settings.contains(&u.as_str()))).collect();
        let missing: Vec<&str> =
            refs.iter().filter(|e| e.state == crate::secret::State::Missing).map(|e| e.name.as_str()).collect();
        let groups: Vec<&str> = credential.uses.iter().map(|u| u.group).collect();
        let asked_in = groups.iter().find_map(|g| step_of(g).map(|at| format!("step {at} ({g})")));
        let state = if credential.settings == ["cloudflare.api_token"] {
            match token::stored(s.host.as_ref(), &loaded) {
                Some(secret) if !scopes.is_empty() => {
                    let name = loaded.config.cloudflare.domain.as_deref();
                    let tested = token::test(s.host, &secret, name, &scopes);
                    let state = match &tested {
                        token::Tested::Good(trial) => {
                            let other = trial.marked();
                            let also = if other.is_empty() {
                                String::new()
                            } else {
                                format!("; it lacks {}, which this run does not need", other.join(", "))
                            };
                            State::Good(format!(
                                "stored, tested just now: it may do all this run needs it for ({}){also}",
                                words(&scopes)
                            ))
                        }
                        token::Tested::Lacks { why, .. } => State::Wanting(format!("stored, tested just now: {why}")),
                        token::Tested::Refused(why) => State::Wanting(format!("stored, and it does not work: {why}")),
                    };
                    token_tested = Some(tested);
                    state
                }
                Some(_) => State::Kept("stored; nothing this run sets up uses it, so it was not tested".to_string()),
                // nothing in use needs it yet: the step that would use it asks, after the owner says yes
                None if !in_use => match asked_in.as_deref() {
                    Some(step) => State::Unused(format!(
                        "not stored: asked for when you say yes to what needs it, from {step} on"
                    )),
                    None => State::Unused("not stored, and nothing on this server uses it yet".to_string()),
                },
                None => State::Wanting(format!("not stored, and what this server uses needs it ({})", words(&scopes))),
            }
        } else if credential.settings.is_empty() {
            State::Unused(format!(
                "never on this server: Uptime Kuma keeps it in its email notification{}; `moi monitors test` sends a test through it",
                asked_in.as_deref().map_or_else(String::new, |step| format!(", which {step} sets up"))
            ))
        } else if refs.is_empty() {
            match &asked_in {
                Some(step) => State::Unused(format!("not stored yet: made or asked for in {step}")),
                None => State::Unused("not used on this server".to_string()),
            }
        } else if !missing.is_empty() {
            State::Wanting(format!(
                "{} refers to {}, which is not stored",
                credential.settings[0],
                missing.join(" and ")
            ))
        } else {
            tested_state(s.host, &loaded.config, credential, asked_in.as_deref())
        };
        let (mark, said) = match &state {
            State::Good(said) => (crate::talk::tick(), said),
            State::Kept(said) => (crate::talk::tick(), said),
            State::Wanting(said) => (crate::talk::bang(), said),
            State::Unused(said) => ("·".to_string(), said),
        };
        s.tell(&crate::talk::bold(credential.title));
        s.tell(&format!("  {mark} {said}"));
        for u in credential.uses {
            let also = if u.also.is_empty() { String::new() } else { format!("; also {}", u.also) };
            s.tell(&format!("  - {} [{}{also}]", u.what, u.group));
        }
    }
    let mut left: Vec<String> = Vec::new();
    let before = s.host.changes().len();
    // the token first, put right for all this run needs at once
    let wanting = !matches!(token_tested, None | Some(token::Tested::Good(_)))
        || (token_tested.is_none() && in_use && token::stored(s.host.as_ref(), &loaded).is_none());
    if wanting {
        let asking = !s.flags.yes && s.answered();
        let got = if asking {
            let why = format!("This run needs the Cloudflare API token for {}", words(&scopes));
            token::request_for(
                s.host,
                s.paths,
                &loaded.config.server.name,
                loaded.config.cloudflare.domain.as_deref(),
                &why,
                &scopes,
            )?
        } else {
            None
        };
        if got.is_none() {
            left.push(format!("the Cloudflare API token: {}", words(&scopes)));
            s.leave_open(format!(
                "the Cloudflare API token does not yet do what {} need{}: {} at a terminal shows how to give it that",
                words(&scopes),
                if scopes.len() == 1 { "s" } else { "" },
                command(&scopes)
            ));
        }
    }
    // then every secret the configuration refers to and that is not stored
    if !s.flags.yes && s.answered() {
        for entry in entries.iter().filter(|e| e.state == crate::secret::State::Missing) {
            let mut groups: Vec<&str> = entry.used_by.iter().map(|k| group_of_setting(k)).collect();
            groups.dedup();
            let what = entry.used_by.join(", ");
            let question = crate::secret::question(
                s.host.as_ref(),
                s.paths,
                &entry.name,
                Some(&what),
                &format!(
                    "nothing is stored, and {} stay open: what uses it cannot work without it.",
                    groups.join(", ")
                ),
            );
            match crate::secret::typed(s.host.as_ref(), &question) {
                Some(value) => {
                    crate::secret::set(s.host.as_ref(), s.paths, &entry.name, &value)?;
                    crate::secret::stored(
                        s.host.as_ref(),
                        s.paths,
                        &entry.name,
                        false,
                        "you typed it when moi init asked",
                    );
                }
                None => left.push(format!("{}: {}", entry.name, groups.join(", "))),
            }
        }
    }
    if !left.is_empty() {
        s.tell(&format!("Left out, and what stays open because of it: {}.", left.join("; ")));
    }
    let stored = s.host.changes().len() > before;
    // a token that is stored is named in moi.toml, so that the file says where it is
    token::kept(s.host.as_ref(), s.paths)?;
    let done = stored.then(|| "what was typed is stored".to_string());
    let _ = write!(s.out, "{}", crate::talk::step_done(title, done.as_deref()));
    Ok(())
}

/// The scopes in words: `domain, r2`.
fn words(scopes: &[Scope]) -> String {
    scopes.iter().filter_map(|s| s.word()).collect::<Vec<_>>().join(", ")
}

/// The command that asks for the token for `scopes`.
fn command(scopes: &[Scope]) -> String {
    match scopes {
        [one] => one.command().to_string(),
        _ => format!("`moi init {}`", words(scopes).replace(", ", " ")),
    }
}

/// A login or address that is stored: tried where moi can without changing anything.
fn tested_state(
    host: &Arc<dyn crate::host::Host>,
    config: &crate::config::Config,
    credential: &Credential,
    asked_in: Option<&str>,
) -> State {
    let later = asked_in.map_or_else(String::new, |step| format!("; {step} asks for a new one"));
    match credential.settings[0] {
        "monitors.kuma.username" => match crate::monitors::connect(host, config) {
            Ok(_) => State::Good("stored, tested just now: Uptime Kuma takes it".to_string()),
            Err(e) => State::Wanting(format!("stored, and Uptime Kuma did not take it: {e}{later}")),
        },
        "monitors.healthchecks.ping_url" => match config.monitors.healthchecks.ping_url.as_ref() {
            Some(url) => match crate::monitors::alerts::try_ping(host, url.expose()) {
                None => State::Good("stored, tested just now: healthchecks.io answers it".to_string()),
                Some(why) => State::Wanting(format!("stored, and healthchecks.io does not answer it: {why}{later}")),
            },
            None => State::Kept("stored".to_string()),
        },
        "adguard.username" => State::Kept(format!(
            "stored; tried when moi signs in to AdGuard Home{}",
            asked_in.map_or_else(String::new, |step| format!(", in {step}"))
        )),
        "beszel.email" => State::Kept(format!(
            "stored; tried when moi signs in to Beszel{}",
            asked_in.map_or_else(String::new, |step| format!(", in {step}"))
        )),
        _ => State::Kept("stored; tried by every night's backup and by `moi context share`".to_string()),
    }
}
