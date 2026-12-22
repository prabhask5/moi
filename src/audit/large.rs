//! The directories outside the backup, whatever their size: asked about at a terminal with one
//! question each, to be kept in `backup.paths`, declared replaceable in `data.fungible` or removed
//! with a copy in moi's archive; `moi data` does the same by command, and `moi data forget` takes
//! either out again (ARCHITECTURE.md § Audit).

use std::path::Path;
use std::sync::Arc;

use crate::config::Paths;
use crate::error::Error;
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

/// The directories the user said no to both questions for, one path a line.
const DECLINED: &str = "audit.large.declined";

/// The directories outside the backup the audit named, each with its size where that was measured:
/// what its lines say, so that the question asks about exactly what was listed.
pub fn uncovered(audit: &super::Audit) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    for (_, text) in audit.findings(super::Level::Gap) {
        if let Some((dir, size)) = super::coverage::outside_of(text)
            && !out.iter().any(|(seen, _)| *seen == dir)
        {
            out.push((dir, size));
        }
    }
    out
}

fn declined(db: &Db) -> Vec<String> {
    db.setting(DECLINED).unwrap_or_default().lines().map(str::to_string).collect()
}

/// From this size on a directory does not go into moi's archive: it would fill the disk it frees.
const ARCHIVED_UP_TO: u64 = 200 * 1024 * 1024;

/// Ask about each directory outside the backup, whatever its size, with one question: kept in the
/// backup, data that can be had again, or removed now with a copy in moi's archive. Enter leaves it,
/// and it is asked about again. Returns how many were settled.
pub fn offer(
    host: &Arc<dyn Host>,
    paths: &Paths,
    state: &crate::state::StateDir,
    db: &Db,
    dirs: &[(String, String)],
    out: &mut dyn std::io::Write,
) -> Result<usize, Error> {
    let no = declined(db);
    let mut settled = 0;
    for (dir, size) in dirs.iter().filter(|(dir, _)| !no.contains(dir)) {
        let bytes = crate::backup::run::tree_size(host.as_ref(), Path::new(dir));
        let size = if size.is_empty() { super::human(bytes) } else { size.clone() };
        // what is too large for the archive is not removed here: the daily cleanup takes what is
        // nobody's once an off-site backup holds it
        let small = bytes < ARCHIVED_UP_TO;
        let mut options = vec!["leave it for now", "keep it in the backup", "it is data that can be had again"];
        if small {
            options.push("remove it now, a copy into moi's archive first");
        }
        let question = Question::text(
            format!("{dir} ({size})"),
            "What is it?",
            "it stays as it is, a gap, and `moi audit` asks again.",
        )
            .now(format!("{dir} holds {size} and is not in the backup: a broken disk or a lost server loses it."))
            .yes(format!(
                "kept in the backup: added to `backup.paths` in {config}, and the next backup keeps it. Data that can be had again (media, downloads, a cache): added to `data.fungible`, out of the backup and no gap.{removed}",
                config = paths.config.display(),
                removed = if small { " Removed: everything in it goes into moi's archive, then it is deleted." } else { "" },
            ))
            .undo(format!("`moi data forget {dir}`; of a removal, the `moi undo` its change names"));
        match talk::ask_choice(host.as_ref(), &question, &options, 0) {
            Some(1) => {
                add(host.as_ref(), paths, "backup", "paths", dir, "kept by the backup from the next one on")?;
                settled += 1;
            }
            Some(2) => {
                add(
                    host.as_ref(),
                    paths,
                    "data",
                    "fungible",
                    dir,
                    "data that can be had again: not a gap, not backed up",
                )?;
                settled += 1;
            }
            Some(3) => {
                if crate::clean::remove_directory(host, state, db, dir, "your answer in `moi audit`", out) {
                    settled += 1;
                }
            }
            Some(_) => {}
            None => break,
        }
    }
    Ok(settled)
}

fn add(host: &dyn Host, paths: &Paths, section: &str, key: &str, dir: &str, after: &str) -> Result<(), Error> {
    add_said(host, paths, section, key, dir, after, &format!("your yes in `moi audit` about {dir}"))
}

