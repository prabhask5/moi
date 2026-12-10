//! Setting moi's buckets up: the two questions of `moi init` and `moi cloudflare r2`, the buckets
//! made with the one token, the S3 keys the owner makes by hand once, their trial, and what is then
//! written down (ARCHITECTURE.md § Buckets).
//!
//! Nothing is written into `moi.toml` before the keys wrote and deleted a file in every bucket of
//! moi's. A server that backs up to a bucket moi did not make keeps that bucket untouched and
//! readable until a whole backup is in moi's own and the owner said what becomes of the old one.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use toml::de::{DeTable, DeValue};

use super::{Buckets, Made, OVERVIEW, Old, PRICING, bucket_name, bucket_of, name_refused};
use crate::backup::offsite::Restic;
use crate::cloudflare::{Api, ApiError, text, token};
use crate::config::{Config, ContextShare, Dur, Loaded, Paths, Secret};
use crate::context::share::Bucket;
use crate::error::Error;
use crate::host::Host;
use crate::secret;
use crate::state::StateDir;
use crate::state::db::Db;

const ASK_TIMEOUT: Duration = Duration::from_secs(600);
/// The secrets moi keeps for its buckets. Their names begin with `moi_`, so that none is a name the
/// owner gave the keys of a bucket of their own: those stay what they are.
pub const KEY_ID: &str = "moi_r2_access_key_id";
pub const KEY_SECRET: &str = "moi_r2_secret_access_key";
const ENDPOINT: &str = "moi_r2_endpoint";
const REPOSITORY: &str = "moi_r2_repository";
const PASSWORD: &str = "moi_r2_password";
/// The comment moi writes above the table of the repository the backups went to before.
const PREVIOUS_NOTE: &str = "# The repository this server backed up to before moi made its own bucket: read by `moi restore`,\n# never written to. `moi cloudflare r2` asks what becomes of it.";
const PREVIOUS_HEADER: &str = "[backup.offsite.previous]";

/// The answers that were given as flags. What has none is asked at a terminal.
#[derive(Debug, Clone, Default)]
pub struct Answers {
    /// Back up off this server to R2.
    pub backup: Option<bool>,
    /// Share context through R2.
    pub context: Option<bool>,
    pub backup_bucket: Option<String>,
    pub context_bucket: Option<String>,
    /// A file with the Access Key ID on its first line and the Secret Access Key on its second.
    pub keys_from: Option<PathBuf>,
    /// Ask nothing: what has no flag is a no, and a bucket moi did not make stays.
    pub yes: bool,
    /// Asked by `moi init`, which says one sentence where a command would ask for the token.
    pub from_init: bool,
}

/// Where the off-site copy goes now.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Offsite {
    /// Backups are not switched on: there is nothing to copy off the server yet.
    NoBackup,
    None,
    Mine,
    /// An R2 bucket moi did not make.
    OldBucket(String),
    /// A repository that is not on R2.
    Elsewhere,
}

fn offsite_now(config: &Config, buckets: &Buckets) -> Offsite {
    let offsite = &config.backup.offsite;
    if !config.backup.enabled {
        Offsite::NoBackup
    } else if super::backs_up_to_moi(config, buckets) {
        Offsite::Mine
    } else if !offsite.enabled {
        Offsite::None
    } else {
        match offsite.repository.as_ref().and_then(|r| bucket_of(r.expose())) {
            Some(bucket) => Offsite::OldBucket(bucket),
            None => Offsite::Elsewhere,
        }
    }
}

struct Setup<'a> {
    host: &'a Arc<dyn Host>,
    paths: &'a Paths,
    out: &'a mut dyn Write,
    answers: &'a Answers,
    db: &'a Db,
}

fn usage(message: impl Into<String>) -> Error {
    Error::Usage(message.into())
}

impl Setup<'_> {
    fn say(&mut self, line: &str) {
        let _ = writeln!(self.out, "{line}");
    }

    /// Whether somebody can be asked.
    fn asking(&self) -> bool {
        !self.answers.yes && self.host.at_terminal()
    }

    /// A question whose answer may be shown; `None` when nobody answers.
    fn ask(&self, question: &str) -> Option<String> {
        if !self.asking() {
            return None;
        }
        self.host.ask(question, ASK_TIMEOUT).ok().flatten().map(|a| a.trim().to_string())
    }

    fn yes_no(&self, flag: Option<bool>, question: &str) -> bool {
        flag.unwrap_or_else(|| {
            self.ask(&format!("{question} [y/N] ")).is_some_and(|a| matches!(a.to_lowercase().as_str(), "y" | "yes"))
        })
    }
}

