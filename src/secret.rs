//! `moi secret set|list|unset`: putting secrets into `secrets.toml` without editing it, and asking for a
//! missing one at the terminal.
//!
//! Spec: ARCHITECTURE.md § Config (Secrets from the command line). The file is edited as text, so
//! its comments, order and layout stay as the user wrote them; it is written whole to a temporary file
//! next to it and renamed (`Host::write`), mode 0600, owned by root.

use std::collections::BTreeMap;
use std::io::ErrorKind;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use serde::Serialize;
use toml::de::{DeTable, DeValue};

use crate::config::{Paths, Secret};
use crate::error::Error;
use crate::host::Host;
use crate::talk::{Change, Place, Question};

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
    // no entry and no header: the file is new or holds only comments
    let Some(at) = last_entry.max(layout.header_end) else {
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

/// Store a secret, the one way moi writes one: the value there before, read first, is kept in moi's
/// archive (a file only root reads, as [`kept_file`] names it), and the change is said and kept with
/// `why`: "the old value (not shown) → the value typed (not shown)", undone by
/// `moi secret set NAME --from-file <that file>`; where there was none, "none", undone by
/// `moi secret unset NAME`. `false`: it had that value already, and nothing changed.
///
/// # Errors
/// A name that cannot be a secret's, an empty value, or a file that cannot be read or written.
pub fn set(host: &dyn Host, paths: &Paths, name: &str, value: &str, why: &str) -> Result<bool, Error> {
    check_name(name)?;
    if value.is_empty() {
        return Err(Error::Usage(format!("the value of {name} is empty: nothing set")));
    }
    let old = value_of(host, paths, name)?;
    if old.as_deref() == Some(value) {
        return Ok(false);
    }
    let kept = match &old {
        Some(old) => Some(keep(host, &kept_file(host, &crate::undo::archive(host, paths), name), old)?),
        None => None,
    };
    put(host, paths, name, value)?;
    let change = Change::new(Place::Server, format!("secret {name} in {}", paths.secrets.display()), why)
        .after("the value typed (not shown)");
    let change = match kept {
        Some(file) => change
            .before("the old value (not shown)")
            .copy(file.display().to_string())
            .undo(format!("`moi secret set {name} --from-file {}`", file.display())),
        None => change.before("none: the file had none").undo(format!("`moi secret unset {name}`")),
    };
    crate::talk::changed(host, change);
    Ok(true)
}

/// Remove a secret, the one way moi removes one: its value is kept in moi's archive first, as [`set`]
/// keeps a value it replaces, and the change is said and kept with `why`, undone by
/// `moi secret set NAME --from-file <that file>`. `None` when it was not there.
///
/// # Errors
/// As [`retire`].
pub fn unset(host: &dyn Host, paths: &Paths, name: &str, why: &str) -> Result<Option<std::path::PathBuf>, Error> {
    check_name(name)?;
    if !has(host, paths, name) {
        return Ok(None);
    }
    let file = retire(host, paths, &crate::undo::archive(host, paths), name)?;
    crate::talk::changed(
        host,
        Change::new(Place::Server, format!("secret {name} in {}", paths.secrets.display()), why)
            .before("a value (not shown)")
            .after("gone")
            .copy(file.display().to_string())
            .undo(format!("`moi secret set {name} --from-file {}`", file.display())),
    );
    Ok(Some(file))
}

/// The value of `name` in `secrets.toml`, read; `None` when it has none.
fn value_of(host: &dyn Host, paths: &Paths, name: &str) -> Result<Option<String>, Error> {
    let Some(src) = read(host, paths)? else { return Ok(None) };
    let layout = parse(&src, paths)?;
    let Some(span) = layout.entries.get(name) else { return Ok(None) };
    toml::from_str::<toml::Table>(&src[span.clone()])
        .ok()
        .and_then(|table| table.get(name).and_then(|v| v.as_str().map(str::to_string)))
        .map(Some)
        .ok_or_else(|| Error::Usage(format!("the value of {name} could not be read: it stays as it is")))
}

/// Keep `value` in `file`, which only root reads.
fn keep(host: &dyn Host, file: &Path, value: &str) -> Result<std::path::PathBuf, Error> {
    let dir = file.parent().unwrap_or(file);
    host.create_dir_all(dir, 0o700).map_err(|e| Error::host(format!("create {}", dir.display()), e))?;
    host.write(file, format!("{value}\n").as_bytes(), 0o600)
        .and_then(|()| host.set_mode(file, 0o600))
        .map_err(|e| Error::host(format!("write {}", file.display()), e))?;
    Ok(file.to_path_buf())
}

/// Write the value of `name` into `secrets.toml`, replacing it or adding it, keeping its comments.
fn put(host: &dyn Host, paths: &Paths, name: &str, value: &str) -> Result<(), Error> {
    let src = read(host, paths)?.unwrap_or_default();
    let layout = parse(&src, paths)?;
    let text = with_value(&src, &layout, name, value)?;
    write(host, paths, &text)
}

/// Take `name` out of `secrets.toml`. `false` when it was not there.
fn take(host: &dyn Host, paths: &Paths, name: &str) -> Result<bool, Error> {
    let Some(src) = read(host, paths)? else { return Ok(false) };
    let layout = parse(&src, paths)?;
    let Some(span) = layout.entries.get(name) else { return Ok(false) };
    let (start, end) = (line_start(&src, span.start), line_end(&src, span.end));
    let text = format!("{}{}", &src[..start], &src[end..]);
    write(host, paths, &text)?;
    Ok(true)
}

/// Take a secret out of `secrets.toml`, its value kept first in a file of moi's archive that only root
/// reads (`<archive>/secrets/<name>-<time>`), which `moi secret set <name> --from-file` reads back.
/// Returns that file.
pub fn retire(host: &dyn Host, paths: &Paths, archive: &Path, name: &str) -> Result<std::path::PathBuf, Error> {
    retire_to(host, paths, &kept_file(host, archive, name), name)
}

/// The file in `archive` that [`retire`] keeps the value of `name` in, named now (so the question
/// before it can say the whole command that puts it back).
pub fn kept_file(host: &dyn Host, archive: &Path, name: &str) -> std::path::PathBuf {
    let stamp = crate::host::format_rfc3339(host.now()).replace(':', "");
    archive.join("secrets").join(format!("{name}-{stamp}"))
}

/// [`retire`], keeping the value in `file`.
///
/// # Errors
/// As [`retire`].
pub fn retire_to(host: &dyn Host, paths: &Paths, file: &Path, name: &str) -> Result<std::path::PathBuf, Error> {
    check_name(name)?;
    let src = read(host, paths)?.unwrap_or_default();
    let layout = parse(&src, paths)?;
    let Some(span) = layout.entries.get(name) else {
        return Err(Error::Usage(format!("{name} is not in {}: nothing to remove", paths.secrets.display())));
    };
    let _ = span;
    let value = value_of(host, paths, name)?
        .ok_or_else(|| Error::Usage(format!("the value of {name} could not be read: it stays as it is")))?;
    keep(host, file, &value)?;
    take(host, paths, name)?;
    Ok(file.to_path_buf())
}

/// The secrets the user kept when asked whether to remove them (`moi doctor`).
const UNUSED_KEPT: &str = "secrets.unused.kept";

/// The secrets the daily cleanup removed: one the user set again is theirs, and stays.
const UNUSED_REMOVED: &str = "secrets.unused.removed";

/// The daily cleanup: each secret nothing in the configuration uses has its value kept in the
/// archive, in a file only root reads, and is removed from `secrets.toml`, a change whose undo puts
/// it back. One the user said no about before (`secrets.unused.kept`), or set again after moi
/// removed it, stays. Returns how many went, and what could not be removed.
pub fn remove_unused(
    host: &dyn Host,
    paths: &Paths,
    archive: &Path,
    db: &crate::state::db::Db,
) -> (usize, Vec<String>) {
    let Ok(entries) = list(host, paths) else { return (0, Vec::new()) };
    let lines = |key: &str| -> Vec<String> {
        db.setting(key).map(|s| s.lines().map(str::to_string).collect()).unwrap_or_default()
    };
    let kept = lines(UNUSED_KEPT);
    let mut before = lines(UNUSED_REMOVED);
    let (mut removed, mut failed) = (0, Vec::new());
    for entry in entries.iter().filter(|e| e.state == State::Set && e.used_by.is_empty()) {
        let name = &entry.name;
        if kept.contains(name) || before.contains(name) {
            continue;
        }
        let file = kept_file(host, archive, name);
        match retire_to(host, paths, &file, name) {
            Ok(file) => {
                removed += 1;
                before.push(name.clone());
                crate::talk::changed(
                    host,
                    Change::new(
                        Place::Server,
                        format!("the secret {name} in {}", paths.secrets.display()),
                        "the daily cleanup: nothing in moi's configuration uses it",
                    )
                    .before("stored, unused")
                    .after(format!("removed; its value kept in {} (root only)", file.display()))
                    .copy(file.display().to_string())
                    .undo(format!("`moi secret set {name} --from-file {}`", file.display())),
                );
            }
            Err(e) => failed.push(format!("the secret {name}: {e}")),
        }
    }
    db.set_setting(UNUSED_REMOVED, &before.join("\n"));
    (removed, failed)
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

/// Try a new value for the settings `keys` before it is kept: with the service itself, where moi can ask
/// it. `Ok` where nothing can be asked.
///
/// # Errors
/// What the service said.
pub fn trial(
    host: &Arc<dyn Host>,
    loaded: &crate::config::Loaded,
    db: &crate::state::db::Db,
    keys: &[String],
    value: &str,
) -> Result<(), String> {
    let mut tried = loaded.clone();
    let new = || Some(crate::config::Secret::new(value.to_string()));
    for key in keys {
        match key.as_str() {
            "cloudflare.api_token" => {
                let token = crate::config::Secret::new(value.to_string());
                let scopes = [crate::cloudflare::token::Scope::All];
                match crate::cloudflare::token::test(host, &token, None, &scopes) {
                    crate::cloudflare::token::Tested::Good(_) => {}
                    crate::cloudflare::token::Tested::Lacks { why, .. } => return Err(why),
                    crate::cloudflare::token::Tested::Refused(why) => return Err(why),
                }
            }
            "beszel.password" => {
                tried.config.beszel.password = new();
                crate::beszel::open(host, &tried.config).map_err(|e| e.to_string())?;
            }
            "monitors.kuma.password" => {
                tried.config.monitors.kuma.password = new();
                crate::monitors::connect(host, &tried.config).map_err(|e| e.to_string())?;
            }
            "adguard.password" => {
                tried.config.adguard.password = new();
                let state = crate::state::StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
                let docker = crate::docker::Docker::new(Arc::clone(host));
                let cx = crate::routes::Cx { host, loaded: &tried, state: &state, db };
                crate::house::session(&cx, &docker)?;
            }
            _ => {}
        }
    }
    Ok(())
}

/// A secret was replaced: what the daemon's last looks said of the old one is looked at anew.
pub fn looked_again(
    host: &Arc<dyn Host>,
    loaded: &crate::config::Loaded,
    db: &crate::state::db::Db,
    keys: &[String],
) {
    let Ok(loaded) = crate::config::load(host.as_ref(), &loaded.paths) else { return };
    if keys.iter().any(|k| k.starts_with("beszel.")) {
        crate::beszel::keep(host, &loaded.config, db);
    }
    if keys.iter().any(|k| k.starts_with("cloudflare.")) {
        crate::cloudflare::keep(host, &loaded, db, false);
    }
}

/// Where to get a secret and what it must be allowed to do, for the setting that uses it (`key`, as
/// `moi secret list` names it): said with every question for it. A new secret setting gets a line
/// here, and a change in what a token needs changes its line (tests/secret.rs holds every setting to one).
pub fn howto(key: &str) -> Option<String> {
    let r2_keys = crate::cloudflare::r2::key_steps("the bucket this is for");
    let r2_keys = r2_keys.trim_end();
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
            "The restic repository's URL. For Cloudflare R2: s3:https:// followed by your account ID, .r2.cloudflarestorage.com/ and the bucket's name (Cloudflare dashboard → Storage & databases → R2 → the bucket → Settings → S3 API).".to_string()
        }
        "backup.offsite.password" => {
            "The restic repository's password, chosen when the repository was made (`restic init`). It is on your recovery card (`moi recovery-card`); without it no backup can be read.".to_string()
        }
        "backup.offsite.env.AWS_ACCESS_KEY_ID" | "backup.offsite.env.AWS_SECRET_ACCESS_KEY" => {
            format!("The repository's access keys. For Cloudflare R2: {r2_keys}")
        }
        "context.share.endpoint" => {
            "The bucket's S3 address. For Cloudflare R2: https:// followed by your account ID and .r2.cloudflarestorage.com (Cloudflare dashboard → Storage & databases → R2 → the bucket → Settings → S3 API).".to_string()
        }
        "context.share.access_key_id" | "context.share.secret_access_key" => {
            format!("Keys for the bucket CONTEXT.md is shared from. {r2_keys}")
        }
        _ => return None,
    };
    Some(text)
}

