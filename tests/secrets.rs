//! `moi secret set|list|unset` and asking for a missing secret.
//! Spec: ARCHITECTURE.md § Config (Secrets from the command line). Everything runs against fixture hosts.

#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::host::{FixtureHost, Host};
use common::fake_kuma::FakeKuma;

const SECRETS: &str = "/etc/moi/secrets.toml";

fn moi(host: &Arc<FixtureHost>, args: &[&str]) -> (u8, String) {
    let mut out = Vec::new();
    let host: Arc<dyn Host> = host.clone();
    match cli::execute(&cli::parse(args).unwrap(), host, &mut out) {
        Ok(()) => (0, String::from_utf8(out).unwrap()),
        Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
    }
}

fn secrets(host: &FixtureHost) -> String {
    host.read_to_string(Path::new(SECRETS)).unwrap()
}

const CONFIG: &str = "[monitors.kuma]\nurl = \"http://127.0.0.1:3001\"\nusername = \"secret:kuma_username\"\npassword = \"secret:kuma_password\"\n";

#[test]
fn set_appends_a_new_key_and_keeps_comments_and_order() {
    let host = common::minimal_rw("secrets-set-new");
    let before = "# the owner's notes\n[secrets]\n# Kuma\nkuma_username = \"admin\" # kept\n\n# backups\nrestic_password = \"FAKE-old\"\n";
    common::write_config(&host, "", Some(before));
    host.set_stdin("FAKE-new-value\n");
    let (code, out) = moi(&host, &["secret", "set", "kuma_password", "--stdin"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        out,
        "no setting in /etc/moi/moi.toml refers to kuma_password yet: a setting uses it as \"secret:kuma_password\"\n\nWhat changed in this run (1 change):\n  This server\n    - secret kuma_password in /etc/moi/secrets.toml: none: the file had none\n      → the value typed (not shown); because you ran `moi secret set`; undo:\n      `moi secret unset kuma_password`\nEvery change is kept: `moi log` shows them again, with what made each.\n"
    );
    assert_eq!(
        secrets(&host),
        "# the owner's notes\n[secrets]\n# Kuma\nkuma_username = \"admin\" # kept\n\n# backups\nrestic_password = \"FAKE-old\"\nkuma_password = \"FAKE-new-value\"\n"
    );
    assert_eq!(host.metadata(Path::new(SECRETS)).unwrap().mode, 0o600);
}

#[test]
fn set_replaces_an_existing_key_in_place() {
    let host = common::minimal_rw("secrets-set-replace");
    let before = "[secrets]\n# first\na = \"1\"\n  restic_password = 'FAKE-old' # trailing\nz = \"3\"\n";
    common::write_config(&host, "", Some(before));
    host.set_stdin("FAKE-with \"quotes\" and \\ back");
    let (code, out) = moi(&host, &["secret", "set", "restic_password", "--stdin"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        secrets(&host),
        "[secrets]\n# first\na = \"1\"\n  restic_password = \"FAKE-with \\\"quotes\\\" and \\\\ back\" # trailing\nz = \"3\"\n"
    );
    // what was written reads back as the value
    let loaded = cestmoi::config::secret_named(
        host.as_ref(),
        &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None),
        "restic_password",
    )
    .unwrap();
    assert_eq!(loaded.expose(), "FAKE-with \"quotes\" and \\ back");
}

#[test]
fn set_creates_a_missing_file_mode_600_owned_by_root() {
    let host = common::minimal_rw("secrets-set-create");
    common::write_config(&host, CONFIG, None);
    host.answer("FAKE-typed-value");
    let (code, out) = moi(&host, &["secret", "set", "kuma_username"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("    - secret kuma_username in /etc/moi/secrets.toml: none: the file had none\n      → the value typed (not shown)"), "{out}");
    // asked without echo; the question says what it is for, what is there, and where the value comes from
    let asked = host.asked_secret();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].starts_with("\nThe secret kuma_username (for monitors.kuma.username)\n"), "{asked:?}");
    assert!(asked[0].contains("  Now:      /etc/moi/secrets.toml has no value for kuma_username yet.\n"), "{asked:?}");
    assert!(
        asked[0].ends_with("The login you sign in to Uptime Kuma's web page with. moi signs in unattended, so the user must not have two-factor sign-in.\nkuma_username (not shown as you type) "),
        "{asked:?}"
    );
    assert_eq!(secrets(&host), "[secrets]\nkuma_username = \"FAKE-typed-value\"\n");
    let md = host.metadata(Path::new(SECRETS)).unwrap();
    assert_eq!(md.mode, 0o600);
    assert_eq!((md.uid, md.gid), (0, 0));
}

