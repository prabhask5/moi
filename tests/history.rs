//! History (ARCHITECTURE.md § Snapshot (History)): one commit per snapshot that changed something, with a
//! subject and body that say what changed.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use cestmoi::config::{self, Config, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::snapshot;
use cestmoi::state::StateDir;
use cestmoi::state::diff::unified;
use cestmoi::state::history::{self, Entry, History, Status};

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    config: Arc<Config>,
    state: StateDir,
    overlay: PathBuf,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let loaded = config::load(fixture.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let state = StateDir::new(loaded.config.state.dir.clone());
    Server { host: fixture.clone(), fixture, config: Arc::new(loaded.config), state, overlay }
}

impl Server {
    /// Snapshot and record, like `moi snapshot`. The clock moves a minute each time.
    fn snapshot(&self) -> Option<Entry> {
        self.state.ensure(self.host.as_ref()).unwrap();
        let db = self.state.open_db(self.host.as_ref()).unwrap();
        snapshot::run(&self.host, &self.config, &self.state, &db).unwrap();
        let commit = history::record(self.host.as_ref(), &self.state).unwrap();
        self.fixture.advance(Duration::from_secs(60));
        commit
    }

    fn history(&self) -> History {
        History::open(self.host.as_ref(), &self.state).unwrap()
    }

    fn write(&self, path: &str, text: &str) {
        self.host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    }

    fn change_container(&self, name: &str, change: impl FnOnce(&mut serde_json::Value)) {
        let mut c = Docker::new(self.host.clone()).container(name).unwrap();
        change(&mut c);
        self.fixture.set_docker(&format!("/containers/{}/json", c["Id"].as_str().unwrap()), &c.to_string());
    }
}

#[test]
fn two_snapshots_without_a_change_make_one_commit() {
    let s = server("hist-one-commit");
    let first = s.snapshot().expect("the first snapshot is always a commit");
    assert_eq!(first.subject, "initial snapshot of atlas");
    assert_eq!(first.time, "2026-11-26T17:00:00Z", "commit time is the host's clock");
    assert_eq!(first.id.len(), 40);
    assert_eq!(s.snapshot(), None);
    assert_eq!(s.snapshot(), None);
    assert_eq!(s.history().log(10).unwrap(), [first]);
}

#[test]
fn only_stable_state_is_committed() {
    let s = server("hist-ignore");
    s.snapshot();
    let state = s.state.state();
    assert_eq!(s.host.read_to_string(&state.join(".gitignore")).unwrap(), "volatile/\nCONTEXT.md\naudit.md\n");
    let (_, changes) = s.history().show("HEAD").unwrap();
    assert!(changes.iter().all(|c| c.status == Status::Added));
    assert!(
        changes.iter().all(|c| c.path.starts_with("snapshot/") || c.path == ".gitignore"),
        "volatile/ must stay out"
    );
    assert!(changes.iter().any(|c| c.path == "snapshot/files/etc/shadow"));
    // a symlink is committed as a symlink
    let link = changes.iter().find(|c| c.path == "snapshot/files/etc/localtime").unwrap();
    assert_eq!(link.new.as_deref(), Some(b"/usr/share/zoneinfo/America/New_York".as_slice()));
}

#[test]
fn editing_a_file_in_etc_is_one_commit_naming_the_file() {
    let s = server("hist-etc");
    s.snapshot();
    s.write("/etc/hosts", "127.0.0.1 localhost\n192.168.7.10 atlas\n");
    let c = s.snapshot().unwrap();
    assert_eq!(c.subject, "changed: /etc/hosts");
    assert_eq!(c.body, "M\t/etc/hosts");
    assert_eq!(c.time, "2026-11-26T17:01:00Z");
    assert_eq!(s.snapshot(), None);
}

#[test]
fn adding_a_cron_line_names_the_area_and_the_file() {
    let s = server("hist-cron");
    s.snapshot();
    let path = "/var/spool/cron/crontabs/alex";
    let old = s.host.read_to_string(Path::new(path)).unwrap();
    s.host
        .write(Path::new(path), format!("{old}30 2 * * * /home/alex/bin/weekly-note.sh --nightly\n").as_bytes(), 0o600)
        .unwrap();
    let c = s.snapshot().unwrap();
    assert_eq!(c.subject, "changed: cron, /var/spool/cron/crontabs/alex");
    assert_eq!(c.body, "M\tsnapshot/cron/user-alex.crontab\nM\t/var/spool/cron/crontabs/alex");
}

