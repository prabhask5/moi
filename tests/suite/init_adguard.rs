//! `moi init`'s group "AdGuard Home" (ARCHITECTURE.md § The house (What init asks)) against the fake
//! AdGuard Home: installed where none runs, one that is there used where it is with a login asked
//! once, the two rewrites, and how the house's devices come to use it. The real AdGuard Home is in
//! `tests/adguard_it.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::adguard as fake;

use std::path::Path;
use std::sync::Arc;

use cestmoi::adguard;
use cestmoi::config::{self, Paths};
use cestmoi::host::Host;
use cestmoi::house;
use cestmoi::init::adguard::{self as group, Answers};
use cestmoi::init::groups::{Flags, Session, Standing};
use cestmoi::state::StateDir;
use common::server::{self, Server};
use fake::FakeAdGuard;
use serde_json::json;

/// Text as it reads, whatever the width it was wrapped to.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const WEB: &str = "127.0.0.1:8085";
const ADDRESS: &str = "192.168.1.10";
const ROUTES: &str = "default via 192.168.1.1 dev eth0 proto dhcp src 192.168.1.10 metric 100\n192.168.1.0/24 dev eth0 proto kernel scope link src 192.168.1.10 metric 100\n";
const UP: &str = "docker compose --project-directory /opt/services/adguard up -d --quiet-pull";
const CONFIG: &str = "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[checks.resources]\n";

fn paths() -> Paths {
    Paths::new("/etc/moi/moi.toml".into(), None)
}

fn db(server: &Server) -> cestmoi::state::db::Db {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    state.open_db(server.host.as_ref()).unwrap()
}

