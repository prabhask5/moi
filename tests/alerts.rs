//! Uptime Kuma installed, where alerts go, the watchdog and the status page (ARCHITECTURE.md § Alerts):
//! `moi init`'s group "notifications and Uptime Kuma" and `moi monitors test`, against the in-memory
//! Kuma. The real ones are in `tests/alerts_it.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fakes/cloudflare.rs"]
mod cloudflare;
mod common;

use std::path::Path;
use std::sync::{Arc, Mutex};

use cestmoi::cli;
use cestmoi::config::{self, Config, Paths};
use cestmoi::docker::Docker;
use cestmoi::init::groups::{Flags, Session};
use cestmoi::init::monitors::{self as group, Answers};
use cestmoi::monitors::{self, alerts, install, page, sender};
use cestmoi::state::StateDir;
use common::fake_kuma::FakeKuma;
use common::server::{self, Server};
use serde_json::{Value, json};

const LOGIN: &str = "username = \"admin\"\npassword = \"secret:kuma_password\"\n";
const SECRETS: &str = "[secrets]\nkuma_password = \"FAKE-kuma-pw\"\n";

fn paths() -> Paths {
    Paths::new("/etc/moi/moi.toml".into(), None)
}

fn config(server: &Server) -> Config {
    config::load(server.host.as_ref(), &paths()).unwrap().config
}

fn db(server: &Server) -> cestmoi::state::db::Db {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    state.open_db(server.host.as_ref()).unwrap()
}

/// A server whose containers share the network `web`, with a Kuma that has a user and that moi signs in to.
fn with_kuma(test: &str) -> (Server, FakeKuma) {
    let server = server::named("shared").open(test);
    let text = format!(
        "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[checks.resources]\n\n[monitors.kuma]\nurl = \"http://kuma.test:3001\"\n{LOGIN}"
    );
    common::write_config(&server.fixture, &text, Some(SECRETS));
    let kuma = FakeKuma::new("2.5.13", "admin", "FAKE-kuma-pw");
    kuma.serve(&server.fixture);
    (server, kuma)
}

/// Run the group. Returns what it printed and what it left open.
fn run(server: &Server, answers: Answers, yes: bool, change: bool) -> (String, Vec<String>) {
    let found = cestmoi::init::discover(&server.host);
    let flags = Flags { yes, alerts_flags: answers, ..Flags::default() };
    let mut out = Vec::new();
    let paths = paths();
    let mut session = Session {
        host: &server.host,
        paths: &paths,
        flags: &flags,
        found: &found,
        change,
        first: false,
        out: &mut out,
        open: Vec::new(),
        cleanup: None,
    };
    let result = group::ask(&mut session);
    let open = session.open.clone();
    if let Err(e) = result {
        panic!("{e}\n{}", String::from_utf8_lossy(&out));
    }
    // what the group changed, summed up as at the end of `moi init`
    let changes = server.host.changes().take();
    out.extend(cestmoi::talk::summary(&changes, 200).into_bytes());
    (String::from_utf8(out).unwrap(), open)
}

fn look(server: &Server) -> cestmoi::init::groups::Standing {
    let found = cestmoi::init::discover(&server.host);
    let flags = Flags::default();
    let mut out = Vec::new();
    let paths = paths();
    let session = Session {
        host: &server.host,
        paths: &paths,
        flags: &flags,
        found: &found,
        change: false,
        first: false,
        out: &mut out,
        open: Vec::new(),
        cleanup: None,
    };
    group::look(&session)
}

fn answers(server: &Server, said: &[&str]) {
    for answer in said {
        server.fixture.answer(answer);
    }
}

fn moi(server: &Server, args: &[&str]) -> (u8, String) {
    let mut out = Vec::new();
    let code = match cli::execute(&cli::parse(args).unwrap(), server.host.clone(), &mut out) {
        Ok(()) => 0,
        Err(e) => e.exit_code(),
    };
    (code, String::from_utf8(out).unwrap())
}

fn settings_of(kuma: &FakeKuma, name: &str) -> Option<Value> {
    let state = kuma.state();
    let found = state.notifications.iter().find(|n| n["name"] == name)?;
    serde_json::from_str(found["config"].as_str()?).ok()
}

fn events(kuma: &FakeKuma, name: &str) -> usize {
    kuma.state().events.iter().filter(|e| e.split(' ').next() == Some(name)).count()
}

// ------------------------------------------------------------------------------------------ install

/// The Kuma container moi's compose file makes, as Docker shows it once it runs.
fn made_container() -> server::Container {
    server::container(install::CONTAINER, &format!("{}:{}", install::IMAGE, install::VERSION))
        .publishes_on("127.0.0.1", 3001, 3001)
        .label("moi.made", "uptime-kuma")
        .bind("/opt/services/uptime-kuma/data", "/app/data")
        .on("web")
}

const UP: &str = "docker compose --project-directory /opt/services/uptime-kuma up -d --quiet-pull";

/// A server without Kuma on which `docker compose up` makes moi's own appear.
fn without_kuma(test: &str) -> (Server, FakeKuma) {
    let server = server::named("shared").open(test);
    common::write_config(
        &server.fixture,
        "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[checks.resources]\n",
        Some("[secrets]\n"),
    );
    let kuma = FakeKuma::new("2.5.13", "admin", "unused");
    kuma.state().users.clear();
    kuma.serve(&server.fixture);
    let mut after = server::named("shared");
    after.container(made_container());
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    (server, kuma)
}

#[test]
fn kuma_is_installed_where_none_runs_and_gets_its_first_user() {
    let (server, kuma) = without_kuma("alerts-install");
    assert_eq!(look(&server).missing, ["no Uptime Kuma: nobody is told when something breaks"]);
    let (out, open) = run(&server, Answers::default(), true, false);
    // a compose project of one pinned release, on the shared network, kept from Watchtower, its
    // port published on the server itself only
    let compose = server.host.read_to_string(Path::new("/opt/services/uptime-kuma/compose.yaml")).unwrap();
    assert_eq!(compose, install::compose("web", 3001));
    for line in [
        "image: louislam/uptime-kuma:2.5.13\n",
        "com.centurylinklabs.watchtower.enable: \"false\"\n",
        "moi.made: \"uptime-kuma\"\n",
        "    name: web\n    external: true\n",
        "./data:/app/data\n",
        "    ports:\n      - \"127.0.0.1:3001:3001\"\n",
    ] {
        assert!(compose.contains(line), "{line} in {compose}");
    }
    assert!(!compose.contains("0.0.0.0"), "{compose}");
    // no docker monitors since moi 0.9.14: Kuma has no need of Docker's socket
    assert!(!compose.contains("docker.sock"), "{compose}");
    assert!(server.fixture.commands_run().contains(&UP.to_string()));
    // reached at its port on the server itself, the same after every boot
    let config = config(&server);
    assert_eq!(config.monitors.kuma.container.as_deref(), Some("uptime-kuma"));
    assert_eq!(config.monitors.kuma.url, None);
    assert_eq!(monitors::url(&server.host, &config).as_deref(), Some("http://127.0.0.1:3001"));
    // the first user: the name asked (here its default), the password made by moi, shown once, kept as a secret
    assert_eq!(config.monitors.kuma.username.as_deref(), Some("admin"));
    let password = config.monitors.kuma.password.clone().unwrap().expose().to_string();
    assert_eq!(kuma.state().users, [("admin".to_string(), password.clone())]);
    assert!(password.len() >= 24, "{password}");
    assert_eq!(out.matches(&password).count(), 1, "{out}");
    let secrets = server.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert!(secrets.contains(&format!("kuma_password = \"{password}\"")), "{secrets}");
    // moi's monitors are made at once, and the status page with them
    assert!(kuma.monitor_named("Server Resources").is_some(), "{out}");
    assert!(kuma.state().pages.contains_key("moi"), "{out}");
    // who is told has no default: it stays open, and is said
    assert!(
        open.iter().any(|line| line.starts_with("nobody is told when something breaks: `moi init monitors --alerts")),
        "{open:?}"
    );
    // a second run installs nothing and makes no second user
    let before = server.fixture.commands_run().iter().filter(|c| *c == UP).count();
    run(&server, Answers::default(), true, false);
    assert_eq!(server.fixture.commands_run().iter().filter(|c| *c == UP).count(), before);
    assert_eq!(kuma.state().users.len(), 1);
}

#[test]
fn the_install_is_asked_and_a_no_is_said_plainly_and_kept() {
    let (server, kuma) = without_kuma("alerts-install-no");
    answers(&server, &["n"]);
    let (out, _) = run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    assert!(asked[0].trim_start().starts_with("Uptime Kuma, installed by moi\n"), "{asked:?}");
    // what is there, what a yes installs where, and what a no keeps, before the prompt
    assert!(asked[0].contains("no Uptime Kuma runs on this server"), "{asked:?}");
    assert!(asked[0].contains("/opt/services/uptime-kuma/compose.yaml"), "{asked:?}");
    assert!(asked[0].contains("If no:") && asked[0].ends_with("Install it? [Y/n] "), "{asked:?}");
    assert!(out.contains("nobody is told when something breaks"), "{out}");
    assert!(!server.host.exists(Path::new("/opt/services/uptime-kuma")));
    assert!(kuma.state().users.is_empty());
    // `--yes` does not install what the owner said no to; the flag says the same without a terminal
    let (_, open) = run(&server, Answers::default(), true, false);
    assert!(!server.fixture.commands_run().contains(&UP.to_string()));
    assert_eq!(open, ["no Uptime Kuma: nobody is told when something breaks: `moi init monitors` installs it"]);
    let (other, _) = without_kuma("alerts-install-flag");
    run(&other, Answers { no_kuma: true, ..Answers::default() }, true, false);
    assert!(!other.fixture.commands_run().contains(&UP.to_string()));
}

