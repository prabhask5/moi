//! AdGuard Home (ARCHITECTURE.md § AdGuard Home) against the fake in `tests/fakes/adguard.rs` and
//! the fixture servers: finding one, moi's own compose file and first-time setup, signing in exactly
//! once, rewrites that leave other people's alone, DNS questions, and a DHCP that is never switched on
//! beside another one. The real thing is in `tests/adguard_it.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::adguard as fake;

use std::net::{IpAddr, Ipv4Addr};
use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use cestmoi::adguard::{self, Added, Client, Dhcp, DhcpRange, Error, Found, Login, OtherDhcp, Rewrite, Setup, State};
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host};
use fake::{FakeAdGuard, PASSWORD, USERNAME};
use serde_json::{Value, json};

const WEB: &str = "127.0.0.1:8085";
/// The AdGuard Home container of the `atlas` fixture: AdGuard's image, the host's network.
const CONTAINER: &str = "f33e4c144d0a4e6383241ef9451bf15a3dfee9200502a40d95fb1704c2869f18";

fn atlas(test: &str) -> Arc<FixtureHost> {
    Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch(test)).unwrap())
}

fn as_host(fixture: &Arc<FixtureHost>) -> Arc<dyn Host> {
    fixture.clone()
}

fn login() -> Login {
    Login { username: USERNAME.to_string(), password: PASSWORD.to_string() }
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

/// One that `find` would have found at [`WEB`], on the host's network.
fn found(mine: bool) -> Found {
    Found {
        container: "adguard".to_string(),
        version: None,
        mine,
        host_network: true,
        web: Some(format!("http://{WEB}")),
        dns: None,
        state: State::NeedsLogin,
    }
}

/// A fixture server with a fake AdGuard Home, web page and DNS server, and a session with it.
fn signed_in(test: &str) -> (Arc<FixtureHost>, FakeAdGuard, Client) {
    let fixture = common::minimal_rw(test);
    let fake = FakeAdGuard::new();
    fake.serve(&fixture, WEB);
    fake.serve_dns(&fixture, "127.0.0.1:53");
    let client = Client::sign_in(&as_host(&fixture), &found(false), Some(&login())).unwrap();
    fake::network(&fixture, "enp3s0", "192.168.7.10/24", &[]);
    (fixture, fake, client)
}

/// The fixture's container as Docker describes it, for a test to change.
fn inspected() -> Value {
    let file = common::fixture_dir("atlas").join(format!("docker/containers/{CONTAINER}/json.json"));
    serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap()
}

fn write_config(fixture: &FixtureHost, text: &str) {
    fixture.create_dir_all(Path::new("/opt/services/adguard/conf"), 0o700).unwrap();
    fixture.write(Path::new("/opt/services/adguard/conf/AdGuardHome.yaml"), text.as_bytes(), 0o600).unwrap();
}

// ------------------------------------------------------------------------------------------ find

#[test]
fn find_reads_the_web_address_of_one_on_the_hosts_network_from_its_configuration() {
    let fixture = atlas("adguard-find-host");
    write_config(&fixture, "http:\n  pprof:\n    port: 6060\n  address: 0.0.0.0:8085\nusers:\n  - name: owner\n");
    let fake = FakeAdGuard::new();
    fake.serve(&fixture, WEB);
    let host = as_host(&fixture);
    let all = adguard::find(&host, &Docker::new(host.clone())).unwrap();
    assert_eq!(
        all,
        vec![Found {
            container: "adguard".to_string(),
            version: Some("v0.107.71".to_string()),
            mine: false,
            host_network: true,
            web: Some("http://127.0.0.1:8085".to_string()),
            dns: None,
            state: State::NeedsLogin,
        }]
    );
    // one question without a login, and no login tried
    assert_eq!(fake.state().requests, ["GET /control/status"]);
    // nothing was changed on the machine or in Docker
    assert!(fixture.docker_requests().iter().all(|r| r.starts_with("GET ")), "{:?}", fixture.docker_requests());
}

#[test]
fn find_reads_an_old_configuration_and_sees_one_that_answers_anybody() {
    let fixture = atlas("adguard-find-old-config");
    write_config(&fixture, "bind_host: 192.168.7.2\nbind_port: 81\nusers: []\n");
    let fake = FakeAdGuard::new();
    fake.state().login = None;
    fake.serve(&fixture, "192.168.7.2:81");
    let host = as_host(&fixture);
    let all = adguard::find(&host, &Docker::new(host.clone())).unwrap();
    assert_eq!(all[0].web.as_deref(), Some("http://192.168.7.2:81"));
    assert_eq!(all[0].state, State::Open);
    // its own word about the release counts for more than the image's tag
    assert_eq!(all[0].version.as_deref(), Some("v1.0.2"));
}

#[test]
fn find_says_why_when_nothing_answers_and_when_the_configuration_says_nothing() {
    // no configuration file yet: the first-time setup's own port, where nothing listens in this fixture
    let fixture = atlas("adguard-find-silent");
    let host = as_host(&fixture);
    let all = adguard::find(&host, &Docker::new(host.clone())).unwrap();
    assert_eq!(all[0].web.as_deref(), Some("http://127.0.0.1:3000"));
    assert!(matches!(&all[0].state, State::NotAnswering(why) if why.contains("127.0.0.1:3000")), "{:?}", all[0].state);
    // a file that names no port
    write_config(&fixture, "users: []\n");
    let all = adguard::find(&host, &Docker::new(host.clone())).unwrap();
    assert_eq!(all[0].web, None);
    assert_eq!(
        all[0].state,
        State::NotAnswering(
            "/opt/services/adguard/conf/AdGuardHome.yaml does not say where the web page listens".to_string()
        )
    );
    // and signing in to it says the same, without asking anything
    let failed = Client::sign_in(&host, &all[0], Some(&login())).unwrap_err();
    assert!(matches!(&failed, Error::NotAnswering { reason, .. } if reason.contains("does not say")), "{failed}");
}

#[test]
fn find_follows_published_ports_and_falls_back_to_the_containers_address() {
    let fixture = atlas("adguard-find-published");
    write_config(&fixture, "http:\n  address: 0.0.0.0:80\n");
    let mut container = inspected();
    container["HostConfig"]["NetworkMode"] = json!("bridge");
    container["NetworkSettings"] = json!({
        "Networks": { "bridge": { "IPAddress": "172.17.0.5" } },
        "Ports": {
            "80/tcp": [{ "HostIp": "0.0.0.0", "HostPort": "8080" }, { "HostIp": "::", "HostPort": "8080" }],
            "53/tcp": [{ "HostIp": "192.168.7.2", "HostPort": "53" }],
            "53/udp": [{ "HostIp": "192.168.7.2", "HostPort": "53" }],
        },
    });
    fixture.set_docker(&format!("/containers/{CONTAINER}/json"), &container.to_string());
    let fake = FakeAdGuard::new();
    fake.serve(&fixture, "127.0.0.1:8080");
    let host = as_host(&fixture);
    let one = adguard::find(&host, &Docker::new(host.clone())).unwrap().remove(0);
    assert!(!one.host_network);
    assert_eq!(one.web.as_deref(), Some("http://127.0.0.1:8080"));
    assert_eq!(one.dns, Some(("192.168.7.2".to_string(), 53)));
    assert_eq!(one.state, State::NeedsLogin);

    // nothing published: the address Docker gave it
    container["NetworkSettings"]["Ports"] = json!({});
    fixture.set_docker(&format!("/containers/{CONTAINER}/json"), &container.to_string());
    fake.serve(&fixture, "172.17.0.5:80");
    let one = adguard::find(&host, &Docker::new(host.clone())).unwrap().remove(0);
    assert_eq!(one.web.as_deref(), Some("http://172.17.0.5:80"));
    assert_eq!(one.dns, Some(("172.17.0.5".to_string(), 53)));
}

#[test]
fn find_knows_moi_s_own_by_its_label_and_its_web_page_by_its_command_line() {
    let fixture = atlas("adguard-find-mine");
    let mut container = inspected();
    container["Name"] = json!("/moi-adguard");
    container["Args"] =
        json!(["--no-check-update", "-c", "/opt/adguardhome/conf/AdGuardHome.yaml", "--web-addr", "0.0.0.0:8085"]);
    container["Config"]["Labels"][adguard::MARK] = json!("true");
    container["Config"]["Labels"]["org.opencontainers.image.version"] = json!("v1.0.2");
    fixture.set_docker(&format!("/containers/{CONTAINER}/json"), &container.to_string());
    // an image under another name, as a registry mirror gives it: the label is what counts
    let listed = json!([{ "Id": CONTAINER, "Image": "mirror.example/library/agh@sha256:00", "Labels": { adguard::MARK: "true" } }]);
    fixture.set_docker("/containers/json", &listed.to_string());
    let fake = FakeAdGuard::fresh();
    fake.serve(&fixture, WEB);
    let host = as_host(&fixture);
    let all = adguard::find(&host, &Docker::new(host.clone())).unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(
        (all[0].container.as_str(), all[0].mine, all[0].version.as_deref(), &all[0].state),
        ("moi-adguard", true, Some("v1.0.2"), &State::NotSetUp)
    );
    assert_eq!(all[0].web.as_deref(), Some("http://127.0.0.1:8085"));
}

#[test]
fn find_finds_nothing_on_a_server_without_one() {
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("docker")).unwrap());
    let host = as_host(&fixture);
    assert_eq!(adguard::find(&host, &Docker::new(host.clone())).unwrap(), vec![]);
}

