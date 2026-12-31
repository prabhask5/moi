//! Plans (ARCHITECTURE.md § The connector, **Plans**): a command line run on a host that changes
//! nothing tells what it would do, and the apply of that plan does exactly that.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::path::Path;

use cestmoi::host::Host as _;
use cestmoi::host::dry::{self, Effect};
use cestmoi::mcp::plan::{self, Applied};

use crate::routes::{EMAIL, NAME, Server};

fn words(line: &str) -> Vec<String> {
    line.split_whitespace().map(str::to_string).collect()
}

/// Every file under `dir` with its content: what the machine is.
fn tree(dir: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut all = BTreeMap::new();
    let mut stack = vec![dir.to_path_buf()];
    while let Some(d) = stack.pop() {
        for entry in std::fs::read_dir(&d).unwrap().flatten() {
            let path = entry.path();
            if path.is_dir() {
                stack.push(path);
            } else {
                all.insert(
                    path.strip_prefix(dir).unwrap().display().to_string(),
                    std::fs::read(&path).unwrap_or_default(),
                );
            }
        }
    }
    all
}

fn whats(changes: &[cestmoi::talk::Change]) -> Vec<String> {
    changes.iter().map(|c| c.what.clone()).collect()
}

/// The server with a domain at Cloudflare, and the address that may open what is only for the user known.
fn known(s: &Server) {
    s.public();
    let db = s.db();
    let mut pieces = cestmoi::cloudflare::pieces::Pieces::load(&db);
    pieces.email = Some(EMAIL.to_string());
    pieces.save(&db);
}

#[test]
fn a_plan_changes_nothing_and_its_apply_makes_what_it_said() {
    let s = Server::open("plans-route-add");
    known(&s);
    let before = tree(&s.overlay);
    let line = words("route add seerr --name media-requests --yes");
    let made = plan::make(&s.host, &line, &BTreeMap::new()).unwrap();
    assert_eq!(made.error, None, "{}", made.output);
    assert_eq!(tree(&s.overlay), before, "a plan wrote on the machine");
    assert!(s.api.records_of(NAME).is_empty(), "a plan made a record at Cloudflare");
    assert!(made.output.contains("media-requests.example.com → seerr:5055"), "{}", made.output);
    assert!(
        made.effects.iter().any(|e| matches!(e, Effect::Send { to, .. } if to.contains("api.cloudflare.com"))),
        "{:#?}",
        made.effects
    );
    assert_eq!(made.tier, "write");

    let Applied::Done { changes, error, .. } = plan::apply(&s.host, &made, &BTreeMap::new(), "Claude", None).unwrap()
    else {
        panic!("the server did not change, and the plan was not applied");
    };
    assert_eq!(error, None);
    let (done, planned) = (whats(&changes), whats(&made.changes));
    match &made.partial {
        // the plan stopped short at Cloudflare: what it shows comes first
        Some(_) => assert_eq!(done[..planned.len()], planned[..], "the apply did not begin as the plan said"),
        None => assert_eq!(done, planned, "the apply did not do what the plan said"),
    }
    assert_eq!(s.api.records_of(NAME).len(), 1);
    let (_, log) = s.moi(&["log", NAME]);
    assert!(log.contains("Claude: moi route add"), "{log}");
}

