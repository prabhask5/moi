//! The check cases (ARCHITECTURE.md § Checks (Message contract)): for the machine state of each case, the
//! built-in check must produce exactly the status and message in its `expected` file.
//!
//! A case is `tests/check-cases/<check>/<case>/`: `host/` (a fixture case layered over `hosts/atlas`),
//! `prev.json` (what the previous run left behind), `expected` (status, then the message — trailing
//! spaces included) and `README.md` (the condition it covers).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::checks::{self, Memory, Mode};
use cestmoi::config::{self, Paths};
use cestmoi::host::{FixtureHost, Host};
use cestmoi::state::StateDir;

fn cases_dir(check: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/check-cases").join(check)
}

fn cases(check: &str) -> Vec<String> {
    let mut names: Vec<String> = std::fs::read_dir(cases_dir(check))
        .unwrap()
        .map(|e| e.unwrap())
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    names.sort();
    names
}

/// Run one case; returns (expected, actual) as `status\nmessage`.
fn run_case(check: &str, case: &str) -> (String, String) {
    let dir = cases_dir(check).join(case);
    let overlay = common::scratch(&format!("check-case-{check}-{case}"));
    // a case that changes nothing about the machine has no host/ directory (git keeps no empty ones)
    let mut fixture = FixtureHost::open(&common::fixture_dir("atlas")).unwrap();
    if dir.join("host").is_dir() {
        fixture = fixture.with_case(&dir.join("host")).unwrap();
    }
    let fixture = fixture.with_overlay(&overlay).unwrap();
    let host: Arc<dyn Host> = Arc::new(fixture);
    let loaded = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let mut config = loaded.config;
    // how the user chose to be told of each rule's repairs: rule → "always" or "unfixed"
    let told: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("prev.json")).unwrap()).unwrap();
    for (rule, tell) in told["tell"].as_object().into_iter().flatten() {
        let rule = config.heal.iter_mut().find(|r| r.name == *rule).unwrap_or_else(|| panic!("no heal rule {rule}"));
        rule.tell = Some(if tell == "always" { config::Tell::Always } else { config::Tell::Unfixed });
    }
    let config = Arc::new(config);
    let state = StateDir::new(config.state.dir.clone());
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();

    // what the previous run left behind
    let prev: serde_json::Value =
        serde_json::from_str(&std::fs::read_to_string(dir.join("prev.json")).unwrap()).unwrap();
    let mut memory = Memory::default();
    for (key, value) in prev["values"].as_object().into_iter().flatten() {
        memory.values.insert(key.clone(), value.as_str().unwrap().to_string());
    }
    for (condition, runs) in prev["sustained"].as_object().into_iter().flatten() {
        memory.sustained.insert(condition.clone(), u32::try_from(runs.as_u64().unwrap()).unwrap());
    }
    memory.save(&db, check, 0).unwrap();
    // heal rules that ran lately: rule → seconds ago
    for (rule, ago) in prev["heal"].as_object().into_iter().flatten() {
        let at = cestmoi::host::unix_seconds(host.now()) - ago.as_i64().unwrap();
        db.conn().execute("INSERT INTO heal_cooldowns (rule, last_run) VALUES (?1, ?2)", (rule, at)).unwrap();
    }

    let the_check = checks::enabled(&config)
        .into_iter()
        .find(|c| c.name() == check)
        .unwrap_or_else(|| panic!("{check} is not enabled"));
    let result = checks::run(&host, &config, &db, &the_check, Mode::Record).unwrap();
    let expected = std::fs::read_to_string(dir.join("expected")).unwrap();
    // the message may end in a space: only the final newline of the file is not part of it
    let expected = expected.strip_suffix('\n').unwrap_or(&expected).to_string();
    (expected, format!("{}\n{}", result.status.as_str(), result.message))
}

fn run_suite(check: &str, required: &[&str]) {
    let names = cases(check);
    for needed in required {
        assert!(
            names.iter().any(|n| n == needed),
            "tests/check-cases/{check}/{needed} is missing: every condition that changes the message needs a case"
        );
    }
    let mut failures = Vec::new();
    for case in &names {
        let dir = cases_dir(check).join(case);
        assert!(dir.join("README.md").is_file(), "{check}/{case} must say what it covers (README.md)");
        let (expected, actual) = run_case(check, case);
        if expected != actual {
            failures.push(format!("{check}/{case}\n  expected: {expected:?}\n  actual:   {actual:?}"));
        }
    }
    assert!(
        failures.is_empty(),
        "{} of {} cases differ from their expected message:\n{}",
        failures.len(),
        names.len(),
        failures.join("\n")
    );
}

