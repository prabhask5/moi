//! The first `moi context share` sets its bucket up: with moi's Cloudflare token, a bucket of moi's own
//! (`cloudflare::r2::setup`); without it, it asks for a bucket that is there, tries it, and writes
//! `[context.share]` and its secrets itself.
//!
//! Spec: ARCHITECTURE.md § Context (Sharing). Nothing is written before the bucket took a file and
//! deleted it again.

use std::sync::Arc;

use super::{Bucket, PREFIX, fail};
use crate::config::{Config, ContextShare, Loaded, Paths, Secret};
use crate::error::Error;
use crate::host::Host;
use crate::talk::{Change, Question, Steps};
use crate::{net, secret};

const R2: &str = ".r2.cloudflarestorage.com";
/// The settings that are secrets, with the names `secrets.toml` gets them under.
const SECRETS: [(&str, &str); 3] =
    [("endpoint", "share_endpoint"), ("access_key_id", "share_key_id"), ("secret_access_key", "share_secret")];

/// Where the bucket is, before its keys are known.
struct Place {
    endpoint: String,
    region: String,
    bucket: String,
}

/// What the bucket said to a file being written and deleted.
enum Trial {
    Works,
    NoBucket,
    Refused(String),
}

/// Whether `moi.toml` has a `[context.share]` section: one that is there and off was switched off.
pub fn has_section(host: &dyn Host, paths: &Paths) -> bool {
    host.read_to_string(&paths.config)
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .is_some_and(|t| t.get("context").and_then(|c| c.get("share")).is_some())
}

/// Ask for the bucket and its keys, try them, and write them down. Returns the configuration with them.
/// A server with moi's Cloudflare token gets a bucket of moi's own made for it
/// ([`crate::cloudflare::r2::setup`]); without the token the owner names a bucket that is there.
///
/// `repair`: the bucket refused what `[context.share]` holds and the owner said yes to setting it up
/// again, so the section there now is replaced.
pub fn run(
    host: &Arc<dyn Host>,
    paths: &Paths,
    loaded: &Loaded,
    repair: bool,
    out: &mut dyn std::io::Write,
) -> Result<Loaded, Error> {
    let config = &loaded.config;
    if crate::cloudflare::token::stored(host.as_ref(), loaded).is_some() {
        use crate::cloudflare::r2::setup;
        let answers = setup::Answers {
            backup: Some(false),
            context: Some(true),
            repair_context: repair,
            ..setup::Answers::default()
        };
        let loaded = setup::group(host, paths, out, &answers)?;
        return if loaded.config.context.share.enabled { Ok(loaded) } else { Err(unanswered()) };
    }
    let place = place_of(host.as_ref(), config)?;
    let share = keys_for(host, &config.context.share, place)?;
    write(host.as_ref(), paths, &share)
}

fn unanswered() -> Error {
    fail("not set up, and nothing was stored: run `moi context share` at a terminal and answer its questions")
}

/// A question answered with a line. `""` is Enter; nobody there is an error.
fn typed(host: &dyn Host, question: &Question) -> Result<String, Error> {
    crate::talk::ask_line(host, question).ok_or_else(unanswered)
}

fn is_r2(endpoint: &str) -> bool {
    net::Url::parse(endpoint).is_ok_and(|u| u.authority().ends_with(R2))
}

/// `https://host` of what was typed or configured: a Cloudflare account ID, or an address with or
/// without a bucket behind it.
pub fn endpoint_from(text: &str) -> Option<String> {
    let text = text.trim();
    if text.len() == 32 && text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Some(format!("https://{}{R2}", text.to_lowercase()));
    }
    let (scheme, rest) = text.split_once("://")?;
    let authority = rest.split(['/', '?', '#']).next().unwrap_or_default();
    let valid = matches!(scheme, "http" | "https") && !authority.is_empty() && !authority.contains(['@', ' ']);
    valid.then(|| format!("{scheme}://{authority}"))
}

