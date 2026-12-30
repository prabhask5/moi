//! The host firewall and the boot tasks (ARCHITECTURE.md § Daemon (Firewall)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use cestmoi::cli;
use cestmoi::config::{self, Config, Paths};
use cestmoi::daemon::Daemon;
use cestmoi::firewall::{self, Family};
use cestmoi::host::{Cmd, FixtureHost, Host};

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    Server { host: fixture.clone(), fixture }
}

/// Text with its line breaks and indentation as single spaces, for what a question wraps.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const SAVED_V4: &str = "/var/lib/moi/archive/firewall/2026-11-26T170000Z.v4.rules";
const SAVED_V6: &str = "/var/lib/moi/archive/firewall/2026-11-26T170000Z.v6.rules";

impl Server {
    fn config(&self) -> Config {
        config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config
    }

    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }

    fn read(&self, path: &str) -> String {
        self.host.read_to_string(Path::new(path)).unwrap()
    }

    fn edit(&self, path: &str, edit: impl FnOnce(String) -> String) {
        let text = edit(self.host.read_to_string(Path::new(path)).unwrap());
        self.host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    }

    /// Commands run that touch the firewall, in order.
    fn firewall_commands(&self) -> Vec<String> {
        self.fixture
            .commands_run()
            .into_iter()
            .filter(|c| c.contains("tables") || c.starts_with("systemd-run") || c.starts_with("systemctl"))
            .collect()
    }

    /// What `iptables-restore --noflush` was given, per run.
    fn restored(&self, tool: &str) -> Vec<String> {
        self.fixture
            .inputs()
            .into_iter()
            .filter(|(line, _)| line == &format!("{tool}-restore --noflush"))
            .map(|(_, input)| input)
            .collect()
    }

    fn daemon(&self) -> Daemon {
        let loaded = config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        Daemon::new(self.host.clone(), loaded).unwrap()
    }
}

const V4_INPUT: &str = "*filter\n:DOCKER-USER - [0:0]\n-F INPUT\n-A INPUT -i lo -j ACCEPT\n-A INPUT -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT\n-A INPUT -p tcp --dport 22 -j ACCEPT\n-A INPUT -j DROP\n-A DOCKER-USER -m comment --comment \"Intra-network container traffic\" -j RETURN\n-A DOCKER-USER -j DROP\nCOMMIT\n";

#[test]
fn the_restore_input_replaces_exactly_the_owned_chains_in_one_transaction() {
    let s = server("firewall-input");
    let config = s.config();
    let rules = firewall::rules(s.host.as_ref(), &config, Family::V4).unwrap();
    assert_eq!(rules.len(), 6);
    // user chains are declared (created if missing, emptied), built-in ones flushed, then all rules
    assert_eq!(firewall::restore_input(&config.firewall.chains, &rules), V4_INPUT);
    // a subset (at boot, before Docker is up): nothing about the other chain
    assert_eq!(
        firewall::restore_input(&["INPUT".to_string()], &rules),
        "*filter\n-F INPUT\n-A INPUT -i lo -j ACCEPT\n-A INPUT -m conntrack --ctstate RELATED,ESTABLISHED -j ACCEPT\n-A INPUT -p tcp --dport 22 -j ACCEPT\n-A INPUT -j DROP\nCOMMIT\n"
    );
    assert!(firewall::builtin("INPUT") && !firewall::builtin("DOCKER-USER"));
}

#[test]
fn a_rules_file_may_only_fill_the_chains_moi_owns() {
    let s = server("firewall-rules");
    let rules = |text: &str| {
        s.host.write(Path::new("/etc/moi/firewall/rules4.txt"), text.as_bytes(), 0o644).unwrap();
        firewall::rules(s.host.as_ref(), &s.config(), Family::V4).map_err(|e| e.to_string())
    };
    // comments, blank lines, inserts and a policy for a built-in chain are fine
    assert_eq!(
        rules("# ssh\n\n-A INPUT -p tcp --dport 22 -j ACCEPT\n-I DOCKER-USER -j RETURN\n-P INPUT DROP\n")
            .unwrap()
            .len(),
        3
    );
    let err = rules("-A INPUT -j ACCEPT\n-A FORWARD -j DROP\n").unwrap_err();
    assert_eq!(
        err,
        "/etc/moi/firewall/rules4.txt:2: chain FORWARD is not one moi manages (firewall.chains = [\"INPUT\", \"DOCKER-USER\"])"
    );
    assert!(rules("-A DOCKER -j ACCEPT\n").unwrap_err().contains("chain DOCKER is not one moi manages"));
    assert!(rules("*nat\n").unwrap_err().contains(":1: only -A, -I and -P lines belong in a rules file"));
    assert!(rules("-F INPUT\n").unwrap_err().contains("only -A, -I and -P lines"));
    assert!(rules("-P DOCKER-USER DROP\n").unwrap_err().contains("only built-in chains have a policy"));
    // a file with a mistake means nothing is applied, for either family
    let (code, err) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 2);
    assert!(err.contains("only built-in chains have a policy"), "{err}");
    assert_eq!(s.firewall_commands(), Vec::<String>::new());
}

#[test]
fn apply_saves_what_was_there_and_touches_nothing_but_the_owned_chains() {
    let s = server("firewall-apply");
    // before: moi has never applied anything
    let (code, out) = s.moi(&["firewall", "status"]);
    assert_eq!(
        (code, out.as_str()),
        (1, "managed chains: INPUT, DOCKER-USER\nv4: never applied by moi\nv6: never applied by moi\n")
    );

    let looked = s.firewall_commands().len();
    let (code, out) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 0, "{out}");
    // the change is shown by its record: what, before → after, why, where the rules there were are kept
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.starts_with("What changed in this run (1 change): This server - the firewall's chains INPUT, DOCKER-USER: the rules that were in force (saved) → 6 rules (v4), 2 rules (v6);"), "{out}");
    assert!(flat.contains("because you ran `moi firewall apply`"), "{out}");
    assert!(flat.contains("the old one is in /var/lib/moi/archive/firewall/"), "{out}");
    assert!(flat.contains("undo: `moi firewall restore 2026-11-26T170000Z`"), "{out}");
    // read, saved, then one transaction per family; no flush of anything else, no rollback machinery at the console
    assert_eq!(
        s.firewall_commands()[looked..],
        [
            // what differs is read first: with nothing to change nothing is applied; then the rules in
            // force, for the change to say what it added and took away
            "iptables -S INPUT",
            "iptables -S DOCKER-USER",
            "ip6tables -S INPUT",
            "ip6tables -S DOCKER-USER",
            "iptables -S INPUT",
            "iptables -S DOCKER-USER",
            "ip6tables -S INPUT",
            "ip6tables -S DOCKER-USER",
            "iptables-save",
            "ip6tables-save",
            // the live chains first: another tool's jumps in them are kept
            "iptables -S INPUT",
            "iptables -S DOCKER-USER",
            "iptables-restore --noflush",
            "iptables -S INPUT",
            "iptables -S DOCKER-USER",
            "ip6tables -S INPUT",
            "ip6tables -S DOCKER-USER",
            "ip6tables-restore --noflush",
            "ip6tables -S INPUT",
            "ip6tables -S DOCKER-USER",
            // the rules in force after
            "iptables -S INPUT",
            "iptables -S DOCKER-USER",
            "ip6tables -S INPUT",
            "ip6tables -S DOCKER-USER"
        ]
    );
    assert_eq!(s.restored("iptables"), [V4_INPUT]);
    assert_eq!(
        s.restored("ip6tables"),
        ["*filter\n:DOCKER-USER - [0:0]\n-F INPUT\n-A INPUT -i lo -j ACCEPT\n-A INPUT -j DROP\nCOMMIT\n"]
    );
    for input in s.restored("iptables") {
        assert!(
            !input.contains("DOCKER-ISOLATION")
                && !input.contains("f2b")
                && !input.contains("*nat")
                && !input.contains("FORWARD"),
            "{input}"
        );
    }
    // what was there before is kept, private to root
    let saved = s.host.read_to_string(Path::new(SAVED_V4)).unwrap();
    assert!(
        saved.contains(":f2b-sshd - [0:0]") && saved.contains("*filter"),
        "the whole rule set, other chains included"
    );
    assert_eq!(s.host.metadata(Path::new(SAVED_V4)).unwrap().mode, 0o600);
    assert!(s.host.exists(Path::new(SAVED_V6)));

    let (code, out) = s.moi(&["firewall", "status"]);
    assert_eq!((code, out.as_str()), (0, "managed chains: INPUT, DOCKER-USER\nv4: in sync\nv6: in sync\n"));
    assert_eq!(
        s.moi(&["firewall", "diff"]),
        (
            0,
            "no difference: the managed chains are what moi applied, and the rules files have not changed\n"
                .to_string()
        )
    );
}