#[test]
fn a_kuma_that_is_there_is_used_and_never_installed_again() {
    // one that runs, on an address Docker may change: used through its container
    let mut build = server::named("shared");
    build.container(server::container("kuma", "louislam/uptime-kuma:1").exposes(3001).on("web"));
    let server = build.open("alerts-existing");
    common::write_config(&server.fixture, "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n", None);
    let kuma = FakeKuma::new("1.23.17", "ada", "FAKE-kuma-pw");
    kuma.serve(&server.fixture);
    // it publishes no port, so whether moi's own replaces it is asked first: no
    answers(&server, &["n", "y", "ada", "FAKE-kuma-pw", "4", ""]);
    let (out, _) =
        run(&server, Answers { no_watchdog: true, no_status_page: true, ..Answers::default() }, false, false);
    assert!(
        server.fixture.asked()[1].trim_start().starts_with("Uptime Kuma at http://"),
        "{:?}",
        server.fixture.asked()
    );
    assert!(server.fixture.asked()[1].contains("in the container kuma"), "{:?}", server.fixture.asked());
    let config = config(&server);
    assert_eq!(config.monitors.kuma.container.as_deref(), Some("kuma"));
    assert_eq!(config.monitors.kuma.username.as_deref(), Some("ada"));
    assert!(!server.fixture.commands_run().iter().any(|c| c.starts_with("docker compose")), "{out}");
    assert!(!server.host.exists(Path::new("/opt/services/uptime-kuma")));
    assert_eq!(events(&kuma, "setup"), 0);
    // one that is stopped: no second one beside it
    let mut build = server::named("shared");
    build.container(server::container("kuma", "louislam/uptime-kuma:1").on("web").stopped("2026-02-01T00:00:00Z"));
    let server = build.open("alerts-existing-stopped");
    common::write_config(&server.fixture, "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n", None);
    let (_, open) = run(&server, Answers::default(), true, false);
    assert!(!server.fixture.commands_run().iter().any(|c| c.starts_with("docker compose")));
    assert_eq!(
        open,
        [
            "Uptime Kuma (the container kuma) is stopped, so moi made no monitors: start it (`docker start kuma`), then `moi init monitors`"
        ]
    );
}

#[test]
fn the_address_of_kumas_container_is_asked_of_docker_each_time() {
    // one of the owner's that publishes no port
    let theirs = || server::container("kuma", "louislam/uptime-kuma:2").exposes(3001).on("web");
    let mut build = server::named("shared");
    build.container(theirs());
    let server = build.open("alerts-address");
    common::write_config(
        &server.fixture,
        "[network]\nshared = \"web\"\n\n[monitors.kuma]\ncontainer = \"kuma\"\n",
        None,
    );
    assert_eq!(monitors::url(&server.host, &config(&server)).as_deref(), Some("http://172.20.64.2:3001"));
    // made again, Docker gives it another address
    let mut moved = theirs();
    moved.0["NetworkSettings"]["Networks"]["web"]["IPAddress"] = json!("172.20.64.9");
    let mut build = server::named("shared");
    build.container(moved);
    build.engine(&server.fixture);
    assert_eq!(monitors::url(&server.host, &config(&server)).as_deref(), Some("http://172.20.64.9:3001"));
    let docker = Docker::new(Arc::clone(&server.host));
    assert_eq!(install::address(&docker, "nothing-of-that-name", Some("web")), None);
}

/// Docker gives a container another address whenever it is made again, which every boot can do.
/// moi's own Kuma is reached at its port on the server itself: the address moi hands to what
/// reports by itself (devbox's update report) is the same afterwards.
#[test]
fn a_boot_that_gives_mois_kuma_another_address_changes_nothing_of_where_it_is_reached() {
    let mut build = server::named("shared");
    build.container(made_container());
    let server = build.open("alerts-own-address");
    common::write_config(
        &server.fixture,
        "[network]\nshared = \"web\"\n\n[monitors.kuma]\ncontainer = \"uptime-kuma\"\n",
        None,
    );
    let before = monitors::url(&server.host, &config(&server));
    assert_eq!(before.as_deref(), Some("http://127.0.0.1:3001"));
    let mut moved = made_container();
    moved.0["NetworkSettings"]["Networks"]["web"]["IPAddress"] = json!("172.20.64.9");
    let mut build = server::named("shared");
    build.container(moved);
    build.engine(&server.fixture);
    assert_eq!(monitors::url(&server.host, &config(&server)), before);
}

/// A Kuma moi installed before its port was published gets the port once, as a change: the two
/// lines in moi's compose file and nothing else of it, the first free port where 3001 is taken.
#[test]
fn a_kuma_moi_installed_before_gets_its_port_on_the_server_once_as_a_change() {
    let server = server::named("shared").open("alerts-publish");
    let old = install::compose("web", 3001).replace("    ports:\n      - \"127.0.0.1:3001:3001\"\n", "");
    assert!(!old.contains("ports:"));
    let file = Path::new("/opt/services/uptime-kuma/compose.yaml");
    server.host.create_dir_all(file.parent().unwrap(), 0o755).unwrap();
    server.host.write(file, old.as_bytes(), 0o644).unwrap();
    // something of the owner's listens on 3001
    server.fixture.add_command(
        "ss -tulpnH",
        0,
        "tcp   LISTEN 0      4096         0.0.0.0:3001       0.0.0.0:*    users:((\"node\",pid=812,fd=19))\n",
    );
    server.fixture.add_command(UP, 0, "");
    let db = db(&server);
    assert_eq!(install::publish(&server.host, &db), Ok(Some(3002)));
    assert_eq!(server.host.read_to_string(file).unwrap(), install::compose("web", 3002));
    assert_eq!(server.fixture.commands_run().iter().filter(|c| *c == UP).count(), 1);
    let changes = server.host.changes().take();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert!(changes[0].after.as_deref().unwrap_or_default().contains("127.0.0.1:3002"), "{changes:?}");
    // once: the next look changes nothing
    assert_eq!(install::publish(&server.host, &db), Ok(None));
    assert_eq!(server.fixture.commands_run().iter().filter(|c| *c == UP).count(), 1);
    // one of the owner's in that directory is never edited
    let other = server::named("shared").open("alerts-publish-theirs");
    other.host.create_dir_all(file.parent().unwrap(), 0o755).unwrap();
    other.host.write(file, b"services:\n  uptime-kuma:\n    environment:\n      A: b\n", 0o644).unwrap();
    assert_eq!(install::publish(&other.host, &self::db(&other)), Ok(None));
    assert!(other.fixture.commands_run().is_empty());
}

/// devbox's own file holds the address its update report goes to. Once Kuma is at another (its
/// container made again, or the port it got on the server), the daemon's look says so with the
/// command that gives devbox the new one, and says nothing once the two agree.
#[test]
fn an_address_of_kumas_that_devbox_holds_and_kuma_left_waits_with_its_command() {
    let mut build = server::named("shared");
    build.container(made_container());
    build.file(
        "/etc/devbox/devbox.toml",
        "[monitor]\nupdates_url = \"http://172.20.64.2:3001/api/push/FAKEdevboxTok0001\"\n",
    );
    let server = build.open("alerts-devbox-address");
    common::write_config(
        &server.fixture,
        "[network]\nshared = \"web\"\n\n[monitors.kuma]\ncontainer = \"uptime-kuma\"\n",
        None,
    );
    let db = db(&server);
    db.conn()
        .execute(
            "INSERT INTO monitor_bindings (owner, push_token, updated_at) VALUES (?1, 'FAKEdevboxTok0001', 0)",
            [monitors::DEVBOX_UPDATES],
        )
        .unwrap();
    assert_eq!(
        cestmoi::fit::look(&server.host, &config(&server), &db),
        [(
            "devbox reports its updates to http://172.20.64.2:3001, where Uptime Kuma no longer answers (it is at http://127.0.0.1:3001): devbox gets the address it has now with".to_string(),
            "moi devbox up".to_string()
        )]
    );
    server
        .host
        .write(
            Path::new("/etc/devbox/devbox.toml"),
            b"[monitor]\nupdates_url = \"http://127.0.0.1:3001/api/push/FAKEdevboxTok0001\"\n",
            0o644,
        )
        .unwrap();
    assert_eq!(cestmoi::fit::look(&server.host, &config(&server), &db), Vec::new());
}

// ------------------------------------------------------- an Uptime Kuma of the owner's that does not fit

/// A Kuma of the owner's on a Docker network with no port published. `UP` brings moi's own, new
/// and without a user, once the old container went.
fn with_a_kuma_that_does_not_fit(test: &str) -> (Server, FakeKuma) {
    let theirs = || server::container("kuma", "louislam/uptime-kuma:2").exposes(3001).on("web");
    let mut build = server::named("shared");
    build.container(theirs());
    let server = build.open(test);
    common::write_config(
        &server.fixture,
        "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[checks.resources]\n",
        Some("[secrets]\n"),
    );
    let kuma = FakeKuma::new("2.5.13", "ada", "FAKE-kuma-pw");
    kuma.serve(&server.fixture);
    let mut after = server::named("shared");
    after.container(made_container());
    let fixture = server.fixture.clone();
    let new = kuma.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(
        UP,
        Arc::new(move || {
            new.state().users.clear();
            after.engine(&fixture);
        }),
    );
    (server, kuma)
}