/// Where to get the secret `name` and what it must be allowed to do, for every setting that uses it;
/// empty when no setting says.
fn where_from(host: &dyn Host, paths: &Paths, name: &str) -> String {
    let mut keys: Vec<String> = references(host, paths)
        .map(|refs| refs.into_iter().filter(|r| r.name == name).map(|r| r.key).collect())
        .unwrap_or_default();
    // the secrets a command asks for before its setting is written
    let first = [(crate::cloudflare::token::SECRET, "cloudflare.api_token")];
    if let Some((_, key)) = first.iter().find(|(secret, _)| keys.is_empty() && *secret == name) {
        keys.push((*key).to_string());
    }
    let mut said: Vec<String> = Vec::new();
    for text in keys.iter().filter_map(|k| howto(k)) {
        if !said.contains(&text) {
            said.push(text);
        }
    }
    said.join("\n")
}

/// The question for the secret `name` (ARCHITECTURE.md § How moi talks): what it is for (`what`, the
/// settings that use it), whether `secrets.toml` has a value now, what typing one does, and where the
/// value comes from, above the line it is typed on. `no` says what Enter alone does.
pub fn question(host: &dyn Host, paths: &Paths, name: &str, what: Option<&str>, no: &str) -> Question {
    let file = paths.secrets.display();
    let there = names(host, paths).unwrap_or_default().iter().any(|n| n == name);
    let used = match what {
        Some(what) => format!(" (for {what})"),
        None => {
            let refs: Vec<String> = references(host, paths)
                .map(|refs| refs.into_iter().filter(|r| r.name == name).map(|r| r.key).collect())
                .unwrap_or_default();
            if refs.is_empty() { String::new() } else { format!(" (for {})", refs.join(", ")) }
        }
    };
    let from = where_from(host, paths, name);
    let prompt = if from.is_empty() { name.to_string() } else { format!("{from}\n{name}") };
    let now = if there {
        format!("{file} has a value for {name}; what is typed takes its place.")
    } else {
        format!("{file} has no value for {name} yet.")
    };
    let undo = if there {
        format!(
            "`moi secret set {name} --from-file {}/secrets/{name}-<time>` puts the value before back: moi keeps it there, and `moi log {name}` names the file",
            crate::undo::archive(host, paths).display()
        )
    } else {
        format!("`moi secret unset {name}` takes it out again")
    };
    Question::secret(format!("The secret {name}{used}"), prompt, no)
        .now(now)
        .yes(format!("moi keeps it as {name} in {file}, which only root can read."))
        .undo(undo)
}