#[test]
fn status_and_diff_tell_a_changed_file_from_changed_live_rules() {
    let s = server("firewall-drift");
    // before the first apply: the live chains against the file
    let (code, out) = s.moi(&["firewall", "diff"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("--- v4: live\n+++ v4: /etc/moi/firewall/rules4.txt\n@@"), "{out}");
    assert_eq!(s.moi(&["firewall", "apply"]).0, 0);

    // the user edits the rules file
    s.edit("/etc/moi/firewall/rules4.txt", |t| t.replace("--dport 22", "--dport 2222"));
    let (code, out) = s.moi(&["firewall", "status"]);
    assert_eq!(
        (code, out.lines().nth(1).unwrap()),
        (
            1,
            "v4: the rules file changed since moi applied it: `moi firewall diff` shows how, `moi firewall apply` puts it in force"
        )
    );
    let (_, out) = s.moi(&["firewall", "diff"]);
    assert!(out.starts_with("v4: /etc/moi/firewall/rules4.txt changed since it was applied; `moi firewall apply` replaces the chains with:\n  -A INPUT -i lo -j ACCEPT\n"), "{out}");
    assert!(out.contains("  -A INPUT -p tcp --dport 2222 -j ACCEPT\n"));
    s.edit("/etc/moi/firewall/rules4.txt", |t| t.replace("--dport 2222", "--dport 22"));
    assert_eq!(s.moi(&["firewall", "status"]).0, 0);

    // someone (or something) changes the live chain behind moi's back
    s.fixture.add_command(
        "iptables -S INPUT",
        0,
        "-P INPUT ACCEPT\n-A INPUT -i lo -j ACCEPT\n-A INPUT -p tcp -m tcp --dport 8080 -j ACCEPT\n-A INPUT -j DROP\n",
    );
    let (code, out) = s.moi(&["firewall", "status", "--json"]);
    assert_eq!(code, 1);
    let v: serde_json::Value = serde_json::from_str(&out).unwrap();
    assert_eq!(
        v["families"],
        serde_json::json!([{ "family": "v4", "state": "drifted" }, { "family": "v6", "state": "in_sync" }])
    );
    let (code, out) = s.moi(&["firewall", "diff"]);
    assert_eq!(code, 1);
    assert!(out.starts_with("--- v4: applied by moi\n+++ v4: live\n"), "{out}");
    assert!(
        out.contains("+-A INPUT -p tcp -m tcp --dport 8080 -j ACCEPT\n")
            && out.contains("--A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n"),
        "{out}"
    );
}

fn rollback_timer(s: &Server, status: i32) {
    s.fixture.add_command(
        &format!("systemd-run --quiet --collect --unit=moi-firewall-rollback --on-active=90s /bin/sh -c iptables-restore '{SAVED_V4}'; ip6tables-restore '{SAVED_V6}'"),
        status,
        "",
    );
    s.fixture.add_command("systemctl stop moi-firewall-rollback.timer", 0, "");
    s.fixture.add_command(&format!("iptables-restore {SAVED_V4}"), 0, "");
    s.fixture.add_command(&format!("ip6tables-restore {SAVED_V6}"), 0, "");
}

#[test]
fn over_ssh_the_way_back_is_arranged_before_anything_changes() {
    let s = server("firewall-ssh-yes");
    s.fixture.set_env("SSH_CONNECTION", "203.0.113.5 50000 192.0.2.10 22");
    rollback_timer(&s, 0);
    s.fixture.answer("yes");
    let (code, out) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 0, "{out}");
    let commands = s.firewall_commands();
    let position = |needle: &str| {
        commands.iter().position(|c| c.starts_with(needle)).unwrap_or_else(|| panic!("{needle} not run: {commands:?}"))
    };
    assert!(position("iptables-save") < position("systemd-run"), "saved before the timer is armed");
    assert!(
        position("systemd-run") < position("iptables-restore --noflush"),
        "the rollback is scheduled before any rule changes"
    );
    // (what follows only reads the chains, for the change's list of the rules that differ)
    assert_eq!(
        commands.iter().rfind(|c| !c.contains(" -S ")).unwrap(),
        "systemctl stop moi-firewall-rollback.timer",
        "confirmed: the timer is disarmed"
    );
    assert!(!commands.iter().any(|c| c == &format!("iptables-restore {SAVED_V4}")), "nothing was rolled back");
    let asked = s.fixture.asked();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(
        asked[0].starts_with("\nThe firewall rules just applied, while you are connected over SSH\n")
            && asked[0].contains("the timer moi-firewall-rollback")
            && asked[0].ends_with("Can you still reach the server, and keep the rules? [y/N] "),
        "{asked:?}"
    );
    assert_eq!(s.moi(&["firewall", "status"]).0, 0);
}

/// What moi put back itself (`moi firewall restore`, or its timer) is not said to be somebody else's doing.
#[test]
fn rules_that_were_put_back_are_told_from_rules_somebody_changed() {
    let s = server("firewall-back");
    assert_eq!(s.moi(&["firewall", "apply"]).0, 0);
    let input = s.fixture.run(&Cmd::new("iptables").arg("-S").arg("INPUT")).unwrap().stdout_str().to_string();
    let fewer: Vec<&str> = input.lines().filter(|l| !l.contains("--dport 22")).collect();
    assert!(fewer.len() < input.lines().count(), "{input}");
    s.fixture.add_command("iptables -S INPUT", 0, &format!("{}\n", fewer.join("\n")));
    let (_, out) = s.moi(&["firewall", "status"]);
    assert!(out.contains("something else changed the rules in force"), "{out}");
    let live = cestmoi::firewall::live(s.host.as_ref(), &s.config(), Family::V4).unwrap();
    s.host.write(Path::new(SAVED_V4), format!("*filter\n{live}COMMIT\n").as_bytes(), 0o600).unwrap();
    let (_, out) = s.moi(&["firewall", "status"]);
    assert!(out.contains("the rules from before the last apply are in force again"), "{out}");
}

