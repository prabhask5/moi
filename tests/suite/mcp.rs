//! The connector (ARCHITECTURE.md § The connector): the tier of every command, and what a session may
//! and may not run.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use cestmoi::cli::Cli;
use cestmoi::mcp::tiers::{self, Tier, Why};
use clap::CommandFactory;

fn paths(cmd: &clap::Command, prefix: &str, out: &mut Vec<String>) {
    for sub in cmd.get_subcommands() {
        if sub.get_name() == "help" {
            continue;
        }
        let path = if prefix.is_empty() { sub.get_name().to_string() } else { format!("{prefix} {}", sub.get_name()) };
        out.push(path.clone());
        paths(sub, &path, out);
    }
}

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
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
    assert_eq!(tier("ssh authorize ssh-ed25519 AAAA"), Ok(Tier::Waits(Why::Root)));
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
    assert_eq!(tier("devbox up --host-shell"), Ok(Tier::Waits(Why::Root)));
    assert_eq!(tier("devbox up --ntfy-url https://ntfy.example.com"), Ok(Tier::Waits(Why::SendsOut)));
    assert_eq!(tier("devbox up --dry-run --dotfiles https://example.com/d.git"), Ok(Tier::Read));
    assert_eq!(tier("devbox up --host-user alex"), Ok(Tier::Waits(Why::Root)));
    assert_eq!(tier("devbox up --ntfy-topic FAKE-topic"), Ok(Tier::Waits(Why::SendsOut)));
    assert_eq!(tier("init monitors --beszel-remove"), Ok(Tier::Waits(Why::Data)));
    // the drill starts containers, whatever else is asked for
    assert_eq!(tier("backup --dry-run"), Ok(Tier::Read));
    assert_eq!(tier("backup --dry-run --drill"), Ok(Tier::Write));
    // only the flag of the command that runs is its dry run: not one of a command above it
    assert_ne!(tier("devbox ssh keys add --dry-run ssh-ed25519-AAAAFAKE"), Ok(Tier::Read));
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
        ("ssh up --user alex", Why::Access),
        ("ssh up --passwords", Why::Access),
        ("devbox up --metrics-key ssh-ed25519-AAAAFAKE", Why::Access),
        ("devbox up --image images:other", Why::Root),
        ("init monitors --smtp-host mail.example.com", Why::SendsOut),
        ("init monitors --email-to else@example.com", Why::SendsOut),
        // the reason that no window lets through is the one that counts, in either order
        ("init monitors --beszel-remove x --ntfy-server https://ntfy.example.com", Why::Data),
        ("init monitors --ntfy-server https://ntfy.example.com --beszel-remove x", Why::Data),
    ] {
        assert_eq!(tier(line), Ok(Tier::Waits(why)), "`{line}`");
    }
    for line in [
        "route add photos --who me --yes",
        "route add photos --block /admin --only /share",
        "route add photos --health none --public none",
        "ssh up --keys-only",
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
    for line in ["uninstall", "recovery-card", "notes", "daemon", "completions bash", "ssh session", "man"] {
        let why = tiers::classify(&words(line)).unwrap_err();
        assert!(why.contains("is not offered here"), "{line}: {why}");
    }
    for line in [
        "init --email-key-file /etc/shadow",
        "devbox up --binaries /tmp/x",
        "devbox up --ssh-keys /root/.ssh/id_ed25519.pub",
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
            "data forget"
            | "data fungible"
            | "secret set"
            | "secret unset"
            | "route remove"
            | "devbox ssh keys remove" => {
                format!("{} photos", r.path)
            }
            "devbox ssh unban" => format!("{} 10.0.0.7", r.path),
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
    assert_eq!(
        tiers::asks(&words("devbox ssh keys remove --from server laptop")),
        "Remove the key laptop from the server itself"
    );
    // a way into the server itself is said to be one
    assert_eq!(tiers::asks(&words("devbox pair --to devbox")), "Let a new device into the devbox");
    // the words devbox takes for it, and what it asks where nothing is said: as far as that reaches
    for line in ["devbox pair --to host", "devbox pair --to 2"] {
        assert_eq!(tiers::asks(&words(line)), "Let a new device into the server itself", "{line}");
    }
    assert_eq!(tiers::asks(&words("devbox ssh keys pair")), "Let a new key into the devbox and the server itself");
    assert_eq!(tiers::asks(&words("devbox ssh keys --host pair")), "Let a new key into the server itself");
    for line in ["devbox pair", "devbox pair --to 3"] {
        assert_eq!(tiers::asks(&words(line)), "Let a new device into the devbox and the server itself", "{line}");
    }
    assert_eq!(tiers::asks(&words("devbox pair --to server")), "Let a new device into the server itself");
    assert_eq!(tiers::asks(&words("devbox pair --to=both")), "Let a new device into the devbox and the server itself");
    // one that waits for a flag's sake is its command
    assert_eq!(tiers::asks(&words("devbox up --router-port")), "Run moi devbox up --router-port");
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
        ("ssh down", Picture::Door),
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
        ("devbox ssh keys --host add /tmp/key.pub", "devbox ssh keys add"),
        ("devbox ssh --json keys --host remove laptop", "devbox ssh keys remove"),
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
    for line in ["mcp --json passkey", "--json uninstall", "mcp --quiet pin"] {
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
    let only_reads = ["check --push", "route list --all", "devbox status --why", "devbox status --all"];
    let only_reads = [&only_reads[..], &["devbox ssh connect --name", "devbox ssh connect --port"]].concat();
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