#[test]
fn a_containers_env_change_is_described_in_the_body() {
    let s = server("hist-container-env");
    s.snapshot();
    s.change_container("sonarr", |c| {
        c["Config"]["Env"].as_array_mut().unwrap().push(serde_json::json!("SONARR__LOG__LEVEL=debug"));
        c["Mounts"].as_array_mut().unwrap().pop();
    });
    let c = s.snapshot().unwrap();
    assert_eq!(c.subject, "changed: docker");
    assert_eq!(c.body, "~ container sonarr: env, mounts\nM\tsnapshot/docker/containers.json");
}

#[test]
fn containers_added_and_removed_are_listed_with_their_image() {
    let s = server("hist-container-add-remove");
    s.snapshot();
    let docker = Docker::new(s.host.clone());
    let mut list = docker.containers(true).unwrap();
    list.retain(|c| c["Names"][0] != "/watchtower");
    let mut whoami = docker.container("dozzle").unwrap();
    let id = "7".repeat(64);
    whoami["Id"] = serde_json::json!(id);
    whoami["Name"] = serde_json::json!("/whoami");
    whoami["Config"]["Image"] = serde_json::json!("traefik/whoami:v1.11");
    list.push(serde_json::json!({ "Id": id, "Names": ["/whoami"] }));
    s.fixture.set_docker("/containers/json", &serde_json::Value::Array(list).to_string());
    s.fixture.set_docker(&format!("/containers/{id}/json"), &whoami.to_string());
    let c = s.snapshot().unwrap();
    assert_eq!(c.subject, "changed: docker");
    assert_eq!(
        c.body,
        "- container watchtower (containrrr/watchtower:1.7.1)\n+ container whoami (traefik/whoami:v1.11)\n\
         M\tsnapshot/docker/compose-projects.json\nM\tsnapshot/docker/containers.json"
    );
}

#[test]
fn a_new_swarm_service_is_one_commit_describing_it() {
    let s = server("hist-service");
    s.snapshot();
    let mut services = Docker::new(s.host.clone()).services().unwrap();
    let mut new = services.iter().find(|x| x["Spec"]["Name"] == "dokploy-postgres").unwrap().clone();
    new["Spec"]["Name"] = serde_json::json!("blog-z1y2");
    services.push(new);
    s.fixture.set_docker("/services", &serde_json::Value::Array(services).to_string());
    let c = s.snapshot().unwrap();
    assert_eq!(c.subject, "changed: docker");
    assert_eq!(c.body, "+ service blog-z1y2 (postgres:16)\nM\tsnapshot/docker/services.json");
    assert_eq!(s.snapshot(), None);
}

#[test]
fn a_subject_lists_at_most_four_files() {
    let s = server("hist-many-files");
    s.snapshot();
    for n in 1..=6 {
        s.write(&format!("/etc/motd-{n}"), "hi\n");
    }
    s.host.remove_file(Path::new("/etc/motd-1")).ok();
    s.write("/etc/motd-1", "hi\n");
    let c = s.snapshot().unwrap();
    assert_eq!(c.subject, "changed: /etc/motd-1, /etc/motd-2, /etc/motd-3, /etc/motd-4 +2 files");
    assert_eq!(c.body.lines().count(), 6);
    assert!(c.body.lines().all(|l| l.starts_with("A\t/etc/motd-")));

    for n in 1..=6 {
        s.host.remove_file(Path::new(&format!("/etc/motd-{n}"))).unwrap();
    }
    let c = s.snapshot().unwrap();
    assert!(c.body.lines().all(|l| l.starts_with("D\t/etc/motd-")), "{}", c.body);
}

#[test]
fn the_owners_notes_are_versioned_too() {
    let s = server("hist-notes");
    s.snapshot();
    s.host.write(&s.state.notes(), b"# Notes\n\nThe USB disk is on the left port.\n", 0o600).unwrap();
    let c = s.snapshot().unwrap();
    assert_eq!((c.subject.as_str(), c.body.as_str()), ("changed: NOTES.md", "A\tNOTES.md"));
}

