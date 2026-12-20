//! moi's R2 buckets with the one Cloudflare token (ARCHITECTURE.md § Buckets): the buckets
//! moi makes and knows again, an account without R2, a name that is taken, keys that do not work, the
//! guard at its limit, and the bucket a server backed up to before.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fakes/cloudflare.rs"]
mod cloudflare;
mod common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use cestmoi::cli;
use cestmoi::cloudflare::r2::{self, Buckets, Made, Old};
use cestmoi::host::{FixtureHost, Host, HttpHandler};
use cestmoi::state::StateDir;
use cloudflare::{ACCOUNT, API_TOKEN, FakeCloudflare};

const S3: &str = "fakeaccount0000000000000000000001.r2.cloudflarestorage.com:443";
const KEY: &str = "FAKEmoikeyid";
const SECRET: &str = "FAKEmoikeysecret";
const CONFIG: &str = "/etc/moi/moi.toml";
const GB: u64 = 1 << 30;

/// The S3 side of the fake account: objects by bucket and key, and the key ids it lets in.
#[derive(Debug, Default)]
struct Objects {
    held: BTreeMap<(String, String), Vec<u8>>,
    keys: Vec<String>,
    /// `METHOD /bucket/key`, in order.
    requests: Vec<String>,
}

fn xml(status: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status}\r\nContent-Type: application/xml\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        .into_bytes()
}

fn fake_s3(api: FakeCloudflare, objects: Arc<Mutex<Objects>>) -> HttpHandler {
    Arc::new(move |_authority, raw| {
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).into_owned();
        let mut first = head.lines().next().unwrap().split(' ');
        let (method, target) = (first.next().unwrap(), first.next().unwrap());
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let bare = path.trim_start_matches('/');
        let (bucket, key) = bare.split_once('/').unwrap_or((bare, ""));
        let mut s3 = objects.lock().unwrap();
        s3.requests.push(format!("{method} {path}"));
        if !s3.keys.iter().any(|k| head.contains(&format!("Credential={k}/"))) {
            return xml("403 Forbidden", "<Error><Code>AccessDenied</Code><Message>Access Denied</Message></Error>");
        }
        if !api.buckets().iter().any(|b| b == bucket) {
            return xml(
                "404 Not Found",
                "<Error><Code>NoSuchBucket</Code><Message>The specified bucket does not exist.</Message></Error>",
            );
        }
        let at = (bucket.to_string(), key.to_string());
        match method {
            "PUT" => {
                s3.held.insert(at, raw[split + 4..].to_vec());
                xml("200 OK", "")
            }
            "DELETE" => {
                s3.held.remove(&at);
                if !s3.held.keys().any(|(b, _)| b == bucket) {
                    api.state().not_empty.retain(|b| b != bucket);
                }
                xml("204 No Content", "")
            }
            "GET" if key.is_empty() && query.contains("list-type=2") => {
                let keys: String = s3
                    .held
                    .keys()
                    .filter(|(b, _)| b == bucket)
                    .map(|(_, k)| format!("<Contents><Key>{k}</Key></Contents>"))
                    .collect();
                xml("200 OK", &format!("<ListBucketResult><IsTruncated>false</IsTruncated>{keys}</ListBucketResult>"))
            }
            _ => xml(
                "400 Bad Request",
                "<Error><Code>Unexpected</Code><Message>the fake does not know this</Message></Error>",
            ),
        }
    })
}

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    api: FakeCloudflare,
    s3: Arc<Mutex<Objects>>,
}

impl Server {
    fn with(fixture: Arc<FixtureHost>, token: &str) -> Self {
        let api = FakeCloudflare::new();
        api.state().token = token.to_string();
        api.serve(&fixture);
        let s3 = Arc::new(Mutex::new(Objects { keys: vec![KEY.to_string()], ..Objects::default() }));
        fixture.set_http_at(S3, fake_s3(api.clone(), s3.clone()));
        Server { host: fixture.clone(), fixture, api, s3 }
    }

    /// A server with moi's Cloudflare token and nothing else: no backups, no shares.
    fn small(test: &str) -> Self {
        let fixture = common::minimal_rw(test);
        common::write_config(
            &fixture,
            "[cloudflare]\ndomain = \"example.com\"\napi_token = \"secret:cloudflare_api_token\"\n",
            Some(&format!("[secrets]\ncloudflare_api_token = \"{API_TOKEN}\"\n")),
        );
        Self::with(fixture, API_TOKEN)
    }