fn add_said(
    host: &dyn Host,
    paths: &Paths,
    section: &str,
    key: &str,
    dir: &str,
    after: &str,
    said: &str,
) -> Result<(), Error> {
    crate::init::edit::apply(host, paths, |text| {
        crate::init::edit::append(text, section, key, &crate::secret::quote(dir))
    })?;
    talk::changed(
        host,
        Change::new(Place::Server, format!("{section}.{key} in {}", paths.config.display()), said)
            .before("not in the backup, a gap")
            .after(format!("{dir}: {after}"))
            .undo(format!("`moi data forget {dir}`")),
    );
    Ok(())
}

/// `text` with the reason of a fungible path: in the table `[data.fungible_reason]`, or in the
/// one-line table where the file has that.
fn with_reason(text: &str, path: &str, why: &str) -> String {
    use crate::init::edit;
    let (key, value) = (crate::secret::quote(path), crate::secret::quote(why));
    if let Some(span) = edit::has(text, "data.fungible_reason", path) {
        return format!("{}{value}{}", &text[..span.start], &text[span.end..]);
    }
    match edit::has(text, "data", "fungible_reason") {
        Some(span) if text[span.clone()].trim_end().ends_with('}') => {
            let inner = text[span.clone()].trim_end().trim_end_matches('}').trim_end();
            let comma = if inner.ends_with('{') { " " } else { ", " };
            format!("{}{inner}{comma}{key} = {value} }}{}", &text[..span.start], &text[span.end..])
        }
        _ => edit::set(text, "data.fungible_reason", &key, &value),
    }
}

/// `text` without the reason of a path, wherever it is written.
fn without_reason(text: &str, path: &str) -> String {
    use crate::init::edit;
    let Some(span) = edit::has(text, "data.fungible_reason", path) else { return text.to_string() };
    let one_line = edit::has(text, "data", "fungible_reason").is_some_and(|table| !text[table].contains('\n'));
    if !one_line {
        return edit::unset(text, "data.fungible_reason", path);
    }
    // `{ "a" = "x", "b" = "y" }`: the entry goes with the comma on one of its sides
    let start = text[..span.start].rfind(['{', ',']).map_or(span.start, |at| at + 1);
    let (before, after) = (&text[..start], &text[span.end..]);
    if let Some(rest) = after.trim_start().strip_prefix(',') {
        format!("{before}{rest}")
    } else {
        format!("{}{after}", before.trim_end().trim_end_matches(','))
    }
}

fn absolute(path: &str) -> Result<&str, Error> {
    let path = if path == "/" { path } else { path.trim_end_matches('/') };
    if path.starts_with('/') {
        Ok(path)
    } else {
        Err(Error::Usage(format!("{path} is no absolute path: give the directory from /, as `moi data` lists them")))
    }
}

/// One path of `moi data`.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Declared {
    pub path: String,
    /// `fungible` (data that can be had again) or `kept` (in the backup because the user said so).
    pub how: &'static str,
    pub why: String,
    pub bytes: Option<u64>,
}

/// `moi data`: the paths declared data that can be had again, each with its reason and its size.
/// A path that is a file system of its own is sized by what the file system says is used, not by
/// reading every file of a media library.
pub fn declared(host: &dyn Host, config: &crate::config::Config) -> Vec<Declared> {
    let used = |fs: crate::host::FsUsage| fs.blocks.saturating_sub(fs.blocks_free) * fs.block_size;
    config
        .data
        .fungible
        .iter()
        .map(|path| {
            let at = std::path::Path::new(path);
            let own = host.statvfs(at).ok().filter(|fs| {
                at.parent().and_then(|p| host.statvfs(p).ok()).is_some_and(|parent| parent.blocks != fs.blocks)
            });
            let bytes = match own {
                Some(fs) => Some(used(fs)),
                None if host.exists(at) => Some(crate::backup::run::tree_size(host, at)),
                None => None,
            };
            Declared {
                path: path.clone(),
                how: "fungible",
                why: config.data.fungible_reason.get(path).cloned().unwrap_or_default(),
                bytes,
            }
        })
        .collect()
}

/// Why a declared path is data that can be had again, written beside it: a change whose undo puts
/// the reason it had back. The same reason again changes nothing.
///
/// # Errors
/// When `moi.toml` cannot be written.
pub fn give_reason(
    host: &dyn Host,
    paths: &Paths,
    config: &crate::config::Config,
    path: &str,
    why: &str,
    said: &str,
) -> Result<(), Error> {
    let before = config.data.fungible_reason.get(path).cloned().unwrap_or_default();
    if before == why {
        return Ok(());
    }
    crate::init::edit::apply(host, paths, |text| with_reason(text, path, why))?;
    talk::changed(
        host,
        Change::new(Place::Server, format!("why {path} is data that can be had again"), said)
            .before(if before.is_empty() { "no reason".to_string() } else { before.clone() })
            .after(why.to_string())
            .undo(if before.is_empty() {
                format!("`moi data forget {path}` takes the path out, with its reason")
            } else {
                format!("`moi data fungible {path} --why {}`", crate::secret::quote(&before))
            }),
    );
    Ok(())
}