/// Every command that writes or waits, planned on the fixture server with the arguments a session
/// would give: nothing on the machine changes, no program that changes something runs, no request
/// that is not a read reaches Docker or Cloudflare.
#[test]
fn no_plan_of_any_command_changes_the_machine() {
    let s = Server::open("plans-sweep");
    s.public();
    let before = tree(&s.overlay);
    let examples = [
        "route add seerr --name media-requests --email owner@example.com --yes",
        "route remove media-requests.example.com",
        "route edit media-requests.example.com --who anyone",
        "route proxy install",
        "route proxy remove",
        "init",
        "init domain",
        "init monitors",
        "init backup",
        "snapshot",
        "context",
        "keep /srv/photos",
        "data keep /srv/photos",
        "data fungible /srv/media",
        "data forget /srv/photos",
        "monitors sync",
        "monitors rename dozzle logs",
        "backup",
        "push",
        "undo AB12CD",
        "doctor --fix",
        "clean",
        "archive clean",
        "boot add dozzle",
        "boot remove dozzle",
        "firewall apply",
        "firewall open 8080",
        "firewall close 8080",
        "secret set cloudflare_api_token",
        "secret unset cloudflare_api_token",
        "certificate renew",
        "cloudflare r2",
        "updates now",
        "updates bump dozzle",
        "devbox up",
        "devbox down",
        "devbox sleep",
        "devbox update",
        "context share CONTEXT.md",
    ];
    let mut planned = 0;
    for line in examples {
        let ran_before = s.fixture.commands_run().len();
        let Ok(made) = plan::make(&s.host, &words(line), &BTreeMap::new()) else { continue };
        planned += 1;
        assert_eq!(tree(&s.overlay), before, "the plan of `moi {line}` wrote on the machine");
        let ran = s.fixture.commands_run();
        let changing: Vec<&String> = ran[ran_before..].iter().filter(|l| !dry::only_reads_line(l)).collect();
        assert!(changing.is_empty(), "the plan of `moi {line}` ran {changing:?}");
        let sent: Vec<String> = s.fixture.docker_requests().into_iter().filter(|r| !r.starts_with("GET")).collect();
        assert!(sent.is_empty(), "the plan of `moi {line}` sent Docker {sent:?}");
        assert!(s.api.records_of(NAME).is_empty(), "the plan of `moi {line}` made a record");
        assert!(!made.digest.is_empty());
    }
    assert!(planned >= 30, "only {planned} of the examples were planned");
}

/// A plan says why it waits, in words, and which waits a write window lets through.
#[test]
fn a_plan_says_why_it_waits() {
    let s = Server::open("plans-waits");
    s.public();
    for (line, why, window) in [
        ("route remove media-requests.example.com", Some("removal"), true),
        ("archive clean", Some("data"), false),
        ("firewall open 8080", Some("firewall"), true),
        ("devbox up --image images:other", Some("root"), false),
        ("route proxy install", None, true),
    ] {
        let made = plan::make(&s.host, &words(line), &BTreeMap::new()).unwrap();
        assert_eq!(made.why.as_deref(), why, "`moi {line}`");
        assert_eq!(made.tier, if why.is_some() { "waits" } else { "write" }, "`moi {line}`");
        assert_eq!(made.window_lets_through, window, "`moi {line}`");
        assert_eq!(made.waits.is_some(), why.is_some());
    }
}

/// A secret a command asks for is not answered by the plan: the plan says it is typed on the
/// approval page, and waits.
#[test]
fn a_secret_is_left_for_the_approval_page() {
    let s = Server::open("plans-secret");
    let made = plan::make(&s.host, &words("secret set cloudflare_api_token"), &BTreeMap::new()).unwrap();
    assert_eq!(made.why.as_deref(), Some("secret"));
    assert_eq!(made.secrets.len(), 1, "{:#?}", made.asked);
    let asked = made.asked.iter().find(|q| q.kind == "secret").unwrap();
    assert_eq!(asked.answer, None);
    assert!(!made.window_lets_through);
}

/// The server changes between the plan and its apply: nothing is applied, and the plan now is given.
#[test]
fn a_changed_server_refuses_the_plan() {
    let s = Server::open("plans-changed");
    s.public();
    let line = words(&format!("route add seerr --name media-requests --email {EMAIL} --yes"));
    let made = plan::make(&s.host, &line, &BTreeMap::new()).unwrap();
    // meanwhile somebody else points the name somewhere
    s.api.add(serde_json::json!({ "type": "A", "name": NAME, "content": "192.0.2.7", "proxied": false, "ttl": 1 }));
    let Applied::Changed { plan: now } = plan::apply(&s.host, &made, &BTreeMap::new(), "Claude", None).unwrap() else {
        panic!("a plan of a server that changed was applied");
    };
    assert_ne!(now.digest, made.digest);
    assert_eq!(s.api.records_of(NAME).len(), 1, "something was applied");
}

/// The same plan made twice on a server that did not change is the same plan: its apply goes ahead.
#[test]
fn a_plan_made_again_on_the_same_server_is_the_same() {
    let s = Server::open("plans-again");
    s.public();
    for line in
        ["route add seerr --name media-requests --email owner@example.com", "keep /srv/photos", "boot add dozzle"]
    {
        let one = plan::make(&s.host, &words(line), &BTreeMap::new()).unwrap();
        let two = plan::make(&s.host, &words(line), &BTreeMap::new()).unwrap();
        assert_eq!(
            one.digest, two.digest,
            "`moi {line}` planned twice differs: {:#?}\n{:#?}",
            one.effects, two.effects
        );
    }
}

