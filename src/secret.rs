//! `moi secret set|list|unset`: putting secrets into `secrets.toml` without editing it, and asking for a
//! missing one at the terminal.
//!
//! Spec: ARCHITECTURE.md § Config (Secrets from the command line). The file is edited as text, so
//! its comments, order and layout stay as the owner wrote them; it is written whole to a temporary file
//! next to it and renamed (`Host::write`), mode 0600, owned by root.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use toml::de::{DeTable, DeValue};

use crate::config::{Paths, Secret};
use crate::error::Error;
use crate::host::Host;

/// How long a prompt waits for an answer.
const ASK_TIMEOUT: Duration = Duration::from_secs(600);

/// Whether `name` can be a secret: what `secret:NAME` accepts (letters, digits, `_`), which is also a
/// bare TOML key.
pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn check_name(name: &str) -> Result<(), Error> {
    if valid_name(name) {
        Ok(())
    } else {
        Err(Error::Usage(format!("`{name}` cannot be a secret name: use letters, digits and _ only")))
    }
}

/// A `secret:NAME` in `moi.toml`, and the setting it is the value of (`monitors.kuma.password`,
/// `checks.services.http[2].api_key`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reference {
    pub name: String,
    pub key: String,
}

/// Every `secret:` reference in `moi.toml`, in file order, whatever section it is in (switched off or
/// not). A missing file has none; one that does not parse is an error.
pub fn references(host: &dyn Host, paths: &Paths) -> Result<Vec<Reference>, Error> {
    let src = match host.read_to_string(&paths.config) {
        Ok(src) => src,
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
        Err(e) => return Err(Error::host(format!("read {}", paths.config.display()), e)),
    };
    let doc = DeTable::parse(&src).map_err(|_| {
        Error::Usage(format!("{} does not parse: `moi config check` says where", paths.config.display()))
    })?;
    let mut found = Vec::new();
    walk_table(doc.get_ref(), "", &mut found);
    found.sort_by_key(|(offset, _)| *offset);
    Ok(found.into_iter().map(|(_, r)| r).collect())
}

fn walk_table(table: &DeTable<'_>, prefix: &str, found: &mut Vec<(usize, Reference)>) {
    for (key, value) in table {
        let path = if prefix.is_empty() { key.get_ref().to_string() } else { format!("{prefix}.{}", key.get_ref()) };
        walk_value(value.get_ref(), value.span().start, &path, found);
    }
}

fn walk_value(value: &DeValue<'_>, offset: usize, path: &str, found: &mut Vec<(usize, Reference)>) {
    match value {
        DeValue::String(s) => {
            if let Some(name) = s.strip_prefix("secret:") {
                found.push((offset, Reference { name: name.to_string(), key: path.to_string() }));
            }
        }
        DeValue::Table(t) => walk_table(t, path, found),
        DeValue::Array(items) => {
            for (i, item) in items.iter().enumerate() {
                walk_value(item.get_ref(), item.span().start, &format!("{path}[{i}]"), found);
            }
        }
        _ => {}
    }
}

/// The names in `secrets.toml` (an empty list when there is no file).
pub fn names(host: &dyn Host, paths: &Paths) -> Result<Vec<String>, Error> {
    let Some(src) = read(host, paths)? else { return Ok(Vec::new()) };
    Ok(parse(&src, paths)?.entries.into_keys().collect())
}

fn read(host: &dyn Host, paths: &Paths) -> Result<Option<String>, Error> {
    match host.read_to_string(&paths.secrets) {
        Ok(src) => Ok(Some(src)),
        Err(e) if e.kind() == ErrorKind::NotFound => Ok(None),
        Err(e) => Err(Error::host(format!("read {}", paths.secrets.display()), e)),
    }
}

/// Where the `[secrets]` table and its entries are in the text of the file.
struct Layout {
    /// Name → the span from the start of the key to the end of the value.
    entries: BTreeMap<String, Range<usize>>,
    /// End of the `[secrets]` header line (after its newline), when there is one.
    header_end: Option<usize>,
}