/// What `moi init` shows of this group, and what makes it ask again on a later run: backups that
/// have no copy off the server, or one in a bucket moi did not make and never asked about. Looks
/// only: nothing is made, and Cloudflare is not asked.
pub fn standing(host: &dyn Host, paths: &Paths) -> (Vec<String>, Vec<String>) {
    let (mut set, mut missing) = (Vec::new(), Vec::new());
    let Ok(loaded) = crate::config::load(host, paths) else { return (set, missing) };
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let buckets = match host.exists(&state.db()).then(|| state.open_db(host)) {
        Some(Ok(db)) => Buckets::load(&db),
        _ => Buckets::default(),
    };
    for (role, made) in buckets.made() {
        set.push(format!("{role} in moi's R2 bucket {}", made.name));
    }
    match offsite_now(&loaded.config, &buckets) {
        Offsite::None => missing.push("the backups have no copy off this server".to_string()),
        Offsite::OldBucket(old) if buckets.old.is_none() => {
            missing.push(format!("the backups go to the R2 bucket {old}, which moi did not make"));
        }
        _ => {}
    }
    (set, missing)
}

/// The two questions, and everything a yes to one of them takes. Returns the configuration as it
/// is afterwards.
pub fn group(host: &Arc<dyn Host>, paths: &Paths, out: &mut dyn Write, answers: &Answers) -> Result<Loaded, Error> {
    let mut loaded = crate::config::load(host.as_ref(), paths)?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let mut setup = Setup { host, paths, out, answers, db: &db };
    let mut buckets = Buckets::load(&db);
    let offsite = offsite_now(&loaded.config, &buckets);
    let share = &loaded.config.context.share;
    let shares = share.enabled || crate::context::share::setup::has_section(host.as_ref(), paths);
    let old_waits = buckets.old.as_ref().is_some_and(|old| !old.kept);
    let may_back_up = matches!(offsite, Offsite::None | Offsite::OldBucket(_));
    if !may_back_up && shares && !old_waits {
        if !answers.from_init {
            setup.say(&standing_line(&offsite, &buckets));
        }
        return Ok(loaded);
    }
    // ---- the token: `moi init` only says what comes first, a command asks for it
    let stored = token::stored(host.as_ref(), &loaded);
    let secret = match stored {
        Some(secret) => secret,
        None if answers.from_init || !setup.asking() => {
            let what = "Back up off this server to Cloudflare R2, or share context through it?";
            let first = "moi's Cloudflare token comes first";
            if answers.from_init {
                setup.say(&format!("{what} {first}: `moi cloudflare r2` asks for it and then for these two."));
                return Ok(loaded);
            }
            return Err(usage(format!(
                "{first}, and nobody is here to be asked for it: run `moi cloudflare r2` at a terminal"
            )));
        }
        None => {
            let server = loaded.config.server.name.clone();
            let domain = loaded.config.cloudflare.domain.clone();
            let why = "moi makes its R2 buckets with one Cloudflare API token, which this server does not have yet";
            let Some((secret, trial)) = token::ask(host, paths, &server, domain.as_deref(), why)? else {
                return Err(usage("no Cloudflare API token that works was typed: nothing was changed"));
            };
            let zone = trial.zone.map(|zone| zone.name).or(domain).unwrap_or_default();
            token::write_section(host.as_ref(), paths, &zone).map_err(usage)?;
            loaded = crate::config::load(host.as_ref(), paths)?;
            secret
        }
    };
    // ---- the two questions
    let want_backup = match &offsite {
        Offsite::None => setup.yes_no(
            answers.backup,
            &format!(
                "Back up off this server to Cloudflare R2? moi makes a private bucket in your account for it and refuses to upload before the account reaches Cloudflare's free limits ({PRICING})."
            ),
        ),
        Offsite::OldBucket(old) => setup.yes_no(
            answers.backup,
            &format!(
                "This server backs up to the R2 bucket {old}, which moi did not make. Back up to a bucket of moi's own instead? moi makes it, runs a whole backup into it and reads it back; only then it asks what becomes of {old}."
            ),
        ),
        Offsite::NoBackup if answers.backup == Some(true) => {
            return Err(usage(
                "backups are not switched on on this server ([backup] in moi.toml), and the copy off the server is a part of them: nothing was changed",
            ));
        }
        Offsite::Elsewhere if answers.backup == Some(true) => {
            return Err(usage(
                "this server backs up off-site to a repository that is not on R2: moi leaves it as it is, and nothing was changed",
            ));
        }
        _ => false,
    };
    let want_context = !shares
        && setup.yes_no(
            answers.context,
            "Share context through R2? `moi context share` then gives a link to CONTEXT.md that expires, from a private bucket moi makes.",
        );
    if !want_backup && !want_context && !old_waits {
        return Ok(loaded);
    }
    let api = Api::new(host, secret.clone());
    if want_backup || want_context {
        if want_backup && !Restic::with_env(host, Vec::new()).installed() {
            let system = crate::system::detect(host.as_ref());
            return Err(usage(crate::system::names::not_installed(&system, crate::system::names::Tool::Restic)));
        }
        let account = super::account(&api, &loaded.config, &db).map_err(usage)?;
        setup.switched_on(&api, &account)?;
        // both must fit under the guard's limit while the old bucket is still there
        if let (true, Offsite::OldBucket(old)) = (want_backup, &offsite) {
            let guard = &loaded.config.backup.offsite.r2_guard;
            let view = super::look(host, &api, &secret, &account, guard).map_err(usage)?;
            let copy = view.buckets.get(old).copied().unwrap_or(0);
            if view.stored.saturating_add(copy) >= view.max_storage {
                return Err(usage(format!(
                    "there is no room for a second copy inside the guard's limit: the account stores {}, {old} is {} of it, and the limit is {}. Nothing was changed: this server goes on backing up to {old}",
                    crate::audit::human(view.stored),
                    crate::audit::human(copy),
                    crate::audit::human(view.max_storage)
                )));
            }
        }
        buckets.account.clone_from(&account);
        if want_backup {
            let name = answers.backup_bucket.clone();
            let made = setup.bucket(&api, &account, &loaded.config, "backup", name, "--backup-bucket")?;
            buckets.backup = Some(made);
            buckets.save(&db);
        }
        if want_context {
            let name = answers.context_bucket.clone();
            let made = setup.bucket(&api, &account, &loaded.config, "context", name, "--context-bucket")?;
            buckets.context = Some(made);
            buckets.save(&db);
        }
        let (key_id, key_secret) = setup.keys(&account, &buckets)?;
        // ---- only now is anything written down
        let before = host
            .read_to_string(&paths.config)
            .map_err(|e| Error::host(format!("read {}", paths.config.display()), e))?;
        let mut after = without_guard_token(&before);
        secret::set(host.as_ref(), paths, KEY_ID, key_id.expose())?;
        secret::set(host.as_ref(), paths, KEY_SECRET, key_secret.expose())?;
        if let (true, Some(made)) = (want_context, &buckets.context) {
            secret::set(host.as_ref(), paths, ENDPOINT, &endpoint(host.as_ref(), &account))?;
            after = append(
                &after,
                &format!(
                    "# Written by moi: `moi context share` uses moi's own R2 bucket (`moi cloudflare status`).\n[context.share]\nbucket = {:?}\nregion = \"auto\"\nendpoint = \"secret:{ENDPOINT}\"\naccess_key_id = \"secret:{KEY_ID}\"\nsecret_access_key = \"secret:{KEY_SECRET}\"\n",
                    made.name
                ),
            );
        }
        if let (true, Some(made)) = (want_backup, &buckets.backup) {
            let repository = match host.env("MOI_R2_S3_URL") {
                Some(url) => format!("s3:{url}/{}", made.name),
                None => super::repository(&account, &made.name),
            };
            secret::set(host.as_ref(), paths, REPOSITORY, &repository)?;
            // the password of a repository is made once: a second one would lock moi out of the first
            if crate::config::secret_named(host.as_ref(), paths, PASSWORD).is_none() {
                let random =
                    host.random_bytes(32).map_err(|e| Error::host("cannot get random bytes for the password", e))?;
                secret::set(host.as_ref(), paths, PASSWORD, &crate::context::share::hex(&random))?;
            }
            after = match &offsite {
                Offsite::OldBucket(_) => to_moi_bucket(&after).map_err(usage)?,
                _ => append(
                    &after,
                    &format!(
                        "# Written by moi: the copy off this server goes into moi's own R2 bucket (`moi cloudflare status`).\n[backup.offsite]\nrepository = \"secret:{REPOSITORY}\"\npassword = \"secret:{PASSWORD}\"\nenv = {{ AWS_ACCESS_KEY_ID = \"secret:{KEY_ID}\", AWS_SECRET_ACCESS_KEY = \"secret:{KEY_SECRET}\" }}\n"
                    ),
                ),
            };
            if let Offsite::OldBucket(old) = &offsite {
                buckets.old = Some(Old { bucket: old.clone(), verified: false, kept: false });
            }
        }
        loaded = write_config(host.as_ref(), paths, &before, &after)?;
        buckets.save(&db);
        if want_backup {
            // what the last upload and the last bundle were belongs to the repository before
            db.unset_setting("offsite.last_upload");
            db.unset_setting("bundle.pushed");
            new_repository(host, &loaded.config)?;
            setup.say(&format!(
                "Backups go off this server into {}. Its password was made by moi and is the secret {PASSWORD}: `moi recovery-card` says what to keep somewhere that is not this server.",
                buckets.backup.as_ref().map_or("", |made| made.name.as_str())
            ));
        }
        if want_context {
            setup.say(&format!(
                "`moi context share` gives links from {}.",
                buckets.context.as_ref().map_or("", |made| made.name.as_str())
            ));
        }
    }
    if buckets.old.as_ref().is_some_and(|old| !old.kept) {
        loaded = setup.old_bucket(&api, &state, loaded, &mut buckets)?;
    }
    Ok(loaded)
}

