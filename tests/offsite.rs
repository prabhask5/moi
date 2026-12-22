//! The off-site step of a backup, the state bundle, `moi push`, `moi pull`, `moi recovery-card`
//! (ARCHITECTURE.md § Backup (Run) 3, ARCHITECTURE.md § Bundle).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use cestmoi::cli;
use cestmoi::host::{FixtureHost, Host, parse_rfc3339};
use cestmoi::state::StateDir;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
}

fn server_with(test: &str, net: &str) -> Server {
    let overlay = common::scratch(test);
    let mut fixture = FixtureHost::open(&common::fixture_dir("atlas")).unwrap();
    if !net.is_empty() {
        let case = common::scratch(&format!("{test}-case"));
        std::fs::write(case.join("net"), net).unwrap();
        fixture = fixture.with_case(&case).unwrap();
    }
    let fixture = Arc::new(fixture.with_overlay(&overlay).unwrap());
    // the guard asks with the one Cloudflare token
    common::with_cloudflare_token(fixture.as_ref());
    Server { host: fixture.clone(), fixture }
}

fn server(test: &str) -> Server {
    server_with(test, "")
}

const GRAPHQL: &str = "http api.cloudflare.com/client/v4/graphql";
const UPLOAD: &str = "restic backup --quiet --tag nightly --pack-size 64 --exclude-file /var/lib/moi/staging/restic-excludes --exclude-caches ";

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }

    /// The off-site lines of a backup's log, without their timestamp and prefix.
    fn offsite(&self) -> (u8, Vec<String>) {
        let (code, out) = self.moi(&["backup"]);
        let lines = out
            .lines()
            .filter_map(|l| l.split_once("] ").map(|(_, rest)| rest))
            .filter(|l| l.starts_with("offsite: ") || l.starts_with("ERROR") || l.starts_with("Backup "))
            .map(|l| l.trim_start_matches("offsite: ").to_string())
            .collect();
        (code, lines)
    }

    fn restic(&self) -> Vec<String> {
        self.fixture.commands_run().into_iter().filter(|c| c.starts_with("restic ")).collect()
    }

    fn edit_config(&self, edit: impl FnOnce(String) -> String) {
        let path = Path::new("/etc/moi/moi.toml");
        let text = edit(self.host.read_to_string(path).unwrap());
        self.host.write(path, text.as_bytes(), 0o644).unwrap();
    }
}

const RUN: &str = "/mnt/storage/backups/2026-11-26_1200";

#[test]
fn a_whole_local_backup_goes_off_site_behind_every_guard() {
    let s = server("offsite-ok");
    let (code, lines) = s.offsite();
    assert_eq!(code, 0, "{lines:?}");
    assert_eq!(
        lines,
        [
            // PutObject + ListObjectsV2 are Class A; Get/Head Class B; deletes are free. Storage: per bucket
            // the largest size seen, summed (2 GB + 1 MB, and 1 GB).
            "R2 usage, last 30 days: Class A 1500/500000, Class B 9800/5000000, storage 3/8 GB",
            "uploading 15 paths (attempt 1)",
            "repository size: 2048 MB (limit 8 GB)",
            "state bundle saved",
            "done",
            &format!("Backup OK: {RUN}"),
        ]
    );
    // restic, in the script's order; no prune on a Thursday
    let restic = s.restic();
    assert_eq!(restic[0], "restic version");
    assert_eq!(restic[1], "restic unlock --quiet");
    assert!(restic[2].starts_with(&format!("{UPLOAD}{RUN}/db /etc/docker /etc/dokploy /etc/moi ")), "{}", restic[2]);
    assert!(
        restic[2].ends_with(" /var/lib/moi"),
        "the state directory, with the consistent copies of live databases in it: {}",
        restic[2]
    );
    assert!(!restic[2].contains("/mnt/storage/media") && !restic[2].contains("configs.tar.gz"));
    assert_eq!(
        restic[3..],
        [
            "restic forget --quiet --tag nightly --keep-daily 7 --keep-weekly 4 --keep-monthly 6",
            "restic stats --quiet --mode raw-data --json",
            "restic backup --quiet --tag moi-bundle --host atlas /var/lib/moi/state /etc/moi",
            "restic forget --quiet --tag moi-bundle --host atlas --keep-last 30 --keep-daily 30",
        ]
    );
    // the repository, its password and the keys are in restic's environment and nowhere else
    let env = s.fixture.environment_of("restic backup --quiet --tag nightly");
    let names: Vec<&str> = env.iter().map(|(k, _)| k.as_str()).collect();
    assert_eq!(names, ["RESTIC_REPOSITORY", "RESTIC_PASSWORD", "AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"]);
    assert_eq!(env[1].1, "FAKE-restic_password-value");
    let (_, out) = s.moi(&["backup", "--dry-run"]);
    for secret in [
        "FAKE-restic_password-value",
        "FAKE-restic_repository-value",
        "FAKE-r2_secret_access_key-value",
        "FAKE-cf_api_token-value",
    ] {
        assert!(
            !s.restic().iter().any(|c| c.contains(secret)) && !out.contains(secret),
            "{secret} on a command line or in output"
        );
    }
}

