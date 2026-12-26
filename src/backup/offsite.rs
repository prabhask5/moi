//! The off-site copy: the same data into a restic repository — encrypted, deduplicated — behind the
//! guards `offsite-backup.sh` had: at most one upload per interval, real usage of the R2 account
//! checked first (`cloudflare::r2`, and no upload if it cannot be read), a ceiling on the repository's
//! size.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::config::{Config, Offsite};
use crate::error::Error;
use crate::host::{self, Cmd, CmdOutput, Host};
use crate::state::StateDir;
use crate::state::db::Db;
use crate::talk::{self, Change, Place};

const GB: u64 = 1 << 30;
pub const BUNDLE_TAG: &str = "moi-bundle";

/// restic, pointed at the configured repository.
#[derive(Debug, Clone)]
pub struct Restic {
    host: Arc<dyn Host>,
    /// Repository, password and the cloud credentials: handed to restic in its environment only.
    env: Vec<(String, String)>,
}

impl Restic {
    pub fn new(host: &Arc<dyn Host>, offsite: &Offsite) -> Result<Self, Error> {
        let (Some(repository), Some(password)) = (&offsite.repository, &offsite.password) else {
            return Err(Error::Usage(
                "backups have no place off this server yet, so a lost disk loses them too: on this server, `moi cloudflare r2 --backup` makes a bucket for them in Cloudflare R2 (free up to 10 GB) and sets it up".to_string(),
            ));
        };
        let mut env = vec![
            ("RESTIC_REPOSITORY".to_string(), repository.expose().to_string()),
            ("RESTIC_PASSWORD".to_string(), password.expose().to_string()),
        ];
        env.extend(offsite.env.iter().map(|(key, value)| (key.clone(), value.expose().to_string())));
        Ok(Self { host: Arc::clone(host), env })
    }

    /// The repository the backups went to before moi made its own bucket, when it is still on record.
    pub fn previous(host: &Arc<dyn Host>, offsite: &Offsite) -> Option<Self> {
        let previous = offsite.previous.as_ref()?;
        let mut env = vec![
            ("RESTIC_REPOSITORY".to_string(), previous.repository.as_ref()?.expose().to_string()),
            ("RESTIC_PASSWORD".to_string(), previous.password.as_ref()?.expose().to_string()),
        ];
        env.extend(previous.env.iter().map(|(key, value)| (key.clone(), value.expose().to_string())));
        Some(Self { host: Arc::clone(host), env })
    }

    /// The same repository with more in its environment (keys that were asked for).
    #[must_use]
    pub fn with(mut self, env: Vec<(String, String)>) -> Self {
        self.env.extend(env);
        self
    }

    /// With an environment given directly (pulling on a machine that has no configuration yet).
    pub fn with_env(host: &Arc<dyn Host>, env: Vec<(String, String)>) -> Self {
        Self { host: Arc::clone(host), env }
    }

    /// Run `restic <args>`. Uploads can take hours: no timeout unless one is given.
    pub fn run(&self, args: &[&str], timeout: Option<Duration>) -> std::io::Result<CmdOutput> {
        let mut cmd = Cmd::new("restic").args(args.iter().copied());
        for (key, value) in &self.env {
            cmd = cmd.env(key, value);
        }
        // restic keeps a cache below $XDG_CACHE_HOME or $HOME and stops without both. Not every
        // systemd gives a service of root a HOME (Arch's does not): then the cache is moi's own.
        let set = |name: &str| {
            self.env.iter().any(|(key, _)| key == name) || self.host.env(name).is_some_and(|value| !value.is_empty())
        };
        if !set("RESTIC_CACHE_DIR") && !set("XDG_CACHE_HOME") && !set("HOME") {
            cmd = cmd.env("RESTIC_CACHE_DIR", CACHE);
        }
        if let Some(timeout) = timeout {
            cmd = cmd.timeout(timeout);
        }
        self.host.run(&cmd)
    }

    /// `restic restore <snapshot> --target <target>`. restic puts a file's extended attributes
    /// back as the snapshot has them, SELinux's label among them: one the policy of this machine
    /// refuses to set, and one it refuses to take away from a file that had none where it was
    /// backed up (another system), are errors for every such file. Where SELinux is on and restic
    /// stopped over attributes, it is run once more without the labels; the caller gives the tree
    /// the labels of this machine's policy afterwards (`selinux::relabel`).
    pub fn restore(&self, snapshot: &str, target: &str, timeout: Option<Duration>) -> std::io::Result<CmdOutput> {
        let out = self.run(&["restore", snapshot, "--target", target], timeout)?;
        if out.status == 0 || crate::selinux::mode(self.host.as_ref()).is_none() || !out.stderr_str().contains("xattr")
        {
            return Ok(out);
        }
        let again =
            self.run(&["restore", snapshot, "--target", target, "--exclude-xattr", "security.selinux"], timeout)?;
        // a restic from before 0.18 does not know the flag. Its errors were about attributes alone:
        // the files are there, and their labels are the caller's to give in either case
        let said = out.stderr_str();
        let only_attributes = said
            .lines()
            .filter(|line| !line.trim().is_empty() && !line.starts_with("Fatal:"))
            .all(|l| l.contains("xattr"));
        if again.status != 0 && again.stderr_str().contains("unknown flag") && only_attributes {
            return Ok(CmdOutput { status: 0, ..out });
        }
        Ok(again)
    }