/// How it stands, when there is nothing to ask.
fn standing_line(offsite: &Offsite, buckets: &Buckets) -> String {
    let made: Vec<String> = buckets.made().iter().map(|(role, made)| format!("{} ({role})", made.name)).collect();
    let backup = match offsite {
        Offsite::NoBackup => "backups are not switched on, so there is nothing to copy off this server yet",
        Offsite::Elsewhere => {
            "the copy off this server goes to a repository that is not on R2, which moi leaves as it is"
        }
        _ => "nothing is left to set up",
    };
    if made.is_empty() {
        format!("moi has no R2 buckets: {backup}.")
    } else {
        format!("moi's R2 buckets: {}; {backup} (`moi cloudflare status` shows them).", made.join(", "))
    }
}

impl Setup<'_> {
    /// R2 must be on for the account, and the token allowed to make buckets. An account without R2
    /// is shown the page; at a terminal moi waits and looks again.
    fn switched_on(&mut self, api: &Api, account: &str) -> Result<(), Error> {
        let path = format!("/accounts/{account}/r2/buckets");
        let how = format!(
            "R2 is not switched on for this Cloudflare account, and only you can do that:\n  {OVERVIEW}\nThere, go through Cloudflare's checkout for R2 (Storage & databases → R2 → Overview). What it costs and what is free is on {PRICING}; moi keeps the account under the free limits by refusing uploads before they are reached."
        );
        for attempt in 0.. {
            match api.r2_buckets(account) {
                Ok(_) => break,
                Err(ApiError::R2NotEnabled) if attempt < secret::TRIES && self.asking() => {
                    if self.ask(&format!("{how}\nPress Enter when it is on: ")).is_none() {
                        return Err(usage(format!("{how}\nThen run this again. Nothing was changed.")));
                    }
                }
                Err(ApiError::R2NotEnabled) => {
                    return Err(usage(format!("{how}\nThen run this again. Nothing was changed.")));
                }
                Err(ApiError::Forbidden) => break,
                Err(e) => return Err(usage(format!("Cloudflare cannot be asked for the account's buckets: {e}"))),
            }
        }
        match api.may_write(&path) {
            Ok(true) => Ok(()),
            Ok(false) => Err(usage(format!(
                "the API token lacks {}: add it to the token (Cloudflare dashboard → My Profile → API Tokens → Edit) and run this again. Nothing was changed",
                token::R2.name
            ))),
            Err(e) => Err(usage(format!("Cloudflare cannot be asked what the token may do: {e}"))),
        }
    }

    /// moi's bucket for `role`: the one on record when it is still the one Cloudflare has, else a new
    /// one. A bucket of the wanted name that is not on record is somebody else's and stays as it is:
    /// another name is asked for.
    fn bucket(
        &mut self,
        api: &Api,
        account: &str,
        config: &Config,
        role: &str,
        named: Option<String>,
        flag: &str,
    ) -> Result<Made, Error> {
        let buckets = Buckets::load(self.db);
        let known = if role == "backup" { buckets.backup } else { buckets.context };
        if let Some(known) = known
            && api.r2_bucket(account, &known.name).is_ok_and(|b| text(&b["creation_date"]) == known.created)
        {
            return Ok(known);
        }
        let usual = bucket_name(&config.server.name, role);
        let mut name = named.unwrap_or_else(|| usual.clone());
        let mut tries = 0;
        loop {
            let taken = match name_refused(&name) {
                Some(why) => format!("{name:?} cannot be a bucket's name: {why}."),
                None => match api.r2_bucket(account, &name) {
                    Err(ApiError::NotFound) => match api.create_r2_bucket(account, &name) {
                        Ok(made) => {
                            self.say(&format!("made the bucket {name}"));
                            return Ok(Made { name, created: text(&made["creation_date"]).to_string() });
                        }
                        Err(e) => return Err(usage(format!("the bucket {name} could not be made: {e}"))),
                    },
                    Ok(_) => format!(
                        "The account already has a bucket {name}, and moi did not make it: moi leaves it alone."
                    ),
                    Err(e) => return Err(usage(format!("Cloudflare cannot be asked about the bucket {name}: {e}"))),
                },
            };
            tries += 1;
            let other = format!("{usual}-{}", tries + 1);
            let answer = if tries <= secret::TRIES {
                self.ask(&format!("{taken}\nAnother name for moi's bucket [{other}]: "))
            } else {
                None
            };
            name = match answer {
                Some(typed) if typed.is_empty() => other,
                Some(typed) => typed,
                None => {
                    return Err(usage(format!(
                        "{taken} Give moi's bucket another name with {flag} NAME. No bucket was made"
                    )));
                }
            };
        }
    }

    /// Keys for moi's buckets: the stored ones when they work for every bucket, else asked for (or
    /// read from `--keys-from`) and tried until a pair wrote and deleted a file in each.
    fn keys(&mut self, account: &str, buckets: &Buckets) -> Result<(Secret, Secret), Error> {
        let names: Vec<String> = buckets.made().iter().map(|(_, made)| made.name.clone()).collect();
        let stored = |name: &str| crate::config::secret_named(self.host.as_ref(), self.paths, name);
        let mut why = String::new();
        if let (Some(id), Some(key)) = (stored(KEY_ID), stored(KEY_SECRET)) {
            match try_keys(self.host, account, &names, &id, &key)? {
                None => return Ok((id, key)),
                Some(refused) => why = format!("The keys moi has do not work for every bucket: {refused}.\n"),
            }
        }
        let guide = format!(
            "Keys for the buckets cannot be made with moi's token: this once, you make them.\n  {OVERVIEW}\nThere: Account Details → API Tokens → Manage → Create API token, with\n  Permissions: Object Read & Write\n  Specify bucket(s): only {}\n  TTL: Forever, or the day you choose (moi asks again when they stop working)\nCloudflare shows the Access Key ID and the Secret Access Key once.\n",
            names.join(" and ")
        );
        if let Some(file) = &self.answers.keys_from {
            let content =
                self.host.read_to_string(file).map_err(|e| Error::host(format!("read {}", file.display()), e))?;
            let mut lines = content.lines().map(str::trim).filter(|l| !l.is_empty());
            let (Some(id), Some(key)) = (lines.next(), lines.next()) else {
                return Err(usage(format!(
                    "{} must hold the Access Key ID on its first line and the Secret Access Key on its second",
                    file.display()
                )));
            };
            let (id, key) = (Secret::new(id.to_string()), Secret::new(key.to_string()));
            return match try_keys(self.host, account, &names, &id, &key)? {
                None => Ok((id, key)),
                Some(refused) => Err(usage(format!(
                    "the keys in {} do not work ({refused}): nothing was written to moi.toml",
                    file.display()
                ))),
            };
        }
        if !self.asking() {
            return Err(usage(format!(
                "{why}{guide}Nobody is here to type them: run `moi cloudflare r2` at a terminal, or give them with --keys-from FILE (the Access Key ID on the first line, the Secret Access Key on the second). Nothing was written to moi.toml"
            )));
        }
        let mut said = format!("{why}{guide}");
        for _ in 0..secret::TRIES {
            let typed = |question: &str| {
                secret::ask(self.host.as_ref(), question)
                    .map(Secret::new)
                    .ok_or_else(|| usage("the keys were not typed: nothing was written to moi.toml"))
            };
            let id = typed(&format!("{said}Access Key ID (not shown as you type): "))?;
            let key = typed("Secret Access Key (not shown as you type): ")?;
            match try_keys(self.host, account, &names, &id, &key)? {
                None => return Ok((id, key)),
                Some(refused) => {
                    why = refused;
                    said = format!("These do not work: {why}.\n");
                }
            }
        }
        Err(usage(format!("the keys do not work ({why}): nothing was written to moi.toml")))
    }

    /// The bucket the backups went to before: a whole backup into moi's own and a read of all of it
    /// first, then the question. It is deleted only when its name is typed at a terminal.
    fn old_bucket(
        &mut self,
        api: &Api,
        state: &StateDir,
        loaded: Loaded,
        buckets: &mut Buckets,
    ) -> Result<Loaded, Error> {
        let Some(mut old) = buckets.old.clone() else { return Ok(loaded) };
        let mine = buckets.backup.as_ref().map(|made| made.name.clone()).unwrap_or_default();
        let config = Arc::new(loaded.config.clone());
        if !old.verified {
            let not_yet = |what: &str| {
                usage(format!(
                    "{what}: {} stays as it is, and moi asks about it after a backup that is whole (`moi cloudflare r2`)",
                    old.bucket
                ))
            };
            self.say(&format!("A whole backup into {mine}:"));
            let task = crate::ui::current().task("Backing up into moi's bucket").explain("Everything is uploaded once");
            let report = crate::backup::run::run(self.host, &config, state, self.db, &loaded.masker, &mut |line| {
                let _ = writeln!(self.out, "  {line}");
            });
            let ok = report.as_ref().is_ok_and(|report| report.ok);
            task.end(ok, "the backup did not finish");
            report?;
            if !ok {
                return Err(not_yet("the backup did not finish"));
            }
            // every pack is read back: the download costs nothing at R2, and one request a pack
            let task = crate::ui::current()
                .task("Reading the backup back")
                .explain("Every file of it is downloaded and compared");
            let checked =
                Restic::new(self.host, &config.backup.offsite)?.run(&["check", "--quiet", "--read-data"], None);
            let ok = checked.as_ref().is_ok_and(|out| out.status == 0);
            task.end(ok, "restic check found something wrong");
            if !ok {
                return Err(not_yet("the backup could not be read back from moi's bucket"));
            }
            self.say(&format!("The backup is in {mine} and reads back whole."));
            old.verified = true;
            buckets.old = Some(old.clone());
            buckets.save(self.db);
        }
        let size = token::stored(self.host.as_ref(), &loaded)
            .and_then(|secret| {
                super::usage(self.host, &buckets.account, secret.expose()).ok()?.buckets.get(&old.bucket).copied()
            })
            .map_or_else(|| "an unknown amount".to_string(), crate::audit::human);
        let question = format!(
            "The bucket {} holds {size}: the backups of this server from before today. moi did not make it and no longer writes to it. Deleting it deletes that history; what it stores counts against the account's free limits while it stays.\nType its name to delete it, or press Enter to keep it: ",
            old.bucket
        );
        match self.ask(&question) {
            None => {
                self.say(&format!("{} was kept (`moi cloudflare r2` asks about it at a terminal).", old.bucket));
                Ok(loaded)
            }
            Some(typed) if typed == old.bucket => {
                let deleted = delete_old(self.host, api, &buckets.account, &config, &old.bucket).map_err(usage)?;
                let text = self
                    .host
                    .read_to_string(&self.paths.config)
                    .map_err(|e| Error::host(format!("read {}", self.paths.config.display()), e))?;
                let loaded = write_config(self.host.as_ref(), self.paths, &text, &without_previous(&text))?;
                buckets.old = None;
                buckets.save(self.db);
                self.say(&format!(
                    "{} and the {deleted} objects in it were deleted. Its secrets are still in {}: `moi secret list` shows them as unused, `moi secret unset` removes one.",
                    old.bucket,
                    self.paths.secrets.display()
                ));
                Ok(loaded)
            }
            Some(typed) => {
                if typed.is_empty() {
                    old.kept = true;
                    buckets.old = Some(old.clone());
                    buckets.save(self.db);
                } else {
                    self.say("That is not its name.");
                }
                self.say(&format!("{} was kept: `moi restore` can still read it.", old.bucket));
                Ok(loaded)
            }
        }
    }
}

