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
                // what it asks is given as text: a group's entry, `ask(s: &mut Session)`, takes none and
                // asks through the type inside
                let takes_text = signature.replace("&[&str]", "").contains("&str") || signature.contains("String");
                if asks_owner && takes_text && !signature.contains("Question") {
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

/// A command moi names for the owner to type is typed as it is: moi starts itself again through sudo
/// where it needs root (`src/elevate.rs`), so no text puts `sudo` before `moi` or `devbox`. What
/// does not raise itself (`sudo systemctl …`) keeps it.
#[test]
fn no_command_moi_names_starts_with_sudo() {
    let faults: Vec<String> = source_files()
        .iter()
        .flat_map(|(path, text)| {
            text.lines()
                .enumerate()
                // `sudo {}` is how a command of moi's is filled in (`one.command()`, `super::INIT`)
                .filter(|(_, line)| ["sudo moi", "sudo devbox", "`sudo {}`"].iter().any(|said| line.contains(said)))
                .map(move |(n, line)| format!("{path}:{}: {}", n + 1, line.trim()))
        })
        .collect();
    assert!(faults.is_empty(), "{faults:#?}");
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
    let expected = "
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
    assert!(text.starts_with("\nThe name of this server\n  Typed:\n    monitors, the screen"), "{text}");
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
    assert!(text.contains("\nOr, instead:\n\nMake a new token\n"), "{text}");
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

#[test]
fn an_address_in_a_step_stands_on_its_own_line_unbroken() {
    let long = "https://dash.cloudflare.com/profile/api-tokens?permissionGroupKeys=%5B%7B%22key%22%3A%22dns%22%7D%5D";
    let steps = Steps::new("At Cloudflare: make a token", "moi tries it.", "moi says what it lacks.")
        .open("API Tokens", "https://dash.cloudflare.com/profile/api-tokens")
        .at("Or open this link, which fills the permissions in:", long);
    let text = steps.render(40);
    assert!(
        text.contains("  1. Open the page \"API Tokens\":\n     https://dash.cloudflare.com/profile/api-tokens\n"),
        "{text}"
    );
    assert!(text.contains(&format!("\n     {long}\n")), "the long address is one line, to copy: {text}");
}

#[test]
fn a_secret_says_it_is_not_shown_and_nothing_else_does() {
    let secret =
        Question::secret("The Secret Access Key of the bucket's keys", "Secret Access Key:", "nothing is stored.");
    let id = Question::text("The Access Key ID of the bucket's keys", "Access Key ID:", "nothing is stored.");
    assert!(secret.render("", 76).ends_with("Secret Access Key: (not shown as you type) "));
    assert!(id.render("", 76).ends_with("Access Key ID: "));
}

#[test]
fn a_step_header_fills_the_width_and_wraps_its_title_on_a_phone() {
    let _look = talk::look_as(talk::Look { width: 100, color: false });
    let wide = talk::step_header(3, 9, "Backups off this server (R2)");
    assert_eq!(wide, format!("\n── 3 of 9 · Backups off this server (R2) {}\n", "─".repeat(59)));
    assert_eq!(wide.lines().nth(1).unwrap().chars().count(), 100);
    drop(_look);
    let _look = talk::look_as(talk::Look { width: 40, color: false });
    let narrow = talk::step_header(3, 9, "Backups off this server (R2)");
    assert_eq!(narrow, format!("\n── 3 of 9 {}\nBackups off this server (R2)\n", "─".repeat(30)));
    for line in narrow.lines() {
        assert!(line.chars().count() <= 40, "{line}");
    }
    let done =
        talk::step_done("Backups off this server", Some("moi-atlas-backup made; backups go there from tonight."));
    assert_eq!(done, "✓ Backups off this server:\n  moi-atlas-backup made; backups go\n  there from tonight.\n");
    assert_eq!(talk::step_done("Homepage", None), "· Homepage: nothing changed\n");
}

#[test]
fn colour_is_only_where_there_is_colour_and_goldens_read_it_as_markers() {
    {
        let _look = talk::look_as(talk::Look { width: 60, color: true });
        let header = talk::step_header(1, 2, "Uptime Kuma");
        assert!(header.contains("\x1b[1m"), "{header:?}");
        assert_eq!(
            talk::markers(&talk::step_done("Uptime Kuma", Some("installed"))),
            "[green]✓[/] Uptime Kuma: installed\n"
        );
    }
    let _look = talk::look_as(talk::Look { width: 60, color: false });
    assert!(!talk::step_header(1, 2, "Uptime Kuma").contains('\x1b'));
}

#[test]
fn a_choice_is_typed_as_a_number_or_a_name_where_the_arrows_cannot_be_used() {
    let options = ["Email", "Phone", "Both", "Not now"];
    assert_eq!(talk::chosen("", &options, 3), Some(3));
    assert_eq!(talk::chosen("2", &options, 3), Some(1));
    assert_eq!(talk::chosen("b", &options, 3), Some(2));
    assert_eq!(talk::chosen("PHONE", &options, 3), Some(1));
    assert_eq!(talk::chosen("9", &options, 3), None);
    let host = common::minimal();
    host.answer("phone");
    let question = Question::yes_no("Where alerts go", "Where?", "no alerts are sent.");
    assert_eq!(talk::ask_choice(&host, &question, &options, 3), Some(1));
    let asked = host.asked().join("");
    assert!(asked.contains("  1. Email\n  2. Phone\n  3. Both\n  4. Not now (Enter)\nWhere? [4] "), "{asked}");
}

/// Each way of a set of steps ends in its own words: a second way that took the first one's Then or
/// If not word for word would tell the owner of a command that way has none.
#[test]
#[should_panic(expected = "shares its Then or If not word for word")]
fn a_second_way_that_shares_the_first_ones_ending_is_refused() {
    let _ = cestmoi::talk::Steps::new("On a Mac", "the command ends with Done", "run the line it printed last")
        .instead(cestmoi::talk::Steps::new("On Windows", "the command ends with Done", "run the line it printed last"));
}

/// moi's `talk` is devbox's, re-exported: one implementation for both programs. `src/talk.rs` holds
/// the re-export and where moi keeps the changes (`store`, `stored`), and nothing else; a copy of a
/// question, a step or a change of moi's own would drift from devbox's.
#[test]
fn talk_is_devboxs_with_only_where_moi_keeps_the_changes() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("src/talk.rs")).unwrap();
    let kinds = [
        "pub ",
        "fn ",
        "use ",
        "struct ",
        "enum ",
        "impl",
        "trait ",
        "type ",
        "const ",
        "static ",
        "mod ",
        "macro_rules!",
        "thread_local!",
    ];
    // every item at the top of the file, by its first line
    let items: Vec<&str> = text
        .lines()
        .filter(|line| kinds.iter().any(|kind| line.starts_with(kind)))
        .map(|line| line.split('(').next().unwrap_or(line))
        .collect();
    assert_eq!(items, ["pub use devbox_core::talk::*;", "pub fn store", "pub fn stored"], "{text}");
    // and both use devbox's types: what moi stores is devbox's `Change`
    let _: fn(&cestmoi::state::db::Db, std::time::SystemTime, &[devbox_core::talk::Change]) -> Result<(), _> =
        talk::store;
    let _: fn(&cestmoi::state::db::Db, Option<&str>, usize) -> Result<Vec<devbox_core::talk::Kept>, _> = talk::stored;
}