/// Whether `secrets.toml` has a value for `name`.
fn has(host: &dyn Host, paths: &Paths, name: &str) -> bool {
    names(host, paths).unwrap_or_default().iter().any(|n| n == name)
}

/// How often the same secret is asked for when what was typed does not work.
pub const TRIES: usize = 3;

/// One secret asked for (`question` is a [`Question::secret`]): what was typed, trimmed. `None`
/// when there is no terminal, nobody answers or nothing is typed.
pub fn typed(host: &dyn Host, question: &Question) -> Option<String> {
    crate::talk::ask_line(host, question).filter(|a| !a.is_empty())
}

/// Ask for a secret that may be left out, until `refused` finds nothing wrong with it (it gives the
/// reason, said with the next question), and store it under `name`. `None`: nothing stored.
pub fn ask_until_it_works(
    host: &dyn Host,
    paths: &Paths,
    name: &str,
    question: &Question,
    refused: &dyn Fn(&Secret) -> Option<String>,
) -> Result<Option<Secret>, Error> {
    let mut asked = question.clone();
    for _ in 0..TRIES {
        let Some(value) = typed(host, &asked) else { return Ok(None) };
        let secret = Secret::new(value);
        let Some(why) = refused(&secret) else {
            set(host, paths, name, secret.expose(), "the value typed passed moi's trial")?;
            return Ok(Some(secret));
        };
        asked.now = Some(format!("The one typed does not work: {why}. {}", question.now.clone().unwrap_or_default()));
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
/// asks again when it is run again. `what` is what it is needed for, said when nothing is typed.
pub fn ask_and_store(
    host: &dyn Host,
    paths: &Paths,
    (name, what): (&str, &str),
    question: &Question,
) -> Result<Option<Secret>, Error> {
    if !host.at_terminal() {
        return Ok(None);
    }
    let Some(value) = typed(host, question) else {
        return Err(Error::Usage(format!(
            "{name} is needed ({what}): run this again and type it when asked, or `moi secret set {name}` first"
        )));
    };
    set(host, paths, name, &value, "you typed it when this command needed it")?;
    Ok(Some(Secret::new(value)))
}

/// Before a command that needs its configuration: ask for every secret `moi.toml` refers to that is
/// defined nowhere, and store it. Nothing is asked when nothing is missing or there is no terminal.
pub fn ask_for_missing(host: &dyn Host, paths: &Paths) -> Result<(), Error> {
    let Ok(listed) = list(host, paths) else { return Ok(()) };
    for entry in listed.iter().filter(|e| e.state == State::Missing) {
        let what = entry.used_by.join(", ");
        let question = question(
            host,
            paths,
            &entry.name,
            Some(&what),
            &format!(
                "nothing is stored, and the command stops: {what} refers to {} and cannot be read without it.",
                entry.name
            ),
        );
        if ask_and_store(host, paths, (&entry.name, &what), &question)?.is_none() {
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
        format!("Uptime Kuma refuses the login moi has ({}).", error.to_string().trim_end_matches('.'))
    } else {
        "moi has no Uptime Kuma login yet, and changing monitors needs one.".to_string()
    };
    let where_kept = format!(
        "moi signs in with it unattended: the username goes into {}, the password into {} (root only).",
        paths.config.display(),
        paths.secrets.display()
    );
    for _ in 0..TRIES {
        let user = Question::text(
            "Your Uptime Kuma login",
            "Uptime Kuma username",
            "moi does not sign in: nothing changes in Uptime Kuma, and `moi monitors sync` asks again.",
        )
        .now(format!(
            "{said} It is the login you sign in to Uptime Kuma's web page with ({url}), for a user without two-factor sign-in."
        ))
        .yes(format!("moi asks for its password next, tries both, and only when they work keeps them. {where_kept}"))
        .undo(crate::undo::LISTED);
        let Some(username) = crate::talk::ask_line(host.as_ref(), &user).filter(|u| !u.is_empty()) else {
            return Err(error);
        };
        let password = Question::secret(
            format!("The Uptime Kuma password of {username}"),
            "Uptime Kuma password",
            "moi does not sign in: nothing changes in Uptime Kuma.",
        )
        .yes("moi tries the login at once and keeps it only when Uptime Kuma accepts it.");
        let Some(password) = typed(host.as_ref(), &password) else { return Err(error) };
        let mut kuma = Kuma::connect(host, url).map_err(Error::Monitors)?;
        match kuma.login(&username, &password) {
            Ok(()) => {
                let back =
                    crate::undo::keep_copy(host.as_ref(), &crate::undo::archive(host.as_ref(), paths), &paths.config);
                keep_kuma_login(host.as_ref(), paths, &username, &password)?;
                crate::talk::changed(
                    host.as_ref(),
                    Change::new(
                        Place::Server,
                        format!("the Uptime Kuma login in {}", paths.config.display()),
                        "you typed it, and Uptime Kuma accepted it",
                    )
                    .before(if has_login { "a login Uptime Kuma refused" } else { "none" })
                    .after(format!("user {username}, the password (not shown)"))
                    .undo(back),
                );
                return Ok(kuma);
            }
            Err(why) => said = format!("Uptime Kuma refused the login typed: {}.", why.trim_end_matches('.')),
        }
    }
    Err(error)
}

pub(crate) fn keep_kuma_login(host: &dyn Host, paths: &Paths, username: &str, password: &str) -> Result<(), Error> {
    let refs = references(host, paths)?;
    let name_of = |key: &str| refs.iter().find(|r| r.key == key).map(|r| r.name.as_str());
    let kept_password = name_of("monitors.kuma.password");
    let password_name = kept_password.unwrap_or("kuma_password");
    set(host, paths, password_name, password, "the Uptime Kuma login, which Uptime Kuma accepted")?;
    // the username belongs in moi.toml; one the user refers to as a secret stays where it is
    let (username_line, kept_username) = match name_of("monitors.kuma.username") {
        Some(name) => {
            set(host, paths, name, username, "the Uptime Kuma login, which Uptime Kuma accepted")?;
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
    if !host.at_terminal() {
        return Err(no_terminal());
    }
    let question = question(host, paths, name, None, &format!("nothing is stored: {name} stays as it is."));
    typed(host, &question).ok_or_else(|| Error::Usage(format!("nothing was typed: {name} is unchanged")))
}