/// Where the account's buckets are reached (`MOI_R2_S3_URL` overrides it; tests use that).
fn endpoint(host: &dyn Host, account: &str) -> String {
    host.env("MOI_R2_S3_URL").unwrap_or_else(|| super::s3_endpoint(account))
}

/// The bucket as `moi context share` talks to one.
fn s3(host: &dyn Host, account: &str, bucket: &str, id: &Secret, key: &Secret) -> ContextShare {
    ContextShare {
        enabled: true,
        endpoint: Some(Secret::new(endpoint(host, account))),
        bucket: bucket.to_string(),
        region: "auto".to_string(),
        access_key_id: Some(id.clone()),
        secret_access_key: Some(key.clone()),
        default_ttl: Dur::from_secs(3600),
        max_ttl: Dur::from_secs(3600),
        notify: false,
    }
}

/// Write a file into each bucket and delete it again. `Ok(Some(why))`: the keys are at fault;
/// `Err`: the bucket's address was not reached at all, which other keys would not change.
fn try_keys(
    host: &Arc<dyn Host>,
    account: &str,
    names: &[String],
    id: &Secret,
    key: &Secret,
) -> Result<Option<String>, Error> {
    let reason = |e: Error| match e {
        Error::Share(message) => message,
        other => other.to_string(),
    };
    for name in names {
        let share = s3(host.as_ref(), account, name, id, key);
        let bucket = Bucket::new(host, &share)?;
        let random = host.random_bytes(16).map_err(|e| Error::host("cannot get random bytes for the trial", e))?;
        let object = format!("moi-trial-{}", crate::context::share::hex(&random));
        let put = bucket
            .request("PUT", &object, "", &[], b"moi: a trial of the keys, deleted at once\n")
            .map_err(|e| usage(format!("{name}: {}", reason(e))))?;
        if let Err(e) = bucket.expect("writing a file", put) {
            return Ok(Some(format!("{name}: {}", reason(e))));
        }
        if let Err(e) = bucket.delete(&object) {
            return Ok(Some(format!("{name}: {}", reason(e))));
        }
    }
    Ok(None)
}

