//! `moi init`'s group "AdGuard Home" (ARCHITECTURE.md § The house (What init asks)) against the fake
//! AdGuard Home: installed where none runs, one that is there used where it is with a login asked
//! once, the two rewrites, and how the house's devices come to use it. The real AdGuard Home is in
//! `tests/adguard_it.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "fakes/adguard.rs"]
mod fake;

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
    assert_eq!(look(&server).missing, ["no AdGuard Home: names like jellyfin.home lead nowhere in the house"]);
    // yes to the install, Enter for the user's name, and not now for the devices
    let (out, open) = run(&server, Answers::default(), false, &["", "", "3"]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    assert_eq!(asked.len(), 3, "{asked:#?}");
    assert!(asked[0].starts_with("No AdGuard Home runs here. It is the DNS server for your house"), "{asked:#?}");
    assert!(
        asked[0].ends_with("Install it (adguard/adguardhome:v1.0.2, in /opt/services/adguard)? [Y/n] "),
        "{asked:#?}"
    );
    assert!(asked[1].ends_with("The user's name [admin]: "), "{asked:#?}");
    assert!(asked[2].starts_with("How shall the devices in the house come to use it?"), "{asked:#?}");
    assert!(asked[2].contains("  1  The router hands out 192.168.1.10 as the DNS server (recommended"), "{asked:#?}");
    assert!(asked[2].ends_with("[1/2/3] (1): "), "{asked:#?}");
    // moi's compose project, pinned, kept away from Watchtower
    let compose = read(&server, "/opt/services/adguard/compose.yaml");
    assert_eq!(compose, adguard::compose());
    assert!(compose.contains("com.centurylinklabs.watchtower.enable: \"false\""), "{compose}");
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
    assert!(out.contains(&format!("Its user is admin. Its password, shown this once (it is kept in /etc/moi/secrets.toml as adguard_password):\n  {password}\n")), "{out}");
    assert!(read(&server, "/etc/moi/secrets.toml").contains(&format!("adguard_password = \"{password}\"")));
    let config = read(&server, "/etc/moi/moi.toml");
    assert!(config.contains("[adguard]\nusername = \"admin\"\npassword = \"secret:adguard_password\"\n"), "{config}");
    // what the house is told
    assert!(out.contains("From now on the house depends on this server for DNS"), "{out}");
    assert!(out.contains("Give devices no second, public DNS server beside it (on the router or by hand): they ask whichever answers first, and names that end in .home then fail at random."), "{out}");
    assert!(out.contains("Only devices whose DNS server you set to 192.168.1.10 by hand use AdGuard Home."), "{out}");
    let standing = look(&server);
    assert_eq!(standing.missing, Vec::<String>::new(), "{standing:?}");
    assert_eq!(
        standing.set,
        [
            "AdGuard Home in the container moi-adguard",
            "names that end in .home lead to this server",
            "only devices set by hand use it, as you chose"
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
    // `--yes` on a server that was never asked: installed, the devices left for the owner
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
        out.contains(
            "/opt/services/adguard is there and holds something moi did not write: moi installs nothing over it."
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
            "AdGuard Home is installed and not set up: systemd-resolved holds port 53 (`moi init --free-port-53`, or `moi init` at a terminal, switches its listener off)"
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
    let question = asked.iter().find(|q| q.starts_with("systemd-resolved holds port 53")).expect("asked");
    assert!(question.contains("Shall moi switch its listener off? The server then asks 9.9.9.9 and 1.1.1.1 itself; `moi uninstall` puts it back."), "{question}");
    assert!(read(&server, house::RESOLVED_FILE).contains("DNSStubListener=no\n"));
    assert!(fake.state().set_up);
    assert_eq!(fake.state().logins, 1);
}

// --------------------------------------------------------------------------------------- one that runs

#[test]
fn an_adguard_home_that_runs_is_used_where_it_is_and_its_login_is_asked_once() {
    let (server, fake) = with("init-adguard-existing");
    fake.add_rewrite("nas.lan", "192.168.1.50");
    assert_eq!(look(&server).missing, ["AdGuard Home runs here (the container adguard) and moi does not use it yet"]);
    // yes, the user's name, the password, and not now for the devices
    let (out, open) = run(&server, Answers::default(), false, &["", fake::USERNAME, fake::PASSWORD, "3"]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    assert!(
        asked[0].starts_with(
            "AdGuard Home runs here (the container adguard). May moi put the names of this server into it"
        ),
        "{asked:#?}"
    );
    assert!(asked[0].contains("Nothing else of it is changed."), "{asked:#?}");
    assert_eq!(server.fixture.asked_secret(), ["Its password (not shown as you type): "]);
    assert!(out.contains("AdGuard Home login kept: the username in moi.toml, the password in secrets.toml\n"), "{out}");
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
fn a_wrong_login_is_tried_once_said_and_asked_again_only_by_init() {
    let (server, fake) = with("init-adguard-wrong-login");
    let (out, open) = run(&server, Answers::default(), false, &["", fake::USERNAME, "FAKEwrong", "3"]);
    assert_eq!(fake.state().logins, 1, "{out}");
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(open[0].ends_with("`moi init` asks again"), "{open:?}");
    assert!(!read(&server, "/etc/moi/secrets.toml").contains("FAKEwrong"), "a login that does not work is not kept");
    assert_eq!(fake.rewrites(), Vec::<(String, String)>::new());
    // without a terminal nobody is asked and nothing is tried
    let (_, open) = run(&server, Answers::default(), true, &[]);
    assert_eq!(fake.state().logins, 1);
    assert_eq!(
        open,
        [
            "no login for AdGuard Home: `moi init` at a terminal asks for it (or `--adguard-user` and `--adguard-password-file`)"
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
    assert_eq!(
        asked.last().map(String::as_str),
        Some(
            "AdGuard Home answers *.home with 192.168.1.77, and moi did not make that rewrite. Shall 192.168.1.10 (this server) take its place? A copy is kept in the archive. [y/N] "
        )
    );
    let mut rewrites = fake.rewrites();
    rewrites.sort();
    assert_eq!(rewrites, [pair("*.home"), pair("home")]);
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
    // where the router's page is, then what to set there, with the value written out
    assert!(out.contains("On your router's page: open http://"), "{out}");
    assert!(out.contains("There, in the DHCP settings of the home network (often under LAN or Network), set the DNS server to\n    192.168.1.10\nand no second one, and save."), "{out}");
    assert!(out.contains("It works: 192.168.1.23 asks AdGuard Home.\n"), "{out}");
    assert_eq!(house::kept(&db(&server)).devices.as_deref(), Some("router"));
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    assert!(look(&server).set.contains(&"the router hands out 192.168.1.10 as the DNS server".to_string()));
}

#[test]
fn adguard_hands_out_addresses_only_when_no_other_dhcp_server_answers() {
    let (server, fake, mut flags) = used("init-adguard-dhcp");
    flags.adguard_devices = Some("dhcp".to_string());
    fake::network(&server.fixture, "eth0", "192.168.1.10/24", &[]);
    fake.state().other_dhcp = json!({ "found": "yes" });
    let (out, open) = run(&server, flags.clone(), true, &[]);
    assert!(out.contains("Another DHCP server answers on eth0, so AdGuard Home's was not switched on. Switch DHCP off first, on your router's page: open "), "{out}");
    assert_eq!(
        open,
        [
            "AdGuard Home does not hand out addresses: another DHCP server answers. `moi init --adguard-devices dhcp` once the router's is off"
        ]
    );
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    assert_eq!(house::kept(&db(&server)).devices, None);
    // the router's is off: the range is shown, and switched on after the yes
    fake.state().other_dhcp = json!({ "found": "no" });
    let (out, open) = run(&server, flags, false, &[""]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked = server.fixture.asked();
    assert_eq!(
        asked.last().map(String::as_str),
        Some(
            "AdGuard Home would hand out 192.168.1.102 to 192.168.1.250 on eth0 (router 192.168.1.1, mask 255.255.255.0, for a day each), and 192.168.1.10 as the DNS server. Switch it on? [Y/n] "
        )
    );
    assert!(
        out.contains("AdGuard Home hands out 192.168.1.102 to 192.168.1.250, and itself as the DNS server.\n"),
        "{out}"
    );
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 1);
    assert_eq!(house::kept(&db(&server)).devices.as_deref(), Some("dhcp"));
}

#[test]
fn an_adguard_home_that_hands_out_addresses_already_is_left_as_it_is() {
    let (server, fake, flags) = used("init-adguard-dhcp-already");
    fake.state().dhcp["enabled"] = json!(true);
    let (out, open) = run(&server, flags, true, &[]);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    assert!(out.contains("AdGuard Home hands out the addresses in the house already: left as it is.\n"), "{out}");
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    assert_eq!(fake.asked("POST /control/dhcp/find_active_dhcp"), 0);
    assert_eq!(house::kept(&db(&server)).devices.as_deref(), Some("dhcp"));
    assert_eq!(config::load(server.host.as_ref(), &paths()).unwrap().config.adguard.username.as_deref(), Some("owner"));
}