/// The R2 account the backup already uses.
fn known_endpoint(config: &Config) -> Option<String> {
    let offsite = &config.backup.offsite;
    let repository = offsite.repository.as_ref().and_then(|r| {
        let address = r.expose().strip_prefix("s3:")?;
        if address.contains("://") { endpoint_from(address) } else { endpoint_from(&format!("https://{address}")) }
    });
    repository.filter(|e| is_r2(e))
}

fn place_of(host: &dyn Host, config: &Config) -> Result<Place, Error> {
    let settings = &config.context.share;
    let now = "`moi context share` uploads CONTEXT.md, this server's description for AI assistants, into a private bucket and gives a link to it that expires. It has no bucket yet, and moi has no Cloudflare API token to make one of its own with.";
    let mut said = String::new();
    let endpoint = if let Some(endpoint) = known_endpoint(config) {
        said = "It goes into the Cloudflare R2 account the backup already uses.".to_string();
        endpoint
    } else {
        let mut question = Question::text(
            "Where the bucket for shared links is",
            "Account ID or address:",
            "nothing is set up or stored.",
        )
        .now(now)
        .yes("Cloudflare R2: your account ID, shown on the page Storage & databases → R2 → Overview under Account Details (32 letters and digits). Another S3-compatible service: its https:// address.");
        let mut endpoint = None;
        for _ in 0..secret::TRIES {
            let answer = typed(host, &question)?;
            if answer.is_empty() {
                break;
            }
            endpoint = endpoint_from(&answer);
            if endpoint.is_some() {
                break;
            }
            question = question
                .now(format!("`{answer}` is neither an account ID (32 letters and digits) nor an https:// address."));
        }
        endpoint.ok_or_else(unanswered)?
    };
    let region = if is_r2(&endpoint) {
        "auto".to_string()
    } else {
        let question = Question::text("The bucket's region", "Region:", "it is us-east-1.")
            .yes("moi signs its requests for that region, as the service names it (like eu-central-1).");
        Some(typed(host, &question)?).filter(|r| !r.is_empty()).unwrap_or_else(|| "us-east-1".to_string())
    };
    let usual = &settings.bucket;
    let steps = if is_r2(&endpoint) {
        Steps::new(
            format!("At Cloudflare: a private bucket, if there is none yet (like {usual})"),
            "moi writes a small file into it with its keys and deletes it again, before anything is stored.",
            "moi says what the bucket answered and asks again.",
        )
        .open("Storage & databases → R2 → Overview", crate::cloudflare::r2::OVERVIEW)
        .step(format!("Click Create bucket. Bucket name: {usual}. Location: Automatic. Click Create bucket."))
        .careful("Leave the bucket private.", "do not switch on Public Development URL or a custom domain: anybody could then read the descriptions of this server.")
    } else {
        Steps::new(
            format!("In your storage service: a bucket without public access, if there is none yet (like {usual})"),
            "moi writes a small file into it with its keys and deletes it again, before anything is stored.",
            "moi says what the bucket answered and asks again.",
        )
        .why("moi has steps for Cloudflare R2 only: every other S3-compatible service names its pages its own way, and its own documentation says where they are.")
        .step(format!("Make a bucket named {usual}, or another name you type below, with no public access."))
        .step("Make an access key and its secret that may read and write in that bucket (S3 access keys): moi asks for them next.")
        .careful("Leave the bucket private.", "no public access, no website, no public link: anybody could then read the descriptions of this server.")
    };
    let question = Question::text(
        "The bucket for shared links",
        format!("{}Bucket name:", steps.render(crate::talk::width())),
        format!("it is {usual}."),
    )
    .now(if said.is_empty() { format!("{now} No bucket is named yet.") } else { format!("{now} {said}") })
    .yes("moi uses that bucket: shared links are uploaded under context-share/ in it.");
    let bucket = Some(typed(host, &question)?).filter(|b| !b.is_empty()).unwrap_or_else(|| usual.clone());
    Ok(Place { endpoint, region, bucket })
}

