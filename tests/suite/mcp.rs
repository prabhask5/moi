//! The connector (ARCHITECTURE.md § The connector): the tier of every command, and what a session may
//! and may not run.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::path::Path;

use cestmoi::cli::Cli;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::mcp::lock;
use cestmoi::mcp::tiers::{self, Tier, Why};
use clap::CommandFactory;

use crate::common;

fn paths(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
    for sub in cmd.get_subcommands() {
        let path = if prefix.is_empty() { sub.get_name().to_string() } else { format!("{prefix} {}", sub.get_name()) };
        out.push(path.clone());
        paths(sub, &path, out);
    }
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

/// The test server tries every command with every grant: one that nobody gave a line to try is found here,
/// and not there half an hour later.
#[test]
fn the_test_server_has_something_to_try_for_every_command() {
    let tries = include_str!("../e2e/tries.py");
    let named: Vec<&str> = tries
        .lines()
        .filter_map(|l| l.strip_prefix("    \"")?.split_once("\": Try("))
        .map(|(command, _)| command)
        .collect();
    let missing: Vec<&str> = tiers::TABLE.iter().map(|r| r.path).filter(|p| !named.contains(p)).collect();
    assert!(missing.is_empty(), "tests/e2e/tries.py has nothing to try for {missing:?}");
    let gone: Vec<&&str> = named.iter().filter(|n| !tiers::TABLE.iter().any(|r| r.path == **n)).collect();
    assert!(gone.is_empty(), "tests/e2e/tries.py names what is no command: {gone:?}");
}

#[test]
fn every_command_has_a_tier_and_every_tier_a_command() {
    let mut all = Vec::new();
    paths(&Cli::command(), "", &mut all);
    let missing: Vec<_> = all.iter().filter(|p| tiers::row_of(p).is_none()).collect();
    assert!(missing.is_empty(), "commands without a row in mcp::tiers::TABLE: {missing:?}");
    let unknown: Vec<_> = tiers::TABLE.iter().filter(|r| !all.iter().any(|p| p == r.path)).map(|r| r.path).collect();
    assert!(unknown.is_empty(), "rows that name no command: {unknown:?}");
    let mut seen = std::collections::BTreeSet::new();
    for r in tiers::TABLE {
        assert!(seen.insert(r.path), "two rows for `{}`", r.path);
    }
}

#[test]
fn a_command_line_gets_the_tier_of_its_row() {
    let tier = |line: &str| tiers::classify(&words(line)).map(|(_, t)| t);
    assert_eq!(tier("status"), Ok(Tier::Read));
    assert_eq!(tier("route add photos --port 2342"), Ok(Tier::Write));
    assert_eq!(tier("route remove photos"), Ok(Tier::Waits(Why::Removal)));
    assert_eq!(tier("route proxy remove"), Ok(Tier::Waits(Why::Removal)));
    assert_eq!(tier("secret set cloudflare.api_token"), Ok(Tier::Waits(Why::Secret)));
    assert_eq!(tier("archive clean --older-than 30d"), Ok(Tier::Waits(Why::Data)));
}

#[test]
fn flags_change_the_tier() {
    let tier = |line: &str| tiers::classify(&words(line)).map(|(_, t)| t);
    assert_eq!(tier("doctor"), Ok(Tier::Read));
    assert_eq!(tier("doctor --fix"), Ok(Tier::Write));
    assert_eq!(tier("archive clean --dry-run"), Ok(Tier::Read));
    assert_eq!(tier("init --dry-run"), Ok(Tier::Read));
    assert_eq!(tier("context share --list"), Ok(Tier::Read));
    assert_eq!(tier("context share"), Ok(Tier::Waits(Why::SendsOut)));
    assert_eq!(tier("devbox up --dotfiles https://example.com/dotfiles.git"), Ok(Tier::Waits(Why::Root)));
    assert_eq!(tier("devbox up --kuma-updates-url https://status.example.com"), Ok(Tier::Waits(Why::SendsOut)));
    assert_eq!(tier("devbox up --dry-run --dotfiles https://example.com/d.git"), Ok(Tier::Read));
    assert!(tier("devbox passcode").is_err(), "whoever has the link is signed in to DevRex");
    assert_eq!(tier("init monitors --beszel-remove"), Ok(Tier::Waits(Why::Data)));
    // the drill starts containers, whatever else is asked for
    assert_eq!(tier("backup --dry-run"), Ok(Tier::Read));
    assert_eq!(tier("backup --dry-run --drill"), Ok(Tier::Write));
    // only the flag of the command that runs is its dry run: not one of a command above it
    assert_ne!(tier("backup --dry-run unlock"), Ok(Tier::Read));
    // what can be undone is read; an undo is the user's
    assert_eq!(tier("undo"), Ok(Tier::Read));
    assert_eq!(tier("undo --json"), Ok(Tier::Read));
    assert_eq!(tier("undo 0a1b2c --yes"), Ok(Tier::Waits(Why::TakesBack)));
    assert_eq!(tier("mcp revoke 0a1b2c"), Ok(Tier::Waits(Why::Access)));
}

/// A flag is no way round a question that is the user's: each that opens something, sends something
/// elsewhere or lets somebody in waits, with its value after a space or an equals sign.
#[test]
fn a_flag_that_opens_something_waits() {
    let tier = |line: &str| tiers::classify(&words(line)).map(|(_, t)| t);
    for (line, why) in [
        ("route add photos --who anyone", Why::Access),
        ("route add photos --who=anyone --yes", Why::Access),
        ("route edit photos --who anyone", Why::Access),
        ("route add photos --email else@example.com", Why::Access),
        ("route add photos --public /", Why::Access),
        ("route add photos --health /admin", Why::Access),
        ("route add photos --block none", Why::Access),
        ("route edit photos --block /other", Why::Access),
        ("route edit photos --only none", Why::Access),
        ("route edit photos --port 9000", Why::Access),
        ("init monitors --status-name status", Why::Access),
        ("init monitors --alerts phone", Why::SendsOut),
        ("init adguard --adguard-devices dhcp", Why::Answer),
        ("init homepage --homepage-install remove", Why::Answer),
        ("init backup --backup-dir /srv/share", Why::Answer),
        ("data fungible /opt", Why::Data),
        ("route add photos --video public", Why::Answer),
        ("devbox up --metrics-key ssh-ed25519-AAAAFAKE", Why::Access),
        ("devbox up --image images:other", Why::Root),
        ("init monitors --smtp-host mail.example.com", Why::SendsOut),
        ("init monitors --email-to else@example.com", Why::SendsOut),
        // the reason that no window lets through is the one that counts, in either order
        ("init monitors --beszel-remove x --smtp-host mail.example.com", Why::Data),
        ("init monitors --smtp-host mail.example.com --beszel-remove x", Why::Data),
    ] {
        assert_eq!(tier(line), Ok(Tier::Waits(why)), "`{line}`");
    }
    for line in [
        "route add photos --who me --yes",
        "route add photos --block /admin --only /share",
        "route add photos --health none --public none",
    ] {
        assert_eq!(tier(line), Ok(Tier::Write), "`{line}`");
    }
}

/// Every flag of a command that writes at once is known here: a new one is looked at before a session
/// can pass it without the user.
#[test]
fn every_flag_that_writes_at_once_was_looked_at() {
    fn look(cmd: &clap::Command, path: &str, out: &mut Vec<String>) {
        for sub in cmd.get_subcommands() {
            let path = format!("{path} {}", sub.get_name()).trim().to_string();
            if tiers::row_of(&path).is_some_and(|r| r.tier == Tier::Write) {
                for arg in sub.get_arguments().filter(|a| !a.is_global_set()) {
                    let Some(long) = arg.get_long().filter(|l| !["help", "version", "dry-run"].contains(l)) else {
                        continue;
                    };
                    let line = format!("{path} --{long} x");
                    if tiers::classify(&words(&line)).is_ok_and(|(_, t)| t == Tier::Write) {
                        out.push(format!("{path} --{long}"));
                    }
                }
            }
            look(sub, &path, out);
        }
    }
    let mut cmd = Cli::command();
    cmd.build();
    let mut all = Vec::new();
    look(&cmd, "", &mut all);
    all.sort();
    crate::common::assert_golden(
        &std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/mcp-write-flags.txt"),
        &format!("{}\n", all.join("\n")),
    );
}

#[test]
fn what_is_never_offered_is_refused_with_its_reason() {
    for line in ["uninstall", "recovery-card", "notes", "daemon", "completions bash", "terminal serve", "man"] {
        let why = tiers::classify(&words(line)).unwrap_err();
        assert!(why.contains("is not offered here"), "{line}: {why}");
    }
    for line in [
        "init --email-key-file /etc/shadow",
        "devbox up --binaries /tmp/x",
        "devbox up --github-token-from gh",
        "init --watchdog-url-file=/etc/moi/secrets.toml",
        "init mcp",
        "init MCP --yes",
        "init monitoring,mcp",
        "init --dry-run mcp",
    ] {
        let why = tiers::classify(&words(line)).unwrap_err();
        assert!(why.contains("is not offered here"), "{line}: {why}");
    }
    let why = tiers::classify(&words("rm -rf /")).unwrap_err();
    assert!(why.contains("is not a moi command"), "{why}");
    assert!(tiers::classify(&[]).is_err());
}

#[test]
fn a_write_window_never_lets_root_secrets_or_lost_data_through() {
    assert!(!Why::Root.window_lets_through());
    assert!(!Why::Secret.window_lets_through());
    assert!(!Why::Data.window_lets_through());
    assert!(!Why::TakesBack.window_lets_through());
    assert!(!Why::Answer.window_lets_through());
    for why in [Why::Removal, Why::Firewall, Why::SendsOut, Why::Access] {
        assert!(why.window_lets_through(), "{why:?}");
    }
}

#[test]
fn moi_mcp_commands_prints_the_table() {
    let out =
        std::process::Command::new(env!("CARGO_BIN_EXE_moi")).args(["--json", "mcp", "commands"]).output().unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let v: serde_json::Value = serde_json::from_slice(&out.stdout).unwrap();
    let rows = v["commands"].as_array().unwrap();
    assert_eq!(rows.len(), tiers::TABLE.len());
    assert!(rows.iter().any(|r| r["command"] == "moi route remove" && r["tier"] == "waits"));
}

/// The page of an approval and its push ask in words, never by the command alone.
#[test]
fn every_command_that_waits_asks_in_words() {
    for r in tiers::TABLE.iter().filter(|r| matches!(r.tier, Tier::Waits(_))) {
        // each as it is typed, with the argument it takes
        let line = match r.path {
            "firewall open" => "firewall open 8443".to_string(),
            "data forget" | "data fungible" | "secret set" | "secret unset" | "route remove" => {
                format!("{} photos", r.path)
            }
            path => path.to_string(),
        };
        let asks = tiers::asks(&words(&line));
        assert!(!asks.starts_with("Run moi"), "`{line}` has no words");
        assert!(asks.starts_with(|c: char| c.is_ascii_uppercase()) && !asks.ends_with(['?', '.']), "{asks}");
    }
    assert_eq!(tiers::asks(&words("route remove photos")), "Remove the name photos");
    assert_eq!(tiers::asks(&words("firewall open 8443/tcp --from 10.0.0.0/8")), "Open port 8443/tcp in the firewall");
    // what is named is the argument, never a flag's value, wherever the flag stands
    assert_eq!(tiers::asks(&words("firewall open --from 10.0.0.0/8 8443")), "Open port 8443 in the firewall");
    // one that waits for a flag's sake is its command
    assert_eq!(tiers::asks(&words("devbox up --metrics-key")), "Run moi devbox up --metrics-key");
}

/// What is particular in a change's name decides its picture before what is general.
#[test]
fn a_change_and_a_command_have_their_picture() {
    use cestmoi::mcp::prints::Picture;
    for (what, picture) in [
        ("Tunnel rule", Picture::Tunnel),
        ("DNS record", Picture::Sign),
        ("Uptime Kuma", Picture::Bell),
        ("Sign-in in front of photos", Picture::Door),
        ("the secret cloudflare_api_token", Picture::Envelope),
        ("the container photos", Picture::Box),
        ("Port 8443/tcp", Picture::Bricks),
        ("the backup of photos", Picture::Safe),
        ("something else", Picture::Computer),
    ] {
        assert_eq!(Picture::of_change(what), picture, "{what}");
    }
    for (line, picture) in [
        ("route add photos", Picture::Tag),
        ("clean", Picture::Scissors),
        ("route remove photos", Picture::Tag),
        ("devbox up", Picture::Computer),
    ] {
        assert_eq!(Picture::of_command(line), picture, "{line}");
    }
}

/// A flag may stand before a command's last words, and `--json` anywhere: the command is the same.
#[test]
fn a_flag_in_between_makes_no_other_command() {
    let tier = |line: &str| tiers::classify(&words(line)).map(|(r, t)| (r.path, t));
    for (line, path) in [
        ("route --json proxy --quiet remove", "route proxy remove"),
        ("data --json forget /srv", "data forget"),
        ("archive --json clean", "archive clean"),
        ("firewall --quiet open 8443", "firewall open"),
        ("secret --json unset x", "secret unset"),
        ("--json route --quiet remove photos", "route remove"),
    ] {
        let (found, t) = tier(line).unwrap();
        assert_eq!(found, path, "{line}");
        assert!(matches!(t, Tier::Waits(_)), "{line}: {t}");
    }
    for line in ["updates watch photos -- --dry-run", "cloudflare r2 --keys-from /etc/shadow", "snapshot --state /tmp"]
    {
        assert!(tier(line).is_err(), "{line}");
    }
    for line in ["app --json passcode", "--json uninstall"] {
        assert!(tier(line).is_err(), "{line}");
    }
    // every row of the table, with `--json` between any two of its words, is that row
    for r in tiers::TABLE {
        let parts = words(r.path);
        for at in 0..=parts.len() {
            let mut line = parts.clone();
            line.insert(at, "--json".into());
            match tiers::classify(&line) {
                Ok((found, _)) => assert_eq!(found.path, r.path, "{line:?}"),
                Err(_) => assert!(matches!(r.tier, Tier::NotATool(_)), "{line:?}"),
            }
        }
    }
}

/// What decides a tier by its name has no other spelling: no short form, no alias.
#[test]
fn flags_and_commands_have_one_spelling() {
    fn look(cmd: &clap::Command, path: &str) {
        assert_eq!(cmd.get_all_aliases().count(), 0, "{path} has another name");
        for arg in cmd.get_arguments() {
            let other = arg.get_all_aliases().map_or(0, |a| a.len());
            assert_eq!(other, 0, "{path}: {arg} has another name");
            assert!(arg.get_short().is_none_or(|c| "hVqyn".contains(c)), "{path}: {arg} has a short form");
        }
        for sub in cmd.get_subcommands() {
            look(sub, &format!("{path} {}", sub.get_name()));
        }
    }
    look(&Cli::command(), "moi");
}

/// A command that reads must read with every flag it takes: one that gets a flag is looked at here.
#[test]
fn what_reads_reads_with_every_flag() {
    fn look(cmd: &clap::Command, path: &str, out: &mut Vec<String>) {
        for sub in cmd.get_subcommands() {
            let path = format!("{path} {}", sub.get_name()).trim().to_string();
            if tiers::row_of(&path).is_some_and(|r| r.tier == Tier::Read) {
                let long = sub.get_arguments().filter(|a| !a.is_global_set()).filter_map(clap::Arg::get_long);
                out.extend(long.map(|l| format!("{path} --{l}")));
            }
            look(sub, &path, out);
        }
    }
    let only_reads =
        ["check --push", "route list --all", "devbox status --why", "devbox status --all", "log --only", "apps --only"];
    let mut cmd = Cli::command();
    cmd.build();
    let mut all = Vec::new();
    look(&cmd, "", &mut all);
    for line in all.iter().filter(|l| !l.ends_with("--help") && !l.ends_with("--version")) {
        // with a value and without: what clap does not take cannot run
        for line in [line.clone(), format!("{line} x"), format!("{line}=x")] {
            let reads = tiers::classify(&words(&line)).is_ok_and(|(_, t)| t == Tier::Read);
            assert_eq!(reads, only_reads.iter().any(|r| line.starts_with(r)), "`{line}`");
        }
    }
}

/// `moi devbox update` runs `devbox up`, which runs `moi firewall apply`: a process of its own, whose
/// parents lead to the one that holds the lock and waits for it.
#[test]
fn a_command_that_a_change_started_through_another_program_is_part_of_it() {
    let host = FixtureHost::open(&common::fixture_dir("minimal"))
        .unwrap()
        .with_overlay(&common::scratch("change-inside-a-change"))
        .unwrap();
    let write = |path: &str, text: &str| host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    for dir in ["/run", "/proc/self", "/proc/4200"] {
        host.create_dir_all(Path::new(dir), 0o755).unwrap();
    }
    let held = host.lock(Path::new(lock::LOCK)).unwrap().unwrap();
    write(lock::WHO, "moi devbox update\n4100\n");
    write("/proc/self/stat", "4300 (moi) S 4200 4100 1 0");
    write("/proc/4200/stat", "4200 (a program) of (brackets) S 4100 4100 1 0");
    assert!(
        lock::take(&host, "moi firewall apply", "moi firewall apply").unwrap().is_none(),
        "it takes no lock of its own"
    );

    // one started from somewhere else waits, and says for whom
    write("/proc/4200/stat", "4200 (bash) S 1 4200 1 0");
    let said = lock::take(&host, "moi firewall apply", "moi firewall apply").unwrap_err().to_string();
    assert!(said.contains("another change is running (`moi devbox update`): moi waited a minute"), "{said}");

    // and so does everything while a job of the daemon's holds it, which names no process
    write("/proc/4200/stat", "4200 (devbox) S 4100 4100 1 0");
    write(lock::WHO, "the daemon's job routes\n\n");
    assert!(lock::take(&host, "moi firewall apply", "moi firewall apply").is_err());
    drop(held);
    let own = lock::take(&host, "moi firewall apply", "moi firewall apply").unwrap();
    assert!(own.is_some());
    assert_eq!(
        host.read_to_string(Path::new(lock::WHO)).unwrap(),
        format!("moi firewall apply\n{}\n", std::process::id())
    );
}