#[test]
fn port_holders_name_who_listens_on_a_port() {
    let fixture = common::minimal_rw("adguard-port-holders");
    fixture.add_command(
        "ss -tulpnH",
        0,
        "udp   UNCONN 0 0 127.0.0.53%lo:53 0.0.0.0:* users:((\"systemd-resolve\",pid=612,fd=14))\n\
         tcp   LISTEN 0 4096 127.0.0.53%lo:53 0.0.0.0:* users:((\"systemd-resolve\",pid=612,fd=15))\n\
         tcp   LISTEN 0 4096 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=812,fd=3))\n\
         tcp   LISTEN 0 4096 [::]:5353 [::]:*\n\
         tcp   LISTEN 0 4096 *:53 *:*\n",
    );
    let holders = adguard::port_holders(fixture.as_ref(), 53);
    let shown: Vec<String> = holders.iter().map(ToString::to_string).collect();
    assert_eq!(
        shown,
        [
            "systemd-resolve (udp 127.0.0.53%lo)",
            "systemd-resolve (tcp 127.0.0.53%lo)",
            "a program moi may not see (tcp *)"
        ]
    );
    // a machine without `ss` names nobody, and that is not an error
    assert_eq!(adguard::port_holders(common::minimal_rw("adguard-port-holders-none").as_ref(), 53), vec![]);
}