#[test]
fn log_show_and_changelog() {
    let s = server("hist-log");
    s.snapshot();
    s.write("/etc/hosts", "127.0.0.1 localhost\n");
    s.snapshot();
    s.write("/etc/motd", "welcome\n");
    s.snapshot();
    let h = s.history();
    let log = h.log(10).unwrap();
    let subjects: Vec<&str> = log.iter().map(|e| e.subject.as_str()).collect();
    assert_eq!(subjects, ["changed: /etc/motd", "changed: /etc/hosts", "initial snapshot of atlas"]);
    assert_eq!(h.log(2).unwrap().len(), 2);

    let (commit, changes) = h.show("HEAD~1").unwrap();
    assert_eq!(commit.subject, "changed: /etc/hosts");
    let paths: Vec<(&str, Status)> = changes.iter().map(|c| (c.path.as_str(), c.status)).collect();
    assert_eq!(
        paths,
        [("snapshot/files.manifest.tsv", Status::Modified), ("snapshot/files/etc/hosts", Status::Modified)]
    );
    assert_eq!(changes[1].old.as_deref(), Some(b"127.0.0.1 localhost\n127.0.1.1 atlas\n".as_slice()));
    assert_eq!(changes[1].new.as_deref(), Some(b"127.0.0.1 localhost\n".as_slice()));
    assert_eq!(h.show(&log[1].id[..10]).unwrap().0, commit, "an id prefix is a revision too");
    let err = h.show("HEAD~9").unwrap_err();
    assert_eq!(err.to_string(), "history: no such revision: HEAD~9 (see `moi log`)");

    assert_eq!(
        s.host.read_to_string(&s.state.volatile().join("changelog.txt")).unwrap(),
        // local, with the zone's name (sweep 8 of QA pass 5)
        "### 2026-11-26 12:02 EST — changed: /etc/motd\nA\t/etc/motd\n\
         ### 2026-11-26 12:01 EST — changed: /etc/hosts\nM\t/etc/hosts\n\
         ### 2026-11-26 12:00 EST — initial snapshot of atlas\n"
    );
    // and the same for a program, its times as instants: the screen's "lately" reads it
    assert_eq!(
        s.host.read_to_string(&s.state.volatile().join(cestmoi::state::history::CHANGES)).unwrap(),
        "2026-11-26T17:02:00Z\tchanged: /etc/motd\n2026-11-26T17:01:00Z\tchanged: /etc/hosts\n\
         2026-11-26T17:00:00Z\tinitial snapshot of atlas\n"
    );
    // the changelog survives the next snapshot although no collector produces it
    s.snapshot();
    assert!(s.host.exists(&s.state.volatile().join("changelog.txt")));
}

#[test]
fn the_repository_is_a_real_git_repository() {
    let s = server("hist-git-interop");
    s.snapshot();
    s.write("/etc/hosts", "127.0.0.1 localhost\n");
    s.snapshot();
    let repo = s.overlay.join("var/lib/moi/state");
    let git = |args: &[&str]| {
        std::process::Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(args)
            // nothing of the machine's own git setup may influence (or be touched by) the check
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_SYSTEM", "/dev/null")
            .env("GIT_CONFIG_COUNT", "1")
            .env("GIT_CONFIG_KEY_0", "safe.directory")
            .env("GIT_CONFIG_VALUE_0", "*")
            .output()
    };
    let Ok(log) = git(&["log", "--format=%an <%ae> %s"]) else {
        eprintln!("git is not installed: skipping the interoperability check");
        return;
    };
    assert!(log.status.success(), "{}", String::from_utf8_lossy(&log.stderr));
    assert_eq!(
        String::from_utf8_lossy(&log.stdout),
        "moi <moi@atlas> changed: /etc/hosts\nmoi <moi@atlas> initial snapshot of atlas\n"
    );
    let fsck = git(&["fsck", "--strict", "--no-dangling"]).unwrap();
    assert!(fsck.status.success(), "{}", String::from_utf8_lossy(&fsck.stderr));
    let files = git(&["ls-tree", "-r", "--name-only", "HEAD"]).unwrap();
    let files = String::from_utf8_lossy(&files.stdout).into_owned();
    assert!(files.contains("snapshot/files/etc/hosts\n") && !files.contains("volatile/"), "{files}");
}

