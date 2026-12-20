//! `moi monitors sync` against Uptime Kuma's socket API (ARCHITECTURE.md § Monitors): locally against an
//! in-memory stand-in, in the CI integration job against real Kuma servers (the ignored tests).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::monitors::kuma::Kuma;
use cestmoi::monitors::socket::Session;
use cestmoi::monitors::{self, inventory};
use cestmoi::state::StateDir;
use common::fake_kuma::FakeKuma;
use serde_json::{Value, json};

const USER: &str = "FAKE-kuma_username-value";
const PASSWORD: &str = "FAKE-kuma_password-value";
const KUMA_DB: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    kuma: FakeKuma,
    overlay: PathBuf,
}

/// The atlas fixture with a fake Kuma that has what the fixture's `kuma.db` has.
fn server(test: &str, version: &str) -> Server {
    let overlay: PathBuf = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let kuma = FakeKuma::new(version, USER, PASSWORD);
    kuma.seed(&inventory::read(fixture.as_ref(), KUMA_DB).unwrap());
    kuma.serve(&fixture);
    Server { host: fixture.clone(), fixture, kuma, overlay }
}

impl Server {
    fn edit_config(&self, edit: impl FnOnce(String) -> String) {
        let path = Path::new("/etc/moi/moi.toml");
        let text = edit(self.host.read_to_string(path).unwrap());
        self.host.write(path, text.as_bytes(), 0o644).unwrap();
    }

    /// (exit code, stdout or the error) of an in-process `moi …`.
    fn moi(&self, args: &[&str]) -> (u8, String) {
        moi(&self.host, args)
    }

    fn bindings(&self) -> Vec<monitors::Binding> {
        monitors::bindings(&StateDir::new("/var/lib/moi").open_db(self.host.as_ref()).unwrap()).unwrap()
    }

    /// Take a container off the machine.
    fn remove_container(&self, name: &str) {
        self.remove_containers(&[name]);
    }

    /// Take these containers off the machine.
    fn remove_containers(&self, names: &[&str]) {
        let list: Value = serde_json::from_slice(
            &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
        )
        .unwrap();
        let kept: Vec<&Value> = list
            .as_array()
            .unwrap()
            .iter()
            .filter(|c| !names.iter().any(|n| c["Names"][0] == format!("/{n}").as_str()))
            .collect();
        self.fixture.set_docker("/containers/json", &json!(kept).to_string());
    }
}

fn moi(host: &Arc<dyn Host>, args: &[&str]) -> (u8, String) {
    let mut out = Vec::new();
    match cli::execute(&cli::parse(args).unwrap(), host.clone(), &mut out) {
        Ok(()) => (0, String::from_utf8(out).unwrap()),
        Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
        Err(e) => (e.exit_code(), e.to_string()),
    }
}

// ------------------------------------------------------------------ the socket session

/// Kuma 2 sends `info` before it listens for anything (`await sendInfo(socket)` comes first in its
/// `connection` handler) and drops what arrives earlier: an event sent right after the join was never
/// answered ("no answer to `needSetup`", seen against a real Kuma 2.5.13 in the integration runs).
/// moi waits for `info` before it asks anything.
#[test]
fn kuma_is_asked_nothing_before_it_listens() {
    let s = server("sync-listens", "2.5.13");
    s.kuma.state().handlers_after_info = true;
    let mut kuma = Kuma::connect(&s.host, "http://uptime.home").unwrap();
    assert!(!kuma.needs_setup().unwrap());
    kuma.login(USER, PASSWORD).unwrap();
}