/// The undo texts in the source: every literal given to `.undo(` (directly, or as the first text of a
/// `format!`) starts with a moi command in backticks, with "none" where there is nothing to undo or no
/// way back, or with what fills it in (`{}`: a command made by `undo::command` and its kin). What is
/// not a literal is checked where it is kept (`talk::store`, in every test that runs a command).
#[test]
fn every_undo_in_the_source_is_one_moi_command() {
    let faults: Vec<String> = source_files()
        .iter()
        .flat_map(|(path, text)| {
            let mut faults = Vec::new();
            // `.undo(…)` on a change or question, and `undo: Some(…)` where a step keeps its own
            let calls = text.match_indices(".undo(").map(|(at, call)| (at, call.len()));
            let fields = text.match_indices("undo: Some(").map(|(at, field)| (at, field.len()));
            for (at, len) in calls.chain(fields) {
                let rest = text[at + len..].trim_start();
                let rest = rest.strip_prefix("format!(").map_or(rest, str::trim_start);
                let Some(literal) = rest.strip_prefix('"') else { continue };
                // up to the closing quote, an escaped one being part of the text
                let mut end = 0;
                let bytes = literal.as_bytes();
                while end < bytes.len() && !(bytes[end] == b'"' && (end == 0 || bytes[end - 1] != b'\\')) {
                    end += 1;
                }
                let literal = literal[..end].replace("\\\"", "\"");
                let literal = literal.as_str();
                let filled = literal.starts_with("{}");
                if !filled
                    && let Err(why) = cestmoi::undo::is_a_moi_command(&literal.replace("{name}", "atlas"))
                    && !literal.contains('{')
                {
                    faults.push(format!("{path}:{}: {why}", text[..at].lines().count()));
                } else if !filled && !literal.starts_with("`moi ") && !literal.starts_with("none") {
                    faults.push(format!(
                        "{path}:{}: an undo starts with `moi …` or \"none\": {literal}",
                        text[..at].lines().count()
                    ));
                }
            }
            faults
        })
        .collect();
    assert!(faults.is_empty(), "undo texts that are not one moi command:\n{}", faults.join("\n"));
}

