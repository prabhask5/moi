//! How moi talks (ARCHITECTURE.md § How moi talks): every question through one type, every step the
//! owner takes outside the server in one shape, every change shown, summed up and kept for `moi log`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};

use cestmoi::talk::{self, Change, Place, Question, Steps};

fn sources(dir: &Path, found: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            sources(&path, found);
        } else if path.extension().is_some_and(|e| e == "rs") {
            found.push(path);
        }
    }
}

/// Where a question may be put to the terminal directly: the type itself and the hosts that carry it.
const ALLOWED: [&str; 4] = ["src/talk.rs", "src/host.rs", "src/host/real.rs", "src/host/fixture.rs"];

/// The faults the source in `files` (path, text) has: every call that asks the owner something without
/// a [`Question`], and every helper that asks and takes none.
fn bypasses(files: &[(String, String)]) -> Vec<String> {
    let raw = [".ask(", ".ask_secret(", ".yes_no(", ".removal("];
    let mut faults = Vec::new();
    for (path, text) in files {
        if ALLOWED.contains(&path.as_str()) {
            continue;
        }
        let lines: Vec<&str> = text.lines().collect();
        for (n, line) in lines.iter().enumerate() {
            let code = line.split("//").next().unwrap_or_default();
            for call in raw {
                if code.contains(call) {
                    faults.push(format!("{path}:{}: asks without a talk::Question: {}", n + 1, line.trim()));
                }
            }
            // a helper of its own that asks must take the question as a Question
            let helper = ["fn ask", "fn yes_no", "fn removal", "fn confirm"];
            if let Some(start) = helper.iter().find_map(|h| code.find(h))
                && code[start..].contains('(')
            {
                let signature: String = lines[n..].iter().take(8).copied().collect::<Vec<_>>().join(" ");
                let signature = signature.split('{').next().unwrap_or_default();
                let asks_owner =
                    signature.contains("Host") || signature.contains("Session") || signature.contains("Run");
                if asks_owner && !signature.contains("Question") {
                    faults.push(format!("{path}:{}: asks without a talk::Question: {}", n + 1, line.trim()));
                }
            }
        }
    }
    faults
}

fn source_files() -> Vec<(String, String)> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut found = Vec::new();
    sources(&root.join("src"), &mut found);
    found
        .into_iter()
        .map(|path| {
            let text = std::fs::read_to_string(&path).unwrap();
            (path.strip_prefix(root).unwrap().display().to_string(), text)
        })
        .collect()
}

#[test]
fn every_question_in_the_source_goes_through_the_question_type() {
    let faults = bypasses(&source_files());
    assert!(faults.is_empty(), "questions that bypass talk::Question:\n{}", faults.join("\n"));
}

#[test]
fn a_question_that_bypasses_the_type_is_found() {
    let mut files = source_files();
    files.push((
        "src/sneaky.rs".to_string(),
        "fn sneaky(host: &dyn Host) {\n    let _ = host.ask(\"Delete everything? [y/N] \", WAIT);\n}\n".to_string(),
    ));
    files.push((
        "src/helper.rs".to_string(),
        "fn ask(host: &dyn Host, question: &str) -> bool {\n    false\n}\n".to_string(),
    ));
    let faults = bypasses(&files);
    assert!(faults.iter().any(|f| f.starts_with("src/sneaky.rs:2:")), "{faults:?}");
    assert!(faults.iter().any(|f| f.starts_with("src/helper.rs:1:")), "{faults:?}");
}

#[test]
fn a_question_shows_now_yes_no_and_undo_before_its_prompt() {
    let question = Question::yes_no(
        "The catch-all record *.example.com",
        "Change it?",
        "nothing changes. Public names you add later still work through their own records.",
    )
    .now("every name in example.com that has no record of its own (here: cloud and photos) goes to your home address 203.0.113.7, through your router's port 443, to Traefik.")
    .yes("the same names go to Traefik through this server's tunnel instead. Same Traefik, same sites; visitors notice nothing.")
    .undo("the old record is saved in /var/lib/moi/archive/routes/record-0.json; `moi init domain` puts it back.");
    let text = question.render(talk::hint(false), 76);
    let expected = "\
The catch-all record *.example.com
  Now:      every name in example.com that has no record of its own (here:
            cloud and photos) goes to your home address 203.0.113.7, through
            your router's port 443, to Traefik.
  If yes:   the same names go to Traefik through this server's tunnel
            instead. Same Traefik, same sites; visitors notice nothing.
  If no:    nothing changes. Public names you add later still work through
            their own records.
  Undo:     the old record is saved in
            /var/lib/moi/archive/routes/record-0.json; `moi init domain`
            puts it back.
Change it? [y/N] ";
    assert_eq!(text, expected);
    for line in text.lines() {
        assert!(line.chars().count() <= 76, "too wide: {line}");
    }
}