// ------------------------------------------------------------------ unified diff

#[test]
fn unified_diff_of_a_small_change() {
    let old = "a\nb\nc\nd\ne\nf\ng\nh\n";
    let new = "a\nb\nc\nD\ne\nf\ng\nh\ni\n";
    assert_eq!(unified(old, new, 1), "@@ -3,3 +3,3 @@\n c\n-d\n+D\n e\n@@ -8,1 +8,2 @@\n h\n+i\n");
    assert_eq!(unified(old, new, 3), "@@ -1,8 +1,9 @@\n a\n b\n c\n-d\n+D\n e\n f\n g\n h\n+i\n");
    assert_eq!(unified(old, old, 3), "");
}

#[test]
fn unified_diff_of_added_and_removed_files() {
    assert_eq!(unified("", "one\ntwo\n", 3), "@@ -0,0 +1,2 @@\n+one\n+two\n");
    assert_eq!(unified("one\ntwo\n", "", 3), "@@ -1,2 +0,0 @@\n-one\n-two\n");
    assert_eq!(unified("x\n", "y\n", 3), "@@ -1,1 +1,1 @@\n-x\n+y\n");
}

#[test]
fn unified_diff_applies_cleanly() {
    // property: replaying the hunks over the old text gives the new text
    let old: Vec<String> = (0..200).map(|i| format!("line {i}")).collect();
    let mut new = old.clone();
    new.remove(150);
    new[40] = "changed".into();
    new.insert(10, "inserted".into());
    new.push("tail".into());
    let (old_text, new_text) = (old.join("\n") + "\n", new.join("\n") + "\n");
    let diff = unified(&old_text, &new_text, 2);
    let mut result: Vec<String> = Vec::new();
    let mut cursor = 0;
    for line in diff.lines() {
        if let Some(header) = line.strip_prefix("@@ -") {
            let start: usize = header.split([',', ' ']).next().unwrap().parse().unwrap();
            let count: usize = header.split([',', ' ']).nth(1).unwrap().parse().unwrap();
            let start = if count == 0 { start } else { start - 1 };
            result.extend(old[cursor..start].iter().cloned());
            cursor = start;
        } else if let Some(kept) = line.strip_prefix(' ') {
            assert_eq!(old[cursor], kept);
            result.push(kept.to_string());
            cursor += 1;
        } else if line.starts_with('-') {
            cursor += 1;
        } else if let Some(added) = line.strip_prefix('+') {
            result.push(added.to_string());
        }
    }
    result.extend(old[cursor..].iter().cloned());
    assert_eq!(result, new);
}

// ---------------------------------------------------------------- a file that changes by itself