// ------------------------------------------------------------------------------------------ moi's own

#[test]
fn the_compose_file_pins_the_release_marks_the_container_and_keeps_watchtower_away() {
    let compose = adguard::compose();
    for line in [
        "name: moi-adguard",
        "    image: adguard/adguardhome:v1.0.2",
        "    container_name: moi-adguard",
        "    restart: unless-stopped",
        "    network_mode: host",
        "\"--web-addr\", \"0.0.0.0:8085\"]",
        "      - ./conf:/opt/adguardhome/conf",
        "      - ./work:/opt/adguardhome/work",
        "      moi.adguard: \"true\"",
        "      com.centurylinklabs.watchtower.enable: \"false\"",
    ] {
        assert!(compose.contains(line), "no `{line}` in:\n{compose}");
    }
    assert!(!compose.contains("latest"), "{compose}");
    // it is a document moi's own reader understands
    let doc = cestmoi::yaml::parse(&compose);
    assert_eq!(doc["services"]["adguardhome"]["network_mode"], "host");
}

#[test]
fn setup_gives_the_login_once_and_then_moi_s_defaults() {
    let fixture = common::minimal_rw("adguard-setup");
    let fake = FakeAdGuard::fresh();
    fake.state().filters[0]["enabled"] = json!(false);
    fake.serve(&fixture, WEB);
    let host = as_host(&fixture);
    let setup = Setup { login: login(), dns_address: ip("0.0.0.0") };
    let client = adguard::setup(&host, &found(true), &setup).unwrap();
    assert_eq!(client.version(), "v1.0.2");
    let state = fake.state();
    assert_eq!(state.login, Some((USERNAME.to_string(), PASSWORD.to_string())));
    assert_eq!(
        state.configured,
        json!({
            "web": { "ip": "0.0.0.0", "port": 8085, "autofix": false },
            "dns": { "ip": "0.0.0.0", "port": 53, "autofix": false },
        })
    );
    assert_eq!(state.logins, 1);
    assert_eq!(
        state.settings["/control/dns_config"],
        json!({
            "upstream_dns": ["https://dns.quad9.net/dns-query", "1.1.1.1"],
            "upstream_mode": "load_balance",
            "bootstrap_dns": ["9.9.9.9", "149.112.112.112"],
            "dnssec_enabled": true,
            "cache_optimistic": true,
            "ratelimit": 0,
        })
    );
    assert_eq!(state.settings["/control/filtering/config"], json!({ "enabled": true, "interval": 24 }));
    assert_eq!(state.filters[0]["enabled"], true, "the AdGuard DNS filter is switched on");
    assert_eq!(state.filters[1]["enabled"], false, "and no other list is");
    assert_eq!(
        state.settings["/control/stats/config/update"],
        json!({ "enabled": true, "interval": 86_400_000, "ignored": [] })
    );
    assert_eq!(
        state.settings["/control/querylog/config/update"],
        json!({ "enabled": true, "anonymize_client_ip": false, "interval": 7_776_000_000_u64, "ignored": [] })
    );
}