#[test]
fn a_session_joins_answers_pings_and_keeps_what_the_server_emits() {
    let s = server("sync-session", "1.23.17");
    let mut session = Session::connect(&s.host, "http://uptime.home/").unwrap();
    // the server greets with `info`; an event that never comes is an error after a few polls, each
    // of which the fake answers with a ping that must be answered
    assert_eq!(session.event("info").unwrap()["serverTimezone"], "UTC");
    assert_eq!(session.emit("needSetup", &[]).unwrap(), json!(false));
    assert!(session.event_within("neverSent", 3).unwrap_err().contains("never sent `neverSent`"));
    let pings = s.kuma.state().pings_sent;
    let pongs = s.kuma.state().pongs;
    assert!(pings >= 3 && pongs == pings, "{pings} pings, {pongs} pongs");
    // acknowledgements are matched to their events
    assert_eq!(session.emit("getTags", &[]).unwrap()["msg"], "You are not logged in.");
    assert_eq!(session.emit("needSetup", &[]).unwrap(), json!(false));
    drop(session);
    // something that is not Kuma
    s.fixture.set_http(Arc::new(|_, _| b"HTTP/1.1 200 OK\r\nContent-Length: 13\r\n\r\n<html></html>".to_vec()));
    assert!(Session::connect(&s.host, "http://uptime.home").unwrap_err().starts_with("not a socket.io server"));
    s.fixture.set_http(Arc::new(|_, _| b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n".to_vec()));
    assert!(
        Kuma::connect(&s.host, "http://uptime.home")
            .unwrap_err()
            .starts_with("cannot reach Uptime Kuma at http://uptime.home: HTTP 502")
    );
}

#[test]
fn login_reads_the_version_and_the_inventory_matches_the_database() {
    let s = server("sync-login", "1.23.17");
    let mut kuma = Kuma::connect(&s.host, "http://uptime.home").unwrap();
    assert!(!kuma.needs_setup().unwrap());
    assert_eq!(kuma.login(USER, "wrong").unwrap_err(), "login failed: Incorrect username or password.");
    kuma.login(USER, PASSWORD).unwrap();
    assert_eq!(kuma.version, "1.23.17");
    // the live inventory says what the read-only one says (minus heartbeats and the file's path)
    let live = kuma.inventory().unwrap();
    let mut local = inventory::read(s.host.as_ref(), KUMA_DB).unwrap();
    local.db.clear();
    local.monitors.iter_mut().for_each(|m| (m.last_status, m.last_beat) = (None, None));
    assert_eq!(live.monitors.len(), 21);
    assert_eq!(live.monitors, local.monitors);
    assert_eq!((live.notifications, live.tags), (local.notifications, local.tags));
    // the password is not in what the fake logged, nor does the client ever put it in a URL
    assert!(!format!("{:?}", s.kuma.state().events).contains(PASSWORD));

    s.kuma.state().two_factor = true;
    let mut again = Kuma::connect(&s.host, "http://uptime.home").unwrap();
    assert!(again.login(USER, PASSWORD).unwrap_err().contains("two-factor authentication"));
}

// ------------------------------------------------------------------ sync

/// The owner key of moi's monitor of AdGuard Home.
const ADGUARD: &str = "adguard:dns";

/// The monitors of the fixture's Kuma that are in the way of one of moi's, in the order they are asked about.
/// The owner's "Dokploy", "Homepage" and "Outline" are not: moi makes no docker monitors.
const IN_THE_WAY: [&str; 5] =
    ["Server Resources", "Server Storage", "Server Internal Services", "Server Backup", "AdGuard DNS"];

/// The line that says what a sync came to: the last one before the summary of the changes.
fn report(out: &str) -> &str {
    out.split("\nWhat changed in this run").next().unwrap_or_default().trim_end().lines().last().unwrap_or_default()
}

/// The output with the summary's wrapped lines joined again, to look for one change in it.
fn unwrapped(out: &str) -> String {
    out.replace("\n      ", " ")
}

impl Server {
    /// The owner keeps every monitor that is in the way: the first sync of most tests.
    fn synced(test: &str, version: &str) -> Self {
        let s = server(test, version);
        for _ in IN_THE_WAY {
            s.fixture.answer("k");
        }
        let (code, out) = s.moi(&["monitors", "sync"]);
        assert_eq!((code, report(&out)), (0, "6 created, 5 kept as yours"), "{out}");
        s
    }

    /// The owner keeps every monitor that is in the way but AdGuard's, which moi's replaces: a monitor
    /// of moi's that ends when a container is removed (since 0.9.14 the only one).
    fn synced_with_adguard(test: &str) -> Self {
        let s = server(test, "1.23.17");
        for name in IN_THE_WAY {
            s.fixture.answer(if name == "AdGuard DNS" { "r" } else { "k" });
        }
        let (code, out) = s.moi(&["monitors", "sync"]);
        assert_eq!((code, report(&out)), (0, "6 created, 1 replaced, 4 kept as yours"), "{out}");
        s.mine(ADGUARD);
        s
    }

    fn db(&self) -> cestmoi::state::db::Db {
        StateDir::new("/var/lib/moi").open_db(self.host.as_ref()).unwrap()
    }

    /// The monitor moi made for an owner key, as Kuma has it.
    fn mine(&self, owner: &str) -> Value {
        let state = self.kuma.state();
        let mut found =
            state.monitors.values().filter(|m| m["description"] == format!("Managed by moi ({owner})").as_str());
        let monitor = found.next().unwrap_or_else(|| panic!("no monitor for {owner}")).clone();
        assert!(found.next().is_none(), "two monitors for {owner}");
        monitor
    }

    fn id_of(&self, owner: &str) -> i64 {
        self.mine(owner)["id"].as_i64().unwrap()
    }

    fn nothing_to_do(&self) {
        let before = self.kuma.changes();
        let (code, out) = self.moi(&["monitors", "sync"]);
        assert_eq!((code, out.as_str()), (0, "nothing to do: every monitor of moi's is as moi wants it\n"));
        assert_eq!(self.kuma.changes(), before, "and nothing was sent that changes Kuma");
    }
}

fn the_first_sync_and_the_second(test: &str, version: &str) {
    let s = server(test, version);
    let before: Vec<Value> = s.kuma.state().monitors.values().cloned().collect();
    // replace the first one asked about, keep the others
    s.fixture.answer("r");
    for _ in &IN_THE_WAY[1..] {
        s.fixture.answer("");
    }
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(report(&out), "5 created, 1 replaced, 4 kept as yours", "{out}");
    assert_eq!(s.fixture.asked().len(), 5);
    let first = &s.fixture.asked()[0];
    assert!(first.trim_start().starts_with("The monitor \"Server Resources\" in Uptime Kuma\n"), "{first}");
    assert!(first.contains("  1. Keep it as yours (Enter)\n  2. Replace it with moi's\n"), "{first}");
    // every change is said with why, in the summary at the end
    let said = unwrapped(&out);
    assert!(said.contains("- monitor \"Server Resources\": a push monitor somebody made → deleted; moi's \"Server Resources\" in its place; because you said replace it"), "{said}");
    assert!(
        said.contains(
            "- monitor \"AdGuard DNS\": not moi's, never asked about → tagged `manual`: yours; because you said keep it"
        ),
        "{said}"
    );
    assert!(said.contains("the old one is in /var/lib/moi/archive/kuma/"), "{said}");
    assert!(!out.contains("FAKE"), "no push token is printed: {out}");

    // the replaced one is gone, after its whole description went to the archive; moi's stands in its place
    assert!(!s.kuma.state().monitors.contains_key(&1));
    let archive = Path::new("/var/lib/moi/archive/kuma");
    let copies: Vec<String> = s.host.read_dir(archive).unwrap().into_iter().collect();
    assert_eq!(copies.iter().filter(|name| name.ends_with("-1-Server_Resources.json")).count(), 1, "{copies:?}");
    assert_eq!(copies.iter().filter(|name| name.starts_with("export-")).count(), 1, "the copy of everything, once");
    let resources = s.mine("check:resources");
    assert_eq!(
        (&resources["name"], &resources["type"], &resources["interval"]),
        (&json!("Server Resources"), &json!("push"), &json!(360))
    );
    assert_eq!(s.kuma.tags_of(resources["id"].as_i64().unwrap()), ["moi"]);
    assert_eq!(resources["pushToken"].as_str().map(str::len), Some(32));
    assert_ne!(resources["pushToken"], "FAKEresourcesTok01");
    assert_eq!(resources["notificationIDList"], json!({ "1": true }), "the notifications of [monitors.kuma]");
    // the kept ones are exactly as they were, with the tag that says so, and moi's push monitors stand beside them
    for monitor in before.iter().filter(|m| m["id"] != 1) {
        let id = monitor["id"].as_i64().unwrap();
        assert_eq!(s.kuma.state().monitors.get(&id), Some(monitor), "{}", monitor["name"]);
        let kept = IN_THE_WAY.contains(&monitor["name"].as_str().unwrap());
        assert_eq!(s.kuma.tags_of(id).contains(&"manual".to_string()), kept, "{}", monitor["name"]);
    }
    assert_eq!(s.kuma.state().monitors.values().filter(|m| m["name"] == "Server Backup").count(), 2);
    // what the owner keeps, moi makes none for
    assert!(!s.kuma.state().monitors.values().any(|m| m["description"] == "Managed by moi (adguard:dns)"));
    // moi makes no docker monitors, and none for a swarm service: Server Internal Services covers them
    // all (moi 0.9.14)
    assert!(!s.kuma.state().monitors.values().any(|m| m["type"] == "docker"));
    assert!(!s.kuma.state().monitors.values().any(|m| {
        let described = m["description"].as_str().unwrap_or_default();
        described.contains("(container:") || described.contains("(service:")
    }));
    if version.starts_with('2') {
        assert_eq!(resources["conditions"], json!([]));
    }
    // what moi remembers: the id and the token of each
    let bindings = s.bindings();
    assert_eq!(bindings.len(), 6);
    let bound = bindings.iter().find(|b| b.owner == "check:resources").unwrap();
    assert_eq!(
        (bound.kuma_id, bound.push_token.as_deref()),
        (resources["id"].as_i64(), resources["pushToken"].as_str())
    );

    // everything a second time: nothing to do, nothing asked
    s.nothing_to_do();
    assert_eq!(s.fixture.asked().len(), 5);
    // and pushes arrive at moi's own monitor
    let (code, out) = s.moi(&["check", "resources", "--push"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.kuma.state().pushes.len(), 1);
    assert!(s.kuma.state().pushes[0].starts_with(resources["pushToken"].as_str().unwrap()));
}

#[test]
fn the_first_sync_makes_mois_monitors_after_asking_and_the_second_has_nothing_to_do() {
    the_first_sync_and_the_second("sync-first", "1.23.17");
}

#[test]
fn a_2x_kuma_is_synced_the_same_way_with_the_fields_it_requires() {
    the_first_sync_and_the_second("sync-kuma2", "2.0.2");
}

#[test]
fn with_nobody_to_ask_nothing_happens_to_a_monitor_that_is_not_mois() {
    for (test, args) in
        [("sync-nobody", vec!["monitors", "sync"]), ("sync-nobody-json", vec!["monitors", "sync", "--json"])]
    {
        let s = server(test, "1.23.17");
        let before: Vec<Value> = s.kuma.state().monitors.values().cloned().collect();
        let (code, out) = s.moi(&args);
        assert_eq!(code, 0, "{out}");
        // 2 are in nobody's way; nothing is made where a question is open, not even a push monitor
        let made = s.kuma.state().monitors.len() - before.len();
        assert_eq!(made, 2, "{out}");
        for monitor in &before {
            let id = monitor["id"].as_i64().unwrap();
            assert_eq!(s.kuma.state().monitors.get(&id), Some(monitor));
            assert!(s.kuma.tags_of(id).iter().all(|tag| tag == "public"), "{}", monitor["name"]);
        }
        assert_eq!(s.kuma.state().monitors.values().filter(|m| m["name"] == "Server Backup").count(), 1);
        if args.contains(&"--json") {
            let v: Value = serde_json::from_str(&out).unwrap();
            assert_eq!(s.fixture.asked(), Vec::<String>::new(), "a machine is not asked");
            assert_eq!((v["changes"].as_u64(), v["questions"].as_array().map(Vec::len)), (Some(2), Some(5)));
            assert_eq!(v["result"]["created"], 2);
            assert_eq!(v["kuma"], "1.23.17");
        } else {
            assert!(out.contains("not asked: \"Server Backup\" (push) is not moi's and has the name moi's would have: replace it with moi's monitor for the backup, or keep it as yours? Nothing is made for it until `moi monitors sync` at a terminal has asked you.\n"), "{out}");
            assert_eq!(report(&out), "2 created");
        }
    }
}

#[test]
fn an_empty_moi_db_finds_every_monitor_again_and_creates_none() {
    let s = Server::synced("sync-found-again", "1.23.17");
    let remembered = s.bindings();
    let tokens = |s: &Server| -> Vec<(String, Option<String>)> {
        s.bindings().into_iter().map(|b| (b.owner, b.push_token)).collect()
    };
    let had = tokens(&s);
    // the state directory is lost; Kuma's data is in place
    std::fs::remove_file(s.overlay.join("var/lib/moi/moi.db")).unwrap();
    assert_eq!(s.bindings(), []);
    let changes = s.kuma.changes();
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, out.as_str()), (0, "nothing to do: every monitor of moi's is as moi wants it\n"));
    let after: Vec<String> = s.kuma.changes()[changes.len()..].to_vec();
    assert_eq!(after, Vec::<String>::new(), "nothing is created, changed or asked");
    assert_eq!(s.bindings().len(), remembered.len());
    assert_eq!(tokens(&s), had, "every push token is the one the server uses now");
    assert_eq!(
        s.bindings().iter().map(|b| b.kuma_id).collect::<Vec<_>>(),
        remembered.iter().map(|b| b.kuma_id).collect::<Vec<_>>()
    );
}

#[test]
fn a_monitor_of_mois_is_put_right_in_place_and_keeps_what_the_owner_gave_it() {
    let s = Server::synced("sync-update", "1.23.17");
    let id = s.id_of("freshness:snapshot");
    let token = s.mine("freshness:snapshot")["pushToken"].clone();
    {
        let mut state = s.kuma.state();
        let monitor = state.monitors.get_mut(&id).unwrap();
        // the owner renamed it, changed its interval, took its notification away, and put it in a group
        monitor["name"] = json!("snapshot (mine)");
        monitor["interval"] = json!(120);
        monitor["notificationIDList"] = json!({});
        monitor["parent"] = json!(77);
        monitor["resendInterval"] = json!(5);
        state.tags.push(json!({ "id": 60, "name": "public", "color": "#000" }));
        state.monitor_tags.push((60, id));
    }
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    // what it was, what it is, and why, for each setting put right; the name the owner gave it in
    // Uptime Kuma is the owner's choice, kept (nobody at a terminal: noted once)
    let said = unwrapped(&out);
    assert!(
        said.contains("- monitor \"snapshot (mine)\": interval 120, resend 5, notifications none → interval 93600, resend 0, notifications Email; because moi's monitors expect a report every 93600 seconds"),
        "{said}"
    );
    assert!(said.contains("Uptime Kuma tells you once when it goes down"), "{said}");
    assert!(said.contains("moi's monitors alert where you chose in `moi init`: Email"), "{said}");
    assert!(
        said.contains("- the name of the monitor of the snapshot: \"Server Snapshot\" → \"snapshot (mine)\", yours; because you renamed it in Uptime Kuma: moi keeps your name; undo: `moi monitors rename \"snapshot (mine)\" --default`"),
        "{said}"
    );
    assert_eq!(report(&out), "1 updated");
    let now = s.mine("freshness:snapshot");
    assert_eq!(now["id"], id, "the same monitor: its history and its place on a status page stay");
    assert_eq!(now["pushToken"], token, "the token never changes");
    assert_eq!(
        (&now["name"], &now["interval"], &now["notificationIDList"]),
        (&json!("snapshot (mine)"), &json!(93_600), &json!({ "1": true }))
    );
    assert_eq!(now["parent"], json!(77), "what the table does not name stays");
    // 5S of QA pass 5: when Kuma tells again is moi's, as when it tells first (sweep 7)
    assert_eq!(
        (&now["resendInterval"], &now["retryInterval"], &now["maxretries"]),
        (&json!(0), &json!(93_600), &json!(0))
    );
    assert!(s.kuma.tags_of(id).contains(&"public".to_string()));
    let changes = s.kuma.changes();
    assert!(changes.last().unwrap().starts_with("editMonitor "), "{:?}", changes.last());
    assert!(!changes.iter().any(|event| event.starts_with("deleteMonitor ")), "never deleted and made again");
    s.nothing_to_do();
    // both names in the list
    let (_, list) = s.moi(&["monitors", "list"]);
    assert!(list.lines().any(|l| l.starts_with("snapshot (mine) (moi's name: Server Snapshot)")), "{list}");
    let (_, json) = s.moi(&["monitors", "list", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    let row = v["monitors"].as_array().unwrap().iter().find(|m| m["id"] == id).unwrap().clone();
    assert_eq!(row["default_name"], "Server Snapshot", "{row}");

    // renamed by the owner through moi: in place, by what it is for, and a name of another of moi's is refused
    let other =
        v["monitors"].as_array().unwrap().iter().find(|m| m["whose"] == "moi" && m["id"] != id).unwrap()["name"]
            .as_str()
            .unwrap()
            .to_string();
    let (code, out) = s.moi(&["monitors", "rename", "snapshot", &other.to_uppercase().replace(' ', "  ")]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("is the name of moi's monitor of") && out.contains("nothing was changed"), "{out}");
    let notified = s.mine("freshness:snapshot")["notificationIDList"].clone();
    assert!(notified.as_object().is_some_and(|n| !n.is_empty()), "{notified}");
    let (code, out) = s.moi(&["monitors", "rename", "snapshot", "Nightly snapshot"]);
    assert_eq!(code, 0, "{out}");
    // T of QA pass 3: the rename's edit keeps where its alerts go
    assert_eq!(s.mine("freshness:snapshot")["notificationIDList"], notified);
    assert!(out.contains("The monitor of the snapshot is called \"Nightly snapshot\" now."), "{out}");
    assert_eq!(
        (&s.mine("freshness:snapshot")["name"], &s.mine("freshness:snapshot")["id"]),
        (&json!("Nightly snapshot"), &json!(id))
    );
    // one change, in Uptime Kuma, with the rename's undo: never an edit by hand (Q of QA pass 3)
    let (_, log) = s.moi(&["log", "Nightly snapshot"]);
    assert!(log.contains("you named it \"Nightly snapshot\" with `moi monitors rename`"), "{log}");
    assert!(log.contains("undo: `moi monitors rename \"Nightly snapshot\" --default`"), "{log}");
    assert!(!log.contains("in Uptime Kuma, Edit") && !log.contains("the name moi keeps"), "{log}");
    assert_eq!(log.matches(" changed ").count(), 1, "{log}");
    s.nothing_to_do();
    // and back to moi's own name
    let (code, out) = s.moi(&["monitors", "rename", "Nightly snapshot", "--default"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.mine("freshness:snapshot")["name"], json!("Server Snapshot"));
    let (_, log) = s.moi(&["log", "Server Snapshot"]);
    assert!(log.contains("undo: `moi monitors rename \"Server Snapshot\" \"Nightly snapshot\"`"), "{log}");
    // 5Q of QA pass 5: the reason is the command's, never the sync's; a monitor is named, not numbered
    let log = log.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(log.contains("because you gave it moi's own name back with `moi monitors rename --default`"), "{log}");
    assert!(!log.contains("moi names its monitors itself") && !log.contains("monitors manual 1"), "{log}");
    s.nothing_to_do();
    // at a terminal a name changed in Uptime Kuma is asked about; a no gives it moi's name again
    s.kuma.state().monitors.get_mut(&id).unwrap()["name"] = json!("snap");
    s.fixture.answer("n");
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked().last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        asked
            .contains("Now: you renamed the monitor of the snapshot in Uptime Kuma: moi named it \"Server Snapshot\"."),
        "{asked}"
    );
    assert!(asked.ends_with("Keep \"snap\" as its name? [Y/n]"), "{asked}");
    assert_eq!(s.mine("freshness:snapshot")["name"], json!("Server Snapshot"));
    // 4Q of QA pass 4: a name goes with its monitor. Deleted in Uptime Kuma, the one moi makes in its
    // place has moi's name, and the log says why with the rename that gives it back
    let (code, out) = s.moi(&["monitors", "rename", "snapshot", "Nightly snapshot"]);
    assert_eq!(code, 0, "{out}");
    let named = s.mine("freshness:snapshot")["id"].as_i64().unwrap();
    // moi's own name finds it too, as `monitors list` shows it beside the owner's
    let (_, out) = s.moi(&["monitors", "manual", "Server Snapshot"]);
    assert!(out.contains("\"Nightly snapshot\" is a push monitor"), "found by moi's name: {out}");
    let (code, out) = s.moi(&["monitors", "rename", "Server Snapshot", "Nightly snapshot 2"]);
    assert_eq!(code, 0, "{out}");
    let (code, out) = s.moi(&["monitors", "rename", "Server Snapshot", "Nightly snapshot"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.mine("freshness:snapshot")["id"], json!(named));
    s.kuma.state().monitors.remove(&named);
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 created"), "{out}");
    assert_eq!(s.mine("freshness:snapshot")["name"], json!("Server Snapshot"));
    let (_, log) = s.moi(&["log", "Nightly snapshot"]);
    let log = log.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(log.contains("the monitor you named was deleted in Uptime Kuma"), "{log}");
    assert!(log.contains("undo: `moi monitors rename \"Server Snapshot\" \"Nightly snapshot\"`"), "{log}");
    s.nothing_to_do();
}

#[test]
fn paused_by_the_owner_stays_paused_and_a_deleted_monitor_comes_back_with_its_token() {
    let s = Server::synced("sync-paused-deleted", "1.23.17");
    let storage = s.id_of("check:storage");
    s.kuma.state().monitors.get_mut(&storage).unwrap()["active"] = json!(false);
    s.nothing_to_do();
    assert_eq!(s.mine("check:storage")["active"], false);
    // deleted by the owner: made again, and what pushes to it goes on pushing to the token it knows
    let updates = s.mine("freshness:snapshot");
    s.kuma.state().monitors.remove(&updates["id"].as_i64().unwrap());
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 created"), "{out}");
    let again = s.mine("freshness:snapshot");
    assert_ne!(again["id"], updates["id"]);
    assert_eq!(again["pushToken"], updates["pushToken"]);
    s.nothing_to_do();
}

#[test]
fn created_monitors_go_into_the_configured_group_which_is_created_once() {
    let s = server("sync-group", "1.23.17");
    s.edit_config(|t| t.replace("[monitors.kuma]\n", "[monitors.kuma]\ngroup = \"atlas\"\n"));
    assert_eq!(s.moi(&["monitors", "sync"]).0, 0);
    let group = s.kuma.monitor_named("atlas").unwrap();
    assert_eq!(group["type"], "group");
    assert_eq!(s.kuma.state().monitors.values().filter(|m| m["type"] == "group").count(), 1);
    assert_eq!(s.mine("freshness:snapshot")["parent"], group["id"]);
    // what somebody else made stays where it is
    assert_eq!(s.kuma.monitor_named("Server Resources").unwrap()["parent"], Value::Null);
}

// ------------------------------------------------------------------ what is gone

const FIVE_MINUTES: std::time::Duration = std::time::Duration::from_secs(300);

#[test]
fn a_container_that_is_gone_is_paused_resumed_when_it_is_back_and_deleted_after_seven_days() {
    let s = Server::synced_with_adguard("sync-gone");
    // just booted: a container that is missing waits ten minutes (P of QA pass 3: one up for longer pauses at once)
    s.host.write(Path::new("/proc/uptime"), b"120.00 100.00\n", 0o444).unwrap();
    let id = s.id_of(ADGUARD);
    s.remove_container("adguard");
    // just gone: not a word, and the same five minutes later
    s.nothing_to_do();
    s.fixture.advance(FIVE_MINUTES);
    s.nothing_to_do();
    // Docker does not answer: neither "gone" nor "back", for any container
    s.fixture.advance(FIVE_MINUTES);
    s.fixture.set_docker("/containers/json", "{\"message\": \"cannot connect to the Docker daemon\"");
    s.nothing_to_do();
    s.remove_container("adguard");
    // seen missing for ten minutes
    s.fixture.advance(FIVE_MINUTES);
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        unwrapped(&out).contains(
            "- monitor \"AdGuard DNS\": watching → paused; because AdGuard Home is gone: the monitor is paused, not deleted"
        ),
        "{out}"
    );
    assert_eq!(report(&out), "1 paused");
    assert_eq!(s.mine(ADGUARD)["active"], false);
    assert_eq!(s.kuma.changes().last().unwrap(), &format!("pauseMonitor {id}"));
    s.nothing_to_do();

    // back before the seven days: resumed, the same monitor
    s.fixture.set_docker(
        "/containers/json",
        &String::from_utf8(std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap())
            .unwrap(),
    );
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 resumed"), "{out}");
    assert_eq!((s.id_of(ADGUARD), &s.mine(ADGUARD)["active"]), (id, &json!(true)));
    s.nothing_to_do();

    // gone for good: seven days of looking, less the last looks
    s.remove_container("adguard");
    s.nothing_to_do();
    s.fixture.advance(FIVE_MINUTES);
    s.nothing_to_do();
    s.fixture.advance(FIVE_MINUTES);
    assert_eq!(report(&s.moi(&["monitors", "sync"]).1), "1 paused");
    s.db()
        .conn()
        .execute("UPDATE monitor_absences SET total = ?1 WHERE owner = 'adguard:dns'", [7 * 86_400 - 300])
        .unwrap();
    s.nothing_to_do();
    // a boot in between: the ten minutes start again, whatever is written down
    s.host.write(Path::new("/proc/sys/kernel/random/boot_id"), b"another-boot\n", 0o444).unwrap();
    s.fixture.advance(FIVE_MINUTES);
    s.nothing_to_do();
    s.fixture.advance(FIVE_MINUTES);
    s.nothing_to_do();
    s.fixture.advance(FIVE_MINUTES);
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        unwrapped(&out).contains(
            "- monitor \"AdGuard DNS\": paused → gone; because you removed AdGuard Home: it has not been on this server for 7 days of moi looking"
        ),
        "{out}"
    );
    assert_eq!(report(&out), "1 deleted");
    assert!(!s.kuma.state().monitors.contains_key(&id));
    assert!(!s.bindings().iter().any(|b| b.owner == ADGUARD));
    // (the first is the owner's AdGuard DNS, which moi's replaced in the first sync)
    let deleted: Vec<String> = s.kuma.changes().into_iter().filter(|e| e.starts_with("deleteMonitor")).collect();
    assert_eq!(deleted[1..], [format!("deleteMonitor {id}")], "and nothing else, ever");
    s.nothing_to_do();
}

#[test]
fn a_paused_monitor_of_a_container_that_is_gone_is_asked_about_at_a_terminal_and_waits_unless_told() {
    let s = Server::synced_with_adguard("sync-gone-asked");
    // just booted: a container that is missing waits ten minutes (P of QA pass 3: one up for longer pauses at once)
    s.host.write(Path::new("/proc/uptime"), b"120.00 100.00\n", 0o444).unwrap();
    let id = s.id_of(ADGUARD);
    // 08:21 on Dec 11 in atlas's zone (New York)
    s.fixture.set_now(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_796_995_260));
    s.remove_container("adguard");
    s.nothing_to_do();
    for _ in 0..2 {
        s.fixture.advance(FIVE_MINUTES);
        let (_, out) = s.moi(&["monitors", "sync"]);
        if report(&out) == "1 paused" {
            break;
        }
    }
    assert_eq!(s.mine(ADGUARD)["active"], false);
    // `moi status` says when it is deleted
    let (_, status) = s.moi(&["status"]);
    let line = status.lines().find(|l| l.contains("the monitor of AdGuard Home")).unwrap_or_else(|| panic!("{status}"));
    assert!(line.contains("is paused while AdGuard Home is gone; moi deletes it on Dec 18 "), "{line}");
    assert!(
        line.ends_with("unless AdGuard Home is back (`moi monitors sync` or `moi doctor` at a terminal asks whether to delete it now)"),
        "{line}"
    );
    // without a terminal nothing is asked, and nothing changes
    s.nothing_to_do();
    assert_eq!(s.fixture.asked().len(), IN_THE_WAY.len());
    // at a terminal it is asked; Enter waits for the seven days
    s.fixture.answer("");
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, out.as_str()), (0, "nothing to do: every monitor of moi's is as moi wants it\n"));
    let asked = s.fixture.asked();
    let question = asked.last().unwrap();
    assert!(question.trim_start().starts_with("The monitor \"AdGuard DNS\" in Uptime Kuma\n"), "{question}");
    assert!(
        question.contains("AdGuard Home has been gone since 08:21 EST. Delete its monitor now (its history goes), or wait until 7 days are up (Dec 18)?"),
        "{question}"
    );
    assert!(s.kuma.state().monitors.contains_key(&id), "Enter keeps it");
    // a yes deletes it now
    s.fixture.answer("y");
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 deleted"), "{out}");
    assert!(
        unwrapped(&out).contains("because you said AdGuard Home is gone for good, so there is nothing to wait for"),
        "{out}"
    );
    assert!(!s.kuma.state().monitors.contains_key(&id));
    assert!(!s.bindings().iter().any(|b| b.owner == ADGUARD));
}