/// What moi keeps grows all the time: a backup that comes out larger than its plan said is the one that
/// was planned.
#[test]
fn a_backup_that_grew_since_its_plan_is_made() {
    let s = Server::open("plans-grew");
    s.write("/etc/moi/more.txt", "x", 0o644);
    s.moi(&["snapshot"]);
    let made = plan::make(&s.host, &words("backup"), &BTreeMap::new()).unwrap();
    assert!(
        made.changes.iter().any(|c| c.after.as_deref().is_some_and(|a| a.contains(" files, "))),
        "{:?} {:?} {}",
        made.error,
        made.partial,
        made.output
    );
    s.write("/etc/moi/more.txt", &(0..60_000).map(|n| format!("{n}\n")).collect::<String>(), 0o644);
    let grown = plan::make(&s.host, &words("backup"), &BTreeMap::new()).unwrap();
    assert_ne!(made.changes[0].after, grown.changes[0].after, "it did not grow");
    let differs: Vec<&Effect> = made.effects.iter().filter(|e| !grown.effects.contains(e)).collect();
    assert_eq!(made.digest, grown.digest, "{:#?}\n{differs:#?}", made.changes);
}

/// What a session may not pass is refused before anything runs.
#[test]
fn what_a_session_may_not_pass_is_refused_before_anything_runs() {
    let s = Server::open("plans-refused");
    for line in [
        "uninstall",
        "recovery-card",
        "--config /tmp/x.toml status",
        "status --config /tmp/x.toml",
        "secret set x --value-file /etc/shadow",
        "route add --help",
        "notes",
        "daemon",
        "nothing-like-this",
    ] {
        assert!(plan::make(&s.host, &words(line), &BTreeMap::new()).is_err(), "`moi {line}` was planned");
    }
    assert!(s.fixture.commands_run().is_empty());
}

/// Each question the terminal would ask comes back with its id, choices and default; planned again
/// with answers, the plan takes them. A yes where moi asks with no by default waits for the user.
#[test]
fn questions_come_back_and_answers_are_taken() {
    let s = Server::open("plans-questions");
    known(&s);
    let line = words("route add seerr --name media-requests");
    let first = plan::make(&s.host, &line, &BTreeMap::new()).unwrap();
    let who = first.asked.iter().find(|q| q.kind == "choice").unwrap();
    assert_eq!(who.choices, ["Me", "Anyone"]);
    assert_eq!(who.default.as_deref(), Some("Me"));
    let go = first.asked.iter().find(|q| q.kind == "yes_no").unwrap();
    assert_eq!((go.default.as_deref(), go.given), (Some("no"), false));
    assert!(go.text.contains("Make it?"), "{}", go.text);
    assert!(first.output.contains("was not made"), "{}", first.output);
    // the session says Anyone, and yes to moi's own question
    let answers = BTreeMap::from([(who.id.clone(), "Anyone".to_string()), (go.id.clone(), "yes".to_string())]);
    let second = plan::make(&s.host, &line, &answers).unwrap();
    let asked = second.asked.iter().find(|q| q.id == who.id).unwrap();
    assert_eq!((asked.answer.as_deref(), asked.given), (Some("Anyone"), true));
    assert!(
        second.output.contains("anyone on the internet opens it")
            || second.asked.iter().any(|q| q.text.contains("anyone on the internet opens it")),
        "{second:#?}"
    );
    // a yes to a question asked with no by default waits for the user
    assert_eq!(second.why.as_deref(), Some("answer"));
    assert!(!second.window_lets_through);
    // however the yes is written: the plan takes an answer as the command takes it
    for (given, taken, why) in [
        ("y", "yes", Some("answer")),
        (" YES ", "yes", Some("answer")),
        ("Y", "yes", Some("answer")),
        ("maybe", "maybe", Some("answer")),
        ("", "no", Some("answer")),
        ("N", "no", Some("answer")),
    ] {
        let answers = BTreeMap::from([(who.id.clone(), "1".to_string()), (go.id.clone(), given.to_string())]);
        let made = plan::make(&s.host, &line, &answers).unwrap();
        assert_eq!(made.why.as_deref(), why, "{given:?}");
        let answer = |id: &str| made.asked.iter().find(|q| q.id == id).unwrap().answer.clone().unwrap();
        assert_eq!((answer(&who.id).as_str(), answer(&go.id).as_str()), ("Me", taken), "{given:?}");
    }
    // a choice other than the one Enter takes is the user's yes too
    let answers = BTreeMap::from([(who.id.clone(), "Anyone".to_string())]);
    assert_eq!(plan::make(&s.host, &line, &answers).unwrap().why.as_deref(), Some("answer"));
    // an answer to a question the plan did not ask is not kept for the apply
    let stray = BTreeMap::from([("0123456789ab".to_string(), "yes".to_string())]);
    assert!(plan::make(&s.host, &line, &stray).unwrap().answers.is_empty());
    // with --yes, moi's own question is not asked, and nothing waits
    let mut yes = line.clone();
    yes.push("--yes".into());
    let third = plan::make(&s.host, &yes, &BTreeMap::new()).unwrap();
    assert_eq!(third.why, None);
}

