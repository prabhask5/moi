//! Where alerts go, for real (ARCHITECTURE.md § Alerts): the group of `moi init` against Uptime Kuma
//! 1.23 and 2 of `scripts/it-services.sh`, whose test notifications go to a mail server that keeps
//! what it gets and to a local ntfy; the status page, made once; and moi's own Kuma, installed from
//! moi's compose file and given its first user. Ignored without `MOI_IT=1`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use cestmoi::config::{self, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::{Host, RealHost};
use cestmoi::init::groups::{Flags, Session};
use cestmoi::init::monitors::{self as group, Answers};
use cestmoi::monitors::kuma::Kuma;
use cestmoi::monitors::{self, alerts, install, page};
use cestmoi::state::StateDir;
use common::server;
use serde_json::{Value, json};

const USER: &str = "moi-it";
const PASSWORD: &str = "FAKE-Kuma-passw0rd-for-CI!";

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name}"))
}

/// What a real address answers, as JSON.
fn read(host: &Arc<dyn Host>, url: &str) -> Value {
    serde_json::from_str(&fetch(host, url)).unwrap_or_else(|e| panic!("{url}: {e}"))
}

fn fetch(host: &Arc<dyn Host>, url: &str) -> String {
    let response = cestmoi::net::Client::new(Arc::clone(host))
        .send("GET", url, &[], None)
        .unwrap_or_else(|e| panic!("{url}: {e}"));
    response.text()
}

/// The fixture's network is the real one: only the integration job does this, against its own containers.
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

fn run(server: &server::Server, answers: Answers) -> (String, Vec<String>) {
    let found = cestmoi::init::discover(&server.host);
    let flags = Flags { yes: true, alerts_flags: answers, ..Flags::default() };
    let mut out = Vec::new();
    let paths = Paths::new("/etc/moi/moi.toml".into(), None);
    let mut session = Session {
        host: &server.host,
        paths: &paths,
        flags: &flags,
        found: &found,
        change: true,
        first: false,
        out: &mut out,
        open: Vec::new(),
    };
    let result = group::ask(&mut session);
    let open = session.open.clone();
    if let Err(e) = result {
        panic!("{e}\n{}", String::from_utf8_lossy(&out));
    }
    (String::from_utf8(out).unwrap(), open)
}