#[test]
fn setup_adds_the_filter_where_it_is_missing() {
    let fixture = common::minimal_rw("adguard-setup-filter");
    let fake = FakeAdGuard::fresh();
    fake.state().filters.clear();
    fake.serve(&fixture, WEB);
    adguard::setup(&as_host(&fixture), &found(true), &Setup { login: login(), dns_address: ip("0.0.0.0") }).unwrap();
    let filters = fake.state().filters.clone();
    assert_eq!(filters.len(), 1);
    assert_eq!((&filters[0]["name"], &filters[0]["url"]), (&json!("AdGuard DNS filter"), &json!(fake::FILTER_URL)));
}

#[test]
fn setup_says_who_has_port_53_and_frees_nothing() {
    let fixture = common::minimal_rw("adguard-setup-port");
    fixture.add_command(
        "ss -tulpnH",
        0,
        "tcp   LISTEN 0 4096 127.0.0.53%lo:53 0.0.0.0:* users:((\"systemd-resolve\",pid=612,fd=15))\n",
    );
    let fake = FakeAdGuard::fresh();
    fake.state().dns_port_says = "validating ports: listen tcp 0.0.0.0:53: bind: address already in use".to_string();
    fake.serve(&fixture, WEB);
    let failed =
        adguard::setup(&as_host(&fixture), &found(true), &Setup { login: login(), dns_address: ip("0.0.0.0") })
            .unwrap_err();
    assert_eq!(
        failed.to_string(),
        "port 53 is taken by systemd-resolve (tcp 127.0.0.53%lo): AdGuard Home said \"validating ports: listen tcp 0.0.0.0:53: bind: address already in use\""
    );
    assert!(!fake.state().set_up, "nothing was configured");
    assert_eq!(fake.asked("POST /control/install/configure"), 0);
    // only `ss` ran: no unit was stopped, no file written
    assert_eq!(fixture.commands_run(), ["ss -tulpnH"]);
}

#[test]
fn setup_leaves_alone_what_moi_did_not_make_and_what_is_set_up() {
    let fixture = common::minimal_rw("adguard-setup-refuses");
    let host = as_host(&fixture);
    let setup = Setup { login: login(), dns_address: ip("0.0.0.0") };
    // somebody else's, fresh or not
    let fresh = FakeAdGuard::fresh();
    fresh.serve(&fixture, WEB);
    let failed = adguard::setup(&host, &found(false), &setup).unwrap_err();
    assert!(matches!(&failed, Error::NotMine { container } if container == "adguard"), "{failed}");
    assert_eq!(fresh.state().requests, Vec::<String>::new());
    // moi's own that is set up already: no login is tried on it
    let ready = FakeAdGuard::new();
    ready.serve(&fixture, WEB);
    let failed = adguard::setup(&host, &found(true), &setup).unwrap_err();
    assert!(matches!(failed, Error::AlreadySetUp { .. }), "{failed}");
    assert_eq!(ready.state().requests, ["GET /control/status"]);
}

// ------------------------------------------------------------------------------------------ signing in