/// What `iptables -S` lists, the way a saving has it: a policy stands with its chain (`:INPUT DROP [0:0]`).
fn as_saved(live: &str) -> String {
    let line = |l: &str| l.strip_prefix("-P ").map_or_else(|| l.to_string(), |policy| format!(":{policy} [0:0]"));
    live.lines().map(|l| line(l) + "\n").collect()
}

/// An apply with nothing to change applies nothing and records no change; one over SSH under a
/// sudo that dropped the environment still arranges the way back; and the undo is a command of moi's, never a raw `sudo iptables-restore`.
#[test]
fn an_apply_changes_only_what_differs_finds_ssh_by_its_processes_and_is_undone_by_moi() {
    let s = server("firewall-cc");
    let (code, out) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = s.moi(&["firewall", "apply"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "nothing to change, and nothing was changed: the managed chains are what the rules files say\n")
    );

    // the undo the change names is one moi command
    s.fixture.add_command(&format!("iptables-restore {SAVED_V4}"), 0, "");
    s.fixture.add_command(&format!("ip6tables-restore {SAVED_V6}"), 0, "");
    let (code, out) = s.moi(&["firewall", "restore", "2026-11-26T170000Z"]);
    assert_eq!(code, 0, "{out}");
    let commands = s.firewall_commands();
    assert!(
        commands.contains(&format!("iptables-restore {SAVED_V4}"))
            && commands.contains(&format!("ip6tables-restore {SAVED_V6}")),
        "{commands:?}"
    );
    assert!(out.split_whitespace().collect::<Vec<_>>().join(" ").contains("undo: `moi firewall apply`"), "{out}");
    // a saving whose rules are the ones in force: nothing is restored, and nothing is recorded
    let config = s.config();
    for (family, file) in [(Family::V4, SAVED_V4), (Family::V6, SAVED_V6)] {
        let live = cestmoi::firewall::live(s.host.as_ref(), &config, family).unwrap();
        let same = file.replace("2026-11-26T170000Z", "2026-11-27T080000Z");
        s.host.write(Path::new(&same), format!("*filter\n{}COMMIT\n", as_saved(&live)).as_bytes(), 0o600).unwrap();
    }
    let (code, out) = s.moi(&["firewall", "restore", "2026-11-27T080000Z"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "nothing changed: the rules in force are those of the saving 2026-11-27T080000Z already\n")
    );
    assert!(!s.firewall_commands().iter().any(|c| c.contains("2026-11-27T080000Z")), "nothing was restored");
    // another policy is another set of rules, however alike the rest
    let live = as_saved(&cestmoi::firewall::live(s.host.as_ref(), &config, Family::V4).unwrap());
    let (was, other) = if live.contains(":INPUT DROP") { ("DROP", "ACCEPT") } else { ("ACCEPT", "DROP") };
    assert!(live.contains(&format!(":INPUT {was}")), "{live}");
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    assert!(cestmoi::firewall::in_force(s.host.as_ref(), &config, &state, "2026-11-27T080000Z"));
    let changed = live.replace(&format!(":INPUT {was}"), &format!(":INPUT {other}"));
    let file = SAVED_V4.replace("2026-11-26T170000Z", "2026-11-27T080000Z");
    s.host.write(Path::new(&file), format!("*filter\n{changed}COMMIT\n").as_bytes(), 0o600).unwrap();
    assert!(!cestmoi::firewall::in_force(s.host.as_ref(), &config, &state, "2026-11-27T080000Z"));
    let (code, err) = s.moi(&["firewall", "restore", "2020-01-01T000000Z"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("there is no saving 2020-01-01T000000Z of the firewall rules"), "{err}");

    // under sudo: no SSH variable, but sshd started the shell sudo started moi from
    let t = server("firewall-cc-sudo");
    t.host.symlink(Path::new("4242"), Path::new("/proc/self")).unwrap();
    t.host.create_dir_all(Path::new("/proc/4242"), 0o755).unwrap();
    t.host.write(Path::new("/proc/4242/stat"), b"4242 (moi) S 4241 4242 4100 34816 0\n", 0o444).unwrap();
    t.host.create_dir_all(Path::new("/proc/4241"), 0o755).unwrap();
    t.host.write(Path::new("/proc/4241/stat"), b"4241 (sudo) S 4100 4241 4100 34816 0\n", 0o444).unwrap();
    t.host.create_dir_all(Path::new("/proc/4100"), 0o755).unwrap();
    t.host.write(Path::new("/proc/4100/stat"), b"4100 (bash) S 4099 4100 4100 34816 0\n", 0o444).unwrap();
    t.host.create_dir_all(Path::new("/proc/4099"), 0o755).unwrap();
    t.host.write(Path::new("/proc/4099/stat"), b"4099 (sshd-session) S 900 4099 4099 0 0\n", 0o444).unwrap();
    assert!(firewall::over_ssh(t.host.as_ref()));
    rollback_timer(&t, 0);
    t.fixture.answer("yes");
    let (code, out) = t.moi(&["firewall", "apply"]);
    assert_eq!(code, 0, "{out}");
    assert!(t.firewall_commands().iter().any(|c| c.starts_with("systemd-run")), "the way back was arranged");
    // and at the console, nothing says SSH
    let c = server("firewall-cc-console");
    c.host.symlink(Path::new("77"), Path::new("/proc/self")).unwrap();
    c.host.create_dir_all(Path::new("/proc/77"), 0o755).unwrap();
    c.host.write(Path::new("/proc/77/stat"), b"77 (moi) S 70 77 70 0 0\n", 0o444).unwrap();
    c.host.create_dir_all(Path::new("/proc/70"), 0o755).unwrap();
    c.host.write(Path::new("/proc/70/stat"), b"70 (login) S 1 70 70 0 0\n", 0o444).unwrap();
    assert!(!firewall::over_ssh(c.host.as_ref()));
}

#[test]
fn unconfirmed_rules_are_rolled_back() {
    for (test, answer) in [("firewall-ssh-silence", None), ("firewall-ssh-no", Some("no"))] {
        let s = server(test);
        s.fixture.set_env("SSH_TTY", "/dev/pts/0");
        rollback_timer(&s, 0);
        if let Some(answer) = answer {
            s.fixture.answer(answer);
        }
        let before = s.host.now();
        let (code, err) = s.moi(&["firewall", "apply"]);
        assert_eq!(code, 2, "{err}");
        assert!(
            err.starts_with("not confirmed within 60 seconds: the firewall rules there were before are back in place"),
            "{err}"
        );
        let commands = s.firewall_commands();
        let tail: Vec<&str> = commands.iter().rev().take(3).rev().map(String::as_str).collect();
        assert_eq!(
            tail,
            [
                format!("iptables-restore {SAVED_V4}").as_str(),
                format!("ip6tables-restore {SAVED_V6}").as_str(),
                "systemctl stop moi-firewall-rollback.timer"
            ]
        );
        if answer.is_none() {
            // asked also where stdin is no terminal (a session over SSH may be piped), and the full
            // minute is waited for: the rules must stay in force while somebody may still answer
            assert_eq!(
                s.host.now().duration_since(before).unwrap(),
                Duration::from_secs(60),
                "it waited the full minute for an answer"
            );
            assert_eq!(s.fixture.asked().len(), 1);
        }
    }
}

#[test]
fn without_a_way_back_nothing_is_applied_over_ssh() {
    let s = server("firewall-ssh-no-timer");
    s.fixture.set_env("SSH_CONNECTION", "203.0.113.5 50000 192.0.2.10 22");
    rollback_timer(&s, 1);
    let (code, err) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("nothing was applied: over SSH moi applies rules only with a way back, and systemd-run could not schedule the automatic rollback"),
        "{err}"
    );
    assert!(s.restored("iptables").is_empty() && s.restored("ip6tables").is_empty());
    assert!(s.fixture.asked().is_empty());
}