/// The group on a server whose Kuma is the real one at `url`: email and phone are made, tested where
/// they really arrive, and carried by moi's monitors; what was in Kuma before is as it was; the
/// status page is made once.
fn against_a_real_kuma(test: &str, url: &str) {
    let real: Arc<dyn Host> = Arc::new(RealHost::new());
    let server = server::named("shared").open(test);
    server.fixture.set_http(real_network());
    server.fixture.set_now(std::time::SystemTime::now());
    let host = Arc::clone(&server.host);
    let text = format!(
        "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[checks.resources]\n\n[monitors.kuma]\nurl = \"{url}\"\ncontainers = false\nusername = \"{USER}\"\npassword = \"secret:kuma_password\"\n"
    );
    common::write_config(&server.fixture, &text, Some(&format!("[secrets]\nkuma_password = \"{PASSWORD}\"\n")));
    for (file, value) in [("key", "FAKE-smtp-password"), ("token", "")] {
        host.create_dir_all(Path::new("/root"), 0o700).unwrap();
        host.write(&Path::new("/root").join(file), value.as_bytes(), 0o600).unwrap();
    }

    // a fresh Kuma has no user yet (the other integration tests make the same one)
    let mut kuma = Kuma::connect(&host, url).unwrap();
    if kuma.needs_setup().unwrap() {
        kuma.setup(USER, PASSWORD).unwrap();
    }
    drop(kuma);
    // Kuma sends its list of notifications at login, and afterwards only to the session that changed it
    let login = || {
        let mut kuma = Kuma::connect(&host, url).unwrap();
        kuma.login(USER, PASSWORD).unwrap();
        kuma
    };
    let mut kuma = login();
    eprintln!("Uptime Kuma {}", kuma.version);
    // what somebody set up before moi: a notification and a status page
    if !kuma.notifications().unwrap().iter().any(|n| n.name == "Theirs") {
        let theirs = json!({ "name": "Theirs", "type": "webhook", "webhookURL": "http://moi-it-mail:8025/", "webhookContentType": "json", "isDefault": false, "applyExisting": false });
        kuma.save_notification(&theirs, None).unwrap();
    }
    if kuma.status_page("theirs").unwrap().is_none() {
        kuma.add_status_page("Theirs", "theirs").unwrap();
    }
    let theirs = |kuma: &mut Kuma| {
        let notification = kuma.notifications().unwrap().into_iter().find(|n| n.name == "Theirs").unwrap();
        (notification.id, notification.config.clone(), notification.is_default, kuma.status_page("theirs").unwrap())
    };
    let before = theirs(&mut kuma);
    // a second run of this test on the same Kuma (the stage is tried again after a failure) finds the
    // first one's page and notifications, which are then somebody's: moi's own get another name
    let first_time = kuma.status_page(page::SLUG).unwrap().is_none();
    let others = kuma.notifications().unwrap().len();

    // ---- email and phone, through the mail server and the ntfy the job started
    let (smtp_host, smtp_port) =
        var("MOI_IT_MAIL_SMTP").split_once(':').map(|(h, p)| (h.to_string(), p.parse().unwrap())).unwrap();
    let recipient = format!("{test}@example.com");
    let flags = Answers {
        alerts: Some("both".to_string()),
        smtp_host: Some(smtp_host.clone()),
        smtp_port: Some(smtp_port),
        email_user: Some("moi".to_string()),
        email_key_file: Some("/root/key".into()),
        email_from: Some("alerts@example.com".to_string()),
        email_to: Some(recipient.clone()),
        ntfy_server: Some(var("MOI_IT_NTFY_SERVER")),
        no_watchdog: true,
        status_page: true,
        status_title: Some("Myserver, for real".to_string()),
        status_description: Some("How it is.".to_string()),
        status_footer: Some("Run by nobody real.".to_string()),
        ..Answers::default()
    };
    let (out, open) = run(&server, flags.clone());
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let loaded = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let chosen = loaded.config.monitors.kuma.notifications.clone();
    assert!(chosen.len() == 2 && chosen[0].starts_with(alerts::EMAIL) && chosen[1].starts_with(alerts::PHONE), "{out}");
    if first_time {
        assert_eq!(chosen, [alerts::EMAIL, alerts::PHONE]);
    }

    // the test email is in the mail server, from and to whom moi said
    let mail = read(&real, &format!("{}/api/v1/search?query=to:{recipient}", var("MOI_IT_MAIL_URL")));
    let message = &mail["messages"][0];
    assert_eq!(message["From"]["Address"], "alerts@example.com", "{mail}");
    assert_eq!(message["To"][0]["Address"], recipient.as_str(), "{mail}");
    // … and the test push is on moi's topic at the ntfy
    let state = StateDir::new("/var/lib/moi");
    let db = state.open_db(host.as_ref()).unwrap();
    let made = alerts::made(&db);
    let mut kuma = login();
    let all = kuma.notifications().unwrap();
    let phone = all.iter().find(|n| Some(n.id) == made.phone).unwrap_or_else(|| panic!("{all:?}"));
    let topic = phone.config["ntfytopic"].as_str().unwrap();
    assert!(topic.starts_with("moi-"), "{topic}");
    let pushes = fetch(&real, &format!("{}/{topic}/json?poll=1", var("MOI_IT_NTFY_URL")));
    assert!(pushes.contains("\"event\":\"message\""), "nothing arrived on the topic: {pushes}");

    // every monitor of moi's carries both; Kuma itself says so
    let inventory = kuma.refresh().unwrap();
    let bindings = monitors::bindings(&db).unwrap();
    assert!(!bindings.is_empty(), "{out}");
    let mine: Vec<i64> = bindings.iter().filter_map(|b| b.kuma_id).collect();
    for monitor in inventory.monitors.iter().filter(|m| mine.contains(&m.id)) {
        let mut has = monitor.notifications.clone();
        has.sort_unstable();
        assert_eq!(has, chosen, "{}", monitor.name);
    }
    // the screen's line comes from what the sync stored
    let told = monitors::who_is_told(&loaded.config, &db);
    assert_eq!(told.places, ["email", "phone"]);

    // `moi monitors test`'s work: through each place again
    let tested = alerts::test(&mut kuma, &loaded.config.monitors.kuma.notifications).unwrap();
    assert!(tested.iter().all(|t| t.error.is_none()), "{tested:?}");

    // ---- the status page: made with what was said, for anybody to read
    let public = read(&real, &format!("{url}/api/status-page/{}", page::SLUG));
    assert_eq!(public["config"]["title"], "Myserver, for real", "{public}");
    assert_eq!(public["config"]["description"], "How it is.");
    assert_eq!(public["config"]["footerText"], "Run by nobody real.");
    assert_eq!(public["config"]["customCSS"], page::CSS);
    assert_eq!(public["config"]["theme"], "auto");
    if first_time {
        let shown: Vec<i64> = public["publicGroupList"][0]["monitorList"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|m| m["id"].as_i64())
            .collect();
        assert!(!shown.is_empty() && shown.iter().all(|id| mine.contains(id)), "{public}");
    }

    // ---- again, with other words: nothing is made twice, the page is not written to
    let again = Answers { status_title: Some("Another title".to_string()), ..flags };
    let (out, _) = run(&server, again);
    assert!(out.contains("it is left as it is"), "{out}");
    let after = read(&real, &format!("{url}/api/status-page/{}", page::SLUG));
    assert_eq!(after["config"], public["config"]);
    let mut kuma = login();
    let names: Vec<String> = kuma.notifications().unwrap().into_iter().map(|n| n.name).collect();
    assert_eq!(names.len(), others + 2, "{names:?}");
    assert_eq!(alerts::made(&db), made);
    // what was there before moi is exactly as it was
    assert_eq!(theirs(&mut kuma), before);

    // the monitors go again: the other tests of this Kuma start from one without moi's
    for id in mine {
        kuma.delete(id).unwrap();
    }
}