fn session<T>(server: &Server, flags: &Flags, change: bool, work: impl FnOnce(&mut Session<'_>) -> T) -> (T, String) {
    let found = cestmoi::init::discover(&server.host);
    let mut out = Vec::new();
    let paths = paths();
    let mut session = Session {
        host: &server.host,
        paths: &paths,
        flags,
        found: &found,
        change,
        first: false,
        out: &mut out,
        open: Vec::new(),
        cleanup: None,
        linked: false,
    };
    let result = work(&mut session);
    (result, String::from_utf8(out).unwrap())
}

/// Run the group. Returns what it printed and what it left open.
fn run(server: &Server, answers: Answers, yes: bool, said: &[&str]) -> (String, Vec<String>) {
    for answer in said {
        server.fixture.answer(answer);
    }
    let flags = Flags { yes, adguard: answers, ..Flags::default() };
    let ((result, open), out) = session(server, &flags, false, |s| (group::ask(s), s.open.clone()));
    if let Err(e) = result {
        panic!("{e}\n{out}");
    }
    (out, open)
}

fn look(server: &Server) -> Standing {
    session(server, &Flags::default(), false, |s| group::look(s)).0
}

/// moi's own container as Docker shows it once its compose project is up.
fn made_container() -> server::Container {
    let mut made = server::container(adguard::CONTAINER, &format!("{}:{}", adguard::IMAGE, adguard::VERSION))
        .label(adguard::MARK, "true")
        .bind("/opt/services/adguard/conf", "/opt/adguardhome/conf")
        .on("host");
    made.0["Args"] =
        json!(["--no-check-update", "-c", "/opt/adguardhome/conf/AdGuardHome.yaml", "--web-addr", "0.0.0.0:8085"]);
    made
}

/// A server without AdGuard Home on which `docker compose up` makes moi's own appear, fresh.
fn without(test: &str) -> (Server, FakeAdGuard) {
    let server = server::named("shared").open(test);
    common::write_config(&server.fixture, CONFIG, Some("[secrets]\n"));
    server.fixture.add_command("ip route", 0, ROUTES);
    let fake = FakeAdGuard::fresh();
    fake.serve(&server.fixture, WEB);
    let mut after = server::named("shared");
    after.container(made_container());
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    (server, fake)
}

/// A server whose owner runs AdGuard Home already, set up, with a login.
fn with(test: &str) -> (Server, FakeAdGuard) {
    let mut build = server::named("shared");
    build.container(
        server::container("adguard", "adguard/adguardhome:v0.107.71")
            .bind("/opt/stacks/adguard/conf", "/opt/adguardhome/conf")
            .on("host"),
    );
    build.file("/opt/stacks/adguard/conf/AdGuardHome.yaml", "http:\n  address: 0.0.0.0:8085\n");
    let server = build.open(test);
    common::write_config(&server.fixture, CONFIG, Some("[secrets]\n"));
    server.fixture.add_command("ip route", 0, ROUTES);
    let fake = FakeAdGuard::new();
    fake.serve(&server.fixture, WEB);
    (server, fake)
}

fn pair(name: &str) -> (String, String) {
    (name.to_string(), ADDRESS.to_string())
}

fn read(server: &Server, path: &str) -> String {
    server.host.read_to_string(Path::new(path)).unwrap_or_default()
}

// ------------------------------------------------------------------------------------------ installed

#[test]
fn adguard_home_is_installed_where_none_runs_with_its_user_its_defaults_and_the_two_names() {
    let (server, fake) = without("init-adguard-install");
    assert_eq!(look(&server).missing, ["no AdGuard Home: names like photos.home lead nowhere on the devices at home"]);
    // yes to the install, Enter for the user's name, and not now for the devices
    let (out, open) = run(&server, Answers::default(), false, &["", "", "3"]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    assert_eq!(asked.len(), 3, "{asked:#?}");
    // each question says what is there, what a yes does with the user's own things, a no, and the undo
    assert!(asked[0].starts_with("\nAdGuard Home, the DNS server for your home\n  Now:"), "{asked:#?}");
    let install = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(install.contains("moi installs AdGuard Home v1.0.2 (adguard/adguardhome) as a Docker Compose project in /opt/services/adguard"), "{install}");
    assert!(
        install.contains("answer DNS on 192.168.1.10, port 53, with its page at http://192.168.1.10:8085"),
        "{install}"
    );
    assert!(install.contains("If no:"), "{install}");
    assert!(install.contains("Undo: `moi uninstall` asks whether it goes"), "{install}");
    assert!(asked[0].ends_with("Install it? [Y/n] "), "{asked:#?}");
    assert!(asked[1].ends_with("User name [admin]: "), "{asked:#?}");
    let devices = asked[2].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        devices.starts_with(
            "How the devices at home come to use AdGuard Home Now: AdGuard Home answers on 192.168.1.10, port 53."
        ),
        "{devices}"
    );
    assert!(devices.contains("Give them no second, public DNS server beside it: they ask whichever answers first, and names that end in .home then fail at random."), "{devices}");
    assert!(
        devices.contains("1. Router you type 192.168.1.10 as the DNS server in your router's settings")
            && devices
                .contains("(Enter) 2. AdGuard Home it hands out the addresses: it becomes the DHCP server at home")
            && devices.contains("3. Not now nothing changes on your router or your devices"),
        "{devices}"
    );
    assert!(asked[2].ends_with("Number or name [1] "), "{asked:#?}");
    // moi's compose project, pinned, kept away from Watchtower
    let compose = read(&server, "/opt/services/adguard/compose.yaml");
    assert_eq!(compose, adguard::compose());
    // set up once: the user, DNS on the server's own address beside whatever else listens, the defaults
    let state = fake.state();
    let (user, password) = state.login.clone().expect("a user");
    assert_eq!(user, "admin");
    assert_eq!(state.configured["dns"], json!({ "ip": ADDRESS, "port": 53, "autofix": false }));
    assert_eq!(state.logins, 1);
    assert_eq!(state.settings["/control/querylog/config/update"]["interval"], json!(7_776_000_000_u64));
    drop(state);
    assert_eq!(fake.rewrites(), [pair("*.home"), pair("home")]);
    // the password is shown once and kept as a secret; moi.toml names it
    assert!(flat(&out).contains(&format!("as adguard_password): {password} ")), "{out}");
    assert!(flat(&out).contains("Sign in as admin with this password, shown this once"), "{out}");
    // every change is recorded, before → after and why
    let changes = server.host.changes().take();
    let whats: Vec<&str> = changes.iter().map(|c| c.what.as_str()).collect();
    for what in [
        "AdGuard Home in /opt/services/adguard",
        "AdGuard Home's first-time setup",
        "AdGuard Home's settings",
        "DNS rewrite *.home",
        "DNS rewrite home",
    ] {
        assert!(whats.contains(&what), "{what}: {whats:#?}");
    }
    assert!(changes.iter().all(|c| c.undo.is_some()), "{changes:#?}");
    assert!(read(&server, "/etc/moi/secrets.toml").contains(&format!("adguard_password = \"{password}\"")));
    let config = read(&server, "/etc/moi/moi.toml");
    assert!(config.contains("[adguard]\nusername = \"admin\"\npassword = \"secret:adguard_password\"\n"), "{config}");
    // what the house is told
    assert!(
        flat(&out).contains("Only devices whose DNS server you set to 192.168.1.10 by hand use AdGuard Home."),
        "{out}"
    );
    let standing = look(&server);
    assert_eq!(standing.missing, Vec::<String>::new(), "{standing:?}");
    assert_eq!(
        standing.set,
        [
            "AdGuard Home in the container moi-adguard",
            "names that end in .home lead to this server",
            "only devices whose DNS server you set to 192.168.1.10 by hand use AdGuard Home, as you chose"
        ]
    );
    // run again: nothing is asked, nothing installed, no login sent
    let (out, open) = run(&server, Answers::default(), true, &[]);
    assert_eq!((out.as_str(), open), ("", Vec::new()));
    assert_eq!(server.fixture.commands_run().iter().filter(|c| c.as_str() == UP).count(), 1);
}

#[test]
fn where_selinux_is_on_the_volumes_of_moi_s_own_are_made_and_labelled_for_containers() {
    let (server, _fake) = without("init-adguard-selinux");
    server.fixture.create_dir_all(Path::new("/sys/fs/selinux"), 0o755).unwrap();
    server.fixture.write(Path::new("/sys/fs/selinux/enforce"), b"1\n", 0o644).unwrap();
    server.fixture.add_command("restorecon...", 0, "");
    server.fixture.add_command("chcon...", 0, "");
    let (out, open) = run(&server, Answers::default(), true, &[]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    for volume in ["/opt/services/adguard/conf", "/opt/services/adguard/work"] {
        assert!(server.fixture.exists(Path::new(volume)), "{volume}");
    }
    let ran = server.fixture.commands_run();
    let label = ran.iter().position(|c| c == "chcon -R -t container_file_t /opt/services/adguard");
    let up = ran.iter().position(|c| c == UP);
    assert!(label.is_some() && label < up, "labelled before it starts: {ran:#?}");
}

#[test]
fn a_no_to_the_install_is_kept_and_yes_alone_installs_with_the_defaults() {
    let (server, fake) = without("init-adguard-no");
    let (out, open) = run(&server, Answers::default(), false, &["n"]);
    assert_eq!((out.as_str(), open), ("", Vec::new()));
    assert!(!server.host.exists(Path::new("/opt/services/adguard")));
    assert_eq!(look(&server).set, ["no AdGuard Home, as you chose"]);
    assert_eq!(fake.state().requests.len(), 0);
    // `--yes` on a server that was never asked: installed, the devices left for the user
    let (server, fake) = without("init-adguard-yes");
    let (out, open) = run(&server, Answers::default(), true, &[]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    assert_eq!(fake.state().login.as_ref().map(|l| l.0.as_str()), Some("admin"));
    assert_eq!(house::kept(&db(&server)).devices.as_deref(), Some("none"));
    assert_eq!(server.fixture.asked(), Vec::<String>::new());
}

#[test]
fn a_directory_moi_did_not_write_is_never_installed_over() {
    let (server, fake) = without("init-adguard-theirs-dir");
    server.host.create_dir_all(Path::new("/opt/services/adguard"), 0o755).unwrap();
    server.host.write(Path::new("/opt/services/adguard/compose.yaml"), b"services: {}\n", 0o644).unwrap();
    let (out, open) = run(&server, Answers::default(), true, &[]);
    assert!(
        flat(&out).contains(
            "/opt/services/adguard is there and holds files moi did not write, so moi installs nothing over them."
        ),
        "{out}"
    );
    assert_eq!(open.len(), 1, "{open:?}");
    assert_eq!(read(&server, "/opt/services/adguard/compose.yaml"), "services: {}\n");
    assert!(!server.fixture.commands_run().contains(&UP.to_string()));
    assert_eq!(fake.state().requests.len(), 0);
}

#[test]
fn systemd_resolveds_listener_is_switched_off_only_after_a_yes_and_never_by_yes_alone() {
    let (server, fake) = without("init-adguard-port");
    server.fixture.add_command(
        "ss -tulpnH",
        0,
        "udp   UNCONN 0 0 0.0.0.0:53 0.0.0.0:* users:((\"systemd-resolve\",pid=612,fd=14))\n",
    );
    server.fixture.add_command("systemctl is-active systemd-resolved", 0, "active\n");
    server.fixture.add_command("systemctl restart systemd-resolved", 0, "");
    fake.state().dns_port_says =
        "validating ports: listen udp 192.168.1.10:53: bind: address already in use".to_string();
    let (out, open) = run(&server, Answers::default(), true, &[]);
    assert_eq!(
        open,
        [
            "AdGuard Home is installed and answers no DNS: systemd-resolved holds port 53. `moi init adguard --free-port-53` (or `moi init adguard` at a terminal) switches its listener off"
        ],
        "{out}"
    );
    assert!(!fake.state().set_up);
    assert!(!server.host.exists(Path::new(house::RESOLVED_FILE)));
    // at a terminal: asked, with what it means and the way back; the fake's port is free once it is off
    let freed = fake.clone();
    server
        .fixture
        .on_command("systemctl restart systemd-resolved", Arc::new(move || freed.state().dns_port_says.clear()));
    let (out, open) = run(&server, Answers::default(), false, &["", "", "y", "3"]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    let question =
        asked.iter().find(|q| q.starts_with("\nPort 53 on this server, which AdGuard Home needs")).expect("asked");
    let question = question.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        question.contains("systemd-resolved, this system's own service for names, listens on port 53"),
        "{question}"
    );
    assert!(question.contains("so this server asks 9.9.9.9 and 1.1.1.1 itself"), "{question}");
    assert!(question.contains("Undo: `moi undo` lists it once it is done, with the code that undoes it"), "{question}");
    assert!(question.ends_with("Switch systemd-resolved's listener off? [Y/n]"), "{question}");
    assert!(read(&server, house::RESOLVED_FILE).contains("DNSStubListener=no\n"));
    assert!(fake.state().set_up);
    assert_eq!(fake.state().logins, 1);
}

// --------------------------------------------------------------------------------------- one that runs

#[test]
fn an_adguard_home_that_runs_is_used_where_it_is_and_its_login_is_asked_once() {
    let (server, fake) = with("init-adguard-existing");
    fake.add_rewrite("nas.lan", "192.168.1.50");
    assert_eq!(
        look(&server).missing,
        ["AdGuard Home runs here (the container adguard), and moi has not put your apps' names into it yet"]
    );
    // yes, the user's name, the password, and not now for the devices
    let (out, open) = run(&server, Answers::default(), false, &["", fake::USERNAME, fake::PASSWORD, "3"]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    assert!(asked[0].starts_with("\nAdGuard Home in the container adguard\n"), "{asked:#?}");
    let used = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(used.contains("*.home and home answer with 192.168.1.10, this server"), "{used}");
    assert!(used.contains("Its block lists, its settings and the rewrites that are there stay as they are."), "{used}");
    assert!(asked[1].starts_with("\nYour login to AdGuard Home (the container adguard)\n"), "{asked:#?}");
    let secret = server.fixture.asked_secret();
    assert_eq!(secret.len(), 1, "{secret:#?}");
    assert!(secret[0].starts_with("\nThe password of owner in AdGuard Home\n"), "{secret:#?}");
    assert!(secret[0].ends_with("Password: (not shown as you type) "), "{secret:#?}");
    let changes = server.host.changes().take();
    assert!(
        changes
            .iter()
            .any(|c| c.what.starts_with("moi's login to AdGuard Home (adguard.username in /etc/moi/moi.toml")
                && c.why == "you typed it, and AdGuard Home took it"),
        "{changes:#?}"
    );
    assert!(read(&server, "/etc/moi/secrets.toml").contains(&format!("adguard_password = \"{}\"", fake::PASSWORD)));
    // nothing installed, nothing of its settings sent; its own rewrite is as it was
    assert!(!server.host.exists(Path::new("/opt/services/adguard")));
    let state = fake.state();
    assert_eq!(state.logins, 1);
    assert!(state.settings.is_empty(), "{:?}", state.settings);
    assert!(!state.requests.iter().any(|r| r.starts_with("POST /control/install")), "{:?}", state.requests);
    drop(state);
    assert_eq!(fake.rewrites(), [("nas.lan".to_string(), "192.168.1.50".to_string()), pair("*.home"), pair("home")]);
    // run again, and by the daemon: the stored login, never a question
    let (out, open) = run(&server, Answers::default(), true, &[]);
    assert_eq!((out.as_str(), open), ("", Vec::new()));
    assert_eq!(server.fixture.asked_secret().len(), 1);
    assert_eq!(fake.state().logins, 2);
}

#[test]
fn a_standing_that_rests_on_the_daemons_last_look_says_how_old_it_is() {
    let (server, _adguard) = with("init-adguard-age");
    run(&server, Answers::default(), false, &["", fake::USERNAME, fake::PASSWORD, "3"]);
    // the daemon's last look at the rewrites was three hours ago
    let db = db(&server);
    let now = cestmoi::routes::unix(server.host.as_ref());
    let mut record: serde_json::Value = serde_json::from_str(&db.setting("house").unwrap()).unwrap();
    record["synced"] = json!(now - 3 * 3600);
    db.set_setting("house", &record.to_string());
    let set = look(&server).set;
    assert!(
        set.contains(&"names that end in .home lead to this server (as moi saw it 3 hours ago)".to_string()),
        "{set:?}"
    );
    // one just now says nothing of its age
    record["synced"] = json!(now - 60);
    db.set_setting("house", &record.to_string());
    let set = look(&server).set;
    assert!(set.contains(&"names that end in .home lead to this server".to_string()), "{set:?}");
}

#[test]
fn the_groups_step_puts_the_rewrites_right_before_it_judges_them() {
    let (server, fake) = with("init-adguard-fresh");
    run(&server, Answers::default(), false, &["", fake::USERNAME, fake::PASSWORD, "3"]);
    // AdGuard Home lost moi's rewrites since the daemon's last look
    fake.state().rewrites.clear();
    let group = cestmoi::init::groups::GROUPS.iter().find(|g| g.key == "adguard").unwrap();
    let planned = cestmoi::init::groups::Planned { group, only: None };
    let flags = Flags { yes: true, ..Flags::default() };
    let (result, out) = session(&server, &flags, false, |s| cestmoi::init::groups::step(s, &planned, 1, 1, &[]));
    result.unwrap();
    // put back first, so that the step judges what is there now
    assert_eq!(fake.rewrites(), [pair("*.home"), pair("home")], "{out}");
    assert!(flat(&out).contains("names that end in .home lead to this server"), "{out}");
    assert!(!out.contains("to do: AdGuard Home does not send names"), "{out}");
}

#[test]
fn a_wrong_login_is_tried_once_said_and_asked_again_only_by_init() {
    let (server, fake) = with("init-adguard-wrong-login");
    let (out, open) = run(&server, Answers::default(), false, &["", fake::USERNAME, "FAKEwrong", "3"]);
    assert_eq!(fake.state().logins, 1, "{out}");
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(open[0].ends_with("`moi init adguard` asks again"), "{open:?}");
    assert!(!read(&server, "/etc/moi/secrets.toml").contains("FAKEwrong"), "a login that does not work is not kept");
    assert_eq!(fake.rewrites(), Vec::<(String, String)>::new());
    // without a terminal nobody is asked and nothing is tried
    let (_, open) = run(&server, Answers::default(), true, &[]);
    assert_eq!(fake.state().logins, 1);
    assert_eq!(
        open,
        [
            "no login to AdGuard Home, so moi cannot keep your apps' names in it: `moi init adguard` at a terminal asks (or `--adguard-user` with `--adguard-password-file`)"
        ]
    );
    // the flags of a script
    server
        .host
        .write(Path::new("/etc/moi/adguard-password"), format!("{}\n", fake::PASSWORD).as_bytes(), 0o600)
        .unwrap();
    let flags = Answers {
        adguard_user: Some(fake::USERNAME.to_string()),
        adguard_password_file: Some("/etc/moi/adguard-password".into()),
        ..Answers::default()
    };
    let (out, open) = run(&server, flags, true, &[]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    assert_eq!(fake.rewrites(), [pair("*.home"), pair("home")]);
}

#[test]
fn a_rewrite_for_the_ending_that_moi_did_not_make_is_asked_about_and_yes_alone_leaves_it() {
    let (server, fake) = with("init-adguard-rewrite");
    fake.add_rewrite("*.home", "192.168.1.77");
    let flags = || Answers {
        adguard_user: Some(fake::USERNAME.to_string()),
        adguard_password_file: Some("/etc/moi/adguard-password".into()),
        adguard_devices: Some("none".to_string()),
        ..Answers::default()
    };
    server.host.write(Path::new("/etc/moi/adguard-password"), fake::PASSWORD.as_bytes(), 0o600).unwrap();
    let (_, open) = run(&server, flags(), true, &[]);
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(open[0].starts_with("AdGuard Home answers *.home with 192.168.1.77, which moi did not make"), "{open:?}");
    assert_eq!(fake.rewrites()[0], ("*.home".to_string(), "192.168.1.77".to_string()));
    // at a terminal: asked, and a yes puts moi's in its place
    let (out, open) = run(&server, flags(), false, &["y"]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    let question = asked.last().map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    assert!(question.starts_with("The DNS rewrite *.home in AdGuard Home Now: AdGuard Home answers *.home with 192.168.1.77. moi did not make that rewrite."), "{question}");
    assert!(question.contains("adds *.home → 192.168.1.10 in its place"), "{question}");
    assert!(question.contains("Undo: `moi undo` lists it once it is done, with the code that undoes it (it puts *.home → 192.168.1.77 back)"), "{question}");
    assert!(question.ends_with("Put this server in its place? [y/N]"), "{question}");
    let mut rewrites = fake.rewrites();
    rewrites.sort();
    assert_eq!(rewrites, [pair("*.home"), pair("home")]);
}

/// A catch-all `*.home` of the user's that sends every name here already does the job: AdGuard Home
/// is no to-do then.
#[test]
fn a_rewrite_of_the_owners_that_sends_the_names_here_already_does_the_job_and_is_asked_whose_it_is() {
    let (server, fake, flags) = used("init-adguard-catch-all");
    fake.add_rewrite("*.home", ADDRESS);
    let flags = Answers { adguard_devices: Some("none".to_string()), ..flags };
    // nobody to ask: it works, so it is no to-do and nothing is left open about it
    let (out, open) = run(&server, flags.clone(), true, &[]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let standing = look(&server);
    assert!(
        standing.set.iter().any(|l| l == &format!("a rewrite of yours, *.home → {ADDRESS}, already sends every name here: `moi init adguard` asks whether moi keeps it")),
        "{standing:?}"
    );
    assert!(!standing.missing.iter().any(|l| l.contains("does not send names")), "{standing:?}");
    assert!(fake.rewrites().contains(&("*.home".to_string(), ADDRESS.to_string())));
    // at a terminal: whose it is, and Enter leaves it the user's
    let (out, _) = run(&server, flags.clone(), false, &[""]);
    let asked = server.fixture.asked();
    let question = asked.last().map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    assert!(
        question.starts_with(&format!("The DNS rewrite *.home in AdGuard Home Now: a rewrite of yours, *.home → {ADDRESS}, already sends every name that ends in .home here. moi did not make it.")),
        "{question}"
    );
    assert!(question.ends_with("Let moi keep it as its own? [y/N]"), "{question}");
    assert!(out.contains("kept as yours: AdGuard Home answers *.home with"), "{out}");
    assert!(!look(&server).missing.iter().any(|l| l.contains("does not send names")));
    // nothing of it changed, and it is not asked again
    assert!(fake.rewrites().contains(&("*.home".to_string(), ADDRESS.to_string())));
    let before = server.fixture.asked().len();
    run(&server, flags, false, &["unused"]);
    assert!(!server.fixture.asked()[before..].iter().any(|q| q.contains("Let moi keep it")), "asked again");
}

// ------------------------------------------------------------------------------------------ the devices

fn used(test: &str) -> (Server, FakeAdGuard, Answers) {
    let (server, fake) = with(test);
    server.host.write(Path::new("/etc/moi/adguard-password"), fake::PASSWORD.as_bytes(), 0o600).unwrap();
    let flags = Answers {
        adguard_user: Some(fake::USERNAME.to_string()),
        adguard_password_file: Some("/etc/moi/adguard-password".into()),
        ..Answers::default()
    };
    (server, fake, flags)
}

#[test]
fn the_router_way_shows_the_exact_value_and_is_tested_by_a_device_that_asks() {
    let (server, fake, flags) = used("init-adguard-router");
    fake.state().clients = vec![ADDRESS.to_string(), "192.168.1.23".to_string()];
    // yes, way 1 by Enter, Enter once the router is set; one more answer keeps the terminal there
    let (out, open) = run(&server, flags, false, &["", "", "", "unused"]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    // numbered steps: the router's page on a line of its own, the exact value, how moi checks
    assert!(out.contains("On your router: hand out AdGuard Home as the DNS server\n"), "{out}");
    assert!(out.contains("\n     http://192.168.1.1\n"), "{out}");
    let steps = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        steps.contains("3. Type 192.168.1.10 as the DNS server, and leave the second one (Secondary DNS, DNS 2) empty"),
        "{steps}"
    );
    assert!(steps.contains("Then: moi waits up to a minute for a device at home to ask AdGuard Home."), "{steps}");
    assert!(
        steps.contains("If not: a device takes the new DNS server only when it joins the network again"),
        "{steps}"
    );
    assert!(flat(&out).contains("It works: 192.168.1.23 asks AdGuard Home."), "{out}");
    assert_eq!(house::kept(&db(&server)).devices.as_deref(), Some("router"));
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    assert!(look(&server).set.contains(
        &"your router hands out 192.168.1.10 as the DNS server, so every device at home uses AdGuard Home".to_string()
    ));
    // the group named again: the router's way is said, and neither asked nor shown again
    for answer in ["", "", ""] {
        server.fixture.answer(answer);
    }
    let asked = server.fixture.asked().len();
    let flags = Flags { adguard: used_flags(), ..Flags::default() };
    let ((result, _), out) = session(&server, &flags, true, |s| (group::ask(s), s.open.clone()));
    result.unwrap();
    assert!(
        flat(&out).contains(
            "The devices at home use AdGuard Home through your router, which hands out 192.168.1.10 as the DNS server."
        ),
        "{out}"
    );
    assert!(!out.contains("On your router: hand out AdGuard Home"), "{out}");
    assert!(
        !server.fixture.asked()[asked..].iter().any(|q| q.contains("How the devices at home come to use AdGuard Home")),
        "{:?}",
        server.fixture.asked()
    );
}

fn used_flags() -> Answers {
    Answers {
        adguard_user: Some(fake::USERNAME.to_string()),
        adguard_password_file: Some("/etc/moi/adguard-password".into()),
        ..Answers::default()
    }
}

#[test]
fn adguard_hands_out_addresses_only_when_no_other_dhcp_server_answers() {
    let (server, fake, mut flags) = used("init-adguard-dhcp");
    flags.adguard_devices = Some("dhcp".to_string());
    fake::network(&server.fixture, "eth0", "192.168.1.10/24", &[]);
    fake.state().other_dhcp = json!({ "found": "yes" });
    let (out, open) = run(&server, flags.clone(), true, &[]);
    assert!(flat(&out).contains("Another DHCP server still answers on eth0, so AdGuard Home's was not switched on: two of them hand out addresses that clash. Switch the router's DHCP server off first (on your router's page: open "), "{out}");
    assert_eq!(
        open,
        [
            "AdGuard Home hands out no addresses: another DHCP server answers. `moi init adguard --adguard-devices dhcp` once the router's is off"
        ]
    );
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    assert_eq!(house::kept(&db(&server)).devices, None);
    // the router's is off: the range is shown, and switched on after the yes
    fake.state().other_dhcp = json!({ "found": "no" });
    let (out, open) = run(&server, flags, false, &[""]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    let question = asked.last().map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).unwrap_or_default();
    assert!(question.contains("If yes: AdGuard Home hands out 192.168.1.102 to 192.168.1.250 on eth0, each for a day, with 192.168.1.1 as the router, mask 255.255.255.0, and itself (192.168.1.10) as the DNS server."), "{question}");
    assert!(
        question.contains(
            "Undo: `moi undo` lists it once it is done, with the code that undoes it; then switch the router's DHCP server on again"
        ),
        "{question}"
    );
    assert!(question.ends_with("Switch it on? [Y/n]"), "{question}");
    let changes = server.host.changes().take();
    let dhcp = changes.iter().find(|c| c.what == "AdGuard Home's DHCP server on eth0").expect("recorded");
    assert_eq!(dhcp.before.as_deref(), Some("off"));
    assert!(
        dhcp.after.as_deref().is_some_and(|a| a.starts_with("on: it hands out 192.168.1.102 to 192.168.1.250")),
        "{dhcp:?}"
    );
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 1);
    assert_eq!(house::kept(&db(&server)).devices.as_deref(), Some("dhcp"));
}

#[test]
fn before_the_routers_dhcp_goes_off_this_server_keeps_its_address_set_on_itself() {
    let (server, fake, mut flags) = used("init-adguard-dhcp-fixed");
    flags.adguard_devices = Some("dhcp".to_string());
    fake::network(&server.fixture, "eth0", "192.168.1.10/24", &[]);
    fake.state().other_dhcp = json!({ "found": "yes" });
    let lease = r#"[{"ifname":"eth0","addr_info":[{"family":"inet","local":"192.168.1.10","prefixlen":24,"dynamic":true,"valid_life_time":86000}]}]"#;
    server.fixture.add_command("ip -j -4 addr show dev eth0", 0, lease);
    run(&server, flags.clone(), true, &[]);
    // a lease from the router: the steps that set it on the server come first, and a lease that is
    // still one after them stops the group before the router is touched
    let (out, open) = run(&server, flags.clone(), false, &[""]);
    let words = flat(&out);
    assert!(words.contains("On this server: keep the address 192.168.1.10 for good"), "{out}");
    assert!(words.contains("A reservation on the router does not help"), "{out}");
    assert!(!words.contains("On your router: switch its DHCP server off"), "{out}");
    assert_eq!(
        open,
        [
            "AdGuard Home hands out no addresses: this server's address 192.168.1.10 is a lease from the router, which it would lose. `moi init adguard --adguard-devices dhcp` once it is set on the server"
        ]
    );
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    // set on the server: said, and the router's steps follow
    let fixed = r#"[{"ifname":"eth0","addr_info":[{"family":"inet","local":"192.168.1.10","prefixlen":24,"valid_life_time":4294967295}]}]"#;
    server.fixture.add_command("ip -j -4 addr show dev eth0", 0, fixed);
    let (out, _) = run(&server, flags, false, &["later"]);
    let words = flat(&out);
    assert!(
        words.contains(
            "This server keeps its address 192.168.1.10: it is set on the server itself, not a lease from a DHCP server."
        ),
        "{out}"
    );
    assert!(words.contains("On your router: switch its DHCP server off"), "{out}");
}

#[test]
fn an_adguard_home_that_hands_out_addresses_already_is_left_as_it_is() {
    let (server, fake, flags) = used("init-adguard-dhcp-already");
    fake.state().dhcp["enabled"] = json!(true);
    let (out, open) = run(&server, flags, true, &[]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    assert!(
        flat(&out).contains(
            "AdGuard Home hands out the addresses at home already, and itself as the DNS server: nothing to change there."
        ),
        "{out}"
    );
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    assert_eq!(fake.asked("POST /control/dhcp/find_active_dhcp"), 0);
    assert_eq!(house::kept(&db(&server)).devices.as_deref(), Some("dhcp"));
    assert_eq!(config::load(server.host.as_ref(), &paths()).unwrap().config.adguard.username.as_deref(), Some("owner"));
}

/// Where AdGuard Home hands out the addresses, every run says whether the server's own address is
/// set on it or a lease from the DHCP server inside itself.
#[test]
fn with_adguard_home_handing_out_addresses_the_servers_own_address_is_checked_on_every_run() {
    let (server, fake, flags) = used("init-adguard-dhcp-own-address");
    fake.state().dhcp["enabled"] = json!(true);
    fake::network(&server.fixture, "eth0", "192.168.1.10/24", &[]);
    let fixed = r#"[{"ifname":"eth0","addr_info":[{"family":"inet","local":"192.168.1.10","prefixlen":24,"valid_life_time":4294967295}]}]"#;
    server.fixture.add_command("ip -j -4 addr show dev eth0", 0, fixed);
    let (out, open) = run(&server, flags.clone(), true, &[]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    assert!(flat(&out).contains("This server keeps its address 192.168.1.10: it is set on the server itself"), "{out}");
    assert_eq!(house::kept(&db(&server)).lease, None);
    // a lease from AdGuard Home itself: a problem on a set-up server, on every run, and on the screen
    let lease = r#"[{"ifname":"eth0","addr_info":[{"family":"inet","local":"192.168.1.10","prefixlen":24,"dynamic":true,"valid_life_time":86000}]}]"#;
    server.fixture.add_command("ip -j -4 addr show dev eth0", 0, lease);
    let (out, open) = run(&server, flags, true, &[]);
    assert!(
        open.iter().any(|l| l.starts_with(
            "this server's address 192.168.1.10 is a lease from AdGuard Home's DHCP server, which runs on this server"
        )),
        "{out}\n{open:?}"
    );
    assert_eq!(house::kept(&db(&server)).lease.map(|(address, _)| address).as_deref(), Some("192.168.1.10"));
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    let loaded = config::load(server.host.as_ref(), &paths()).unwrap();
    let facts = cestmoi::screen::gather(&server.host, &loaded.config, &state, &db(&server), &loaded.masker);
    let problem = facts
        .problems
        .iter()
        .find(|p| p.what.starts_with("this server's address 192.168.1.10 is a lease"))
        .expect("a problem");
    assert_eq!(problem.command, "moi init adguard");
}

// ------------------------------------------------- an AdGuard Home of the user's that does not fit

const INSIDE: &str = "172.20.64.2:8085";

/// AdGuard Home in use, the user's, on a network of Docker's with no port 53 published: nothing
/// at home can ask it. `UP` takes its place with moi's own, fresh.
fn in_use_and_does_not_fit(test: &str) -> (Server, FakeAdGuard, FakeAdGuard) {
    let mut build = server::named("shared");
    build.container(
        server::container("dns", "adguard/adguardhome:v0.107.71")
            .bind("/opt/stacks/adguard/conf", "/opt/adguardhome/conf")
            .on("web"),
    );
    build.file("/opt/stacks/adguard/conf/AdGuardHome.yaml", "http:\n  address: 0.0.0.0:8085\n");
    let server = build.open(test);
    common::write_config(&server.fixture, CONFIG, Some("[secrets]\n"));
    server.fixture.add_command("ip route", 0, ROUTES);
    let theirs = FakeAdGuard::new();
    theirs.serve(&server.fixture, INSIDE);
    let mut record = house::kept(&db(&server));
    record.in_use = true;
    record.devices = Some("none".to_string());
    house::keep(&db(&server), &record);
    let ours = FakeAdGuard::fresh();
    ours.serve(&server.fixture, WEB);
    let mut after = server::named("shared");
    after.container(made_container());
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    (server, theirs, ours)
}

fn replace_questions(server: &Server) -> Vec<String> {
    server.fixture.asked().iter().filter(|q| q.contains("Replace it with moi's own?")).map(|q| flat(q)).collect()
}

fn ran(server: &Server, line: &str) -> usize {
    server.fixture.commands_run().iter().filter(|c| c.as_str() == line).count()
}

/// One question, with what does not fit and what it costs. A yes stops and removes the old
/// container first, for moi's own answers on the same port, then installs moi's own with the two
/// names for the house, and asks again how the devices come to use it.
#[test]
fn an_adguard_home_of_the_owners_that_does_not_fit_is_asked_about_once_and_a_yes_puts_mois_own_in_its_place() {
    let (server, _, _) = in_use_and_does_not_fit("init-adguard-replace-yes");
    // yes to the one question, Enter for the user's name, and not now for the devices
    let (out, open) = run(&server, Answers::default(), false, &["y", "", "3", ""]);
    let asked = replace_questions(&server);
    assert_eq!(asked.len(), 1, "{:#?}", server.fixture.asked());
    let q = &asked[0];
    assert!(q.contains("AdGuard Home in the container dns, which is yours"), "{q}");
    assert!(q.contains("it does not answer DNS on port 53 of this server (it publishes no such port, or on the server itself only), so no device at home can ask it, and the names moi gives your apps lead nowhere."), "{q}");
    assert!(q.contains("moi stops and removes the container dns, then installs its own AdGuard Home v1.0.2 in /opt/services/adguard"), "{q}");
    assert!(q.contains("(the names for the house, *.home and home, and the names of your apps kept at home). The names, the cards, the monitors and the checks that lead to dns lead to moi's own afterwards."), "{q}");
    assert!(q.contains("Not moved: its block lists, clients, settings and query log"), "{q}");
    assert!(q.contains("the container dns does not come back by itself"), "{q}");
    assert!(!server.fixture.asked().iter().any(|q| q.contains("Install it?")), "the yes was the yes to the install");
    assert_eq!(open, Vec::<String>::new(), "{out}");
    assert_eq!(ran(&server, UP), 1);
    let requests = server.fixture.docker_requests();
    let stopped = requests.iter().position(|r| r == "POST /containers/dns/stop").expect("stopped");
    assert!(requests.iter().any(|r| r == "DELETE /containers/dns?force=true"), "{requests:?}");
    assert!(read(&server, "/opt/services/adguard/compose.yaml").starts_with("# AdGuard Home, made by moi."));
    assert!(stopped < requests.len());
    let record = house::kept(&db(&server));
    assert!(record.in_use);
    assert_eq!(record.rewrites, [pair("*.home"), pair("home")]);
    assert_eq!(record.devices.as_deref(), Some("none"), "asked again, and answered not now");
    assert!(
        server.fixture.asked().iter().any(|q| q.contains("How the devices at home come to use AdGuard Home")),
        "{:#?}",
        server.fixture.asked()
    );
}

/// A name of moi's that leads to a container: at home or public.
fn name_of(name: &str, public: bool, container: &str, port: u16) -> cestmoi::routes::Entry {
    cestmoi::routes::Entry {
        name: name.into(),
        public,
        container: container.into(),
        to: cestmoi::proxy::To::Container { name: container.into(), port },
        app: container.into(),
        who: cestmoi::routes::Who::Anyone,
        health: String::new(),
        open: Vec::new(),
        blocked: Vec::new(),
        only: Vec::new(),
        keyword: None,
        over: false,
        problem: None,
        task: false,
        home: None,
        key: false,
        direct: false,
    }
}

/// What named the user's AdGuard Home names moi's own after the yes. moi's own is on the host's
/// network, so its names lead to its port on the server itself; the probe of the services check
/// asks the new container instead of one that is gone.
#[test]
fn what_named_the_old_adguard_home_names_mois_own_after_it_is_replaced() {
    let (server, _, _) = in_use_and_does_not_fit("init-adguard-replace-follow");
    let with = format!(
        "{CONFIG}\n[checks.services]\nenabled = true\nnetwork = \"web\"\nhttp = [\n  {{ name = \"dns\", target = \"dns\", path = \"8085/\" }},\n]\n"
    );
    server.host.write(Path::new("/etc/moi/moi.toml"), with.as_bytes(), 0o644).unwrap();
    let mut book = cestmoi::routes::Book::load(&db(&server));
    book.put(name_of("adguard.home", false, "dns", 8085));
    book.put(name_of("dns.example.com", true, "dns", 8085));
    book.save(&db(&server));
    let (out, open) = run(&server, Answers::default(), false, &["y", "", "3", ""]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let book = cestmoi::routes::Book::load(&db(&server));
    for name in ["adguard.home", "dns.example.com"] {
        let entry = book.entry(name).unwrap_or_else(|| panic!("{name}: {:?}", book.names));
        assert_eq!(entry.container, adguard::CONTAINER, "{name}");
        assert_eq!(entry.to, cestmoi::proxy::To::Host { port: 8085 }, "{name}");
    }
    let toml = read(&server, "/etc/moi/moi.toml");
    assert!(
        toml.contains(&format!("{{ name = \"dns\", target = \"{}\", path = \"8085/\" }},", adguard::CONTAINER)),
        "{toml}"
    );
}

/// A no is remembered and never asked again, by `moi init` or `moi doctor --fix`; nothing is
/// installed or removed, and moi goes on with the one that is there.
#[test]
fn a_no_to_replacing_adguard_home_is_remembered() {
    let (server, _, _) = in_use_and_does_not_fit("init-adguard-replace-no");
    server.host.write(Path::new("/etc/moi/adguard-password"), fake::PASSWORD.as_bytes(), 0o600).unwrap();
    let flags = || Answers {
        adguard_user: Some(fake::USERNAME.to_string()),
        adguard_password_file: Some("/etc/moi/adguard-password".into()),
        ..Answers::default()
    };
    run(&server, flags(), false, &["n", ""]);
    assert_eq!(replace_questions(&server).len(), 1, "{:#?}", server.fixture.asked());
    assert_eq!(ran(&server, UP), 0);
    assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
    assert_eq!(cestmoi::fit::waiting(&db(&server)), Vec::new());
    run(&server, flags(), false, &["y", "y", "y"]);
    let mut out = Vec::new();
    let _ = cestmoi::cli::execute(&cestmoi::cli::parse(&["doctor", "--fix"]).unwrap(), server.host.clone(), &mut out);
    assert_eq!(replace_questions(&server).len(), 1, "{:#?}", server.fixture.asked());
    assert_eq!(ran(&server, UP), 0);
}

/// Nobody at a terminal, or `--yes`, or the flag without a terminal: nothing is replaced or
/// removed, and the question waits with its command. One that fits is never asked about.
#[test]
fn without_a_terminal_an_adguard_home_that_does_not_fit_is_left_as_it_is_and_one_that_fits_is_never_asked_about() {
    let (server, _, _) = in_use_and_does_not_fit("init-adguard-replace-nobody");
    for (yes, own) in [(false, false), (true, false), (true, true)] {
        let (_, open) = run(&server, Answers { adguard_own: own, ..Answers::default() }, yes, &[]);
        assert_eq!(server.fixture.asked(), Vec::<String>::new());
        assert_eq!(ran(&server, UP), 0);
        assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
        let expected = if own {
            "moi's own AdGuard Home answers on port 53 of this server, which the container dns has, and moi removes nothing it did not make without a question: `moi init adguard` at a terminal asks"
        } else {
            "AdGuard Home in the container dns is yours and does not fit moi (it does not answer DNS on port 53 of this server (it publishes no such port, or on the server itself only)): whether moi's own replaces it is asked by `moi init adguard` at a terminal (or `--adguard-own`)"
        };
        assert!(open.iter().any(|line| line == expected), "{open:?}");
    }
    let config = config::load(server.host.as_ref(), &paths()).unwrap().config;
    let waiting = cestmoi::fit::look(&server.host, &config, &db(&server));
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].1, "moi init adguard");

    let (fits, _, flags) = used("init-adguard-replace-fits");
    run(&fits, flags, false, &["", "3", ""]);
    assert_eq!(replace_questions(&fits), Vec::<String>::new());
    let config = config::load(fits.host.as_ref(), &paths()).unwrap().config;
    assert_eq!(cestmoi::fit::look(&fits.host, &config, &db(&fits)), Vec::new());
}
