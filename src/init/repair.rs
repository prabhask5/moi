//! Putting right a `moi.toml` that does not load (ARCHITECTURE.md § Init, Repair): one general
//! repair, with no knowledge of any particular old key. An unknown key is removed, or renamed when
//! it is clearly a typo; a missing or invalid value is asked for; the result is shown, asked about
//! once, and written with the old file kept in the archive. `moi restore` uses it for an old bundle.

use std::io::Write;
use std::path::PathBuf;

use toml::Value;

use super::draft::Draft;
use super::questions::{Answer, Person, Question};
use crate::config::{Diagnostic, Paths};
use crate::error::Error;
use crate::host::{self, Host};

/// How many rounds of problems are worked through: putting one right can uncover another.
const ROUNDS: usize = 8;

/// The value of a setting as a person types it: TOML where it is TOML, else a plain string.
fn typed(answer: &str) -> Value {
    format!("v = {answer}")
        .parse::<toml::Table>()
        .ok()
        .and_then(|mut table| table.remove("v"))
        .unwrap_or_else(|| Value::String(answer.to_string()))
}

/// The key next to `key` that a typo was meant to be.
fn sibling(key: &str, name: &str) -> String {
    let cut = key.rfind(['.', ']']).map_or(0, |at| if key[at..].starts_with('.') { at + 1 } else { at + 2 });
    format!("{}{name}", &key[..cut.min(key.len())])
}

/// Work through what keeps `draft` from loading. Returns what was changed, in plain words, and the
/// problems that are left (none when it loads now).
pub fn mend(person: &Person<'_>, host: &dyn Host, paths: &Paths, draft: &mut Draft) -> (Vec<String>, Vec<Diagnostic>) {
    let mut changes = Vec::new();
    let mut left = Vec::new();
    for _ in 0..ROUNDS {
        let problems = match draft.check(host, paths) {
            Ok(_) => return (changes, Vec::new()),
            Err(problems) => problems,
        };
        let before = draft.clone();
        left.clear();
        // in the file's order; a key is taken out of its table, never an entry out of a list, so
        // the places of the problems still to do stay what they are
        for problem in &problems {
            let key = problem.key.as_str();
            let message = problem.message.as_str();
            if let Some(name) = message.strip_prefix("unknown key (did you mean `").and_then(|m| m.split('`').next()) {
                let to = sibling(key, name);
                if draft.rename(key, &to) {
                    changes.push(format!("{key}: moi has no such setting; it looks like a typo of `{name}`: renamed"));
                }
            } else if message.starts_with("unknown key") {
                if draft.remove(key) {
                    changes.push(format!("{key}: moi has no such setting: removed"));
                }
            } else if let Some(name) = message.strip_prefix("secret `").and_then(|m| m.split('`').next()) {
                // a secret nobody entered: asked for like any other, with where it comes from
                match crate::secret::ask_and_store(host, paths, name, &format!("{key} needs the secret {name}")) {
                    Ok(Some(_)) => changes.push(format!("{key}: the secret {name} was entered")),
                    _ => left.push(problem.clone()),
                }
            } else if key.is_empty() {
                left.push(problem.clone());
            } else {
                let now =
                    draft.get(key).map_or_else(|| "It is not set.".to_string(), |value| format!("It is {value} now."));
                let about =
                    format!("{key}: {message}. {now}\nType the value it should have, as it is written in moi.toml.");
                let question = Question {
                    title: key,
                    about: &about,
                    current: None,
                    skipped: Some("the setting is taken out and moi uses its default"),
                    ..Question::default()
                };
                let mut tried = draft.clone();
                let answer = person.ask(&question, &mut |value| {
                    tried.set(key, typed(value));
                    match tried.check(host, paths) {
                        Err(still) if still.iter().any(|p| p.key == key) => {
                            Err(still.iter().find(|p| p.key == key).map(|p| p.message.clone()).unwrap_or_default())
                        }
                        _ => Ok(value.to_string()),
                    }
                });
                match answer {
                    Answer::Given(value) => {
                        draft.set(key, typed(&value));
                        changes.push(format!("{key}: {message}: set to {value}"));
                    }
                    _ => {
                        if draft.remove(key) {
                            changes.push(format!("{key}: {message}: taken out, moi uses its default"));
                        } else {
                            left.push(problem.clone());
                        }
                    }
                }
            }
        }
        if *draft == before {
            break;
        }
    }
    match draft.check(host, paths) {
        Ok(_) => (changes, Vec::new()),
        Err(problems) => (changes, problems),
    }
}

/// Where a file that is about to be replaced is kept.
pub fn keep_old(host: &dyn Host, paths: &Paths, state_dir: &str) -> Result<Option<PathBuf>, Error> {
    let Ok(old) = host.read(&paths.config) else { return Ok(None) };
    let dir = PathBuf::from(state_dir).join("archive");
    host.create_dir_all(&dir, 0o700).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
    let kept = dir.join(format!("moi.toml-{}", host::unix_seconds(host.now())));
    host.write(&kept, &old, 0o600).map_err(|e| Error::host(format!("cannot write {}", kept.display()), e))?;
    Ok(Some(kept))
}

/// Repair the configuration on this machine if it does not load: show each problem and its fix, ask
/// once, keep the old file, write the new one. `Ok(true)` when the file loads afterwards (also when
/// it always did, or there is none).
pub fn repair(person: &Person<'_>, host: &dyn Host, paths: &Paths, out: &mut dyn Write) -> Result<bool, Error> {
    if !host.exists(&paths.config) || crate::config::load(host, paths).is_ok() {
        return Ok(true);
    }
    let _ = writeln!(out, "{} does not load as it is. moi can put it right:", paths.config.display());
    let mut draft = match Draft::read(host, &paths.config) {
        Ok(draft) => draft,
        Err(why) => {
            let _ = writeln!(
                out,
                "  it is not TOML ({why}), so its settings cannot be read. moi can start again from what it finds on this server; the file is kept in the archive."
            );
            if !person.yes_to("Start again from what is on this server? [y/N] ", false) {
                return Ok(false);
            }
            Draft::default()
        }
    };
    let (changes, left) = mend(person, host, paths, &mut draft);
    for change in &changes {
        let _ = writeln!(out, "  {change}");
    }
    if !left.is_empty() {
        let _ = writeln!(out, "still not right:");
        for problem in &left {
            let _ = writeln!(out, "  {}: {}", problem.key, problem.message);
        }
        return Ok(false);
    }
    if !person.yes_to(&format!("Write {} with these {} changes? [Y/n] ", paths.config.display(), changes.len()), true) {
        let _ = writeln!(out, "nothing was written");
        return Ok(false);
    }
    let state_dir = draft.str("state.dir").unwrap_or("/var/lib/moi").to_string();
    if let Some(kept) = keep_old(host, paths, &state_dir)? {
        let _ = writeln!(out, "the file as it was: {}", kept.display());
    }
    host.write(&paths.config, draft.text().as_bytes(), 0o644)
        .map_err(|e| Error::host(format!("cannot write {}", paths.config.display()), e))?;
    let _ = writeln!(out, "wrote {}", paths.config.display());
    Ok(true)
}