/// A repository in moi's bucket, when there is none in it yet.
fn new_repository(host: &Arc<dyn Host>, config: &Config) -> Result<(), Error> {
    let restic = Restic::new(host, &config.backup.offsite)?;
    let ran = |args: &[&str]| restic.run(args, Some(Duration::from_secs(300))).is_ok_and(|out| out.status == 0);
    if ran(&["cat", "config"]) || ran(&["init"]) {
        Ok(())
    } else {
        Err(usage(
            "the bucket and its keys are set up, but restic could not start a repository in it: `moi backup` says why",
        ))
    }
}

/// Empty the old bucket with its own keys and delete it. Returns how many objects went.
fn delete_old(host: &Arc<dyn Host>, api: &Api, account: &str, config: &Config, name: &str) -> Result<usize, String> {
    let nothing = |why: String| format!("{name} was not deleted: {why}");
    let previous = config.backup.offsite.previous.as_ref();
    let key = |var: &str| previous.and_then(|p| p.env.get(var)).cloned();
    let (Some(id), Some(secret)) = (key("AWS_ACCESS_KEY_ID"), key("AWS_SECRET_ACCESS_KEY")) else {
        return Err(nothing(
            "its keys are not in [backup.offsite.previous], and a bucket is deleted only when it is empty".to_string(),
        ));
    };
    empty_and_delete(host, api, account, name, &id, &secret)
}