#[test]
fn a_wrong_login_is_tried_once_and_told_apart_from_the_other_failures() {
    let fixture = common::minimal_rw("adguard-sign-in");
    let host = as_host(&fixture);
    // not answering: nothing listens
    let failed = Client::sign_in(&host, &found(false), Some(&login())).unwrap_err();
    assert!(matches!(failed, Error::NotAnswering { .. }), "{failed}");
    // not set up yet
    let fresh = FakeAdGuard::fresh();
    fresh.serve(&fixture, WEB);
    let failed = Client::sign_in(&host, &found(false), Some(&login())).unwrap_err();
    assert!(matches!(failed, Error::NotSetUp { .. }), "{failed}");
    // wants a login and got none: nothing is guessed
    let fake = FakeAdGuard::new();
    fake.serve(&fixture, WEB);
    let failed = Client::sign_in(&host, &found(false), None).unwrap_err();
    assert!(matches!(failed, Error::NeedsLogin { .. }), "{failed}");
    assert_eq!(fake.state().logins, 0);
    // a wrong login: once
    let wrong = Login { username: USERNAME.to_string(), password: "FAKEwrong".to_string() };
    let failed = Client::sign_in(&host, &found(false), Some(&wrong)).unwrap_err();
    assert!(matches!(&failed, Error::WrongLogin { username } if username == USERNAME), "{failed}");
    assert!(!failed.to_string().contains("FAKEwrong"), "{failed}");
    assert_eq!(fake.state().logins, 1);
    // locked out: said with the time AdGuard Home gives, and distinct from a wrong login
    fake.state().locked = true;
    let failed = Client::sign_in(&host, &found(false), Some(&login())).unwrap_err();
    assert!(matches!(failed, Error::LockedOut { seconds: Some(899) }), "{failed}");
    assert_eq!(
        failed.to_string(),
        "AdGuard Home has locked this address out after too many wrong logins (for another 15 min); nothing was tried"
    );
    assert_eq!(fake.state().logins, 2);
}

#[test]
fn an_old_release_answers_with_other_codes_and_is_understood() {
    let fixture = common::minimal_rw("adguard-legacy");
    let host = as_host(&fixture);
    let fake = FakeAdGuard::new();
    {
        let mut state = fake.state();
        state.legacy = true;
        state.version = "v0.107.43".to_string();
    }
    fake.serve(&fixture, WEB);
    fake.add_rewrite("nas.home", "192.168.7.20");
    let wrong = Login { username: USERNAME.to_string(), password: "FAKEwrong".to_string() };
    let failed = Client::sign_in(&host, &found(false), Some(&wrong)).unwrap_err();
    assert!(matches!(failed, Error::WrongLogin { .. }), "{failed}");
    let client = Client::sign_in(&host, &found(false), Some(&login())).unwrap();
    assert_eq!(client.version(), "v0.107.43");
    // rewrites there cannot be switched off: every one is on
    assert_eq!(
        client.rewrites().unwrap(),
        [Rewrite { name: "nas.home".to_string(), answer: "192.168.7.20".to_string(), on: true }]
    );
    assert_eq!(client.add_rewrite("tv.home", ip("192.168.7.30")).unwrap(), Added::Added);
    assert!(client.remove_rewrite("tv.home", ip("192.168.7.30")).unwrap());
}

#[test]
fn a_release_older_than_the_oldest_tried_is_refused_in_plain_words() {
    let fixture = common::minimal_rw("adguard-too-old");
    let fake = FakeAdGuard::new();
    {
        let mut state = fake.state();
        state.legacy = true;
        state.version = "v0.107.42".to_string();
    }
    fake.serve(&fixture, WEB);
    let failed = Client::sign_in(&as_host(&fixture), &found(false), Some(&login())).unwrap_err();
    assert_eq!(
        failed.to_string(),
        "AdGuard Home v0.107.42 is too old for moi, which needs v0.107.43 or newer: update AdGuard Home"
    );
    assert_eq!(fake.state().sessions, Vec::<String>::new(), "the session it opened to find out is closed again");
    // newer ones, and builds without a number, are not held to be old
    for version in ["v0.108.0-b.91", "v1.1.0-b.2", "v2.0.0", "edge"] {
        fake.state().version = version.to_string();
        let client = Client::sign_in(&as_host(&fixture), &found(false), Some(&login())).unwrap();
        assert_eq!(client.version(), version);
    }
}

#[test]
fn one_without_a_login_is_used_without_one_and_a_session_is_closed_when_done() {
    let fixture = common::minimal_rw("adguard-sessions");
    let host = as_host(&fixture);
    let open = FakeAdGuard::new();
    open.state().login = None;
    open.serve(&fixture, WEB);
    let client = Client::sign_in(&host, &found(false), Some(&login())).unwrap();
    assert_eq!(client.rewrites().unwrap(), []);
    drop(client);
    assert_eq!(open.state().logins, 0);
    assert_eq!(open.asked("GET /control/logout"), 0);

    let fake = FakeAdGuard::new();
    fake.serve(&fixture, WEB);
    let client = Client::sign_in(&host, &found(false), Some(&login())).unwrap();
    assert_eq!(fake.state().sessions.len(), 1);
    // the cookie is not in what a log would print
    assert_eq!(format!("{client:?}"), "adguard::Client(http://127.0.0.1:8085 v1.0.2)");
    assert_eq!(format!("{:?}", login()), "Login(owner, ***)");
    drop(client);
    assert_eq!(fake.state().sessions, Vec::<String>::new());
}

