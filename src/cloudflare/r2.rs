//! moi's R2 buckets, and the guard that keeps the account inside Cloudflare's free limits
//! (ARCHITECTURE.md § Buckets).
//!
//! moi makes one bucket for the backups and one for `moi context share`, records each with the
//! day Cloudflare says it was made, and touches no other bucket: a bucket whose name looks like
//! moi's and is not on record is somebody else's. The guard asks Cloudflare's analytics with the one
//! token how much the whole account used, and an upload that cannot be shown to be inside the limits
//! does not happen.

pub mod setup;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::{Api, ApiError, Piece, Report, text};
use crate::config::{Config, R2Guard, Secret};
use crate::host::{self, Host};
use crate::net::Client;
use crate::state::db::Db;
use crate::talk::Steps;

/// What the address of an R2 account's S3 API ends in.
pub const S3_SUFFIX: &str = ".r2.cloudflarestorage.com";
/// Cloudflare's own words on what R2 costs and what is free: linked, never repeated.
pub const PRICING: &str = "https://developers.cloudflare.com/r2/pricing/";
/// The page of the dashboard where R2 is switched on, and from where its S3 keys are made.
pub const OVERVIEW: &str = "https://dash.cloudflare.com/?to=/:account/r2/overview";

/// How the owner makes S3 keys for `buckets` at Cloudflare, step by step, in one wording wherever
/// moi asks for them: the page, the button, every setting, what Cloudflare then shows, and how moi
/// tries them (Cloudflare's R2 documentation, "Authentication": developers.cloudflare.com/r2/api/tokens/).
pub fn keys(buckets: &str) -> Steps {
    Steps::new(
        format!("At Cloudflare: S3 keys for {buckets}"),
        "moi writes a small file into each bucket with the keys and deletes it again; only then does it keep them.",
        "moi says which bucket refused them and asks again: check that the token's permission is Object Read & Write and that every bucket above is among its buckets, or make another token the same way.",
    )
    .why("the API token can make buckets, but not the keys that read and write what is in them: Cloudflare makes those only on its page. You make them this once; moi asks again only when they stop working.")
    .open("Storage & databases → R2 → Overview", OVERVIEW)
    .step("Under Account Details, click Manage next to API Tokens (on some pages it is one button: Manage API tokens).")
    .step("Click Create Account API token (it stays valid until you revoke it; a User API token stops working if your user ever leaves the account).")
    .step(format!(
        "Token name: moi. Permissions: Object Read & Write. Scope it to these buckets only: {buckets}. Leave it without an end date (it then lasts until you revoke it), or choose one."
    ))
    .careful(
        "Click Create Account API token. Cloudflare then shows the Access Key ID and the Secret Access Key.",
        "the Secret Access Key is shown only this once: copy both now. If it is lost, delete that token on the same page and make another.",
    )
}

/// [`keys`], as text.
pub fn key_steps(buckets: &str) -> String {
    keys(buckets).render(crate::talk::width())
}

/// How the owner switches R2 on for the account, which only they can do.
pub fn switch_on() -> Steps {
    Steps::new(
        "At Cloudflare: switch R2 on for your account",
        "moi asks Cloudflare for the account's buckets again: when you press Enter, where moi waits for you, or else when `sudo moi cloudflare r2` runs again.",
        "Cloudflare can take a minute: try once more. If R2 is still off, open the page again and check that the checkout finished.",
    )
    .why("moi keeps its buckets in R2, Cloudflare's storage, and Cloudflare wants each account to switch it on once; moi refuses uploads before the account reaches the free limits.")
    .at("What is free and what costs, on Cloudflare's own page:", PRICING)
    .open("Storage & databases → R2 → Overview", OVERVIEW)
    .step("On a phone it is easier to type dash.cloudflare.com, sign in, and choose Storage & databases → R2 → Overview in its menu.")
    .step("Go through Cloudflare's checkout for R2: it adds the R2 subscription to the account (it may ask for a payment method even when you stay within the free amount).")
}