#[test]
fn what_restic_must_skip_is_written_for_it() {
    let s = server("offsite-excludes");
    // read the exclude file at the moment restic would (the run removes its staging directory afterwards)
    let seen: Arc<std::sync::Mutex<String>> = Arc::default();
    let (host, keep) = (s.host.clone(), seen.clone());
    s.fixture.on_command(
        "restic backup --quiet --tag nightly ...",
        Arc::new(move || {
            *keep.lock().unwrap() =
                host.read_to_string(Path::new("/var/lib/moi/staging/restic-excludes")).unwrap_or_default();
        }),
    );
    assert_eq!(s.offsite().0, 0);
    let excludes = seen.lock().unwrap().clone();
    let has = |line: &str| excludes.lines().any(|l| l == line);
    // patterns from the configuration, raw database files, the fungible, the tarballs
    for line in [
        "*/cache",
        "*/transcodes",
        "/etc/dokploy/logs",
        "/opt/services/outline/pgdata",
        "/mnt/storage/database/db-data",
        "/mnt/storage/media",
        "/var/lib/incus",
        "/mnt/storage/backups/*/configs.tar.gz",
    ] {
        assert!(has(line), "{line} should be excluded:\n{excludes}");
    }
    // live SQLite files: their consistent copies in staging are uploaded instead
    for line in [
        "/opt/services/monitoring/uptime-kuma/data/kuma.db",
        "/opt/services/monitoring/uptime-kuma/data/kuma.db-wal",
        "/var/lib/moi/moi.db",
    ] {
        assert!(has(line), "{line} should be excluded:\n{excludes}");
    }
    assert!(!s.host.exists(Path::new("/var/lib/moi/staging")), "staging is removed when the run is over");
}

#[test]
fn at_most_one_upload_per_interval() {
    let s = server("offsite-rate-limit");
    assert_eq!(s.offsite().0, 0);
    let uploads = |s: &Server| s.restic().iter().filter(|c| c.starts_with(UPLOAD)).count();
    assert_eq!(uploads(&s), 1);
    // a second run nineteen hours later: the local backup is taken, the upload is skipped — and that is a success
    s.fixture.advance(Duration::from_secs(19 * 3600));
    let (code, lines) = s.offsite();
    assert_eq!(code, 0);
    // the first upload was at 12:00 by the fixture's clock: twenty hours later is 08:00
    assert_eq!(lines[0], "not this time: the last upload was 19 h ago; once a day at most, next after 08:00 EST");
    assert_eq!(uploads(&s), 1);
    // twenty hours after the first one it uploads again
    s.fixture.advance(Duration::from_secs(3600));
    assert_eq!(s.offsite().1[1], "uploading 15 paths (attempt 1)");
    assert_eq!(uploads(&s), 2);
}