#[test]
fn on_a_narrow_terminal_each_label_stands_above_its_text() {
    let question = Question::text("The name of this server", "Its name:", "it stays atlas.")
        .yes("monitors, the screen and the context file use the name typed.");
    let text = question.render("", 40);
    assert!(text.starts_with("The name of this server\n  Typed:\n    monitors, the screen"), "{text}");
    assert!(text.contains("  If empty:\n    it stays atlas.\n"), "{text}");
    for line in text.lines() {
        assert!(line.chars().count() <= 40, "too wide: {line}");
    }
}

#[test]
fn steps_are_numbered_with_the_check_and_what_to_do_when_it_fails() {
    let steps = Steps::new(
        "At Cloudflare: give the token moi has one more permission",
        "moi asks Cloudflare again what the token may do.",
        "the permission is not there yet: open the token again and look under Permissions.",
    )
    .step("Open https://dash.cloudflare.com/profile/api-tokens (the page is called \"API Tokens\").")
    .careful("Next to the token, click ⋯ and then Edit.", "not Roll: Roll makes a new value, and moi's stops working.")
    .instead(Steps::new("Make a new token", "moi tries it at once.", "moi says what it lacks."));
    let text = steps.render(76);
    assert!(text.contains("  1. Open https://dash.cloudflare.com/profile/api-tokens"), "{text}");
    assert!(text.contains("  2. Next to the token, click ⋯ and then Edit.\n     Careful:  not Roll"), "{text}");
    assert!(text.contains("  Then:       moi asks Cloudflare again"), "{text}");
    assert!(text.contains("  If not:     the permission is not there yet"), "{text}");
    assert!(text.contains("Or, instead:\nMake a new token\n"), "{text}");
}

#[test]
fn a_change_says_what_before_after_and_why_and_the_summary_groups_by_place() {
    let record = Change::new(Place::Cloudflare, "DNS record *.example.com", "you said yes to the catch-all record")
        .before("A 203.0.113.7 (proxied)")
        .after("CNAME the tunnel moi-atlas (proxied)")
        .copy("/var/lib/moi/archive/routes/record-0.json")
        .undo("`moi init domain`");
    assert_eq!(
        record.line(),
        "DNS record *.example.com: A 203.0.113.7 (proxied) → CNAME the tunnel moi-atlas (proxied); because you said yes to the catch-all record; the old one is in /var/lib/moi/archive/routes/record-0.json; undo: `moi init domain`"
    );
    assert!(record.would().starts_with("would change DNS record *.example.com: A 203.0.113.7"));
    let unit = Change::new(Place::Server, "unit moi.service", "moi runs as a service").after("enabled, running");
    let summary = talk::summary(&[record, unit], 76);
    assert!(
        summary.starts_with(
            "What changed in this run (2 changes):\n  This server\n    - unit moi.service: none → enabled, running;"
        ),
        "{summary}"
    );
    assert!(summary.contains("\n  Cloudflare\n    - DNS record *.example.com"), "{summary}");
}

#[test]
fn a_command_shows_what_it_changed_at_its_end_and_moi_log_keeps_it() {
    use std::sync::Arc;

    use cestmoi::cli;
    use cestmoi::host::{FixtureHost, Host};
    let fixture =
        FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch("talk-log")).unwrap();
    let host: Arc<dyn Host> = Arc::new(fixture);
    // a change made while a command runs is the command's, said at its end
    talk::changed(
        host.as_ref(),
        Change::new(Place::Kuma, "monitor atlas: dozzle", "moi's names have no server name in them")
            .before("atlas: dozzle")
            .after("Dozzle"),
    );
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["config", "check"]).unwrap(), Arc::clone(&host), &mut out).unwrap();
    let out = String::from_utf8(out).unwrap();
    assert!(
        out.contains(
            "What changed in this run (1 change):\n  Uptime Kuma\n    - monitor atlas: dozzle: atlas: dozzle → Dozzle;"
        ),
        "{out}"
    );
    let mut log = Vec::new();
    cli::execute(&cli::parse(&["log"]).unwrap(), Arc::clone(&host), &mut log).unwrap();
    let log = String::from_utf8(log).unwrap();
    assert!(log.contains("moi config check changed monitor atlas: dozzle (Uptime Kuma)\n"), "{log}");
    assert!(log.contains("because moi's names have no server name in them\n"), "{log}");
    let mut json = Vec::new();
    cli::execute(&cli::parse(&["log", "--json"]).unwrap(), Arc::clone(&host), &mut json).unwrap();
    let json: serde_json::Value = serde_json::from_slice(&json).unwrap();
    assert!(json["commits"].is_array(), "the key scripts read stays");
    assert_eq!(json["changes"][0]["what"], "monitor atlas: dozzle");
    assert_eq!(json["changes"][0]["by"], "moi config check");
}