/// An answer that lets something go for good asks the user, inside a write window too.
#[test]
fn an_answer_that_cannot_be_undone_always_asks() {
    let ask = |text: &str, kind: &str, default: Option<&str>, answer: &str| dry::Asked {
        id: String::new(),
        text: text.into(),
        kind: kind.into(),
        default: default.map(str::to_string),
        choices: Vec::new(),
        answer: Some(answer.into()),
        given: true,
    };
    let gone = "The old bucket\n  If yes:   it is deleted.\n  Undo:     none.\nDelete it?";
    let back = "The old bucket\n  If yes:   it is set aside.\n  Undo:     `moi undo 0a1b2c`.\nSet it aside?";
    let typed = "This deletes the devbox's VM.\nType devbox to delete it: ";
    for (asked, why) in [
        (ask(gone, "yes_no", Some("no"), "yes"), Some("data")),
        (ask(gone, "choice", Some("Keep it"), "Delete it"), Some("data")),
        // a no can be kept as the user's: it asks, but nothing goes
        (ask(gone, "yes_no", Some("no"), "no"), Some("answer")),
        (ask(gone, "choice", Some("Keep it"), "Keep it"), Some("answer")),
        (ask(back, "yes_no", Some("no"), "yes"), Some("answer")),
        (ask(back, "yes_no", Some("yes"), "yes"), Some("answer")),
        // what Enter gives is an answer too
        (dry::Asked { given: false, ..ask(back, "yes_no", Some("yes"), "yes") }, Some("answer")),
        (dry::Asked { given: false, ..ask(back, "choice", Some("Keep it"), "Keep it") }, Some("answer")),
        (ask(typed, "line", None, "devbox"), Some("data")),
        (dry::Asked { answer: None, ..ask("The password: ", "secret", None, "") }, None),
        (ask("Type \"backups\" to delete it: ", "line", None, "backups"), Some("data")),
        (ask("Your e-mail address: ", "line", Some("owner@example.com"), "owner@example.com"), Some("answer")),
        (ask("Your e-mail address: ", "line", Some("owner@example.com"), "else@example.com"), Some("answer")),
    ] {
        assert_eq!(plan::answered(&asked).map(cestmoi::mcp::tiers::Why::key), why, "{asked:?}");
    }
}

/// A question in one line, and an answer as its command takes it.
#[test]
fn a_question_reads_in_one_line() {
    let ask = |text: &str, kind: &str, choices: &[&str]| dry::Asked {
        id: String::new(),
        text: text.into(),
        kind: kind.into(),
        default: None,
        choices: choices.iter().map(|c| (*c).to_string()).collect(),
        answer: None,
        given: false,
    };
    let yes_no = ask(
        "The shell of this server is off, and\nstays so.\n  If yes:   it opens.\n            For you.\nTurn it on?",
        "yes_no",
        &[],
    );
    assert_eq!(yes_no.question(), "The shell of this server is off, and stays so. Turn it on?");
    let choice = ask("What should it reach?\n  1. Devbox\n  2. Server  its own shell", "choice", &["Devbox", "Server"]);
    assert_eq!(choice.question(), "What should it reach?");
    assert_eq!(
        (choice.means("2").as_str(), choice.means("dev").as_str(), choice.means("9").as_str()),
        ("Server", "Devbox", "9")
    );
    assert_eq!(ask("One line?", "line", &[]).question(), "One line?");
}