/// 6C of QA pass 6. Seen on a real server: a snapshot about every 15 minutes, all day, that said
/// only "changed: <an app's file it writes while it runs>", each one a line in "lately" and now and
/// then a new state bundle off-site. A file that changed in three snapshots in a row, with nothing
/// else and no command in between, changes by itself: from the fourth on its copy is in the volatile
/// tree, and no entry is made (the daemon uploads the bundle only after an entry:
/// `daemon::jobs::snapshot`). A command in between records it again, once; the audit names it; and
/// `moi audit --forget` takes it back.
#[test]
fn a_file_that_changes_in_four_snapshots_with_nothing_else_leaves_the_history() {
    const FILE: &str = "/opt/services/cloudflared/config.yml";
    let s = server("hist-by-itself");
    let state = s.state.state();
    let kept = |tree: &str| s.host.read_to_string(&state.join(format!("{tree}/files{FILE}"))).ok();
    let capture = || {
        s.state.ensure(s.host.as_ref()).unwrap();
        let db = s.state.open_db(s.host.as_ref()).unwrap();
        let masker = cestmoi::redact::Masker::default();
        let (_, commit) = snapshot::capture(&s.host, &s.config, &s.state, &db, &masker).unwrap();
        s.fixture.advance(Duration::from_secs(900));
        commit
    };
    capture().expect("the first snapshot");
    for round in 1..=3 {
        s.write(FILE, &format!("# written by the app, round {round}\n"));
        let commit = capture().expect("recorded, as any change is");
        assert_eq!(commit.subject, format!("changed: {FILE}"));
    }
    // the fourth change in a row: out of the history, and still kept
    s.write(FILE, "# written by the app, round 4\n");
    assert_eq!(capture(), None);
    assert_eq!(kept("volatile").as_deref(), Some("# written by the app, round 4\n"));
    assert_eq!(kept("snapshot").as_deref(), Some("# written by the app, round 3\n"), "what the history holds stays");
    let manifest = s.host.read_to_string(&state.join("snapshot/files.manifest.tsv")).unwrap();
    assert_eq!(manifest.lines().filter(|l| l.split('\t').nth(3) == Some(FILE)).count(), 1);
    s.write(FILE, "# written by the app, round 5\n");
    assert_eq!(capture(), None);
    // taken out is a change, with why and the way back
    let moved: Vec<(String, String, String)> = s
        .host
        .changes()
        .since(0)
        .into_iter()
        .filter(|c| c.what.starts_with("the history of "))
        .map(|c| (c.what, c.why, c.undo.unwrap_or_default()))
        .collect();
    assert_eq!(
        moved,
        [(
            format!("the history of {FILE}"),
            "it changed by itself in 3 snapshots in a row with nothing else".to_string(),
            format!("`moi audit --forget {FILE}`")
        )]
    );
    // anything else that changes is recorded as before, without it: it is in no entry, alone or not
    s.write(FILE, "# written by the app, round 6\n");
    s.write("/etc/hosts", "127.0.0.1 localhost\n192.168.7.10 atlas\n");
    let other = capture().expect("the other file");
    assert_eq!(other.subject, "changed: /etc/hosts");
    assert!(!other.body.contains(FILE), "{other:?}");
    // … and neither after a command that has nothing to do with it
    let db = s.state.open_db(s.host.as_ref()).unwrap();
    let mut change = cestmoi::talk::Change::new(cestmoi::talk::Place::Server, "a card in Homepage", "asked for");
    change.by = "moi route edit".to_string();
    cestmoi::talk::store(&db, s.host.now(), &[change]).unwrap();
    drop(db);
    s.fixture.advance(Duration::from_secs(60));
    s.write(FILE, "# written by the app, round 6 and a half\n");
    assert_eq!(capture(), None);

    // the audit names it, with the command that takes it back
    let audit = |args: &[&str]| {
        let mut out = Vec::new();
        let _ = cestmoi::cli::execute(&cestmoi::cli::parse(args).unwrap(), s.host.clone(), &mut out);
        String::from_utf8(out).unwrap().split_whitespace().collect::<Vec<_>>().join(" ")
    };
    audit(&["audit"]);
    // what is as it should be is in the full report
    let said = s.host.read_to_string(&state.join("audit.md")).unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains(&format!(
            "changes by itself (in 3 snapshots in a row, or 3 times in 7 days, each time with nothing else and no command before it), so its changes are out of the history and the backup holds it as before: `{FILE}`"
        )),
        "{said}"
    );
    assert!(said.contains(&format!("`moi audit --forget {FILE}`")), "{said}");

    // a command of the owner's that names the file: what it holds then is recorded
    let db = s.state.open_db(s.host.as_ref()).unwrap();
    let mut change =
        cestmoi::talk::Change::new(cestmoi::talk::Place::Server, format!("the tunnel's rules in {FILE}"), "asked for");
    change.by = "moi route add".to_string();
    cestmoi::talk::store(&db, s.host.now(), &[change]).unwrap();
    drop(db);
    s.fixture.advance(Duration::from_secs(60));
    s.write(FILE, "# written by a command\n");
    assert_eq!(capture().expect("recorded").subject, format!("changed: {FILE}"));
    assert_eq!(kept("snapshot").as_deref(), Some("# written by a command\n"));
    assert_eq!(kept("volatile"), None);
    // … and by itself again afterwards
    s.write(FILE, "# written by the app, round 7\n");
    assert_eq!(capture(), None);

    // taken back: its changes are entries again
    let said = audit(&["audit", "--forget", FILE]);
    assert!(
        said.starts_with(&format!("in the history again from the next snapshot on: {FILE} What changed")),
        "{said}"
    );
    assert_eq!(capture().expect("what it holds now").subject, format!("changed: {FILE}"));
    s.write(FILE, "# written by the app, round 8\n");
    assert_eq!(capture().expect("recorded again").subject, format!("changed: {FILE}"));
}