    /// atlas, which backs up to the R2 bucket `old-backups` that its owner made, holding `bytes`.
    fn atlas(test: &str, bytes: u64) -> Self {
        let overlay = common::scratch(test);
        let fixture =
            Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
        common::with_cloudflare_token(fixture.as_ref());
        let s = Self::with(fixture, "FAKE-cf_api_token-value");
        let secrets = s.text("/etc/moi/secrets.toml").replace(
            "FAKE-restic_repository-value",
            &format!("s3:https://{}/old-backups", S3.trim_end_matches(":443")),
        );
        s.host.write(Path::new("/etc/moi/secrets.toml"), secrets.as_bytes(), 0o600).unwrap();
        s.api.add_bucket("old-backups", bytes);
        let mut s3 = s.s3.lock().unwrap();
        s3.keys.push("FAKE-r2_access_key_id-value".to_string());
        for object in ["config", "data/00/pack-1", "snapshots/1"] {
            s3.held.insert(("old-backups".to_string(), object.to_string()), b"FAKE".to_vec());
        }
        drop(s3);
        s.fixture.add_command("restic check --quiet --read-data", 0, "");
        s.host.write(Path::new("/etc/moi/r2-keys"), format!("{KEY}\n{SECRET}\n").as_bytes(), 0o600).unwrap();
        s
    }

    fn moi(&self, args: &[&str]) -> Result<String, String> {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => Ok(String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => Err(String::from_utf8(out).unwrap()),
            Err(e) => Err(e.to_string()),
        }
    }

    fn answers(&self, answers: &[&str]) {
        for answer in answers {
            self.fixture.answer(answer);
        }
    }

    fn text(&self, path: &str) -> String {
        self.host.read_to_string(Path::new(path)).unwrap_or_default()
    }

    fn record(&self) -> Buckets {
        let state = StateDir::new("/var/lib/moi");
        state.ensure(self.host.as_ref()).unwrap();
        Buckets::load(&state.open_db(self.host.as_ref()).unwrap())
    }

    fn screen(&self) -> cestmoi::screen::Facts {
        let loaded = cestmoi::config::load(self.host.as_ref(), &cli::parse(&["status"]).unwrap().paths()).unwrap();
        let state = StateDir::new("/var/lib/moi");
        let db = state.open_db(self.host.as_ref()).unwrap();
        cestmoi::screen::gather(&self.host, &loaded.config, &state, &db, &loaded.masker)
    }

    fn uploads(&self) -> usize {
        let run = self.fixture.commands_run();
        run.iter().filter(|c| c.starts_with("restic backup --quiet --tag nightly")).count()
    }
}

#[test]
fn bucket_names_follow_the_server_and_cloudflares_rules() {
    assert_eq!(r2::bucket_name("atlas", "backup"), "moi-atlas-backup");
    assert_eq!(r2::bucket_name("My_Server.lan", "context"), "moi-my-server-lan-context");
    assert_eq!(r2::bucket_name("---", "backup"), "moi-server-backup");
    let long = r2::bucket_name(&"x".repeat(80), "context");
    assert_eq!((long.len(), r2::name_refused(&long)), (63, None));
    assert!(
        r2::name_refused("ab").is_some() && r2::name_refused("Upper").is_some() && r2::name_refused("-a-").is_some()
    );
    let repository = r2::repository(ACCOUNT, "moi-atlas-backup");
    assert_eq!(repository, format!("s3:https://{}/moi-atlas-backup", S3.trim_end_matches(":443")));
    assert_eq!(r2::bucket_of(&repository).as_deref(), Some("moi-atlas-backup"));
    // only a bucket on R2 is one moi could have made
    assert_eq!(r2::bucket_of("s3:https://s3.example.com/moi-atlas-backup"), None);
    assert_eq!(r2::bucket_of("/mnt/backups/restic"), None);
}

