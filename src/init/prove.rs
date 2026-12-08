//! Proving that moi's tools work before anything is removed (ARCHITECTURE.md § Init, Proof): the
//! daemon answers, every check ran, the monitors take a push, the firewall is in force, and one
//! full backup succeeded in this run. A problem the server already had is shown and blocks
//! nothing; a tool of moi's that does not work blocks every removal.

use std::io::Write;
use std::sync::Arc;

use serde_json::json;

use crate::config::{Config, Paths};
use crate::error::Error;
use crate::host::Host;
use crate::state::StateDir;

/// What the proof found.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Proof {
    /// What works, one line each.
    pub works: Vec<String>,
    /// Tools of moi's that do not work: nothing is removed while there is one.
    pub blocks: Vec<String>,
    /// Problems of the server's own that the checks found.
    pub shown: Vec<String>,
    /// A full backup succeeded in this run: there is a copy of the data.
    pub backup: bool,
}

/// Run a command of moi's and keep what it printed.
fn sub(host: &Arc<dyn Host>, paths: &Paths, args: &[&str]) -> (Result<(), Error>, String) {
    let mut out = Vec::new();
    let done = crate::cli::sub(host, paths, args, &mut out);
    (done, String::from_utf8_lossy(&out).into_owned())
}

/// Prove moi's tools, each as a step on the terminal. `backup`: run one now (it is what makes
/// removing safe; a later run with nothing to remove leaves it to the nightly one).
pub fn prove(host: &Arc<dyn Host>, paths: &Paths, config: &Config, backup: bool, out: &mut dyn Write) -> Proof {
    let h = host.as_ref();
    let mut proof = Proof::default();
    let ui = crate::ui::current();

    let task = ui.task("The daemon answers");
    if crate::daemon::ask(h, &json!({ "cmd": "status" })).is_some() {
        task.done(None);
        proof.works.push("the daemon runs and answers".to_string());
    } else {
        task.fail("moi.service does not answer on /run/moi.sock");
        proof.blocks.push("the daemon does not answer (`systemctl status moi` says why)".to_string());
    }

    // without a login moi has made no monitors: there is nothing a result could be pushed to
    let kuma = config.monitors.kuma.enabled && config.monitors.kuma.username.is_some();
    let task = ui.task("Every check runs").explain("Each enabled check is run once and its result reported");
    let (done, said) = sub(host, paths, if kuma { &["check", "--push"] } else { &["check"] });
    match done {
        Ok(()) | Err(Error::ProblemsFound) => {
            task.done(None);
            proof.works.push("every enabled check ran".to_string());
            let refused: Vec<&str> = said.lines().filter(|line| line.contains("not pushed")).collect();
            if kuma && refused.is_empty() {
                proof.works.push("Uptime Kuma took every result".to_string());
            } else if kuma {
                proof.blocks.push(format!("Uptime Kuma did not take every result: {}", refused.join("; ").trim()));
            }
            if matches!(done, Err(Error::ProblemsFound)) {
                let problems: Vec<&str> = said
                    .lines()
                    .filter(|l| !l.contains("] up: ") && !l.contains("not pushed") && !l.trim().is_empty())
                    .collect();
                let _ = writeln!(out, "The checks found problems this server has now (they block nothing):");
                for line in &problems {
                    let _ = writeln!(out, "  {line}");
                }
                proof.shown.extend(problems.into_iter().map(str::to_string));
            }
        }
        Err(e) => {
            task.fail(&e.to_string());
            proof.blocks.push(format!("the checks could not run: {e}"));
        }
    }

    if config.firewall.manage {
        let task = ui.task("The firewall is in force");
        let state = StateDir::new(config.state.dir.clone());
        let states: Vec<String> = match state.open_db(h) {
            Ok(db) => crate::firewall::Family::ALL
                .into_iter()
                .filter_map(|family| match crate::firewall::state(h, config, &db, family) {
                    Ok(crate::firewall::State::InSync | crate::firewall::State::Unavailable) => None,
                    Ok(other) => Some(format!("{}: {}", family.name(), other.describe())),
                    Err(e) => Some(format!("{}: {e}", family.name())),
                })
                .collect(),
            Err(e) => vec![e.to_string()],
        };
        if states.is_empty() {
            task.done(None);
            proof.works.push("the firewall is as moi applied it".to_string());
        } else {
            task.fail(&states.join("; "));
            proof.blocks.push(format!("the firewall is not in force ({})", states.join("; ")));
        }
    }

    if config.backup.enabled && backup {
        let task = ui
            .task("A full backup")
            .explain("Dumping the databases and archiving the data, then the off-site copy where one is set up");
        let (done, said) = sub(host, paths, &["backup"]);
        match done {
            Ok(()) => {
                task.done(None);
                proof.backup = true;
                proof.works.push(if config.backup.offsite.enabled {
                    "a full backup succeeded, with its off-site copy".to_string()
                } else {
                    "a full backup succeeded (on this server only: no off-site copy)".to_string()
                });
            }
            Err(e) => {
                task.fail(&e.to_string());
                let _ = write!(out, "{said}");
                proof.blocks.push(format!("the backup failed: {e}"));
            }
        }
    }
    proof
}
