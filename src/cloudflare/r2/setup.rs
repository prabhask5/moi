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

use super::{Buckets, Made, Old, PRICING, bucket_name, bucket_of, name_refused};
use crate::backup::offsite::Restic;
use crate::cloudflare::{Api, ApiError, text, token};
use crate::config::{Config, ContextShare, Dur, Loaded, Paths, Secret};
use crate::context::share::Bucket;
use crate::error::Error;
use crate::host::Host;
use crate::secret;
use crate::state::StateDir;
use crate::state::db::Db;
use crate::talk::{Change, Place, Question};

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
    /// `moi context share`'s bucket refused its keys and the owner said yes to setting it up again:
    /// the links bucket is set up whatever `[context.share]` says now (4R of QA pass 4).
    pub repair_context: bool,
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
    server: String,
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

    /// A question answered with a line; `None` when nobody answers.
    fn typed(&self, question: &Question) -> Option<String> {
        if !self.asking() {
            return None;
        }
        crate::talk::ask_line(self.host.as_ref(), question)
    }

    /// The flag's answer, else the owner's at a terminal; nobody there is a no.
    fn agreed(&self, flag: Option<bool>, question: &Question) -> bool {
        flag.unwrap_or_else(|| {
            self.asking() && crate::talk::ask_yes_no(self.host.as_ref(), question, false) == Some(true)
        })
    }

    /// Record a change.
    fn changed(&self, change: Change) {
        crate::talk::changed(self.host.as_ref(), change);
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
    let mut setup = Setup { server: loaded.config.server.name.clone(), host, paths, out, answers, db: &db };
    let mut buckets = Buckets::load(&db);
    let offsite = offsite_now(&loaded.config, &buckets);
    let share = &loaded.config.context.share;
    let shares =
        !answers.repair_context && (share.enabled || crate::context::share::setup::has_section(host.as_ref(), paths));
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
            if answers.from_init {
                setup.say(
                    "A copy of the backups off this server, and links to its description for AI chats, are kept in Cloudflare R2, which moi reaches with a Cloudflare API token it does not have yet: `moi cloudflare r2` on this server asks for the token, shows how to make it, then asks about these two. Nothing was changed.",
                );
                return Ok(loaded);
            }
            return Err(usage(
                "moi's R2 buckets are made with a Cloudflare API token, which moi does not have yet, and nobody is at a terminal to be asked for it. Nothing was changed: run `moi cloudflare r2` at a terminal on this server",
            ));
        }
        None => {
            let server = loaded.config.server.name.clone();
            let domain = loaded.config.cloudflare.domain.clone();
            let why = "moi makes its R2 buckets with a Cloudflare API token, which this server does not have yet";
            let Some((secret, trial)) =
                token::request_for(host, paths, &server, domain.as_deref(), why, &[token::Scope::R2])?
            else {
                return Err(usage(
                    "no Cloudflare API token that works was typed, so nothing was changed: `moi cloudflare r2` asks again",
                ));
            };
            let zone = trial.zone.map(|zone| zone.name).or(domain).unwrap_or_default();
            token::write_section(host.as_ref(), paths, Some(&zone)).map_err(usage)?;
            loaded = crate::config::load(host.as_ref(), paths)?;
            secret
        }
    };
    // ---- the two questions
    let server = loaded.config.server.name.clone();
    let backup_bucket = answers.backup_bucket.clone().unwrap_or_else(|| bucket_name(&server, "backup"));
    let context_bucket = answers.context_bucket.clone().unwrap_or_else(|| bucket_name(&server, "context"));
    let want_backup = match &offsite {
        Offsite::None => setup.agreed(
            answers.backup,
            &Question::yes_no(
                "A copy of the backups off this server, in Cloudflare R2",
                "Copy the backups there?",
                "the backups stay on this server only; `moi cloudflare r2` asks again.",
            )
            .now(format!(
                "the backups of this server are kept in {} on this server only: a broken disk or a lost server takes them with it.",
                loaded.config.backup.local_dir.as_deref().unwrap_or("the backup directory")
            ))
            .yes(format!(
                "moi makes the private bucket {backup_bucket} in your Cloudflare account and copies every backup there with restic, encrypted with a password moi makes. Uploads are refused before the account reaches Cloudflare's free limits ({PRICING})."
            ))
            .undo("`moi uninstall` asks, one by one, whether the bucket and what is in it go."),
        ),
        Offsite::OldBucket(old) => setup.agreed(
            answers.backup,
            &Question::yes_no(
                format!("The copy of the backups off this server, in the R2 bucket {old}"),
                "Copy them into a bucket of moi's own instead?",
                format!("the backups go on into {old}, as now."),
            )
            .now(format!("the backups are copied into {old}, which moi did not make."))
            .yes(format!(
                "moi makes its own bucket {backup_bucket}, runs a whole backup into it and reads all of it back; only then does it ask what becomes of {old} (kept unless you type its name). [backup.offsite] in {} then points at {backup_bucket}.",
                paths.config.display()
            ))
            .undo(format!(
                "{}: it puts {} back as it was, with [backup.offsite] as it said before",
                crate::undo::LISTED,
                paths.config.display()
            )),
        ),
        Offsite::NoBackup if answers.backup == Some(true) => {
            return Err(usage(
                "backups are not switched on on this server, and the copy off the server is a copy of them, so nothing was changed: `moi init backup` switches them on",
            ));
        }
        Offsite::Elsewhere if answers.backup == Some(true) => {
            return Err(usage(
                "this server already copies its backups off-site, to a repository that is not on Cloudflare R2 ([backup.offsite] in moi.toml): moi leaves it as it is, and nothing was changed",
            ));
        }
        _ => false,
    };
    let want_context = answers.repair_context
        || !shares && setup.agreed(
            answers.context,
            &Question::yes_no(
                "Links to this server's description for AI chats (`moi context share`)",
                "Make the bucket for them?",
                "`moi context share` stays off; `moi cloudflare r2` asks again.",
            )
            .now("moi writes CONTEXT.md, the description of this server for AI assistants, on this server only.")
            .yes(format!(
                "moi makes the private bucket {context_bucket}; `moi context share` then uploads CONTEXT.md there and gives a link that expires (in an hour unless you say otherwise), to paste into an AI chat."
            ))
            .undo("`moi uninstall` asks, one by one, whether the bucket goes."),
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
                    "there is no room for a second copy within the limit moi keeps under Cloudflare's free amount: the account stores {}, {old} is {} of it, and the limit is {}. Nothing was changed: this server goes on backing up to {old}",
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
        // what [context.share] held before this run, read before anything is written (5N of QA pass 5:
        // the before was read after the write, and named the new bucket)
        let share_before =
            (!loaded.config.context.share.bucket.is_empty()).then(|| loaded.config.context.share.bucket.clone());
        // each key replaced is kept in the archive, its undo the `moi secret set --from-file` that puts
        // it back (5N: the old keys the backup used were lost, and the undo would have unset them)
        let keys_why = "the S3 keys you made wrote and deleted a file in every bucket of moi's";
        secret::set(host.as_ref(), paths, KEY_ID, key_id.expose(), keys_why)?;
        secret::set(host.as_ref(), paths, KEY_SECRET, key_secret.expose(), keys_why)?;
        if let (true, Some(made)) = (want_context, &buckets.context) {
            secret::set(
                host.as_ref(),
                paths,
                ENDPOINT,
                &endpoint(host.as_ref(), &account),
                "the address of the account's R2, for `moi context share`",
            )?;
            // the section whose bucket refused its keys is replaced, never written twice
            after = append(
                &crate::context::share::setup::without_section(&after),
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
            secret::set(
                host.as_ref(),
                paths,
                REPOSITORY,
                &repository,
                "the copy off this server goes into moi's own R2 bucket",
            )?;
            // the password of a repository is made once: a second one would lock moi out of the first
            if crate::config::secret_named(host.as_ref(), paths, PASSWORD).is_none() {
                let random =
                    host.random_bytes(32).map_err(|e| Error::host("cannot get random bytes for the password", e))?;
                secret::set(
                    host.as_ref(),
                    paths,
                    PASSWORD,
                    &crate::context::share::hex(&random),
                    "a new backup repository needs a password, made at random here",
                )?;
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
        let config_back =
            crate::undo::keep_copy(host.as_ref(), &crate::undo::archive(host.as_ref(), paths), &paths.config);
        loaded = write_config(host.as_ref(), paths, &before, &after)?;
        let mut sections = Vec::new();
        if want_backup {
            sections.push("[backup.offsite] (the copy off this server goes into moi's bucket)");
        }
        if want_context {
            sections.push("[context.share] (`moi context share` uses moi's bucket)");
        }
        setup.changed(
            Change::new(
                Place::Server,
                format!("{} in {}", sections.join(" and "), paths.config.display()),
                "you said yes to moi's R2 buckets",
            )
            .before(if matches!(offsite, Offsite::OldBucket(_)) && want_backup {
                "the backups went to the bucket moi did not make (kept under [backup.offsite.previous])".to_string()
            } else if let (true, Some(bucket)) = (want_context, &share_before) {
                if answers.repair_context {
                    format!("[context.share] with the bucket {bucket}, which refused its keys")
                } else {
                    format!("[context.share] with the bucket {bucket}")
                }
            } else {
                "not there".to_string()
            })
            .after("moi's buckets, with the keys above")
            .undo(config_back),
        );
        buckets.save(&db);
        if want_backup {
            // what the last upload and the last bundle were belongs to the repository before
            db.unset_setting("offsite.last_upload");
            db.unset_setting("bundle.pushed");
            new_repository(host, &loaded.config)?;
            setup.say(&format!(
                "From the next backup on, a copy goes off this server into {}. Its password was made by moi and is kept as the secret {PASSWORD}: without it the copy cannot be read, so `moi recovery-card` shows what to keep somewhere that is not this server.",
                buckets.backup.as_ref().map_or("", |made| made.name.as_str())
            ));
        }
        if want_context {
            setup.say(&format!(
                "`moi context share` now gives a link to this server's description that expires, from {}.",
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
        Offsite::NoBackup => {
            "backups are not switched on, so there is nothing to copy off this server yet (`moi init backup` switches them on)"
        }
        Offsite::Elsewhere => {
            "the copy of the backups off this server goes to a repository that is not on R2, which moi leaves as it is"
        }
        _ => "nothing is left to set up",
    };
    if made.is_empty() {
        format!("moi has no R2 buckets, and nothing was changed: {backup}.")
    } else {
        format!(
            "moi's R2 buckets: {}; {backup}. Nothing was changed (`moi cloudflare status` shows how they stand).",
            made.join(", ")
        )
    }
}

impl Setup<'_> {
    /// R2 must be on for the account, and the token allowed to make buckets. An account without R2
    /// is shown the page; at a terminal moi waits and looks again.
    fn switched_on(&mut self, api: &Api, account: &str) -> Result<(), Error> {
        let path = format!("/accounts/{account}/r2/buckets");
        let how = super::switch_on().render(crate::talk::width());
        for attempt in 0.. {
            let task = crate::ui::current().task("Asking Cloudflare for the account's buckets");
            let buckets = api.r2_buckets(account);
            task.end(!matches!(buckets, Err(ApiError::Unreachable(_))), "Cloudflare did not answer");
            match buckets {
                Ok(_) => break,
                Err(ApiError::R2NotEnabled) if attempt < secret::TRIES && self.asking() => {
                    let question = Question::text(
                        "R2 for your Cloudflare account",
                        format!("{how}Press Enter when R2 is on (`stop` stops here):"),
                        "moi asks Cloudflare again.",
                    )
                    .now("R2, where moi keeps its buckets, is not switched on for this Cloudflare account, and only you can switch it on.")
                    .yes("anything typed stops here, and nothing is changed.");
                    if self.typed(&question).is_none_or(|a| !a.is_empty()) {
                        return Err(usage(format!(
                            "R2 is not switched on for this Cloudflare account, and only you can switch it on, so nothing was changed.\n{how}"
                        )));
                    }
                }
                Err(ApiError::R2NotEnabled) => {
                    return Err(usage(format!(
                        "R2 is not switched on for this Cloudflare account, and only you can switch it on, so nothing was changed.\n{how}"
                    )));
                }
                Err(ApiError::Forbidden) => break,
                Err(e) => return Err(usage(format!("Cloudflare cannot be asked for the account's buckets: {e}"))),
            }
        }
        match api.may_write(&path) {
            Ok(true) => Ok(()),
            Ok(false) => {
                let which =
                    format!("moi's token (made from moi's link it is called \u{201c}moi ({})\u{201d})", self.server);
                let steps =
                    token::add_permissions_for(&self.server, &which, &[token::R2.name], None, &[token::Scope::R2]);
                Err(usage(format!(
                    "the API token lacks {}, so it cannot make buckets. Nothing was changed.\n{}Then run `moi cloudflare r2` again: moi tries the token again",
                    token::R2.name,
                    steps.render(crate::talk::width())
                )))
            }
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
                    Err(ApiError::NotFound) => match make_bucket(api, account, &name) {
                        Ok(made) => {
                            self.changed(
                                Change::new(
                                    Place::Cloudflare,
                                    format!("R2 bucket {name}"),
                                    format!("you said yes to moi's {role} bucket"),
                                )
                                .before("not there: Cloudflare has no bucket of that name")
                                .after("made, private, empty")
                                .undo("`moi uninstall` asks whether it goes, with its size"),
                            );
                            return Ok(Made { name, created: text(&made["creation_date"]).to_string() });
                        }
                        Err(e) => return Err(usage(format!("the bucket {name} could not be made: {e}"))),
                    },
                    Ok(_) => format!(
                        "The account already has a bucket called {name}, and moi did not make it: moi leaves it and what is in it alone."
                    ),
                    Err(e) => return Err(usage(format!("Cloudflare cannot be asked about the bucket {name}: {e}"))),
                },
            };
            tries += 1;
            let other = format!("{usual}-{}", tries + 1);
            let answer = if tries <= secret::TRIES {
                let question =
                    Question::text(format!("A name for moi's {role} bucket"), "Its name:", format!("it is {other}."))
                        .now(taken.clone())
                        .yes(
                            "moi makes its bucket with that name (lower-case letters, digits and -, 3 to 63 of them).",
                        );
                self.typed(&question)
            } else {
                None
            };
            name = match answer {
                Some(typed) if typed.is_empty() => other,
                Some(typed) => typed,
                None => {
                    return Err(usage(format!(
                        "{taken} No bucket was made: give moi's bucket another name with {flag} NAME"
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
        let guide = super::key_steps(&names.join(" and "));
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
                "{why}{guide}Nobody is at a terminal to type them, so nothing was written to moi.toml: run `moi cloudflare r2` at a terminal on this server, or give them with --keys-from FILE (the Access Key ID on the first line, the Secret Access Key on the second)"
            )));
        }
        let not_typed =
            || usage("the keys were not typed, so nothing was written to moi.toml: `moi cloudflare r2` asks again");
        let mut said = why.trim_end().to_string();
        for _ in 0..secret::TRIES {
            let mut question = Question::text(
                format!("The S3 keys of {}", names.join(" and ")),
                format!("{guide}Access Key ID:"),
                "nothing is written to moi.toml, and the buckets stay empty.",
            )
            .yes(format!(
                "moi asks for the Secret Access Key next, tries the pair on every bucket, and keeps them as the secrets {KEY_ID} and {KEY_SECRET} in {}.",
                self.paths.secrets.display()
            ));
            if !said.is_empty() {
                question = question.now(said.clone());
            }
            let id = self.typed(&question).filter(|a| !a.is_empty()).map(Secret::new).ok_or_else(not_typed)?;
            let question = Question::secret("Its Secret Access Key", "Secret Access Key:", "nothing is written to moi.toml.")
                .yes("moi writes a small file into each bucket with the pair and deletes it again; only then does it keep them.");
            let key = self.typed(&question).filter(|a| !a.is_empty()).map(Secret::new).ok_or_else(not_typed)?;
            let task = crate::ui::current().task("Trying the keys on every bucket");
            let tried = try_keys(self.host, account, &names, &id, &key)?;
            task.end(tried.is_none(), "a bucket refused them");
            match tried {
                None => return Ok((id, key)),
                Some(refused) => {
                    why = refused;
                    said = format!("These do not work: {why}.");
                }
            }
        }
        Err(usage(format!(
            "the keys do not work ({why}), so nothing was written to moi.toml: make them again as above, then `moi cloudflare r2`"
        )))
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
            self.say(&format!(
                "A whole backup into {mine} first, then all of it is read back; only then is {} asked about:",
                old.bucket
            ));
            let task = crate::ui::current().task("Backing up into moi's bucket").explain("Everything is uploaded once");
            let report = crate::backup::run::run(
                self.host,
                &config,
                &loaded.paths,
                state,
                self.db,
                &loaded.masker,
                &mut |line| {
                    let _ = writeln!(self.out, "  {line}");
                },
            );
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
        let question = Question::text(
            format!("The old bucket {}", old.bucket),
            format!("Type its name, \"{}\", to delete it (Enter keeps it):", old.bucket),
            format!(
                "{} is kept: `moi restore` can still read it, and what it holds counts against the account's free limits while it stays.",
                old.bucket
            ),
        )
        .now(format!(
            "{} holds {size}: the backups of this server from before today. moi did not make it and no longer writes to it; the backups now go into {mine}.",
            old.bucket
        ))
        .yes(format!(
            "{} and everything in it are deleted (with its own keys), and [backup.offsite.previous] goes from moi.toml. That history of backups is gone.",
            old.bucket
        ))
        .undo("none: a deleted bucket cannot be brought back.");
        // another answer than its name is not a no: asked once more, saying what was asked for
        let mut answer = self.typed(&question);
        if let Some(wrong) = answer.clone().filter(|a| !a.is_empty() && a != &old.bucket) {
            answer = self.typed(&crate::typed::again(&question, &wrong, &old.bucket));
        }
        match answer {
            None => {
                self.say(&format!(
                    "{} was kept, and nothing was changed: `moi cloudflare r2` at a terminal asks about it again.",
                    old.bucket
                ));
                Ok(loaded)
            }
            Some(typed) if typed == old.bucket => {
                let deleted = delete_old(self.host, api, &buckets.account, &config, &old.bucket).map_err(usage)?;
                let text = self
                    .host
                    .read_to_string(&self.paths.config)
                    .map_err(|e| Error::host(format!("read {}", self.paths.config.display()), e))?;
                let loaded = write_config(self.host.as_ref(), self.paths, &text, &without_previous(&text))?;
                let back = crate::undo::keep_text(
                    self.host.as_ref(),
                    &crate::undo::archive(self.host.as_ref(), self.paths),
                    &self.paths.config,
                    &text,
                );
                buckets.old = None;
                buckets.save(self.db);
                self.changed(
                    Change::new(
                        Place::Cloudflare,
                        format!("R2 bucket {}", old.bucket),
                        "you typed its name to delete it",
                    )
                    .before(format!("{size} in {deleted} objects: the backups from before moi's bucket"))
                    .undo("none: a deleted bucket cannot be brought back; you typed its name for it"),
                );
                self.changed(
                    Change::new(
                        Place::Server,
                        format!("[backup.offsite.previous] in {}", self.paths.config.display()),
                        format!("it described {}, which is gone", old.bucket),
                    )
                    .before(format!("the repository in {}", old.bucket))
                    .undo(back),
                );
                self.say(&format!(
                    "Its keys are still among the secrets in {}: `moi secret list` shows them as unused, and the daily cleanup removes them, their values kept in moi's archive.",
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
                    self.say(&format!("That is not its name ({}), so nothing was deleted.", old.bucket));
                }
                self.say(&format!("{} was kept: `moi restore` can still read it.", old.bucket));
                Ok(loaded)
            }
        }
    }
}

/// Where the account's buckets are reached (`MOI_R2_S3_URL` overrides it; tests use that).
/// Make a bucket, shown while Cloudflare makes it.
fn make_bucket(api: &Api, account: &str, name: &str) -> Result<serde_json::Value, ApiError> {
    let task = crate::ui::current().task(&format!("Making the bucket {name}"));
    let made = api.create_r2_bucket(account, name);
    task.end(made.is_ok(), "Cloudflare did not make it");
    made
}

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
        token::stored(host.as_ref(), loaded).ok_or_else(|| nothing("there is no Cloudflare API token".to_string()))?;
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