const GRAPHQL_URL: &str = "https://api.cloudflare.com/client/v4/graphql";
/// The setting in `moi.db` that says which buckets are moi's.
const RECORD: &str = "cloudflare.r2";
/// The setting that holds what the last look at the usage found, for the screen.
const STANDING: &str = "cloudflare.r2.standing";
/// From this share of a limit on, the screen says that it is close.
const CLOSE_PERCENT: u64 = 80;
/// Operations Cloudflare bills as Class A …
const CLASS_A: [&str; 16] = [
    "ListBuckets",
    "PutBucket",
    "ListObjects",
    "ListObjectsV2",
    "PutObject",
    "CopyObject",
    "CreateMultipartUpload",
    "UploadPart",
    "UploadPartCopy",
    "CompleteMultipartUpload",
    "ListMultipartUploads",
    "ListParts",
    "PutBucketEncryption",
    "PutBucketCors",
    "PutBucketLifecycleConfiguration",
    "LifecycleStorageTierTransition",
];
/// … and the ones that are free. Everything else is Class B.
const FREE: [&str; 4] = ["DeleteObject", "DeleteObjects", "DeleteBucket", "AbortMultipartUpload"];
/// The query of `offsite-backup.sh`, verbatim.
const USAGE_QUERY: &str = "query($a:String!,$s:Time!,$e:Time!){viewer{accounts(filter:{accountTag:$a}){
     ops:r2OperationsAdaptiveGroups(limit:10000,filter:{datetime_geq:$s,datetime_leq:$e}){sum{requests} dimensions{actionType}}
     sto:r2StorageAdaptiveGroups(limit:10000,filter:{datetime_geq:$s,datetime_leq:$e}){max{payloadSize metadataSize} dimensions{bucketName}}
  }}}";

// ------------------------------------------------------------------------------------------------ the record

/// A bucket moi made: its name, and when Cloudflare says it was made. A bucket of the same name
/// made at another time is not this one.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Made {
    pub name: String,
    pub created: String,
}

/// The bucket the backups went to before moi made its own. It is not moi's.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Old {
    pub bucket: String,
    /// A whole backup went into moi's bucket and was read back.
    pub verified: bool,
    /// The owner said at a terminal that it stays.
    pub kept: bool,
}

/// Which buckets are moi's, in `moi.db`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Buckets {
    pub account: String,
    pub backup: Option<Made>,
    pub context: Option<Made>,
    pub old: Option<Old>,
}

impl Buckets {
    pub fn load(db: &Db) -> Self {
        db.setting(RECORD).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
    }

    pub fn save(&self, db: &Db) {
        if *self == Self::default() {
            db.unset_setting(RECORD);
        } else {
            db.set_setting(RECORD, &serde_json::to_string(self).unwrap_or_default());
        }
    }

    /// moi's buckets with what each is for.
    pub fn made(&self) -> Vec<(&'static str, &Made)> {
        [("backups", &self.backup), ("context share", &self.context)]
            .into_iter()
            .filter_map(|(role, made)| Some((role, made.as_ref()?)))
            .collect()
    }
}

/// The name moi gives a bucket of this server: `moi-<server>-<role>`, inside what Cloudflare takes
/// (lowercase letters, digits and hyphens, 3 to 63 characters, no hyphen at either end).
pub fn bucket_name(server: &str, role: &str) -> String {
    let mut clean = String::new();
    for c in server.to_lowercase().chars() {
        match c {
            'a'..='z' | '0'..='9' => clean.push(c),
            _ if !clean.ends_with('-') => clean.push('-'),
            _ => {}
        }
    }
    let room = 63 - "moi--".len() - role.len();
    let clean: String = clean.trim_matches('-').chars().take(room).collect();
    let clean = clean.trim_end_matches('-');
    format!("moi-{}-{role}", if clean.is_empty() { "server" } else { clean })
}

/// What is wrong with a bucket name, in Cloudflare's rules.
pub fn name_refused(name: &str) -> Option<&'static str> {
    let allowed = |c: char| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-';
    if !(3..=63).contains(&name.len()) {
        Some("a bucket name has 3 to 63 characters")
    } else if !name.chars().all(allowed) || name.starts_with('-') || name.ends_with('-') {
        Some("a bucket name has only lowercase letters, digits and hyphens, and no hyphen at either end")
    } else {
        None
    }
}

/// The S3 address of an account's buckets.
pub fn s3_endpoint(account: &str) -> String {
    format!("https://{}{S3_SUFFIX}", account.to_lowercase())
}

/// The restic repository that is a bucket of an account.
pub fn repository(account: &str, bucket: &str) -> String {
    format!("s3:{}/{bucket}", s3_endpoint(account))
}