#[test]
fn a_session_that_ended_is_said_once_and_nothing_is_asked_after_it() {
    let (_fixture, fake, client) = signed_in("adguard-session-ended");
    fake.state().sessions.clear();
    let failed = client.rewrites().unwrap_err();
    assert_eq!(failed.to_string(), "AdGuard Home no longer accepts the session; sign in again");
    let asked = fake.state().requests.len();
    assert!(matches!(client.add_rewrite("nas.home", ip("192.168.7.20")), Err(Error::SignedOut)));
    assert!(matches!(client.dhcp(), Err(Error::SignedOut)));
    drop(client);
    assert_eq!(fake.state().requests.len(), asked, "{:?}", fake.state().requests);
    assert_eq!(fake.state().logins, 1, "and no login was tried again");
}

// ------------------------------------------------------------------------------------------ rewrites

#[test]
fn a_rewrite_is_added_once_and_a_name_that_goes_elsewhere_is_reported_and_left() {
    let (_fixture, fake, client) = signed_in("adguard-rewrites-add");
    fake.add_rewrite("printer.home", "192.168.7.77");
    assert_eq!(client.add_rewrite("*.home", ip("192.168.7.10")).unwrap(), Added::Added);
    assert_eq!(client.add_rewrite("nas.home", ip("192.168.7.20")).unwrap(), Added::Added);
    // again: the real one would list it twice
    assert_eq!(client.add_rewrite("nas.home", ip("192.168.7.20")).unwrap(), Added::Already);
    assert_eq!(client.add_rewrite("NAS.home.", ip("192.168.7.20")).unwrap(), Added::Already);
    // the owner's printer is not moved
    assert_eq!(
        client.add_rewrite("printer.home", ip("192.168.7.10")).unwrap(),
        Added::Elsewhere(vec!["192.168.7.77".to_string()])
    );
    assert_eq!(
        fake.rewrites(),
        [("printer.home", "192.168.7.77"), ("*.home", "192.168.7.10"), ("nas.home", "192.168.7.20")]
            .map(|(name, answer)| (name.to_string(), answer.to_string()))
    );
    assert_eq!(fake.asked("POST /control/rewrite/add"), 2);
    // one that somebody switched off stays off, and is said
    fake.state().rewrites[2]["enabled"] = json!(false);
    assert_eq!(client.add_rewrite("nas.home", ip("192.168.7.20")).unwrap(), Added::SwitchedOff);
    assert_eq!(
        client.rewrites().unwrap()[2],
        Rewrite { name: "nas.home".to_string(), answer: "192.168.7.20".to_string(), on: false }
    );
    assert_eq!(fake.asked("POST /control/rewrite/add"), 2);
}

#[test]
fn removing_takes_the_one_rewrite_and_nothing_else() {
    let (_fixture, fake, client) = signed_in("adguard-rewrites-remove");
    fake.add_rewrite("nas.home", "192.168.7.20");
    fake.add_rewrite("Media.Home", "192.168.7.20");
    fake.add_rewrite("alias.home", "nas.home");
    // the same name to another address is somebody else's
    assert!(!client.remove_rewrite("nas.home", ip("192.168.7.21")).unwrap());
    assert!(!client.remove_rewrite("gone.home", ip("192.168.7.20")).unwrap());
    assert_eq!(fake.asked("POST /control/rewrite/delete"), 0);
    // spelled as AdGuard Home holds it
    assert!(client.remove_rewrite("media.home", ip("192.168.7.20")).unwrap());
    assert_eq!(
        fake.rewrites(),
        [("nas.home", "192.168.7.20"), ("alias.home", "nas.home")].map(|(n, a)| (n.to_string(), a.to_string()))
    );
    // nothing but rewrites was touched in all of this
    assert!(fake.state().settings.is_empty());
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
}

// ------------------------------------------------------------------------------------------ DNS