#[test]
fn the_context_bucket_is_made_recorded_and_used_only_after_its_keys_worked() {
    let s = Server::small("r2-context");
    let name = r2::bucket_name(&cestmoi::host::short_hostname(s.host.as_ref()), "context");
    s.answers(&["y", KEY, SECRET]);
    let out = s.moi(&["cloudflare", "r2"]).unwrap();
    assert!(
        flat(&out).contains(&format!(
            "R2 bucket {name}: not there: Cloudflare has no bucket of that name → made, private, empty"
        )),
        "{out}"
    );
    let asked: Vec<String> = s.fixture.asked().iter().map(|a| flat(a)).collect();
    // no backups here, so only the share is asked about; the keys with the page and the scope
    assert!(
        asked[0].starts_with("Links to this server's description for AI chats")
            && asked[0].ends_with("Make the bucket for them? [y/N]"),
        "{asked:?}"
    );
    assert!(
        asked[1].contains(r2::OVERVIEW)
            && asked[1].contains("Permissions: Object Read & Write")
            && asked[1].contains(&format!("Scope it to these buckets only: {name}.")),
        "{asked:?}"
    );
    assert_eq!(s.fixture.asked_secret().len(), 1, "the Secret Access Key is typed unseen");
    assert_eq!(s.api.buckets(), std::slice::from_ref(&name));
    let record = s.record();
    assert_eq!((record.account.as_str(), record.backup, record.old), (ACCOUNT, None, None));
    assert_eq!(record.context, Some(Made { name: name.clone(), created: "2026-12-09T10:00:00.000Z".to_string() }));
    // the trial wrote a file and took it away again
    let s3 = s.s3.lock().unwrap();
    assert!(s3.held.is_empty() && s3.requests.len() == 2, "{:?}", s3.requests);
    assert!(s3.requests[0].starts_with(&format!("PUT /{name}/moi-trial-")), "{:?}", s3.requests);
    drop(s3);
    let config = s.text(CONFIG);
    assert!(
        config.contains(&format!("[context.share]\nbucket = \"{name}\"\nregion = \"auto\"\nendpoint = \"secret:moi_r2_endpoint\"\naccess_key_id = \"secret:moi_r2_access_key_id\"\nsecret_access_key = \"secret:moi_r2_secret_access_key\"\n")),
        "{config}"
    );
    let secrets = s.text("/etc/moi/secrets.toml");
    assert!(secrets.contains(&format!("moi_r2_access_key_id = \"{KEY}\"")) && !config.contains(KEY), "{secrets}");
    // a second run finds its own bucket again and asks nothing
    let again = s.moi(&["cloudflare", "r2"]).unwrap();
    assert!(again.starts_with(&format!("moi's R2 buckets: {name} (context share)")), "{again}");
    assert_eq!(s.api.buckets().len(), 1);
    // and `moi cloudflare status` lists it with the free limits
    s.api.state().stored.push((name.clone(), 3 << 20));
    let status = s.moi(&["cloudflare", "status"]).unwrap();
    assert!(status.contains(&format!("✓ bucket       {name} (context share, ")), "{status}");
    assert!(status.contains("✓ free limits  Class A 0 of 500000, Class B 0 of 5000000, storage "), "{status}");
}

#[test]
fn an_account_without_r2_is_shown_the_page_and_asked_again_afterwards() {
    let s = Server::small("r2-not-enabled");
    s.api.state().r2 = false;
    let before = s.text(CONFIG);
    // nobody to ask: the page, Cloudflare's own prices, and nothing made
    let refused = s.moi(&["cloudflare", "r2", "--context", "--yes"]).unwrap_err();
    assert!(
        refused.starts_with("R2 is not switched on for this Cloudflare account")
            && refused.contains(r2::OVERVIEW)
            && refused.contains(r2::PRICING)
            && refused.contains("nothing was changed"),
        "{refused}"
    );
    assert!(!refused.to_lowercase().contains("free of charge") && !refused.contains('$'), "no price in moi's words");
    assert!(s.api.buckets().is_empty() && s.text(CONFIG) == before && s.record() == Buckets::default());
    // at a terminal moi waits for the owner and looks again
    s.api.state().r2_on_after = Some(1);
    s.answers(&["", KEY, SECRET]);
    s.moi(&["cloudflare", "r2", "--context"]).unwrap();
    let asked = s.fixture.asked();
    assert!(
        asked[0].contains(r2::OVERVIEW) && asked[0].ends_with("Press Enter when R2 is on (`stop` stops here): "),
        "{asked:?}"
    );
    assert_eq!(s.api.buckets().len(), 1);
    assert!(s.text(CONFIG).contains("[context.share]"));
}