/// The bucket of a restic repository on R2 (`s3:https://<account>.r2.cloudflarestorage.com/<bucket>[/path]`).
pub fn bucket_of(repository: &str) -> Option<String> {
    let address = repository.strip_prefix("s3:")?;
    let address = address.split_once("://").map_or(address, |(_, rest)| rest);
    let (authority, path) = address.split_once('/')?;
    let bucket = path.split('/').next().unwrap_or_default();
    (authority.ends_with(S3_SUFFIX) && !bucket.is_empty()).then(|| bucket.to_string())
}

/// Whether the configured repository is the backups' bucket moi made.
pub fn backs_up_to_moi(config: &Config, buckets: &Buckets) -> bool {
    let configured = config.backup.offsite.repository.as_ref().and_then(|r| bucket_of(r.expose()));
    configured.is_some() && configured == buckets.backup.as_ref().map(|made| made.name.clone())
}

/// The account moi's buckets are in: the one on record, else the one of moi's other pieces, else
/// the one of the domain's zone, else the first the token sees.
pub fn account(api: &Api, config: &Config, db: &Db) -> Result<String, String> {
    let known = [Buckets::load(db).account, super::pieces::Pieces::load(db).account];
    if let Some(known) = known.into_iter().find(|id| !id.is_empty()) {
        return Ok(known);
    }
    let said = |e: ApiError| format!("Cloudflare cannot be asked which account this is: {e}");
    let zone = match config.cloudflare.domain.as_deref() {
        Some(domain) => api.zone(domain),
        None => api.zones().map(|zones| zones.into_iter().next()),
    };
    match zone {
        Ok(Some(zone)) if !zone.account.is_empty() => Ok(zone.account),
        Ok(_) | Err(ApiError::Forbidden) => {
            api.first_account().map_err(said)?.ok_or_else(|| "the API token sees no Cloudflare account".to_string())
        }
        Err(e) => Err(said(e)),
    }
}

// ------------------------------------------------------------------------------------------------ usage

/// What the whole account used in the last 30 days.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Usage {
    pub class_a: u64,
    pub class_b: u64,
    /// Per bucket, the largest size seen in the period.
    pub buckets: BTreeMap<String, u64>,
}

impl Usage {
    pub fn stored(&self) -> u64 {
        self.buckets.values().sum()
    }
}

/// Real usage of the whole R2 account over the last 30 days, from Cloudflare's analytics.
pub fn usage(host: &Arc<dyn Host>, account: &str, token: &str) -> Result<Usage, String> {
    let now = host.now();
    let since = now - Duration::from_secs(30 * 86_400);
    let body = json!({ "query": USAGE_QUERY, "variables": { "a": account, "s": host::format_rfc3339(since), "e": host::format_rfc3339(now) } }).to_string();
    let url = host.env("MOI_CF_GRAPHQL_URL").unwrap_or_else(|| GRAPHQL_URL.to_string());
    let headers = [
        ("Authorization".to_string(), format!("Bearer {token}")),
        ("Content-Type".to_string(), "application/json".to_string()),
    ];
    let unreadable = || "cannot read R2 usage from Cloudflare (refusing to upload)".to_string();
    let response = Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(30))
        .send("POST", &url, &headers, Some(body.as_bytes()))
        .map_err(|_| unreadable())?;
    if !response.is_success() {
        return Err(unreadable());
    }
    let answer: Value = serde_json::from_slice(&response.body).map_err(|_| unreadable())?;
    let account = &answer["data"]["viewer"]["accounts"][0];
    if !answer["errors"].is_null() || account.is_null() {
        let errors: String = answer["errors"].to_string().chars().take(300).collect();
        return Err(format!("R2 usage query failed (refusing to upload): {errors}"));
    }
    let mut usage = Usage::default();
    for group in account["ops"].as_array().into_iter().flatten() {
        let action = group["dimensions"]["actionType"].as_str().unwrap_or_default();
        let requests = group["sum"]["requests"].as_u64().unwrap_or(0);
        if CLASS_A.contains(&action) {
            usage.class_a += requests;
        } else if !FREE.contains(&action) {
            usage.class_b += requests;
        }
    }
    for group in account["sto"].as_array().into_iter().flatten() {
        let size =
            group["max"]["payloadSize"].as_u64().unwrap_or(0) + group["max"]["metadataSize"].as_u64().unwrap_or(0);
        let name = group["dimensions"]["bucketName"].as_str().unwrap_or_default().to_string();
        let bucket = usage.buckets.entry(name).or_insert(0);
        *bucket = (*bucket).max(size);
    }
    Ok(usage)
}

