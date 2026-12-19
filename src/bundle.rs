//! The state bundle: everything needed to rebuild the server except its data — the state directory
//! (snapshot, history, notes) and `/etc/moi` — kept in the backup's restic repository as snapshots
//! tagged `moi-bundle` (ARCHITECTURE.md § Bundle).

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;
use sha2::{Digest, Sha256};

use crate::backup::offsite::{BUNDLE_TAG, Restic};
use crate::config::Config;
use crate::error::Error;
use crate::host::{self, FileKind, Host};
use crate::state::StateDir;
use crate::state::db::Db;

const CONFIG_DIR: &str = "/etc/moi";

/// A digest of what the bundle would hold: the state's history head and every file of the
/// configuration. Changes exactly when a push would store something new.
fn fingerprint(host: &dyn Host, state: &StateDir) -> String {
    let mut hasher = Sha256::new();
    // the head of the state repository names the whole recorded state
    for file in ["HEAD", "refs/heads/main", "refs/heads/master"] {
        hasher.update(host.read(&state.state().join(".git").join(file)).unwrap_or_default());
    }
    hasher.update(host.read(&state.notes()).unwrap_or_default());
    let mut stack = vec![Path::new(CONFIG_DIR).to_path_buf()];
    while let Some(path) = stack.pop() {
        match host.symlink_metadata(&path).map(|m| m.kind) {
            Ok(FileKind::Dir) => {
                let mut names = host.read_dir(&path).unwrap_or_default();
                names.sort();
                stack.extend(names.into_iter().rev().map(|n| path.join(n)));
            }
            Ok(_) => {
                hasher.update(path.to_string_lossy().as_bytes());
                hasher.update(host.read(&path).unwrap_or_default());
            }
            Err(_) => {}
        }
    }
    hasher.finalize().iter().map(|b| format!("{b:02x}")).collect()
}

/// What a push did.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Pushed {
    Saved,
    /// Nothing changed since the last push.
    Unchanged,
}

/// Store the bundle in the repository now. Without `force`, only if something changed since the last
/// push.
pub fn push(host: &Arc<dyn Host>, config: &Config, state: &StateDir, db: &Db, force: bool) -> Result<Pushed, Error> {
    let offsite = &config.backup.offsite;
    if !offsite.enabled {
        return Err(Error::Usage(
            "nothing was uploaded: backups have no place off this server yet, so moi's state (its configuration and history, what a new server is rebuilt from) exists only here. On this server, `moi cloudflare r2 --backup` makes a bucket for them in Cloudflare R2 (free up to 10 GB) and sets it up".to_string(),
        ));
    }
    let now = fingerprint(host.as_ref(), state);
    let last: Option<String> =
        db.conn().query_row("SELECT value FROM settings WHERE key = 'bundle.pushed'", [], |r| r.get(0)).ok();
    if !force && last.as_deref() == Some(now.as_str()) {
        return Ok(Pushed::Unchanged);
    }
    let restic = Restic::new(host, offsite)?;
    let state_dir = state.state().to_string_lossy().into_owned();
    let failed = |what: &str, out: std::io::Result<host::CmdOutput>| match out {
        Ok(out) if out.status == 0 || out.status == 3 => Ok(()),
        Ok(out) => Err(Error::Usage(format!(
            "the copy of moi's state was not uploaded: restic {what} stopped with exit code {}: {}. `moi backup` says whether the off-site backups work",
            out.status,
            out.stderr_str().lines().last().unwrap_or_default().trim()
        ))),
        Err(e) => Err(Error::host("cannot run restic (`moi doctor` installs it)", e)),
    };
    failed(
        "backup",
        restic.run(
            &[
                "backup",
                "--quiet",
                "--tag",
                BUNDLE_TAG,
                "--host",
                config.server.name.as_str(),
                state_dir.as_str(),
                CONFIG_DIR,
            ],
            None,
        ),
    )?;
    failed(
        "forget",
        restic.run(
            &[
                "forget",
                "--quiet",
                "--tag",
                BUNDLE_TAG,
                "--host",
                config.server.name.as_str(),
                "--keep-last",
                "30",
                "--keep-daily",
                "30",
            ],
            None,
        ),
    )?;
    let earlier: Option<String> =
        db.conn().query_row("SELECT value FROM settings WHERE key = 'bundle.pushed'", [], |r| r.get(0)).ok();
    let stamp = host::unix_seconds(host.now()).to_string();
    for (key, value) in [("bundle.pushed", now.as_str()), ("bundle.pushed_at", stamp.as_str())] {
        db.conn()
            .execute("INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value", (key, value))
            .map_err(|e| Error::Db(e.to_string()))?;
    }
    let (place, there) = crate::backup::offsite::place(db);
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(
            place,
            format!("moi's state in {there}"),
            if force {
                "`moi push`, or a backup run: the copy a new server is rebuilt from"
            } else {
                "moi's state changed: the copy a new server is rebuilt from is kept current"
            },
        )
        .before(match &earlier {
            Some(when) => format!("the copies pushed before, the last at {when}"),
            None => "not known: moi.db has no record of an earlier copy".to_string(),
        })
        .after(format!("a new copy of {} and {CONFIG_DIR} (tag {BUNDLE_TAG})", state.state().display()))
        .undo("none needed: only the last 30 copies are kept, and older ones are forgotten"),
    );
    Ok(Pushed::Saved)
}