fn replace_questions(server: &Server) -> Vec<String> {
    server
        .fixture
        .asked()
        .iter()
        .filter(|q| q.contains("Replace it with moi's own?"))
        .map(|q| q.split_whitespace().collect::<Vec<_>>().join(" "))
        .collect()
}

fn ups(server: &Server) -> usize {
    server.fixture.commands_run().iter().filter(|c| *c == UP).count()
}

/// One question, with what does not fit and what it costs. A yes installs moi's own, which gets
/// its first user and moi's monitors, then stops and removes the old container.
#[test]
fn a_kuma_of_the_owners_that_does_not_fit_is_asked_about_once_and_a_yes_puts_mois_own_in_its_place() {
    let (server, kuma) = with_a_kuma_that_does_not_fit("alerts-replace-yes");
    // yes, Enter for the first user's name, alerts not now
    answers(&server, &["y", "", "4", ""]);
    let (out, _) =
        run(&server, Answers { no_watchdog: true, no_status_page: true, ..Answers::default() }, false, false);
    let asked = replace_questions(&server);
    assert_eq!(asked.len(), 1, "{:#?}", server.fixture.asked());
    let q = &asked[0];
    assert!(q.contains("Uptime Kuma in the container kuma, which is yours"), "{q}");
    assert!(q.contains("it publishes no port on this server and has no fixed address, so moi reaches it at its container's address, which Docker gives anew at every start"), "{q}");
    assert!(
        q.contains("moi stops and removes the container kuma, then installs its own Uptime Kuma louislam/uptime-kuma:2.5.13 in /opt/services/uptime-kuma"),
        "{q}"
    );
    assert!(
        q.contains("The names, the cards, the monitors and the checks that lead to kuma lead to moi's own afterwards."),
        "{q}"
    );
    assert!(q.contains("Not moved: the history of every monitor, and the monitors, notifications, status pages and users that are yours, not moi's"), "{q}");
    assert!(q.contains("the container kuma does not come back by itself"), "{q}");
    assert!(!server.fixture.asked().iter().any(|q| q.contains("May moi make its monitors there?")), "{out}");
    assert!(!server.fixture.asked().iter().any(|q| q.contains("Install it?")), "{out}");
    assert_eq!(ups(&server), 1);
    let requests = server.fixture.docker_requests();
    assert!(requests.iter().any(|r| r == "POST /containers/kuma/stop"), "{requests:?}");
    assert!(requests.iter().any(|r| r == "DELETE /containers/kuma?force=true"), "{requests:?}");
    let config = config(&server);
    assert_eq!(config.monitors.kuma.container.as_deref(), Some("uptime-kuma"));
    assert_eq!(monitors::url(&server.host, &config).as_deref(), Some("http://127.0.0.1:3001"));
    assert_eq!(config.monitors.kuma.username.as_deref(), Some("admin"));
    assert_eq!(kuma.state().users.len(), 1, "the new one's first user");
    assert!(kuma.monitor_named("Server Resources").is_some(), "{out}");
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
    }
}

/// What named the owner's Uptime Kuma names moi's own after the yes: its name at home stays the
/// name it was, the public name keeps everything but where its route leads, and the probe of the
/// services check asks the new container instead of one that is gone.
#[test]
fn what_named_the_old_kuma_names_mois_own_after_it_is_replaced() {
    let (server, _) = with_a_kuma_that_does_not_fit("alerts-replace-follow");
    let text = server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let with = format!(
        "{text}\n[checks.services]\nenabled = true\nnetwork = \"web\"\nhttp = [\n  {{ name = \"monitoring\", target = \"kuma\", path = \"3001/\" }},\n  {{ name = \"git\", target = \"gitea\", path = \"3000/\" }},\n]\n"
    );
    server.host.write(Path::new("/etc/moi/moi.toml"), with.as_bytes(), 0o644).unwrap();
    let mut book = cestmoi::routes::Book::load(&db(&server));
    book.put(name_of("uptime.home", false, "kuma", 3001));
    book.put(name_of("status.example.com", true, "kuma", 3001));
    book.save(&db(&server));
    answers(&server, &["y", "", "4", ""]);
    run(&server, Answers { no_watchdog: true, no_status_page: true, ..Answers::default() }, false, false);
    assert_eq!(config(&server).monitors.kuma.container.as_deref(), Some("uptime-kuma"));
    let book = cestmoi::routes::Book::load(&db(&server));
    let to = cestmoi::proxy::To::Container { name: "uptime-kuma".into(), port: 3001 };
    for name in ["uptime.home", "status.example.com"] {
        let entry = book.entry(name).unwrap_or_else(|| panic!("{name}: {:?}", book.names));
        assert_eq!((entry.container.as_str(), &entry.to), ("uptime-kuma", &to), "{name}");
    }
    let toml = server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(toml.contains("{ name = \"monitoring\", target = \"uptime-kuma\", path = \"3001/\" },"), "{toml}");
    assert!(toml.contains("{ name = \"git\", target = \"gitea\", path = \"3000/\" },"), "{toml}");
    // the old one went before moi's own was started
    let requests = server.fixture.docker_requests();
    assert!(requests.iter().any(|r| r == "DELETE /containers/kuma?force=true"), "{requests:?}");
    assert_eq!(ups(&server), 1);
}

/// A no is remembered: moi goes on with the one that is there, and neither `moi init` nor
/// `moi doctor --fix` asks again.
#[test]
fn a_no_to_replacing_kuma_is_remembered_and_the_one_that_is_there_is_used() {
    let (server, _) = with_a_kuma_that_does_not_fit("alerts-replace-no");
    let flags = || Answers { no_watchdog: true, no_status_page: true, ..Answers::default() };
    answers(&server, &["n", "y", "ada", "FAKE-kuma-pw", "4", ""]);
    run(&server, flags(), false, false);
    assert_eq!(replace_questions(&server).len(), 1, "{:#?}", server.fixture.asked());
    assert_eq!(config(&server).monitors.kuma.container.as_deref(), Some("kuma"));
    assert_eq!(cestmoi::fit::look(&server.host, &config(&server), &db(&server)), Vec::new());
    answers(&server, &["4", ""]);
    run(&server, flags(), false, true);
    answers(&server, &["", "", "", ""]);
    moi(&server, &["doctor", "--fix"]);
    assert_eq!(replace_questions(&server).len(), 1, "{:#?}", server.fixture.asked());
    assert_eq!(ups(&server), 0);
    assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
}

/// Nobody at a terminal, or `--yes`: nothing is installed or removed, and the question waits with
/// its command. One that publishes a port fits and is never asked about.
#[test]
fn without_a_terminal_a_kuma_that_does_not_fit_is_left_as_it_is_and_one_that_fits_is_never_asked_about() {
    let (server, _) = with_a_kuma_that_does_not_fit("alerts-replace-nobody");
    let (_, open) = run(&server, Answers::default(), true, false);
    assert_eq!(server.fixture.asked(), Vec::<String>::new());
    assert_eq!(ups(&server), 0);
    assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
    let expected = "Uptime Kuma in the container kuma is yours and does not fit moi (it publishes no port on this server and has no fixed address): whether moi's own replaces it is asked by `moi init monitors` at a terminal (or `--kuma-own`)";
    assert!(open.iter().any(|line| line == expected), "{open:?}");
    let waiting = cestmoi::fit::waiting(&db(&server));
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].1, "moi init monitors");

    let mut build = server::named("shared");
    build.container(server::container("kuma", "louislam/uptime-kuma:2").publishes(3001).on("web"));
    let fits = build.open("alerts-replace-fits");
    common::write_config(&fits.fixture, "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n", None);
    FakeKuma::new("2.5.13", "ada", "FAKE-kuma-pw").serve(&fits.fixture);
    answers(&fits, &["y", "ada", "FAKE-kuma-pw", "4", ""]);
    run(&fits, Answers { no_watchdog: true, no_status_page: true, ..Answers::default() }, false, false);
    assert_eq!(replace_questions(&fits), Vec::<String>::new());
    assert_eq!(config(&fits).monitors.kuma.url.as_deref(), Some("http://127.0.0.1:3001"));
    assert_eq!(cestmoi::fit::look(&fits.host, &config(&fits), &db(&fits)), Vec::new());
}

#[test]
fn the_release_moi_installs_is_the_one_the_integration_stage_runs() {
    let script = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/it-services.sh")).unwrap();
    assert!(
        script.contains(&format!("{}:{}", install::IMAGE, install::VERSION)),
        "scripts/it-services.sh must start {}:{}",
        install::IMAGE,
        install::VERSION
    );
}

// ------------------------------------------------------------------------------------------- alerts

fn mail_flags(server: &Server) -> Answers {
    server.host.create_dir_all(Path::new("/root"), 0o700).unwrap();
    server.host.write(Path::new("/root/key"), b"FAKE-re_key\n", 0o600).unwrap();
    Answers {
        alerts: Some("email".to_string()),
        email_provider: Some("resend".to_string()),
        email_key_file: Some("/root/key".into()),
        email_from: Some("alerts@example.com".to_string()),
        email_to: Some("ada@example.com".to_string()),
        no_watchdog: true,
        no_status_page: true,
        ..Answers::default()
    }
}