/// Every change moi makes says how to undo it (the owner's rule: before → after, why, and an undo).
/// Each `Change::new(…)` in `src/` gets its `.undo(…)` in the same statement, or, where it is kept in
/// a variable first, before the variable is used (within the next forty lines); a change that is
/// built from another's fields (`Step::change`) copies its undo, which the step's own check holds.
#[test]
fn every_change_in_the_source_says_how_to_undo_it() {
    let faults: Vec<String> = source_files()
        .iter()
        .flat_map(|(path, text)| {
            let mut faults = Vec::new();
            for (at, _) in text.match_indices("Change::new(") {
                // the statement: up to the `;` or the bracket that closes what it is inside
                let (mut depth, mut end) = (0_i32, at);
                for (i, c) in text[at..].char_indices() {
                    match c {
                        '(' | '[' | '{' => depth += 1,
                        ')' | ']' | '}' => {
                            depth -= 1;
                            if depth < 0 {
                                end = at + i;
                                break;
                            }
                        }
                        ';' if depth == 0 => {
                            end = at + i;
                            break;
                        }
                        _ => {}
                    }
                    end = at + i;
                }
                let statement = &text[at..end];
                if statement.contains(".undo(") || statement.contains(".undone(") {
                    continue;
                }
                // kept in a variable: its undo comes before it is used
                let line = text[..at].lines().count();
                let before: Vec<&str> = text[..at].lines().rev().take(2).collect();
                let in_variable = before.iter().any(|l| l.trim_start().starts_with("let ") && l.contains('='));
                let after: String = text[end..].lines().take(40).collect::<Vec<_>>().join("\n");
                if in_variable
                    && (after.contains(".undo(") || after.contains(".undo =") || after.contains(".undo.clone_from("))
                {
                    continue;
                }
                faults.push(format!("{path}:{line}: a change without an undo"));
            }
            faults
        })
        .collect();
    assert!(faults.is_empty(), "changes that do not say how to undo them:\n{}", faults.join("\n"));
}

#[test]
fn an_undo_is_a_command_moi_help_knows_or_says_none() {
    use cestmoi::undo::is_a_moi_command;
    assert!(is_a_moi_command("`moi firewall restore 2026-12-15T10-00-00` puts back the rules").is_ok());
    assert!(is_a_moi_command("`moi undo 0a1b2c3d` moves it back").is_ok());
    assert!(is_a_moi_command("`moi route edit atlas.example.com --off`").is_ok());
    assert!(is_a_moi_command("none needed: it is the same connector, started again").is_ok());
    for wrong in [
        "`systemctl stop moi` stops it",
        "in Uptime Kuma, Edit the monitor",
        "`moi frobnicate` does it",
        "`moi route edit atlas.example.com --colour red`",
        "`moi undo with no end",
    ] {
        assert!(is_a_moi_command(wrong).is_err(), "{wrong}");
    }
}