    pub fn installed(&self) -> bool {
        self.host
            .run(&Cmd::new("restic").arg("version").timeout(Duration::from_secs(20)))
            .is_ok_and(|out| out.status == 0)
    }
}

/// Where restic's cache is when the process has no home to keep it in.
const CACHE: &str = "/var/cache/moi/restic";

fn setting(db: &Db, key: &str) -> Option<String> {
    db.conn().query_row("SELECT value FROM settings WHERE key = ?1", [key], |r| r.get(0)).ok()
}

fn set(db: &Db, key: &str, value: &str) {
    let _ = db.conn().execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (key, value),
    );
}

/// The off-site step failed; why is in the log already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Failed;

/// Where the off-site copies are, for a change's record: Cloudflare and the bucket's name where it is
/// moi's own bucket in R2, otherwise the repository the configuration names (its address not shown).
pub fn place(db: &Db) -> (Place, String) {
    match crate::cloudflare::r2::Buckets::load(db).backup {
        Some(made) => (Place::Cloudflare, format!("the R2 bucket {}", made.name)),
        None => (Place::Server, "the off-site backup repository".to_string()),
    }
}

/// What the upload needs to know about the run.
#[derive(Debug, Clone)]
pub struct Upload {
    /// The run's dump directory, and every path of the identity set.
    pub paths: Vec<String>,
    /// Paths and patterns restic must skip.
    pub excludes: Vec<String>,
}

/// The off-site step of a backup run. Lines go to `log` (prefixed by the caller); `Err` means the run
/// has failed, with the error already logged.
///
/// An upload that is not due logs [`SKIPPED`] and why: a step that did not run says so.
/// The start of the line that says the upload did not run this time.
pub const SKIPPED: &str = "not this time: ";

/// Why the upload waits: `the last upload was 18 h ago; once a day at most, next after 01:00`.
fn not_this_time(host: &dyn Host, age: i64, min_hours: u64, next: i64) -> String {
    let how_often = if (20..=24).contains(&min_hours) {
        "once a day at most".to_string()
    } else {
        format!("at most once every {min_hours} h")
    };
    let zone = crate::daemon::zone::load(host);
    format!("the last upload was {age} h ago; {how_often}, next after {}", crate::monitors::clock(&zone, next))
}