/// The names of the buckets the account has now, when the list can be believed: a token that may
/// not see them is answered an empty list, so an empty one counts only when the token may write.
fn names_now(api: &Api, account: &str) -> Option<Vec<String>> {
    let listed = api.r2_buckets(account).ok()?;
    if listed.is_empty() && !api.may_write(&format!("/accounts/{account}/r2/buckets")).unwrap_or(false) {
        return None;
    }
    Some(listed.iter().map(|b| text(&b["name"]).to_string()).collect())
}

// ------------------------------------------------------------------------------------------------ the guard

/// The three things Cloudflare counts, in the words moi uses for them.
pub const COUNTED: [&str; 3] = ["storage", "Class A operations", "Class B operations"];

/// What the guard saw the last time it looked: the usage of the whole account beside its limits.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct View {
    pub at: i64,
    pub class_a: u64,
    pub class_b: u64,
    pub stored: u64,
    pub max_class_a: u64,
    pub max_class_b: u64,
    pub max_storage: u64,
    /// The size of each bucket the account has.
    pub buckets: BTreeMap<String, u64>,
    /// The guard refused an upload: since when, and why.
    pub refused: Option<(i64, String)>,
}

impl View {
    /// Used and allowed, in the order of [`COUNTED`].
    fn counted(&self) -> [(u64, u64); 3] {
        [(self.stored, self.max_storage), (self.class_a, self.max_class_a), (self.class_b, self.max_class_b)]
    }

    /// Which limits are reached.
    pub fn over(&self) -> Vec<&'static str> {
        COUNTED.into_iter().zip(self.counted()).filter(|(_, (used, max))| used >= max).map(|(what, _)| what).collect()
    }

    /// For each limit that is close or reached: what is counted, and what is left of it in words.
    pub fn close(&self) -> Vec<(&'static str, String)> {
        let mut out = Vec::new();
        for (what, (used, max)) in COUNTED.into_iter().zip(self.counted()) {
            if max == 0 || u128::from(used) * 100 < u128::from(max) * u128::from(CLOSE_PERCENT) {
                continue;
            }
            let left = max.saturating_sub(used);
            let left = if what == "storage" { crate::audit::human(left) } else { left.to_string() };
            out.push((what, left));
        }
        out
    }

    /// One line of numbers.
    pub fn line(&self) -> String {
        format!(
            "Class A {} of {}, Class B {} of {}, storage {} of {}",
            self.class_a,
            self.max_class_a,
            self.class_b,
            self.max_class_b,
            crate::audit::human(self.stored),
            crate::audit::human(self.max_storage)
        )
    }
}

/// What the last look stored, for the screen and `moi cloudflare status`.
pub fn standing(db: &Db) -> Option<View> {
    serde_json::from_str(&db.setting(STANDING)?).ok()
}

fn store(db: &Db, view: &View) {
    db.set_setting(STANDING, &serde_json::to_string(view).unwrap_or_default());
}

/// Whether uploads of this configuration are guarded: when the section says so, and always when
/// they go into moi's own bucket.
pub fn guarded(config: &Config, db: &Db) -> bool {
    config.backup.offsite.r2_guard.enabled || backs_up_to_moi(config, &Buckets::load(db))
}

/// Ask Cloudflare how much the account used and put it beside the guard's limits. A bucket that
/// was deleted stops counting when the list of buckets can be read; when it cannot, everything the
/// analytics name counts. Nothing is stored.
pub fn look(host: &Arc<dyn Host>, api: &Api, token: &Secret, account: &str, guard: &R2Guard) -> Result<View, String> {
    let mut usage = usage(host, account, token.expose())?;
    if let Some(names) = names_now(api, account) {
        usage.buckets.retain(|name, _| names.contains(name));
    }
    Ok(View {
        at: host::unix_seconds(host.now()),
        class_a: usage.class_a,
        class_b: usage.class_b,
        stored: usage.stored(),
        max_class_a: guard.max_class_a,
        max_class_b: guard.max_class_b,
        max_storage: guard.max_storage.bytes(),
        buckets: usage.buckets,
        refused: None,
    })
}