#[test]
#[ignore = "needs MOI_IT services (Uptime Kuma 1.23.17 at MOI_IT_KUMA_URL, a mail server and an ntfy on its network)"]
fn alerts_and_the_status_page_on_a_real_kuma_1() {
    against_a_real_kuma("alerts-real-kuma1", &var("MOI_IT_KUMA_URL"));
}

#[test]
#[ignore = "needs MOI_IT services (Uptime Kuma 2 at MOI_IT_KUMA2_URL, a mail server and an ntfy on its network)"]
fn alerts_and_the_status_page_on_a_real_kuma_2() {
    against_a_real_kuma("alerts-real-kuma2", &var("MOI_IT_KUMA2_URL"));
}

fn docker(args: &[&str]) {
    let status = std::process::Command::new("docker").args(args).status().unwrap();
    assert!(status.success(), "docker {args:?}");
}

#[test]
#[ignore = "needs MOI_IT services (Docker, a directory at MOI_IT_KUMA_DIR, the network MOI_IT_ALERTS_NETWORK)"]
fn moi_s_own_kuma_is_installed_from_its_compose_file_and_gets_its_first_user() {
    let dir = PathBuf::from(var("MOI_IT_KUMA_DIR"));
    let network = var("MOI_IT_ALERTS_NETWORK");
    let host: Arc<dyn Host> = Arc::new(RealHost::new());
    // installed the way init does it: moi's compose file, started with Compose
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("compose.yaml"), install::compose(&network)).unwrap();
    docker(&["compose", "--project-directory", dir.to_str().unwrap(), "up", "-d", "--quiet-pull"]);
    let engine = Docker::new(Arc::clone(&host));
    // found again as the Kuma that is there, and reached by its container's address on the network
    // (the job's other two are Kumas as well: which one is named first is Docker's to say)
    assert!(install::existing(&engine).is_some_and(|(_, running)| running));
    let url = install::address(&engine, install::CONTAINER, Some(&network)).expect("an address on the network");
    let inspected = engine.container(install::CONTAINER).unwrap();
    assert_eq!(inspected["Config"]["Image"], format!("{}:{}", install::IMAGE, install::VERSION));
    assert_eq!(inspected["Config"]["Labels"]["com.centurylinklabs.watchtower.enable"], "false");
    assert_eq!(inspected["HostConfig"]["PortBindings"], json!({}), "no port of the machine is taken");
    let started = Instant::now();
    let mut kuma = loop {
        match Kuma::connect(&host, &url) {
            Ok(kuma) => break kuma,
            Err(why) if started.elapsed() > Duration::from_secs(180) => panic!("{url} does not answer: {why}"),
            Err(_) => std::thread::sleep(Duration::from_secs(2)),
        }
    };
    // no setup page for the database: the first thing it wants is its first user
    assert!(kuma.needs_setup().unwrap());
    let password = alerts::password(host.as_ref()).unwrap();
    kuma.setup("admin", &password).unwrap();
    kuma.login("admin", &password).unwrap();
    assert_eq!(kuma.version, install::VERSION);
    assert!(!kuma.needs_setup().unwrap());
}
