//! CLI surface: every command from ARCHITECTURE.md §2 exists and `--version` carries build info.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::process::Command;

use cestmoi::cli;

fn moi(args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_moi")).args(args).output().unwrap_or_else(|e| panic!("run moi: {e}"))
}

#[test]
fn help_lists_every_command() {
    let out = moi(&["--help"]);
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    for cmd in [
        "init",
        "snapshot",
        "log",
        "diff",
        "context",
        "notes",
        "audit",
        "clean",
        "check",
        "monitors",
        "backup",
        "push",
        "pull",
        "restore",
        "verify",
        "boot",
        "undo",
        "recovery-card",
        "firewall",
        "config",
        "secret",
        "status",
        "doctor",
        "daemon",
        "uninstall",
        "cloudflare",
        "mcp",
        "route",
        "devbox",
    ] {
        assert!(help.contains(&format!("  {cmd} ")), "missing command `{cmd}` in --help:\n{help}");
    }
}

/// `--help` is the one way to ask, for every command at any depth, devbox's among them: after the
/// command and before it. The word `help` is no command, and is refused with the line that works
/// wherever a name could not stand.
#[test]
fn help_is_asked_for_with_the_flag_alone() {
    fn look(cmd: &clap::Command, path: &[&str], seen: &mut usize) {
        let says = |args: &[&str]| cli::parse(args).err().unwrap_or_else(|| panic!("{args:?} is a command"));
        let typed = [&["moi"], path].concat().join(" ");
        let help = says(&[path, &["--help"]].concat());
        assert!(help.contains(&format!("Usage: {typed}")), "{typed}: {help}");
        assert!(!help.contains("\n  help "), "{typed} lists a help command: {help}");
        assert_eq!(says(&[&["--help"], path].concat()), help, "--help before {typed}");
        let refused = format!("error: there is no `help` command: type `{typed} --help`\n");
        assert_eq!(says(&[&["help"], path].concat()), refused);
        if cmd.get_positionals().next().is_none() {
            assert_eq!(says(&[path, &["help"]].concat()), refused);
        }
        *seen += 1;
        for sub in cmd.get_subcommands() {
            look(sub, &[path, &[sub.get_name()]].concat(), seen);
        }
    }
    let mut seen = 0;
    look(&<cli::Cli as clap::CommandFactory>::command(), &[], &mut seen);
    assert!(seen > 90, "only {seen} commands");
    // a name may be `help`
    assert!(cli::parse(&["check", "help"]).is_ok());
    // one of a fixed set of words, and `help` is none of them
    assert!(cli::parse(&["completions", "help"]).unwrap_err().contains("type `moi completions --help`"));
    // a command that is not there is said to be missing, with the flag before it too
    assert!(cli::parse(&["--help", "bakcup"]).unwrap_err().contains("unrecognized subcommand 'bakcup'"));
}

#[test]
fn version_has_build_info() {
    let out = moi(&["--version"]);
    assert!(out.status.success());
    let v = String::from_utf8_lossy(&out.stdout);
    assert!(v.starts_with("moi "), "{v}");
    assert!(v.contains(env!("CARGO_PKG_VERSION")), "{v}");
    // version (git sha, build date, target)
    let inside = v.split('(').nth(1).and_then(|rest| rest.split(')').next()).unwrap_or_default();
    let parts: Vec<&str> = inside.split(' ').collect();
    assert_eq!(parts.len(), 3, "{v}");
    assert!(
        parts[1].len() == 10 && parts[1].as_bytes()[4] == b'-' && parts[1].as_bytes()[7] == b'-',
        "build date: {v}"
    );
    assert!(parts[2].contains('-'), "target: {v}");
}

#[test]
fn secret_usage_errors_exit_2() {
    for args in [
        &["secret"][..],
        &["secret", "set"],
        &["secret", "set", "x", "--stdin", "--from-file", "/f"],
        &["secret", "unset"],
        &["secret", "list", "extra"],
    ] {
        assert_eq!(moi(args).status.code(), Some(2), "{args:?}");
    }
}

#[test]
fn bad_usage_exits_2() {
    let out = moi(&["no-such-command"]);
    assert_eq!(out.status.code(), Some(2));
}