/// A file somebody edits now and then is not one that changes by itself: two changes in a week are
/// neither "in a row" nor three in seven days, and neither are changes that come with something else.
#[test]
fn a_file_edited_now_and_then_or_together_with_something_else_stays_in_the_history() {
    const FILE: &str = "/opt/services/cloudflared/config.yml";
    let s = server("hist-not-by-itself");
    s.snapshot();
    for round in 1..=5 {
        s.write(FILE, &format!("# edited by hand, day {round}\n"));
        assert!(s.snapshot().is_some(), "round {round}");
        s.fixture.advance(Duration::from_secs(4 * 86_400));
    }
    for round in 1..=5 {
        s.write(FILE, &format!("# edited with its container, {round}\n"));
        s.change_container("cloudflared", |c| c["Config"]["Env"] = serde_json::json!([format!("ROUND={round}")]));
        assert!(s.snapshot().is_some(), "round {round}");
    }
}

/// Seen on a real server: files an app rewrites once a day (an indexer's definitions, a list of
/// releases) were an entry every day, and never "in a row". A file that changed alone three times in
/// seven days, each time with no command in the hour before, changes by itself too; a change within
/// the hour after a command does not count, and neither does a file in moi's own directory.
#[test]
fn a_file_an_app_rewrites_once_a_day_leaves_the_history_after_three_days() {
    const FILE: &str = "/opt/services/cloudflared/config.yml";
    let s = server("hist-once-a-day");
    let state = s.state.state();
    let day = Duration::from_secs(86_400);
    s.snapshot();
    // a command of the owner's, then the file within the hour: that change is the command's
    let db = s.state.open_db(s.host.as_ref()).unwrap();
    let mut change = cestmoi::talk::Change::new(cestmoi::talk::Place::Server, "the tunnel's rules", "asked for");
    change.by = "moi route add".to_string();
    cestmoi::talk::store(&db, s.host.now(), &[change]).unwrap();
    drop(db);
    s.fixture.advance(Duration::from_secs(600));
    s.snapshot();
    s.fixture.advance(Duration::from_secs(1800));
    s.write(FILE, "# written after the command\n");
    assert!(s.snapshot().is_some());
    // three days, once a day: each an entry, as any change is
    for round in 1..=3 {
        s.fixture.advance(day);
        s.write(FILE, &format!("# written by the app, day {round}\n"));
        assert_eq!(s.snapshot().expect("recorded").subject, format!("changed: {FILE}"), "day {round}");
    }
    let moved = s.host.changes().since(0).into_iter().find(|c| c.what == format!("the history of {FILE}")).unwrap();
    let (why, undo) = (moved.why, moved.undo.unwrap_or_default());
    assert_eq!(why, "it changed by itself 3 times in 7 days with nothing else");
    assert_eq!(undo, format!("`moi audit --forget {FILE}`"));
    // the fourth day: out of the history, and still kept
    s.fixture.advance(day);
    s.write(FILE, "# written by the app, day 4\n");
    assert_eq!(s.snapshot(), None);
    let kept = |tree: &str| s.host.read_to_string(&state.join(format!("{tree}/files{FILE}"))).ok();
    assert_eq!(kept("volatile").as_deref(), Some("# written by the app, day 4\n"));
    assert_eq!(kept("snapshot").as_deref(), Some("# written by the app, day 3\n"));
    // moi's own configuration, changed as often: every change of it stays an entry
    const OWN: &str = "/etc/moi/rules.v4";
    for round in 1..=5 {
        s.fixture.advance(day);
        s.write(OWN, &format!("# rules, day {round}\n"));
        let entry = s.snapshot().unwrap_or_else(|| panic!("day {round}"));
        assert!(entry.body.contains(OWN), "{entry:?}");
    }
}