/// What the daemon does after a change: push, unless nothing changed or the last push is less than
/// an hour old. Never an error — the next change, or the nightly backup, pushes again.
pub fn push_if_due(host: &Arc<dyn Host>, config: &Config, state: &StateDir, db: &Db) -> Option<Pushed> {
    if !config.backup.offsite.enabled {
        return None;
    }
    let last: Option<i64> = db
        .conn()
        .query_row("SELECT value FROM settings WHERE key = 'bundle.pushed_at'", [], |r| r.get::<_, String>(0))
        .ok()
        .and_then(|v| v.parse().ok());
    if last.is_some_and(|at| host::unix_seconds(host.now()) - at < 3600) {
        return None;
    }
    push(host, config, state, db, false).ok()
}

/// How long a copy `moi pull` brought stays, the newest aside.
pub const PULLED_DAYS: i64 = 14;

/// Take away the copies `moi pull` brought that are older than [`PULLED_DAYS`], the newest aside,
/// each as a change. They are moi's own copies of what is still in the backups (DD of QA pass 3: a
/// pulled copy stayed in `/var/lib/moi/restore` with nothing that said so or when it went). Returns
/// how many went.
pub fn prune_pulled(host: &dyn Host, root: &Path) -> usize {
    let dir = root.join("restore");
    let Ok(mut names) = host.read_dir(&dir) else { return 0 };
    names.sort();
    let now = host::unix_seconds(host.now());
    let when = |name: &str| -> Option<i64> {
        // `2026-12-14T221315Z`, as `pull` names it
        let (day, time) = name.split_once('T')?;
        let time = time.strip_suffix('Z')?;
        let with = format!("{day}T{}:{}:{}Z", time.get(..2)?, time.get(2..4)?, time.get(4..6)?);
        host::parse_rfc3339(&with).map(host::unix_seconds)
    };
    let mut gone = 0;
    // the newest is what `moi restore` takes without `--bundle`: never taken away here
    for name in names.iter().rev().skip(1) {
        let path = dir.join(name);
        let Some(at) = when(name) else { continue };
        if now - at < PULLED_DAYS * 86_400 || !host.metadata(&path).is_ok_and(|m| m.kind == FileKind::Dir) {
            continue;
        }
        let size = crate::backup::run::tree_size(host, &path);
        if crate::init::remove_tree(host, &path).is_ok() {
            crate::talk::changed(
                host,
                crate::talk::Change::new(
                    crate::talk::Place::Server,
                    path.display().to_string(),
                    format!("a copy `moi pull` brought is kept {PULLED_DAYS} days, and a newer one is there"),
                )
                .before(format!("a copy of moi's state, {}", crate::audit::human(size)))
                .after("removed: the backups still hold it")
                .undo("`moi pull` brings the newest again"),
            );
            gone += 1;
        }
    }
    gone
}

/// What a pull brought back.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pulled {
    /// Where the bundle is now: `<dir>/var/lib/moi/state` and `<dir>/etc/moi`.
    pub dir: String,
    pub host: String,
    /// When the snapshot was taken (as restic prints it).
    pub time: String,
}