#[test]
fn a_bucket_of_that_name_that_moi_did_not_make_is_left_alone() {
    let s = Server::small("r2-name-taken");
    let name = r2::bucket_name(&cestmoi::host::short_hostname(s.host.as_ref()), "context");
    s.api.add_bucket(&name, 5);
    let before = s.api.everything();
    let refused = s.moi(&["cloudflare", "r2", "--context", "--yes"]).unwrap_err();
    assert_eq!(
        refused,
        format!(
            "The account already has a bucket called {name}, and moi did not make it: moi leaves it and what is in it alone. No bucket was made: give moi's bucket another name with --context-bucket NAME"
        )
    );
    assert_eq!(s.api.everything(), before);
    assert_eq!(s.record().context, None);
    // asked, Enter takes the name moi proposes
    s.answers(&["", KEY, SECRET]);
    s.moi(&["cloudflare", "r2", "--context"]).unwrap();
    let asked = &s.fixture.asked()[0];
    assert!(
        asked.contains("A name for moi's context bucket\n")
            && asked.contains(&format!("it is {name}-2."))
            && asked.ends_with("Its name: "),
        "{asked}"
    );
    assert_eq!(s.record().context.map(|made| made.name), Some(format!("{name}-2")));
    assert_eq!(s.api.buckets(), [name.clone(), format!("{name}-2")]);
    // the one that was there is not written to, and not in the configuration
    assert!(!s.s3.lock().unwrap().requests.iter().any(|r| r.contains(&format!("/{name}/"))));
    assert!(s.text(CONFIG).contains(&format!("bucket = \"{name}-2\"")));
    // a name Cloudflare would not take is refused before it is asked
    let s = Server::small("r2-name-invalid");
    let refused = s.moi(&["cloudflare", "r2", "--context", "--context-bucket", "Not_A_Name", "--yes"]).unwrap_err();
    assert!(refused.starts_with("\"Not_A_Name\" cannot be a bucket's name"), "{refused}");
    assert!(s.api.changes().is_empty());
}

#[test]
fn keys_that_do_not_work_are_asked_for_again_and_nothing_is_written_before_they_do() {
    let s = Server::small("r2-bad-keys");
    let before = (s.text(CONFIG), s.text("/etc/moi/secrets.toml"));
    s.answers(&["FAKEwrong1", "x", "FAKEwrong2", "x", "FAKEwrong3", "x"]);
    let refused = s.moi(&["cloudflare", "r2", "--context"]).unwrap_err();
    assert!(
        refused.starts_with("the keys do not work (")
            && refused.contains("AccessDenied")
            && refused
                .contains("so nothing was written to moi.toml: make them again as above, then `moi cloudflare r2`"),
        "{refused}"
    );
    assert_eq!((s.text(CONFIG), s.text("/etc/moi/secrets.toml")), before);
    let again = &s.fixture.asked()[2];
    assert!(again.starts_with("\nThe S3 keys of ") && again.contains("  Now:      These do not work: "), "{again}");
    // the bucket moi made is on record, and is the one the next run goes on with
    let made = s.record().context.unwrap();
    s.answers(&["FAKEwrong", "x", KEY, SECRET]);
    s.moi(&["cloudflare", "r2", "--context"]).unwrap();
    assert_eq!(s.api.buckets(), std::slice::from_ref(&made.name));
    assert!(s.text(CONFIG).contains("[context.share]") && s.s3.lock().unwrap().held.is_empty());
    // from a file, for a run that asks nothing
    let s = Server::small("r2-keys-file");
    s.host.write(Path::new("/etc/moi/keys"), b"FAKEwrong\nx\n", 0o600).unwrap();
    let refused = s.moi(&["cloudflare", "r2", "--context", "--yes", "--keys-from", "/etc/moi/keys"]).unwrap_err();
    assert!(refused.starts_with("the keys in /etc/moi/keys do not work"), "{refused}");
    assert!(!s.text(CONFIG).contains("[context.share]"));
    s.host.write(Path::new("/etc/moi/keys"), format!("{KEY}\n{SECRET}\n").as_bytes(), 0o600).unwrap();
    s.moi(&["cloudflare", "r2", "--context", "--yes", "--keys-from", "/etc/moi/keys"]).unwrap();
    assert!(s.text(CONFIG).contains("[context.share]"));
    assert!(s.fixture.asked().is_empty());
}

#[test]
fn a_token_that_may_not_see_buckets_is_not_believed_when_it_lists_none() {
    let s = Server::small("r2-no-permission");
    s.api.state().lacks = vec!["r2"];
    let refused = s.moi(&["cloudflare", "r2", "--context", "--yes"]).unwrap_err();
    assert!(refused.starts_with("the API token lacks Account → Workers R2 Storage → Edit"), "{refused}");
    assert!(s.api.changes().is_empty() && s.record() == Buckets::default());
}

#[test]
fn init_says_that_the_token_comes_first_and_asks_nothing_more() {
    let fixture = common::minimal_rw("r2-init-no-token");
    common::write_config(&fixture, "", None);
    let s = Server::with(fixture, API_TOKEN);
    s.answers(&["y", "y", "y"]);
    let mut out = Vec::new();
    let answers = r2::setup::Answers { from_init: true, ..Default::default() };
    r2::setup::group(&s.host, &cli::parse(&["status"]).unwrap().paths(), &mut out, &answers).unwrap();
    assert_eq!(
        String::from_utf8(out).unwrap(),
        "A copy of the backups off this server, and links to its description for AI chats, are kept in Cloudflare R2, which moi reaches with a Cloudflare API token it does not have yet: `moi cloudflare r2` on this server asks for the token, shows how to make it, then asks about these two. Nothing was changed.\n"
    );
    assert!(s.fixture.asked().is_empty() && s.api.state().requests.is_empty());
}