/// `moi data fungible <path> [--why …]`: data that can be had again, never backed up and never a
/// gap, with its reason. A change whose undo is `moi data forget`.
///
/// # Errors
/// When the path is in the backup, or `moi.toml` cannot be written.
pub fn fungible(
    host: &dyn Host,
    paths: &Paths,
    config: &crate::config::Config,
    path: &str,
    why: Option<&str>,
) -> Result<(), Error> {
    let path = absolute(path)?;
    if config.backup.paths.iter().any(|p| p.trim_end_matches('/') == path) {
        return Err(Error::Usage(format!(
            "{path} is kept in the backup (`backup.paths`): `moi data forget {path}` takes it out first"
        )));
    }
    let why = why.unwrap_or("you said it can be had again");
    if config.data.fungible.iter().any(|p| p.trim_end_matches('/') == path) {
        return give_reason(host, paths, config, path, why, &format!("you ran `moi data fungible {path} --why …`"));
    }
    add_said(
        host,
        paths,
        "data",
        "fungible",
        path,
        &format!("data that can be had again ({why}): not a gap, not backed up, never removed by the cleanup"),
        &format!("you ran `moi data fungible {path}`"),
    )?;
    crate::init::edit::apply(host, paths, |text| with_reason(text, path, why))
}

/// `moi data keep <path>`: into the backup from the next one on. A change whose undo is `moi data
/// forget`.
///
/// # Errors
/// When the path is declared data that can be had again, or `moi.toml` cannot be written.
pub fn keep(host: &dyn Host, paths: &Paths, config: &crate::config::Config, path: &str) -> Result<bool, Error> {
    let path = absolute(path)?;
    if config.data.fungible.iter().any(|p| p.trim_end_matches('/') == path) {
        return Err(Error::Usage(format!(
            "{path} is declared data that can be had again (`data.fungible`): `moi data forget {path}` takes that back first"
        )));
    }
    if config.backup.paths.iter().any(|p| p.trim_end_matches('/') == path) {
        return Ok(false);
    }
    add_said(
        host,
        paths,
        "backup",
        "paths",
        path,
        "kept by the backup from the next one on",
        &format!("you ran `moi data keep {path}`"),
    )?;
    Ok(true)
}

/// `moi audit --forget PATH` for a directory: out of `backup.paths` and `data.fungible`, and asked
/// about again. Returns what was taken out.
pub fn forget(
    host: &dyn Host,
    paths: &Paths,
    config: &crate::config::Config,
    db: Option<&Db>,
    path: &str,
) -> Result<Vec<String>, Error> {
    let path = path.trim_end_matches('/');
    let mut gone = Vec::new();
    for (section, key, list) in [("backup", "paths", &config.backup.paths), ("data", "fungible", &config.data.fungible)]
    {
        if !list.iter().any(|p| p.trim_end_matches('/') == path) {
            continue;
        }
        crate::init::edit::apply(host, paths, |text| {
            let text = crate::init::edit::remove(text, section, key, &crate::secret::quote(path));
            // a reason without its path is an error of the configuration: it goes with it
            if section == "data" { without_reason(&text, path) } else { text }
        })?;
        talk::changed(
            host,
            Change::new(
                Place::Server,
                format!("{section}.{key} in {}", paths.config.display()),
                format!("`moi audit --forget {path}`"),
            )
            .before(format!("{path} in it"))
            .after("not in it: out of the backup, and a gap in the audit again")
            .undo(if section == "backup" {
                format!("`moi data keep {path}`")
            } else {
                format!("`moi data fungible {path}`")
            }),
        );
        gone.push(format!("{section}.{key}"));
    }
    if let Some(db) = db {
        let no = declined(db);
        if no.iter().any(|p| p == path) {
            let kept: Vec<String> = no.into_iter().filter(|p| p != path).collect();
            db.set_setting(DECLINED, &kept.join("\n"));
            gone.push("the no to asking".to_string());
        }
    }
    Ok(gone)
}