#[test]
fn email_through_a_listed_service_needs_only_the_key_the_sender_and_the_recipient() {
    let (server, kuma) = with_kuma("alerts-email");
    assert!(look(&server).missing.contains(&"nobody is told when something breaks".to_string()));
    let (out, open) = run(&server, mail_flags(&server), true, false);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    // tested through Kuma before it is kept
    let tests = kuma.state().tests.clone();
    assert_eq!(tests.len(), 1);
    let expected = json!({
        "name": "Email (moi)", "type": "smtp", "isDefault": false, "applyExisting": false,
        "smtpHost": "smtp.resend.com", "smtpPort": 465, "smtpSecure": true, "smtpIgnoreTLSError": false,
        "smtpUsername": "resend", "smtpPassword": "FAKE-re_key",
        "smtpFrom": "alerts@example.com", "smtpTo": "ada@example.com",
    });
    assert_eq!(tests[0], expected);
    assert_eq!(settings_of(&kuma, "Email (moi)").unwrap(), expected);
    // every monitor of moi's carries it; what it is called is in moi.toml, the key only in Kuma
    assert_eq!(config(&server).monitors.kuma.notifications, ["Email (moi)"]);
    let id = alerts::made(&db(&server)).email.unwrap();
    let monitor = kuma.monitor_named("Server Resources").unwrap();
    assert_eq!(monitor["notificationIDList"], json!({ id.to_string(): true }));
    for file in ["/etc/moi/moi.toml", "/etc/moi/secrets.toml"] {
        assert!(!server.host.read_to_string(Path::new(file)).unwrap().contains("FAKE-re_key"), "{file}");
    }
    assert!(!out.contains("FAKE-re_key"), "{out}");
    // what the screen, `moi status` and `moi audit` read, without asking Kuma
    let told = monitors::who_is_told(&config(&server), &db(&server));
    assert_eq!((told.places.as_slice(), told.nobody()), (["email".to_string()].as_slice(), None));
    assert!(look(&server).set.contains(&"alerts go to email".to_string()), "{:?}", look(&server));
    let (_, status) = moi(&server, &["status"]);
    assert!(status.contains("\nalerts: email\n"), "{status}");
}

/// Resend's API as the test plays it: example.com, not added yet, asks for three records, which it
/// sees once it was asked to verify them; every call needs the key `FAKE-re_full`.
fn played_resend(verified: Arc<Mutex<bool>>) -> cestmoi::host::HttpHandler {
    let created = Mutex::new(false);
    Arc::new(move |_, raw| {
        let request = String::from_utf8_lossy(raw).to_string();
        let line = request.lines().next().unwrap_or_default().to_string();
        let reply = |status: &str, body: Value| {
            let body = body.to_string();
            format!(
                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        };
        if !request.lines().any(|l| l.eq_ignore_ascii_case("authorization: Bearer FAKE-re_full")) {
            return reply("401 Unauthorized", json!({ "message": "API key is invalid" }));
        }
        let status = if *verified.lock().unwrap() { "verified" } else { "not_started" };
        let domain = json!({ "id": "dom_1", "name": "example.com", "status": status, "records": [
            { "record": "SPF", "name": "send", "type": "MX", "ttl": "Auto", "status": status, "value": "feedback-smtp.us-east-1.amazonses.com", "priority": 10 },
            { "record": "SPF", "name": "send", "type": "TXT", "ttl": "Auto", "status": status, "value": "\"v=spf1 include:amazonses.com ~all\"" },
            { "record": "DKIM", "name": "resend._domainkey", "type": "TXT", "ttl": "Auto", "status": status, "value": "p=FAKEdkimkey" },
        ]});
        if line.starts_with("POST /domains ") {
            *created.lock().unwrap() = true;
        }
        if line.starts_with("GET /domains?limit=100 ") {
            let list =
                if *created.lock().unwrap() { json!([{ "id": "dom_1", "name": "example.com" }]) } else { json!([]) };
            return reply("200 OK", json!({ "object": "list", "has_more": false, "data": list }));
        }
        if line.starts_with("POST /domains ") || line.starts_with("GET /domains/dom_1 ") {
            return reply("200 OK", domain);
        }
        if line.starts_with("POST /domains/dom_1/verify ") {
            *verified.lock().unwrap() = true;
            return reply("200 OK", json!({ "object": "domain", "id": "dom_1" }));
        }
        reply("404 Not Found", json!({ "message": "not found" }))
    })
}

#[test]
fn the_senders_domain_gets_the_records_its_mail_service_asks_for_at_cloudflare_after_a_question() {
    let (server, _kuma) = with_kuma("alerts-sender-domain");
    let api = cloudflare::FakeCloudflare::new();
    api.serve(&server.fixture);
    let secrets = server.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    let with_token = format!("{secrets}cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN);
    server.host.write(Path::new("/etc/moi/secrets.toml"), with_token.as_bytes(), 0o600).unwrap();
    let verified = Arc::new(Mutex::new(false));
    server.fixture.set_http_at("api.resend.com:443", played_resend(Arc::clone(&verified)));
    answers(&server, &["FAKE-re_full", "", "y"]);
    let (out, open) = run(&server, mail_flags(&server), false, false);
    assert_eq!(open, Vec::<String>::new(), "{out}");
    let asked: Vec<String> =
        server.fixture.asked().iter().map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    assert!(asked[0].contains("An API key of Resend's, for the domain example.com"), "{asked:?}");
    assert!(asked[0].contains("permission: Full access"), "{asked:?}");
    assert!(
        asked[1].contains("MX send.example.com → feedback-smtp.us-east-1.amazonses.com (priority 10)"),
        "{asked:?}"
    );
    assert!(asked[1].contains("TXT resend._domainkey.example.com → p=FAKEdkimkey"), "{asked:?}");
    assert!(asked[1].ends_with("Add them? [Y/n]"), "{asked:?}");
    let dkim = api.records_of("resend._domainkey.example.com");
    assert_eq!(dkim.len(), 1, "{out}");
    assert_eq!(dkim[0]["content"], "p=FAKEdkimkey");
    assert_eq!(api.records_of("send.example.com").len(), 2, "{out}");
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("Resend sees every DNS record of example.com: it may send from alerts@example.com."),
        "{out}"
    );
    assert!(
        words.contains(
            "DNS record TXT resend._domainkey.example.com: none: Cloudflare had none with this value → p=FAKEdkimkey"
        ),
        "{out}"
    );
    assert!(!out.contains("FAKE-re_full"), "the key is used, never shown");
    for file in ["/etc/moi/moi.toml", "/etc/moi/secrets.toml"] {
        assert!(!server.host.read_to_string(Path::new(file)).unwrap().contains("FAKE-re_full"), "{file}");
    }
}

#[test]
fn a_services_spf_part_is_merged_into_the_spf_record_that_is_there() {
    assert_eq!(
        sender::merged_spf("v=spf1 include:_spf.google.com ~all", "v=spf1 include:spf.mailjet.com ~all").as_deref(),
        Some("v=spf1 include:_spf.google.com include:spf.mailjet.com ~all")
    );
    assert_eq!(sender::merged_spf("v=spf1 include:spf.mailjet.com -all", "v=spf1 include:spf.mailjet.com ~all"), None);
    assert_eq!(sender::full("@", "example.com"), "example.com");
    assert_eq!(sender::full("mail._domainkey", "example.com"), "mail._domainkey.example.com");
    assert_eq!(sender::full("links.example.com", "example.com"), "links.example.com");
}

#[test]
fn every_listed_mail_service_fills_in_its_server_and_says_where_its_key_is_made() {
    for provider in &alerts::PROVIDERS {
        let (server, kuma) = with_kuma(&format!("alerts-provider-{}", provider.key));
        let mut flags = mail_flags(&server);
        flags.email_provider = Some(provider.key.to_string());
        flags.email_user = Some("FAKE-login".to_string());
        let (out, _) = run(&server, flags, true, false);
        let sent = kuma.state().tests[0].clone();
        assert_eq!(sent["smtpHost"], provider.host, "{out}");
        assert_eq!(sent["smtpPort"], provider.port);
        // 465 is TLS from the first byte, 587 starts plain and upgrades
        assert_eq!(sent["smtpSecure"], provider.port == 465);
        let user = match provider.user {
            alerts::User::Fixed(user) => user,
            alerts::User::Sender => "alerts@example.com",
            alerts::User::Asked(_) => "FAKE-login",
        };
        assert_eq!(sent["smtpUsername"], user, "{}", provider.key);
        // what must be done there first, and a link to what it costs: plans change, so no numbers
        assert!(out.contains(&format!("At {}: what moi needs to send alerts by email", provider.name)), "{out}");
        let made_at = provider.made_at.split(' ').next().unwrap();
        // every address stands on a line of its own, to be copied on a phone
        assert!(out.lines().any(|line| line.trim() == made_at), "{made_at} in {out}");
        assert!(out.contains(provider.plans), "{out}");
        assert!(provider.made_at.starts_with("https://") && provider.plans.starts_with("https://"));
        assert!(!format!("{}{}", provider.first, provider.password).contains("free"), "{}", provider.key);
    }
    // another mail server: everything is asked
    let (server, kuma) = with_kuma("alerts-provider-other");
    let mut flags = mail_flags(&server);
    flags.email_provider = None;
    flags.smtp_host = Some("mail.example.com".to_string());
    flags.smtp_port = Some(587);
    flags.email_user = Some("ada".to_string());
    run(&server, flags, true, false);
    let sent = kuma.state().tests[0].clone();
    assert_eq!(
        (&sent["smtpHost"], &sent["smtpPort"], &sent["smtpSecure"]),
        (&json!("mail.example.com"), &json!(587), &json!(false))
    );
}

#[test]
fn the_question_names_the_ways_and_not_now_says_that_nobody_is_told() {
    let (server, kuma) = with_kuma("alerts-not-now");
    answers(&server, &["4", "", ""]);
    let (out, _) = run(&server, Answers { no_status_page: true, ..Answers::default() }, false, false);
    let asked = server.fixture.asked();
    assert!(
        asked[0].contains("  1. Email\n  2. Phone\n  3. Both: email and phone (Enter)\n  4. Not now\n"),
        "{asked:?}"
    );
    assert!(asked[0].contains("Now:      Uptime Kuma watches this server, and nobody is told"), "{asked:?}");
    assert!(out.contains("Not now: nobody is told when something breaks. `moi status`, `moi audit` and moi's screen say so until you choose: `moi init monitors`.\n"), "{out}");
    assert!(config(&server).monitors.kuma.notifications.is_empty());
    assert_eq!(events(&kuma, "addNotification"), 0);
    // and they keep saying so
    let told = monitors::who_is_told(&config(&server), &db(&server));
    assert_eq!(told.nobody(), Some("nobody is told when something breaks"));
    assert!(look(&server).missing.contains(&"nobody is told when something breaks".to_string()));
    let (_, status) = moi(&server, &["status"]);
    assert!(
        status.contains(
            "alerts: nobody is told when something breaks (`moi init` asks how this server should tell you)\n"
        ),
        "{status}"
    );
}

#[test]
fn the_phone_gets_a_topic_of_its_own_with_its_address_and_a_qr_code() {
    let (server, kuma) = with_kuma("alerts-phone");
    // phone; ntfy's own server; subscribed; it arrived; not the default for new monitors
    answers(&server, &["2", "", "", "y", "n", "n"]);
    let flags = Answers { no_watchdog: true, ..Answers::default() };
    let (out, _) = run(&server, flags.clone(), false, false);
    let saved = settings_of(&kuma, "Phone (moi)").unwrap();
    let topic = saved["ntfytopic"].as_str().unwrap().to_string();
    assert!(topic.starts_with("moi-") && topic.len() == 28, "{topic}");
    assert_eq!(saved["ntfyserverurl"], "https://ntfy.sh");
    assert_eq!(saved["ntfyAuthenticationMethod"], "none");
    assert_eq!(saved["type"], "ntfy");
    // the address to subscribe to, and the same as a QR code
    let link = format!("ntfy://ntfy.sh/{topic}");
    assert!(out.lines().any(|line| line.trim() == link), "{out}");
    assert!(out.contains(&format!("https://ntfy.sh/{topic} shows the topic's pushes too")), "{out}");
    let code = cestmoi::qr::terminal(&cestmoi::qr::encode(&link).unwrap());
    assert!(out.contains(&code), "{out}");
    assert!(
        server
            .fixture
            .asked()
            .iter()
            .any(|q| q.contains("The test push to the phone\n") && q.ends_with("Did it arrive? [Y/n] ")),
        "{:?}",
        server.fixture.asked()
    );
    assert_eq!(config(&server).monitors.kuma.notifications, ["Phone (moi)"]);
    assert_eq!(monitors::who_is_told(&config(&server), &db(&server)).places, ["phone"]);
    // changed later, the topic stays: the phone that subscribed goes on hearing (the alerts that work
    // come first, as the default: the phone is the third way now)
    answers(&server, &["3", "", "", "y", "n", "n"]);
    run(&server, flags, false, true);
    assert_eq!(settings_of(&kuma, "Phone (moi)").unwrap()["ntfytopic"], topic.as_str());
    assert_eq!(kuma.state().notifications.len(), 1, "changed in place, not made a second time");
}

#[test]
fn the_owners_own_ntfy_server_is_used_with_its_token() {
    let (server, kuma) = with_kuma("alerts-own-ntfy");
    server.host.create_dir_all(Path::new("/root"), 0o700).unwrap();
    server.host.write(Path::new("/root/token"), b"tk_FAKEtoken\n", 0o600).unwrap();
    let flags = Answers {
        alerts: Some("phone".to_string()),
        ntfy_server: Some("https://ntfy.example.com/".to_string()),
        ntfy_token_file: Some("/root/token".into()),
        no_watchdog: true,
        no_status_page: true,
        ..Answers::default()
    };
    let (out, _) = run(&server, flags, true, false);
    let saved = settings_of(&kuma, "Phone (moi)").unwrap();
    assert_eq!(saved["ntfyserverurl"], "https://ntfy.example.com");
    assert_eq!(
        (&saved["ntfyAuthenticationMethod"], &saved["ntfyaccesstoken"]),
        (&json!("accessToken"), &json!("tk_FAKEtoken"))
    );
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains("Turn on \"Use another server\" (a tick on Android, a switch on iPhone) and type this server:"),
        "{out}"
    );
    assert!(out.lines().any(|line| line.trim() == "https://ntfy.example.com"), "{out}");
    assert!(!out.contains("tk_FAKEtoken"), "{out}");
}