/// moi 0.9.14: moi makes no docker monitors (Server Internal Services covers every container and swarm
/// service). The docker and service monitors moi made before are deleted by the next sync, once, each
/// a change in `moi log` with why and an undo that says there is none, their settings kept in the
/// archive first; one the owner made manual is not moi's, and stays as it is, manual.
#[test]
fn mois_docker_and_service_monitors_of_before_are_deleted_once_and_a_manual_one_stays() {
    let s = Server::synced("sync-retired", "1.23.17");
    let tag = |name: &str| {
        s.kuma.state().tags.iter().find(|t| t["name"] == name).unwrap_or_else(|| panic!("no tag {name}"))["id"]
            .as_i64()
            .unwrap()
    };
    let (moi, manual) = (tag("moi"), tag("manual"));
    for (id, name, kind, owner, tag) in [
        (901, "Docker: Jellyfin", "docker", "container:jellyfin", moi),
        (902, "Docker: Dokploy", "push", "service:dokploy", moi),
        (903, "Docker: Sonarr", "docker", "container:sonarr", manual),
    ] {
        let mut state = s.kuma.state();
        state.monitors.insert(
            id,
            json!({ "id": id, "name": name, "type": kind, "active": true, "interval": 60, "maxretries": 1,
                "docker_container": owner.strip_prefix("container:"), "description": monitors::description(owner),
                "notificationIDList": { "1": true } }),
        );
        state.monitor_tags.push((tag, id));
    }
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "2 deleted"), "{out}");
    let said = unwrapped(&out);
    assert!(
        said.contains("- monitor \"Docker: Jellyfin\": watching → gone; because moi no longer makes docker monitors: Server Internal Services covers this container"),
        "{said}"
    );
    assert!(
        said.contains("- monitor \"Docker: Dokploy\": watching → gone; because moi no longer makes docker monitors: Server Internal Services covers this service"),
        "{said}"
    );
    let deleted: Vec<String> = s.kuma.changes().into_iter().filter(|e| e.starts_with("deleteMonitor")).collect();
    assert_eq!(deleted, ["deleteMonitor 901", "deleteMonitor 902"]);
    // the manual one is the owner's: untouched, and still manual
    assert!(s.kuma.state().monitors.contains_key(&903));
    assert_eq!(s.kuma.tags_of(903), ["manual"]);
    // their settings, in the archive
    let archive = Path::new("/var/lib/moi/archive/kuma");
    let copies: Vec<String> = s.host.read_dir(archive).unwrap().into_iter().collect();
    for name in ["-901-Docker__Jellyfin.json", "-902-Docker__Dokploy.json"] {
        let copy = copies.iter().find(|c| c.ends_with(name)).unwrap_or_else(|| panic!("{name}: {copies:?}"));
        let text = s.host.read_to_string(&archive.join(copy)).unwrap();
        assert!(text.contains("Managed by moi ("), "{text}");
    }
    // in `moi log`: the change, why, and an undo that says there is none
    let (_, log) = s.moi(&["log", "Docker: Jellyfin"]);
    let log = log.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        log.contains("moi no longer makes docker monitors: Server Internal Services covers this container"),
        "{log}"
    );
    assert!(log.contains("undo: none: moi no longer makes this kind of monitor;"), "{log}");
    assert!(log.contains("/var/lib/moi/archive/kuma/"), "{log}");
    // once: the next sync has nothing to do
    s.nothing_to_do();
    assert!(s.kuma.state().monitors.contains_key(&903));
}