#[test]
fn ack_goes_with_the_storage_check_only() {
    for args in [&["check", "--ack"][..], &["check", "resources", "--ack"], &["check", "--ack", "storage"]] {
        let out = moi_on_fixture(args, &[]);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        assert!(
            text(&out.stderr).contains(
                "--ack acknowledges SMART counters and goes with the storage check: moi check storage --ack [disk]"
            ),
            "{args:?}: {}",
            text(&out.stderr)
        );
    }
    // it acknowledges; it does not push
    let out = moi_on_fixture(&["check", "storage", "--ack", "--push"], &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("cannot be used with"), "{}", text(&out.stderr));
}

// ------------------------------------------------------------------ config check, --json plumbing, exit codes
// The binary only ever sees the `minimal` fixture host (MOI_ROOT), never this machine.

use crate::common;

fn moi_on_fixture(args: &[&str], env: &[(&str, &str)]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_moi"))
        .args(args)
        .env_clear()
        .env("MOI_ROOT", common::fixture_dir("minimal"))
        .envs(env.iter().copied())
        .output()
        .unwrap_or_else(|e| panic!("run moi: {e}"))
}

fn golden(name: &str) -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/config-check").join(name)
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[test]
fn config_check_on_an_empty_config_prints_the_defaults() {
    let out = moi_on_fixture(&["config", "check"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let reference = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/examples/moi.toml"))
        .unwrap_or_else(|e| panic!("{e}"));
    assert!(reference.ends_with(&text(&out.stdout)), "stdout is not the reference config:\n{}", text(&out.stdout));
    assert_eq!(text(&out.stderr), "moi: /etc/moi/moi.toml: ok (no secrets used)\n");
}

#[test]
fn quiet_keeps_stdout_and_drops_the_ok_line() {
    let out = moi_on_fixture(&["config", "check", "--quiet"], &[]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!out.stdout.is_empty());
    assert_eq!(text(&out.stderr), "");
}

#[test]
fn config_check_masks_secrets_from_file_and_environment() {
    let out = moi_on_fixture(&["--config", "/cases/full/moi.toml", "config", "check"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let all = format!("{}{}", text(&out.stdout), text(&out.stderr));
    assert!(!all.contains("FAKE"), "{all}");
    assert!(all.contains("6 secrets resolved"), "{all}");
    common::assert_golden(&golden("full.toml"), &text(&out.stdout));
}

#[test]
fn config_check_json_is_a_stable_contract() {
    let out = moi_on_fixture(&["--config", "/cases/full/moi.toml", "config", "check", "--json"], &[]);
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    assert!(!text(&out.stdout).contains("FAKE"));
    common::assert_golden(&golden("full.json"), &text(&out.stdout));
}

#[test]
fn config_check_reports_every_error_and_exits_2() {
    let out = moi_on_fixture(&["--config", "/cases/bad/moi.toml", "config", "check"], &[]);
    assert_eq!(out.status.code(), Some(2));
    assert_eq!(text(&out.stdout), "");
    common::assert_golden(&golden("bad.stderr"), &text(&out.stderr));
}

#[test]
fn config_check_json_errors_are_a_document_on_stdout() {
    let out = moi_on_fixture(&["--config", "/cases/bad/moi.toml", "config", "check", "--json"], &[]);
    assert_eq!(out.status.code(), Some(2));
    common::assert_golden(&golden("bad.json"), &text(&out.stdout));
    // people still get the readable form on stderr
    assert!(text(&out.stderr).contains("server.nmae: unknown key"));
}

#[test]
fn secrets_from_the_environment_reach_the_binary_and_stay_masked() {
    let out = moi_on_fixture(
        &["--config", "/cases/bad/moi.toml", "config", "check"],
        &[("MOI_SECRET_RESTIC_PASSWORD", "FAKEenv-restic-password")],
    );
    let err = text(&out.stderr);
    assert_eq!(out.status.code(), Some(2));
    assert!(!err.contains("restic_password"), "the secret is now defined:\n{err}");
    assert!(!err.contains("FAKEenv"), "{err}");
}

#[test]
fn secrets_file_with_open_permissions_is_refused() {
    // git checks the fixture out 0644 and the modes manifest does not tighten this one
    let out = moi_on_fixture(&["--config", "/cases/open-secrets/moi.toml", "config", "check"], &[]);
    assert_eq!(out.status.code(), Some(2));
    let err = text(&out.stderr);
    assert!(err.contains("/cases/open-secrets/secrets.toml: mode 0644 lets other users read the secrets"), "{err}");
    assert!(!err.contains("FAKE"), "{err}");
}

#[test]
fn secrets_flag_and_env_override_the_sibling_default() {
    let out = moi_on_fixture(
        &["--config", "/cases/open-secrets/moi.toml", "--secrets", "/cases/full/secrets.toml", "config", "check", "-q"],
        &[],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
    let out = moi_on_fixture(
        &["--config", "/cases/open-secrets/moi.toml", "config", "check", "-q"],
        &[("MOI_SECRETS", "/cases/full/secrets.toml")],
    );
    assert_eq!(out.status.code(), Some(0), "{}", text(&out.stderr));
}

#[test]
fn missing_config_exits_2_and_says_what_to_do() {
    let out = moi_on_fixture(&["--config", "/etc/moi/nope.toml", "config", "check"], &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("/etc/moi/nope.toml: not found: run `moi init`"), "{}", text(&out.stderr));
}

#[test]
fn config_path_prints_both_files() {
    let out = moi_on_fixture(&["config", "path"], &[]);
    assert_eq!(text(&out.stdout), "config   /etc/moi/moi.toml\nsecrets  /etc/moi/secrets.toml\n");
    let out = moi_on_fixture(&["config", "path", "--json"], &[("MOI_CONFIG", "/srv/moi.toml")]);
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(v, serde_json::json!({ "ok": true, "config": "/srv/moi.toml", "secrets": "/srv/secrets.toml" }));
}

#[test]
fn json_errors_cover_usage_errors_too() {
    let out = moi_on_fixture(&["check", "nope", "--json"], &[]);
    assert_eq!(out.status.code(), Some(2));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(v["ok"], false);
    assert_eq!(v["error"]["kind"], "usage");
    assert_eq!(v["error"]["exit_code"], 2);
    assert!(text(&out.stderr).contains("no such check: nope"), "{}", text(&out.stderr));
}

#[test]
fn json_errors_cover_a_line_that_is_wrong_itself() {
    for (args, says) in [
        (&["log", "--today", "--json"][..], "unexpected argument '--today' found"),
        (&["--json", "keep"], "the following required arguments were not provided"),
        (&["nope", "--json"], "unrecognized subcommand 'nope'"),
    ] {
        let out = moi_on_fixture(args, &[]);
        assert_eq!(out.status.code(), Some(2), "{args:?}");
        let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap_or_else(|e| panic!("{args:?}: {e}"));
        assert_eq!(
            v,
            serde_json::json!({ "ok": false, "error": { "kind": "usage", "message": says, "exit_code": 2 } })
        );
        assert!(text(&out.stderr).contains(says), "{}", text(&out.stderr));
    }
    // help and the version are no errors, and `--json` after `--` is a word
    assert_eq!(moi_on_fixture(&["log", "--help", "--json"], &[]).status.code(), Some(0));
    assert!(moi_on_fixture(&["log", "--today", "--", "--json"], &[]).stdout.is_empty());
}

#[test]
fn a_moi_root_that_is_not_a_fixture_is_an_error_not_a_fallback_to_the_real_system() {
    let out = Command::new(env!("CARGO_BIN_EXE_moi"))
        .args(["config", "check"])
        .env_clear()
        .env("MOI_ROOT", common::scratch("cli-not-a-fixture"))
        .output()
        .unwrap_or_else(|e| panic!("run moi: {e}"));
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("is not a fixture host"), "{}", text(&out.stderr));
}

#[test]
fn context_share_is_wired() {
    let out = moi(&["context", "share", "--help"]);
    assert!(out.status.success());
    let help = String::from_utf8_lossy(&out.stdout);
    assert!(help.contains("--ttl") && help.contains("--revoke") && help.contains("--list"), "{help}");
    // on a server without [context.share] it says how to set it up
    let out = moi_on_fixture(&["context", "share", "--ttl", "1h"], &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(
        text(&out.stderr)
            .contains("context share: not set up, and nothing was stored: run `moi context share` at a terminal"),
        "{}",
        text(&out.stderr)
    );
}

// ------------------------------------------------------------------ snapshot

#[test]
fn snapshot_captures_a_fixture_host_into_the_overlay_and_reports_changes() {
    let overlay = common::scratch("cli-snapshot");
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_moi"))
            .args(args)
            .env_clear()
            .env("MOI_ROOT", common::fixture_dir("atlas"))
            .env("MOI_ROOT_OVERLAY", &overlay)
            .output()
            .unwrap_or_else(|e| panic!("run moi: {e}"))
    };
    let first = run(&["snapshot"]);
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    let line = text(&first.stdout);
    assert!(line.starts_with("snapshot saved to /var/lib/moi/state: "), "{line}");
    assert!(line.contains(" files, recorded "), "{line}");
    assert!(overlay.join("var/lib/moi/state/snapshot/meta/hostname").exists());

    let second = run(&["snapshot", "--json"]);
    assert_eq!(second.status.code(), Some(0), "{}", text(&second.stderr));
    let v: serde_json::Value = serde_json::from_slice(&second.stdout).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(v["ok"], true);
    assert_eq!(v["snapshot"]["changed"], serde_json::json!([]));
    assert_eq!(v["snapshot"]["files_read"], 0);
    assert!(v["snapshot"]["collectors"].as_array().is_some_and(|c| c.iter().all(|c| c["error"].is_null())));
    // secrets from the fixture's secrets.toml never reach the output
    assert!(!text(&second.stdout).contains("FAKE-"));
}

#[test]
fn snapshot_without_somewhere_to_write_fails_cleanly() {
    let out = moi_on_fixture(&["snapshot"], &[]);
    assert_eq!(out.status.code(), Some(2));
    assert!(text(&out.stderr).contains("cannot prepare state directory /var/lib/moi"), "{}", text(&out.stderr));
}

// ------------------------------------------------------------------ history

fn moi_with_overlay(overlay: &std::path::Path, args: &[&str]) -> std::process::Output {
    Command::new(env!("CARGO_BIN_EXE_moi"))
        .args(args)
        .env_clear()
        .env("MOI_ROOT", common::fixture_dir("atlas"))
        .env("MOI_ROOT_OVERLAY", overlay)
        .output()
        .unwrap_or_else(|e| panic!("run moi: {e}"))
}

#[test]
fn a_kind_of_history_that_is_not_there_is_not_no_history() {
    let overlay = common::scratch("cli-kinds-of-history");
    assert_eq!(moi_with_overlay(&overlay, &["data", "fungible", "/mnt/storage/downloads"]).status.code(), Some(0));
    let log = |args: &[&str]| text(&moi_with_overlay(&overlay, args).stdout);
    assert!(log(&["log"]).contains("data.fungible"), "{}", log(&["log"]));
    let none = "nothing of this kind is kept yet: `moi log` shows everything\n";
    assert_eq!(log(&["log", "--only", "devbox"]), none);
    assert_eq!(log(&["log", "--only", "snapshots"]), none);
    assert_eq!(log(&["log", "-n", "0"]), "none asked for: `moi log -n 20` shows the newest twenty\n");
}

#[test]
fn log_and_diff_before_the_first_snapshot_say_so() {
    let overlay = common::scratch("cli-no-history");
    let out = moi_with_overlay(&overlay, &["log"]);
    assert_eq!(
        (out.status.code(), text(&out.stdout).as_str()),
        (
            Some(0),
            "no history yet: `moi snapshot` records how the server is, and every change moi makes is kept here\n"
        )
    );
    let out = moi_with_overlay(&overlay, &["diff", "--json"]);
    assert_eq!(out.status.code(), Some(0));
    assert!(!overlay.join("var/lib/moi/state/.git").exists(), "looking at history must not create it");
}

#[test]
fn snapshot_log_and_diff_tell_the_story_of_a_change() {
    let overlay = common::scratch("cli-history");
    let first = moi_with_overlay(&overlay, &["snapshot"]);
    assert_eq!(first.status.code(), Some(0), "{}", text(&first.stderr));
    assert!(text(&first.stdout).ends_with("\n  initial snapshot of atlas\n"), "{}", text(&first.stdout));
    let again = moi_with_overlay(&overlay, &["snapshot"]);
    assert!(text(&again.stdout).ends_with("no configuration changes\n"), "{}", text(&again.stdout));

    // the user changes a database password in a compose env file
    let env = overlay.join("opt/services/outline/.env");
    std::fs::create_dir_all(env.parent().unwrap_or(&overlay)).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(
        &env,
        "SECRET_KEY=FAKEoutlinesecretkey00000000000000\nPOSTGRES_PASSWORD=FAKEnewpassword99\nLOG_LEVEL=debug\nWIDGET=FAKE51Habcdefghijk0123456789\n",
    )
    .unwrap_or_else(|e| panic!("{e}"));
    let third = moi_with_overlay(&overlay, &["snapshot", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&third.stdout).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(v["commit"]["subject"], "changed: /opt/services/outline/.env");

    let log = moi_with_overlay(&overlay, &["log"]);
    assert_eq!(
        text(&log.stdout),
        "2026-11-26 12:00 EST  snapshot: changed: /opt/services/outline/.env\n2026-11-26 12:00 EST  snapshot: initial snapshot of atlas\n"
    );
    let log = moi_with_overlay(&overlay, &["log", "-n", "1", "--json"]);
    let v: serde_json::Value = serde_json::from_slice(&log.stdout).unwrap_or_else(|e| panic!("{e}"));
    assert_eq!(v["commits"].as_array().map(Vec::len), Some(1));

    // `-n` is of all entries together, and one kind can be asked for
    let kinds = |args: &[&str]| -> Vec<usize> {
        let log = moi_with_overlay(&overlay, &[&["--json", "log"], args].concat());
        let v: serde_json::Value = serde_json::from_slice(&log.stdout).unwrap_or_else(|e| panic!("{e}"));
        ["commits", "changes", "devbox_changes"].iter().map(|k| v[k].as_array().map_or(0, Vec::len)).collect()
    };
    assert_eq!(kinds(&["--only", "snapshots"]), [2, 0, 0]);
    assert_eq!(kinds(&["--only", "changes"])[0], 0);

    // the diff shows what changed without showing the secrets
    let diff = moi_with_overlay(&overlay, &["diff"]);
    assert_eq!(diff.status.code(), Some(0), "{}", text(&diff.stderr));
    let shown = text(&diff.stdout);
    assert!(shown.contains("M\t/opt/services/outline/.env\n"), "{shown}");
    assert!(shown.contains("--- /opt/services/outline/.env\n+++ /opt/services/outline/.env\n"), "{shown}");
    assert!(shown.contains("+POSTGRES_PASSWORD=***\n") && shown.contains("+LOG_LEVEL=debug\n"), "{shown}");
    assert!(!shown.contains("FAKE"), "{shown}");
    assert!(!shown.contains("files.manifest.tsv"), "{shown}");
    assert!(shown.ends_with("(secrets are masked; `moi diff HEAD --show-secrets` shows them)\n"), "{shown}");

    // no hash of a password is shown either, of an account that is new or one that changed
    std::fs::create_dir_all(overlay.join("etc")).unwrap_or_else(|e| panic!("{e}"));
    let shadow = "root:!:20400:0:99999:7:::\nalex:$y$j9T$FAKEnewsalt$FAKEnewhash:20500:0:99999:7:::\nsam:$6$FAKEsalt$FAKEhash:20500:0:99999:7:::\n";
    std::fs::write(overlay.join("etc/shadow"), shadow).unwrap_or_else(|e| panic!("{e}"));
    let changed = moi_with_overlay(&overlay, &["snapshot"]);
    assert!(text(&changed.stdout).contains("/etc/shadow"), "{}", text(&changed.stdout));
    for args in [&["diff"][..], &["--json", "diff"]] {
        let shown = moi_with_overlay(&overlay, args);
        let shown = text(&shown.stdout);
        assert!(shown.contains("alex:***:20500") && shown.contains("sam:***:20500"), "{shown}");
        assert!(!shown.contains("FAKE") && !shown.contains("$y$") && !shown.contains("$6$"), "{shown}");
    }

    // --show-secrets is for root only
    let refused = moi_with_overlay(&overlay, &["diff", "--show-secrets"]);
    assert_eq!(refused.status.code(), Some(2));
    assert!(text(&refused.stderr).contains("--show-secrets needs root"), "{}", text(&refused.stderr));
    std::fs::create_dir_all(overlay.join("proc/self")).unwrap_or_else(|e| panic!("{e}"));
    std::fs::write(overlay.join("proc/self/status"), "Name:\tmoi\nUid:\t0\t0\t0\t0\n")
        .unwrap_or_else(|e| panic!("{e}"));
    let as_root = moi_with_overlay(&overlay, &["diff", "HEAD~1", "--show-secrets"]);
    assert!(text(&as_root.stdout).contains("+POSTGRES_PASSWORD=FAKEnewpassword99\n"), "{}", text(&as_root.stdout));

    let bad = moi_with_overlay(&overlay, &["diff", "HEAD~7"]);
    assert_eq!(bad.status.code(), Some(2));
    assert!(text(&bad.stderr).contains("no such revision: HEAD~7"), "{}", text(&bad.stderr));
}