#[test]
fn alerts_that_work_are_kept_by_default_and_an_empty_answer_is_not_now_for_that_way() {
    let (server, kuma) = with_kuma("alerts-keep");
    let flags = Answers { no_watchdog: true, no_status_page: true, ..Answers::default() };
    // the phone, set up and seen to arrive
    answers(&server, &["2", "", "", "y", "n"]);
    run(&server, flags.clone(), false, false);
    assert_eq!(config(&server).monitors.kuma.notifications, ["Phone (moi)"]);
    let made = events(&kuma, "addNotification");
    // asked again: Enter keeps what works, and nothing new is made
    answers(&server, &[""]);
    let (out, open) = run(&server, flags.clone(), false, true);
    let asked = server.fixture.asked();
    let menu = asked.iter().rev().find(|q| q.contains("How should this server tell you")).unwrap();
    assert!(menu.contains("Keep them as they are: Phone (moi)"), "{menu}");
    let flat = menu.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(flat.contains("If empty: they keep going through Phone (moi), which work: nothing new is made"), "{menu}");
    assert_eq!(config(&server).monitors.kuma.notifications, ["Phone (moi)"]);
    assert_eq!(events(&kuma, "addNotification"), made, "{out}");
    assert!(!open.iter().any(|line| line.contains("alert")), "{open:?}");
    // both, then an empty answer for the email: not now for it, said in one line, and the phone that
    // works goes on alerting; that is no failure, and the question is not asked again
    answers(&server, &["4", "", "", "", "", "y", "n"]);
    let (out, open) = run(&server, flags, false, true);
    assert!(out.contains("Not now for email.\n"), "{out}");
    assert_eq!(config(&server).monitors.kuma.notifications, ["Phone (moi)"]);
    assert!(!open.iter().any(|line| line.contains("could not be set up")), "{open:?}");
}

#[test]
fn a_test_that_did_not_arrive_or_could_not_be_sent_goes_back_to_the_question() {
    let (server, kuma) = with_kuma("alerts-back");
    // phone, default server, subscribed, it did NOT arrive; asked again: not now
    answers(&server, &["2", "", "", "n", "4"]);
    let flags = Answers { no_watchdog: true, no_status_page: true, ..Answers::default() };
    let (out, _) = run(&server, flags.clone(), false, false);
    let menus = |server: &Server| {
        server
            .fixture
            .asked()
            .iter()
            .filter(|q| q.contains("How should this server tell you when something is wrong?"))
            .count()
    };
    assert_eq!(menus(&server), 2, "{out}");
    assert_eq!(events(&kuma, "addNotification"), 0, "nothing that was not seen to arrive is kept");
    assert!(config(&server).monitors.kuma.notifications.is_empty());
    assert!(out.contains("Not now: nobody is told when something breaks."), "{out}");
    // Kuma could not send it: said with the service's own words, and asked again
    kuma.state().refuse_test = Some("Invalid login: 535 Authentication failed".to_string());
    // Enter for the API key that would add the sender's domain: that step is skipped
    answers(&server, &["1", "1", "alerts@example.com", "FAKE-wrong-key", "ada@example.com", "", "4"]);
    let (out, _) = run(&server, flags, false, false);
    assert!(
        out.contains("Uptime Kuma could not send the test email: Invalid login: 535 Authentication failed\n"),
        "{out}"
    );
    assert_eq!(menus(&server), 4, "{out}");
    assert_eq!(events(&kuma, "addNotification"), 0);
    assert!(!out.contains("FAKE-wrong-key"), "{out}");
}

fn seeded(kuma: &FakeKuma, id: i64, name: &str, settings: &Value) {
    let mut settings = settings.clone();
    settings["name"] = json!(name);
    kuma.state().notifications.push(
        json!({ "id": id, "name": name, "active": true, "isDefault": false, "userId": 1, "config": settings.to_string() }),
    );
}