fn keys_for(host: &Arc<dyn Host>, settings: &ContextShare, place: Place) -> Result<ContextShare, Error> {
    let mut share = ContextShare {
        enabled: true,
        endpoint: Some(Secret::new(place.endpoint.clone())),
        bucket: place.bucket,
        region: place.region,
        ..settings.clone()
    };
    let how = if is_r2(&place.endpoint) {
        crate::cloudflare::r2::key_steps(&share.bucket)
    } else {
        format!("Keys that may read, write, list and delete objects in {} only.\n", share.bucket)
    };
    let mut said = String::new();
    let mut why = String::new();
    for _ in 0..secret::TRIES {
        let mut question = Question::text(
            format!("The keys of the bucket {}", share.bucket),
            format!("{how}Access Key ID:"),
            "nothing is set up or stored.",
        )
        .yes(format!(
            "moi asks for the Secret Access Key next, writes a small file into {} with the pair and deletes it again; only then does it keep them.",
            share.bucket
        ));
        if !said.is_empty() {
            question = question.now(said.clone());
        }
        let given = |question: &Question| {
            Some(typed(host.as_ref(), question)?).filter(|a| !a.is_empty()).map(Secret::new).ok_or_else(unanswered)
        };
        share.access_key_id = Some(given(&question)?);
        let question = Question::secret("Its Secret Access Key", "Secret Access Key:", "nothing is set up or stored.");
        share.secret_access_key = Some(given(&question)?);
        let mut trial = try_bucket(host, &share)?;
        // the keys are fine: only the bucket is asked about again
        for _ in 0..secret::TRIES {
            if !matches!(trial, Trial::NoBucket) {
                break;
            }
            let question = Question::text(
                format!("The bucket {}", share.bucket),
                "Another name, or Enter once it is made:",
                format!("moi tries {} again: make it first.", share.bucket),
            )
            .now(format!("the keys work, but there is no bucket called {} there.", share.bucket))
            .yes("moi tries the bucket of that name instead.");
            let name = typed(host.as_ref(), &question)?;
            if !name.is_empty() {
                share.bucket = name;
            }
            trial = try_bucket(host, &share)?;
        }
        match trial {
            Trial::Works => return Ok(share),
            Trial::NoBucket => {
                return Err(fail(format!(
                    "there is no bucket {}, so nothing was stored: make it, then `moi context share` again",
                    share.bucket
                )));
            }
            Trial::Refused(reason) => why = reason,
        }
        said = format!("These do not work for the bucket {}: {why}.", share.bucket);
    }
    Err(fail(format!(
        "the keys do not work for the bucket {} ({why}), so nothing was stored: make them again, then `moi context share`",
        share.bucket
    )))
}

/// Write a file where shares go and delete it again. An error: the service was not reached at all,
/// which other keys would not change.
fn try_bucket(host: &Arc<dyn Host>, share: &ContextShare) -> Result<Trial, Error> {
    let bucket = Bucket::new(host, share)?;
    let random = host.random_bytes(16).map_err(|e| Error::host("cannot get random bytes for the trial", e))?;
    let key = format!("{PREFIX}setup-{}.md", super::hex(&random));
    let reason = |e: Error| match e {
        Error::Share(message) => message,
        other => other.to_string(),
    };
    let put = bucket.request("PUT", &key, "", &[], b"moi context share: a trial, deleted at once\n")?;
    if put.status == 404 && put.text().contains("NoSuchBucket") {
        return Ok(Trial::NoBucket);
    }
    if let Err(e) = bucket.expect("upload", put) {
        return Ok(Trial::Refused(reason(e)));
    }
    Ok(match bucket.delete(&key) {
        Ok(()) => Trial::Works,
        Err(e) => Trial::Refused(reason(e)),
    })
}