#[test]
fn asking_its_dns_server_says_what_came_back() {
    let (fixture, fake, client) = signed_in("adguard-ask");
    fake.add_rewrite("*.home", "192.168.7.10");
    fake.add_rewrite("nas.home", "fd00::20");
    let answer = client.ask("anything.home").unwrap();
    assert_eq!((answer.code.as_str(), answer.addresses), ("NOERROR", vec![ip("192.168.7.10")]));
    // both kinds of address are asked for
    assert_eq!(client.ask("nas.home.").unwrap().addresses, vec![ip("192.168.7.10"), ip("fd00::20")]);
    let answer = client.ask("nothing.example").unwrap();
    assert_eq!((answer.code.as_str(), answer.addresses), ("NXDOMAIN", vec![]));
    // what is not a name is not sent
    let failed = client.ask("a..b").unwrap_err();
    assert!(matches!(&failed, Error::DnsNotAnswering { reason, .. } if reason.contains("not a DNS name")), "{failed}");
    // the web page answers and the DNS server does not: said as that
    let silent = common::minimal_rw("adguard-ask-silent");
    fake.serve(&silent, WEB);
    let client = Client::sign_in(&as_host(&silent), &found(false), Some(&login())).unwrap();
    let failed = client.ask("nas.home").unwrap_err();
    assert!(matches!(&failed, Error::DnsNotAnswering { server, .. } if server == "127.0.0.1:53"), "{failed}");
    // behind published ports, the question goes where Docker publishes the DNS server
    fake.serve_dns(&fixture, "192.168.7.2:5300");
    let published = Found { host_network: false, dns: Some(("192.168.7.2".to_string(), 5300)), ..found(false) };
    let client = Client::sign_in(&as_host(&fixture), &published, Some(&login())).unwrap();
    assert_eq!(client.ask("x.home").unwrap().addresses, vec![ip("192.168.7.10")]);
    // and anybody's DNS server can be asked without a session
    let answer = adguard::query_at(fixture.as_ref(), "192.168.7.2", 5300, "x.home", Duration::from_secs(1)).unwrap();
    assert_eq!(answer.addresses, vec![ip("192.168.7.10")]);
}

// ------------------------------------------------------------------------------------------ DHCP

fn range() -> DhcpRange {
    DhcpRange {
        interface: "enp3s0".to_string(),
        gateway: Ipv4Addr::new(192, 168, 7, 1),
        subnet_mask: Ipv4Addr::new(255, 255, 255, 0),
        first: Ipv4Addr::new(192, 168, 7, 100),
        last: Ipv4Addr::new(192, 168, 7, 200),
        lease: Duration::from_secs(24 * 3600),
    }
}

#[test]
fn dhcp_is_read_and_switched_on_with_the_range_given() {
    let (_fixture, fake, client) = signed_in("adguard-dhcp");
    assert_eq!(client.dhcp().unwrap(), Dhcp { on: false, interface: None, range: None });
    assert_eq!(client.other_dhcp("enp3s0"), OtherDhcp::None);
    client.dhcp_on(&range()).unwrap();
    assert_eq!(
        fake.state().dhcp["v4"],
        json!({
            "gateway_ip": "192.168.7.1", "subnet_mask": "255.255.255.0",
            "range_start": "192.168.7.100", "range_end": "192.168.7.200", "lease_duration": 86400,
        })
    );
    assert_eq!(
        client.dhcp().unwrap(),
        Dhcp {
            on: true,
            interface: Some("enp3s0".to_string()),
            range: Some((Ipv4Addr::new(192, 168, 7, 100), Ipv4Addr::new(192, 168, 7, 200))),
        }
    );
}