pub fn run(
    host: &Arc<dyn Host>,
    config: &Config,
    files: &crate::config::Paths,
    state: &StateDir,
    db: &Db,
    upload: &Upload,
    log: &mut dyn FnMut(&str),
) -> Result<(), Failed> {
    let offsite = &config.backup.offsite;
    let fail = |log: &mut dyn FnMut(&str), message: &str| -> Result<(), Failed> {
        log(&format!("ERROR: {message}"));
        Err(Failed)
    };
    let restic = match Restic::new(host, offsite) {
        Ok(restic) => restic,
        Err(e) => return fail(log, &e.to_string()),
    };
    if !restic.installed() {
        let system = crate::system::detect(host.as_ref());
        return fail(log, &crate::system::names::not_installed(&system, crate::system::names::Tool::Restic));
    }
    let now = host::unix_seconds(host.now());
    // ---- 1. never more than one upload per interval, whatever calls this
    let min_hours = offsite.min_interval.as_secs() / 3600;
    if let Some(last) = setting(db, "offsite.last_upload").and_then(|v| v.parse::<i64>().ok()) {
        let age = (now - last).max(0) / 3600;
        let interval = i64::try_from(offsite.min_interval.as_secs()).unwrap_or(i64::MAX);
        if (now - last) < interval {
            log(&format!("{SKIPPED}{}", not_this_time(host.as_ref(), age, min_hours, last.saturating_add(interval))));
            return Ok(());
        }
    }
    // ---- 2. the free tier: real usage of the account, and no upload if it cannot be read
    let guard = &offsite.r2_guard;
    if crate::cloudflare::r2::guarded(config, db) {
        match crate::cloudflare::r2::before_upload(host, config, files, db) {
            Err(why) => return fail(log, &why),
            Ok(view) => {
                let (storage_gb, max_gb) = (view.stored / GB, guard.max_storage.bytes() / GB);
                log(&format!(
                    "R2 usage, last 30 days: Class A {}/{}, Class B {}/{}, storage {storage_gb}/{max_gb} GB",
                    view.class_a, guard.max_class_a, view.class_b, guard.max_class_b
                ));
                if !view.over().is_empty() {
                    return fail(log, "R2 usage past the safety limit, refusing to upload (check the R2 dashboard)");
                }
            }
        }
    }
    // ---- 3. upload: the raw paths, so only what changed is sent
    let exclude_file: PathBuf = state.root().join("staging/restic-excludes");
    let listed = upload.excludes.iter().map(|e| format!("{e}\n")).collect::<String>();
    if host.create_dir_all(&state.root().join("staging"), 0o700).is_err()
        || host.write(&exclude_file, listed.as_bytes(), 0o600).is_err()
    {
        return fail(log, &format!("cannot write {}", exclude_file.display()));
    }
    let _ = restic.run(&["unlock", "--quiet"], Some(Duration::from_secs(120)));
    let pack = (offsite.pack_size.bytes() / (1 << 20)).max(1).to_string();
    let exclude_arg = exclude_file.to_string_lossy().into_owned();
    let mut args = vec![
        "backup",
        "--quiet",
        "--tag",
        offsite.tag.as_str(),
        "--pack-size",
        pack.as_str(),
        "--exclude-file",
        exclude_arg.as_str(),
        "--exclude-caches",
    ];
    args.extend(upload.paths.iter().map(String::as_str));
    let mut attempt = 1;
    let code = loop {
        log(&format!("uploading {} paths (attempt {attempt})", upload.paths.len()));
        let code = restic.run(&args, None).map_or(127, |out| out.status);
        if code == 0 || code == 3 {
            break code;
        }
        if attempt >= 2 {
            return fail(log, &format!("restic backup failed ({code})"));
        }
        attempt += 1;
        log(&format!("backup failed ({code}), retrying in 10 minutes"));
        host.sleep(Duration::from_secs(600));
    };
    if code == 3 {
        log("warning: some files could not be read (snapshot still saved)");
    }
    set(db, "offsite.last_upload", &host::unix_seconds(host.now()).to_string());
    // what this upload holds, as of when it began: the cleanup removes data only once it is here
    crate::clean::held::record(db, now, &upload.paths, &upload.excludes);
    let (place, there) = place(db);
    talk::changed(
        host.as_ref(),
        Change::new(
            place,
            format!("the backups in {there}"),
            "a backup run copies what changed off this server, so that it can be rebuilt elsewhere",
        )
        .before("the snapshots of earlier runs, which stay as they were")
        .after(format!("one more snapshot, of {} paths (tag {})", upload.paths.len(), offsite.tag))
        .undo(format!(
            "none needed: older snapshots are forgotten by the retention (daily {}, weekly {}, monthly {})",
            offsite.keep.daily, offsite.keep.weekly, offsite.keep.monthly
        )),
    );
    super::progress::at(db, super::progress::Step::Check, "copied");
    // ---- 4. retention: forgetting is cheap; pruning rewrites data and happens once a week
    let keep = &offsite.keep;
    let (daily, weekly, monthly) = (keep.daily.to_string(), keep.weekly.to_string(), keep.monthly.to_string());
    let mut forget = vec![
        "forget",
        "--quiet",
        "--tag",
        offsite.tag.as_str(),
        "--keep-daily",
        daily.as_str(),
        "--keep-weekly",
        weekly.as_str(),
        "--keep-monthly",
        monthly.as_str(),
    ];
    let zone = crate::daemon::zone::load(host.as_ref());
    // 1970-01-01 was a Thursday
    let weekday = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"]
        [usize::try_from(zone.to_local(now).div_euclid(86_400).rem_euclid(7)).unwrap_or(0)];
    let ok = |out: std::io::Result<CmdOutput>| out.is_ok_and(|o| o.status == 0);
    if offsite.prune_on.get(..3).is_some_and(|day| day.eq_ignore_ascii_case(weekday)) {
        log("retention + prune");
        forget.push("--prune");
        if !ok(restic.run(&forget, None)) {
            return fail(log, "restic forget/prune failed");
        }
        log(&format!("integrity check (re-reads {} of the data)", offsite.check_subset));
        let subset = format!("--read-data-subset={}", offsite.check_subset);
        if !ok(restic.run(&["check", "--quiet", subset.as_str()], None)) {
            return fail(log, "restic check failed");
        }
    } else if !ok(restic.run(&forget, None)) {
        return fail(log, "restic forget failed");
    }
    // ---- 5. the repository must stay under its ceiling
    let stats = restic.run(&["stats", "--quiet", "--mode", "raw-data", "--json"], Some(Duration::from_secs(600)));
    let bytes = stats
        .ok()
        .and_then(|out| serde_json::from_slice::<Value>(&out.stdout).ok())
        .and_then(|v| v["total_size"].as_u64())
        .unwrap_or(0);
    set(db, crate::clean::held::REPOSITORY, &bytes.to_string());
    log(&format!("repository size: {} MB (limit {} GB)", bytes / (1 << 20), offsite.max_repo.bytes() / GB));
    if bytes >= offsite.max_repo.bytes() {
        return fail(log, "repository near the free tier");
    }
    // ---- 6. what rebuilding the server starts from
    match crate::bundle::push(host, config, state, db, true) {
        Ok(_) => log("state bundle saved"),
        Err(e) => return fail(log, &format!("state bundle not saved: {e}")),
    }
    log("done");
    Ok(())
}

/// Whether a path exists, for building the upload's list.
pub fn existing(host: &dyn Host, paths: impl IntoIterator<Item = String>) -> Vec<String> {
    paths.into_iter().filter(|p| host.exists(Path::new(p))).collect()
}