/// The guard before an upload: the account's usage, or why nothing may be uploaded. What it saw is
/// stored for the screen, a refusal with the time it began.
pub fn before_upload(
    host: &Arc<dyn Host>,
    config: &Config,
    paths: &crate::config::Paths,
    db: &Db,
) -> Result<View, String> {
    let before = standing(db).unwrap_or_default();
    let now = host::unix_seconds(host.now());
    let refuse = |mut view: View, why: String| {
        view.at = now;
        view.refused = Some((before.refused.as_ref().map_or(now, |(since, _)| *since), why.clone()));
        store(db, &view);
        why
    };
    let Some(token) = super::token::of(host.as_ref(), config, paths) else {
        let why = "the R2 guard has no Cloudflare API token to ask with (refusing to upload): `moi cloudflare r2` asks for it";
        return Err(refuse(before.clone(), why.to_string()));
    };
    let api = Api::new(host, token.clone());
    let seen = account(&api, config, db)
        .map_err(|why| format!("{why} (refusing to upload)"))
        .and_then(|account| look(host, &api, &token, &account, &config.backup.offsite.r2_guard));
    match seen {
        Err(why) => Err(refuse(before.clone(), why)),
        Ok(view) if !view.over().is_empty() => {
            let why = format!(
                "R2 usage past the safety limit, refusing to upload (check the R2 dashboard): {}",
                view.over().join(", ")
            );
            refuse(view.clone(), why);
            Ok(view)
        }
        Ok(view) => {
            store(db, &view);
            Ok(view)
        }
    }
}

// ------------------------------------------------------------------------------------------------ looking after it

fn piece(report: &mut Report, kind: &'static str, name: String, problem: Option<String>) {
    if let Some(why) = &problem {
        report.problems.push(format!("{kind} {name}: {why}"));
    }
    report.pieces.push(Piece { kind, name, ok: problem.is_none(), state: problem.unwrap_or_else(|| "ok".to_string()) });
}

/// moi's buckets and the free limits, for `moi cloudflare status` and the daemon's daily look.
/// Looking only: a bucket that is gone is said, never made again behind the owner's back, because
/// what was in it is gone with it.
pub fn status(host: &Arc<dyn Host>, config: &Config, db: &Db, api: &Api, token: &Secret, report: &mut Report) {
    let buckets = Buckets::load(db);
    let guard = &config.backup.offsite.r2_guard;
    if buckets == Buckets::default() && !guard.enabled {
        return;
    }
    let account = match account(api, config, db) {
        Ok(account) => account,
        Err(why) => return report.problems.push(why),
    };
    if report.account.is_empty() {
        report.account.clone_from(&account);
    }
    // what moi's buckets need of the token is a problem now, not one for later
    if buckets != Buckets::default() || guard.enabled {
        for lack in std::mem::take(&mut report.token_lacks_later) {
            report.problems.push(format!("the API token lacks {lack}"));
            report.token_lacks.push(lack);
        }
    }
    let view = look(host, api, token, &account, guard);
    let size = |name: &str| {
        let bytes = view.as_ref().ok().and_then(|view| view.buckets.get(name).copied());
        bytes.map(|bytes| format!(", {}", crate::audit::human(bytes))).unwrap_or_default()
    };
    for (role, made) in buckets.made() {
        let problem = match api.r2_bucket(&account, &made.name) {
            Ok(found) if text(&found["creation_date"]) == made.created => None,
            Ok(found) => Some(format!(
                "is not the bucket moi made (this one was made {}, moi's {})",
                text(&found["creation_date"]),
                made.created
            )),
            Err(ApiError::NotFound) => Some("is gone, and what was in it".to_string()),
            Err(ApiError::R2NotEnabled) => Some(format!(
                "R2 is switched off for the account: `moi cloudflare r2` at a terminal shows how to switch it on ({OVERVIEW})"
            )),
            Err(e) => Some(format!("cannot be looked at: {e}")),
        };
        piece(report, "bucket", format!("{} ({role}{})", made.name, size(&made.name)), problem);
    }
    if let Some(old) = &buckets.old {
        let state = if old.kept { "kept" } else { "`moi cloudflare r2` asks what becomes of it" };
        report.pieces.push(Piece {
            kind: "bucket",
            name: format!("{} (the backups before, not moi's{})", old.bucket, size(&old.bucket)),
            ok: true,
            state: state.to_string(),
        });
    }
    match view {
        Ok(mut view) => {
            // a refusal is the upload's to clear
            view.refused = standing(db).and_then(|before| before.refused);
            store(db, &view);
            let over = view.over();
            let problem =
                (!over.is_empty()).then(|| format!("at the guard's limit ({}): uploads are refused", over.join(", ")));
            piece(report, "free limits", format!("{} (whole account, last 30 days)", view.line()), problem);
        }
        Err(why) => piece(report, "free limits", "the account's usage".to_string(), Some(why)),
    }
}