#[test]
fn dhcp_is_not_switched_on_beside_another_server_nor_when_that_could_not_be_found_out() {
    let (fixture, fake, client) = signed_in("adguard-dhcp-refuses");
    // the router answers moi's own question; AdGuard Home's misses it, as it misses one on Linux
    fake::network(&fixture, "enp3s0", "192.168.7.10/24", &[Ipv4Addr::new(192, 168, 7, 1)]);
    assert_eq!(client.other_dhcp("enp3s0"), OtherDhcp::Answers);
    let failed = client.dhcp_on(&range()).unwrap_err();
    assert!(matches!(&failed, Error::OtherDhcpServer { interface } if interface == "enp3s0"), "{failed}");
    // moi hears none, AdGuard Home finds one
    fake::network(&fixture, "enp3s0", "192.168.7.10/24", &[]);
    fake.state().other_dhcp = json!({ "found": "yes" });
    assert_eq!(client.other_dhcp("enp3s0"), OtherDhcp::Answers);
    // moi cannot ask: a card without an IPv4 network
    fixture.add_command("ip -4 -o addr show dev enp3s0", 0, "");
    assert_eq!(client.other_dhcp("enp3s0"), OtherDhcp::Unknown("enp3s0 has no IPv4 network".to_string()));
    let failed = client.dhcp_on(&range()).unwrap_err();
    assert!(matches!(&failed, Error::OtherDhcpUnknown { .. }), "{failed}");
    fake::network(&fixture, "enp3s0", "192.168.7.10/24", &[]);
    // AdGuard Home could not ask the network
    fake.state().other_dhcp =
        json!({ "found": "error", "error": "receiving packet: resource temporarily unavailable" });
    let failed = client.dhcp_on(&range()).unwrap_err();
    assert_eq!(
        failed.to_string(),
        "whether another DHCP server answers on enp3s0 could not be found out (receiving packet: resource temporarily unavailable), so DHCP was not switched on"
    );
    // or did not answer the question at all
    fake.state().other_dhcp = Value::Null;
    let failed = client.dhcp_on(&range()).unwrap_err();
    assert!(matches!(&failed, Error::OtherDhcpUnknown { reason, .. } if reason.contains("answered 500")), "{failed}");
    // behind published ports DHCP cannot work: refused before anything is asked
    fake.state().other_dhcp = json!({ "found": "no" });
    let asked = fake.asked("POST /control/dhcp/find_active_dhcp");
    let bridged = Found { host_network: false, ..found(false) };
    let other = Client::sign_in(&as_host(&fixture), &bridged, Some(&login())).unwrap();
    let failed = other.dhcp_on(&range()).unwrap_err();
    assert!(matches!(failed, Error::DhcpNeedsHostNetwork { .. }), "{failed}");
    assert_eq!(fake.asked("POST /control/dhcp/find_active_dhcp"), asked);
    // in none of these was it switched on
    assert_eq!(fake.asked("POST /control/dhcp/set_config"), 0);
    assert_eq!(fake.state().dhcp["enabled"], false);
}

#[test]
fn on_other_hardware_moi_s_own_listens_on_this_machine_s_address_and_another_s_is_left_alone() {
    let fixture = atlas("adguard-listen-here");
    let host = as_host(&fixture);
    let config = "http:\n  address: 0.0.0.0:8085\ndns:\n  bind_hosts:\n    - 127.0.0.1\n    - 192.168.1.10\n  port: 53\nfiltering:\n  rewrites:\n    - domain: '*.home'\n      answer: 192.168.1.10\n";
    for (dir, compose) in
        [("/opt/services/adguard", adguard::compose()), ("/opt/services/theirs", "services: {}\n".to_string())]
    {
        host.create_dir_all(&Path::new(dir).join("conf"), 0o755).unwrap();
        host.write(&Path::new(dir).join("compose.yaml"), compose.as_bytes(), 0o644).unwrap();
        host.write(&Path::new(dir).join("conf/AdGuardHome.yaml"), config.as_bytes(), 0o600).unwrap();
    }
    let here = ip("192.168.7.20");
    // a dry run says what it would do and changes nothing
    assert_eq!(
        adguard::listen_here(host.as_ref(), Path::new("/opt/services/adguard"), here, true).unwrap(),
        ["192.168.1.10"]
    );
    let read = |dir: &str| host.read_to_string(&Path::new(dir).join("conf/AdGuardHome.yaml")).unwrap();
    assert_eq!(read("/opt/services/adguard"), config);
    // moi's own: the old address goes, loopback and everything else in the file stay
    assert_eq!(
        adguard::listen_here(host.as_ref(), Path::new("/opt/services/adguard"), here, false).unwrap(),
        ["192.168.1.10"]
    );
    assert_eq!(
        read("/opt/services/adguard"),
        config.replacen("    - 192.168.1.10\n  port", "    - 192.168.7.20\n  port", 1)
    );
    // once there, nothing more to do
    assert!(adguard::listen_here(host.as_ref(), Path::new("/opt/services/adguard"), here, false).unwrap().is_empty());
    // somebody else's is not touched
    assert!(adguard::listen_here(host.as_ref(), Path::new("/opt/services/theirs"), here, false).unwrap().is_empty());
    assert_eq!(read("/opt/services/theirs"), config);
}