/// Restore the latest bundle of a repository into `<state root>/restore/<time>/`.
pub fn pull(host: &Arc<dyn Host>, restic: &Restic, root: &Path) -> Result<Pulled, Error> {
    let run = |args: &[&str]| {
        restic
            .run(args, Some(Duration::from_secs(1800)))
            .map_err(|e| Error::host("cannot run restic (`moi doctor` installs it)", e))
    };
    let listed = run(&["snapshots", "--tag", BUNDLE_TAG, "--json"])?;
    if listed.status != 0 {
        return Err(Error::Usage(format!(
            "the backups could not be read, and nothing was downloaded: {}. Check the address, password and keys on your recovery card, and run `moi pull` again",
            listed.stderr_str().lines().last().unwrap_or("restic gave no reason").trim()
        )));
    }
    let snapshots: Vec<Value> = serde_json::from_slice(&listed.stdout).unwrap_or_default();
    // restic's times carry the offset of the machine that made them: compared as instants
    let latest =
        snapshots.iter().max_by_key(|s| s["time"].as_str().and_then(host::parse_rfc3339)).ok_or_else(|| {
            Error::Usage(
                "this repository holds no copy of moi's state (no snapshot tagged moi-bundle), and nothing was downloaded: check that the address is the one on your recovery card, and run `moi pull` again"
                    .to_string(),
            )
        })?;
    let id = latest["id"].as_str().unwrap_or_default();
    let stamp = host::format_rfc3339(host.now()).replace(':', "");
    let dir = root.join("restore").join(stamp);
    host.create_dir_all(&dir, 0o700).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
    let target = dir.to_string_lossy().into_owned();
    let restored = restic
        .restore(id, target.as_str(), Some(Duration::from_secs(1800)))
        .map_err(|e| Error::host("cannot run restic (`moi doctor` installs it)", e))?;
    if restored.status != 0 {
        // restic's last line only counts the errors; the first ones say what they are
        let said = restored.stderr_str();
        let lines: Vec<&str> = said.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
        let first = lines[..lines.len().saturating_sub(1).min(5)].join("\n  ");
        let last = lines.last().copied().unwrap_or_default();
        let between = if first.is_empty() { String::new() } else { format!("\n  {first}") };
        return Err(Error::Usage(format!(
            "the copy of moi's state could not be downloaded completely ({last}){between}\n`moi pull` tries again"
        )));
    }
    Ok(Pulled {
        dir: target,
        host: latest["hostname"].as_str().unwrap_or_default().to_string(),
        time: latest["time"].as_str().unwrap_or_default().to_string(),
    })
}

/// The secrets the recovery card names, in its order: what each is for, and the secret's name. Their
/// values are only on this server, in a file inside the backup they unlock.
pub fn card_secrets(host: &dyn Host, config: &Config, config_path: &Path) -> Vec<(String, String)> {
    let offsite = &config.backup.offsite;
    if !offsite.enabled {
        return Vec::new();
    }
    // which secret holds what: the names are in moi.toml, the values only in secrets.toml
    let text = host.read_to_string(config_path).unwrap_or_default();
    let offsite_section = text.find("[backup.offsite]").map_or("", |start| &text[start..]);
    let secret_of = |key: &str| -> Option<String> {
        // `key = "secret:name"`, on a line of its own or inside an inline table
        let at = offsite_section.match_indices(key).find_map(|(i, _)| {
            let before_ok = i == 0
                || !offsite_section.as_bytes()[i - 1].is_ascii_alphanumeric()
                    && offsite_section.as_bytes()[i - 1] != b'_';
            let rest = offsite_section[i + key.len()..].trim_start();
            (before_ok && rest.starts_with('=')).then(|| rest[1..].trim_start())
        })?;
        Some(at.strip_prefix("\"secret:")?.split('"').next()?.to_string())
    };
    let mut out = Vec::new();
    for (label, key) in [("restic repository URL", "repository"), ("restic repository password", "password")] {
        if let Some(name) = secret_of(key) {
            out.push((label.to_string(), name));
        }
    }
    for key in offsite.env.keys() {
        if let Some(name) = secret_of(key) {
            out.push((key.clone(), name));
        }
    }
    out
}

/// The owner's word that the card's secrets are kept off this server: when, and which (moi.db).
const KEPT_OFF: &str = "recovery.kept_off";