#[test]
fn the_guard_at_its_limit_refuses_the_upload_and_the_screen_says_so() {
    let s = Server::atlas("r2-guard-limit", 8 * GB);
    let out = s.moi(&["backup"]).unwrap_err();
    assert!(
        out.contains("offsite: R2 usage, last 30 days: Class A 0/500000, Class B 0/5000000, storage 8/8 GB"),
        "{out}"
    );
    assert!(
        out.contains("ERROR: R2 usage past the safety limit, refusing to upload (check the R2 dashboard)"),
        "{out}"
    );
    assert_eq!(s.uploads(), 0, "nothing may be uploaded");
    let facts = s.screen();
    let refused = facts
        .problems
        .iter()
        .find(|p| p.what.starts_with("the backup was not copied to R2: moi checks R2's usage"))
        .expect("a problem");
    assert_eq!(refused.command, "moi cloudflare status");
    assert!(refused.what.ends_with(": storage"), "{}", refused.what);
    let close: Vec<_> = facts.waiting.iter().filter(|w| w.what.starts_with("R2 close to the free limit")).collect();
    assert_eq!(close.len(), 1, "{:?}", facts.waiting);
    assert!(close[0].what.contains(" of storage left") && close[0].command == "moi cloudflare status", "{close:?}");
    let status = s.moi(&["cloudflare", "status"]).unwrap_err();
    assert!(status.contains("✗ free limits  Class A 0 of 500000, Class B 0 of 5000000, storage "), "{status}");
    assert!(status.contains("at the guard's limit (storage): uploads are refused"), "{status}");
    // under the limit again: the upload goes, the problem is gone, and close is still said
    s.api.state().stored[0].1 = 7 * GB;
    s.api.state().operations.push(("PutObject", 450_000));
    s.moi(&["backup"]).unwrap();
    assert_eq!(s.uploads(), 1);
    let facts = s.screen();
    assert!(!facts.problems.iter().any(|p| p.what.contains("R2 guard")), "{:?}", facts.problems);
    let close: Vec<&str> =
        facts.waiting.iter().map(|w| w.what.as_str()).filter(|w| w.starts_with("R2 close")).collect();
    assert_eq!(close.len(), 2, "{close:?}");
    assert!(close[0].contains("of storage left"), "{close:?}");
    assert_eq!(close[1], "R2 close to the free limit: 50000 of Class A operations left, see");
    // a bucket that was deleted no longer counts, once the list of buckets shows that it is gone
    s.api.state().buckets.clear();
    let status = s.moi(&["cloudflare", "status"]).unwrap();
    assert!(status.contains("storage 0 B of "), "{status}");
}

#[test]
fn the_guard_fails_closed_without_the_token() {
    let overlay = common::scratch("r2-guard-no-token");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let s = Server::with(fixture, "FAKE-cf_api_token-value");
    // the fixture still names the token the guard once had of its own: it loads, and is not used
    let loaded = cestmoi::config::load(s.host.as_ref(), &cli::parse(&["status"]).unwrap().paths()).unwrap();
    let warnings: Vec<String> = loaded.warnings.iter().map(ToString::to_string).collect();
    assert!(
        warnings.iter().any(|w| w.contains("backup.offsite.r2_guard.api_token") && w.contains("is not used any more")),
        "{warnings:?}"
    );
    let out = s.moi(&["backup"]).unwrap_err();
    assert!(
        out.contains("ERROR: the R2 guard has no Cloudflare API token to ask with (refusing to upload): `moi cloudflare r2` asks for it"),
        "{out}"
    );
    assert_eq!(s.uploads(), 0);
    assert!(s.api.state().requests.is_empty());
}