/// The apply of a plan makes what the plan said, an hour later too: the longest an approval waits. What
/// moi looks at after a change (does the proxy still answer? are the tunnel's rules the new ones?) finds
/// it made in the plan as well, so the plan shows every change and not only the first.
#[test]
fn an_apply_an_hour_later_makes_every_change_its_plan_listed() {
    let s = Server::open("plans-parity");
    known(&s);
    for line in ["route add seerr --name media-requests --yes", "snapshot"] {
        let args = words(line);
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        cestmoi::cli::execute(&cestmoi::cli::parse(&args).unwrap(), s.host.clone(), &mut Vec::new()).unwrap();
    }
    let mut made = 0;
    for line in [
        "route add dozzle --name logs --yes",
        "route edit logs.example.com --public /qa --yes",
        "route edit logs.example.com --who anyone --yes",
        "route remove logs.example.com",
        "route remove media-requests.example.com",
        "snapshot",
        "context",
        "push",
        "firewall open 8080",
        "firewall close 8080",
        "keep outline",
        "data keep /opt/x",
        "data fungible /srv/media",
        "data forget /opt/x",
        "archive clean",
        "updates now",
        "secret unset cloudflare_api_token",
    ] {
        let plan = plan::make(&s.host, &words(line), &BTreeMap::new()).unwrap();
        assert_eq!((&plan.error, &plan.partial), (&None, &None), "`moi {line}` stops before its end");
        s.fixture.advance(std::time::Duration::from_secs(3600));
        let applied = plan::apply(&s.host, &plan, &BTreeMap::new(), "Claude", None).unwrap();
        let Applied::Done { changes, error, .. } = applied else {
            panic!("the plan of `moi {line}` is another one an hour later, on the same server");
        };
        assert_eq!(error, None, "`moi {line}`");
        assert_eq!(whats(&changes), whats(&plan.changes), "`moi {line}`");
        made += changes.len();
    }
    assert!(made >= 25, "only {made} changes were compared");
}

/// What a snapshot reads with, it reads in a plan too: a plan that held one back would write down a
/// server with less on it.
#[test]
fn a_plan_runs_what_only_reads() {
    let s = Server::open("plans-reads");
    for line in ["snapshot", "context"] {
        let plan = plan::make(&s.host, &words(line), &BTreeMap::new()).unwrap();
        let held: Vec<&Effect> = plan.effects.iter().filter(|e| matches!(e, Effect::Run { .. })).collect();
        assert!(held.is_empty(), "`moi {line}`: {held:#?}");
    }
    for line in [
        "incus admin init --preseed",
        "incus snapshot create devbox x",
        "incus config set devbox limits.cpu 4",
        "resolvectl revert eth0",
        "tailscale up",
        "cscli bouncers delete x",
        "ipset destroy x",
        "dnf install -y x",
        "zypper --non-interactive install x",
        "ufw allow 22",
        // the verb is known by its place: these name an instance, a service and a volume
        "incus delete show",
        "incus export show /tmp/x.tar.gz",
        "docker compose -p app --project-directory /opt/app up -d --no-deps config",
        "docker volume create ls",
    ] {
        assert!(!dry::only_reads_line(line), "`{line}` changes something");
    }
    for line in
        ["docker compose --project-directory /opt/app config --images", "docker volume ls", "incus config show devbox"]
    {
        assert!(dry::only_reads_line(line), "`{line}` only reads");
    }
}