/// `moi uninstall`: one of moi's own buckets, emptied with moi's keys and deleted; its record goes.
/// Returns how many objects went.
///
/// # Errors
/// No token or keys, or Cloudflare refused; what was deleted until then is gone.
pub fn delete_made(host: &Arc<dyn Host>, loaded: &Loaded, db: &Db, name: &str) -> Result<usize, String> {
    let config = &loaded.config;
    let nothing = |why: String| format!("{name} was not deleted: {why}");
    let token =
        config.cloudflare.api_token.clone().ok_or_else(|| nothing("there is no Cloudflare API token".to_string()))?;
    let api = Api::new(host, token);
    let mut buckets = Buckets::load(db);
    let account = if buckets.account.is_empty() { super::account(&api, config, db)? } else { buckets.account.clone() };
    let named = |key| crate::config::secret_named(host.as_ref(), &loaded.paths, key);
    let (Some(id), Some(secret)) = (named(KEY_ID), named(KEY_SECRET)) else {
        return Err(nothing(format!("its keys ({KEY_ID}, {KEY_SECRET}) are not in secrets.toml")));
    };
    let objects = empty_and_delete(host, &api, &account, name, &id, &secret)?;
    for made in [&mut buckets.backup, &mut buckets.context] {
        if made.as_ref().is_some_and(|m| m.name == name) {
            *made = None;
        }
    }
    buckets.save(db);
    Ok(objects)
}