/// When the owner said the values of these secrets are kept off this server, and which they were.
pub fn kept_off(db: &crate::state::db::Db) -> Option<(i64, Vec<String>)> {
    let text = db.setting(KEPT_OFF)?;
    let mut lines = text.lines();
    let at = lines.next()?.parse().ok()?;
    Some((at, lines.map(str::to_string).collect()))
}

/// Remember that the values of `names` are kept off this server.
pub fn keep_off(host: &dyn Host, db: &crate::state::db::Db, names: &[String]) {
    let at = host::unix_seconds(host.now());
    db.set_setting(KEPT_OFF, &format!("{at}\n{}", names.join("\n")));
}

/// The card's secrets whose values the owner has not said are kept off this server: what `moi
/// status` reminds of.
/// The reminder of the recovery card's secrets, for `moi status` and the screen: `None` once the owner
/// said their values are kept off this server.
pub fn reminder(host: &dyn Host, config: &Config, config_path: &Path, db: &crate::state::db::Db) -> Option<String> {
    let missing = not_kept_off(host, config, config_path, db);
    (!missing.is_empty()).then(|| format!(
        "recovery card: the values of {} are on this server only, inside the backup they unlock: `moi recovery-card` shows them once, for a password manager",
        missing.join(", ")
    ))
}

pub fn not_kept_off(host: &dyn Host, config: &Config, config_path: &Path, db: &crate::state::db::Db) -> Vec<String> {
    let kept = kept_off(db).map(|(_, names)| names).unwrap_or_default();
    card_secrets(host, config, config_path).into_iter().map(|(_, name)| name).filter(|n| !kept.contains(n)).collect()
}

/// What the owner must keep somewhere that is not this server. Names of secrets, never their values.
pub fn recovery_card(host: &dyn Host, config: &Config, config_path: &Path) -> String {
    let secrets = card_secrets(host, config, config_path);
    let named = |label: &str| {
        secrets
            .iter()
            .find(|(l, _)| l == label)
            .map_or_else(|| "(not configured)".to_string(), |(_, name)| format!("secret `{name}`"))
    };
    let mut out = format!(
        "Recovery card for {}\n\nRebuilding this server on new hardware needs these, kept somewhere that is NOT this server\n(a password manager, a printed sheet). This card names them; it does not contain them.\n\n",
        config.server.name
    );
    let offsite = &config.backup.offsite;
    if offsite.enabled {
        out.push_str(&format!("[ ] restic repository URL      {}\n", named("restic repository URL")));
        out.push_str(&format!("[ ] restic repository password {}\n", named("restic repository password")));
        for key in offsite.env.keys() {
            out.push_str(&format!("[ ] {key:<26} {}\n", named(key)));
        }
        out.push_str(&format!(
            "    backups are tagged `{}`, the state bundle `moi-bundle`, host `{}`\n",
            offsite.tag, config.server.name
        ));
        if !secrets.is_empty() {
            out.push_str(&format!(
                "    The values of these secrets are on this server only, in {}, and that file is inside\n    the backup they unlock: keep the values themselves. At a terminal, `moi recovery-card`\n    shows them once.\n",
                config_path.with_file_name("secrets.toml").display()
            ));
        }
    } else {
        out.push_str("[!] No off-site backup is configured: if this machine is lost, so is everything on it.\n    On this server: moi cloudflare r2 --backup makes one in Cloudflare R2 (free up to 10 GB).\n");
    }
    if config.monitors.kuma.enabled {
        out.push_str(&format!(
            "[ ] Uptime Kuma login          {} (Kuma's own data comes back with the backup)\n",
            config.monitors.kuma.place()
        ));
    }
    for path in &config.data.fungible {
        let reason = config
            .data
            .fungible_reason
            .get(path)
            .cloned()
            .unwrap_or_else(|| "declared replaceable, no note on how to get it back".to_string());
        out.push_str(&format!("[ ] not backed up: {path} — {reason}\n"));
    }
    out.push_str("\nOn the new machine, in a terminal there, with this card at hand:\n  1. curl -fsSL https://get.prabhas.io/moi/install.sh | sh\n  2. moi doctor --fix              (installs restic and what moi needs, after a yes)\n  3. moi pull                      (asks for the repository URL, its password and keys above)\n  4. moi restore --dry-run         (shows every step; nothing changes)\n  5. moi restore                   (asks before each step)\n");
    out
}