#[test]
fn set_reads_a_file_and_trims_the_trailing_newline() {
    let host = common::minimal_rw("secrets-set-file");
    common::write_config(&host, "", Some("[secrets]\n"));
    host.write(Path::new("/etc/moi/token"), b"FAKE-from-file\r\n", 0o600).unwrap();
    let (code, out) = moi(&host, &["secret", "set", "cloudflare_api_token", "--from-file", "/etc/moi/token"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(secrets(&host), "[secrets]\ncloudflare_api_token = \"FAKE-from-file\"\n");
}

#[test]
fn set_refuses_bad_names_empty_values_and_no_answer() {
    let host = common::minimal_rw("secrets-set-refuse");
    common::write_config(&host, "", Some("[secrets]\n"));
    let (code, out) = moi(&host, &["secret", "set", "bad-name", "--stdin"]);
    assert_eq!(code, 2);
    assert!(out.contains("letters, digits and _"), "{out}");
    host.set_stdin("\n");
    let (code, out) = moi(&host, &["secret", "set", "empty", "--stdin"]);
    assert_eq!(code, 2);
    assert!(out.contains("empty"), "{out}");
    // asked, and nothing is typed
    host.answer("");
    let (code, out) = moi(&host, &["secret", "set", "x"]);
    assert_eq!(code, 2);
    assert!(out.contains("nothing was typed: x is unchanged"), "{out}");
    assert_eq!(secrets(&host), "[secrets]\n");
}

#[test]
fn set_without_a_secrets_table_adds_one() {
    let host = common::minimal_rw("secrets-set-table");
    common::write_config(&host, "", Some("# nothing yet\n"));
    host.set_stdin("FAKE-v");
    assert_eq!(moi(&host, &["secret", "set", "a", "--stdin"]).0, 0);
    assert_eq!(secrets(&host), "# nothing yet\n\n[secrets]\na = \"FAKE-v\"\n");
}

#[test]
fn set_refuses_a_file_that_does_not_parse() {
    let host = common::minimal_rw("secrets-set-broken");
    common::write_config(&host, "", Some("[secrets\nx = 1\n"));
    host.set_stdin("FAKE-v");
    let (code, out) = moi(&host, &["secret", "set", "a", "--stdin"]);
    assert_eq!(code, 2);
    assert!(out.contains("does not parse"), "{out}");
    assert_eq!(secrets(&host), "[secrets\nx = 1\n");
}

#[test]
fn unset_removes_the_key_and_only_it() {
    let host = common::minimal_rw("secrets-unset");
    common::write_config(&host, "", Some("[secrets]\n# a's comment\na = \"FAKE-1\"\nb = \"FAKE-2\" # b\n"));
    let (code, out) = moi(&host, &["secret", "unset", "a"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        out,
        "\nWhat changed in this run (1 change):\n  This server\n    - secret a in /etc/moi/secrets.toml: a value (not shown) → gone; because\n      you ran `moi secret unset`; the old one is in\n      /var/lib/moi/archive/secrets/a-2026-03-01T120000Z; undo: `moi secret\n      set a --from-file /var/lib/moi/archive/secrets/a-2026-03-01T120000Z`\nEvery change is kept: `moi log` shows them again, with what made each.\n"
    );
    assert_eq!(secrets(&host), "[secrets]\n# a's comment\nb = \"FAKE-2\" # b\n");
    let (code, out) = moi(&host, &["secret", "unset", "a"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("a is not in /etc/moi/secrets.toml"), "{out}");
}

#[test]
fn list_says_used_unused_and_missing_and_never_a_value() {
    let host = common::minimal_rw("secrets-list");
    let config = format!(
        "{CONFIG}[backup]\nlocal_dir = \"/srv/backups\"\n[backup.offsite]\nrepository = \"secret:repo\"\npassword = \"secret:restic_password\"\n"
    );
    common::write_config(
        &host,
        &config,
        Some("[secrets]\nkuma_username = \"FAKE-u\"\nkuma_password = \"FAKE-p\"\nleftover = \"FAKE-l\"\n"),
    );
    host.set_env("MOI_SECRET_REPO", "FAKE-from-env");
    let (code, out) = moi(&host, &["secret", "list"]);
    assert_eq!(code, 1, "{out}");
    assert_eq!(
        out,
        "kuma_password    used by monitors.kuma.password\n\
         kuma_username    used by monitors.kuma.username\n\
         leftover         unused\n\
         repo             from MOI_SECRET_REPO, used by backup.offsite.repository\n\
         restic_password  missing: used by backup.offsite.password — moi secret set restic_password\n\
         problems found"
    );
    for value in ["FAKE-u", "FAKE-p", "FAKE-l", "FAKE-from-env"] {
        assert!(!out.contains(value), "{value} leaked");
    }

    let (code, out) = moi(&host, &["--json", "secret", "list"]);
    assert_eq!(code, 1);
    let doc: serde_json::Value = serde_json::from_str(out.trim_end_matches("problems found")).unwrap();
    assert_eq!(doc["ok"], true);
    assert_eq!(doc["missing"], 1);
    assert_eq!(doc["secrets"][4]["name"], "restic_password");
    assert_eq!(doc["secrets"][4]["state"], "missing");
    assert_eq!(doc["secrets"][2]["used_by"], serde_json::json!([]));
}

#[test]
fn list_with_everything_defined_exits_0() {
    let host = common::minimal_rw("secrets-list-ok");
    common::write_config(&host, CONFIG, Some("[secrets]\nkuma_username = \"FAKE-u\"\nkuma_password = \"FAKE-p\"\n"));
    assert_eq!(moi(&host, &["secret", "list"]).0, 0);
}

#[test]
fn nothing_any_secret_command_prints_holds_a_value() {
    let host = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_overlay(&common::scratch("secrets-leak"))
            .unwrap(),
    );
    let planted: Vec<String> = std::fs::read_to_string(common::fixture_dir("atlas").join("secrets"))
        .unwrap()
        .lines()
        .filter(|l| !l.starts_with('#') && !l.is_empty())
        .map(str::to_string)
        .collect();
    host.set_stdin("FAKE-cf_api_token-value");
    let runs = [
        moi(&host, &["secret", "list"]),
        moi(&host, &["--json", "secret", "list"]),
        moi(&host, &["secret", "set", "cf_api_token", "--stdin"]),
        moi(&host, &["--json", "secret", "unset", "share_secret"]),
    ];
    for (_, out) in &runs {
        for value in &planted {
            assert!(!out.contains(value.as_str()), "{value} leaked in:\n{out}");
        }
    }
    assert!(
        host.journal_entries().iter().all(|entry| planted.iter().all(|v| !format!("{entry:?}").contains(v.as_str())))
    );
}

#[test]
fn setting_the_kuma_login_tries_it() {
    let host = common::minimal_rw("secrets-kuma");
    common::write_config(&host, CONFIG, Some("[secrets]\nkuma_username = \"admin\"\n"));
    let kuma = FakeKuma::new("2.0.2", "admin", "FAKE-right");
    kuma.serve(&host);

    host.set_stdin("FAKE-wrong");
    let (code, out) = moi(&host, &["secret", "set", "kuma_password", "--stdin"]);
    assert_eq!(code, 0, "the value is kept either way: {out}");
    assert!(out.starts_with("Kuma login failed: "), "{out}");
    assert!(secrets(&host).contains("kuma_password = \"FAKE-wrong\""));

    host.set_stdin("FAKE-right");
    let (code, out) = moi(&host, &["secret", "set", "kuma_password", "--stdin"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("Kuma login ok\n\nWhat changed in this run (1 change):\n"), "{out}");
    assert!(out.contains("- secret kuma_password in /etc/moi/secrets.toml: the old value (not\n      shown) → the value typed (not shown);"), "{out}");
    // the old one is kept, and the undo puts it back in one command (sweep 2 of QA pass 5)
    assert!(
        out.contains("`moi secret set kuma_password --from-file\n      /var/lib/moi/archive/secrets/kuma_password-"),
        "{out}"
    );
}

#[test]
fn whichever_command_needs_the_configuration_asks_for_a_missing_secret_and_stores_it() {
    for args in [
        &["snapshot"][..],
        &["audit"],
        &["context"],
        &["check"],
        &["log"],
        &["verify"],
        &["status"],
        &["firewall", "status"],
        &["recovery-card"],
        &["backup"],
        &["push"],
        &["monitors", "sync"],
        &["ssh", "up", "--hostname", "ssh.example.com"],
        &["ssh", "down"],
        &["devbox", "up", "--domain", "example.com"],
        &["devbox", "status"],
    ] {
        let host = common::minimal_rw("secrets-ask");
        common::write_config(&host, CONFIG, Some("[secrets]\nkuma_username = \"admin\"\n"));
        host.answer("FAKE-typed");
        let (_, out) = moi(&host, args);
        let asked = host.asked_secret();
        let first = asked.first().map(String::as_str).unwrap_or_default();
        assert!(
            first.starts_with("\nThe secret kuma_password (for monitors.kuma.password)\n")
                && first.ends_with("The login you sign in to Uptime Kuma's web page with. moi signs in unattended, so the user must not have two-factor sign-in.\nkuma_password (not shown as you type) "),
            "{args:?}: {first}\n{out}"
        );
        assert_eq!(
            secrets(&host),
            "[secrets]\nkuma_username = \"admin\"\nkuma_password = \"FAKE-typed\"\n",
            "{args:?}"
        );
        assert!(!out.contains("is not defined"), "{args:?}: {out}");
    }
}

#[test]
fn an_unanswered_prompt_exits_2_and_the_next_run_asks_again() {
    let host = common::minimal_rw("secrets-ask-unanswered");
    common::write_config(&host, CONFIG, Some("[secrets]\nkuma_username = \"admin\"\n"));
    host.answer("");
    let (code, out) = moi(&host, &["devbox", "up", "--domain", "example.com"]);
    assert_eq!(code, 2, "{out}");
    assert_eq!(
        out,
        "kuma_password is needed (monitors.kuma.password): run this again and type it when asked, or `moi secret set kuma_password` first"
    );
    assert_eq!(secrets(&host), "[secrets]\nkuma_username = \"admin\"\n");
}

#[test]
fn the_kuma_login_goes_under_its_header_in_place_of_what_is_there() {
    let login = ["username = \"secret:kuma_username\"".to_string(), "password = \"secret:kuma_password\"".to_string()];
    let with = |text: &str| cestmoi::secret::with_kuma_login(text, &login);
    assert_eq!(
        with("[monitors.kuma] # mine\nurl = \"http://k\"\n# username = \"secret:kuma_username\"     # why\n# password = \"x\"\ncontainers = true\n\n[backup]\npassword = \"kept\"\n").unwrap(),
        "[monitors.kuma] # mine\nusername = \"secret:kuma_username\"\npassword = \"secret:kuma_password\"\nurl = \"http://k\"\ncontainers = true\n\n[backup]\npassword = \"kept\"\n"
    );
    assert_eq!(with("monitors.kuma.url = \"http://k\"\n"), None);
}

#[test]
fn a_dry_run_never_asks() {
    let host = common::minimal_rw("secrets-ask-dry-run");
    common::write_config(&host, CONFIG, Some("[secrets]\nkuma_username = \"admin\"\n"));
    host.answer("FAKE-typed");
    let (code, out) = moi(&host, &["ssh", "up", "--hostname", "ssh.example.com", "--dry-run"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("secret `kuma_password` is not defined"), "{out}");
    assert!(host.asked().is_empty());
}

#[test]
fn every_secret_setting_says_where_to_get_it() {
    // each setting that takes a `secret:` reference, as `moi secret list` names it
    let host = common::minimal_rw("secrets-howto");
    let config = "\
[backup]
local_dir = \"/var/backups/moi\"
[backup.offsite]
repository = \"secret:a1\"
password = \"secret:a2\"
[backup.offsite.env]
AWS_ACCESS_KEY_ID = \"secret:a3\"
AWS_SECRET_ACCESS_KEY = \"secret:a4\"
[backup.offsite.r2_guard]
account_id = \"secret:a5\"
api_token = \"secret:a6\"
[context.share]
bucket = \"context\"
endpoint = \"secret:a7\"
access_key_id = \"secret:a8\"
secret_access_key = \"secret:a9\"
[monitors.kuma]
url = \"http://127.0.0.1:3001\"
username = \"secret:b1\"
password = \"secret:b2\"
[monitors.healthchecks]
ping_url = \"secret:b4\"
[cloudflare]
domain = \"example.com\"
api_token = \"secret:b3\"
[beszel]
container = \"beszel\"
email = \"alex@example.com\"
password = \"secret:b5\"
";
    common::write_config(&host, config, Some("[secrets]\n"));
    let (_, out) = moi(&host, &["secret", "list"]);
    let keys: Vec<&str> =
        out.lines().filter_map(|l| l.split("used by ").nth(1)).map(|k| k.split(" —").next().unwrap()).collect();
    assert_eq!(keys.len(), 14, "{out}");
    for key in keys {
        let howto = cestmoi::secret::howto(key).unwrap_or_else(|| panic!("{key}: no word on where to get it"));
        assert!(
            howto.contains("dashboard")
                || howto.contains("https://dash.cloudflare.com/")
                || howto.contains("recovery card")
                || howto.contains("Uptime Kuma")
                || howto.contains("Beszel")
                || howto.contains("Cloudflare's \"Create Token\" page"),
            "{key}: {howto}"
        );
    }
    // and it is said with the question
    host.answer("FAKE-typed");
    moi(&host, &["secret", "set", "b3"]);
    let asked = host.asked_secret();
    assert!(
        asked[0].contains("Account · Access: Apps and Policies · Edit")
            && asked[0].ends_with("b3 (not shown as you type) "),
        "{asked:?}"
    );
}

/// 4H of QA pass 4: a secret nothing uses is asked about once at a terminal (in `moi doctor`); a yes
/// keeps its value in the archive and removes it, and its undo is one `moi secret set` command that
/// puts it back; a no is not asked again.
#[test]
fn an_unused_secret_is_asked_about_once_and_its_undo_puts_it_back() {
    let host = common::minimal_rw("secrets-unused-offer");
    common::write_config(
        &host,
        CONFIG,
        Some(
            "[secrets]\nkuma_username = \"admin\"\nkuma_password = \"FAKE-pass\"\nold_ddns_token = \"FAKE-ddns\"\nold_api_key = \"FAKE-api\"\n",
        ),
    );
    let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();
    // the two unused ones, in order of name: no to the key, yes to the DDNS token
    host.answer("n");
    host.answer("y");
    let removed = cestmoi::secret::offer_unused(host.as_ref(), &paths, &state.archive(), &db);
    assert_eq!(removed, 1);
    let asked = host.asked();
    assert_eq!(asked.len(), 2, "only the unused ones are asked about: {asked:#?}");
    assert!(asked[0].contains("The secret old_api_key") && asked[0].ends_with("Remove it? [y/N] "), "{}", asked[0]);
    let text = secrets(&host);
    assert!(
        !text.contains("old_ddns_token") && text.contains("old_api_key") && text.contains("kuma_password"),
        "{text}"
    );
    // the change: its value kept, root only, and the undo a whole command
    let dyn_host: Arc<dyn Host> = host.clone();
    let changes = dyn_host.changes().since(0);
    let change = changes.iter().find(|c| c.what.contains("old_ddns_token")).expect("the removal is a change");
    let undo = change.undo.clone().unwrap();
    assert!(
        undo.starts_with("`moi secret set old_ddns_token --from-file /var/lib/moi/archive/secrets/old_ddns_token-"),
        "{undo}"
    );
    let file = undo.trim_matches('`').rsplit(' ').next().unwrap().to_string();
    assert_eq!(host.metadata(Path::new(&file)).unwrap().mode & 0o777, 0o600);
    // asked again: nothing, the no is remembered and the yes is done
    let before = host.asked().len();
    assert_eq!(cestmoi::secret::offer_unused(host.as_ref(), &paths, &state.archive(), &db), 0);
    assert_eq!(host.asked().len(), before);
    // the undo puts it back as it was
    let args: Vec<&str> = undo.trim_matches('`').split(' ').skip(1).collect();
    let (code, out) = moi(&host, &args);
    assert_eq!(code, 0, "{out}");
    assert!(secrets(&host).contains("old_ddns_token = \"FAKE-ddns\""), "{}", secrets(&host));
}

/// moi 0.9.14: a configuration of before, with the docker monitors' settings and the key moi took a
/// domain off Dokploy's apps with, still loads. `moi config check` says, for each, that it is no longer
/// used and why, and `moi secret list` says the secret it named is unused. 5C of QA pass 5: `moi doctor
/// --fix` takes each out, a change of its own whose undo puts it back, and the secret only it named
/// goes into the archive; `moi config check` then says nothing of them.
#[test]
fn the_settings_of_the_docker_monitors_and_the_dokploy_key_load_and_are_said_to_be_unused() {
    let host = common::minimal_rw("secrets-retired");
    let config = format!(
        "{CONFIG}containers = false\ndocker_host = \"x\"\n\n[routes]\ndokploy_api_key = \"secret:dokploy_api_key\"\n\n[checks.resources]\ncontainer_restarts = true\n"
    );
    common::write_config(
        &host,
        &config,
        Some(
            "[secrets]\nkuma_username = \"FAKE-u\"\nkuma_password = \"FAKE-p\"\ndokploy_api_key = \"FAKE-dokploy-key\"\n",
        ),
    );
    // the warnings go to moi's log (stderr); `--json` carries them too
    let (code, out) = moi(&host, &["--json", "config", "check"]);
    assert_eq!(code, 0, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    let warnings: Vec<String> = doc["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| format!("{}: {}", w["key"].as_str().unwrap(), w["message"].as_str().unwrap()))
        .collect();
    assert_eq!(warnings.len(), 4, "{warnings:#?}");
    let fix = "; `moi doctor --fix` takes it out, and the daemon does once a day";
    for warned in [
        "monitors.kuma.containers: is no longer used: Server Internal Services covers every container",
        "monitors.kuma.docker_host: is no longer used: moi makes no docker monitors, which were its only use",
        "routes.dokploy_api_key: is no longer used: moi takes no domain off another tool's apps",
        "checks.resources.container_restarts: is no longer used: Server Internal Services counts every container's restarts, always",
    ] {
        let warned = format!("{warned}{fix}");
        assert_eq!(warnings.iter().filter(|w| **w == warned).count(), 1, "{warned}: {warnings:#?}");
    }
    assert!(!out.contains("FAKE-dokploy-key"), "{out}");
    let (code, out) = moi(&host, &["secret", "list"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.lines().any(|l| l.starts_with("dokploy_api_key") && l.ends_with("unused")), "{out}");

    // moi takes them out itself: each a change, its before read from the file
    let (_, out) = moi(&host, &["doctor", "--fix"]);
    let (_, log) = moi(&host, &["log"]);
    for (setting, before) in [
        ("monitors.kuma.containers", "containers = false"),
        ("monitors.kuma.docker_host", "docker_host = \"x\""),
        ("routes.dokploy_api_key", "dokploy_api_key = \"secret:dokploy_api_key\""),
        ("checks.resources.container_restarts", "container_restarts = true"),
    ] {
        let flat = log.split_whitespace().collect::<Vec<_>>().join(" ");
        let line = format!("the setting {setting} in ");
        let at = flat.find(&line).unwrap_or_else(|| panic!("{setting}: {out}\n{log}"));
        assert!(
            flat[at..].contains(&format!("{before} → gone because `moi doctor --fix`: moi no longer reads it")),
            "{log}"
        );
        assert!(flat[at..].split("undo: ").nth(1).unwrap().starts_with("`moi undo "), "{log}");
    }
    let text = host.read_to_string(std::path::Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(
        !text.contains("containers =") && !text.contains("docker_host") && !text.contains("dokploy_api_key"),
        "{text}"
    );
    assert!(!text.contains("container_restarts"), "{text}");
    // the secret only it named: gone from secrets.toml, kept in the archive, with an undo that puts it back
    assert!(!secrets(&host).contains("dokploy_api_key"), "{}", secrets(&host));
    let again = undo_of(&log, "secret dokploy_api_key");
    let again: Vec<&str> = again.iter().map(String::as_str).collect();
    assert_eq!(&again[..3], ["secret", "set", "dokploy_api_key"], "{again:?}");
    let (code, out) = moi(&host, &["--json", "config", "check"]);
    assert_eq!(code, 0, "{out}");
    let doc: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(doc["warnings"], serde_json::json!([]), "{out}");
    // a second run has nothing to do
    let (_, out) = moi(&host, &["doctor", "--fix"]);
    assert!(!out.contains("no longer reads"), "{out}");
    // the last undo puts its setting back as it was
    let undo = undo_of(&log, "the setting checks.resources.container_restarts");
    let mut undo: Vec<&str> = undo.iter().map(String::as_str).collect();
    undo.push("--yes");
    let (code, out) = moi(&host, &undo);
    assert_eq!(code, 0, "{out}");
    let text = host.read_to_string(std::path::Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(text.contains("[checks.resources]\ncontainer_restarts = true\n"), "{text}");
}

/// The undo a change names, without its backquotes, as words to run.
fn undo_of(log: &str, what: &str) -> Vec<String> {
    let text = log.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = text.find(what).unwrap_or_else(|| panic!("{what}: {text}"));
    let undo = text[at..].split("undo: `").nth(1).unwrap().split('`').next().unwrap();
    undo.split(' ').skip(1).map(str::to_string).collect()
}

/// 5N of QA pass 5: replacing a secret that has a value reads it first: the change says "the old
/// value (not shown)", the old value is kept in moi's archive (root only), and the undo the change
/// names, run as it is, puts it back. `moi secret unset` keeps the value the same way, and its undo
/// puts it back too.
#[test]
fn a_secret_replaced_or_removed_is_kept_and_its_printed_undo_puts_it_back() {
    let host = common::minimal_rw("secrets-replace-kept");
    common::write_config(&host, "", Some("[secrets]\nbucket_key = \"FAKE-old-key\"\n"));
    host.set_stdin("FAKE-new-key\n");
    let (code, out) = moi(&host, &["secret", "set", "bucket_key", "--stdin"]);
    assert_eq!(code, 0, "{out}");
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat.contains("bucket_key in /etc/moi/secrets.toml: the old value (not shown) → the value typed (not shown)"),
        "{out}"
    );
    assert!(secrets(&host).contains("FAKE-new-key"));
    let undo = undo_of(&out, "secret bucket_key");
    assert_eq!(&undo[..3], ["secret", "set", "bucket_key"], "{undo:?}");
    assert_eq!(undo[3], "--from-file", "{undo:?}");
    let kept = Path::new(&undo[4]);
    assert!(kept.starts_with("/var/lib/moi/archive/secrets"), "{kept:?}");
    assert_eq!(host.read_to_string(kept).unwrap(), "FAKE-old-key\n");
    assert_eq!(host.metadata(kept).unwrap().mode, 0o600);
    let args: Vec<&str> = undo.iter().map(String::as_str).collect();
    let (code, out) = moi(&host, &args);
    assert_eq!(code, 0, "{out}");
    assert!(secrets(&host).contains("bucket_key = \"FAKE-old-key\""), "{}", secrets(&host));

    // unset keeps the value the same way
    host.advance(std::time::Duration::from_secs(5));
    let (code, out) = moi(&host, &["secret", "unset", "bucket_key"]);
    assert_eq!(code, 0, "{out}");
    assert!(!secrets(&host).contains("bucket_key"));
    let undo = undo_of(&out, "secret bucket_key");
    assert_eq!(&undo[..4], ["secret", "set", "bucket_key", "--from-file"], "{undo:?}");
    let args: Vec<&str> = undo.iter().map(String::as_str).collect();
    let (code, out) = moi(&host, &args);
    assert_eq!(code, 0, "{out}");
    assert!(secrets(&host).contains("bucket_key = \"FAKE-old-key\""), "{}", secrets(&host));
}