/// A change made with a way back of `moi undo`'s is listed, undone once after `--yes`, and a second
/// try is refused, naming when it was done.
#[test]
fn moi_undo_lists_a_change_and_puts_it_back_once() {
    use std::sync::Arc;

    use cestmoi::cli;
    use cestmoi::host::{FixtureHost, Host};
    use cestmoi::undo::{self, Action};
    let fixture =
        FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch("talk-undo")).unwrap();
    let host: Arc<dyn Host> = Arc::new(fixture);
    let file = Path::new("/etc/moi-undo-example");
    host.write(file, b"kept line\nmoi's line\n", 0o644).unwrap();
    let action = Action::LineGone { path: file.display().to_string(), line: "moi's line".to_string() };
    let code = undo::code(&action);
    talk::changed(
        host.as_ref(),
        Change::new(Place::Server, file.display().to_string(), "an example")
            .after("moi's line added")
            .undo(undo::command(action)),
    );
    let run = |args: &[&str]| {
        let mut out = Vec::new();
        let done = cli::execute(&cli::parse(args).unwrap(), Arc::clone(&host), &mut out);
        (done, String::from_utf8(out).unwrap())
    };
    let (done, _) = run(&["config", "check"]);
    done.unwrap();
    let (done, list) = run(&["undo"]);
    done.unwrap();
    assert!(
        list.contains(&format!("`moi undo {code}` takes the line moi added out of /etc/moi-undo-example again")),
        "{list}"
    );
    let (done, out) = run(&["undo", &code, "--yes"]);
    done.unwrap();
    assert_eq!(host.read_to_string(file).unwrap(), "kept line\n");
    assert!(out.contains(&format!("the change {code}: in force → undone")), "{out}");
    let (again, _) = run(&["undo", &code, "--yes"]);
    assert!(again.unwrap_err().to_string().contains(&format!("{code} was undone")));
}

/// moi 0.9.14: an undo kept before, which gave a domain back to an application in Dokploy through its
/// API, is of a kind moi no longer has. `moi undo` lists it as one that can no longer be run, and
/// `moi undo CODE` says what it did, that it can no longer be run and where the domain is given back,
/// and changes nothing.
#[test]
fn an_undo_that_gave_a_domain_back_to_dokploy_can_no_longer_be_run() {
    use std::sync::Arc;

    use cestmoi::cli;
    use cestmoi::host::{FixtureHost, Host};
    use cestmoi::state::StateDir;
    let fixture = FixtureHost::open(&common::fixture_dir("atlas"))
        .unwrap()
        .with_overlay(&common::scratch("talk-undo-retired"))
        .unwrap();
    let host: Arc<dyn Host> = Arc::new(fixture);
    let code = "a1b2c3d4";
    let state = StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    state
        .open_db(host.as_ref())
        .unwrap()
        .conn()
        .execute(
            "INSERT INTO undos (code, action, time) VALUES (?1, ?2, 1764000000)",
            [
                code,
                r#"{"do":"dokploy-domain","name":"books.example.com","application":"bookorbit-x1y2","domain":"dom-1"}"#,
            ],
        )
        .unwrap();
    talk::changed(
        host.as_ref(),
        Change::new(Place::Server, "the domain books.example.com", "moi routed it")
            .before("Dokploy's application bookorbit-x1y2")
            .after("moi's route")
            .undo(format!("`moi undo {code}`")),
    );
    let run = |args: &[&str]| {
        let mut out = Vec::new();
        let done = cli::execute(&cli::parse(args).unwrap(), Arc::clone(&host), &mut out);
        (done, String::from_utf8(out).unwrap())
    };
    let (done, _) = run(&["config", "check"]);
    done.unwrap();
    let (done, list) = run(&["undo"]);
    done.unwrap();
    assert!(list.contains(&format!("`moi undo {code}` can no longer be run")), "{list}");
    let before = host.changes().since(0).len();
    let (done, out) = run(&["undo", code, "--yes"]);
    let said = done.unwrap_err().to_string();
    assert_eq!(
        said,
        format!(
            "{code} gave the domain books.example.com back to the application bookorbit-x1y2 in Dokploy, through Dokploy's API. Since 0.9.14 moi takes nothing off another tool and gives nothing back, so it can no longer be run: the domain is given back in Dokploy's own page"
        ),
        "{out}"
    );
    assert_eq!(host.changes().since(0).len(), before);
}