#[test]
fn a_bucket_moi_did_not_make_is_kept_with_yes_and_deleted_only_by_its_name() {
    let s = Server::atlas("r2-old-bucket", 3 * GB);
    let out = s.moi(&["cloudflare", "r2", "--backup", "--yes", "--keys-from", "/etc/moi/r2-keys"]).unwrap();
    assert!(
        flat(&out).contains("R2 bucket moi-atlas-backup: not there: Cloudflare has no bucket of that name → made"),
        "{out}"
    );
    assert!(out.contains("The backup is in moi-atlas-backup and reads back whole."), "{out}");
    assert!(
        out.contains(
            "old-backups was kept, and nothing was changed: `moi cloudflare r2` at a terminal asks about it again.\n"
        ),
        "{out}"
    );
    assert!(s.fixture.asked().is_empty(), "--yes asks nothing");
    // the old bucket and what is in it are as they were
    assert_eq!(s.api.buckets(), ["old-backups", "moi-atlas-backup"]);
    assert_eq!(s.s3.lock().unwrap().held.keys().filter(|(b, _)| b == "old-backups").count(), 3);
    assert_eq!(s.record().old, Some(Old { bucket: "old-backups".to_string(), verified: true, kept: false }));
    // the section points at moi's bucket; what it said before is readable for `moi restore`
    let config = s.text(CONFIG);
    assert!(
        config.contains("[backup.offsite]\nrepository = \"secret:moi_r2_repository\"\npassword = \"secret:moi_r2_password\"\nenv = { AWS_ACCESS_KEY_ID = \"secret:moi_r2_access_key_id\", AWS_SECRET_ACCESS_KEY = \"secret:moi_r2_secret_access_key\" }\ntag = \"nightly\"\n"),
        "{config}"
    );
    assert!(
        config.ends_with("[backup.offsite.previous]\nrepository = \"secret:restic_repository\"\npassword = \"secret:restic_password\"\nenv = { AWS_ACCESS_KEY_ID = \"secret:r2_access_key_id\", AWS_SECRET_ACCESS_KEY = \"secret:r2_secret_access_key\" }\n"),
        "{config}"
    );
    assert!(!config.contains("cf_account_id"), "the guard's own token is taken out of the file");
    let secrets = s.text("/etc/moi/secrets.toml");
    assert!(
        secrets.contains("r2_access_key_id = \"FAKE-r2_access_key_id-value\"")
            && secrets.contains("restic_password = \"FAKE-restic_password-value\""),
        "the owner's secrets stay"
    );
    // the whole backup went into moi's bucket, with moi's keys, and all of it was read back
    let env = s.fixture.environment_of("restic backup --quiet --tag nightly");
    assert_eq!(env[0], ("RESTIC_REPOSITORY".to_string(), r2::repository(ACCOUNT, "moi-atlas-backup")));
    assert_eq!(env[2], ("AWS_ACCESS_KEY_ID".to_string(), KEY.to_string()));
    assert!(env[1].1.len() == 64 && env[1].1 != "FAKE-restic_password-value", "a password of moi's own");
    assert!(s.fixture.commands_run().contains(&"restic check --quiet --read-data".to_string()));
    // the screen holds the question until somebody answers it
    let waiting = s.screen().waiting;
    assert!(
        waiting.iter().any(|w| w.what == "the old backup bucket old-backups is still there: decide with"
            && w.command == "moi cloudflare r2"),
        "{waiting:?}"
    );
    let status = s.moi(&["cloudflare", "status"]).unwrap();
    assert!(status.contains("old-backups (the backups before, not moi's, "), "{status}");
    // at a terminal: its size, what goes with it, and only its name deletes it
    s.answers(&["yes", "old-backup"]);
    let out = s.moi(&["cloudflare", "r2"]).unwrap();
    let mut asked = s.fixture.asked();
    // a wrong answer is asked about once more, saying what was typed and what was asked for
    let again = asked.pop().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(again.contains("you typed \"yes\", which is not what goes on: only \"old-backups\""), "{again}");
    let question = asked.pop().unwrap();
    assert!(
        question.starts_with("\nThe old bucket old-backups\n  Now:      old-backups holds 3.0 GB")
            && question.contains("That\n            history of backups is gone.")
            && question.ends_with("Type its name, \"old-backups\", to delete it (Enter keeps it): "),
        "{question}"
    );
    assert!(
        out.contains("That is not its name (old-backups), so nothing was deleted.") && s.api.buckets().len() == 2,
        "{out}"
    );
    assert_eq!(s.uploads(), 1, "no second upload");
    s.answers(&["old-backups"]);
    let out = s.moi(&["cloudflare", "r2"]).unwrap();
    assert!(flat(&out).contains("R2 bucket old-backups: 3.0 GB in 3 objects"), "{out}");
    // its keys are left to the daily cleanup of unused secrets, never a command to fill in (sweep 8)
    assert!(
        flat(&out).contains("`moi secret list` shows them as unused, and the daily cleanup removes them, their values kept in moi's archive."),
        "{out}"
    );
    assert_eq!(s.api.buckets(), ["moi-atlas-backup"]);
    assert_eq!(s.record().old, None);
    let config = s.text(CONFIG);
    assert!(!config.contains("previous") && config.contains("repository = \"secret:moi_r2_repository\""), "{config}");
    s.moi(&["config", "check"]).unwrap();
}