#[test]
fn what_the_daemon_changes_in_kuma_is_recorded_under_its_job() {
    let s = Server::synced("sync-daemon-record", "1.23.17");
    let id = s.id_of("check:storage");
    s.kuma.state().monitors.get_mut(&id).unwrap()["interval"] = json!(300);
    let config = cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
        .unwrap()
        .config;
    let state = StateDir::new("/var/lib/moi");
    let job = "the daemon's job monitors";
    let kept = {
        let _by = cestmoi::talk::by(job);
        monitors::keep_in_sync(&s.host, &config, &state, &s.db(), true).unwrap()
    };
    assert_eq!(kept.report.map(|r| r.updated), Some(1));
    // what `moi log` keeps: the change, why, and that the daemon's job made it
    let changes = s.host.changes().take_by(job);
    assert_eq!(changes.len(), 1, "{changes:?}");
    let change = &changes[0];
    assert_eq!(
        (change.place, change.what.as_str(), change.by.as_str()),
        (cestmoi::talk::Place::Kuma, "monitor \"Server Storage\"", job)
    );
    assert_eq!((change.before.as_deref(), change.after.as_deref()), (Some("interval 300"), Some("interval 360")));
    assert!(change.why.starts_with("moi's monitors expect a report every 360 seconds"), "{}", change.why);
}

/// M of QA pass 3: what the configuration switches off is paused, not deleted with its history; `moi
/// status` says it waits for a yes, and only a yes at a terminal deletes it.
#[test]
fn what_the_configuration_turns_off_is_paused_and_deleted_only_after_a_yes() {
    let s = Server::synced("sync-off", "1.23.17");
    let drill = s.id_of("backup:drill");
    s.edit_config(|t| t.replace("[backup]\n", "[backup]\ndrill = \"off\"\n"));
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        unwrapped(&out).contains(
            "- monitor \"Server Backup Drill\": watching → paused; because the backup drill is switched off: the monitor is paused, not deleted, so it keeps its history"
        ),
        "{out}"
    );
    assert_eq!(report(&out), "1 paused");
    assert_eq!(s.mine("backup:drill")["active"], false);
    s.nothing_to_do();
    let (_, status) = s.moi(&["status"]);
    assert!(
        status.contains("the monitor of the backup drill is paused while the backup drill is switched off; moi deletes it only after your yes"),
        "{status}"
    );
    // Enter keeps it; a yes deletes it
    s.fixture.answer("");
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.kuma.state().monitors.contains_key(&drill), "Enter keeps it");
    s.fixture.answer("y");
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 deleted"), "{out}");
    assert!(
        unwrapped(&out).contains("because you said yes to deleting it at a terminal: the backup drill is switched off"),
        "{out}"
    );
    assert!(!s.kuma.state().monitors.contains_key(&drill));
    assert!(!s.bindings().iter().any(|b| b.owner == "backup:drill"));
    s.nothing_to_do();
}

// ------------------------------------------------------------------ failures

#[test]
fn a_step_that_fails_is_reported_and_the_others_still_happen() {
    let s = server("sync-failure", "1.23.17");
    s.kuma.state().refuse_name = Some("Server Snapshot".to_string());
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 1);
    assert!(
        out.contains("failed: Server Snapshot: cannot create monitor \"Server Snapshot\": database is locked\n"),
        "{out}"
    );
    // the report's last line, then what changed in the run
    assert!(
        out.split("\nWhat changed in this run").next().unwrap().trim_end().ends_with("1 created, 1 failed"),
        "{out}"
    );
    assert!(
        !s.bindings().iter().any(|b| b.owner == "freshness:snapshot"),
        "nothing is remembered of a monitor that does not exist"
    );
    // the next sync finishes the job
    s.kuma.state().refuse_name = None;
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 created"));
}

#[test]
fn a_monitor_is_not_made_twice_because_an_answer_was_lost() {
    let s = server("sync-lost-answer", "1.23.17");
    s.edit_config(|t| t.replace("[backup]\n", "[backup]\ndrill = \"off\"\n"));
    // Kuma makes the monitor, and its answer never arrives
    s.kuma.state().lose_answer = Some("add".to_string());
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("failed: Server Snapshot: "), "{out}");
    let made: Vec<Value> =
        s.kuma.state().monitors.values().filter(|m| m["name"] == "Server Snapshot").cloned().collect();
    assert_eq!(made.len(), 1, "it exists, without its tag");
    assert_eq!(s.kuma.tags_of(made[0]["id"].as_i64().unwrap()), Vec::<String>::new());
    // the next run looks before it creates: the one that is there is finished
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        unwrapped(&out).contains("- monitor \"Server Snapshot\": without moi's tag → tagged `moi`: moi's;"),
        "{out}"
    );
    assert!(
        unwrapped(&out)
            .contains("because an earlier run made it and lost Uptime Kuma's answer before it could mark it as moi's"),
        "{out}"
    );
    assert_eq!(s.kuma.state().monitors.values().filter(|m| m["name"] == "Server Snapshot").count(), 1);
    let snapshot = s.mine("freshness:snapshot");
    assert_eq!(snapshot["id"], made[0]["id"]);
    assert_eq!(s.kuma.tags_of(snapshot["id"].as_i64().unwrap()), ["moi"]);
    let bound = s.bindings().into_iter().find(|b| b.owner == "freshness:snapshot").unwrap();
    assert_eq!(bound.push_token.as_deref(), snapshot["pushToken"].as_str());
    let (_, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(report(&out), "nothing to do: every monitor of moi's is as moi wants it");
    assert_eq!(s.kuma.state().monitors.values().filter(|m| m["name"] == "Server Snapshot").count(), 1);
    // without that mark, a monitor that only carries the description is somebody's, and asked about
    let s = server("sync-not-lost", "1.23.17");
    s.edit_config(|t| t.replace("[backup]\n", "[backup]\ndrill = \"off\"\n"));
    s.kuma.state().monitors.insert(900, json!({ "id": 900, "name": "Server Snapshot", "type": "push", "active": true, "interval": 60, "description": "Managed by moi (freshness:snapshot)" }));
    let (_, out) = s.moi(&["monitors", "sync"]);
    assert!(
        out.contains("not asked: \"Server Snapshot\" (push) is not moi's and has the name moi's would have"),
        "{out}"
    );
    assert_eq!(s.kuma.tags_of(900), Vec::<String>::new());
    assert_eq!(s.kuma.state().monitors.values().filter(|m| m["name"] == "Server Snapshot").count(), 1);
}

// ------------------------------------------------------------------ taking over, and giving back

