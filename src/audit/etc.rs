//! The custom files in `/etc` a restore would not put back: offered at a terminal, a group at a time,
//! to be kept in `restore.etc_paths`; `moi audit --forget` takes them out again (ARCHITECTURE.md §
//! Audit). Nobody edits moi.toml for this.

use std::collections::BTreeMap;

use crate::config::Paths;
use crate::error::Error;
use crate::host::Host;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

/// The files the owner said no to, one path a line.
const DECLINED: &str = "audit.etc.declined";

/// The files by the directory they are in: `/etc/docker` holds `/etc/docker/daemon.json`, and a file
/// directly in `/etc` is a group of its own.
pub fn groups(files: &[String]) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for file in files {
        let rest = file.strip_prefix("/etc/").unwrap_or(file);
        let group = match rest.split_once('/') {
            Some((first, _)) => format!("/etc/{first}"),
            None => file.clone(),
        };
        out.entry(group).or_default().push(file.clone());
    }
    out
}

fn declined(db: &Db) -> Vec<String> {
    db.setting(DECLINED).unwrap_or_default().lines().map(str::to_string).collect()
}

/// Ask, for each group the owner has not said no to, whether its files are kept in the backup; add
/// those to `restore.etc_paths` after a yes. Returns how many files were added.
pub fn offer(host: &dyn Host, paths: &Paths, db: &Db, files: &[String], in_backup: &[String]) -> Result<usize, Error> {
    let no = declined(db);
    let mut added = 0;
    for (group, files) in groups(files) {
        let files: Vec<String> = files.into_iter().filter(|f| !no.contains(f)).collect();
        if files.is_empty() {
            continue;
        }
        let list = files.join(", ");
        // what the backup archives already is said as such: the question is then the restore's only
        let backed: Vec<&String> = files.iter().filter(|f| in_backup.contains(f)).collect();
        let (now, prompt, if_no, yes) = if backed.len() == files.len() {
            (
                format!(
                    "{list}: no package owns them. They are in the backup already, but a restore does not put them back."
                ),
                "Let a restore put them back?",
                "they stay in the backup as they are, a restore leaves them out, and moi does not ask about them again (the audit still lists them).",
                "they are added to `restore.etc_paths` in moi.toml: a restore puts them back from the backup.",
            )
        } else if backed.is_empty() {
            (
                format!(
                    "{list}: no package owns them. They are not in the backup, and a restore would not put them back."
                ),
                "Keep them in the backup?",
                "they stay out of the backup, and moi does not ask about them again (the audit still lists them).",
                "they are added to `restore.etc_paths` in moi.toml: the backup keeps them, and a restore puts them back.",
            )
        } else {
            let names = |list: Vec<&String>| list.iter().map(|f| f.as_str()).collect::<Vec<_>>().join(", ");
            (
                format!(
                    "no package owns them, and a restore would not put them back. In the backup already: {}. Not in the backup: {}.",
                    names(backed.clone()),
                    names(files.iter().filter(|f| !in_backup.contains(f)).collect())
                ),
                "Keep them in the backup and let a restore put them back?",
                "those in the backup stay there and the others stay out; a restore leaves them all out, and moi does not ask about them again (the audit still lists them).",
                "they are added to `restore.etc_paths` in moi.toml: the backup keeps them all, and a restore puts them back.",
            )
        };
        let question = Question::yes_no(format!("Custom files in {group}"), prompt, if_no)
            .now(now)
            .yes(yes)
            .undo(format!("`moi audit --forget {group}`"));
        match talk::ask_yes_no(host, &question, true) {
            Some(true) => {
                crate::init::edit::apply(host, paths, |text| {
                    files.iter().fold(text.to_string(), |text, file| {
                        crate::init::edit::append(&text, "restore", "etc_paths", &crate::secret::quote(file))
                    })
                })?;
                talk::changed(
                    host,
                    Change::new(
                        Place::Server,
                        format!("restore.etc_paths in {}", paths.config.display()),
                        "your yes in `moi audit`: no package owns them, and a restore would not put them back",
                    )
                    .before(if backed.is_empty() { "not in the backup" } else { "not put back by a restore" })
                    .after(format!("in the backup, and put back by a restore: {list}"))
                    .undo(format!("`moi audit --forget {group}`")),
                );
                added += files.len();
            }
            Some(false) => {
                let mut all = no.clone();
                all.extend(files);
                db.set_setting(DECLINED, &all.join("\n"));
                // a remembered no is a change of its own
                talk::changed(
                    host,
                    Change::new(
                        Place::Server,
                        format!("what `moi audit` asks about {group}"),
                        "your no in `moi audit`: it does not ask about these files again",
                    )
                    .before("asked")
                    .after(format!("not asked again: {list}"))
                    .undo(format!("`moi audit --forget {group}` and `moi audit` at a terminal asks again")),
                );
            }
            None => break,
        }
    }
    Ok(added)
}

/// Forget the no said to the files at or under `path`: `moi audit` asks about them again. Returns them.
pub fn forget_no(host: &dyn Host, db: &Db, path: &str) -> Vec<String> {
    let path = path.trim_end_matches('/');
    let (gone, kept): (Vec<String>, Vec<String>) =
        declined(db).into_iter().partition(|p| p == path || p.starts_with(&format!("{path}/")));
    if gone.is_empty() {
        return gone;
    }
    if kept.is_empty() {
        db.unset_setting(DECLINED);
    } else {
        db.set_setting(DECLINED, &kept.join("\n"));
    }
    talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("what `moi audit` asks about {path}"),
            format!("`moi audit --forget {path}`"),
        )
        .before(format!("not asked again: {}", gone.join(", ")))
        .after("asked again at the next `moi audit` at a terminal")
        .undo("`moi audit` at a terminal asks again, and a no keeps it out once more"),
    );
    gone
}

/// Take `path`, and everything under it, out of `restore.etc_paths`. Returns what was taken out.
pub fn forget(host: &dyn Host, paths: &Paths, kept: &[String], path: &str) -> Result<Vec<String>, Error> {
    let path = path.trim_end_matches('/');
    let gone: Vec<String> = kept.iter().filter(|p| *p == path || p.starts_with(&format!("{path}/"))).cloned().collect();
    if gone.is_empty() {
        return Ok(gone);
    }
    crate::init::edit::apply(host, paths, |text| {
        gone.iter().fold(text.to_string(), |text, item| {
            crate::init::edit::remove(&text, "restore", "etc_paths", &crate::secret::quote(item))
        })
    })?;
    talk::changed(
        host,
        Change::new(
            Place::Server,
            format!("restore.etc_paths in {}", paths.config.display()),
            format!("`moi audit --forget {path}`"),
        )
        .before(format!("in the backup: {}", gone.join(", ")))
        .after("not in the backup from the next one on")
        .undo("`moi audit` at a terminal offers them again"),
    );
    Ok(gone)
}
