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
        .undo(format!("`moi audit --forget {dir}`"));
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
        .undo(format!("`moi audit --forget {dir}`"));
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
    crate::init::edit::apply(host, paths, |text| {
        crate::init::edit::append(text, section, key, &crate::secret::quote(dir))
    })?;
    talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("{section}.{key} in {}", paths.config.display()),
            format!("your yes in `moi audit` about {dir}"),
        )
        .before("not in the backup, a gap")
        .after(format!("{dir}: {after}"))
        .undo(format!("`moi audit --forget {dir}`")),
    );
    Ok(())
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
            crate::init::edit::remove(text, section, key, &crate::secret::quote(path))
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
            .undo("`moi audit` at a terminal asks about it again"),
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
