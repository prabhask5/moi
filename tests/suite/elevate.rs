//! Running as root without typing `sudo`: when moi starts itself again through sudo, and when not
//! (ARCHITECTURE.md § Security, Running as root).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;

use cestmoi::cli;
use cestmoi::elevate::{self, Decision};
use cestmoi::host::{FixtureHost, Host};

const EXE: &str = "/usr/local/bin/moi";

fn host(test: &str, uid: u32, sudo: bool) -> std::sync::Arc<FixtureHost> {
    let host = common::minimal_rw(test);
    host.create_dir_all(Path::new("/proc/self"), 0o755).unwrap();
    let status = format!("Name:\tmoi\nUid:\t{uid}\t{uid}\t{uid}\t{uid}\nGid:\t{uid}\t{uid}\t{uid}\t{uid}\n");
    host.write(Path::new("/proc/self/status"), status.as_bytes(), 0o444).unwrap();
    if sudo {
        host.create_dir_all(Path::new("/usr/bin"), 0o755).unwrap();
        host.write(Path::new("/usr/bin/sudo"), b"#!/bin/sh\n", 0o755).unwrap();
    }
    host
}

fn decide(host: &FixtureHost, args: &[&str], env: &[&str]) -> Result<Decision, cestmoi::error::Error> {
    let parsed = cli::parse(args).unwrap();
    let args: Vec<String> = args.iter().map(ToString::to_string).collect();
    let env: Vec<String> = env.iter().map(ToString::to_string).collect();
    elevate::decide(host, &parsed, Path::new(EXE), &args, &env)
}

#[test]
fn a_user_is_taken_through_sudo_with_the_same_arguments() {
    let host = host("elevate_user", 1000, true);
    let Decision::Sudo(cmd) = decide(&host, &["check", "storage", "--json"], &["HOME", "PATH"]).unwrap() else {
        panic!("expected sudo");
    };
    assert_eq!(cmd.program, "/usr/bin/sudo");
    assert_eq!(cmd.args, ["--preserve-env=MOI_ELEVATED", "--", EXE, "check", "storage", "--json"]);
    assert_eq!(cmd.env, [("MOI_ELEVATED".to_string(), "1".to_string())]);
}

#[test]
fn moi_s_own_variables_go_along_and_nothing_else() {
    let host = host("elevate_env", 1000, true);
    let env = ["MOI_CONFIG", "MOI_SECRETS", "MOI_SECRET_KUMA_PASSWORD", "MOI_DEBUG", "EDITOR", "AWS_SECRET_ACCESS_KEY"];
    let Decision::Sudo(cmd) = decide(&host, &["status"], &env).unwrap() else { panic!("expected sudo") };
    assert_eq!(cmd.args[0], "--preserve-env=MOI_CONFIG,MOI_ELEVATED,MOI_SECRETS,MOI_SECRET_KUMA_PASSWORD");
    // values never appear on the command line, only names
    assert!(cmd.line().split(' ').all(|word| !word.contains("=1")));
}

#[test]
fn the_terminal_s_settings_go_along_so_that_it_looks_the_same_as_root() {
    let host = host("elevate_terminal", 1000, true);
    let env = ["NO_COLOR", "MOI_PLAIN", "COLUMNS", "TERM", "LS_COLORS"];
    let Decision::Sudo(cmd) = decide(&host, &["status"], &env).unwrap() else { panic!("expected sudo") };
    assert_eq!(cmd.args[0], "--preserve-env=COLUMNS,MOI_ELEVATED,MOI_PLAIN,NO_COLOR,TERM");
}

#[test]
fn moi_s_terminal_is_devbox_s_under_moi_s_name() {
    // one module for both programs (ARCHITECTURE.md § The terminal); `MOI_PLAIN` is moi's switch
    use cestmoi::ui::Style;
    let env = |name: &str| (name == "MOI_PLAIN").then(|| "1".to_string());
    assert_eq!(Style::detect("moi", &env, true, true, None), Style::PLAIN);
    assert!(Style::detect("moi", &|_| None, true, true, None).live);
}

#[test]
fn root_runs_the_command_itself() {
    let host = host("elevate_root", 0, true);
    assert!(matches!(decide(&host, &["status"], &[]).unwrap(), Decision::Run));
}

#[test]
fn commands_that_need_no_root_never_ask() {
    let host = host("elevate_none", 1000, true);
    for args in [&["completions", "bash"][..], &["config", "path"], &["man"]] {
        assert!(matches!(decide(&host, args, &[]).unwrap(), Decision::Run), "{args:?}");
    }
}

#[test]
fn every_other_command_needs_root() {
    for args in [&["status"][..], &["config", "check"], &["init", "--dry-run"], &["devbox", "status"], &["log"]] {
        assert!(elevate::needs_root(&cli::parse(args).unwrap().command), "{args:?}");
    }
}

#[test]
fn moi_no_sudo_turns_it_off() {
    let host = host("elevate_off", 1000, true);
    host.set_env("MOI_NO_SUDO", "1");
    assert!(matches!(decide(&host, &["status"], &[]).unwrap(), Decision::Run));
    host.set_env("MOI_NO_SUDO", "0");
    assert!(matches!(decide(&host, &["status"], &[]).unwrap(), Decision::Sudo(_)));
}

#[test]
fn a_fixture_machine_is_never_elevated() {
    let host = host("elevate_fixture", 1000, true);
    host.set_env("MOI_ROOT", "/somewhere/tests/fixtures/hosts/minimal");
    assert!(matches!(decide(&host, &["status"], &[]).unwrap(), Decision::Run));
}

#[test]
fn without_sudo_it_says_what_to_do() {
    let host = host("elevate_nosudo", 1000, false);
    let err = decide(&host, &["status"], &[]).expect_err("an error");
    assert_eq!(
        err.to_string(),
        "needs root: run it as root (there is no sudo on this machine): log in as root (`su -`), then run it again"
    );
    assert_eq!(err.exit_code(), 2);
}

#[test]
fn sudo_that_does_not_make_root_is_not_tried_again() {
    let host = host("elevate_loop", 1000, true);
    host.set_env("MOI_ELEVATED", "1");
    let err = decide(&host, &["status"], &[]).expect_err("an error");
    assert!(err.to_string().starts_with("needs root: sudo ran moi, but not as root"), "{err}");
}