fn parse(src: &str, paths: &Paths) -> Result<Layout, Error> {
    let not_parsing = || {
        Error::Usage(format!(
            "{} does not parse: fix it first (`moi config check` says where)",
            paths.secrets.display()
        ))
    };
    let doc = DeTable::parse(src).map_err(|_| not_parsing())?;
    let mut entries = BTreeMap::new();
    for (key, value) in doc.get_ref() {
        if key.get_ref().as_ref() != "secrets" {
            continue;
        }
        let DeValue::Table(table) = value.get_ref() else { return Err(not_parsing()) };
        for (k, v) in table {
            entries.insert(k.get_ref().to_string(), k.span().start..v.span().end);
        }
    }
    let mut header_end = None;
    let mut offset = 0;
    for line in src.split_inclusive('\n') {
        let bare = line.split('#').next().unwrap_or_default().trim();
        if bare.replace(' ', "") == "[secrets]" {
            header_end = Some(offset + line.len());
            break;
        }
        offset += line.len();
    }
    // entries without a header (`secrets.x = …` or an inline table) are edited where they are; a new
    // one could only be placed by guessing
    Ok(Layout { entries, header_end })
}

/// `"…"`, a TOML basic string.
pub(crate) fn quote(value: &str) -> String {
    let mut out = String::with_capacity(value.len() + 2);
    out.push('"');
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\t' => out.push_str("\\t"),
            '\r' => out.push_str("\\r"),
            c if c.is_control() => out.push_str(&format!("\\u{:04X}", u32::from(c))),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn line_start(src: &str, at: usize) -> usize {
    src[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(src: &str, at: usize) -> usize {
    src[at..].find('\n').map_or(src.len(), |i| at + i + 1)
}

/// The file with `name` set to `value`: the entry replaced where it is, else appended to `[secrets]`.
fn with_value(src: &str, layout: &Layout, name: &str, value: &str) -> Result<String, Error> {
    let entry = format!("{name} = {}", quote(value));
    if let Some(span) = layout.entries.get(name) {
        return Ok(format!("{}{entry}{}", &src[..span.start], &src[span.end..]));
    }
    let last_entry = layout.entries.values().map(|s| line_end(src, s.end)).max();
    let Some(at) = last_entry.max(layout.header_end) else {
        if !layout.entries.is_empty() {
            return Err(Error::Usage(
                "secrets.toml keeps its secrets without a [secrets] header: add this one by hand".to_string(),
            ));
        }
        let gap = match src {
            "" => "",
            s if s.ends_with("\n\n") => "",
            s if s.ends_with('\n') => "\n",
            _ => "\n\n",
        };
        return Ok(format!("{src}{gap}[secrets]\n{entry}\n"));
    };
    let newline = if at > 0 && !src[..at].ends_with('\n') { "\n" } else { "" };
    Ok(format!("{}{newline}{entry}\n{}", &src[..at], &src[at..]))
}

fn write(host: &dyn Host, paths: &Paths, text: &str) -> Result<(), Error> {
    let path = &paths.secrets;
    if let Some(dir) = path.parent()
        && !host.exists(dir)
    {
        host.create_dir_all(dir, 0o755).map_err(|e| Error::host(format!("create {}", dir.display()), e))?;
    }
    host.write(path, text.as_bytes(), 0o600).map_err(|e| Error::host(format!("write {}", path.display()), e))?;
    host.set_owner(path, 0, 0).map_err(|e| Error::host(format!("chown {}", path.display()), e))?;
    Ok(())
}

/// Store a secret: replace it if it is there, add it otherwise.
pub fn set(host: &dyn Host, paths: &Paths, name: &str, value: &str) -> Result<(), Error> {
    check_name(name)?;
    if value.is_empty() {
        return Err(Error::Usage(format!("the value of {name} is empty: nothing set")));
    }
    let src = read(host, paths)?.unwrap_or_default();
    let layout = parse(&src, paths)?;
    let text = with_value(&src, &layout, name, value)?;
    write(host, paths, &text)
}

/// Remove a secret. `false` when it was not there.
pub fn unset(host: &dyn Host, paths: &Paths, name: &str) -> Result<bool, Error> {
    check_name(name)?;
    let Some(src) = read(host, paths)? else { return Ok(false) };
    let layout = parse(&src, paths)?;
    let Some(span) = layout.entries.get(name) else { return Ok(false) };
    let (start, end) = (line_start(&src, span.start), line_end(&src, span.end));
    let text = format!("{}{}", &src[..start], &src[end..]);
    write(host, paths, &text)?;
    Ok(true)
}

/// Where a secret's value is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum State {
    /// In `secrets.toml`.
    Set,
    /// Only in `MOI_SECRET_<NAME>`.
    Environment,
    /// Referenced and nowhere.
    Missing,
}

/// One line of `moi secret list`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Entry {
    pub name: String,
    pub state: State,
    /// The settings that refer to it.
    pub used_by: Vec<String>,
}

/// Every secret in the file and every reference in the config, sorted by name. Never a value.
pub fn list(host: &dyn Host, paths: &Paths) -> Result<Vec<Entry>, Error> {
    let mut entries: BTreeMap<String, Entry> = BTreeMap::new();
    for name in names(host, paths)? {
        entries.insert(name.clone(), Entry { name, state: State::Set, used_by: Vec::new() });
    }
    for r in references(host, paths)? {
        let entry = entries.entry(r.name.clone()).or_insert_with(|| {
            let env = host.env(&env_name(&r.name)).is_some();
            Entry {
                name: r.name.clone(),
                state: if env { State::Environment } else { State::Missing },
                used_by: vec![],
            }
        });
        entry.used_by.push(r.key);
    }
    Ok(entries.into_values().collect())
}

pub fn env_name(name: &str) -> String {
    format!("MOI_SECRET_{}", name.to_ascii_uppercase())
}

/// `moi secret list` for people.
pub fn render(entries: &[Entry]) -> String {
    let width = entries.iter().map(|e| e.name.len()).max().unwrap_or(0);
    let mut out = String::new();
    for e in entries {
        let used = e.used_by.join(", ");
        let what = match (e.state, e.used_by.is_empty()) {
            (State::Set, true) => "unused".to_string(),
            (State::Set, false) => format!("used by {used}"),
            (State::Environment, _) => format!("from {}, used by {used}", env_name(&e.name)),
            (State::Missing, _) => format!("missing: used by {used} — moi secret set {}", e.name),
        };
        out.push_str(&format!("{:width$}  {what}\n", e.name));
    }
    out
}

/// Whether a stored secret is the Kuma login, and if so whether it works: `Kuma login ok` or why not.
/// `None` when the secret has nothing to do with Kuma.
pub fn try_kuma_login(host: &Arc<dyn Host>, paths: &Paths, name: &str) -> Result<Option<String>, Error> {
    let is_login = references(host.as_ref(), paths)?
        .iter()
        .any(|r| r.name == name && matches!(r.key.as_str(), "monitors.kuma.username" | "monitors.kuma.password"));
    if !is_login {
        return Ok(None);
    }
    let loaded = match crate::config::load(host.as_ref(), paths) {
        Ok(loaded) => loaded,
        Err(_) => {
            return Ok(Some("Kuma login not tried: the configuration does not load yet (`moi config check`)".into()));
        }
    };
    let said = match crate::monitors::connect(host, &loaded.config) {
        Ok(_) => "Kuma login ok".to_string(),
        Err(e) => format!("Kuma login failed: {}", loaded.masker.mask(&e.to_string())),
    };
    Ok(Some(said))
}

/// Where to get a secret and what it must be allowed to do, for the setting that uses it (`key`, as
/// `moi secret list` names it): said with every question for it. A new secret setting gets a line
/// here, and a change in what a token needs changes its line (tests/secret.rs holds every setting to one).
pub fn howto(key: &str) -> Option<String> {
    const R2_KEYS: &str = "Cloudflare dashboard → R2 Object Storage → Manage API tokens (API → Manage API tokens) → Create API token, with Permissions: Object Read & Write, Specify bucket(s): only the bucket this is for. It shows the Access Key ID and the Secret Access Key once.";
    let text = match key {
        "cloudflare.api_token" => crate::cloudflare::token::howto("this server").trim_end().to_string(),
        "monitors.healthchecks.ping_url" => {
            "healthchecks.io → your project's dashboard → the check for this server → its ping address (https://hc-ping.com/…). Uptime Kuma asks it every minute; whoever knows it can keep the watchdog quiet, so it is kept as a secret.".to_string()
        }
        "beszel.password" => {
            "The password of your login on Beszel's web page (the address is `email` under [beszel]). For a hub moi installed, moi made it and showed it once; for one that was there, it is your own. moi signs in unattended, so the login must not need a one-time code.".to_string()
        }
        "monitors.kuma.username" | "monitors.kuma.password" => {
            "The login you sign in to Uptime Kuma's web page with. moi signs in unattended, so the user must not have two-factor sign-in.".to_string()
        }
        "backup.offsite.repository" => {
            "The restic repository's URL. For Cloudflare R2: s3:https://<account ID>.r2.cloudflarestorage.com/<bucket> (Cloudflare dashboard → R2 Object Storage → the bucket → Settings → S3 API).".to_string()
        }
        "backup.offsite.password" => {
            "The restic repository's password, chosen when the repository was made (`restic init`). It is on your recovery card (`moi recovery-card`); without it no backup can be read.".to_string()
        }
        "backup.offsite.env.AWS_ACCESS_KEY_ID" | "backup.offsite.env.AWS_SECRET_ACCESS_KEY" => {
            format!("The repository's access keys. For Cloudflare R2: {R2_KEYS}")
        }
        "backup.offsite.r2_guard.account_id" => {
            "Your Cloudflare account ID: Cloudflare dashboard → Account Home → the account's ⋯ menu → Copy account ID (it is also the part after dash.cloudflare.com/ in the address).".to_string()
        }
        "backup.offsite.r2_guard.api_token" => {
            "Cloudflare dashboard: My Profile → API Tokens → Create Token → Custom token, with\n  Account → Account Analytics → Read (moi reads R2's usage to stay inside the free tier)".to_string()
        }
        "context.share.endpoint" => {
            "The bucket's S3 address. For Cloudflare R2: https://<account ID>.r2.cloudflarestorage.com (Cloudflare dashboard → R2 Object Storage → the bucket → Settings → S3 API).".to_string()
        }
        "context.share.access_key_id" | "context.share.secret_access_key" => {
            format!("Keys for the bucket CONTEXT.md is shared from. {R2_KEYS}")
        }
        _ => return None,
    };
    Some(text)
}

/// The question for a secret: where to get it (when known), then the line typed on.
pub fn question(host: &dyn Host, paths: &Paths, name: &str, line: &str) -> String {
    let mut keys: Vec<String> = references(host, paths)
        .map(|refs| refs.into_iter().filter(|r| r.name == name).map(|r| r.key).collect())
        .unwrap_or_default();
    if keys.is_empty() && name == crate::cloudflare::token::SECRET {
        keys.push("cloudflare.api_token".to_string());
    }
    let mut said: Vec<String> = Vec::new();
    for text in keys.iter().filter_map(|k| howto(k)) {
        if !said.contains(&text) {
            said.push(text);
        }
    }
    if said.is_empty() { line.to_string() } else { format!("{}\n{line}", said.join("\n")) }
}

/// How often the same secret is asked for when what was typed does not work.
pub const TRIES: usize = 3;

/// One question without echo. `None` when there is no terminal, nobody answers or nothing is typed.
pub fn ask(host: &dyn Host, prompt: &str) -> Option<String> {
    host.ask_secret(prompt, ASK_TIMEOUT).ok().flatten().map(|a| a.trim().to_string()).filter(|a| !a.is_empty())
}

/// Ask for a secret that may be left out, until `refused` finds nothing wrong with it (it gives the
/// reason, said with the next question), and store it under `name`. `None`: nothing stored.
pub fn ask_until_it_works(
    host: &dyn Host,
    paths: &Paths,
    name: &str,
    question: &str,
    refused: &dyn Fn(&Secret) -> Option<String>,
) -> Result<Option<Secret>, Error> {
    let mut prompt = question.to_string();
    for _ in 0..TRIES {
        let Some(value) = ask(host, &prompt) else { return Ok(None) };
        let secret = Secret::new(value);
        let Some(why) = refused(&secret) else {
            set(host, paths, name, secret.expose())?;
            return Ok(Some(secret));
        };
        prompt = format!("That one does not work: {why}.\n{}", question.lines().last().unwrap_or_default());
    }
    Ok(None)
}

/// The name of the secret a setting refers to (`cloudflare.api_token`), else `usual`.
pub fn name_for(host: &dyn Host, paths: &Paths, key: &str, usual: &str) -> String {
    references(host, paths)
        .ok()
        .and_then(|refs| refs.into_iter().find(|r| r.key == key))
        .map_or_else(|| usual.to_string(), |r| r.name)
}

/// Ask for a secret at the terminal, without echo, and store it. `None` when there is no terminal
/// (the caller goes on as it would without the secret); asked and not answered, an error: the command
/// asks again when it is run again.
pub fn ask_and_store(host: &dyn Host, paths: &Paths, name: &str, what: &str) -> Result<Option<Secret>, Error> {
    let prompt = question(host, paths, name, &format!("{name} ({what}; not shown as you type): "));
    let answer = match host.ask_secret(&prompt, ASK_TIMEOUT) {
        Ok(answer) => answer.filter(|a| !a.is_empty()),
        Err(e) if e.kind() == ErrorKind::NotConnected => return Ok(None),
        Err(e) => return Err(Error::host("ask at the terminal", e)),
    };
    let Some(value) = answer else {
        return Err(Error::Usage(format!("{name} is needed ({what}): run this again and type it when asked")));
    };
    set(host, paths, name, &value)?;
    Ok(Some(Secret::new(value)))
}

/// Before a command that needs its configuration: ask for every secret `moi.toml` refers to that is
/// defined nowhere, and store it. Nothing is asked when nothing is missing or there is no terminal.
pub fn ask_for_missing(host: &dyn Host, paths: &Paths) -> Result<(), Error> {
    let Ok(listed) = list(host, paths) else { return Ok(()) };
    for entry in listed.iter().filter(|e| e.state == State::Missing) {
        if ask_and_store(host, paths, &entry.name, &entry.used_by.join(", "))?.is_none() {
            break;
        }
    }
    Ok(())
}

/// Log in to Kuma for a command somebody runs. Without a login in the configuration, or with one that
/// Kuma refuses, the login is asked for (`may_ask`), tried, and kept: the password in `secrets.toml`, the
/// username and the reference to the password in `[monitors.kuma]`. The configuration is read again
/// here, because an earlier question of the same command may have just written it.
pub fn kuma_login(
    host: &Arc<dyn Host>,
    config: &crate::config::Config,
    paths: &Paths,
    may_ask: bool,
) -> Result<crate::monitors::kuma::Kuma, Error> {
    use crate::monitors::{self, kuma::Kuma};
    let now = crate::config::load(host.as_ref(), paths).ok();
    let settings = now.as_ref().map_or(&config.monitors.kuma, |l| &l.config.monitors.kuma);
    let connected = match &now {
        Some(loaded) => monitors::connect(host, &loaded.config),
        None => monitors::connect(host, config),
    };
    let effective = now.as_ref().map_or(config, |l| &l.config);
    let (Some(url), true, true) = (monitors::url(host, effective), settings.enabled, may_ask) else {
        return connected;
    };
    let url = &url;
    let has_login = settings.username.is_some() && settings.password.is_some();
    let error = match connected {
        Ok(kuma) => return Ok(kuma),
        // not reached at all: another login would not help
        Err(error) if Kuma::connect(host, url).is_err() => return Err(error),
        Err(error) => error,
    };
    let mut said = if has_login {
        format!("Uptime Kuma refuses the login moi has ({error}).\n")
    } else {
        "Changing monitors needs an Uptime Kuma login. It is asked for once and kept: the username in moi.toml, the password in secrets.toml.\n".to_string()
    };
    said.push_str("It is the login you sign in to Uptime Kuma's web page with (a user without two-factor sign-in: moi signs in unattended).\n");
    for _ in 0..TRIES {
        let username = host
            .ask(&format!("{said}Uptime Kuma username (Enter to skip): "), ASK_TIMEOUT)
            .ok()
            .flatten()
            .map(|u| u.trim().to_string())
            .filter(|u| !u.is_empty());
        let Some(username) = username else { return Err(error) };
        let Some(password) = ask(host.as_ref(), "Uptime Kuma password (not shown as you type): ") else {
            return Err(error);
        };
        let mut kuma = Kuma::connect(host, url).map_err(Error::Monitors)?;
        match kuma.login(&username, &password) {
            Ok(()) => {
                keep_kuma_login(host.as_ref(), paths, &username, &password)?;
                return Ok(kuma);
            }
            Err(why) => said = format!("That one does not work: {why}.\n"),
        }
    }
    Err(error)
}

pub(crate) fn keep_kuma_login(host: &dyn Host, paths: &Paths, username: &str, password: &str) -> Result<(), Error> {
    let refs = references(host, paths)?;
    let name_of = |key: &str| refs.iter().find(|r| r.key == key).map(|r| r.name.as_str());
    let kept_password = name_of("monitors.kuma.password");
    let password_name = kept_password.unwrap_or("kuma_password");
    set(host, paths, password_name, password)?;
    // the username belongs in moi.toml; one the owner refers to as a secret stays where it is
    let (username_line, kept_username) = match name_of("monitors.kuma.username") {
        Some(name) => {
            set(host, paths, name, username)?;
            (format!("username = \"secret:{name}\""), true)
        }
        None => {
            let there = crate::config::load(host, paths).ok().and_then(|l| l.config.monitors.kuma.username);
            (format!("username = {}", quote(username)), there.as_deref() == Some(username))
        }
    };
    if kept_username && kept_password.is_some() {
        return Ok(());
    }
    let lines = [username_line, format!("password = \"secret:{password_name}\"")];
    let by_hand = || {
        Error::Usage(format!(
            "the login works and its password is in {}, but moi cannot find where to write the rest: add to [monitors.kuma] in {}\n  {}",
            paths.secrets.display(),
            paths.config.display(),
            lines.join("\n  ")
        ))
    };
    let before =
        host.read_to_string(&paths.config).map_err(|e| Error::host(format!("read {}", paths.config.display()), e))?;
    let after = with_kuma_login(&before, &lines).ok_or_else(by_hand)?;
    let mode = host.metadata(&paths.config).map_or(0o644, |m| m.mode & 0o777);
    let write = |text: &str| {
        host.write(&paths.config, text.as_bytes(), mode)
            .map_err(|e| Error::host(format!("write {}", paths.config.display()), e))
    };
    write(&after)?;
    // what is written must still be a configuration moi accepts
    if crate::config::load(host, paths).is_err() {
        write(&before)?;
        return Err(by_hand());
    }
    Ok(())
}

/// `moi.toml` with the login's lines under `[monitors.kuma]`, in place of what is there (the
/// commented ones `moi init` writes, or one that says something else). `None` without that header.
pub fn with_kuma_login(text: &str, login: &[String]) -> Option<String> {
    let header = |l: &str| l.split('#').next().unwrap_or_default().trim().replace(' ', "");
    let lines: Vec<&str> = text.lines().collect();
    let table = lines.iter().position(|l| header(l) == "[monitors.kuma]")?;
    let end = lines
        .iter()
        .skip(table + 1)
        .position(|l| l.trim_start().starts_with('['))
        .map_or(lines.len(), |n| table + 1 + n);
    let is_login = |line: &str| {
        let bare = line.trim_start().trim_start_matches('#').trim_start();
        ["username", "password"]
            .iter()
            .any(|key| bare.strip_prefix(key).is_some_and(|rest| rest.trim_start().starts_with('=')))
    };
    let mut out: Vec<String> = lines[..=table].iter().map(ToString::to_string).collect();
    out.extend(login.iter().cloned());
    out.extend(lines[table + 1..end].iter().filter(|l| !is_login(l)).map(ToString::to_string));
    out.extend(lines[end..].iter().map(ToString::to_string));
    Some(out.join("\n") + "\n")
}

/// Validate a name and say whether the config knows it, for `set`'s answer.
pub fn referenced(host: &dyn Host, paths: &Paths, name: &str) -> bool {
    references(host, paths).is_ok_and(|refs| refs.iter().any(|r| r.name == name))
}

/// Read a value for `moi secret set`: from a file (one trailing newline trimmed), from one line of
/// stdin, or asked for without echo.
pub fn read_value(
    host: &dyn Host,
    paths: &Paths,
    name: &str,
    stdin: bool,
    from_file: Option<&Path>,
) -> Result<String, Error> {
    if let Some(file) = from_file {
        let text = host.read_to_string(file).map_err(|e| Error::host(format!("read {}", file.display()), e))?;
        let text = text.strip_suffix('\n').unwrap_or(&text);
        return Ok(text.strip_suffix('\r').unwrap_or(text).to_string());
    }
    if stdin {
        return Ok(host.stdin_line().map_err(|e| Error::host("read standard input", e))?.unwrap_or_default());
    }
    let no_terminal = || {
        Error::Usage(format!(
            "no terminal to ask for {name} on: pipe the value with `moi secret set {name} --stdin`, or use --from-file"
        ))
    };
    match host.ask_secret(&question(host, paths, name, &format!("{name} (not shown as you type): ")), ASK_TIMEOUT) {
        Ok(Some(value)) => Ok(value),
        Ok(None) => Err(Error::Usage(format!("nothing was typed: {name} is unchanged"))),
        Err(e) if e.kind() == ErrorKind::NotConnected => Err(no_terminal()),
        Err(e) => Err(Error::host("ask at the terminal", e)),
    }
}