#[test]
fn resources_messages() {
    run_suite(
        "resources",
        &[
            "ok",
            "first-run",
            "cpu-counters-unchanged",
            "cpu-hot-first-run",
            "cpu-hot-sustained",
            "cpu-cooled-down",
            "mem-hot-first-run",
            "mem-hot-sustained",
            "swap-full-idle",
            "swap-full-first-run",
            "swap-busy",
            "swap-busy-for-long",
            "swap-burst",
            "swap-calmed-down",
            "swap-after-a-boot",
            "no-swap",
            "temp-hot-first-run",
            "temp-hot-sustained",
            "no-cpu-sensor",
            "other-sensors-ignored",
            "oom",
            "everything",
        ],
    );
}

#[test]
fn storage_messages() {
    run_suite(
        "storage",
        &[
            "ok",
            "disk-missing",
            "smart-timeout",
            "smart-unreadable",
            "smartctl-not-installed",
            "virtual-disk",
            "usb-no-smart",
            "smart-read-fails",
            "smart-failing",
            "smart-failing-and-threshold",
            "smart-other-bits",
            "nvme-critical-warning",
            "nvme-worn",
            "nvme-no-wear-value",
            "nvme-media-errors",
            "nvme-too-hot",
            "hdd-bad-sectors",
            "hdd-too-hot",
            "hdd-temp-from-190",
            "hdd-no-temp",
            "kernel-errors",
            "kernel-errors-not-disks",
            "disk-full",
            "inodes",
            "no-inode-count",
            "df-failed",
            "read-only",
            "not-mounted",
            "not-writable",
            "everything",
            // deviations (6) and (7): baselines, self-tests, sleeping disks
            "counter-above-baseline",
            "crc-above-baseline",
            "acknowledged-unchanged",
            "self-test-failed",
            "disk-asleep",
            "disk-asleep-too-long",
            "disk-moved",
            "disk-swapped",
        ],
    );
}

#[test]
fn services_messages() {
    run_suite(
        "services",
        &[
            "ok",
            "container-exited",
            "container-unhealthy",
            "container-restarting",
            "container-restarted",
            "container-restarted-first-look",
            "container-restarted-new",
            "container-healthy",
            "container-ignored",
            "swarm-replicas",
            "swarm-tasks-failing",
            "http-no-ip",
            "http-refused",
            "http-5xx",
            "http-4xx-without-key",
            "http-api-key",
            "http-reports-problem",
            "http-key-wins-over-trouble",
            "exec-fails",
            "exec-unexpected-output",
            "proxy-lost-network",
            "proxy-reconnect-failed",
            "proxy-reconnect-did-not-hold",
            "lan-bad-gateway",
            "lan-401-is-ok",
            "lan-proxy-down",
            "public-retry-ok",
            "public-http-error",
            "public-cloudflare-origin",
            "public-dns-failed",
            "public-dns-timeout",
            "public-refused",
            "public-connect-timeout",
            "public-tls-timeout",
            "public-tls-error",
            "public-no-response",
            "public-too-slow",
            "public-slow-body-with-good-status",
            "public-dropped",
            "proxy-errors",
            "firewall-rule-missing",
            "firewall-unreadable",
            "vpn-restart",
            "vpn-restart-cooldown",
            "vpn-restart-after-cooldown",
            "vpn-dependant-failing",
            "vpn-gluetun-mentioned",
            "vpn-repair-still-fails",
            "everything",
        ],
    );
}

#[test]
fn expected_files_are_never_empty_and_name_a_status() {
    for check in ["resources", "storage", "services"] {
        for case in cases(check) {
            let text = std::fs::read_to_string(cases_dir(check).join(&case).join("expected")).unwrap();
            let (status, message) =
                text.split_once('\n').unwrap_or_else(|| panic!("{check}/{case}: expected needs two lines"));
            assert!(status == "up" || status == "down", "{check}/{case}: {status}");
            assert!(!message.trim().is_empty(), "{check}/{case}");
        }
    }
}