/// Seen on a real server, the day after the release that learnt which files change by themselves:
/// files an app rewrites once a day were entries again, because the count began with that release.
/// The history holds what changed before: the first snapshot of a moi that has not looked at it
/// counts the entries of the last seven days in which a file changed alone, with no command in the
/// hour before, so a file that did so three times is out of the history at its next change, not
/// three days later.
#[test]
fn what_changed_alone_before_this_moi_was_installed_counts_from_the_history() {
    const FILE: &str = "/opt/services/cloudflared/config.yml";
    let s = server("hist-learnt-from-before");
    let state = s.state.state();
    let day = Duration::from_secs(86_400);
    s.snapshot();
    for round in 1..=3 {
        s.fixture.advance(day);
        s.write(FILE, &format!("# written by the app, day {round}\n"));
        assert_eq!(s.snapshot().expect("recorded").subject, format!("changed: {FILE}"), "day {round}");
    }
    // a file changed with a command in the hour before, three times: those were the command's
    const EDITED: &str = "/opt/services/cloudflared/docker-compose.yml";
    let before = s.host.read_to_string(Path::new(EDITED)).unwrap();
    for round in 1..=3 {
        s.fixture.advance(Duration::from_secs(7200));
        let db = s.state.open_db(s.host.as_ref()).unwrap();
        let mut change = cestmoi::talk::Change::new(cestmoi::talk::Place::Server, "the tunnel's rules", "asked for");
        change.by = "moi route add".to_string();
        cestmoi::talk::store(&db, s.host.now(), &[change]).unwrap();
        drop(db);
        s.fixture.advance(Duration::from_secs(600));
        s.write(EDITED, &format!("{before}# edited, {round}\n"));
        assert!(s.snapshot().is_some(), "round {round}");
    }
    // the moi of before knew nothing of it: no count, and no word that it looked at the history
    let db = s.state.open_db(s.host.as_ref()).unwrap();
    db.conn().execute("DELETE FROM self_changing", []).unwrap();
    db.conn().execute("DELETE FROM changes WHERE what LIKE 'the history of %'", []).unwrap();
    db.unset_setting("snapshot.learnt_from_history");
    drop(db);
    s.host.changes().take();
    // the next day the app writes its file again: no entry, and the move is said once, with its undo
    s.fixture.advance(day);
    s.write(FILE, "# written by the app, day 4\n");
    assert_eq!(s.snapshot(), None);
    let kept = |tree: &str| s.host.read_to_string(&state.join(format!("{tree}/files{FILE}"))).ok();
    assert_eq!(kept("volatile").as_deref(), Some("# written by the app, day 4\n"));
    assert_eq!(kept("snapshot").as_deref(), Some("# written by the app, day 3\n"));
    let moved: Vec<_> =
        s.host.changes().since(0).into_iter().filter(|c| c.what.starts_with("the history of ")).collect();
    assert_eq!(moved.len(), 1, "{moved:?}");
    assert_eq!(moved[0].what, format!("the history of {FILE}"));
    assert_eq!(moved[0].why, "it changed by itself 3 times in 7 days with nothing else");
    assert_eq!(moved[0].undo.as_deref(), Some(format!("`moi audit --forget {FILE}`").as_str()));
    // the file a command changed is an entry as before
    s.fixture.advance(day);
    s.write(EDITED, &format!("{before}# edited by hand\n"));
    assert_eq!(s.snapshot().expect("recorded").subject, format!("changed: {EDITED}"));
}

/// Seen on a real server: an app's `lockfile` in its configuration folder was among the changes of
/// a snapshot. A lock says that a program runs, not how the server is set up: none is recorded,
/// whatever it holds. A file that pins versions (`flake.lock`) is configuration and stays.
#[test]
fn a_lock_file_is_never_recorded() {
    let s = server("hist-lockfile");
    let state = s.state.state();
    s.host.create_dir_all(Path::new("/opt/services/cloudflared/qBittorrent"), 0o755).unwrap();
    for name in ["lockfile", ".lock", "app.lck", "flake.lock", "settings.conf"] {
        s.write(&format!("/opt/services/cloudflared/qBittorrent/{name}"), "1\n");
    }
    s.snapshot();
    let recorded =
        |name: &str| s.host.exists(&state.join(format!("snapshot/files/opt/services/cloudflared/qBittorrent/{name}")));
    assert!(recorded("settings.conf") && recorded("flake.lock"));
    for lock in ["lockfile", ".lock", "app.lck"] {
        assert!(!recorded(lock), "{lock}");
    }
    let manifest = s.host.read_to_string(&state.join("snapshot/files.manifest.tsv")).unwrap();
    assert!(!manifest.contains("lockfile"), "{manifest}");
    // and a change of it is no entry
    s.fixture.advance(Duration::from_secs(900));
    s.write("/opt/services/cloudflared/qBittorrent/lockfile", "2\n");
    assert_eq!(s.snapshot(), None);
}