#[test]
fn the_owner_takes_a_monitor_over_and_gives_it_back() {
    let s = Server::synced_with_adguard("sync-manual");
    let id = s.id_of(ADGUARD);
    let (code, out) = s.moi(&["monitors", "manual", "AdGuard DNS"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("\"AdGuard DNS\" is yours now (tag `manual`): moi no longer changes it"), "{out}");
    assert_eq!(s.kuma.tags_of(id), ["manual"], "moi's tag goes, `manual` comes");
    assert_eq!(s.kuma.state().monitors[&id]["description"], "Managed by moi (adguard:dns)", "the description stays");
    assert!(!s.bindings().iter().any(|b| b.owner == ADGUARD));
    // moi stops changing it, and makes none for AdGuard Home
    s.kuma.state().monitors.get_mut(&id).unwrap()["interval"] = json!(300);
    s.nothing_to_do();
    // not twice
    let (code, err) = s.moi(&["monitors", "manual", &id.to_string()]);
    assert_eq!(
        (code, err.as_str()),
        (
            2,
            "\"AdGuard DNS\" is not a monitor of moi's: it is yours already, and moi does not change it. `moi monitors list` shows whose each monitor is"
        )
    );

    // the way back, by its id: moi's again, and the next sync puts it right with its history
    let (code, out) = s.moi(&["monitors", "managed", &id.to_string()]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("\"AdGuard DNS\" is moi's again, for AdGuard Home"), "{out}");
    assert!(unwrapped(&out).contains("- monitor \"AdGuard DNS\": yours (tag `manual`) → moi's again, for AdGuard Home (tag `moi`); because you ran `moi monitors managed"), "{out}");
    assert_eq!(s.kuma.tags_of(id), ["moi"]);
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 updated"), "{out}");
    assert_eq!((s.id_of(ADGUARD), &s.mine(ADGUARD)["interval"]), (id, &json!(60)));

    // a push monitor that moi feeds is not handed over
    let (code, err) = s.moi(&["monitors", "manual", "Server Snapshot"]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("\"Server Snapshot\" is a push monitor: only moi sends it reports (from the snapshot)"),
        "{err}"
    );
    // one the owner kept and gives back without a key of moi's is somebody's again: asked about
    let s = Server::synced("sync-manual-kept", "1.23.17");
    let (code, out) = s.moi(&["monitors", "managed", "AdGuard DNS"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.starts_with("\"AdGuard DNS\" no longer has the tag `manual`. moi did not make it"), "{out}");
    let (_, out) = s.moi(&["monitors", "sync"]);
    assert!(out.starts_with("not asked: \"AdGuard DNS\" (dns) is not moi's and "), "{out}");
    // at a terminal it is asked about, by its name
    s.fixture.answer("k");
    let (_, out) = s.moi(&["monitors", "sync"]);
    let asked = s.fixture.asked();
    assert!(
        asked.last().unwrap().trim_start().starts_with("The monitor \"AdGuard DNS\" in Uptime Kuma\n"),
        "{asked:#?}"
    );
    assert_eq!(report(&out), "1 kept as yours", "{out}");
    // errors that say what to do
    let (code, err) = s.moi(&["monitors", "managed", "Notes"]);
    assert_eq!(
        (code, err.as_str()),
        (
            2,
            "\"Notes\" does not have the tag `manual`, so there is nothing to give back to moi. `moi monitors list` shows whose each monitor is"
        )
    );
    let (code, err) = s.moi(&["monitors", "manual", "No such"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("Uptime Kuma has no monitor \"No such\""), "{err}");
}

#[test]
fn a_name_two_monitors_have_is_asked_about() {
    let s = Server::synced("sync-manual-twice", "1.23.17");
    // "Server Backup" is the owner's and moi's
    let mine = s.id_of("check:backup");
    let (code, err) = s.moi(&["monitors", "managed", "Server Backup"]);
    assert_eq!(code, 2);
    assert!(err.starts_with("2 monitors are named \"Server Backup\": say which by its id (4, "), "{err}");
    // at a terminal, the one is chosen from a list
    s.fixture.answer("1");
    let (code, out) = s.moi(&["monitors", "managed", "Server Backup"]);
    let asked = s.fixture.asked();
    assert!(
        asked.last().unwrap().trim_start().starts_with("Uptime Kuma has 2 monitors named \"Server Backup\"\n"),
        "{asked:?}"
    );
    assert!(asked.last().unwrap().contains("  1. id 4: a push monitor (Enter)\n"), "{asked:?}");
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.kuma.tags_of(4), Vec::<String>::new());
    assert_eq!(s.kuma.tags_of(mine), ["moi"]);
}

// ------------------------------------------------------------------ the login

#[test]
fn sync_says_what_it_needs_when_it_cannot_log_in() {
    let s = server("sync-errors", "1.23.17");
    s.edit_config(|t| t.replace("username = \"secret:kuma_username\"\n", ""));
    let (code, err) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 2);
    assert!(
        err.starts_with("changing monitors needs an Uptime Kuma login: `moi init monitors` on this server, at a terminal, asks for it"),
        "{err}"
    );
    assert_eq!(s.moi(&["monitors", "sync", "--dry-run"]).0, 0, "the plan still works");

    let s = server("sync-errors-password", "1.23.17");
    s.kuma.state().users[0].1 = "changed".to_string();
    assert_eq!(s.moi(&["monitors", "sync"]), (2, "login failed: Incorrect username or password.".to_string()));
    assert_eq!(s.kuma.changes(), Vec::<String>::new());
    assert_eq!(s.bindings(), [], "nothing is bound when nothing could be checked");
}

#[test]
fn sync_asks_for_a_login_that_is_missing_or_refused_and_keeps_the_one_that_works() {
    // none in the configuration: asked for, tried, and both files filled in
    let s = server("sync-asks-missing", "1.23.17");
    s.edit_config(|t| {
        t.replace("username = \"secret:kuma_username\"\n", "").replace("password = \"secret:kuma_password\"\n", "")
    });
    for answer in [USER, "FAKE-wrong", USER, PASSWORD] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    let flat = |q: &str| q.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        flat(&asked[0]).starts_with(
            "Your Uptime Kuma login Now: moi has no Uptime Kuma login yet, and changing monitors needs one."
        ),
        "{asked:?}"
    );
    assert!(
        flat(&asked[2]).starts_with(
            "Your Uptime Kuma login Now: Uptime Kuma refused the login typed: login failed: Incorrect username or password. It is"
        ),
        "{asked:?}"
    );
    assert_eq!(s.fixture.asked_secret().len(), 2, "passwords are not shown");
    let config = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(
        config.contains(
            "[monitors.kuma]\nusername = \"FAKE-kuma_username-value\"\npassword = \"secret:kuma_password\"\n"
        ),
        "{config}"
    );
    // and the next run needs nobody
    assert_eq!(s.moi(&["monitors", "sync"]).0, 0);
    assert!(
        s.fixture.asked()[asked.len()..].iter().all(|q| q.trim_start().starts_with("The monitor \"")),
        "only the monitors in the way are asked about again"
    );

    // one that Kuma refuses now: replaced
    let s = server("sync-asks-refused", "1.23.17");
    s.kuma.state().users[0].1 = "FAKE-changed".to_string();
    s.fixture.answer(USER);
    s.fixture.answer("FAKE-changed");
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        flat(&s.fixture.asked()[0]).starts_with("Your Uptime Kuma login Now: Uptime Kuma refuses the login moi has"),
        "{:?}",
        s.fixture.asked()
    );
    let secrets = s.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert!(secrets.contains("kuma_password = \"FAKE-changed\""), "stored in place of the old one");

    // another user than the one in moi.toml: replaced there
    let s = server("sync-asks-other-user", "1.23.17");
    s.edit_config(|t| t.replace("username = \"secret:kuma_username\"\n", "username = \"FAKE-old\"\n"));
    s.fixture.answer(USER);
    s.fixture.answer(PASSWORD);
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    let config = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(config.contains(&format!("username = \"{USER}\"\n")) && !config.contains("FAKE-old"), "{config}");
}

#[test]
fn sharing_the_context_is_announced_on_the_freshness_monitor() {
    let s = server("sync-share-notify", "1.23.17");
    assert_eq!(s.moi(&["monitors", "sync"]).0, 0);
    let token = s.mine("freshness:snapshot")["pushToken"].as_str().unwrap().to_string();
    // the fake Kuma is the whole network here: it does not know the bucket, so the upload fails after
    // nothing was announced — a share that did not happen is not announced
    let (code, _) = s.moi(&["context", "share"]);
    assert_ne!(code, 0);
    assert!(s.kuma.state().pushes.is_empty());
    // announce directly what the command announces
    let db = s.db();
    let config = cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
        .unwrap()
        .config;
    monitors::push(&s.host, &config, &db, "freshness:snapshot", "up", "context shared, expires 2026-11-26 18:00 UTC")
        .unwrap();
    assert_eq!(s.kuma.state().pushes, [format!("{token} up context shared, expires 2026-11-26 18:00 UTC")]);
    assert_eq!(
        monitors::push(&s.host, &config, &db, "boot:verify", "up", "x").unwrap_err(),
        "not pushed: no monitor for boot:verify yet (`moi monitors sync` makes it)"
    );
}

// ------------------------------------------------------------------ against real Uptime Kuma servers (CI)

/// Forward the fixture's network to the real one: only the integration job does this, against the
/// service containers it started.
fn real_network() -> cestmoi::host::HttpHandler {
    Arc::new(|authority, raw| {
        use std::io::{Read, Write};
        let mut stream = std::net::TcpStream::connect(authority).unwrap();
        stream.write_all(raw).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        response
    })
}