/// Seen on a real server: several backups a day, each over a gigabyte, added up to more than
/// `max_local` within `keep_local`. The night's run failed with "backups exceed 20 GB", nothing went
/// off this server, and the cleanup did not run after it. The oldest go to make room now, never
/// the run just made, and never one that is newer than the last copy off this server.
#[test]
fn past_the_limit_the_oldest_local_backups_go_and_the_run_succeeds() {
    use cestmoi::clean;
    const LIMIT: u64 = 2 << 20;
    let backups = Path::new("/mnt/storage/backups");
    let setup = |test: &str, runs: &[&str], uploaded: &str| {
        let s = server(test);
        s.edit_config(|t| t.replace("max_local = \"20GB\"", "max_local = \"2MB\""));
        for name in runs {
            s.host.create_dir_all(&backups.join(name), 0o700).unwrap();
            s.host.write(&backups.join(name).join("configs.tar.gz"), &vec![7u8; 300_000], 0o600).unwrap();
        }
        let db = StateDir::new("/var/lib/moi");
        db.ensure(s.host.as_ref()).unwrap();
        let at = cestmoi::host::unix_seconds(parse_rfc3339(uploaded).unwrap());
        db.open_db(s.host.as_ref()).unwrap().set_setting("offsite.last_upload", &at.to_string());
        s
    };
    let left = |s: &Server| {
        let mut names = s.host.read_dir(backups).unwrap();
        names.sort();
        names
    };
    let uploads =
        |s: &Server| s.restic().iter().filter(|c| c.starts_with("restic backup --quiet --tag nightly")).count();
    let lines = |out: &str| -> Vec<String> {
        out.lines().filter_map(|l| l.split_once("] ").map(|(_, rest)| rest.to_string())).collect()
    };

    // six nights within keep_local (7d), the last of them uploaded at 03:35, and two runs since
    let nights = [
        "2026-11-20_0330",
        "2026-11-21_0330",
        "2026-11-22_0330",
        "2026-11-23_0330",
        "2026-11-24_0330",
        "2026-11-25_0330",
    ];
    let since = ["2026-11-25_1500", "2026-11-25_1800"];
    let all: Vec<&str> = nights.iter().chain(&since).copied().collect();
    let s = setup("offsite-room", &all, "2026-11-25T08:35:00Z");
    let (code, out) = s.moi(&["backup"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("ERROR"), "{out}");
    assert_eq!(uploads(&s), 1, "the run went off this server");
    let kept = left(&s);
    let gone: Vec<&str> = all.iter().copied().filter(|name| !kept.iter().any(|k| k == name)).collect();
    // the oldest, in their order, and no more of them than it takes
    assert!(!gone.is_empty() && gone[..] == nights[..gone.len()], "{gone:?}");
    let size = |name: &str| cestmoi::backup::run::tree_size(s.host.as_ref(), &backups.join(name));
    let total: u64 = kept.iter().map(|name| size(name)).sum();
    assert!(total <= LIMIT && total + 300_000 > LIMIT, "{total}");
    assert!(kept.iter().any(|k| k == "2026-11-26_1200"), "the run just made stays: {kept:?}");
    // each a change, as the age rule's are
    let files = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), Some("/etc/moi/secrets.toml".into()));
    let config = Arc::new(cestmoi::config::load(s.host.as_ref(), &files).unwrap().config);
    let state = StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    for name in &gone {
        let (why, undo): (String, String) = db
            .conn()
            .query_row(
                "SELECT why, undo FROM changes WHERE what = ?1",
                [format!("the backup /mnt/storage/backups/{name}")],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .expect("a change");
        assert_eq!(
            why,
            "the backups on this server added up to more than 2.0 MB (`backup.max_local`), and it was the oldest"
        );
        assert_eq!(undo, "none here: the copies off this server keep older days");
    }
    // the cleanup after it runs: the last backup did not fail
    let daily = clean::daily(&s.host, &config, &files, &state, &db);
    assert_eq!(daily.skipped, "", "{daily:?}");

    // every run is newer than the last copy off this server, and the upload waits for its interval:
    // none goes, and the run is no failure
    let hours_ago = "2026-11-26T15:00:00Z";
    let s = setup("offsite-room-kept", &["2026-11-26_1030", "2026-11-26_1045", "2026-11-26_1100"], hours_ago);
    for name in ["2026-11-26_1110", "2026-11-26_1120", "2026-11-26_1130", "2026-11-26_1140", "2026-11-26_1150"] {
        s.host.create_dir_all(&backups.join(name), 0o700).unwrap();
        s.host.write(&backups.join(name).join("configs.tar.gz"), &vec![7u8; 300_000], 0o600).unwrap();
    }
    let before = left(&s);
    let (code, out) = s.moi(&["backup"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(uploads(&s), 0, "{out}");
    assert_eq!(left(&s).len(), before.len() + 1, "none went");
    assert!(
        lines(&out).contains(
            &"Over 2.0 MB for now: the backups that are left are newer than the last copy off this server, and go once the next one is there"
                .to_string()
        ),
        "{out}"
    );
    // the next night's run is uploaded, and then they may go
    s.fixture.advance(Duration::from_secs(86_400));
    let (code, out) = s.moi(&["backup"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(uploads(&s), 1);
    let kept = left(&s);
    assert!(!kept.iter().any(|k| k == "2026-11-26_1030"), "{kept:?}");
    assert!(kept.iter().any(|k| k == "2026-11-27_1200"), "{kept:?}");
    let total: u64 =
        kept.iter().map(|name| cestmoi::backup::run::tree_size(s.host.as_ref(), &backups.join(name))).sum();
    assert!(total <= LIMIT, "{total}");
}

#[test]
fn nothing_is_uploaded_when_the_account_is_past_its_limits_or_cannot_be_asked() {
    let usage = |ops: &str, storage: u64| {
        format!(
            r#"{GRAPHQL} 200 {{"data":{{"viewer":{{"accounts":[{{"ops":[{ops}],"sto":[{{"max":{{"payloadSize":{storage},"metadataSize":0}},"dimensions":{{"bucketName":"b"}}}}]}}]}}}},"errors":null}}"#
        )
    };
    let op = |action: &str, n: u64| format!(r#"{{"sum":{{"requests":{n}}},"dimensions":{{"actionType":"{action}"}}}}"#);
    let refused = "ERROR: R2 usage past the safety limit, refusing to upload (check the R2 dashboard)";
    let cases: Vec<(&str, String, String)> = vec![
        (
            "class-a",
            usage(&op("PutObject", 500_000), 0),
            "R2 usage, last 30 days: Class A 500000/500000, Class B 0/5000000, storage 0/8 GB".into(),
        ),
        (
            "class-b",
            usage(&op("GetObject", 5_000_000), 0),
            "R2 usage, last 30 days: Class A 0/500000, Class B 5000000/5000000, storage 0/8 GB".into(),
        ),
        (
            "storage",
            usage(&op("DeleteObject", 9_000_000), 8 << 30),
            "R2 usage, last 30 days: Class A 0/500000, Class B 0/5000000, storage 8/8 GB".into(),
        ),
    ];
    for (name, net, usage_line) in cases {
        let s = server_with(&format!("offsite-r2-{name}"), &net);
        let (code, lines) = s.offsite();
        assert_eq!(code, 1, "{name}");
        assert_eq!(
            lines,
            [
                usage_line.as_str(),
                refused,
                "ERROR: off-site backup failed",
                &format!("Backup finished WITH ERRORS: {RUN}")
            ],
            "{name}"
        );
        assert!(!s.restic().iter().any(|c| c.starts_with("restic backup")), "{name}: nothing may be uploaded");
    }
    // usage cannot be read: fail closed
    for (name, net, error) in [
        (
            "down",
            "tcp 198.51.100.20:443 refused".to_string(),
            "ERROR: cannot read R2 usage from Cloudflare (refusing to upload)".to_string(),
        ),
        (
            "500",
            format!("{GRAPHQL} 500 oops"),
            "ERROR: cannot read R2 usage from Cloudflare (refusing to upload)".to_string(),
        ),
        (
            "not-json",
            format!("{GRAPHQL} 200 <html>"),
            "ERROR: cannot read R2 usage from Cloudflare (refusing to upload)".to_string(),
        ),
        (
            "errors",
            format!(r#"{GRAPHQL} 200 {{"data":null,"errors":[{{"message":"not authorized for that account"}}]}}"#),
            r#"ERROR: R2 usage query failed (refusing to upload): [{"message":"not authorized for that account"}]"#
                .to_string(),
        ),
        (
            "no-account",
            format!(r#"{GRAPHQL} 200 {{"data":{{"viewer":{{"accounts":[]}}}},"errors":null}}"#),
            "ERROR: R2 usage query failed (refusing to upload): null".to_string(),
        ),
    ] {
        let s = server_with(&format!("offsite-r2-{name}"), &net);
        let (code, lines) = s.offsite();
        assert_eq!((code, lines[0].as_str()), (1, error.as_str()), "{name}");
        assert!(!s.restic().iter().any(|c| c.starts_with("restic backup")), "{name}: nothing may be uploaded");
    }
    // the monitor is told the run failed
    let s = server_with("offsite-r2-push", &format!("{GRAPHQL} 500 oops"));
    assert_eq!(s.moi(&["backup", "--json"]).0, 1);
    let db = StateDir::new("/var/lib/moi").open_db(s.host.as_ref()).unwrap();
    assert_eq!(
        db.conn().query_row("SELECT message FROM backup_runs", [], |r| r.get::<_, String>(0)).unwrap(),
        "ERROR: off-site backup failed"
    );
}

#[test]
fn a_failed_upload_is_tried_once_more_after_ten_minutes() {
    // fails, then works
    let s = server("offsite-retry");
    s.fixture.add_command_then("restic backup --quiet --tag nightly ...", 1, "");
    s.fixture.add_command_then("restic backup --quiet --tag nightly ...", 0, "");
    let before = s.host.now();
    let (code, lines) = s.offsite();
    assert_eq!(code, 0, "{lines:?}");
    assert_eq!(
        lines[1..4],
        [
            "uploading 15 paths (attempt 1)",
            "backup failed (1), retrying in 10 minutes",
            "uploading 15 paths (attempt 2)"
        ]
    );
    assert_eq!(s.host.now().duration_since(before).unwrap(), Duration::from_secs(600));
    // fails twice: the run has failed, and no upload is on record (the next run tries again)
    let s = server("offsite-retry-fails");
    s.fixture.add_command("restic backup --quiet --tag nightly ...", 1, "");
    let (code, lines) = s.offsite();
    assert_eq!(code, 1);
    assert_eq!(
        lines[3..],
        [
            "uploading 15 paths (attempt 2)",
            "ERROR: restic backup failed (1)",
            "ERROR: off-site backup failed",
            &format!("Backup finished WITH ERRORS: {RUN}")
        ]
    );
    assert!(!s.restic().iter().any(|c| c.starts_with("restic forget")), "no retention after a failed upload");
    s.fixture.add_command("restic backup --quiet --tag nightly ...", 0, "");
    assert_eq!(s.offsite().1[1], "uploading 15 paths (attempt 1)", "not rate-limited by an upload that failed");
}

#[test]
fn files_restic_could_not_read_are_a_warning() {
    let s = server("offsite-exit-3");
    s.fixture.add_command("restic backup --quiet --tag nightly ...", 3, "");
    let (code, lines) = s.offsite();
    assert_eq!(code, 0);
    assert_eq!(lines[2], "warning: some files could not be read (snapshot still saved)");
    assert_eq!(lines.last().unwrap(), &format!("Backup OK: {RUN}"));
}

#[test]
fn pruning_and_the_integrity_check_happen_on_the_configured_day() {
    let s = server("offsite-sunday");
    // Sunday noon in New York
    s.fixture.set_now(parse_rfc3339("2026-11-29T17:00:00Z").unwrap());
    let (code, lines) = s.offsite();
    assert_eq!(code, 0, "{lines:?}");
    assert_eq!(lines[2..4], ["retention + prune", "integrity check (re-reads 2% of the data)"]);
    let restic = s.restic();
    assert!(restic.contains(
        &"restic forget --quiet --tag nightly --keep-daily 7 --keep-weekly 4 --keep-monthly 6 --prune".to_string()
    ));
    assert!(restic.contains(&"restic check --quiet --read-data-subset=2%".to_string()));
    // each of them failing fails the run
    for (command, error) in [
        (
            "restic forget --quiet --tag nightly --keep-daily 7 --keep-weekly 4 --keep-monthly 6 --prune",
            "ERROR: restic forget/prune failed",
        ),
        ("restic check --quiet --read-data-subset=2%", "ERROR: restic check failed"),
    ] {
        let s = server(&format!("offsite-sunday-{}", error.len()));
        s.fixture.set_now(parse_rfc3339("2026-11-29T17:00:00Z").unwrap());
        s.fixture.add_command(command, 1, "");
        let (code, lines) = s.offsite();
        assert_eq!(code, 1);
        assert!(lines.contains(&error.to_string()), "{lines:?}");
    }
    // on other days a failing forget
    let s = server("offsite-forget-fails");
    s.fixture.add_command("restic forget --quiet --tag nightly --keep-daily 7 --keep-weekly 4 --keep-monthly 6", 1, "");
    assert!(s.offsite().1.contains(&"ERROR: restic forget failed".to_string()));
}

#[test]
fn a_repository_at_its_ceiling_fails_the_run() {
    let s = server("offsite-repo-size");
    s.fixture.add_command("restic stats --quiet --mode raw-data --json", 0, r#"{"total_size":8589934592}"#);
    let (code, lines) = s.offsite();
    assert_eq!(code, 1);
    assert_eq!(lines[2..4], ["repository size: 8192 MB (limit 8 GB)", "ERROR: repository near the free tier"]);
    // restic missing altogether
    let s = server("offsite-no-restic");
    s.fixture.add_command("restic version", 127, "");
    assert_eq!(s.offsite().1[0], "ERROR: restic is not installed (package restic)");
}

// ------------------------------------------------------------------ the state bundle

/// What `moi push` says when it uploaded.
const SAVED: &str =
    "moi's state (configuration, history and records) is saved off this server, for `moi pull` on a new one\n";

#[test]
fn push_stores_the_bundle_only_when_something_changed() {
    let s = server("bundle-push");
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    let pushes =
        |s: &Server| s.restic().iter().filter(|c| c.starts_with("restic backup --quiet --tag moi-bundle")).count();
    let (code, out) = s.moi(&["push"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with(SAVED), "{out}");
    // the upload is a change, in the summary and kept for `moi log`
    assert!(out.contains("    - moi's state in the off-site backup repository: not known: moi.db has"), "{out}");
    assert_eq!(pushes(&s), 1);
    assert_eq!(
        s.restic().last().unwrap(),
        "restic forget --quiet --tag moi-bundle --host atlas --keep-last 30 --keep-daily 30"
    );
    // nothing changed: nothing is stored
    assert_eq!(
        s.moi(&["push"]),
        (
            0,
            "nothing was uploaded: moi's state has not changed since the last upload (`moi push --force` uploads it anyway)\n"
                .to_string()
        )
    );
    assert_eq!(pushes(&s), 1);
    assert_eq!(s.moi(&["push", "--force"]).0, 0);
    assert_eq!(pushes(&s), 2);
    // the configuration changed
    s.edit_config(|t| format!("{t}\n# a note\n"));
    assert!(s.moi(&["push"]).1.starts_with(SAVED));
    // the recorded state changed
    s.host.write(Path::new("/etc/hosts"), b"127.0.0.1 localhost changed\n", 0o644).unwrap();
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    assert!(s.moi(&["push"]).1.starts_with(SAVED));
    assert_eq!(pushes(&s), 4);
    // restic refusing is an error that says why
    s.fixture.add_command("restic backup --quiet --tag moi-bundle --host atlas /var/lib/moi/state /etc/moi", 1, "");
    let (code, err) = s.moi(&["push", "--force"]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("the copy of moi's state was not uploaded: restic backup stopped with exit code 1"),
        "{err}"
    );

    // without an off-site repository there is nowhere to push to
    let s = server("bundle-push-none");
    s.edit_config(|t| {
        let start = t.find("[backup.offsite]").unwrap();
        let end = t.find("# ------------------------------------------------------------------ restore").unwrap();
        format!("{}{}", &t[..start], &t[end..])
    });
    let (code, err) = s.moi(&["push"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("nothing was uploaded: backups have no place off this server yet"), "{err}");
    assert!(err.contains("`moi cloudflare r2 --backup`"), "the error names the command that fixes it: {err}");
}

#[test]
fn the_daemon_pushes_after_a_change_at_most_once_an_hour() {
    let s = server("bundle-daemon");
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded).unwrap();
    daemon.tick().unwrap();
    let pushes =
        |s: &Server| s.restic().iter().filter(|c| c.starts_with("restic backup --quiet --tag moi-bundle")).count();
    // each change is of another file: one file changing alone, time after time, changes by itself and
    // leaves the history
    let mut change = |n: u32| {
        let file = if n.is_multiple_of(2) { "/etc/hosts" } else { "/etc/sysctl.d/99-homelab.conf" };
        s.host.write(Path::new(file), format!("# v{n}\n").as_bytes(), 0o644).unwrap();
        daemon.file_changed(Path::new(file));
        s.fixture.advance(Duration::from_secs(120));
        daemon
            .tick()
            .unwrap()
            .into_iter()
            .find(|(name, _)| name == "snapshot")
            .map(|(_, o)| o.message)
            .unwrap_or_default()
    };
    assert!(change(1).ends_with("; state bundle pushed"));
    assert_eq!(pushes(&s), 1);
    // more changes within the hour are recorded locally and wait
    for n in 2..5 {
        assert!(!change(n).contains("state bundle"));
    }
    assert_eq!(pushes(&s), 1);
    s.fixture.advance(Duration::from_secs(3600));
    let fifth = change(5);
    assert!(fifth.ends_with("; state bundle pushed"), "{fifth}");
    assert_eq!(pushes(&s), 2);
}

const SNAPSHOTS: &str = r#"[{"time":"2026-11-25T08:41:10.123456789Z","hostname":"atlas","tags":["moi-bundle"],"paths":["/etc/moi","/var/lib/moi/state"],"id":"aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111aaaa1111","short_id":"aaaa1111"},{"time":"2026-11-26T08:41:12.5Z","hostname":"atlas","tags":["moi-bundle"],"paths":["/etc/moi","/var/lib/moi/state"],"id":"bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222","short_id":"bbbb2222"}]"#;

#[test]
fn pull_restores_the_latest_bundle_and_says_what_comes_next() {
    // a new machine: nothing of moi on it but the binary
    let bare = |test: &str| {
        let case = common::scratch(&format!("{test}-case"));
        std::fs::write(case.join("absent"), "/etc/moi\n").unwrap();
        let fixture = Arc::new(
            FixtureHost::open(&common::fixture_dir("atlas"))
                .unwrap()
                .with_case(&case)
                .unwrap()
                .with_overlay(&common::scratch(test))
                .unwrap(),
        );
        Server { host: fixture.clone(), fixture }
    };
    let s = bare("bundle-pull");
    let dir = "/var/lib/moi/restore/2026-11-26T170000Z";
    s.fixture.add_command("restic snapshots --tag moi-bundle --json", 0, SNAPSHOTS);
    s.fixture.add_command(
        &format!("restic restore bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222 --target {dir}"),
        0,
        "",
    );
    // no repository named
    assert_eq!(
        s.moi(&["pull"]),
        (2, "moi does not know where this server's backups are, and nothing was downloaded: run `moi pull` at a terminal on this machine (it asks for the address on your recovery card, its password and its keys)".to_string())
    );
    s.fixture.set_env("RESTIC_PASSWORD", "FAKE-typed-password");
    s.fixture.set_env("AWS_ACCESS_KEY_ID", "FAKE-id");
    s.fixture.set_env("AWS_SECRET_ACCESS_KEY", "FAKE-key");
    let (code, out) = s.moi(&["pull", "--repository", "s3:https://FAKE.r2.example.com/bucket"]);
    assert!(s.fixture.asked().is_empty(), "everything is in the environment");
    assert_eq!(code, 0, "{out}");
    assert!(
        out.starts_with(&format!(
            "the moi state of atlas from 2026-11-26 03:41 EST (its configuration, history and records, for `moi restore`) is downloaded to {dir}\nnext, on this machine: `moi restore --dry-run` shows what a rebuild from it would do, and changes nothing\n"
        )),
        "{out}"
    );
    // DD of QA pass 3: the copy is a change, with its size and when it goes
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains(&format!("{dir}: none: a new directory, named for this pull → a copy of the bundle,")),
        "{out}"
    );
    assert!(flat.contains("moi's daily job removes it 14 days after it was pulled, the newest copy aside"), "{out}");
    // an older copy, past its days, goes; the newest stays whatever its age
    let old = "/var/lib/moi/restore/2026-10-01T120000Z";
    s.host.create_dir_all(Path::new(old), 0o700).unwrap();
    s.host.write(Path::new(&format!("{old}/marker")), b"x", 0o600).unwrap();
    s.fixture.advance(std::time::Duration::from_secs(30 * 86_400));
    assert_eq!(cestmoi::bundle::prune_pulled(s.host.as_ref(), Path::new("/var/lib/moi")), 1);
    assert!(!s.host.exists(Path::new(old)) && s.host.exists(Path::new(dir)));
    let changes = s.host.changes().take();
    assert!(
        changes.iter().any(|c| c.what == old && c.undo.as_deref() == Some("`moi pull` brings the newest again")),
        "{changes:?}"
    );
    // the newest snapshot, into a private directory; the repository goes to restic in its environment
    assert_eq!(
        s.restic(),
        [
            "restic snapshots --tag moi-bundle --json".to_string(),
            format!("restic restore bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222 --target {dir}")
        ]
    );
    assert_eq!(s.host.metadata(Path::new(dir)).unwrap().mode, 0o700);
    assert_eq!(
        s.fixture.environment_of("restic snapshots"),
        [("RESTIC_REPOSITORY".to_string(), "s3:https://FAKE.r2.example.com/bucket".to_string())]
    );

    // typed at the prompt when the environment has none
    let s2 = bare("bundle-pull-prompt");
    s2.fixture.add_command("restic snapshots --tag moi-bundle --json", 0, "[]");
    s2.fixture.answer("FAKE-typed-password");
    let (code, err) = s2.moi(&["pull", "--repository", "/srv/repo"]);
    assert_eq!(
        (code, err.as_str()),
        (
            2,
            "this repository holds no copy of moi's state (no snapshot tagged moi-bundle), and nothing was downloaded: check that the address is the one on your recovery card, and run `moi pull` again"
        )
    );
    assert_eq!(
        s2.fixture.environment_of("restic snapshots")[1],
        ("RESTIC_PASSWORD".to_string(), "FAKE-typed-password".to_string())
    );
    // asked without echo: what is typed is not shown
    let asked = s2.fixture.asked_secret();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].starts_with("\nThe backups' password (the restic repository's)\n"), "{asked:#?}");
    assert!(asked[0].ends_with("Repository password: (not shown as you type) "), "{asked:#?}");
    // an S3 repository's keys too
    let s5 = bare("bundle-pull-s3");
    s5.fixture.add_command("restic snapshots --tag moi-bundle --json", 0, "[]");
    for answer in ["FAKE-typed-password", "FAKE-typed-id", "FAKE-typed-key"] {
        s5.fixture.answer(answer);
    }
    s5.moi(&["pull", "--repository", "s3:https://FAKE.r2.example.com/bucket"]);
    // the password and the Secret Access Key are not shown as they are typed; the key's ID is
    assert_eq!(s5.fixture.asked_secret().len(), 2);
    assert!(s5.fixture.asked().iter().any(|q| q.ends_with("Access Key ID: ")), "{:#?}", s5.fixture.asked());
    assert_eq!(
        s5.fixture.environment_of("restic snapshots")[2..],
        [
            ("AWS_ACCESS_KEY_ID".to_string(), "FAKE-typed-id".to_string()),
            ("AWS_SECRET_ACCESS_KEY".to_string(), "FAKE-typed-key".to_string())
        ]
    );
    // no password anywhere and nobody answers: restic is not even started
    let s4 = bare("bundle-pull-silent");
    let (code, err) = s4.moi(&["pull", "--repository", "s3:https://FAKE.r2.example.com/bucket"]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with(
            "the backups cannot be opened without their password, and nothing was downloaded: run `moi pull` again"
        ),
        "{err}"
    );
    assert_eq!(s4.restic(), Vec::<String>::new());
    // a wrong password, as restic reports it
    let s3 = server("bundle-pull-wrong");
    s3.fixture.add_command("restic snapshots --tag moi-bundle --json", 1, "");
    assert!(
        s3.moi(&["pull"]).1.starts_with("the backups could not be read, and nothing was downloaded: "),
        "a configured machine pulls from its own repository"
    );
}

#[test]
fn the_recovery_card_names_what_to_keep_and_contains_none_of_it() {
    let s = server("bundle-card");
    let (code, card) = s.moi(&["recovery-card"]);
    assert_eq!(code, 0, "{card}");
    assert!(card.starts_with("Recovery card for atlas\n"), "{card}");
    for line in [
        "[ ] restic repository URL      secret `restic_repository`",
        "[ ] restic repository password secret `restic_password`",
        "[ ] AWS_ACCESS_KEY_ID          secret `r2_access_key_id`",
        "[ ] AWS_SECRET_ACCESS_KEY      secret `r2_secret_access_key`",
        "    backups are tagged `nightly`, the state bundle `moi-bundle`, host `atlas`",
        "    The values of these secrets are on this server only, in /etc/moi/secrets.toml, and that file is inside",
        "    the backup they unlock: keep the values themselves. At a terminal, `moi recovery-card`",
        "[ ] Uptime Kuma login          http://uptime.home (Kuma's own data comes back with the backup)",
        "[ ] not backed up: /mnt/storage/media — media library — temporary, re-downloadable",
    ] {
        assert!(card.contains(&format!("{line}\n")), "missing {line:?} in:\n{card}");
    }
    // commands to type on the new machine, with nothing to fill in
    assert!(card.contains("  1. curl -fsSL https://get.prabhas.io/moi/install.sh | sh\n"), "{card}");
    assert!(card.ends_with("  5. moi restore                   (asks before each step)\n"), "{card}");
    assert!(!card.contains('<'), "{card}");
    // not one secret value, in either form of the output
    let json = s.moi(&["recovery-card", "--json"]).1;
    let secrets = std::fs::read_to_string(common::fixture_dir("atlas").join("secrets")).unwrap();
    for secret in secrets.lines().filter(|l| !l.starts_with('#') && !l.trim().is_empty()) {
        assert!(!card.contains(secret) && !json.contains(secret), "the card prints a secret: {secret}");
    }
    // a server without off-site backup is told what that means
    s.edit_config(|t| {
        let start = t.find("[backup.offsite]").unwrap();
        let end = t.find("# ------------------------------------------------------------------ restore").unwrap();
        format!("{}{}", &t[..start], &t[end..])
    });
    assert!(
        s.moi(&["recovery-card"])
            .1
            .contains("[!] No off-site backup is configured: if this machine is lost, so is everything on it.\n")
    );
}

#[test]
fn the_recovery_card_shows_the_values_once_after_a_yes_and_remembers_they_are_kept() {
    let s = server("bundle-card-values");
    let secrets = std::fs::read_to_string(common::fixture_dir("atlas").join("root/etc/moi/secrets.toml")).unwrap();
    let password = secrets
        .lines()
        .find_map(|l| l.strip_prefix("restic_password = \""))
        .and_then(|rest| rest.strip_suffix('"'))
        .expect("the fixture's restic password")
        .to_string();
    // moi status reminds while nobody said the values are kept off the server
    let (_, status) = s.moi(&["status"]);
    assert!(
        status.contains("recovery card: the values of restic_repository, restic_password, r2_access_key_id, r2_secret_access_key are on this server only"),
        "{status}"
    );
    // at a terminal: a no shows nothing, and a no to "kept" changes nothing
    s.fixture.answer("n");
    s.fixture.answer("n");
    let (_, card) = s.moi(&["recovery-card"]);
    assert!(!card.contains(&password), "{card}");
    assert!(s.moi(&["status"]).1.contains("recovery card:"));
    // a yes shows each value once, and a yes to "kept" stops the reminder
    s.fixture.answer("y");
    s.fixture.answer("y");
    let (_, card) = s.moi(&["recovery-card"]);
    assert_eq!(card.matches(&password).count(), 1, "{card}");
    assert!(card.contains(&format!("  restic repository password (restic_password): {password}\n")), "{card}");
    assert!(card.contains("Remembered: `moi status` no longer reminds you of the recovery card."), "{card}");
    assert!(!s.moi(&["status"]).1.contains("recovery card:"));
    // the next card says so, and asks nothing
    let asked = s.fixture.asked().len();
    let (_, card) = s.moi(&["recovery-card"]);
    assert!(
        card.contains("You said on Nov 26 that their values are kept somewhere that is not this server."),
        "{card}"
    );
    assert_eq!(s.fixture.asked().len(), asked);
    // --json never asks and never shows a value
    let json = s.moi(&["recovery-card", "--json"]).1;
    assert!(!json.contains(&password), "{json}");
}

#[test]
fn restic_gets_a_cache_of_mois_where_the_service_has_no_home() {
    // a shell, and a service on most systems: restic keeps its cache below $HOME
    let s = server("restic-cache-home");
    s.fixture.add_command("restic snapshots --tag moi-bundle --json", 0, SNAPSHOTS);
    s.fixture.add_command("restic restore...", 0, "");
    s.fixture.set_env("RESTIC_PASSWORD", "FAKE-typed-password");
    assert_eq!(s.moi(&["pull", "--repository", "/srv/repo"]).0, 0);
    let named =
        |s: &Server| s.fixture.environment_of("restic snapshots").iter().any(|(key, _)| key == "RESTIC_CACHE_DIR");
    assert!(!named(&s));
    // Arch's systemd gives a service of root no HOME, and restic stops without a place for its cache
    let s = server("restic-cache-none");
    s.fixture.add_command("restic snapshots --tag moi-bundle --json", 0, SNAPSHOTS);
    s.fixture.add_command("restic restore...", 0, "");
    s.fixture.set_env("RESTIC_PASSWORD", "FAKE-typed-password");
    s.fixture.set_env("HOME", "");
    assert_eq!(s.moi(&["pull", "--repository", "/srv/repo"]).0, 0);
    let env = s.fixture.environment_of("restic snapshots");
    assert!(env.contains(&("RESTIC_CACHE_DIR".to_string(), "/var/cache/moi/restic".to_string())), "{env:?}");
}

#[test]
fn where_selinux_is_on_a_restore_that_stops_over_labels_is_run_again_without_them() {
    let id = "bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222bbbb2222";
    let dir = "/var/lib/moi/restore/2026-11-26T170000Z";
    let refused = "ignoring error for /etc/moi/moi.toml: failed to remove xattr security.selinux: permission denied\nignoring error for /var/lib/moi/state/NOTES.md: failed to remove xattr security.selinux: permission denied\nFatal: There were 2 errors\n";
    let with = |test: &str, selinux: bool| {
        let s = server(test);
        s.fixture.add_command("restic snapshots --tag moi-bundle --json", 0, SNAPSHOTS);
        s.fixture.add_command_failing(&format!("restic restore {id} --target {dir}"), 1, refused);
        s.fixture.add_command(&format!("restic restore {id} --target {dir} --exclude-xattr security.selinux"), 0, "");
        s.fixture.set_env("RESTIC_PASSWORD", "FAKE-typed-password");
        if selinux {
            s.host.create_dir_all(Path::new("/sys/fs/selinux"), 0o755).unwrap();
            s.host.write(Path::new("/sys/fs/selinux/enforce"), b"1", 0o644).unwrap();
        }
        let done = s.moi(&["pull", "--repository", "/srv/repo"]);
        (done, s.restic().iter().filter(|line| line.starts_with("restic restore")).count())
    };
    let ((code, out), restores) = with("restore-labels-selinux", true);
    assert_eq!((code, restores), (0, 2), "{out}");
    // without SELinux nothing is tried again, and what restic said first is shown, not only its count
    let ((code, out), restores) = with("restore-labels-none", false);
    assert_eq!((code, restores), (2, 1), "{out}");
    assert_eq!(
        out,
        "the copy of moi's state could not be downloaded completely (Fatal: There were 2 errors)\n  ignoring error for /etc/moi/moi.toml: failed to remove xattr security.selinux: permission denied\n  ignoring error for /var/lib/moi/state/NOTES.md: failed to remove xattr security.selinux: permission denied\n`moi pull` tries again"
    );
}

/// Data nobody uses goes only once an off-site backup holds it as it is: the daily cleanup hands it
/// to the next upload and leaves it, `moi clean` takes a backup only when the last one does not
/// hold it, and right after a backup that does it takes none and says which backup holds what it
/// removes. The removal's undo restores it from that backup, and it is the owner's from then on.
#[test]
fn data_goes_only_after_a_backup_that_holds_it_and_no_backup_is_taken_when_one_does() {
    use cestmoi::clean;
    let s = server("offsite-clean-data");
    // what a test writes is dated by the real clock: the server's clock is put past it
    s.fixture.advance(Duration::from_secs(90 * 86_400));
    s.host.create_dir_all(Path::new("/opt/old-notes"), 0o755).unwrap();
    s.host.write(Path::new("/opt/old-notes/notes.txt"), b"what nobody reads any more\n", 0o644).unwrap();
    let files = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), Some("/etc/moi/secrets.toml".into()));
    let config = Arc::new(cestmoi::config::load(s.host.as_ref(), &files).unwrap().config);
    let state = StateDir::new("/var/lib/moi");
    let uploads =
        |s: &Server| s.restic().iter().filter(|c| c.starts_with("restic backup --quiet --tag nightly")).count();
    let there = |s: &Server| s.host.exists(Path::new("/opt/old-notes/notes.txt"));

    // the night's backup, which knows nothing of the directory yet; then the daily cleanup
    assert_eq!(s.moi(&["backup"]).0, 0);
    assert_eq!(uploads(&s), 1);
    {
        let db = state.open_db(s.host.as_ref()).unwrap();
        let found = clean::survey(&s.host, &config, &state, Some(&db));
        let item = found.items.iter().find(|i| i.what == "/opt/old-notes").expect("the directory is left over");
        assert_eq!(item.goes, clean::Goes::AfterBackup);
        let daily = clean::daily(&s.host, &config, &files, &state, &db);
        assert!(daily.waiting >= 1, "{daily:?}");
    }
    assert!(there(&s), "no backup holds it: it stays");

    // `moi clean` now: the last backup does not hold it, so one is taken; the upload waits for its
    // interval, so the directory stays, and the answer says so
    s.fixture.answer("y");
    let (_, out) = s.moi(&["clean"]);
    assert!(out.contains("A backup first: the last one does not hold "), "{out}");
    assert!(out.contains("stays: /opt/old-notes (no backup holds it yet"), "{out}");
    assert!(there(&s));

    // the next night's backup takes it along
    s.fixture.advance(Duration::from_secs(86_400));
    assert_eq!(s.moi(&["backup"]).0, 0);
    assert_eq!(uploads(&s), 2);
    let upload = s.restic().into_iter().rfind(|c| c.starts_with("restic backup --quiet --tag nightly")).unwrap();
    assert!(upload.split(' ').any(|path| path == "/opt/old-notes"), "{upload}");

    // `moi clean` right after it: no backup, one yes, nothing typed
    let runs = s.fixture.commands_run().len();
    s.fixture.answer("y");
    let (_, out) = s.moi(&["clean"]);
    assert_eq!(uploads(&s), 2, "a backup was taken though the last one holds everything:\n{out}");
    assert!(
        !s.fixture.commands_run()[runs..].iter().any(|c| c.starts_with("restic ")),
        "{:?}",
        &s.fixture.commands_run()[runs..]
    );
    assert!(
        out.contains("No backup was needed: the backup of ") && out.contains(" holds everything removed here."),
        "{out}"
    );
    assert!(!there(&s), "{out}");
    let asked = s.fixture.asked().join("\n");
    assert!(!asked.contains("Type "), "{asked}");
    let said = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(said.contains("restores /opt/old-notes from the backup that holds it"), "{out}");

    // its undo: restored from the backup, and the owner's from then on
    let (_, undos) = s.moi(&["undo"]);
    let line = undos.lines().find(|l| l.contains("restores /opt/old-notes")).unwrap_or_else(|| panic!("{undos}"));
    let code = line.split("moi undo ").nth(1).unwrap().split(['`', ' ']).next().unwrap().to_string();
    let host = s.host.clone();
    s.fixture.on_command(
        "restic restore latest --path /opt/old-notes --include /opt/old-notes --target /",
        Arc::new(move || {
            host.create_dir_all(Path::new("/opt/old-notes"), 0o755).unwrap();
            host.write(Path::new("/opt/old-notes/notes.txt"), b"what nobody reads any more\n", 0o644).unwrap();
        }),
    );
    s.fixture.add_command("restic restore latest --path /opt/old-notes --include /opt/old-notes --target /", 0, "");
    let (code, out) = s.moi(&["undo", &code, "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(there(&s), "{out}");
    let db = state.open_db(s.host.as_ref()).unwrap();
    let found = clean::survey(&s.host, &config, &state, Some(&db));
    assert!(!found.items.iter().any(|i| i.what == "/opt/old-notes"), "{:#?}", found.items);
    assert!(found.kept.iter().any(|k| k == "/opt/old-notes"), "{:?}", found.kept);
}