#[test]
fn enter_keeps_the_old_bucket_for_good_and_two_copies_must_fit_under_the_limit() {
    // 5 GB there, and a second copy of it would pass the guard's 8 GB: nothing is made
    let s = Server::atlas("r2-old-no-room", 5 * GB);
    let before = (s.text(CONFIG), s.api.everything());
    let refused = s.moi(&["cloudflare", "r2", "--backup", "--yes", "--keys-from", "/etc/moi/r2-keys"]).unwrap_err();
    assert!(
        refused.starts_with(
            "there is no room for a second copy within the limit moi keeps under Cloudflare's free amount"
        ),
        "{refused}"
    );
    assert!(refused.ends_with("Nothing was changed: this server goes on backing up to old-backups"), "{refused}");
    assert_eq!((s.text(CONFIG), s.api.everything()), before);
    // asked, and answered with Enter: kept, and not asked about again
    let s = Server::atlas("r2-old-enter", GB);
    s.answers(&["y", KEY, SECRET, ""]);
    let out = s.moi(&["cloudflare", "r2"]).unwrap();
    let asked = s.fixture.asked();
    assert!(
        asked[0].starts_with("\nThe copy of the backups off this server, in the R2 bucket old-backups\n"),
        "{asked:?}"
    );
    assert!(out.contains("old-backups was kept: `moi restore` can still read it.\n"), "{out}");
    assert_eq!(s.record().old, Some(Old { bucket: "old-backups".to_string(), verified: true, kept: true }));
    assert!(!s.screen().waiting.iter().any(|w| w.what.contains("old-backups")));
    assert!(s.text(CONFIG).contains("[backup.offsite.previous]"));
    assert_eq!(s.api.buckets().len(), 2);
}

#[test]
fn a_token_kept_only_as_a_secret_is_the_one_the_guard_verify_and_uninstall_use() {
    // as `moi init domain` once left a server: the token the secret by its usual name, and no
    // `[cloudflare]` line in moi.toml
    let s = Server::atlas("r2-token-secret-only", GB);
    let config = s.text(CONFIG).replace("\n[cloudflare]\napi_token = \"secret:cf_api_token\"\n", "");
    assert!(!config.contains("[cloudflare]"), "{config}");
    s.host.write(Path::new(CONFIG), config.as_bytes(), 0o644).unwrap();
    let secrets = format!(
        "{}cloudflare_api_token = \"FAKE-cf_api_token-value\"\n{} = \"{KEY}\"\n{} = \"{SECRET}\"\n",
        s.text("/etc/moi/secrets.toml"),
        r2::setup::KEY_ID,
        r2::setup::KEY_SECRET
    );
    s.host.write(Path::new("/etc/moi/secrets.toml"), secrets.as_bytes(), 0o600).unwrap();
    // the guard asks Cloudflare with it, and the backup goes up
    let out = s.moi(&["backup"]).unwrap();
    assert!(out.contains("offsite: R2 usage, last 30 days: Class A 0/500000"), "{out}");
    assert_eq!(s.uploads(), 1, "{out}");
    // verify reads R2's usage with it
    let out = s.moi(&["verify"]).unwrap_or_else(|out| out);
    assert!(out.contains("backups: R2 usage can be read"), "{out}");
    // uninstall deletes moi's own bucket with it, and asks for no token
    s.api.add_bucket("moi-atlas-backup", 0);
    s.s3.lock().unwrap().held.insert(("moi-atlas-backup".to_string(), "config".to_string()), b"FAKE".to_vec());
    let state = StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    let mut buckets = Buckets::load(&db);
    buckets.backup = Some(Made { name: "moi-atlas-backup".to_string(), created: "2025-01-01".to_string() });
    buckets.save(&db);
    s.fixture.add_command("systemctl daemon-reload", 0, "");
    s.fixture.add_command("systemctl disable --now moi.service", 0, "");
    let before = s.fixture.asked().len();
    s.answers(&["moi-atlas-backup", ""]);
    let out = s.moi(&["uninstall"]).unwrap();
    let asked = s.fixture.asked()[before..].to_vec();
    assert!(!asked.iter().any(|q| q.contains("API token")), "{asked:#?}");
    assert!(!s.api.buckets().contains(&"moi-atlas-backup".to_string()), "{out}");
    // reading the token wrote nothing
    assert!(!s.text(CONFIG).contains("[cloudflare]"));
}