/// The whole life of moi's monitors on a real Kuma: a fresh server gets its first user, a person makes
/// two monitors, then moi syncs (create, both tags, a dns monitor), syncs again (nothing), finds
/// everything again without `moi.db`, updates in place, pauses, resumes and deletes; after every step
/// Kuma itself says what it has.
fn against_a_real_kuma(test: &str, url: &str) {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    fixture.set_http(real_network());
    fixture.set_now(std::time::SystemTime::now());
    let host: Arc<dyn Host> = fixture.clone();
    let s = Server { host: host.clone(), fixture, kuma: FakeKuma::new("unused", "", ""), overlay };
    let (user, password) = ("moi-it", "FAKE-Kuma-passw0rd-for-CI!");
    s.edit_config(|t| {
        t.replace("url = \"http://uptime.home\"", &format!("url = \"{url}\""))
            .replace("notifications = [\"Email\"]", "notifications = []")
    });
    let secrets = Path::new("/etc/moi/secrets.toml");
    let text = host.read_to_string(secrets).unwrap().replace(USER, user).replace(PASSWORD, password);
    host.write(secrets, text.as_bytes(), 0o600).unwrap();

    let login = || {
        let mut kuma = Kuma::connect(&host, url).unwrap();
        kuma.login(user, password).unwrap();
        kuma
    };
    // a fresh Kuma has no user yet
    let mut first = Kuma::connect(&host, url).unwrap();
    assert!(first.needs_setup().unwrap(), "a fresh Kuma asks for its first user");
    first.setup(user, password).unwrap();
    drop(first);
    let mut human = login();
    eprintln!("Uptime Kuma {}", human.version);
    assert!(!human.version.is_empty(), "the version is known after login");
    // what a human set up before moi arrived: the storage monitor (same name moi wants) and one of their own
    assert!(human.inventory().unwrap().monitors.is_empty(), "a fresh Kuma has no monitors");
    human.add_monitor(json!({ "type": "push", "name": "Server Storage", "interval": 300, "pushToken": "FAKEhumanStorageToken00000000001" })).unwrap();
    human.add_monitor(json!({ "type": "push", "name": "Made by a human", "interval": 120, "pushToken": "FAKEhumanOwnMonitorToken00000002" })).unwrap();
    // one session looks at Kuma all the way through: Kuma lets a user log in only so often in a minute
    let mut watch = human;
    let human_made = |kuma: &mut Kuma| -> Vec<monitors::KumaMonitor> {
        let tokens = ["FAKEhumanStorageToken00000000001", "FAKEhumanOwnMonitorToken00000002"];
        kuma.refresh()
            .unwrap()
            .monitors
            .into_iter()
            .filter(|m| m.push_token.as_deref().is_some_and(|token| tokens.contains(&token)))
            .collect()
    };
    let before = human_made(&mut watch);
    assert_eq!(before.len(), 2);
    assert_eq!(
        before[0].push_token.as_deref(),
        Some("FAKEhumanStorageToken00000000001"),
        "Kuma keeps the token it was given"
    );

    // ---- first sync: the person keeps the monitor with moi's name; moi makes all of its own
    s.fixture.answer("k");
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(report(&out), "7 created, 1 kept as yours", "{out}");
    let live = watch.refresh().unwrap();
    let strip = |monitors: Vec<monitors::KumaMonitor>| -> Vec<monitors::KumaMonitor> {
        monitors.into_iter().map(|m| monitors::KumaMonitor { tags: Vec::new(), ..m }).collect()
    };
    assert_eq!(strip(human_made(&mut watch)), strip(before.clone()), "monitors made by a person are untouched");
    let of = |live: &monitors::Inventory, owner: &str| {
        let mut found = live.monitors.iter().filter(|m| m.owner_key() == Some(owner));
        let monitor = found.next().unwrap_or_else(|| panic!("{owner} missing in Kuma")).clone();
        assert!(found.next().is_none(), "two monitors for {owner}");
        monitor
    };
    // both tags
    assert_eq!(live.monitors.iter().find(|m| m.id == before[0].id).unwrap().tags, ["manual"]);
    assert_eq!(live.monitors.iter().find(|m| m.id == before[1].id).unwrap().tags, Vec::<String>::new());
    let resources = of(&live, "check:resources");
    assert_eq!(
        (resources.name.as_str(), resources.kind.as_str(), resources.interval, resources.active),
        ("Server Resources", "push", Some(360), true)
    );
    assert_eq!(resources.tags, ["moi"]);
    assert_eq!(resources.whose(), monitors::inventory::Whose::Moi("check:resources"));
    assert_eq!(resources.push_token.as_ref().map(String::len), Some(32));
    let storage = of(&live, "check:storage");
    assert_ne!(storage.id, before[0].id, "moi's own stands beside the one that is kept");
    assert!(!live.monitors.iter().any(|m| m.kind == "docker"), "moi makes no docker monitors");
    // a dns monitor
    let adguard = of(&live, "adguard:dns");
    assert_eq!(
        (adguard.name.as_str(), adguard.kind.as_str(), adguard.hostname.as_deref(), adguard.dns_type.as_deref()),
        ("AdGuard DNS", "dns", Some("google.com"), Some("A"))
    );
    assert_eq!(
        (adguard.dns_server.as_deref(), adguard.interval, adguard.retries),
        (Some("192.168.7.10"), Some(60), Some(0))
    );
    assert_eq!(live.monitors.iter().filter(|m| m.tags.iter().any(|t| t == "moi")).count(), 7);
    assert_eq!(live.tags.iter().filter(|(_, name)| name == "moi" || name == "manual").count(), 2);
    let bindings = s.bindings();
    assert_eq!(bindings.len(), 7);
    assert_eq!(bindings.iter().find(|b| b.owner == "check:resources").unwrap().push_token, resources.push_token);

    // ---- everything a second time: nothing to do
    let nothing = |s: &Server| {
        let (code, out) = s.moi(&["monitors", "sync"]);
        // (this Kuma has no watchdog monitor, which is a warning and nothing to do)
        assert_eq!((code, report(&out)), (0, "nothing to do: every monitor of moi's is as moi wants it"), "{out}");
        assert!(!out.contains("\ncreate") && !out.starts_with("ACTION"), "{out}");
    };
    nothing(&s);
    assert_eq!(watch.refresh().unwrap().monitors.len(), live.monitors.len());

    // ---- `moi.db` is lost: every monitor is found again by what Kuma says, and none is created
    std::fs::remove_file(s.overlay.join("var/lib/moi/moi.db")).unwrap();
    nothing(&s);
    assert_eq!(s.bindings(), bindings);
    assert_eq!(watch.refresh().unwrap().monitors.len(), live.monitors.len());

    // ---- pushes arrive at moi's monitors
    for check in ["storage", "resources"] {
        let (_, out) = s.moi(&["check", check, "--push", "--json"]);
        let v: Value = serde_json::from_str(&out).unwrap_or_else(|e| panic!("{e}: {out}"));
        assert_eq!(v["checks"][0]["pushed"], "ok", "{out}");
    }

    // ---- update in place: a person changed moi's monitor; the same monitor is put right, token and
    // all (a name changed there is the owner's: `a_monitor_of_mois_is_put_right_in_place…` holds that)
    let mut fields = watch.monitor(storage.id).unwrap();
    fields["interval"] = json!(300);
    watch.edit_monitor(&fields).unwrap();
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 updated"), "{out}");
    // in the run's summary: before → after, and each reason once
    let said = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains("interval 300 → interval 360; because moi's monitors expect a report every 360 seconds and alert after 1 failed try; a change made in Uptime Kuma to a monitor of moi's is put back"),
        "{out}"
    );
    assert_eq!(said.matches("is put back (`moi monitors manual").count(), 1, "{out}");
    let live = watch.refresh().unwrap();
    let updated = of(&live, "check:storage");
    assert_eq!(
        (updated.id, updated.interval, updated.name.as_str(), &updated.push_token),
        (storage.id, Some(360), "Server Storage", &storage.push_token)
    );
    assert_eq!(strip(human_made(&mut watch)), strip(before.clone()));
    nothing(&s);

    // ---- a container goes away just after a boot: after ten minutes its monitor is paused (on a
    // server up for longer, at the first look: P of QA pass 3)
    let adguard = of(&live, ADGUARD);
    s.host.write(Path::new("/proc/uptime"), b"120.00 100.00\n", 0o444).unwrap();
    s.remove_container("adguard");
    nothing(&s);
    s.fixture.advance(FIVE_MINUTES);
    nothing(&s);
    s.fixture.advance(FIVE_MINUTES);
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 paused"), "{out}");
    assert!(!of(&watch.refresh().unwrap(), ADGUARD).active);
    // ---- it comes back: resumed, the same monitor
    s.fixture.set_docker(
        "/containers/json",
        &String::from_utf8(std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap())
            .unwrap(),
    );
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 resumed"), "{out}");
    let back = of(&watch.refresh().unwrap(), ADGUARD);
    assert_eq!((back.id, back.active), (adguard.id, true));
    // ---- what the configuration turns off is paused, with its history (M); nothing goes
    s.edit_config(|t| t.replace("[backup]\n", "[backup]\ndrill = \"off\"\n"));
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!((code, report(&out)), (0, "1 paused"), "{out}");
    let after = watch.refresh().unwrap();
    assert!(!of(&after, "backup:drill").active);
    assert_eq!(after.monitors.len(), live.monitors.len());
    assert_eq!(strip(human_made(&mut watch)), strip(before));
    nothing(&s);
}

#[test]
#[ignore = "needs MOI_IT services (Uptime Kuma 1.23.17 at MOI_IT_KUMA_URL)"]
fn sync_against_a_real_kuma_1_23() {
    against_a_real_kuma("sync-real-kuma1", &std::env::var("MOI_IT_KUMA_URL").expect("MOI_IT_KUMA_URL"));
}

#[test]
#[ignore = "needs MOI_IT services (Uptime Kuma 2.x at MOI_IT_KUMA2_URL)"]
fn sync_against_a_real_kuma_2() {
    against_a_real_kuma("sync-real-kuma2", &std::env::var("MOI_IT_KUMA2_URL").expect("MOI_IT_KUMA2_URL"));
}

/// The daemon's monitors job, as it runs on the server: Kuma's database file is behind Kuma (the
/// fake's monitors are not in the fixture's `kuma.db`, as a real Kuma's newest writes are in its WAL).
fn daemon_looks(s: &Server, daemon: &mut cestmoi::daemon::Daemon) {
    assert!(daemon.trigger("monitors"));
    let ran = daemon.tick().unwrap();
    let (_, outcome) = ran.iter().find(|(name, _)| name == "monitors").expect("the monitors job ran");
    assert_eq!(outcome.status, "ok", "{outcome:?}");
    s.fixture.advance(FIVE_MINUTES);
}