#[test]
fn notifications_that_are_in_kuma_are_listed_used_and_never_changed() {
    let (server, kuma) = with_kuma("alerts-existing-notification");
    seeded(&kuma, 7, "Team chat", &json!({ "type": "slack", "slackwebhookURL": "https://hooks.example.com/FAKE" }));
    let before = kuma.state().notifications.clone();
    // the one that is there; no status page
    answers(&server, &["5", "n"]);
    let flags = Answers { no_watchdog: true, ..Answers::default() };
    let (out, _) = run(&server, flags, false, false);
    let asked = server.fixture.asked();
    assert!(asked[0].contains("  5. \"Team chat\" (slack), as it is in Uptime Kuma\n"), "{asked:?}");
    assert_eq!(config(&server).monitors.kuma.notifications, ["Team chat"]);
    assert_eq!(kuma.monitor_named("Server Resources").unwrap()["notificationIDList"], json!({ "7": true }));
    // used, never written to, never made the default, and not asked about either
    assert_eq!(kuma.state().notifications, before);
    assert_eq!(events(&kuma, "addNotification"), 0);
    assert!(!server.fixture.asked().iter().any(|q| q.contains("Default enabled")), "{:?}", server.fixture.asked());
    assert!(!out.contains("hooks.example.com"), "{out}");
    assert_eq!(monitors::who_is_told(&config(&server), &db(&server)).places, ["\"Team chat\""]);
}

#[test]
fn a_notification_moi_did_not_make_is_never_written_to_whatever_it_is_called() {
    let (server, kuma) = with_kuma("alerts-namesake");
    // somebody's, with the name moi would give its own
    seeded(&kuma, 3, "Email (moi)", &json!({ "type": "smtp", "smtpHost": "mail.example.org" }));
    let before = kuma.state().notifications[0].clone();
    run(&server, mail_flags(&server), true, false);
    assert_eq!(kuma.state().notifications[0], before);
    assert_eq!(config(&server).monitors.kuma.notifications, ["Email (moi) 2"]);
    assert_eq!(settings_of(&kuma, "Email (moi) 2").unwrap()["smtpHost"], "smtp.resend.com");
    assert_ne!(alerts::made(&db(&server)).email, Some(3));
}

#[test]
fn the_default_for_new_monitors_is_asked_and_never_answered_by_yes() {
    // `--yes`: other tools' monitors keep getting what they got
    let (server, kuma) = with_kuma("alerts-default-yes");
    run(&server, mail_flags(&server), true, false);
    assert_eq!(kuma.state().notifications[0]["isDefault"], false);
    assert_eq!(server.fixture.asked(), Vec::<String>::new());
    // said with the flag
    let (server, kuma) = with_kuma("alerts-default-said");
    let mut flags = mail_flags(&server);
    flags.default_notifications = true;
    let (out, _) = run(&server, flags, true, false);
    assert!(
        out.contains(
            "the notification \"Email (moi)\": Default enabled: off → Default enabled: on; because you said yes"
        ),
        "{out}"
    );
    assert_eq!(kuma.state().notifications[0]["isDefault"], true);
    // and the monitors that are there are not touched by it: Kuma is never told to apply it to all
    assert!(kuma.state().events.iter().all(|e| !e.contains("\"applyExisting\":true")));
}

#[test]
fn the_question_about_the_default_says_what_it_changes() {
    let (server, kuma) = with_kuma("alerts-default-question");
    let flags = mail_flags(&server);
    // no API key for the sender's domain; the test arrived; the default: Enter, which is no
    answers(&server, &["", "y", ""]);
    run(&server, flags, false, false);
    let asked = server.fixture.asked();
    let question = asked.iter().find(|q| q.contains("Default enabled")).unwrap_or_else(|| panic!("{asked:?}"));
    assert!(question.trim_start().starts_with("Alerts on monitors made from now on\n"), "{question}");
    assert!(question.contains("Monitors that are there keep what they have"), "{question}");
    assert!(
        question.contains("Undo:") && question.ends_with("Turn on \"Default enabled\" for them? [y/N] "),
        "{question}"
    );
    assert_eq!(kuma.state().notifications[0]["isDefault"], false);
}

#[test]
fn monitors_test_sends_through_every_place_alerts_go() {
    let (server, kuma) = with_kuma("alerts-test");
    // nothing chosen: said, and nothing sent
    let (code, _) = moi(&server, &["monitors", "test"]);
    assert_eq!((code, kuma.state().tests.len()), (2, 0));
    run(&server, mail_flags(&server), true, false);
    seeded(&kuma, 9, "Team chat", &json!({ "type": "slack" }));
    let text = server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let text =
        text.replace("notifications = [\"Email (moi)\"]", "notifications = [\"Email (moi)\", \"Team chat\", \"Gone\"]");
    server.host.write(Path::new("/etc/moi/moi.toml"), text.as_bytes(), 0o644).unwrap();
    kuma.state().tests.clear();
    let (code, out) = moi(&server, &["monitors", "test"]);
    assert_eq!(
        out,
        "sent    Email (moi) (email)\nsent    Team chat (\"Team chat\")\nfailed  Gone (\"Gone\"): Uptime Kuma has no notification of this name\n1 of 3 could not be sent, so alerts would not arrive that way either: `moi init monitors` on this server sets them up again\n"
    );
    assert_eq!(code, 1);
    // each with the settings Kuma keeps for it
    let sent: Vec<Value> = kuma.state().tests.iter().map(|t| t["name"].clone()).collect();
    assert_eq!(sent, [json!("Email (moi)"), json!("Team chat")]);
    assert_eq!(kuma.state().tests[0]["smtpPassword"], "FAKE-re_key");
    // what the mail server says is passed on; `--json` has the same
    kuma.state().refuse_test = Some("connect ECONNREFUSED".to_string());
    let (code, out) = moi(&server, &["--json", "monitors", "test"]);
    let doc: Value = serde_json::from_str(&out).unwrap();
    assert_eq!(code, 1);
    assert_eq!(doc["ok"], false);
    assert_eq!(
        doc["tested"][0],
        json!({ "notification": "Email (moi)", "place": "email", "ok": false, "error": "connect ECONNREFUSED" })
    );
}

// ----------------------------------------------------------------------------------------- watchdog

const PING: &str = "https://hc-ping.com/FAKE0000-1111-2222-3333-444444444444";

fn healthchecks(server: &Server, status: &'static str) {
    let handler: cestmoi::host::HttpHandler =
        Arc::new(move |_, _| format!("HTTP/1.1 {status}\r\nContent-Length: 2\r\n\r\nOK").into_bytes());
    server.fixture.set_http_at("hc-ping.com:443", handler);
}

#[test]
fn the_watchdog_is_offered_with_its_reason_tried_and_made_as_a_monitor_of_mois() {
    let (server, kuma) = with_kuma("alerts-watchdog");
    healthchecks(&server, "200 OK");
    // not now; the ping address; then the questions of the status page go unanswered
    answers(&server, &["4", PING, "n"]);
    let (out, _) = run(&server, Answers::default(), false, false);
    for line in [
        "At healthchecks.io: a check that tells you when this server goes quiet\n",
        "https://healthchecks.io\n",
        "Period 1 minute, Grace Time 5 minutes.",
        "moi makes the monitor \"Server Watchdog: Healthchecks.io\" that pings it every minute.\n",
    ] {
        assert!(out.contains(line), "{line} in {out}");
    }
    assert!(server.fixture.asked_secret().iter().any(|q| q.trim_start().starts_with("The watchdog's ping address\n")));
    // the address is a secret: in secrets.toml, referred to from moi.toml, printed nowhere
    let config = config(&server);
    assert_eq!(config.monitors.healthchecks.ping_url.clone().unwrap().expose(), PING);
    assert!(config.monitors.healthchecks.expect_watchdog);
    let text = server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(text.contains("ping_url = \"secret:healthchecks_ping_url\"") && !text.contains("FAKE0000"), "{text}");
    assert!(!out.contains("FAKE0000"), "{out}");
    // the monitor: http to the ping address, every 60 s, 2 retries, and moi's
    let monitor = kuma.monitor_named("Server Watchdog: Healthchecks.io").unwrap();
    assert_eq!((&monitor["type"], &monitor["url"]), (&json!("http"), &json!(PING)));
    assert_eq!((&monitor["interval"], &monitor["maxretries"]), (&json!(60), &json!(2)));
    assert_eq!(monitor["description"], "Managed by moi (watchdog)");
    let told = monitors::who_is_told(&config, &db(&server));
    assert!(told.watchdog && told.places.is_empty());
    assert_eq!(told.sentence(), "nobody, watchdog at healthchecks.io");
    assert!(look(&server).set.contains(&"a watchdog at healthchecks.io".to_string()));
    // a plan never shows the address either
    let (_, plan) = moi(&server, &["monitors", "sync", "--dry-run"]);
    assert!(!plan.contains("FAKE0000"), "{plan}");
}