/// A sample of the right kind for a `{…}` in an undo's text, by the words just before it.
fn sample(before: &str, inside: &str) -> &'static str {
    let flag = before.split_whitespace().last().unwrap_or_default();
    match (flag, inside) {
        ("--homepage", _) => "yes",
        ("--rollback", _) => "2026-11-26T170000Z",
        ("--from", _) => "192.168.1.0/24",
        ("open" | "close", _) => "443/tcp",
        (_, "undo") => "--on",
        (_, "phase") => "system",
        (_, "dir" | "group") => "/opt/services/wiki",
        (_, "key" | "name" | "PING_SECRET") if before.contains("secret") => "kuma_password",
        _ => "wiki.example.com",
    }
}

/// Every whole `moi …` command an undo names in the source, with each `{…}` filled with a sample.
fn undo_commands(files: &[(String, String)]) -> Vec<(String, String)> {
    let mut found = Vec::new();
    for (path, text) in files {
        let mut rest = text.as_str();
        while let Some(at) = rest.find(".undo(") {
            rest = &rest[at + ".undo(".len()..];
            let head = rest.trim_start().trim_start_matches("format!(").trim_start();
            let Some(literal) = head.strip_prefix('"') else { continue };
            let literal = &literal[..literal.find("\")").or_else(|| literal.find('"')).unwrap_or(literal.len())];
            let Some(start) = literal.find("`moi ") else { continue };
            let Some(len) = literal[start + 1..].find('`') else { continue };
            let command = &literal[start + 1..start + 1 + len];
            let mut filled = String::new();
            let mut tail = command;
            while let Some(open) = tail.find('{') {
                let close = tail[open..].find('}').map_or(tail.len(), |c| open + c);
                filled.push_str(&tail[..open]);
                filled.push_str(sample(&filled, &tail[open + 1..close]));
                tail = &tail[(close + 1).min(tail.len())..];
            }
            filled.push_str(tail);
            found.push((path.clone(), filled.replace("\\\"", "")));
        }
    }
    found
}

/// Sweep 8 of QA pass 4: every undo that names a `moi` command names a whole one, which moi's own
/// parser takes: no `<placeholder>`, no `…`, no flag it does not have.
#[test]
fn every_undo_that_names_a_moi_command_is_one_moi_parses() {
    let mut paths = Vec::new();
    sources(Path::new(env!("CARGO_MANIFEST_DIR")).join("src").as_path(), &mut paths);
    let files: Vec<(String, String)> =
        paths.iter().map(|p| (p.display().to_string(), std::fs::read_to_string(p).unwrap())).collect();
    let commands = undo_commands(&files);
    assert!(commands.len() > 50, "the source's undos were found: {}", commands.len());
    let refused: Vec<String> = commands
        .iter()
        .filter_map(|(path, command)| {
            let words: Vec<&str> = command.split_whitespace().skip(1).collect();
            let wrong = command.contains('<') || command.contains('…') || cestmoi::cli::parse(&words).is_err();
            wrong.then(|| format!("{path}: `{command}`"))
        })
        .collect();
    assert!(refused.is_empty(), "undos moi would not run:\n{}", refused.join("\n"));
}

/// Sweep 1 of QA pass 5: every change says what was there before it, read and not assumed. A change
/// without `.before(` prints "none →", which is a verdict ("nothing was there") that a read must
/// make (5N: a secret replaced was "none →"). Each change gives its before, "none: <what was read>"
/// for what was not there.
#[test]
fn every_change_in_the_source_says_what_was_there_before() {
    let faults: Vec<String> = source_files()
        .iter()
        .flat_map(|(path, text)| {
            let mut faults = Vec::new();
            // `Changed` where a module names the type so
            let starts =
                text.match_indices("Change::new(").chain(text.match_indices("Changed::new(")).map(|(at, _)| at);
            for at in starts {
                let (mut depth, mut end) = (0_i32, at);
                for (i, c) in text[at..].char_indices() {
                    match c {
                        '(' | '[' | '{' => depth += 1,
                        ')' | ']' | '}' => {
                            depth -= 1;
                            if depth < 0 {
                                end = at + i;
                                break;
                            }
                        }
                        ';' if depth == 0 => {
                            end = at + i;
                            break;
                        }
                        _ => {}
                    }
                    end = at + i;
                }
                let statement = &text[at..end];
                let line = text[..at].lines().count();
                // a default said without a read: the before is what was read, or "none: <what was read>"
                for default in [".before(\"none\")", ".before(\"UTC\")", "as its image came"] {
                    if statement.contains(default) {
                        faults.push(format!("{path}:{line}: {default} said without what was read"));
                    }
                }
                if statement.contains(".before(") {
                    continue;
                }
                let before: Vec<&str> = text[..at].lines().rev().take(2).collect();
                let in_variable = before.iter().any(|l| l.trim_start().starts_with("let ") && l.contains('='));
                let after: String = text[end..].lines().take(40).collect::<Vec<_>>().join("\n");
                if in_variable
                    && (after.contains(".before(")
                        || after.contains(".before =")
                        || after.contains(".before.clone_from("))
                {
                    continue;
                }
                faults.push(format!("{path}:{line}"));
            }
            faults
        })
        .collect();
    assert!(
        faults.is_empty(),
        "{} changes that do not say what was there before them:\n{}",
        faults.len(),
        faults.join("\n")
    );
}