/// The files a cron job, a unit or a script of theirs names are recorded wherever they are, and
/// that way left out nothing: a script that removes an app's stale `lockfile` had the lock itself
/// recorded, and a job that writes a log had the log. Both go by the one list now.
#[test]
fn a_lock_file_a_script_names_is_never_recorded() {
    let s = server("hist-lockfile-named");
    let state = s.state.state();
    let dir = "/opt/yams/config/qbittorrent/qBittorrent";
    s.host.create_dir_all(Path::new(dir), 0o755).unwrap();
    s.write(&format!("{dir}/lockfile"), "4242\nqbittorrent\natlas\n");
    s.write(&format!("{dir}/watch.log"), "started\n");
    s.write("/opt/scripts/unstick.sh", &format!("#!/bin/sh\nrm -f {dir}/lockfile\ndate >> {dir}/watch.log\n"));
    s.write("/etc/cron.d/unstick", "*/5 * * * * root /opt/scripts/unstick.sh\n");
    s.snapshot();
    let recorded = |path: &str| s.host.exists(&state.join(format!("snapshot/files{path}")));
    assert!(recorded("/opt/scripts/unstick.sh"), "the script itself is configuration");
    assert!(!recorded(&format!("{dir}/lockfile")));
    assert!(!recorded(&format!("{dir}/watch.log")));
    let listed = s.host.read_to_string(&state.join("snapshot/scripts/referenced.txt")).unwrap();
    assert!(listed.contains("/opt/scripts/unstick.sh") && !listed.contains("lockfile"), "{listed}");
    // the app starts again and writes its lock: no entry
    s.fixture.advance(Duration::from_secs(900));
    s.write(&format!("{dir}/lockfile"), "5151\nqbittorrent\natlas\n");
    s.write(&format!("{dir}/watch.log"), "started\nstarted\n");
    assert_eq!(s.snapshot(), None);
}

/// A lock file an earlier moi recorded leaves the history with the first snapshot that leaves it
/// out. That is no change of the server: it makes no entry by itself, and the subject of the next
/// real change does not name it (its list of files says that it went).
#[test]
fn a_lock_file_recorded_before_leaves_without_an_entry() {
    let s = server("hist-lockfile-before");
    let state = s.state.state();
    let dir = "/opt/yams/config/qbittorrent/qBittorrent";
    s.host.create_dir_all(Path::new(dir), 0o755).unwrap();
    s.write(&format!("{dir}/lockfile"), "4242\n");
    s.snapshot();
    // as an earlier moi left it: the lock in the history
    let held = state.join(format!("snapshot/files{dir}/lockfile"));
    s.host.create_dir_all(held.parent().unwrap(), 0o700).unwrap();
    s.host.write(&held, b"4242\n", 0o600).unwrap();
    let before = history::record(s.host.as_ref(), &s.state).unwrap().expect("the earlier moi's entry");
    assert!(before.subject.contains("lockfile"), "{}", before.subject);
    // this moi's first snapshot takes it out, and says nothing
    s.fixture.advance(Duration::from_secs(900));
    assert_eq!(s.snapshot(), None);
    assert!(!s.host.exists(&held));
    assert_eq!(s.snapshot(), None, "and none the time after");
    // the next real change is an entry that names what changed, and not the lock
    s.write("/etc/hosts", "127.0.0.1 localhost atlas\n");
    let entry = s.snapshot().expect("recorded");
    assert_eq!(entry.subject, "changed: /etc/hosts");
    // what the entry holds is the whole truth: the lock left the history with it
    assert!(entry.body.contains(&format!("D\t{dir}/lockfile")), "{}", entry.body);
    assert_eq!(s.snapshot(), None);
}