/// Empty a bucket with these keys, then delete it through the API.
fn empty_and_delete(
    host: &Arc<dyn Host>,
    api: &Api,
    account: &str,
    name: &str,
    id: &Secret,
    secret: &Secret,
) -> Result<usize, String> {
    let nothing = |why: String| format!("{name} was not deleted: {why}");
    let share = s3(host.as_ref(), account, name, id, secret);
    let said = |e: Error| match e {
        Error::Share(message) => message,
        other => other.to_string(),
    };
    let bucket = Bucket::new(host, &share).map_err(|e| nothing(said(e)))?;
    let objects = bucket.list_under("").map_err(|e| nothing(said(e)))?;
    let task = crate::ui::current().task("Deleting the old bucket").explain("Every object in it is deleted first");
    for (done, object) in objects.iter().enumerate() {
        if let Err(e) = bucket.delete(object) {
            task.end(false, "an object could not be deleted");
            return Err(format!("{done} of {} objects of {name} were deleted, then: {}", objects.len(), said(e)));
        }
        task.count(done as u64 + 1, objects.len() as u64);
    }
    let deleted = api.delete_r2_bucket(account, name);
    task.end(deleted.is_ok(), "Cloudflare did not delete the bucket");
    deleted.map_err(|e| format!("{name} is empty now, but Cloudflare did not delete it: {e}"))?;
    Ok(objects.len())
}

// ------------------------------------------------------------------------------------------------ moi.toml, as text