fn write(host: &dyn Host, paths: &Paths, share: &ContextShare) -> Result<Loaded, Error> {
    let quote = |s: &str| toml::Value::String(s.to_string()).to_string();
    let mut section =
        format!("[context.share]\nbucket = {}\nregion = {}\n", quote(&share.bucket), quote(&share.region));
    let values = [&share.endpoint, &share.access_key_id, &share.secret_access_key];
    for ((key, name), value) in SECRETS.into_iter().zip(values) {
        secret::set(host, paths, name, value.as_ref().map_or("", |v| v.expose()))?;
        crate::talk::changed(
            host,
            Change::new(
                crate::talk::Place::Server,
                format!("secret {name} in {}", paths.secrets.display()),
                format!("the bucket {} took a file with these keys and deleted it again", share.bucket),
            )
            .after("the value typed (not shown)")
            .undo(format!("`moi secret unset {name}`")),
        );
        section.push_str(&format!("{key} = \"secret:{name}\"\n"));
    }
    let failed = |e| Error::host(format!("write {}", paths.config.display()), e);
    let before =
        host.read_to_string(&paths.config).map_err(|e| Error::host(format!("read {}", paths.config.display()), e))?;
    let mode = host.metadata(&paths.config).map_or(0o644, |m| m.mode & 0o777);
    // a section there already (its bucket refused its keys) is replaced, never written twice
    let base = without_section(&before);
    let gap = match base.as_str() {
        "" => "",
        s if s.ends_with("\n\n") => "",
        s if s.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    let after = format!("{base}{gap}# Written by `moi context share`.\n{section}");
    host.write(&paths.config, after.as_bytes(), mode).map_err(failed)?;
    // what is written must still be a configuration moi accepts
    let loaded = crate::config::load(host, paths);
    if loaded.is_ok() {
        crate::talk::changed(
            host,
            Change::new(
                crate::talk::Place::Server,
                format!("[context.share] in {}", paths.config.display()),
                "the bucket and its keys work",
            )
            .before(if base == before {
                "not there".to_string()
            } else {
                format!("bucket {}, which refused its keys", loaded_bucket(&before).unwrap_or_default())
            })
            .after(format!("bucket {}, region {}", share.bucket, share.region))
            .undo(crate::undo::keep_text(host, &crate::undo::archive(host, paths), &paths.config, &before)),
        );
    }
    loaded.or_else(|_| {
        host.write(&paths.config, before.as_bytes(), mode).map_err(failed)?;
        Err(fail(format!(
            "the bucket works and its keys are in {}, but {} would not load with [context.share] in it, so it was put back as it was: `moi config check` says why, and `moi context share` asks again",
            paths.secrets.display(),
            paths.config.display()
        )))
    })
}

/// `moi.toml` without its `[context.share]` table, and the note moi wrote above it: what takes its
/// place is written after.
pub fn without_section(text: &str) -> String {
    let lines: Vec<&str> = text.lines().collect();
    let Some(start) = lines.iter().position(|l| l.trim() == "[context.share]") else { return text.to_string() };
    let end =
        lines[start + 1..].iter().position(|l| l.trim_start().starts_with('[')).map_or(lines.len(), |i| start + 1 + i);
    let first = if start > 0 && lines[start - 1].trim_start().starts_with("# Written by") { start - 1 } else { start };
    let mut out: Vec<&str> = lines[..first].to_vec();
    // the comments and blank lines just before the next table are that table's
    let mut tail = end;
    while tail > start + 1 && (lines[tail - 1].trim().is_empty() || lines[tail - 1].trim_start().starts_with('#')) {
        tail -= 1;
    }
    // one blank line where the table was, not two
    if out.last().is_some_and(|l| l.trim().is_empty()) && lines.get(tail).is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    out.extend_from_slice(&lines[tail..end]);
    out.extend_from_slice(&lines[end..]);
    while out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let mut joined = out.join("\n");
    if !joined.is_empty() {
        joined.push('\n');
    }
    joined
}

/// The bucket a `[context.share]` table names, for what moi says it was.
fn loaded_bucket(text: &str) -> Option<String> {
    let table: toml::Table = text.parse().ok()?;
    Some(table.get("context")?.get("share")?.get("bucket")?.as_str()?.to_string())
}