#[test]
fn the_watchdog_offers_the_phones_ntfy_topic_as_its_integration_at_healthchecks_io() {
    let (server, kuma) = with_kuma("alerts-watchdog-ntfy");
    healthchecks(&server, "200 OK");
    // phone; ntfy's own server; subscribed; it arrived; not the default; the ping address; no status page
    answers(&server, &["2", "", "", "y", "n", PING, "n"]);
    let (out, _) = run(&server, Answers::default(), false, false);
    let topic = settings_of(&kuma, "Phone (moi)").unwrap()["ntfytopic"].as_str().unwrap().to_string();
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains(&format!(
            "Open Integrations (at the top), find ntfy and click Add Integration. Topic: {topic}. Server URL: https://ntfy.sh. Priority for \"down\" events: 5 (max); for \"up\" events: 3. Click Save Integration"
        )),
        "{out}"
    );
    assert!(!words.contains("check that the email or phone you want to be told on is there"), "{out}");
    // a phone notification moi has no record of making (made by hand, or by an older moi) is found
    // all the same: the steps name its topic
    db(&server).unset_setting("alerts.made");
    db(&server).unset_setting("init.watchdog");
    let text = server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let text: String = text
        .lines()
        .filter(|l| !l.starts_with("ping_url") && !l.starts_with("expect_watchdog") && *l != "[monitors.healthchecks]")
        .map(|l| format!("{l}\n"))
        .collect();
    server.host.write(Path::new("/etc/moi/moi.toml"), text.as_bytes(), 0o600).unwrap();
    answers(&server, &[PING, "n"]);
    let (out, _) = run(&server, Answers::default(), false, false);
    let words = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        words.contains(&format!("find ntfy and click Add Integration. Topic: {topic}.")),
        "{out}\n{}",
        server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap()
    );
}

#[test]
fn a_ping_address_that_does_not_answer_is_not_kept_and_enter_means_no_watchdog() {
    let (server, kuma) = with_kuma("alerts-watchdog-bad");
    healthchecks(&server, "404 Not Found");
    answers(&server, &["4", PING, "", "n"]);
    let (out, _) = run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked_secret();
    assert!(asked[1].contains("Now:      the last one does not work: it answers HTTP 404"), "{asked:?}");
    assert!(out.contains("No watchdog: when this server or Uptime Kuma is down, nobody is told.\n"), "{out}");
    assert!(config(&server).monitors.healthchecks.ping_url.is_none());
    assert!(kuma.monitor_named("Server Watchdog: Healthchecks.io").is_none());
    assert!(look(&server).set.contains(&"no watchdog, as you chose".to_string()));
    // `--yes` has no address to give: left open, with the flag that takes one
    let (server, _) = with_kuma("alerts-watchdog-yes");
    let (_, open) = run(&server, Answers { no_status_page: true, ..Answers::default() }, true, false);
    assert!(
        open.contains(
            &"no watchdog: `moi init monitors` at a terminal asks for its ping address from healthchecks.io"
                .to_string()
        ),
        "{open:?}"
    );
    // the flag
    healthchecks(&server, "200 OK");
    server.host.create_dir_all(Path::new("/root"), 0o700).unwrap();
    server.host.write(Path::new("/root/ping"), format!("{PING}\n").as_bytes(), 0o600).unwrap();
    let flags = Answers { watchdog_url_file: Some("/root/ping".into()), no_status_page: true, ..Answers::default() };
    run(&server, flags, true, false);
    assert_eq!(config(&server).monitors.healthchecks.ping_url.clone().unwrap().expose(), PING);
}

/// A watchdog monitor of the owner's that pings healthchecks.io, made by hand before moi.
fn their_watchdog(kuma: &FakeKuma) -> Value {
    let theirs = json!({
        "id": 5, "name": "Healthchecks", "type": "http", "active": true, "interval": 60, "maxretries": 2,
        "url": "https://hc-ping.com/FAKE9999", "notificationIDList": {}, "accepted_statuscodes": ["200-299"],
    });
    kuma.state().monitors.insert(5, theirs.clone());
    theirs
}

#[test]
fn a_watchdog_that_is_there_is_taken_over_in_place_with_its_history() {
    let (server, kuma) = with_kuma("alerts-watchdog-there");
    their_watchdog(&kuma);
    // --yes takes the default: moi takes it over
    let (out, open) = run(&server, Answers { no_status_page: true, ..Answers::default() }, true, false);
    assert!(!open.iter().any(|line| line.contains("watchdog")), "{open:?}");
    // the same monitor, kept: its address is the secret, and it is moi's from now on
    let monitor = kuma.state().monitors[&5].clone();
    assert_eq!(monitor["url"], "https://hc-ping.com/FAKE9999");
    assert_eq!(monitor["description"], json!(monitors::description(monitors::WATCHDOG)), "{monitor}");
    assert!(kuma.tags_of(5).contains(&"moi".to_string()), "{:?}", kuma.tags_of(5));
    let config = config(&server);
    assert_eq!(config.monitors.healthchecks.ping_url.clone().unwrap().expose(), "https://hc-ping.com/FAKE9999");
    assert!(config.monitors.healthchecks.expect_watchdog);
    let secrets = server.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert!(secrets.contains("healthchecks_ping_url = \"https://hc-ping.com/FAKE9999\""), "{secrets}");
    let bound = monitors::bindings(&db(&server)).unwrap();
    assert!(bound.iter().any(|b| b.owner == monitors::WATCHDOG && b.kuma_id == Some(5)), "{bound:?}");
    assert!(out.contains("the monitor \"Healthchecks\" (id 5)"), "{out}");
    assert!(monitors::who_is_told(&config, &db(&server)).watchdog);
}

#[test]
fn a_watchdog_that_is_there_stays_the_owners_when_they_say_so() {
    let (server, kuma) = with_kuma("alerts-watchdog-theirs");
    let theirs = their_watchdog(&kuma);
    // not now for alerts; "no" to the takeover: leave it yours
    answers(&server, &["4", "n"]);
    let (out, _) = run(&server, Answers { no_status_page: true, ..Answers::default() }, false, false);
    let asked = server.fixture.asked();
    assert!(asked.iter().any(|q| q.contains("Let moi take it over?")), "{asked:?}");
    assert!(
        out.contains(
            "\"Healthchecks\" stays yours: moi warns when it is paused or gone, and makes no watchdog of its own."
        ),
        "{out}"
    );
    assert_eq!(kuma.state().monitors[&5], theirs, "not touched");
    let config = config(&server);
    assert!(config.monitors.healthchecks.ping_url.is_none());
    assert!(config.monitors.healthchecks.expect_watchdog, "moi warns when it is paused or gone");
}

#[test]
fn the_watchdog_flag_comes_before_the_one_that_is_there() {
    let (server, kuma) = with_kuma("alerts-watchdog-flag-first");
    their_watchdog(&kuma);
    healthchecks(&server, "200 OK");
    let file = "/etc/moi/ping-url";
    server.host.write(Path::new(file), format!("{PING}\n").as_bytes(), 0o600).unwrap();
    let flags = Answers { no_status_page: true, watchdog_url_file: Some(file.into()), ..Answers::default() };
    run(&server, flags, true, false);
    assert_eq!(
        config(&server).monitors.healthchecks.ping_url.clone().unwrap().expose(),
        PING,
        "the address the flag gave, not the monitor's"
    );
}

// -------------------------------------------------------------------------------------- status page

#[test]
fn the_status_page_is_made_once_with_what_was_asked_and_never_touched_again() {
    let (server, kuma) = with_kuma("alerts-page");
    // not now; no watchdog; a page: yes, its title, its description, its footer
    answers(&server, &["4", "", "y", "Ada's server", "How it is, right now.", "Run by Ada."]);
    let (out, _) = run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    assert!(asked.iter().any(|q| q.ends_with("Its title [Myserver status]: ")), "{asked:?}");
    assert!(out.contains("the status page /status/moi: none: Uptime Kuma had no status page /status/moi → \"Ada's server\", open to anyone with the address; yours from now on; because you said yes to a status page"), "{out}");
    let saved = kuma.state().pages["moi"].clone();
    let settings = &saved["config"];
    assert_eq!(settings["title"], "Ada's server");
    assert_eq!(settings["description"], "How it is, right now.");
    assert_eq!(settings["footerText"], "Run by Ada.");
    assert_eq!(
        (&settings["slug"], &settings["theme"], &settings["published"]),
        (&json!("moi"), &json!("auto"), &json!(true))
    );
    assert_eq!(settings["customCSS"], page::CSS);
    assert_eq!((&settings["showPoweredBy"], &settings["domainNameList"]), (&json!(false), &json!([])));
    // moi's monitors of that moment are on it
    let id = |name: &str| kuma.monitor_named(name).unwrap()["id"].clone();
    let both = json!([{ "id": id("Server Resources") }, { "id": id("Server Snapshot") }]);
    assert_eq!(saved["groups"], json!([{ "name": "Server", "monitorList": both }]));
    // a later run, even one that changes the group, writes nothing to it
    let saves = (events(&kuma, "addStatusPage"), events(&kuma, "saveStatusPage"));
    assert_eq!(saves, (1, 1));
    answers(&server, &["4", ""]);
    run(&server, Answers::default(), false, true);
    assert_eq!((events(&kuma, "addStatusPage"), events(&kuma, "saveStatusPage")), saves);
    assert_eq!(kuma.state().pages["moi"], saved);
    assert!(look(&server).set.contains(&"the status page /status/moi in Uptime Kuma".to_string()));
}

#[test]
fn a_page_with_the_slug_that_moi_did_not_make_is_left_alone() {
    let (server, kuma) = with_kuma("alerts-page-theirs");
    let theirs =
        json!({ "config": { "slug": "moi", "title": "Mine", "customCSS": "body { color: red }" }, "groups": [] });
    kuma.state().pages.insert("moi".to_string(), theirs.clone());
    let flags =
        Answers { status_page: true, status_title: Some("Other".to_string()), no_watchdog: true, ..Answers::default() };
    let (out, _) = run(&server, flags, true, false);
    assert!(out.contains("Uptime Kuma has a status page at /status/moi: moi leaves it as it is.\n"), "{out}");
    assert_eq!(kuma.state().pages["moi"], theirs);
    assert_eq!((events(&kuma, "addStatusPage"), events(&kuma, "saveStatusPage")), (0, 0));
}

