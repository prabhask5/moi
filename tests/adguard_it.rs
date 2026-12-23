//! AdGuard Home for real (ARCHITECTURE.md § AdGuard Home): moi's own, installed from moi's compose file
//! on the host's network, set up, signed in, its rewrites asked through its DNS server, a restart; and
//! one of its older releases behind published ports that `scripts/it-services.sh` set up the way its own
//! page would. DHCP is only read here: none is ever switched on in CI. Ignored without `MOI_IT=1`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::IpAddr;
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use cestmoi::adguard::{self, Added, Client, Dhcp, DhcpRange, Error, Found, Login, OtherDhcp, Rewrite, Setup, State};
use cestmoi::docker::Docker;
use cestmoi::host::{Host, RealHost};
use serde_json::Value;

fn login() -> Login {
    Login { username: "moi".to_string(), password: "fake-password".to_string() }
}

fn wrong_login() -> Login {
    Login { username: "moi".to_string(), password: "fake-wrong".to_string() }
}

fn ip(text: &str) -> IpAddr {
    text.parse().unwrap()
}

fn docker(args: &[&str]) {
    let out = Command::new("docker").args(args).output().unwrap();
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// `find`'s word on one container, asked until `ready` holds (a container takes a moment to answer).
fn wait_for(host: &Arc<dyn Host>, container: &str, ready: impl Fn(&Found) -> bool) -> Found {
    let mut last = None;
    for _ in 0..60 {
        let all = adguard::find(host, &Docker::new(host.clone())).unwrap();
        last = all.into_iter().find(|f| f.container == container);
        if last.as_ref().is_some_and(&ready) {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
    }
    last.unwrap_or_else(|| panic!("no container {container} was found"))
}

/// What the web page says at `path`, read with a session of the test's own.
fn read(host: &Arc<dyn Host>, web: &str, path: &str) -> Value {
    let http = cestmoi::net::Client::new(host.clone());
    let json = [("Content-Type".to_string(), "application/json".to_string())];
    let body = r#"{"name":"moi","password":"fake-password"}"#;
    let signed = http.send("POST", &format!("{web}/control/login"), &json, Some(body.as_bytes())).unwrap();
    let cookie = signed.header("set-cookie").unwrap().split(';').next().unwrap().to_string();
    let cookie = [("Cookie".to_string(), cookie)];
    let answer = http.send("GET", &format!("{web}{path}"), &cookie, None).unwrap();
    http.send("GET", &format!("{web}/control/logout"), &cookie, None).unwrap();
    assert_eq!(answer.status, 200, "{path}: {}", answer.text());
    serde_json::from_slice(&answer.body).unwrap()
}

/// Rewrites with a wildcard, asked through the DNS server, and taken away again.
fn rewrites_answer(client: &Client) {
    assert_eq!(client.add_rewrite("*.home", ip("192.168.7.10")).unwrap(), Added::Added);
    assert_eq!(client.add_rewrite("nas.home", ip("192.168.7.20")).unwrap(), Added::Added);
    assert_eq!(client.add_rewrite("nas.home", ip("192.168.7.20")).unwrap(), Added::Already);
    assert_eq!(
        client.add_rewrite("nas.home", ip("192.168.7.21")).unwrap(),
        Added::Elsewhere(vec!["192.168.7.20".to_string()])
    );
    let listed = client.rewrites().unwrap();
    assert_eq!(
        listed,
        [("*.home", "192.168.7.10"), ("nas.home", "192.168.7.20")].map(|(name, answer)| Rewrite {
            name: name.to_string(),
            answer: answer.to_string(),
            on: true
        })
    );
    let answer = client.ask("anything.at.all.home").unwrap();
    assert_eq!((answer.code.as_str(), answer.addresses), ("NOERROR", vec![ip("192.168.7.10")]));
    assert_eq!(client.ask("nas.home").unwrap().addresses, vec![ip("192.168.7.20")]);
}

/// One question to a DNS server over TCP, of any type: the answer's code and how many records it holds.
fn records(server: IpAddr, name: &str, kind: u16) -> (u8, u16) {
    use std::io::{Read, Write};
    let mut query = vec![0x4d, 0x4f, 0x01, 0x00, 0, 1, 0, 0, 0, 0, 0, 0];
    for label in name.split('.') {
        query.push(u8::try_from(label.len()).unwrap());
        query.extend_from_slice(label.as_bytes());
    }
    query.extend_from_slice(&[0]);
    query.extend_from_slice(&kind.to_be_bytes());
    query.extend_from_slice(&[0, 1]);
    let mut stream = std::net::TcpStream::connect((server, 53)).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut framed = u16::try_from(query.len()).unwrap().to_be_bytes().to_vec();
    framed.extend(query);
    stream.write_all(&framed).unwrap();
    let mut length = [0_u8; 2];
    stream.read_exact(&mut length).unwrap();
    let mut answer = vec![0_u8; usize::from(u16::from_be_bytes(length))];
    stream.read_exact(&mut answer).unwrap();
    (answer[3] & 0x0f, u16::from_be_bytes([answer[6], answer[7]]))
}

/// A name the house answers with a rewrite has an address of the house and nothing else: no IPv6
/// address and no HTTPS record (type 65) from outside that would send a browser or a TV elsewhere.
fn the_houses_answer_wins(server: IpAddr) {
    assert_eq!(records(server, "tv.anything.home", 1), (0, 1));
    assert_eq!(records(server, "tv.anything.home", 28), (0, 0));
    assert_eq!(records(server, "tv.anything.home", 65), (0, 0));
}

fn rewrites_go(client: &Client) {
    assert!(client.remove_rewrite("nas.home", ip("192.168.7.20")).unwrap());
    assert!(!client.remove_rewrite("nas.home", ip("192.168.7.20")).unwrap());
    // the name falls under the wildcard again
    assert_eq!(client.ask("nas.home").unwrap().addresses, vec![ip("192.168.7.10")]);
    assert!(client.remove_rewrite("*.home", ip("192.168.7.10")).unwrap());
    assert_eq!(client.rewrites().unwrap(), []);
    assert_eq!(client.ask("nas.home").unwrap().addresses, Vec::<IpAddr>::new());
}

/// The house's look at moi's own AdGuard Home with a login it refuses.
fn the_wrong_login_is_sent_once(host: &Arc<dyn Host>) {
    let dir = PathBuf::from(std::env::var("MOI_IT_ADGUARD_DIR").unwrap()).with_extension("moi");
    std::fs::create_dir_all(&dir).unwrap();
    let config = format!(
        "[server]\nname = \"moi-it\"\n\n[state]\ndir = \"{}\"\n\n[adguard]\nusername = \"moi\"\npassword = \"secret:adguard_password\"\n",
        dir.join("state").display()
    );
    std::fs::write(dir.join("moi.toml"), config).unwrap();
    std::fs::write(dir.join("secrets.toml"), "[secrets]\nadguard_password = \"fake-wrong\"\n").unwrap();
    std::fs::set_permissions(dir.join("secrets.toml"), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let paths = cestmoi::config::Paths::new(dir.join("moi.toml"), Some(dir.join("secrets.toml")));
    let loaded = cestmoi::config::load(host.as_ref(), &paths).unwrap();
    let state = cestmoi::state::StateDir::new(dir.join("state"));
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();
    let cx = cestmoi::routes::Cx { host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(host.clone());
    let mut said = Vec::new();
    for _ in 0..6 {
        said.push(cestmoi::house::session(&cx, &docker).map(|_| ()).unwrap_err());
    }
    assert!(said[0].contains("moi"), "{said:?}");
    assert!(said[1..].iter().all(|why| why.starts_with("AdGuard Home refused the login moi has")), "{said:?}");
    let found = wait_for(host, adguard::CONTAINER, |f| f.state == State::NeedsLogin);
    Client::sign_in(host, &found, Some(&login())).expect("the address is not locked out");
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
#[ignore = "needs MOI_IT services (Docker, a directory at MOI_IT_ADGUARD_DIR, an address for port 53 at MOI_IT_ADGUARD_DNS)"]
fn moi_s_own_adguard_home_is_installed_set_up_and_answers_through_a_restart() {
    let dir = PathBuf::from(std::env::var("MOI_IT_ADGUARD_DIR").expect("MOI_IT_ADGUARD_DIR"));
    let dns_address = ip(&std::env::var("MOI_IT_ADGUARD_DNS").expect("MOI_IT_ADGUARD_DNS"));
    let host: Arc<dyn Host> = Arc::new(RealHost::new());

    // installed the way a command will: moi's compose file, written and started by the caller
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("compose.yaml");
    std::fs::write(&file, adguard::compose()).unwrap();
    docker(&["compose", "-f", file.to_str().unwrap(), "up", "-d"]);
    let found = wait_for(&host, adguard::CONTAINER, |f| f.state == State::NotSetUp);
    assert_eq!(
        found,
        Found {
            container: adguard::CONTAINER.to_string(),
            version: Some(adguard::VERSION.to_string()),
            mine: true,
            host_network: true,
            web: Some(format!("http://127.0.0.1:{}", adguard::WEB_PORT)),
            dns: None,
            state: State::NotSetUp,
        }
    );
    let web = found.web.clone().unwrap();
    let failed = Client::sign_in(&host, &found, Some(&login())).unwrap_err();
    assert!(matches!(failed, Error::NotSetUp { .. }), "{failed}");

    // set up, with moi's defaults
    let client = adguard::setup(&host, &found, &Setup { login: login(), dns_address }).unwrap();
    assert_eq!(client.version(), adguard::VERSION);
    let dns = read(&host, &web, "/control/dns_info");
    assert_eq!(dns["upstream_dns"], serde_json::json!(["https://dns.quad9.net/dns-query", "1.1.1.1"]));
    assert_eq!(dns["bootstrap_dns"], serde_json::json!(["9.9.9.9", "149.112.112.112"]));
    assert_eq!(
        (&dns["upstream_mode"], &dns["dnssec_enabled"], &dns["cache_optimistic"], &dns["ratelimit"]),
        (&"load_balance".into(), &true.into(), &true.into(), &0.into()),
        "{dns}"
    );
    let filtering = read(&host, &web, "/control/filtering/status");
    assert_eq!((&filtering["enabled"], &filtering["interval"]), (&true.into(), &24.into()), "{filtering}");
    let on: Vec<&str> = filtering["filters"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|f| f["enabled"] == true)
        .filter_map(|f| f["name"].as_str())
        .collect();
    assert_eq!(on, ["AdGuard DNS filter"]);
    let statistics = read(&host, &web, "/control/stats/config");
    assert_eq!((&statistics["enabled"], &statistics["interval"]), (&true.into(), &86_400_000_u64.into()));
    let log = read(&host, &web, "/control/querylog/config");
    assert_eq!((&log["enabled"], &log["interval"]), (&true.into(), &7_776_000_000_u64.into()));

    // it is found as one that wants a login now, and cannot be set up a second time
    let found = wait_for(&host, adguard::CONTAINER, |f| f.state == State::NeedsLogin);
    assert_eq!(found.state, State::NeedsLogin);
    let again = adguard::setup(&host, &found, &Setup { login: login(), dns_address }).unwrap_err();
    assert!(matches!(again, Error::AlreadySetUp { .. }), "{again}");
    // a wrong login, once (five lock the address out)
    let failed = Client::sign_in(&host, &found, Some(&wrong_login())).unwrap_err();
    assert!(matches!(failed, Error::WrongLogin { .. }), "{failed}");
    let failed = Client::sign_in(&host, &found, None).unwrap_err();
    assert!(matches!(failed, Error::NeedsLogin { .. }), "{failed}");

    rewrites_answer(&client);
    the_houses_answer_wins(dns_address);
    assert_eq!(client.dhcp().unwrap(), Dhcp { on: false, interface: None, range: None });

    // another DHCP server answers on the bridge of scripts/it-services.sh: AdGuard Home finds it, and
    // its own is not switched on beside it
    let interface = std::env::var("MOI_IT_DHCP_INTERFACE").expect("MOI_IT_DHCP_INTERFACE");
    // moi's own question hears dnsmasq (AdGuard Home's own does not: its discover from 0.0.0.0 to
    // the network's broadcast address is dropped by Linux)
    assert_eq!(cestmoi::dhcp::servers(host.as_ref(), &interface), Ok(vec!["10.231.0.2".parse().unwrap()]));
    assert_eq!(client.other_dhcp(&interface), OtherDhcp::Answers);
    let range = DhcpRange {
        interface: interface.clone(),
        gateway: "10.231.0.1".parse().unwrap(),
        subnet_mask: "255.255.255.0".parse().unwrap(),
        first: "10.231.0.50".parse().unwrap(),
        last: "10.231.0.90".parse().unwrap(),
        lease: Duration::from_secs(3600),
    };
    let refused = client.dhcp_on(&range).unwrap_err();
    assert!(matches!(&refused, Error::OtherDhcpServer { interface: i } if *i == interface), "{refused}");
    assert_eq!(client.dhcp().unwrap(), Dhcp { on: false, interface: None, range: None });

    // a login that is wrong is sent once and never again by the daemon's looks: six of them, and the
    // right one still gets in (five wrong ones lock an address out)
    the_wrong_login_is_sent_once(&host);

    // a restart: the rewrites are still there, still answered, and the session still holds
    docker(&["restart", adguard::CONTAINER]);
    wait_for(&host, adguard::CONTAINER, |f| f.state == State::NeedsLogin);
    assert_eq!(client.rewrites().unwrap().len(), 2);
    let mut answer = client.ask("after.restart.home");
    for _ in 0..30 {
        // the web page is up a moment before the DNS server
        if answer.is_ok() {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        answer = client.ask("after.restart.home");
    }
    assert_eq!(answer.unwrap().addresses, vec![ip("192.168.7.10")]);
    rewrites_go(&client);
}

#[test]
#[ignore = "needs MOI_IT services (AdGuard Home v0.107.43 at MOI_IT_ADGUARD_OLD_URL, its DNS server at MOI_IT_ADGUARD_OLD_DNS)"]
fn the_oldest_release_moi_talks_to_signs_in_and_keeps_rewrites() {
    let web = std::env::var("MOI_IT_ADGUARD_OLD_URL").expect("MOI_IT_ADGUARD_OLD_URL");
    let dns = std::env::var("MOI_IT_ADGUARD_OLD_DNS").expect("MOI_IT_ADGUARD_OLD_DNS");
    let (dns_address, dns_port) = dns.rsplit_once(':').unwrap();
    let host: Arc<dyn Host> = Arc::new(RealHost::new());
    // behind published ports, as Docker describes it
    let found = wait_for(&host, "moi-it-adguard-old", |_| true);
    assert!(!found.mine && !found.host_network, "{found:?}");
    assert_eq!(found.version.as_deref(), Some(adguard::OLDEST));
    assert_eq!(found.dns, Some((dns_address.to_string(), dns_port.parse().unwrap())));
    // its configuration file is root's, and the tests are not root: where its web page is comes from the script
    let found = Found { web: Some(web), state: State::NeedsLogin, ..found };

    let failed = adguard::setup(&host, &found, &Setup { login: login(), dns_address: ip("0.0.0.0") }).unwrap_err();
    assert!(matches!(failed, Error::NotMine { .. }), "{failed}");
    let failed = Client::sign_in(&host, &found, Some(&wrong_login())).unwrap_err();
    assert!(matches!(failed, Error::WrongLogin { .. }), "{failed}");
    let client = Client::sign_in(&host, &found, Some(&login())).unwrap();
    assert_eq!(client.version(), adguard::OLDEST);
    rewrites_answer(&client);
    assert_eq!(client.dhcp().unwrap(), Dhcp { on: false, interface: None, range: None });
    rewrites_go(&client);
}