#[test]
fn a_family_that_fails_takes_the_other_back_with_it() {
    let s = server("firewall-apply-fails");
    s.fixture.add_command("ip6tables-restore --noflush", 2, "");
    s.fixture.add_command(&format!("iptables-restore {SAVED_V4}"), 0, "");
    s.fixture.add_command(&format!("ip6tables-restore {SAVED_V6}"), 0, "");
    let (code, err) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("ip6tables-restore refused the rules in /etc/moi/firewall/rules6.txt (nothing was changed)"),
        "{err}"
    );
    let commands = s.firewall_commands();
    assert!(
        commands.contains(&format!("iptables-restore {SAVED_V4}")),
        "IPv4 was applied alone: put back. {commands:?}"
    );
}

#[test]
fn a_firewall_moi_does_not_manage_is_left_alone() {
    let s = server("firewall-unmanaged");
    s.edit("/etc/moi/moi.toml", |t| t.replace("manage = true", "manage = false"));
    assert_eq!(
        s.moi(&["firewall", "status"]),
        (
            0,
            "no firewall is in charge of this server: firewalld and ufw do not run, and moi does not manage one (firewall.manage is off)\n"
                .to_string()
        )
    );
    let (code, err) = s.moi(&["firewall", "apply"]);
    assert_eq!(
        (code, err.as_str()),
        (
            2,
            "moi's own firewall is switched off (firewall.manage = false), and nothing was changed: `moi firewall apply` at a terminal asks whether to switch it on"
        )
    );
    assert_eq!(s.firewall_commands(), Vec::<String>::new());
    assert!(!s.daemon().jobs().iter().any(|j| j.name == "firewall"));
}

/// Nobody edits moi.toml: with no firewall in charge, `apply` asks whether moi's own is; a no changes
/// nothing, and a yes switches it on, as a change with its undo, and applies.
#[test]
fn with_no_firewall_in_charge_apply_asks_whether_mois_own_is_and_a_yes_applies() {
    let s = server("firewall-switch");
    s.edit("/etc/moi/moi.toml", |t| t.replace("manage = true", "manage = false"));
    s.fixture.answer("n");
    let (code, err) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 2, "{err}");
    assert!(s.read("/etc/moi/moi.toml").contains("manage = false"));
    assert_eq!(s.firewall_commands(), Vec::<String>::new());
    s.fixture.answer("y");
    let (code, out) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    assert!(
        asked.iter().all(|q| q.starts_with("\nmoi's own firewall, switched off\n")
            && q.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("over SSH an apply is rolled back unless you confirm it")),
        "{asked:?}"
    );
    assert!(s.read("/etc/moi/moi.toml").contains("manage = true"));
    assert!(s.firewall_commands().iter().any(|c| c.starts_with("iptables-restore")), "{:?}", s.firewall_commands());
    let (_, log) = s.moi(&["log", "firewall.manage"]);
    assert!(log.contains("firewall.manage in /etc/moi/moi.toml") && log.contains("`moi undo "), "{log}");
}

// ------------------------------------------------------------------ boot

fn boot_outcome(daemon: &mut Daemon) -> Option<(String, String)> {
    daemon.tick().unwrap().into_iter().find(|(name, _)| name == "boot").map(|(_, o)| (o.status, o.message))
}

#[test]
fn the_first_start_after_a_boot_applies_the_firewall_and_starts_missing_stacks() {
    let s = server("boot-first");
    let mut daemon = s.daemon();
    let (status, message) = boot_outcome(&mut daemon).expect("this is the first start since the machine booted");
    assert_eq!(
        (status.as_str(), message.as_str()),
        ("ok", "firewall: 6 rules in INPUT; firewall: 8 rules in INPUT, DOCKER-USER; 1 stacks started")
    );
    // INPUT at once (before waiting for anything), everything once Docker is there
    let v4 = s.restored("iptables");
    assert_eq!(v4.len(), 2);
    assert!(v4[0].starts_with("*filter\n-F INPUT\n") && !v4[0].contains("DOCKER-USER"), "{}", v4[0]);
    assert_eq!(v4[1], V4_INPUT);
    // only the stack that is not up is started; running ones are left alone
    let composed: Vec<String> =
        s.fixture.commands_run().into_iter().filter(|c| c.starts_with("docker compose")).collect();
    assert_eq!(composed, ["docker compose --project-directory /opt/services/old-wiki up -d"]);

    // the service restarts later the same day: not a boot
    assert_eq!(boot_outcome(&mut s.daemon()), None);
    assert_eq!(s.restored("iptables").len(), 2);
    // the machine reboots
    s.host
        .write(Path::new("/proc/sys/kernel/random/boot_id"), b"11111111-2222-3333-4444-555555555555\n", 0o644)
        .unwrap();
    // … with the chains as moi applied them: put in force again, and no change is recorded, because
    // nothing changed
    let recorded = || s.moi(&["log", "the firewall chains"]).1.matches("the firewall chains").count();
    let before = recorded();
    assert!(before > 0, "the first apply after the boot is a change");
    s.fixture.advance(std::time::Duration::from_secs(3600));
    assert!(boot_outcome(&mut s.daemon()).is_some());
    assert_eq!(recorded(), before, "{}", s.moi(&["log", "the firewall chains"]).1);
}