#[test]
fn the_pages_design_loads_nothing_and_follows_the_visitors_device() {
    // nothing from elsewhere: no address, no import, no font file
    for word in ["http", "url(", "@import", "@font-face"] {
        assert!(!page::CSS.contains(word), "{word}");
    }
    assert!(page::CSS.contains("font-family: system-ui"));
    assert!(page::CSS.contains("@media (max-width: 600px)"));
    assert!(page::CSS.contains(".dark"));
    // a no is kept and not asked again
    let (server, kuma) = with_kuma("alerts-page-no");
    answers(&server, &["4", "", "n"]);
    run(&server, Answers::default(), false, false);
    assert!(kuma.state().pages.is_empty());
    assert!(look(&server).set.contains(&"no status page, as you chose".to_string()));
    let before = server.fixture.asked().len();
    run(&server, Answers { no_watchdog: true, ..Answers::default() }, true, false);
    assert_eq!(server.fixture.asked().len(), before);
    assert!(kuma.state().pages.is_empty());
}

#[test]
fn the_pages_public_name_is_asked_with_no_as_the_default_and_is_a_route_of_mois() {
    // no public domain: nothing is asked about a name
    let (server, kuma) = with_kuma("alerts-page-name-none");
    answers(&server, &["4", "", "y", "", "", ""]);
    run(&server, Answers::default(), false, false);
    assert!(!server.fixture.asked().iter().any(|q| q.contains("public name")), "{:?}", server.fixture.asked());
    assert_eq!(kuma.state().pages["moi"]["config"]["domainNameList"], json!([]));

    // a domain, and a Kuma in a container: asked after the page's words, and Enter is no
    let with_domain = |test: &str| {
        let mut build = server::named("shared");
        build.container(made_container());
        let server = build.open(test);
        let text = format!(
            "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[checks.resources]\n\n[cloudflare]\ndomain = \"example.com\"\n\n[monitors.kuma]\ncontainer = \"uptime-kuma\"\n{LOGIN}"
        );
        common::write_config(&server.fixture, &text, Some(SECRETS));
        let kuma = FakeKuma::new("2.5.13", "admin", "FAKE-kuma-pw");
        kuma.serve(&server.fixture);
        (server, kuma)
    };
    let (server, kuma) = with_domain("alerts-page-name-no");
    answers(&server, &["4", "", "y", "", "", "", ""]);
    run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    let last = asked.last().unwrap();
    assert!(last.trim_start().starts_with("A public name for the status page\n"), "{last}");
    assert!(
        last.contains("never to Uptime Kuma's sign-in or settings") && last.ends_with("Give it one? [y/N] "),
        "{last}"
    );
    assert_eq!(kuma.state().pages["moi"]["config"]["domainNameList"], json!([]));

    // yes: the name is proposed, the page is told its name, and the route is step 6's to make. Here no
    // proxy takes routes, so it says why and leaves the command that tries again
    let (server, kuma) = with_domain("alerts-page-name-yes");
    answers(&server, &["4", "", "y", "", "", "", "y", ""]);
    let (out, open) = run(&server, Answers::default(), false, false);
    assert!(server.fixture.asked().iter().any(|q| q.ends_with("The name [status.example.com]: ")));
    assert_eq!(kuma.state().pages["moi"]["config"]["domainNameList"], json!(["status.example.com"]));
    assert!(
        out.contains("status.example.com has no route yet: Traefik (traefik): traefik has no file provider"),
        "{out}"
    );
    assert_eq!(
        open,
        [format!(
            "the status page's public name status.example.com: `moi route add uptime-kuma --name status.example.com --who anyone --health /api/entry-page --only \"{}\"`",
            page::paths().join(" ")
        )]
    );
    // `--yes` gives no public name; the flag does
    let (server, kuma) = with_domain("alerts-page-name-flag");
    let flags = Answers { no_watchdog: true, status_name: Some("up.example.com".to_string()), ..Answers::default() };
    run(&server, flags, true, false);
    assert_eq!(kuma.state().pages["moi"]["config"]["domainNameList"], json!(["up.example.com"]));
    let (server, kuma) = with_domain("alerts-page-name-yes-flag");
    run(&server, Answers { no_watchdog: true, ..Answers::default() }, true, false);
    assert_eq!(kuma.state().pages["moi"]["config"]["domainNameList"], json!([]));
}

#[test]
fn a_kuma_that_does_not_answer_has_refused_nothing_and_no_new_login_is_asked_for() {
    let server = server::named("shared").open("alerts-silent");
    let text = format!(
        "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[monitors.kuma]\nurl = \"http://kuma.test:3001\"\n{LOGIN}"
    );
    common::write_config(&server.fixture, &text, Some(SECRETS));
    // somebody is at the terminal, and nothing answers at Kuma's address
    answers(&server, &["never asked for"]);
    let (_, open) = run(&server, Answers::default(), false, false);
    assert_eq!(server.fixture.asked(), Vec::<String>::new());
    assert!(
        open.len() == 1 && open[0].starts_with("Uptime Kuma at http://kuma.test:3001 does not answer ("),
        "{open:?}"
    );
    let secrets = server.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert!(secrets.contains("FAKE-kuma-pw"), "the login moi has is kept");
}

/// moi's own Kuma that did not answer in time (a slow first start): the next `moi init` starts it again
/// and waits for it, and never takes it for somebody else's.
#[test]
fn moi_s_own_kuma_that_was_slow_to_start_is_waited_for_again_by_the_next_init() {
    let (server, kuma) = without_kuma("alerts-install-slow");
    let busy: cestmoi::host::HttpHandler =
        Arc::new(|_, _| b"HTTP/1.1 502 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec());
    server.fixture.set_http(busy);
    let (_, open) = run(&server, Answers::default(), true, false);
    assert!(open.iter().any(|line| line.contains("Uptime Kuma was started and does not answer yet")), "{open:?}");
    assert_eq!(config(&server).monitors.kuma.container, None);
    // it answers now
    kuma.serve(&server.fixture);
    let (out, open) = run(&server, Answers::default(), true, false);
    assert!(out.contains("moi's Uptime Kuma in /opt/services/uptime-kuma did not answer the last time"), "{out}");
    assert!(!out.contains("moi installs no second one"), "{out}");
    assert!(!open.iter().any(|line| line.contains("Uptime Kuma")), "{open:?}");
    assert_eq!(config(&server).monitors.kuma.container.as_deref(), Some("uptime-kuma"));
    assert_eq!(server.fixture.commands_run().iter().filter(|c| *c == UP).count(), 2);
    assert_eq!(kuma.state().users.len(), 1);
}

/// Where SELinux is on, Kuma's data directory is made by moi and labelled for containers before it
/// starts: without it Kuma may not write its database and never answers.
#[test]
fn where_selinux_is_on_kumas_data_is_made_and_labelled_for_containers() {
    let (server, _kuma) = without_kuma("alerts-install-selinux");
    server.host.create_dir_all(Path::new("/sys/fs/selinux"), 0o755).unwrap();
    server.host.write(Path::new("/sys/fs/selinux/enforce"), b"1\n", 0o644).unwrap();
    server.fixture.add_command("restorecon...", 0, "");
    server.fixture.add_command("chcon...", 0, "");
    run(&server, Answers::default(), true, false);
    assert!(server.host.exists(Path::new("/opt/services/uptime-kuma/data")));
    let ran = server.fixture.commands_run();
    let label = ran.iter().position(|c| c == "chcon -R -t container_file_t /opt/services/uptime-kuma");
    let up = ran.iter().position(|c| c == UP);
    assert!(label.is_some() && label < up, "labelled before it starts: {ran:#?}");
}

#[test]
fn a_watchdog_that_works_is_said_in_one_line_and_enter_never_removes_one_that_is_stored() {
    let (server, _kuma) = with_kuma("alerts-watchdog-again");
    healthchecks(&server, "200 OK");
    answers(&server, &["4", PING, "n"]);
    run(&server, Answers::default(), false, false);
    // `moi init monitors` again: the watchdog works, so its steps and its question are not there
    let asked_before = server.fixture.asked_secret().len();
    let (_, out) = moi(&server, &["init", "monitors"]);
    assert!(out.contains("The watchdog works: healthchecks.io answers its ping address just now."), "{out}");
    assert!(!out.contains("At healthchecks.io: a check that tells you"), "{out}");
    assert_eq!(server.fixture.asked_secret().len(), asked_before, "{out}");
    // a stored address that stops working is asked about, and Enter keeps it
    healthchecks(&server, "404 Not Found");
    // alerts still go nowhere, so that is asked again (not now); then Enter at the ping address
    answers(&server, &["4", ""]);
    let (_, out) = moi(&server, &["init", "monitors"]);
    let asked = server.fixture.asked_secret();
    let last = asked.last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        last.contains("Now: the ping address stored for the watchdog does not work: it answers HTTP 404"),
        "{last}"
    );
    assert!(last.contains("Paste the new one (Enter keeps the one stored):"), "{last}");
    assert!(out.contains("The watchdog's ping address stays as it was."), "{out}");
    assert_eq!(config(&server).monitors.healthchecks.ping_url.clone().unwrap().expose(), PING);
    assert!(!look(&server).set.contains(&"no watchdog, as you chose".to_string()));
}