fn append(text: &str, block: &str) -> String {
    let gap = match text {
        "" => "",
        t if t.ends_with("\n\n") => "",
        t if t.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    format!("{text}{gap}{block}")
}

/// Write the configuration and load it; a text moi does not accept is taken back.
fn write_config(host: &dyn Host, paths: &Paths, before: &str, after: &str) -> Result<Loaded, Error> {
    let failed = |e| Error::host(format!("write {}", paths.config.display()), e);
    let mode = host.metadata(&paths.config).map_or(0o644, |m| m.mode & 0o777);
    host.write(&paths.config, after.as_bytes(), mode).map_err(failed)?;
    crate::config::load(host, paths).or_else(|e| {
        host.write(&paths.config, before.as_bytes(), mode).map_err(failed)?;
        Err(usage(format!(
            "the buckets and their keys work, but {} would not load with them and was put back: {e}",
            paths.config.display()
        )))
    })
}

fn line_start(text: &str, at: usize) -> usize {
    text[..at].rfind('\n').map_or(0, |i| i + 1)
}

fn line_end(text: &str, at: usize) -> usize {
    text[at..].find('\n').map_or(text.len(), |i| at + i + 1)
}

/// The table at a dotted path.
fn table_at<'a, 'i>(doc: &'a DeTable<'i>, path: &[&str]) -> Option<&'a DeTable<'i>> {
    let mut table = doc;
    for key in path {
        match table.get(*key)?.get_ref() {
            DeValue::Table(inner) => table = inner,
            _ => return None,
        }
    }
    Some(table)
}

/// `moi.toml` without the token the guard once had of its own: each on a line of its own is taken
/// out; written any other way it stays, and loading goes on saying that it is not used.
fn without_guard_token(text: &str) -> String {
    let Ok(doc) = DeTable::parse(text) else { return text.to_string() };
    let Some(guard) = table_at(doc.get_ref(), &["backup", "offsite", "r2_guard"]) else { return text.to_string() };
    let mut cuts: Vec<(usize, usize)> = Vec::new();
    for (key, value) in guard {
        let (start, end) = (line_start(text, key.span().start), line_end(text, value.span().end));
        let alone = text[start..key.span().start].trim().is_empty() && !text[start..end].trim_end().contains('\n');
        if matches!(key.get_ref().as_ref(), "account_id" | "api_token") && alone {
            cuts.push((start, end));
        }
    }
    cuts.sort_unstable();
    let mut out = text.to_string();
    for (start, end) in cuts.into_iter().rev() {
        out.replace_range(start..end, "");
    }
    out
}

/// `[backup.offsite]` pointed at moi's bucket, in place: only the repository, its password and its
/// two keys change, and what they were is kept, word for word, under `[backup.offsite.previous]`.
fn to_moi_bucket(text: &str) -> Result<String, String> {
    let cannot = |what: &str| {
        format!(
            "moi cannot point [backup.offsite] at its own bucket, because {what}. Nothing was written to moi.toml, and this server goes on backing up where it did"
        )
    };
    let doc = DeTable::parse(text).map_err(|_| cannot("moi.toml does not parse"))?;
    let offsite = table_at(doc.get_ref(), &["backup", "offsite"]).ok_or_else(|| cannot("the section is not there"))?;
    let env = table_at(offsite, &["env"]);
    let span = |table: Option<&DeTable<'_>>, key: &str| table?.get(key).map(toml::Spanned::span);
    let wanted = [
        (span(Some(offsite), "repository"), format!("\"secret:{REPOSITORY}\"")),
        (span(Some(offsite), "password"), format!("\"secret:{PASSWORD}\"")),
        (span(env, "AWS_ACCESS_KEY_ID"), format!("\"secret:{KEY_ID}\"")),
        (span(env, "AWS_SECRET_ACCESS_KEY"), format!("\"secret:{KEY_SECRET}\"")),
    ];
    let mut edits = Vec::new();
    for (span, new) in wanted {
        let span = span.ok_or_else(|| {
            cannot(
                "it does not have all of repository, password and env with AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY",
            )
        })?;
        edits.push((span, new));
    }
    let was = |i: usize| &text[edits[i].0.clone()];
    let previous = format!(
        "{PREVIOUS_NOTE}\n{PREVIOUS_HEADER}\nrepository = {}\npassword = {}\nenv = {{ AWS_ACCESS_KEY_ID = {}, AWS_SECRET_ACCESS_KEY = {} }}\n",
        was(0),
        was(1),
        was(2),
        was(3)
    );
    let mut out = text.to_string();
    edits.sort_by_key(|(span, _)| span.start);
    for (span, new) in edits.into_iter().rev() {
        out.replace_range(span, &new);
    }
    Ok(append(&out, &previous))
}

/// `moi.toml` without the table moi wrote for the repository before, and its note.
fn without_previous(text: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in text.lines() {
        let bare = line.trim();
        if bare == PREVIOUS_HEADER {
            inside = true;
            while out.last().is_some_and(|l| PREVIOUS_NOTE.lines().any(|note| note == l.trim())) {
                out.pop();
            }
            continue;
        }
        if inside && bare.starts_with('[') {
            inside = false;
        }
        if !inside {
            out.push(line);
        }
    }
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.join("\n") + "\n"
}