/// The text as one line: the words of a question, without where the screen's width broke them.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 4R of QA pass 4: the links bucket refuses its keys, and the owner says yes to setting it up again.
/// moi did nothing ("nothing is left to set up") and failed the same way; now it asks for keys that
/// work, puts them in place of [context.share]'s (one section, never two), and shares.
#[test]
fn a_yes_to_setting_the_links_bucket_up_again_asks_for_keys_that_work_and_shares() {
    let s = Server::small("r2-context-repair");
    let name = r2::bucket_name(&cestmoi::host::short_hostname(s.host.as_ref()), "context");
    s.answers(&["y", KEY, SECRET]);
    s.moi(&["cloudflare", "r2"]).unwrap();
    // the key is revoked at Cloudflare: R2 takes only a new one now
    s.s3.lock().unwrap().keys = vec!["FAKEmoinewkeyid".to_string()];
    s.answers(&["y", "FAKEmoinewkeyid", "FAKEmoinewkeysecret"]);
    let out = s.moi(&["context", "share"]).unwrap();
    let asked: Vec<String> = s.fixture.asked().iter().map(|a| flat(a)).collect();
    assert!(asked.iter().any(|a| a.ends_with("Set it up again? [Y/n]")), "{asked:?}");
    assert!(out.contains(&format!("https://{}/{name}/ctx/", S3.trim_end_matches(":443"))), "{out}");
    assert!(!out.contains("nothing is left to set up"), "{out}");
    // the same bucket, moi's own, with the new keys; one [context.share]
    assert_eq!(s.api.buckets(), std::slice::from_ref(&name));
    let config = s.text(CONFIG);
    assert_eq!(config.matches("[context.share]").count(), 1, "{config}");
    assert!(s.text("/etc/moi/secrets.toml").contains("moi_r2_access_key_id = \"FAKEmoinewkeyid\""));
    let log = flat(&s.moi(&["log", "context.share"]).unwrap());
    assert!(log.contains(&format!("[context.share] with the bucket {name}, which refused its keys →")), "{log}");
    // the error, where nobody says yes, explains the refusal once
    s.s3.lock().unwrap().keys.clear();
    let err = s.moi(&["context", "share", "--revoke"]).unwrap_err();
    assert_eq!(err.matches("(the ").count(), 1, "{err}");
    assert!(err.contains("asks whether to set the links bucket up again"), "{err}");
}

/// 4I of QA pass 4: `moi doctor --fix` said the links bucket refuses its keys and sent the owner to
/// `moi context share`. At a terminal it asks the same question itself, and sets it up again.
#[test]
fn doctor_fix_asks_to_set_the_links_bucket_up_again_itself() {
    let s = Server::small("r2-context-doctor");
    s.answers(&["y", KEY, SECRET]);
    s.moi(&["cloudflare", "r2"]).unwrap();
    s.s3.lock().unwrap().keys = vec!["FAKEmoinewkeyid".to_string()];
    // 4J: the parts table says the part works with a problem, and which, never "works" alone
    let plain = flat(&s.moi(&["doctor"]).unwrap_or_else(|e| e));
    assert!(plain.contains("Record, checks, context works, 1 problem: context share does not work:"), "{plain}");
    let before = s.fixture.asked().len();
    s.answers(&["y", "FAKEmoinewkeyid", "FAKEmoinewkeysecret"]);
    let out = s.moi(&["doctor", "--fix"]).unwrap_or_else(|e| e);
    let asked: Vec<String> = s.fixture.asked()[before..].iter().map(|a| flat(a)).collect();
    assert!(asked.first().is_some_and(|a| a.ends_with("Set it up again? [Y/n]")), "{asked:#?}\n{out}");
    assert!(out.contains("context share: set up again"), "{out}");
    assert!(s.text("/etc/moi/secrets.toml").contains("moi_r2_access_key_id = \"FAKEmoinewkeyid\""));
    assert_eq!(s.text(CONFIG).matches("[context.share]").count(), 1);
}

#[test]
fn a_section_is_replaced_whole_with_its_note() {
    let text = "[server]\nname = \"atlas\"\n\n# Written by moi: share.\n[context.share]\nbucket = \"old\"\n\n# the alerts\n[alerts]\nx = 1\n";
    assert_eq!(
        cestmoi::context::share::setup::without_section(text),
        "[server]\nname = \"atlas\"\n\n# the alerts\n[alerts]\nx = 1\n"
    );
    assert_eq!(cestmoi::context::share::setup::without_section("[a]\n"), "[a]\n");
}
