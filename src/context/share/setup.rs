//! The first `moi context share` sets its bucket up: with moi's Cloudflare token, a bucket of moi's own
//! (`cloudflare::r2::setup`); without it, it asks for a bucket that is there, tries it, and writes
//! `[context.share]` and its secrets itself.
//!
//! Spec: ARCHITECTURE.md § Context (Sharing). Nothing is written before the bucket took a file and
//! deleted it again.

use std::sync::Arc;
use std::time::Duration;

use super::{Bucket, PREFIX, fail};
use crate::config::{Config, ContextShare, Loaded, Paths, Secret};
use crate::error::Error;
use crate::host::Host;
use crate::{net, secret};

const ASK_TIMEOUT: Duration = Duration::from_secs(600);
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
pub fn run(
    host: &Arc<dyn Host>,
    paths: &Paths,
    loaded: &Loaded,
    out: &mut dyn std::io::Write,
) -> Result<Loaded, Error> {
    let config = &loaded.config;
    if crate::cloudflare::token::stored(host.as_ref(), loaded).is_some() {
        use crate::cloudflare::r2::setup;
        let answers = setup::Answers { backup: Some(false), context: Some(true), ..setup::Answers::default() };
        let loaded = setup::group(host, paths, out, &answers)?;
        return if loaded.config.context.share.enabled { Ok(loaded) } else { Err(unanswered()) };
    }
    let place = ask_place(host.as_ref(), config)?;
    let share = ask_keys(host, &config.context.share, place)?;
    write(host.as_ref(), paths, &share)
}

fn unanswered() -> Error {
    fail("not set up, and nothing was stored: run `moi context share` at a terminal and answer its questions")
}

/// A question whose answer may be shown. `Some("")` is Enter.
fn ask(host: &dyn Host, question: &str) -> Result<String, Error> {
    host.ask(question, ASK_TIMEOUT).ok().flatten().map(|a| a.trim().to_string()).ok_or_else(unanswered)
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

fn ask_place(host: &dyn Host, config: &Config) -> Result<Place, Error> {
    let settings = &config.context.share;
    let mut said = "Sharing needs a private bucket, which is set up once. moi uploads CONTEXT.md there and makes a link to it that expires.\n".to_string();
    let endpoint = if let Some(endpoint) = known_endpoint(config) {
        said.push_str("It goes into the Cloudflare R2 account the backup uses.\n");
        endpoint
    } else {
        let mut question = format!(
            "{said}Cloudflare R2: type your account ID (Cloudflare dashboard → R2 Object Storage → Account Details).\nAnother S3-compatible service: type its https:// address.\nAccount ID or address: "
        );
        said.clear();
        let mut endpoint = None;
        for _ in 0..secret::TRIES {
            let answer = ask(host, &question)?;
            if answer.is_empty() {
                break;
            }
            endpoint = endpoint_from(&answer);
            if endpoint.is_some() {
                break;
            }
            question =
                "That is neither an account ID (32 letters and digits) nor an https:// address.\nAccount ID or address: "
                    .to_string();
        }
        endpoint.ok_or_else(unanswered)?
    };
    let region = if is_r2(&endpoint) {
        "auto".to_string()
    } else {
        Some(ask(host, "The bucket's region [us-east-1]: ")?)
            .filter(|r| !r.is_empty())
            .unwrap_or_else(|| "us-east-1".to_string())
    };
    let usual = &settings.bucket;
    let how = if is_r2(&endpoint) {
        "Create the bucket if there is none yet: Cloudflare dashboard → R2 Object Storage → Create bucket. Leave its public access off.\n"
    } else {
        "Create the bucket if there is none yet, without public access.\n"
    };
    let bucket = Some(ask(host, &format!("{said}{how}Bucket name [{usual}]: "))?)
        .filter(|b| !b.is_empty())
        .unwrap_or_else(|| usual.clone());
    Ok(Place { endpoint, region, bucket })
}

fn ask_keys(host: &Arc<dyn Host>, settings: &ContextShare, place: Place) -> Result<ContextShare, Error> {
    let mut share = ContextShare {
        enabled: true,
        endpoint: Some(Secret::new(place.endpoint.clone())),
        bucket: place.bucket,
        region: place.region,
        ..settings.clone()
    };
    let mut said = if is_r2(&place.endpoint) {
        format!(
            "Now its keys: R2 Object Storage → Account Details → API Tokens: Manage → Create API token, with\n  Permissions: Object Read & Write\n  Apply to specific buckets only: {}\nIt shows the Access Key ID and the Secret Access Key once.\n",
            share.bucket
        )
    } else {
        format!("Now its keys: ones that may read, write, list and delete objects in {} only.\n", share.bucket)
    };
    let typed = |question: &str| secret::ask(host.as_ref(), question).map(Secret::new).ok_or_else(unanswered);
    let mut why = String::new();
    for _ in 0..secret::TRIES {
        share.access_key_id = Some(typed(&format!("{said}Access Key ID (not shown as you type): "))?);
        share.secret_access_key = Some(typed("Secret Access Key (not shown as you type): ")?);
        let mut trial = try_bucket(host, &share)?;
        // the keys are fine: only the bucket is asked about again
        for _ in 0..secret::TRIES {
            if !matches!(trial, Trial::NoBucket) {
                break;
            }
            let question = format!(
                "The keys work, but there is no bucket {} there. Create it and press Enter, or type another name: ",
                share.bucket
            );
            let name = ask(host.as_ref(), &question)?;
            if !name.is_empty() {
                share.bucket = name;
            }
            trial = try_bucket(host, &share)?;
        }
        match trial {
            Trial::Works => return Ok(share),
            Trial::NoBucket => return Err(fail(format!("there is no bucket {}: nothing was stored", share.bucket))),
            Trial::Refused(reason) => why = reason,
        }
        said = format!("These do not work for the bucket {}: {why}.\n", share.bucket);
    }
    Err(fail(format!("the keys do not work for the bucket {} ({why}): nothing was stored", share.bucket)))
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
        section.push_str(&format!("{key} = \"secret:{name}\"\n"));
    }
    let failed = |e| Error::host(format!("write {}", paths.config.display()), e);
    let before =
        host.read_to_string(&paths.config).map_err(|e| Error::host(format!("read {}", paths.config.display()), e))?;
    let mode = host.metadata(&paths.config).map_or(0o644, |m| m.mode & 0o777);
    let gap = match before.as_str() {
        "" => "",
        s if s.ends_with('\n') => "\n",
        _ => "\n\n",
    };
    let after = format!("{before}{gap}# Written by `moi context share`.\n{section}");
    host.write(&paths.config, after.as_bytes(), mode).map_err(failed)?;
    // what is written must still be a configuration moi accepts
    crate::config::load(host, paths).or_else(|_| {
        host.write(&paths.config, before.as_bytes(), mode).map_err(failed)?;
        Err(fail(format!(
            "the bucket works and its keys are in {}, but moi cannot add the section to {}: add it by hand\n{section}",
            paths.secrets.display(),
            paths.config.display()
        )))
    })
}