#[test]
fn the_daemon_pauses_a_gone_containers_monitor_keeps_it_paused_across_a_restart_and_says_its_day() {
    let s = Server::synced_with_adguard("sync-gone-daemon");
    // 08:21 on Dec 11 in atlas's zone (New York)
    s.fixture.set_now(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1_796_995_260));
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let id = s.id_of(ADGUARD);
    s.remove_container("adguard");
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded.clone()).unwrap();
    for _ in 0..3 {
        daemon_looks(&s, &mut daemon);
    }
    assert_eq!(s.mine(ADGUARD)["active"], false, "paused in Uptime Kuma itself");
    assert!(s.bindings().iter().any(|b| b.owner == ADGUARD && b.paused_by_moi));
    // `moi monitors list` says what Kuma says, not what its file still holds
    let (code, list) = s.moi(&["monitors", "list"]);
    assert_eq!(code, 0, "{list}");
    let row = list.lines().find(|l| l.starts_with("AdGuard DNS")).unwrap_or_else(|| panic!("{list}"));
    assert!(row.contains("paused"), "{row}");
    let status_line = |s: &Server| {
        let (_, status) = s.moi(&["status"]);
        status.lines().find(|l| l.contains("the monitor of AdGuard Home")).map(str::to_string)
    };
    let line = status_line(&s).expect("moi status says it");
    assert!(line.contains("moi deletes it on Dec 18 "), "{line}");
    // `moi log` has the pause, under the monitors job
    let (_, log) = s.moi(&["log"]);
    assert!(log.contains("the daemon's job monitors changed monitor \"AdGuard DNS\""), "{log}");
    assert!(log.contains("watching → paused"), "{log}");
    // the daemon restarts (the same boot): nothing it knew was in its memory
    drop(daemon);
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded).unwrap();
    for _ in 0..3 {
        daemon_looks(&s, &mut daemon);
    }
    assert!(s.kuma.state().monitors.contains_key(&id), "not deleted before its day");
    assert_eq!(s.mine(ADGUARD)["active"], false);
    assert_eq!(status_line(&s), Some(line));
    // deleted in Uptime Kuma by hand: moi forgets it, and says so
    s.kuma.state().monitors.remove(&id);
    let (code, out) = s.moi(&["monitors", "sync"]);
    assert_eq!(code, 0, "{out}");
    assert!(unwrapped(&out).contains("it is no longer in Uptime Kuma, and moi did not delete it"), "{out}");
    assert_eq!(status_line(&s), None);
}

/// T of QA pass 3: the monitor the daemon made for a new container alerted by email but not on the
/// phone, though alerts go through both. Every monitor moi makes, the daemon's included, carries every
/// notification of `[monitors.kuma]`, and the daemon's look puts one that lacks one right.
#[test]
fn every_monitor_the_daemon_makes_or_keeps_alerts_through_every_notification_of_the_configuration() {
    let s = Server::synced("sync-daemon-notifications", "1.23.17");
    s.kuma.state().notifications.push(
        json!({ "id": 2, "name": "Phone", "active": true, "isDefault": false, "userId": 1, "config": "{\"type\":\"ntfy\"}" }),
    );
    s.edit_config(|text| text.replace("notifications = [\"Email\"]", "notifications = [\"Email\", \"Phone\"]"));
    // one made before the phone was added, and one the daemon makes again after it was deleted
    let kept = s.id_of("check:storage");
    let made = s.id_of("freshness:snapshot");
    s.kuma.state().monitors.remove(&made);
    // one made before the address: Kuma 1.23 sends a monitor's address with every alert to ntfy (the
    // "Open" button), and ntfy refuses an alert whose button has none
    s.kuma.state().monitors.get_mut(&kept).unwrap()["url"] = Value::Null;
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded).unwrap();
    daemon_looks(&s, &mut daemon);
    let both = json!({ "1": true, "2": true });
    assert_eq!(s.kuma.state().monitors[&kept]["notificationIDList"], both);
    assert_eq!(s.mine("freshness:snapshot")["notificationIDList"], both, "made by the daemon");
    // every monitor of moi's has an address: the one it makes, the one it keeps, the push and DNS ones
    for binding in s.bindings() {
        let m = s.mine(&binding.owner);
        assert!(m["url"].as_str().is_some_and(|u| !u.is_empty()), "{m}");
    }
    let (_, log) = s.moi(&["log"]);
    assert!(log.contains("the daemon's job monitors changed monitor \"Server Storage\""), "{log}");
    assert!(log.contains("Email, Phone"), "{log}");
    assert!(log.contains("ntfy refuses Uptime Kuma 1.23's alerts of a monitor without an address"), "{log}");
}

/// M of QA pass 3: the daemon deletes a monitor, history and all, only where the owner removed what it
/// watched (AdGuard Home's container no longer on the server for seven days of looking). A check
/// switched off in the configuration is paused and waits for a yes at a terminal.
#[test]
fn the_daemon_never_deletes_a_monitor_but_where_the_owner_removed_what_it_watched() {
    let s = Server::synced_with_adguard("sync-daemon-never-deletes");
    let (adguard, drill) = (s.id_of(ADGUARD), s.id_of("backup:drill"));
    // AdGuard Home: gone from the server
    s.remove_container("adguard");
    // the backup drill: switched off in the configuration
    s.edit_config(|t| t.replace("[backup]\n", "[backup]\ndrill = \"off\"\n"));
    // a month seen missing, as far as moi's records go
    let boot = "3f2c1a9e-7b4d-4c1e-9a55-0d6f2b8e4c11";
    let now = cestmoi::host::unix_seconds(s.host.now());
    s.db()
        .conn()
        .execute(
            "INSERT INTO monitor_absences (owner, seen, total, boot, boot_total) VALUES (?1, ?2, ?3, ?4, ?5)",
            rusqlite::params![ADGUARD, now, 30 * 86_400, boot, 86_400],
        )
        .unwrap();
    let loaded =
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), loaded).unwrap();
    for _ in 0..3 {
        daemon_looks(&s, &mut daemon);
    }
    let deleted: Vec<String> = s.kuma.changes().into_iter().filter(|c| c.starts_with("deleteMonitor")).collect();
    assert_eq!(
        deleted.last(),
        Some(&format!("deleteMonitor {adguard}")),
        "only what is no longer there (the first is the owner's AdGuard DNS that moi's replaced)"
    );
    assert_eq!(deleted.len(), 2, "{deleted:?}");
    assert!(s.kuma.state().monitors.contains_key(&drill));
    assert_eq!(s.mine("backup:drill")["active"], false, "the drill's is paused");
    let (_, log) = s.moi(&["log"]);
    assert!(log.contains("because you removed AdGuard Home: it has not been on this server for 7 days"), "{log}");
    let (_, status) = s.moi(&["status"]);
    assert!(
        unwrapped(&status).contains("the monitor of the backup drill is paused while the backup drill is switched off; moi deletes it only after your yes"),
        "{status}"
    );
    // `moi doctor` at a terminal asks about it: a yes deletes the drill's
    let before = s.fixture.asked().len();
    // atlas's uptime.home, answered by a file of another's, is asked first (no), then its leftovers (4M
    // of QA pass 4; Enter keeps each), then its three heal rules (Enter: as they are), then its two stacks
    // of the boot list that are stopped, known as stopped since a snapshot renews that record (Enter:
    // each stays on the list)
    s.fixture.answer("n");
    let (_, clean) = s.moi(&["clean", "--json"]);
    let clean: Value = serde_json::from_str(&clean).unwrap();
    let leftovers = clean["leftovers"]["items"].as_array().unwrap().iter().filter(|i| i["class"] != "data").count();
    for _ in 0..leftovers {
        s.fixture.answer("");
    }
    for answer in ["", "", "", "", "", "y"] {
        s.fixture.answer(answer);
    }
    s.moi(&["doctor"]);
    let asked: Vec<String> = s.fixture.asked().into_iter().skip(before).collect();
    assert!(
        asked
            .iter()
            .any(|q| q.contains("The backup drill is switched off. Delete its monitor now (its history goes)?")),
        "{asked:#?}"
    );
    assert!(!s.kuma.state().monitors.contains_key(&drill), "deleted after the yes");
}

/// 5R and 5S of QA pass 5 (sweep 7), through Kuma's own rules: every push monitor as moi makes it in
/// Uptime Kuma is told down once when moi reports a problem, never goes pending while the problem holds
/// (Kuma does not tell pending → up), is told up when moi reports it gone, and a monitor of several
/// things is told again within 30 minutes while it stays down, so a second failure is heard: by Uptime
/// Kuma 2. Uptime Kuma 1.23 tells of it once, whatever the monitor's resend is (6E of QA pass 6: its
/// handler for a pushed beat never reads it; this test held the opposite until then). Kuma's form
/// values, which moi used to leave, went pending a minute after the down and lost the up.
#[test]
fn every_push_monitor_is_told_down_once_never_pending_and_up_again_under_kumas_rules() {
    for version in ["1.23.17", "2.5.13"] {
        told_as_that_kuma_tells(version);
    }
}

fn told_as_that_kuma_tells(version: &str) {
    use common::fake_kuma::push_rules;
    let two = version.starts_with('2');
    let s = Server::synced(&format!("sync-kuma-rules-{version}"), version);
    let pushed: Vec<Value> = s.kuma.state().monitors.values().filter(|m| m["type"] == "push").cloned().collect();
    assert!(pushed.iter().any(|m| m["description"] == "Managed by moi (check:services)"), "{pushed:#?}");
    for monitor in pushed.iter().filter(|m| m["description"].as_str().is_some_and(|d| d.starts_with("Managed by moi")))
    {
        let interval = monitor["interval"].as_u64().unwrap();
        // moi reports within the interval: a check every fifth less than its monitor waits
        let every = interval * 5 / 6;
        let fails = every * 10;
        let mended = fails + 2400;
        let mut pushes: Vec<(u64, bool)> = (1..=10).map(|n| (n * every - every / 2, true)).collect();
        let mut at = fails;
        while at < mended {
            pushes.push((at, false));
            at += every;
        }
        pushes.extend((0..3).map(|n| (mended + n * every, true)));
        let until = mended + 3 * every;
        let beats = push_rules(monitor, &pushes, until, two);
        let name = monitor["name"].as_str().unwrap();
        assert!(!beats.iter().any(|b| b.1 == "pending"), "{name} went pending: {beats:?}");
        let told: Vec<&(u64, &str, bool)> = beats.iter().filter(|b| b.2).collect();
        assert_eq!(told.first().map(|b| (b.0, b.1)), Some((fails, "down")), "{name}: {beats:?}");
        assert_eq!(told.last().map(|b| (b.0, b.1)), Some((mended, "up")), "{name}: {beats:?}");
        let again: Vec<u64> = told.iter().filter(|b| b.1 == "down" && b.0 > fails).map(|b| b.0).collect();
        let owner =
            monitor["description"].as_str().unwrap().trim_start_matches("Managed by moi (").trim_end_matches(')');
        let many = ["check:services", "check:resources", "check:storage"].contains(&owner);
        if many && two {
            assert!(again.first().is_some_and(|at| at - fails <= 1800 + interval), "{name}: told again {again:?}");
        } else {
            assert_eq!(again, Vec::<u64>::new(), "{name} is told once by Uptime Kuma {version}");
        }
    }
    // the same down and up with what Kuma's form gives: pending a minute later, and the up never told
    let services = pushed.iter().find(|m| m["description"] == "Managed by moi (check:services)").unwrap();
    let mut form = services.clone();
    (form["maxretries"], form["retryInterval"], form["resendInterval"]) = (json!(1), json!(60), json!(0));
    let beats = push_rules(&form, &[(100, true), (300, false), (400, true)], 450, two);
    assert_eq!(&beats[1..], &[(300, "down", true), (360, "pending", false), (400, "up", false)], "{beats:?}");
}