/// A stack on the boot list that the user stopped stays stopped after a boot: the daemon records which
/// stacks run (after a snapshot, and daily), and a boot brings up only those that ran before it.
#[test]
fn a_stack_the_owner_stopped_stays_stopped_after_a_boot() {
    let s = server("boot-owner-stopped");
    let config = s.config();
    let mut daemon = s.daemon();
    let db =
        cestmoi::state::StateDir::new(std::path::PathBuf::from(&config.state.dir)).open_db(s.host.as_ref()).unwrap();
    // old-wiki is not running when the daemon looks: the user stopped it
    cestmoi::boot::record(&s.host, &config, &db);
    assert_eq!(cestmoi::boot::stopped_before(&db).unwrap().0, ["/opt/services/old-wiki"]);
    let (status, message) = boot_outcome(&mut daemon).expect("the first start since the machine booted");
    assert_eq!(status, "ok");
    assert!(
        message.ends_with("0 stacks started; left stopped, as they were before the boot: /opt/services/old-wiki"),
        "{message}"
    );
    assert!(!s.fixture.commands_run().iter().any(|c| c.starts_with("docker compose")), "nothing is brought up");

    // `moi status` says so; `moi boot` lists it; taking it off is a change, with its undo
    let (_, listed) = s.moi(&["boot"]);
    assert!(
        listed
            .lines()
            .any(|l| l.starts_with("/opt/services/old-wiki ")
                && l.ends_with(" stopped by you: left stopped after a boot")),
        "{listed}"
    );
    // the command under the list names a directory of the list, never "<dir>"
    let first = listed.lines().next().unwrap().split_whitespace().next().unwrap().to_string();
    assert!(listed.contains(&format!("`moi boot remove {first}` takes that one off")), "{listed}");
    let (code, out) = s.moi(&["boot", "remove", "/opt/services/old-wiki"]);
    assert_eq!(code, 0, "{out}");
    // it is under `/opt/services/**`: moi leaves it, by `boot.leave`
    assert_eq!(s.config().boot.leave, ["/opt/services/old-wiki"]);
    let (code, out) = s.moi(&["log", "-n", "1"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("what moi brings up at boot: /opt/services/old-wiki"), "{out}");
    assert!(out.contains("`moi boot add /opt/services/old-wiki`"), "{out}");
    let (code, out) = s.moi(&["boot", "add", "/opt/services/old-wiki"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.config().boot.leave.is_empty());
}

/// `moi boot remove` changes only what moi brings up at boot. Then it asks about each of the two other
/// things, stopping the stack and setting its restart policy to `no`, and says what Docker still does
/// after a no.
#[test]
fn boot_remove_changes_the_boot_list_and_asks_before_stopping_or_changing_the_policy() {
    let s = server("boot-remove-asks");
    let posts = |s: &Server| -> Vec<String> {
        s.fixture.docker_requests().into_iter().filter(|r| r.starts_with("POST")).collect()
    };
    // no to both: the list only
    s.fixture.answer("n");
    s.fixture.answer("n");
    let (code, out) = s.moi(&["boot", "remove", "/opt/services/dozzle"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    assert_eq!(asked.len(), 2, "{asked:#?}");
    assert!(
        asked[0].contains("dozzle (unless-stopped)")
            && asked[0].ends_with("so that Docker does not start it at boot either? [y/N] "),
        "{}",
        asked[0]
    );
    assert!(asked[1].ends_with("Stop it now too? [y/N] "), "{}", asked[1]);
    assert!(posts(&s).is_empty(), "nothing was stopped or changed in Docker: {:?}", posts(&s));
    let (_, log) = s.moi(&["log", "-n", "1"]);
    assert!(log.contains("Docker still starts dozzle at boot (its restart policy)"), "{log}");
    s.moi(&["boot", "add", "/opt/services/dozzle"]);
    // yes to both
    s.fixture.answer("y");
    s.fixture.answer("y");
    let (code, out) = s.moi(&["boot", "remove", "/opt/services/dozzle"]);
    assert_eq!(code, 0, "{out}");
    let posts = posts(&s);
    assert!(posts.iter().any(|p| p.starts_with("POST /containers/dozzle/update")), "{posts:?}");
    assert!(posts.iter().any(|p| p.starts_with("POST /containers/dozzle/stop")), "{posts:?}");
}

/// A stack the user starts after the boot is the user's start, not one that came back with the boot: `moi
/// verify` does not name it, and `moi log` has the start as a change.
#[test]
fn a_stack_started_after_the_boot_is_the_owners_start_and_a_change() {
    let s = server("boot-owner-started");
    let config = s.config();
    let mut daemon = s.daemon();
    let db =
        cestmoi::state::StateDir::new(std::path::PathBuf::from(&config.state.dir)).open_db(s.host.as_ref()).unwrap();
    cestmoi::boot::record(&s.host, &config, &db);
    boot_outcome(&mut daemon).expect("the first start since the machine booted");
    assert!(cestmoi::boot::came_back(&s.host, &db).is_empty());
    // minutes later, the user starts it
    let mut list: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    list.as_array_mut().unwrap().push(serde_json::json!({
        "Id": "FAKEoldwiki", "Names": ["/old-wiki"], "State": "running",
        "Labels": { "com.docker.compose.project.working_dir": "/opt/services/old-wiki" },
    }));
    s.fixture.set_docker("/containers/json", &list.to_string());
    assert!(cestmoi::boot::came_back(&s.host, &db).is_empty(), "not the boot's");
    s.host.changes().take();
    cestmoi::boot::started_outside(&s.host, &config, &db);
    let changes = s.host.changes().take();
    let started = changes.iter().find(|c| c.what == "the stack /opt/services/old-wiki").expect("the change");
    assert_eq!(
        (started.before.as_deref(), started.why.as_str()),
        (Some("stopped"), "started outside moi: by you, or by a program of yours")
    );
    assert_eq!(
        started.undo.as_deref(),
        Some("`moi boot remove /opt/services/old-wiki` keeps it stopped after a boot, and asks whether to stop it now")
    );
    // said once: the record follows what runs
    cestmoi::boot::record(&s.host, &config, &db);
    cestmoi::boot::started_outside(&s.host, &config, &db);
    assert!(s.host.changes().take().is_empty());
}

/// A DDNS stack the user had retired, which came back, fights moi over the records it keeps. moi says so
/// in `moi status`, and asks once whether to stop it and take it off the boot list; the restart policy is
/// set to `no` so that Docker does not bring it back either, and `moi boot add` puts everything back.
#[test]
fn a_ddns_stack_that_keeps_moi_s_records_is_asked_about_and_stopped_for_good() {
    use cestmoi::cloudflare::pieces::{Pieces, Route};
    let s = server("boot-ddns-in-the-way");
    let config = s.config();
    let state = cestmoi::state::StateDir::new(std::path::PathBuf::from(&config.state.dir));
    state.ensure(s.host.as_ref()).unwrap();
    let db = state.open_db(s.host.as_ref()).unwrap();
    // moi keeps home.example.com, which the container ddns keeps too (DOMAINS=home.example.com)
    Pieces {
        routes: vec![Route {
            hostname: "home.example.com".into(),
            record: Some("FAKErecord".into()),
            ..Route::default()
        }],
        ..Pieces::default()
    }
    .save(&db);
    // it was stopped before the boot and runs after it, started by the boot (the machine came up 30 s
    // before it): `moi verify` names it
    let ddns = cestmoi::docker::Docker::new(s.host.clone())
        .containers_inspect()
        .unwrap()
        .into_iter()
        .find(|c| c["Config"]["Labels"]["com.docker.compose.project.working_dir"] == "/opt/services/ddns")
        .expect("the ddns container");
    let started = cestmoi::host::parse_rfc3339(ddns["State"]["StartedAt"].as_str().unwrap()).unwrap();
    let up = cestmoi::host::unix_seconds(s.host.now()) - cestmoi::host::unix_seconds(started) + 30;
    s.host.write(std::path::Path::new("/proc/uptime"), format!("{up}.00 1.00\n").as_bytes(), 0o644).unwrap();
    db.set_setting("boot.stacks", r#"{"at":1,"running":[],"stopped":["/opt/services/ddns"]}"#);
    cestmoi::boot::keep_before(&db);
    assert_eq!(cestmoi::boot::came_back(&s.host, &db), ["/opt/services/ddns"]);
    let (_, status) = s.moi(&["status"]);
    assert!(
        status.contains("dns: ddns keeps home.example.com too, which moi keeps; `moi doctor` asks whether to stop it"),
        "{status}"
    );

    s.fixture.answer("y");
    let mut out = Vec::new();
    let paths = Paths::new("/etc/moi/moi.toml".into(), None);
    cestmoi::cloudflare::rivals::ask_in_the_way(&s.host, &config, &paths, &db, &mut out);
    let asked = s.fixture.asked().join("\n");
    assert!(
        asked.contains("It updates the records moi keeps: stop it and take it out of what moi brings up at boot?"),
        "{asked}"
    );
    assert!(asked.contains("`moi boot add /opt/services/ddns`"), "{asked}");
    assert_eq!(s.config().boot.leave, ["/opt/services/ddns"]);
    let requests = s.fixture.docker_requests();
    assert!(requests.iter().any(|r| r == "POST /containers/ddns/update"), "{requests:?}");
    assert!(requests.iter().any(|r| r == "POST /containers/ddns/stop"), "{requests:?}");
    let sent = s.fixture.docker_sent();
    let update = sent.iter().find(|(r, _)| r.contains("/containers/ddns/update")).expect("the policy was changed");
    assert_eq!(serde_json::from_slice::<serde_json::Value>(&update.1).unwrap()["RestartPolicy"]["Name"], "no");

    // the undo puts the policy back and brings it up
    s.fixture.add_command("docker compose --project-directory /opt/services/ddns up -d", 0, "");
    let (code, out) = s.moi(&["boot", "add", "/opt/services/ddns"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.config().boot.leave.is_empty());
    let sent = s.fixture.docker_sent();
    let back = sent.iter().rfind(|(r, _)| r.contains("/containers/ddns/update")).unwrap();
    assert_eq!(
        serde_json::from_slice::<serde_json::Value>(&back.1).unwrap()["RestartPolicy"]["Name"],
        "unless-stopped"
    );
}

#[test]
fn stacks_are_not_started_while_their_data_is_missing() {
    // the USB drive did not come up
    let case = common::scratch("boot-no-mount-case");
    let mountinfo = std::fs::read_to_string(common::fixture_dir("atlas").join("root/proc/self/mountinfo")).unwrap();
    std::fs::create_dir_all(case.join("root/proc/self")).unwrap();
    std::fs::write(
        case.join("root/proc/self/mountinfo"),
        mountinfo.lines().filter(|l| !l.contains(" /mnt/storage ")).map(|l| format!("{l}\n")).collect::<String>(),
    )
    .unwrap();
    let overlay = common::scratch("boot-no-mount");
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_case(&case)
            .unwrap()
            .with_overlay(&overlay)
            .unwrap(),
    );
    let s = Server { host: fixture.clone(), fixture };
    s.fixture.set_env("JOURNAL_STREAM", "8:1");
    let mut daemon = s.daemon();
    let ran = daemon.tick().unwrap();
    let boot = &ran.iter().find(|(name, _)| name == "boot").unwrap().1;
    assert_eq!(boot.status, "failed");
    assert_eq!(
        boot.message,
        "firewall: 6 rules in INPUT; firewall: 8 rules in INPUT, DOCKER-USER; /mnt/storage is not mounted after 5 minutes; stacks not started: their data is not mounted"
    );
    assert!(
        !s.fixture.commands_run().iter().any(|c| c.starts_with("docker compose")),
        "a stack must not create its data on the wrong disk"
    );
    let warned: Vec<String> =
        s.fixture.journal_entries().iter().map(|e| e[0].1.clone()).filter(|m| m.starts_with("boot: ")).collect();
    assert_eq!(
        warned,
        ["boot: /mnt/storage is not mounted after 5 minutes", "boot: stacks not started: their data is not mounted"]
    );
    // this boot is dealt with: a restart of the service does not wait five minutes again
    assert_eq!(boot_outcome(&mut s.daemon()), None);
}

#[test]
fn the_managed_chains_are_put_back_when_docker_restarts() {
    let s = server("boot-docker-back");
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    let before = s.restored("iptables").len();
    assert!(!daemon.tick().unwrap().iter().any(|(name, _)| name == "firewall"), "not without a reason");
    daemon.docker_back();
    let ran = daemon.tick().unwrap();
    let firewall = &ran.iter().find(|(name, _)| name == "firewall").expect("Docker restarted: its chains may be new").1;
    assert_eq!(
        (firewall.status.as_str(), firewall.message.as_str()),
        ("ok", "firewall: 8 rules in INPUT, DOCKER-USER")
    );
    assert_eq!(s.restored("iptables").len(), before + 1);
    assert_eq!(s.restored("iptables").last().unwrap(), V4_INPUT);
}

#[test]
fn compose_directories_are_found_in_order() {
    let s = server("boot-compose-dirs");
    let dirs = |entry: &str| cestmoi::daemon::compose_dirs(s.host.as_ref(), entry);
    // `/**`: every directory below that has a compose file, sorted
    let found = dirs("/opt/services/**");
    assert!(
        found.contains(&"/opt/services/monitoring/uptime-kuma".to_string())
            && found.contains(&"/opt/services/old-wiki".to_string()),
        "{found:?}"
    );
    let mut sorted = found.clone();
    sorted.sort();
    assert_eq!(found, sorted);
    assert!(!found.contains(&"/opt/services/monitoring".to_string()), "a directory of stacks is not a stack");
    // a plain entry is that directory, if it is a stack
    assert_eq!(dirs("/opt/yams"), ["/opt/yams"]);
    assert_eq!(dirs("/opt/scripts"), Vec::<String>::new());
    assert_eq!(dirs("/nowhere/**"), Vec::<String>::new());
}

// ------------------------------------------------------------------ against real iptables (CI)

/// Run a shell script as root in a fresh network namespace: real netfilter, and nothing of the
/// machine's own firewall in reach.
fn in_new_netns(script: &str) -> (bool, String) {
    let out = std::process::Command::new("sudo")
        .args(["unshare", "--net", "sh", "-euc", script])
        .output()
        .expect("sudo unshare");
    (out.status.success(), format!("{}{}", String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr)))
}

/// What moi generates is given to the real `iptables-restore --noflush`, next to chains and tables that
/// are not moi's — the claim "exactly the owned chains, in one transaction" checked where it counts.
#[test]
#[ignore = "needs MOI_IT services (root and iptables: runs in a throwaway network namespace)"]
fn real_iptables_replaces_only_the_owned_chains_and_all_or_nothing() {
    let s = server("firewall-real");
    let config = s.config();
    let rules = firewall::rules(s.host.as_ref(), &config, Family::V4).unwrap();
    let input = firewall::restore_input(&config.firewall.chains, &rules);
    let dir = common::scratch("firewall-real-files");
    std::fs::write(dir.join("moi.rules"), &input).unwrap();
    // a rule the kernel refuses, after good ones
    std::fs::write(
        dir.join("bad.rules"),
        input.replace("COMMIT\n", "-A INPUT -p tcp --dport notaport -j ACCEPT\nCOMMIT\n"),
    )
    .unwrap();
    // only INPUT, as at boot before Docker exists
    std::fs::write(dir.join("boot.rules"), firewall::restore_input(&["INPUT".to_string()], &rules)).unwrap();
    let d = dir.display();

    // a machine with Docker-like chains, a stale rule set in the owned chains, another table, a policy
    let setup = "iptables -N DOCKER; iptables -N DOCKER-USER; iptables -N f2b-sshd
        iptables -A FORWARD -j DOCKER-USER; iptables -A FORWARD -j DOCKER
        iptables -A DOCKER -p tcp --dport 8080 -j ACCEPT
        iptables -A DOCKER-USER -s 10.9.9.9 -j DROP
        iptables -A f2b-sshd -s 198.51.100.7 -j REJECT
        iptables -A INPUT -p tcp --dport 9999 -j ACCEPT; iptables -A INPUT -j f2b-sshd
        iptables -P FORWARD DROP
        iptables -t nat -A POSTROUTING -s 172.17.0.0/16 -j MASQUERADE";
    let (ok, out) = in_new_netns(&format!(
        "{setup}\niptables-restore --noflush < {d}/moi.rules\necho ---filter; iptables -S\necho ---nat; iptables -t nat -S"
    ));
    assert!(ok, "{out}");
    let (filter, nat) = out.split_once("---nat\n").unwrap();
    let lines: Vec<&str> = filter.lines().collect();
    // the owned chains hold exactly the rules from the file, in order
    let chain =
        |name: &str| -> Vec<&str> { lines.iter().copied().filter(|l| l.starts_with(&format!("-A {name} "))).collect() };
    assert_eq!(chain("INPUT").len(), 4, "{filter}");
    assert_eq!(chain("INPUT")[0], "-A INPUT -i lo -j ACCEPT");
    assert_eq!(*chain("INPUT").last().unwrap(), "-A INPUT -j DROP");
    assert!(
        !filter.contains("9999") && !filter.contains("-A INPUT -j f2b-sshd"),
        "stale INPUT rules are gone: {filter}"
    );
    assert_eq!(
        chain("DOCKER-USER"),
        ["-A DOCKER-USER -m comment --comment \"Intra-network container traffic\" -j RETURN", "-A DOCKER-USER -j DROP"]
    );
    // everything else is exactly as it was
    assert_eq!(chain("DOCKER"), ["-A DOCKER -p tcp -m tcp --dport 8080 -j ACCEPT"]);
    assert_eq!(chain("f2b-sshd"), ["-A f2b-sshd -s 198.51.100.7/32 -j REJECT --reject-with icmp-port-unreachable"]);
    assert_eq!(chain("FORWARD"), ["-A FORWARD -j DOCKER-USER", "-A FORWARD -j DOCKER"]);
    assert!(
        lines.contains(&"-P FORWARD DROP") && lines.contains(&"-P INPUT ACCEPT"),
        "policies nobody named are untouched: {filter}"
    );
    assert!(nat.contains("-A POSTROUTING -s 172.17.0.0/16 -j MASQUERADE"), "{nat}");

    // one bad rule: the transaction fails and not a single rule changed
    let (ok, out) = in_new_netns(&format!(
        "{setup}\niptables -S > /tmp/moi-before.$$\nif iptables-restore --noflush < {d}/bad.rules; then echo APPLIED; fi\niptables -S > /tmp/moi-after.$$\ncmp /tmp/moi-before.$$ /tmp/moi-after.$$ && echo UNCHANGED\nrm -f /tmp/moi-before.$$ /tmp/moi-after.$$"
    ));
    assert!(ok && out.contains("UNCHANGED") && !out.contains("APPLIED"), "{out}");

    // INPUT alone, on a machine where DOCKER-USER does not exist yet: it is neither created nor needed
    let (ok, out) = in_new_netns(&format!(
        "iptables -A INPUT -p tcp --dport 9999 -j ACCEPT\niptables-restore --noflush < {d}/boot.rules\niptables -S"
    ));
    assert!(ok, "{out}");
    assert!(out.contains("-A INPUT -j DROP") && !out.contains("9999") && !out.contains("DOCKER-USER"), "{out}");
    // and the full set on that machine creates the missing chain
    let (ok, out) = in_new_netns(&format!("iptables-restore --noflush < {d}/moi.rules\niptables -S DOCKER-USER"));
    assert!(ok && out.contains("-N DOCKER-USER") && out.contains("-A DOCKER-USER -j DROP"), "{out}");
}

#[test]
fn another_tools_jump_in_an_owned_chain_survives_an_apply() {
    // fail2ban put its jump into INPUT; it adds it again only when it restarts
    let s = server("firewall-f2b");
    let jump = "-A INPUT -p tcp -m multiport --dports 22 -j f2b-sshd";
    s.fixture.add_command("iptables -S INPUT", 0, &format!("-P INPUT DROP\n{jump}\n-A INPUT -i lo -j ACCEPT\n"));
    let (code, out) = s.moi(&["firewall", "apply"]);
    assert_eq!(code, 0, "{out}");
    let input = &s.restored("iptables")[0];
    // first, as fail2ban inserts it, then moi's rules as the file has them
    assert!(
        input.starts_with(&format!("*filter\n:DOCKER-USER - [0:0]\n-F INPUT\n{jump}\n-A INPUT -i lo -j ACCEPT\n")),
        "{input}"
    );
    assert_eq!(input.matches("f2b-sshd").count(), 1);
}

#[test]
fn a_container_docker_could_not_start_at_boot_is_started_again() {
    // Docker leaves a container whose start failed at boot exited for good, restart policy or not
    // (on atlas: Traefik, before Swarm had made its network)
    let s = server("boot-gave-up");
    let list: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    let id = list.as_array().unwrap().iter().find(|c| c["Names"][0] == "/dokploy-traefik").unwrap()["Id"]
        .as_str()
        .unwrap()
        .to_string();
    let file = common::fixture_dir("atlas").join(format!("docker/containers/{id}/json.json"));
    let mut traefik: serde_json::Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    traefik["State"]["Status"] = "exited".into();
    traefik["State"]["Running"] = false.into();
    traefik["State"]["ExitCode"] = 128.into();
    traefik["State"]["Error"] = "failed to set up container networking: network dokploy-network not found".into();
    traefik["HostConfig"]["RestartPolicy"]["Name"] = "always".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &traefik.to_string());
    let (status, message) = boot_outcome(&mut s.daemon()).unwrap();
    assert_eq!(status, "ok", "{message}");
    assert!(message.ends_with("; started what Docker gave up on at boot: dokploy-traefik"), "{message}");
    assert!(
        s.fixture.docker_requests().contains(&"POST /containers/dokploy-traefik/start".to_string()),
        "{:?}",
        s.fixture.docker_requests()
    );
}

/// moi's own firewall without INPUT among its chains, as a server set up so would be: the rules files
/// hold none of INPUT's rules.
fn without_input(s: &Server) {
    s.edit("/etc/moi/moi.toml", |t| t.replace("chains = [\"INPUT\", \"DOCKER-USER\"]", "chains = [\"DOCKER-USER\"]"));
    for file in ["/etc/moi/firewall/rules4.txt", "/etc/moi/firewall/rules6.txt"] {
        s.edit(file, |t| t.lines().filter(|l| !l.starts_with("-A INPUT")).map(|l| format!("{l}\n")).collect());
    }
}

/// Nobody adds INPUT to firewall.chains by hand. `moi firewall open` at a terminal asks, naming the rules
/// INPUT has; a yes takes them into the rules files as they are, adds INPUT to firewall.chains and
/// applies over SSH with the rollback timer first, as a change whose undo is one moi command, which puts
/// both files and firewall.chains back.
#[test]
fn a_port_without_input_asks_and_a_yes_takes_the_chain_with_its_rules_and_the_way_back() {
    let s = server("firewall-input-yes");
    without_input(&s);
    let (rules4, rules6) = (s.read("/etc/moi/firewall/rules4.txt"), s.read("/etc/moi/firewall/rules6.txt"));
    s.fixture.set_env("SSH_CONNECTION", "203.0.113.5 50000 192.0.2.10 22");
    rollback_timer(&s, 0);
    // INPUT taken (and confirmed over SSH), then the port let in (and confirmed again)
    for answer in ["y", "yes", "yes"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&["firewall", "open", "8080"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    assert!(
        asked[0].starts_with("\nThe INPUT chain, for port 8080\n")
            && flat(&asked[0]).contains("The rules this server has in INPUT now, which it needs there: IPv4: -P INPUT ACCEPT; -A INPUT -i lo -j ACCEPT;")
            && flat(&asked[0]).contains("-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT")
            && flat(&asked[0]).contains("IPv6: -P INPUT ACCEPT; -A INPUT -i lo -j ACCEPT; -A INPUT -j DROP")
            && flat(&asked[0]).contains("over SSH a timer that puts them back unless you say you can still reach the server")
            && asked[0].ends_with("Let moi's firewall own INPUT, with these rules? [y/N] "),
        "{asked:?}"
    );
    assert!(asked[1].contains("Can you still reach the server, and keep the rules?"), "{asked:?}");
    // the way back was armed before any rule changed
    let commands = s.firewall_commands();
    let at = |needle: &str| {
        commands.iter().position(|c| c.starts_with(needle)).unwrap_or_else(|| panic!("{needle}: {commands:?}"))
    };
    assert!(at("systemd-run") < at("iptables-restore --noflush"), "{commands:?}");
    assert_eq!(s.config().firewall.chains, ["DOCKER-USER", "INPUT"]);
    let now = s.read("/etc/moi/firewall/rules4.txt");
    assert!(
        now.contains("-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n")
            && now.contains("--dport 8080 -m comment --comment \"moi: owner\" -j ACCEPT")
            && now.contains("-A DOCKER-USER -j DROP"),
        "{now}"
    );
    // INPUT's rules, as they were, are what was applied: SSH stays let in
    assert!(s.restored("iptables").iter().any(|input| input.contains("-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT")));
    // the change, with its undo of one moi command
    let (_, log) = s.moi(&["log", "INPUT"]);
    let log = flat(&log);
    assert!(log.contains("the INPUT chain, in firewall.chains in /etc/moi/moi.toml"), "{log}");
    let code =
        log.split("`moi undo ").nth(1).and_then(|rest| rest.get(..8)).unwrap_or_else(|| panic!("{log}")).to_string();
    let (status, out) = s.moi(&["undo", &code, "--yes"]);
    assert_eq!(status, 0, "{out}");
    assert_eq!(s.config().firewall.chains, ["DOCKER-USER"]);
    assert_eq!((s.read("/etc/moi/firewall/rules4.txt"), s.read("/etc/moi/firewall/rules6.txt")), (rules4, rules6));
}

#[test]
fn not_confirmed_over_ssh_input_is_not_taken_and_everything_is_as_it_was() {
    let s = server("firewall-input-unconfirmed");
    without_input(&s);
    let (config, rules4) = (s.read("/etc/moi/moi.toml"), s.read("/etc/moi/firewall/rules4.txt"));
    s.fixture.set_env("SSH_CONNECTION", "203.0.113.5 50000 192.0.2.10 22");
    rollback_timer(&s, 0);
    s.fixture.answer("y");
    s.fixture.answer("no");
    let (code, err) = s.moi(&["firewall", "open", "8080"]);
    assert_eq!(code, 2, "{err}");
    assert!(err.contains("the firewall rules there were before are back in place"), "{err}");
    assert!(err.contains("moi's firewall does not own INPUT, as before"), "{err}");
    assert!(
        s.firewall_commands().contains(&format!("iptables-restore {SAVED_V4}")),
        "the rules in force were put back"
    );
    assert_eq!((s.read("/etc/moi/moi.toml"), s.read("/etc/moi/firewall/rules4.txt")), (config, rules4));
}

#[test]
fn without_a_terminal_a_port_without_input_names_doctor_and_changes_nothing() {
    let s = server("firewall-input-no-terminal");
    without_input(&s);
    let config = s.read("/etc/moi/moi.toml");
    let (code, err) = s.moi(&["firewall", "open", "8080"]);
    assert_eq!(code, 2);
    assert_eq!(
        err,
        "for port 8080, moi's firewall needs the INPUT chain, where a port to this server is let in, and it does not own it: nothing was changed. `moi doctor --fix` at a terminal shows the rules INPUT has and asks whether moi's firewall may own it, then `moi firewall open 8080` again"
    );
    assert!(!err.contains("moi.toml"));
    assert_eq!(s.read("/etc/moi/moi.toml"), config);
    // doctor says so; with --fix at a terminal it asks, and a no changes nothing
    let (_, out) = s.moi(&["doctor"]);
    assert!(flat(&out).contains("firewall: nothing is let in for "), "{out}");
    // (atlas's uptime.home, answered by a file of another's, is asked first: no; then what its
    // Watchtower updates: no; then its leftovers: Enter keeps each)
    s.fixture.answer("n");
    s.fixture.answer("n");
    let (_, clean) = s.moi(&["clean", "--json"]);
    let clean: serde_json::Value = serde_json::from_str(&clean).unwrap();
    for _ in clean["leftovers"]["items"].as_array().unwrap().iter().filter(|i| i["goes"] == "asked") {
        s.fixture.answer("");
    }
    s.fixture.answer("n");
    let (_, out) = s.moi(&["doctor", "--fix"]);
    assert!(s.fixture.asked().iter().any(|q| q.contains("Let moi's firewall own INPUT, with these rules?")), "{out}");
    assert_eq!(s.read("/etc/moi/moi.toml"), config);
}

/// A stack that was stopped before the boot and runs now came back with the boot only when Docker started
/// it while the boot settled, read from its container's own start time. With no list frozen for the boot
/// (the daemon was stopped during the boot job), a start an hour after the boot is the user's: no "came
/// back", and `moi verify` has nothing to say of it. The same stack started by Docker 20 s after the boot
/// came back.
#[test]
fn came_back_is_read_from_the_containers_start_time_and_never_from_a_missing_list() {
    let s = server("boot-came-back-by-start");
    let config = s.config();
    let state = cestmoi::state::StateDir::new(std::path::PathBuf::from(&config.state.dir));
    state.ensure(s.host.as_ref()).unwrap();
    let db = state.open_db(s.host.as_ref()).unwrap();
    db.set_setting("boot.stacks", r#"{"at":1,"running":[],"stopped":["/opt/services/old-wiki"]}"#);
    cestmoi::boot::keep_before(&db);
    let now = cestmoi::host::unix_seconds(s.host.now());
    let booted = now - cestmoi::clean::files::uptime(s.host.as_ref()).unwrap();
    let started = |at: i64| {
        let mut list: serde_json::Value = serde_json::from_slice(
            &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
        )
        .unwrap();
        let labels = serde_json::json!({ "com.docker.compose.project.working_dir": "/opt/services/old-wiki" });
        list.as_array_mut().unwrap().push(serde_json::json!({
            "Id": "FAKEoldwiki", "Names": ["/old-wiki"], "State": "running", "Labels": labels,
        }));
        s.fixture.set_docker("/containers/json", &list.to_string());
        let started = cestmoi::host::format_rfc3339(std::time::UNIX_EPOCH + std::time::Duration::from_secs(at as u64));
        let inspected = serde_json::json!({
            "Id": "FAKEoldwiki", "Name": "/old-wiki",
            "Config": { "Labels": labels, "Image": "wiki:1" },
            "State": { "Status": "running", "Running": true, "StartedAt": started },
            "HostConfig": { "RestartPolicy": { "Name": "always" } },
        });
        s.fixture.set_docker("/containers/FAKEoldwiki/json", &inspected.to_string());
        s.fixture.set_docker("/containers/old-wiki/json", &inspected.to_string());
    };
    // the user started it an hour after the boot
    started(booted + 3600);
    assert!(cestmoi::boot::came_back(&s.host, &db).is_empty(), "not the boot's");
    let (_, verified) = s.moi(&["verify"]);
    assert!(!verified.contains("came back with the reboot"), "{verified}");
    // Docker started it 20 s after the boot, by its restart policy
    started(booted + 20);
    assert_eq!(cestmoi::boot::came_back(&s.host, &db), ["/opt/services/old-wiki"]);
}
