//! The large directories outside the backup: asked about at a terminal, one at a time, to be kept in
//! `backup.paths` or declared replaceable in `data.fungible`; `moi audit --forget` takes either out
//! again (ARCHITECTURE.md § Audit; QA pass 4, sweep 2: the audit told the owner to edit moi.toml).

use crate::config::Paths;
use crate::error::Error;
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

/// The directories the owner said no to both questions for, one path a line.
const DECLINED: &str = "audit.large.declined";

/// What the large-data section of an audit found not backed up: each path with its size in words.
pub fn uncovered(audit: &super::Audit) -> Vec<(String, String)> {
    let Some(section) = audit.sections.iter().find(|s| s.id == "large") else { return Vec::new() };
    section
        .blocks
        .iter()
        .filter_map(|block| match block {
            super::Block::Table { rows, .. } => Some(rows),
            _ => None,
        })
        .flatten()
        .filter(|row| row.get(2).is_some_and(|note| note == "✗ not backed up"))
        .map(|row| (row[1].clone(), row[0].clone()))
        .collect()
}

fn declined(db: &Db) -> Vec<String> {
    db.setting(DECLINED).unwrap_or_default().lines().map(str::to_string).collect()
}

/// Ask about each directory the owner has not said no to: kept in the backup, or replaceable. Returns
/// how many were settled.
pub fn offer(host: &dyn Host, paths: &Paths, db: &Db, dirs: &[(String, String)]) -> Result<usize, Error> {
    let mut no = declined(db);
    let mut settled = 0;
    let asked: Vec<&(String, String)> = dirs.iter().filter(|(dir, _)| !no.contains(dir)).collect();
    for (dir, size) in asked {
        let keep = Question::yes_no(
            format!("{dir} ({size})"),
            "Keep it in the backup?",
            "moi asks next whether it is data you could get again.",
        )
        .now(format!("{dir} holds {size} and is not in the backup: a broken disk or a lost server loses it."))
        .yes(format!("it is added to `backup.paths` in {}: the next backup keeps it.", paths.config.display()))
        .undo(format!("`moi data forget {dir}`"));
        match talk::ask_yes_no(host, &keep, false) {
            Some(true) => {
                add(host, paths, "backup", "paths", dir, "kept by the backup from the next one on")?;
                settled += 1;
                continue;
            }
            Some(false) => {}
            None => break,
        }
        let fungible = Question::yes_no(
            format!("{dir} ({size})"),
            "Is it data you could get again (media, downloads, a cache)?",
            "it stays out of the backup, the audit keeps listing it as a gap, and moi does not ask about it again.",
        )
        .now(format!("{dir} stays out of the backup."))
        .yes(format!(
            "it is added to `data.fungible` in {}: the audit no longer counts it as a gap, and the backup leaves it out.",
            paths.config.display()
        ))
        .undo(format!("`moi data forget {dir}`"));
        match talk::ask_yes_no(host, &fungible, false) {
            Some(true) => {
                add(host, paths, "data", "fungible", dir, "declared replaceable: not a gap, not backed up")?;
                settled += 1;
            }
            Some(false) => {
                no.push(dir.clone());
                db.set_setting(DECLINED, &no.join("\n"));
                talk::changed(
                    host,
                    Change::new(
                        Place::Server,
                        format!("what `moi audit` asks about {dir}"),
                        "your two noes in `moi audit`",
                    )
                    .before("asked")
                    .after("not asked again; the audit still lists it")
                    .undo(format!("`moi audit --forget {dir}` and `moi audit` at a terminal asks again")),
                );
            }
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
    /// `fungible` (data that can be had again) or `kept` (in the backup because the owner said so).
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
        let before = config.data.fungible_reason.get(path).cloned().unwrap_or_default();
        if before == why {
            return Ok(());
        }
        crate::init::edit::apply(host, paths, |text| with_reason(text, path, why))?;
        talk::changed(
            host,
            Change::new(Place::Server, format!("why {path} is data that can be had again"), "`moi data fungible --why`")
                .before(if before.is_empty() { "no reason".to_string() } else { before.clone() })
                .after(why.to_string())
                .undo(if before.is_empty() {
                    format!("`moi data forget {path}` takes the path out, with its reason")
                } else {
                    format!("`moi data fungible {path} --why {}`", crate::secret::quote(&before))
                }),
        );
        return Ok(());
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
            .undo(format!("`moi data {} {path}`", if section == "backup" { "keep" } else { "fungible" })),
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