/// Sweep 7 of QA pass 5: every field of Kuma's that moi relies on is one moi sends, for each kind of
/// monitor it makes; none is left to Kuma's form (5R: a push monitor took the form's retry interval of
/// 60 s and went pending a minute after a down). Read from the fake Kuma, as moi sent it.
#[test]
fn every_monitor_moi_makes_sends_each_field_it_relies_on_for_its_kind() {
    let s = Server::synced_with_adguard("sync-every-field");
    let common = [
        "interval",
        "maxretries",
        "retryInterval",
        "resendInterval",
        "upsideDown",
        "accepted_statuscodes",
        "notificationIDList",
    ];
    let state = s.kuma.state();
    let mine: Vec<&Value> = state
        .monitors
        .values()
        .filter(|m| m["description"].as_str().is_some_and(|d| d.starts_with("Managed by moi (")))
        .collect();
    let mut kinds = std::collections::BTreeSet::new();
    for m in &mine {
        let kind = m["type"].as_str().unwrap_or_default();
        kinds.insert(kind.to_string());
        let own: &[&str] = match kind {
            "push" => &["pushToken"],
            "dns" => &["hostname", "dns_resolve_server", "dns_resolve_type", "port"],
            "http" | "keyword" => &["url", "method"],
            _ => &[],
        };
        for field in common.iter().chain(own) {
            assert!(!m[*field].is_null(), "{} ({kind}) leaves {field} to Uptime Kuma's form: {m}", m["name"]);
        }
        assert!(m["retryInterval"].as_u64().unwrap_or_default() > 0, "{}", m["name"]);
    }
    assert!(kinds.contains("push") && kinds.contains("dns"), "{kinds:?}");
}

/// 6G of QA pass 6: "Server Storage" was renamed with `moi monitors rename` and given its name back
/// minutes later. Kuma 1.23's database had one monitor, but at the next late report two "No heartbeat"
/// beats came 1 ms apart, and an email "QA6 Storage is Down". A Kuma 1.x that stops a push monitor
/// within its interval of its start keeps a copy of it, under the name it had (tried on 1.23.17; the
/// fake does the same). moi waits the interval out before it makes such a Kuma start the monitor again;
/// a 2.x keeps no copy, and nothing waits.
#[test]
fn a_push_monitor_renamed_twice_in_a_row_leaves_no_copy_inside_a_kuma_1() {
    for (version, waits) in [("1.23.17", true), ("2.5.13", false)] {
        let s = Server::synced(&format!("sync-rename-twice-{version}"), version);
        let host = s.host.clone();
        s.kuma.state().clock = Some(Arc::new(move || cestmoi::host::unix_seconds(host.now())));
        let interval = s.mine("freshness:snapshot")["interval"].as_i64().unwrap();
        let start = cestmoi::host::unix_seconds(s.host.now());
        assert_eq!(s.moi(&["monitors", "rename", "snapshot", "QA6 Snapshot"]).0, 0);
        let first = cestmoi::host::unix_seconds(s.host.now());
        assert_eq!(s.moi(&["monitors", "rename", "QA6 Snapshot", "--default"]).0, 0);
        let second = cestmoi::host::unix_seconds(s.host.now());
        assert_eq!(s.mine("freshness:snapshot")["name"], json!("Server Snapshot"));
        assert_eq!(s.kuma.state().copies, Vec::<String>::new(), "Kuma {version}");
        // the first rename follows the sync that made the monitor, the second the first
        if waits {
            assert!(first - start > interval && second - first > interval, "{start} {first} {second}");
        } else {
            assert_eq!((first, second), (start, start), "a Kuma 2 is not waited for");
        }
        // one edit each, and never a pause and a resume, which leave more copies
        let events = s.kuma.state().events.clone();
        assert!(!events.iter().any(|e| e.starts_with("pauseMonitor") || e.starts_with("resumeMonitor")), "{events:?}");
    }
}

// ------------------------------------------------------------------ the move to Uptime Kuma 2

/// 6E of QA pass 6. Seen on a real server: "Server Internal Services" stayed down for 40 minutes, moi
/// reporting it down every 5, and Uptime Kuma 1.23.17 told of it once: its handler for what moi
/// reports alerts only when the status changes, and never reads the repeat moi set. Uptime Kuma 2's
/// does. So: nothing says a 1.x tells again; doctor names the version and what it does; and the move
/// to the pinned 2.x is offered to somebody at a terminal, with a copy of everything first and one
/// command that puts it all back.
#[test]
fn a_kuma_of_before_2_is_named_offered_the_move_and_put_back_by_one_command() {
    const DIR: &str = "/opt/services/monitoring/uptime-kuma";
    let compose = format!("{DIR}/docker-compose.yml");
    let s = server("sync-move-to-2", "1.23.17");
    // the move's own backup is the backup's to test: this server has none set up
    s.edit_config(|text| text.replace("[backup]\n", "[backup]\nenabled = false\n"));
    let before = s.host.read_to_string(Path::new(&compose)).unwrap();
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");

    // nothing promises a repeat this Kuma cannot send
    let (_, plan) = s.moi(&["monitors", "sync", "--dry-run"]);
    assert!(!flat(&plan).contains("tells you again every"), "{plan}");

    // without a terminal: the version, what it does, and the command; nothing asked, nothing changed
    let (_, said) = s.moi(&["doctor"]);
    assert!(
        flat(&said).contains("Uptime Kuma 1.23.17: it tells you once when a monitor moi reports to goes down, and never again while it stays down. `moi init monitors` at a terminal offers the move to Uptime Kuma 2.5.13"),
        "{said}"
    );
    assert_eq!(s.fixture.asked(), Vec::<String>::new());

    // a dry run: the whole question, and nothing else
    let (_, dry) = s.moi(&["init", "monitors", "--dry-run"]);
    let dry = flat(&dry);
    assert!(dry.contains("[dry-run] `moi init monitors` would ask, and change nothing before a yes:"), "{dry}");
    assert!(dry.contains("Move it to Uptime Kuma 2.5.13?"), "{dry}");
    assert!(dry.contains("The move is one way"), "{dry}");
    assert!(dry.contains("the copy in moi's archive is the only way back"), "{dry}");
    assert_eq!(s.host.read_to_string(Path::new(&compose)).unwrap(), before);
    assert!(!s.fixture.commands_run().iter().any(|c| c.starts_with("docker compose") || c.starts_with("tar ")));

    // at a terminal, a no: remembered by doctor, nothing changed
    s.fixture.answer("n");
    s.moi(&["doctor", "--fix"]);
    let asked = flat(&s.fixture.asked().join("\n"));
    assert!(asked.contains("Uptime Kuma 1.23.17 in the container uptime-kuma"), "{asked}");
    assert!(asked.contains("Now: it tells you once when a monitor moi reports to goes down"), "{asked}");
    assert!(asked.contains(&format!("copies {DIR}/data whole into its archive")), "{asked}");
    assert!(asked.contains("Undo: `moi undo` with the code moi prints when the move is done, one command"), "{asked}");
    assert_eq!(s.host.read_to_string(Path::new(&compose)).unwrap(), before);
    let moves = || s.fixture.asked().iter().filter(|q| q.contains("Move it to Uptime Kuma")).count();
    assert_eq!(moves(), 1);
    s.fixture.answer("n");
    s.moi(&["doctor", "--fix"]);
    assert_eq!(moves(), 1, "a no is not asked about again by doctor");

    // a yes, through the state the no left: stopped, copied, the image set, started, waited for, checked
    let stop = format!("docker compose --project-directory {DIR} stop");
    let up = format!("docker compose --project-directory {DIR} up -d");
    s.fixture.add_command(&stop, 0, "");
    s.fixture.add_command(&up, 0, "");
    s.fixture.add_command("tar -czf ...", 0, "");
    let kuma = s.kuma.clone();
    s.fixture.on_command(&up, Arc::new(move || kuma.state().version = "2.5.13".to_string()));
    let db = StateDir::new("/var/lib/moi").open_db(s.host.as_ref()).unwrap();
    db.unset_setting("kuma.move.no");
    drop(db);
    s.fixture.answer("y");
    let (_, out) = s.moi(&["doctor", "--fix"]);
    let out = flat(&out);
    assert!(out.contains("Uptime Kuma 2.5.13 runs with all"), "{out}");
    assert!(out.contains("it tells you again every 30 minutes"), "{out}");
    let after = s.host.read_to_string(Path::new(&compose)).unwrap();
    assert_eq!(after, before.replace("louislam/uptime-kuma:1.23.17", "louislam/uptime-kuma:2.5.13"));
    let ran = s.fixture.commands_run();
    let at = |start: &str| ran.iter().position(|c| c.starts_with(start)).unwrap_or_else(|| panic!("{start}: {ran:?}"));
    let packed = &ran[at("tar -czf ")];
    assert!(
        packed.contains("/archive/kuma/") && packed.ends_with("-C / opt/services/monitoring/uptime-kuma/data"),
        "{packed}"
    );
    assert!(at(&stop) < at("tar -czf ") && at("tar -czf ") < at(&up), "{ran:?}");

    // the one command that puts it back
    let undo = out.split("undo: `moi undo ").nth(1).and_then(|rest| rest.split('`').next()).expect(&out).to_string();
    s.fixture.add_command("mv -T ...", 0, "");
    s.fixture.add_command("tar -xzf ...", 0, "");
    let kuma = s.kuma.clone();
    s.fixture.on_command(&up, Arc::new(move || kuma.state().version = "1.23.17".to_string()));
    let (code, said) = s.moi(&["undo", &undo, "--yes"]);
    assert_eq!(code, 0, "{said}");
    assert_eq!(s.host.read_to_string(Path::new(&compose)).unwrap(), before);
    let ran = s.fixture.commands_run();
    let last =
        |start: &str| ran.iter().rposition(|c| c.starts_with(start)).unwrap_or_else(|| panic!("{start}: {ran:?}"));
    assert!(ran[last("mv -T ")].starts_with(&format!("mv -T {DIR}/data ")), "{ran:?}");
    assert!(
        last(&stop) < last("mv -T ") && last("mv -T ") < last("tar -xzf ") && last("tar -xzf ") < last(&up),
        "{ran:?}"
    );
}

/// 6E: a Kuma that no compose file of this server started is named, with why, and left alone.
#[test]
fn a_kuma_moi_cannot_move_is_named_with_why() {
    let s = server("sync-move-by-hand", "1.23.17");
    s.host
        .write(Path::new("/opt/services/monitoring/uptime-kuma/docker-compose.yml"), b"services: {}\n", 0o644)
        .unwrap();
    s.fixture.answer("y");
    let (_, said) = s.moi(&["doctor", "--fix"]);
    let said = said.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(said.contains("moi does not move it to Uptime Kuma 2: /opt/services/monitoring/uptime-kuma/docker-compose.yml has 0 `image:` lines of Uptime Kuma"), "{said}");
    assert!(!s.fixture.asked().iter().any(|q| q.contains("Move it to Uptime Kuma")));
}