/// What an undo may never say, in the code or in docs/cli-text.md: something a moi command does, typed
/// by hand (sweep 2 of QA pass 5: 5F, 5K, 5N, 5U, 5AC).
const BY_HAND: [&str; 7] = ["sudo ", "incus ", "iptables-restore", "`mv ", "`cp ", "`docker ", "with the value"];

/// The undos docs/cli-text.md gives: the text after each `undo:` / `Undo:`, or after an `undo` / `Undo`
/// followed by a backtick, up to the `;` or `|` that ends it. By line.
fn doc_undos(text: &str) -> Vec<(usize, String)> {
    let mut found = Vec::new();
    for (n, line) in text.lines().enumerate() {
        let mut at = 0;
        while let Some(i) = line[at..].find("ndo").map(|i| at + i) {
            at = i + 3;
            if i == 0 || !matches!(&line[i - 1..i], "u" | "U") {
                continue;
            }
            let before = line[..i - 1].chars().next_back();
            if before.is_some_and(|c| c.is_alphanumeric() || c == '-' || c == '_' || c == '`' || c == '/' || c == '.') {
                continue;
            }
            let rest = &line[at..];
            let rest = if let Some(r) = rest.strip_prefix(':') {
                r
            } else if rest.starts_with(" `") || rest.starts_with(" \\`") {
                rest
            } else {
                continue;
            };
            let end = rest.find(['|', ';']).unwrap_or(rest.len());
            let undo = rest[..end].trim().replace("\\`", "`");
            let undo = undo.trim_start_matches(['`', ' ']).trim().to_string();
            found.push((n + 1, undo));
        }
    }
    found
}

/// Sweep 2 of QA pass 5: every undo, in the code and in docs/cli-text.md, is one whole command of
/// moi's (`moi …`, `moi devbox …` on the server, `devbox …` in the VM) or says "none: …" / "none
/// needed: …", and none tells the owner to type what a command does.
#[test]
fn every_undo_in_the_code_and_the_text_is_a_command_or_none() {
    let text = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("docs/cli-text.md")).unwrap();
    let undos = doc_undos(&text);
    assert!(undos.len() > 50, "the undos of docs/cli-text.md were found: {}", undos.len());
    let mut faults: Vec<String> = undos
        .iter()
        .filter(|(_, undo)| {
            !(undo.starts_with("moi ") || undo.starts_with("devbox ") || undo.starts_with("none"))
                || BY_HAND.iter().any(|word| undo.contains(word))
        })
        .map(|(line, undo)| format!("docs/cli-text.md:{line}: {undo}"))
        .collect();
    for (path, source) in source_files() {
        for (at, _) in source.match_indices(".undo(") {
            let statement: String = source[at..].chars().take(400).collect();
            let statement =
                &statement[..statement.find(");").or_else(|| statement.find("),\n")).unwrap_or(statement.len())];
            if let Some(word) = BY_HAND.iter().find(|word| statement.contains(*word)) {
                faults.push(format!("{path}:{}: says {word:?}", source[..at].lines().count()));
            }
        }
    }
    assert!(
        faults.is_empty(),
        "{} undos that are not a command of moi's or none:\n{}",
        faults.len(),
        faults.join("\n")
    );
}