/// What a command picks by its age is more an hour later: the yes was to what the page showed, so the
/// plan as it is now is given, and nothing goes.
#[test]
fn what_grew_old_enough_since_the_plan_is_not_removed_with_it() {
    let s = Server::open("plans-age");
    drop(s.db());
    let hours = |h: u64| s.host.now() - std::time::Duration::from_secs(h * 3600 + 1800);
    let stamp = |t| cestmoi::host::format_rfc3339(t).replace(':', "");
    let (old, young) = (stamp(hours(13)), stamp(hours(11)));
    for name in [&old, &young] {
        s.write(&format!("/var/lib/moi/archive/undo/{name}/x.toml"), "x = 1\n", 0o600);
    }
    let line = words("archive clean --older-than 12h");
    let first = plan::make(&s.host, &line, &BTreeMap::new()).unwrap();
    let answers: BTreeMap<String, String> = first.asked.iter().map(|q| (q.id.clone(), "delete".to_string())).collect();
    let made = plan::make(&s.host, &line, &answers).unwrap();
    let removed = |p: &plan::Plan| p.effects.iter().filter(|e| matches!(e, Effect::Remove { .. })).count();
    assert!(removed(&made) > 0, "{made:#?}");
    s.fixture.advance(std::time::Duration::from_secs(50 * 60));
    let Applied::Changed { plan: now } = plan::apply(&s.host, &made, &BTreeMap::new(), "Claude", None).unwrap() else {
        panic!("more was removed than the plan showed");
    };
    assert!(removed(&now) > removed(&made), "{now:#?}");
    assert_eq!(s.read(&format!("/var/lib/moi/archive/undo/{old}/x.toml")), "x = 1\n", "nothing went");
    // the plan as it is now is one that can be applied
    assert!(matches!(
        plan::apply(&s.host, &now, &BTreeMap::new(), "Claude", None).unwrap(),
        Applied::Done { error: None, .. }
    ));
}

/// A plan says what it removes, and holds the apply to that: what gets old meanwhile is not in the yes.
#[test]
fn what_a_backup_takes_away_is_said_and_held_to() {
    let s = Server::open("plans-gone");
    s.moi(&["snapshot"]);
    let run = |days: u64| {
        let at = s.host.now() - std::time::Duration::from_secs(days * 86_400);
        format!("/mnt/storage/backups/{}_1700", &cestmoi::host::format_rfc3339(at)[..10])
    };
    // moi keeps local backups for 7 days here: the old one goes today, the other within the week
    let (old, young) = (run(9), run(5));
    for dir in [&old, &young] {
        s.write(&format!("{dir}/etc.tar.gz"), "x", 0o600);
    }
    let plan = plan::make(&s.host, &words("backup"), &BTreeMap::new()).unwrap();
    let gone = |p: &plan::Plan| -> Vec<String> {
        let of = |e: &Effect| if let Effect::Remove { path } = e { Some(path.clone()) } else { None };
        p.effects.iter().filter_map(of).filter(|path| path.starts_with("/mnt/storage/backups/2")).collect()
    };
    // its copy off the server cannot be made here, which it says at its end
    assert!(plan.error.is_none() && plan.partial.as_deref().unwrap().contains("problems found"), "{plan:#?}");
    assert_eq!(gone(&plan), [format!("{old}/etc.tar.gz"), old.clone()]);
    s.fixture.advance(std::time::Duration::from_secs(4 * 86_400));
    assert!(matches!(
        plan::apply(&s.host, &plan, &BTreeMap::new(), "Claude", None).unwrap(),
        Applied::Changed { plan: now } if gone(&now).contains(&young)
    ));
    assert_eq!(s.read(&format!("{old}/etc.tar.gz")), "x", "nothing went");
}

/// A backup is named by its minute: one planned in the minute of the last and approved in the next is the
/// same backup.
#[test]
fn a_backup_planned_in_the_minute_of_another_is_made() {
    let s = Server::open("plans-same-minute");
    s.moi(&["snapshot"]);
    s.moi(&["backup"]);
    let made = plan::make(&s.host, &words("backup"), &BTreeMap::new()).unwrap();
    s.fixture.advance(std::time::Duration::from_secs(60));
    let applied = plan::apply(&s.host, &made, &BTreeMap::new(), "Claude", None).unwrap();
    assert!(matches!(applied, Applied::Done { .. }), "{applied:#?}");
}

/// A backup that needs room takes the oldest away: the plan, whose dumps are empty, takes its run to be
/// as big as the last one, and names none of the folders it makes for itself.
#[test]
fn a_backup_s_plan_names_what_goes_for_room() {
    let s = Server::open("plans-room");
    s.moi(&["snapshot"]);
    let config = s.read("/etc/moi/moi.toml");
    let limited: Vec<String> = config
        .lines()
        .filter(|l| !l.trim_start().starts_with("max_local"))
        .map(|l| if l.trim() == "[backup]" { format!("{l}\nmax_local = \"300KB\"") } else { l.to_string() })
        .collect();
    s.write("/etc/moi/moi.toml", &limited.join("\n"), 0o644);
    let run = |days: u64| {
        let at = s.host.now() - std::time::Duration::from_secs(days * 86_400);
        format!("/mnt/storage/backups/{}_1700", &cestmoi::host::format_rfc3339(at)[..10])
    };
    for days in [3, 2] {
        s.write(&format!("{}/etc.tar.gz", run(days)), &"x".repeat(140_000), 0o600);
    }
    s.db().set_setting("offsite.last_upload", &cestmoi::host::unix_seconds(s.host.now()).to_string());
    let made = plan::make(&s.host, &words("backup"), &BTreeMap::new()).unwrap();
    let said: Vec<&String> = made.changes.iter().map(|c| &c.what).collect();
    assert!(said.iter().any(|w| w.contains(&run(3))) && !said.iter().any(|w| w.contains(&run(2))), "{said:?}");
}

/// A request that is signed with the time is signed with the real one, also in a plan made as at another.
#[test]
fn a_plan_keeps_the_real_time_beside_its_own() {
    let s = Server::open("plans-clock");
    let then = s.host.now();
    let planning = dry::DryHost::new(s.host.clone(), BTreeMap::new()).at(then);
    s.fixture.advance(std::time::Duration::from_secs(3000));
    assert_eq!(planning.now(), then);
    assert_eq!(planning.wall_clock(), s.host.now());
}

/// Whether the token may do what a run needs is tried with requests Cloudflare refuses: they change
/// nothing, so a plan neither lists them nor stops at them.
#[test]
fn a_plan_is_not_stopped_by_the_trial_of_the_token() {
    let s = Server::open("plans-token-trial");
    known(&s);
    let made = plan::make(&s.host, &words("route add seerr --name media-requests --yes"), &BTreeMap::new()).unwrap();
    // what it would send first is the tunnel this server has not got yet, and nothing before it
    let sent: Vec<&str> = made
        .effects
        .iter()
        .filter_map(|e| if let Effect::Send { to, .. } = e { Some(to.as_str()) } else { None })
        .collect();
    assert_eq!(sent.len(), 1, "{sent:#?}");
    assert!(sent[0].ends_with("/cfd_tunnel"), "{sent:#?}");
}

/// Sharing waits for a yes, so its plan does not give the address away, and shares nothing.
#[test]
fn a_plan_to_share_does_not_tell_the_link() {
    let s = Server::open("plans-context-link");
    let toml = Path::new("/etc/moi/moi.toml");
    let config = s.host.read_to_string(toml).unwrap();
    let app = "\n[app]\nenabled = true\nhostname = \"moi.example.com\"\n";
    s.host.write(toml, format!("{config}{app}").as_bytes(), 0o600).unwrap();
    let snapshot = cestmoi::cli::parse(&["snapshot"]).unwrap();
    cestmoi::cli::execute(&snapshot, std::sync::Arc::clone(&s.host), &mut Vec::new()).unwrap();
    let at = cestmoi::host::unix_seconds(s.host.now());
    for line in ["context share", "context share --new-address"] {
        let line = words(line);
        for _ in 0..2 {
            let before = cestmoi::context::link::now(&s.db());
            let made = plan::make(&s.host, &line, &BTreeMap::new()).unwrap();
            assert_eq!(made.error, None, "{}", made.output);
            assert!(made.output.contains("https://moi.example.com/context/***"), "{} {:?}", made.output, made.partial);
            assert_eq!(cestmoi::context::link::now(&s.db()), before, "a plan changed the link");
            assert_eq!(made.tier, if line.len() == 2 { "waits" } else { "write" });
            let Applied::Done { output, error, .. } =
                plan::apply(&s.host, &made, &BTreeMap::new(), "Claude", None).unwrap()
            else {
                panic!("the plan was not applied");
            };
            assert_eq!(error, None);
            let link = cestmoi::context::link::now(&s.db()).unwrap();
            assert!(output.starts_with(&link.address("https://moi.example.com")), "{output}");
            assert_eq!(link.open(at), line.len() == 2);
        }
    }
}
