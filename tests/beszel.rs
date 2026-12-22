//! Beszel (ARCHITECTURE.md § Beszel): `moi init`'s group, the agent's unit, the relay, the two systems
//! in the hub and the devbox's paused while it sleeps, against the fake hub in `tests/fakes/beszel.rs`
//! and a played gateway. The real hub and agent are in `tests/beszel_it.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "fakes/beszel.rs"]
mod fake;

use std::path::Path;
use std::sync::Arc;

use cestmoi::beszel::{self, agent, install, relay};
use cestmoi::cli;
use cestmoi::config::{self, Config, Paths};
use cestmoi::host::HttpHandler;
use cestmoi::init::beszel::{self as group, Answers};
use cestmoi::init::groups::{Flags, Session};
use cestmoi::pinned::Pinned;
use cestmoi::state::StateDir;
use common::server::{self, Server};
use fake::FakeHub;

/// Text as it reads, whatever the width it was wrapped to.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const BASE: &str = "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n";
/// Where moi's own hub answers: its port on the server itself.
const HUB: &str = "127.0.0.1:8090";
/// Where a hub that publishes no port answers: its container's address, for as long as it has it.
const HUB_INSIDE: &str = "172.20.64.2:8090";
const UP: &str = "docker compose --project-directory /opt/services/beszel up -d --quiet-pull";
const EMAIL: &str = "alex@example.com";
const SERVER_SOCKET: &str = "/beszel_socket/moi/moi-server.sock";
const DEVBOX_SOCKET: &str = "/beszel_socket/moi/moi-devbox.sock";
const GATEWAY: &str = "127.0.0.1:8080";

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

fn read(server: &Server, path: &str) -> String {
    server.host.read_to_string(Path::new(path)).unwrap_or_default()
}

fn ran(server: &Server, line: &str) -> usize {
    server.fixture.commands_run().iter().filter(|c| c.as_str() == line).count()
}

/// The hub's container as moi's compose file makes it.
fn made_container() -> server::Container {
    made_before().publishes_on("127.0.0.1", 8090, 8090)
}

/// The hub's container as moi's compose file made it before it published a port.
fn made_before() -> server::Container {
    server::container(install::CONTAINER, &format!("{}:{}", install::IMAGE, install::VERSION))
        .exposes(8090)
        .label("moi.made", "beszel")
        .bind("/opt/services/beszel/beszel_data", "/beszel_data")
        .bind("/opt/services/beszel/beszel_socket", "/beszel_socket")
        .on("web")
}

/// What every test needs of the machine: systemd that does as told and says "active", the agent's
/// program in its place (the download is `the_agent_comes_out_of_its_release_archive`'s), and
/// `useradd` that adds the user.
fn machine(server: &Server) {
    let fixture = &server.fixture;
    for line in [
        "daemon-reload",
        "enable moi-metrics-agent.service",
        "restart moi-metrics-agent.service",
        "is-active --quiet moi-metrics-agent.service",
        "disable --now moi-metrics-agent.service",
        "enable moi-metrics-relay.socket",
        "restart moi-metrics-relay.socket",
        "is-active --quiet moi-metrics-relay.socket",
        "disable --now moi-metrics-relay.socket",
        "stop moi-metrics-relay.service",
    ] {
        fixture.add_command(&format!("systemctl {line}"), 0, "");
    }
    fixture.add_command("userdel moi-metrics", 0, "");
    let host = Arc::clone(&server.host);
    fixture.on_command(
        "userdel moi-metrics",
        Arc::new(move || {
            let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap();
            let left: String =
                passwd.lines().filter(|l| !l.starts_with("moi-metrics:")).map(|l| format!("{l}\n")).collect();
            host.write(Path::new("/etc/passwd"), left.as_bytes(), 0o644).unwrap();
        }),
    );
    fixture.add_command_then("useradd ...", 0, "");
    let host = Arc::clone(&server.host);
    fixture.on_command(
        "useradd ...",
        Arc::new(move || {
            let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap();
            let line = "moi-metrics:x:997:997:moi's metrics agent:/nonexistent:/usr/sbin/nologin\n";
            host.write(Path::new("/etc/passwd"), format!("{passwd}{line}").as_bytes(), 0o644).unwrap();
        }),
    );
    server.host.write(Path::new("/etc/group"), b"root:x:0:\ndocker:x:990:\nsystemd-journal:x:101:\n", 0o644).unwrap();
    server.host.create_dir_all(&agent::PROGRAM.dir(), 0o755).unwrap();
    server.host.write(&agent::PROGRAM.path(), b"FAKE program", 0o755).unwrap();
    server.host.create_dir_all(Path::new("/usr/lib/systemd"), 0o755).unwrap();
    server.host.write(Path::new(relay::PROXY), b"FAKE program", 0o755).unwrap();
}

/// A server with no hub, where `docker compose up` brings moi's own, new and without a user.
fn without_hub(test: &str) -> (Server, FakeHub) {
    let server = server::named("shared").open(test);
    common::write_config(&server.fixture, BASE, Some("[secrets]\n"));
    machine(&server);
    let hub = FakeHub::fresh();
    hub.serve(&server.fixture, HUB);
    let mut after = server::named("shared");
    after.container(made_container());
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    (server, hub)
}

/// A server where Beszel is set up: moi's hub with moi's login, the agent not yet.
fn set_up(test: &str, more: &dyn Fn(&mut server::Build)) -> (Server, FakeHub) {
    let mut build = server::named("shared");
    build.container(made_container());
    more(&mut build);
    let server = build.open(test);
    let text = format!(
        "{BASE}\n[beszel]\nenabled = true\ncontainer = \"beszel\"\nemail = \"{EMAIL}\"\npassword = \"secret:beszel_password\"\n\n[checks.services]\n"
    );
    common::write_config(&server.fixture, &text, Some("[secrets]\nbeszel_password = \"FAKE-beszel-pw\"\n"));
    machine(&server);
    let hub = FakeHub::with_user(EMAIL, "FAKE-beszel-pw");
    hub.serve(&server.fixture, HUB);
    (server, hub)
}

/// devbox on the server: its configuration with the VM's address and the hub's key its agent lets
/// in, and the gateway, which says what `vm` holds.
fn devbox(server: &Server, key: Option<&str>, vm: &Arc<std::sync::Mutex<&'static str>>) {
    let metrics = key.map(|key| format!("\n[metrics]\nkey = \"{key}\"\n")).unwrap_or_default();
    let text = format!(
        "domain = \"example.com\"\ninstance = \"devbox\"\nversion = 1\n\n[gateway]\nlisten = \"{GATEWAY}\"\n\n[vm]\naddress = \"10.0.0.10\"\n{metrics}"
    );
    server.host.create_dir_all(Path::new("/etc/devbox"), 0o755).unwrap();
    server.host.write(Path::new("/etc/devbox/devbox.toml"), text.as_bytes(), 0o644).unwrap();
    let gateway = Arc::clone(vm);
    let handler: HttpHandler = Arc::new(move |_, _| {
        let (state, phase) = gateway.lock().unwrap().split_once(' ').unwrap();
        let body = format!(
            "{{\"v\":1,\"status\":\"ok\",\"problems\":[],\"vm\":\"{state}\",\"phase\":\"{phase}\",\"checkedAt\":1}}"
        );
        format!("HTTP/1.1 200 X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
    });
    server.fixture.set_http_at(GATEWAY, handler);
    // Incus, which says whether the VM sleeps, as `devbox status` asks it: from the same word
    common::incus::serve(&server.fixture, vm);
}

/// Run the group. Returns what it printed and what it left open.
fn run(server: &Server, answers: Answers, yes: bool, change: bool) -> (String, Vec<String>) {
    let found = cestmoi::init::discover(&server.host);
    let flags = Flags { yes, beszel_flags: answers, ..Flags::default() };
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
        Err(e) => {
            out.extend(e.to_string().bytes());
            e.exit_code()
        }
    };
    (code, String::from_utf8(out).unwrap())
}

// ------------------------------------------------------------------------------------------ versions

#[test]
fn the_hub_the_agent_and_the_devboxs_agent_are_one_release_and_the_integration_stage_runs_it() {
    assert_eq!(agent::PROGRAM.version, install::VERSION);
    // the VM's agent is devbox's to install, and the hub must be the pair that was tried with it
    assert_eq!(devbox_core::metrics::VERSION, install::VERSION);
    let script = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/scripts/it-services.sh")).unwrap();
    assert!(script.contains(&format!("BESZEL_VERSION={}", install::VERSION)), "the integration stage runs another hub");
}

#[test]
fn the_agent_comes_out_of_its_release_archive_and_a_wrong_checksum_installs_nothing() {
    use sha2::Digest;
    let server = server::named("shared").open("beszel-archive");
    // a release archive as Beszel's: the program beside a licence
    let mut archive = tar::Builder::new(flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast()));
    for (name, body) in [("LICENSE", &b"MIT"[..]), ("tool", &b"FAKE program"[..])] {
        let mut header = tar::Header::new_gnu();
        header.set_size(body.len() as u64);
        header.set_mode(0o755);
        header.set_cksum();
        archive.append_data(&mut header, name, body).unwrap();
    }
    let bytes: &'static [u8] = archive.into_inner().unwrap().finish().unwrap().leak();
    let sum: &'static str = sha2::Sha256::digest(bytes).iter().map(|b| format!("{b:02x}")).collect::<String>().leak();
    let serve = |authority: &str| {
        let handler: HttpHandler = Arc::new(move |_, _| {
            let mut out = format!("HTTP/1.1 200 X\r\nContent-Length: {}\r\n\r\n", bytes.len()).into_bytes();
            out.extend(bytes);
            out
        });
        server.fixture.set_http_at(authority, handler);
    };
    serve("downloads.example.com:443");
    server.fixture.add_command("uname -m", 0, "x86_64\n");
    let builds: &'static [(&str, &str, &str)] = vec![("x86_64", "amd64", sum)].leak();
    let tool = Pinned {
        name: "tool",
        version: "1.2.3",
        url: "https://downloads.example.com/{version}/tool_linux_{cpu}.tar.gz",
        builds,
        member: Some("tool"),
    };
    tool.install(&server.host).unwrap();
    assert_eq!(server.host.read(&tool.path()).unwrap(), b"FAKE program");
    // the checksum is the archive's: another archive is refused before anything is unpacked
    let wrong: &'static [(&str, &str, &str)] = vec![("x86_64", "amd64", &sum[..62])].leak();
    let other = Pinned { name: "other", builds: wrong, ..tool };
    let refused = other.install(&server.host).unwrap_err();
    assert!(refused.contains("is not the one moi knows"), "{refused}");
    assert!(!server.host.exists(&other.path()));
    // an archive without the program in it installs nothing either
    let missing = Pinned { name: "missing", member: Some("absent"), ..tool };
    assert!(missing.install(&server.host).is_err());
    assert!(!server.host.exists(&missing.path()));
}

// -------------------------------------------------------------------------------------------- init

#[test]
fn the_question_is_asked_its_default_is_no_and_a_no_touches_nothing() {
    let (server, hub) = without_hub("beszel-no");
    assert_eq!(
        look(&server).missing,
        ["whether you want Beszel, graphs of this server's processor, memory, disks and containers over time"]
    );
    answers(&server, &[""]);
    let (_, open) = run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    let question = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        question.starts_with("Beszel, graphs of this server over time Now: no Beszel runs on this server."),
        "{question}"
    );
    assert!(question.contains("moi installs Beszel's hub henrygd/beszel:0.21.2 in /opt/services/beszel"), "{question}");
    assert!(
        question.contains("installs Beszel's agent 0.21.2 on this server as the service moi-metrics-agent.service"),
        "{question}"
    );
    assert!(question.contains("If no: nothing is installed or changed."), "{question}");
    assert!(asked[0].ends_with("Set it up? [y/N] "), "{asked:?}");
    assert!(open.is_empty(), "{open:?}");
    assert!(!server.host.exists(Path::new(install::DIR)));
    assert!(!server.host.exists(Path::new(agent::UNIT)));
    assert!(hub.state().requests.is_empty(), "{:?}", hub.state().requests);
    assert!(!config(&server).beszel.enabled);
    assert_eq!(look(&server).set, ["no Beszel, as you chose"]);
    // `--yes` takes the default, and what was declined is not asked again
    let (other, _) = without_hub("beszel-no-yes");
    run(&other, Answers::default(), true, false);
    assert_eq!(ran(&other, UP), 0);
    run(&server, Answers::default(), false, false);
    assert_eq!(server.fixture.asked().len(), 1);
}

#[test]
fn the_hub_is_installed_where_none_runs_gets_its_first_user_and_this_server() {
    let (server, hub) = without_hub("beszel-install");
    let flags = Answers { beszel: true, beszel_email: Some(EMAIL.to_string()), ..Answers::default() };
    let (out, open) = run(&server, flags.clone(), true, false);
    // a compose project of one pinned release, on the shared network, kept from Watchtower, with
    // the folder it shares with the server; its port on the server itself only, no password in the file
    let compose = read(&server, "/opt/services/beszel/compose.yaml");
    assert_eq!(compose, install::compose("web", "beszel", 8090));
    for line in [
        "image: henrygd/beszel:0.21.2\n",
        "com.centurylinklabs.watchtower.enable: \"false\"\n",
        "moi.made: \"beszel\"\n",
        "    name: web\n    external: true\n",
        "./beszel_socket:/beszel_socket\n",
        "    ports:\n      - \"127.0.0.1:8090:8090\"\n",
    ] {
        assert!(compose.contains(line), "{line} in {compose}");
    }
    for absent in ["0.0.0.0", "USER_EMAIL", "USER_PASSWORD"] {
        assert!(!compose.contains(absent), "{compose}");
    }
    assert_eq!(ran(&server, UP), 1);
    // the first user, through the hub's own call: the address asked, the password moi's, shown once, kept
    let config = config(&server);
    assert_eq!(config.beszel.container.as_deref(), Some("beszel"));
    assert_eq!(config.beszel.email.as_deref(), Some(EMAIL));
    let password = config.beszel.password.clone().unwrap().expose().to_string();
    assert_eq!(hub.asked("POST /api/beszel/create-user"), 1);
    assert_eq!(hub.state().users[0].0, EMAIL);
    assert_eq!(hub.state().users[0].1, password);
    assert!(password.len() >= 24, "{password}");
    assert_eq!(out.matches(&password).count(), 1, "{out}");
    assert!(read(&server, "/etc/moi/secrets.toml").contains(&format!("beszel_password = \"{password}\"")));
    assert!(!read(&server, "/etc/moi/moi.toml").contains(&password));
    // the agent: a host service under its own user, dialing the hub with its system's token (a
    // credential, never in the unit) and answering on the socket, never SMART, disks every 15 minutes
    let unit = read(&server, agent::UNIT);
    for line in [
        "User=moi-metrics\n",
        "SupplementaryGroups=docker systemd-journal\n",
        "Environment=LISTEN=/opt/services/beszel/beszel_socket/moi/moi-server.sock\n",
        &format!("Environment=\"KEY={}\"\n", fake::KEY),
        "Environment=SMART_DEVICES=\n",
        "Environment=DISK_USAGE_CACHE=15m\n",
        "Restart=always\n",
        "LoadCredential=token:/etc/moi/beszel-agent-token\n",
        "Environment=TOKEN_FILE=%d/token\n",
    ] {
        assert!(unit.contains(line), "{line} in {unit}");
    }
    let hub_url = unit.lines().find_map(|l| l.strip_prefix("Environment=HUB_URL=")).unwrap_or_else(|| panic!("{unit}"));
    assert_eq!(hub_url, "http://127.0.0.1:8090");
    let compose = read(&server, "/opt/services/beszel/compose.yaml");
    assert!(compose.contains("    ports:\n      - \"127.0.0.1:8090:8090\"\n"), "{compose}");
    assert_eq!(db(&server).setting(install::PORT_KEPT).as_deref(), Some("8090"));
    for absent in ["Environment=TOKEN=", "45876", "PORT"] {
        assert!(!unit.contains(absent), "{unit}");
    }
    // the token is the system's in the hub, root's alone on this server, and in no output
    let token = read(&server, agent::TOKEN);
    let fingerprints = hub.state().fingerprints.clone();
    let systems = hub.state().systems.clone();
    assert_eq!(fingerprints.len(), 1);
    assert_eq!(fingerprints[0]["token"], token.as_str());
    assert_eq!(fingerprints[0]["system"], systems[0]["id"]);
    assert_eq!(server.host.metadata(Path::new(agent::TOKEN)).unwrap().mode & 0o777, 0o600);
    assert!(token.len() >= 32 && !unit.contains(&token) && !out.contains(&token), "{token}");
    assert!(read(&server, "/etc/passwd").contains("moi-metrics:x:997:997:moi's metrics agent:"));
    assert_eq!(server.host.metadata(Path::new("/opt/services/beszel/beszel_socket/moi")).unwrap().uid, 997);
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), 1);
    // no port is opened anywhere
    assert!(!server.fixture.commands_run().iter().any(|c| c.contains("iptables") || c.contains("firewall-cmd")));
    // this server is in the hub, by its socket
    assert_eq!(hub.systems(), [("myserver".to_string(), SERVER_SOCKET.to_string(), "pending".to_string())]);
    assert!(flat(&out).contains("Beszel shows this server now (hub and agent work)."), "{out}");
    assert!(open.is_empty(), "{open:?}");
    // every change is recorded: the hub, its first user, moi's login, the agent, its user, the system
    let changes = server.host.changes().take();
    let whats: Vec<&str> = changes.iter().map(|c| c.what.as_str()).collect();
    for what in [
        "Beszel's hub in /opt/services/beszel",
        "the user moi-metrics",
        "the service moi-metrics-agent.service (/etc/systemd/system/moi-metrics-agent.service)",
        "system myserver",
    ] {
        assert!(whats.contains(&what), "{what}: {whats:#?}");
    }
    assert!(whats.iter().any(|w| w.starts_with("the hub's first user ")), "{whats:#?}");
    assert!(
        whats.iter().any(|w| w.starts_with("moi's login to Beszel's hub (beszel.email in /etc/moi/moi.toml")),
        "{whats:#?}"
    );
    // a second run installs nothing, makes no second user and no second system, and restarts nothing
    run(&server, flags, true, false);
    assert_eq!(ran(&server, UP), 1);
    assert_eq!(hub.state().users.len(), 1);
    assert_eq!(hub.systems().len(), 1);
    assert_eq!(hub.state().fingerprints.len(), 1, "the token the hub has is used again");
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), 1);
    // a new token in the hub (its "Add system" dialog makes one for a system that had none): the
    // file follows, and the agent, which reads it only when it starts, is restarted once
    hub.state().fingerprints[0]["token"] = serde_json::json!("FAKE-token-made-in-the-hub");
    run(&server, Answers { beszel: true, beszel_email: Some(EMAIL.to_string()), ..Answers::default() }, true, false);
    assert_eq!(read(&server, agent::TOKEN), "FAKE-token-made-in-the-hub");
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), 2);
    // the hub took the token from a machine whose agent saved its fingerprint: the same agent changes
    // nothing; another machine's (this server rebuilt elsewhere) has the old one forgotten, once
    hub.state().fingerprints[0]["fingerprint"] = serde_json::json!("FAKEfp0this0machine");
    server.host.create_dir_all(Path::new("/var/lib/moi-metrics-agent"), 0o700).unwrap();
    server.host.write(Path::new(agent::FINGERPRINT), b"FAKEfp0this0machine", 0o644).unwrap();
    let flags = Answers { beszel: true, beszel_email: Some(EMAIL.to_string()), ..Answers::default() };
    run(&server, flags.clone(), true, false);
    let patched =
        || hub.state().requests.iter().filter(|r| r.starts_with("PATCH /api/collections/fingerprints/")).count();
    assert_eq!(patched(), 0);
    let record = hub.state().fingerprints[0].clone();
    assert_eq!(record["fingerprint"], "FAKEfp0this0machine");
    hub.state().fingerprints[0]["fingerprint"] = serde_json::json!("FAKEfp0old0machine");
    server.host.changes().take();
    run(&server, flags.clone(), true, false);
    let forgotten = hub.state().fingerprints[0]["fingerprint"].clone();
    assert_eq!(forgotten, "");
    assert_eq!(patched(), 1);
    assert_eq!(hub.state().fingerprints[0]["token"], record["token"], "the token stays");
    let whats: Vec<String> = server.host.changes().take().iter().map(|c| c.what.clone()).collect();
    assert!(whats.contains(&"the fingerprint of system myserver".to_string()), "{whats:#?}");
    // the token is never in moi's history, which copies /etc in plain text
    assert_eq!(moi(&server, &["snapshot", "--quiet"]).0, 0);
    assert!(server.host.exists(Path::new("/var/lib/moi/state/snapshot/files/etc/moi/moi.toml")));
    assert!(!server.host.exists(Path::new("/var/lib/moi/state/snapshot/files/etc/moi/beszel-agent-token")));
    let standing = look(&server);
    assert_eq!(standing.set[0], format!("Beszel's hub in the container beszel, signed in as {EMAIL}"));
    assert!(standing.missing.is_empty(), "{standing:?}");
}

#[test]
fn a_new_hub_without_an_address_for_its_user_is_left_open_and_the_flag_names_it() {
    let (server, hub) = without_hub("beszel-no-email");
    let (_, open) = run(&server, Answers { beszel: true, ..Answers::default() }, true, false);
    assert_eq!(
        open,
        [
            "Beszel's hub has no user yet, so anybody at home who opens its page could make one: `moi init beszel` at a terminal asks for your email address (or `--beszel-email`)"
        ]
    );
    assert!(hub.state().users.is_empty());
    assert!(!server.host.exists(Path::new(agent::UNIT)));
}

#[test]
fn a_hub_that_runs_is_used_where_it_is_and_what_its_owner_added_is_never_touched() {
    let mut build = server::named("shared");
    build.container(
        server::container("metrics-hub", "henrygd/beszel:0.20.0")
            .publishes(8090)
            .bind("/srv/beszel/data", "/beszel_data")
            .bind("/srv/beszel/sockets", "/beszel_socket")
            .on("web"),
    );
    let server = build.open("beszel-existing");
    common::write_config(&server.fixture, BASE, Some("[secrets]\n"));
    machine(&server);
    let hub = FakeHub::with_user(EMAIL, "FAKE-owner-pw");
    hub.serve(&server.fixture, HUB);
    hub.add_system("nas", "192.0.2.7", "up");
    hub.add_system("old-agent", "/beszel_socket/beszel.sock", "paused");
    answers(&server, &["y", "", EMAIL, "FAKE-owner-pw", ""]);
    let (out, open) = run(&server, Answers::default(), false, false);
    // it fits (the shared folder, and its port on the server): never asked whether moi's own replaces it
    assert_eq!(replace_question(&server), Vec::<String>::new());
    assert_eq!(cestmoi::fit::look(&server.host, &config(&server), &db(&server)), Vec::new());
    let asked = server.fixture.asked();
    let first = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        first.contains("Now: Beszel's hub runs here, in the container metrics-hub; this server is not in it."),
        "{first}"
    );
    assert!(first.contains("moi uses that hub where it is"), "{first}");
    // the way to a forgotten password is asked about before the login (Enter: no), and is never a
    // command for the owner to type
    assert!(asked[1].starts_with("\nIf you do not have your login to Beszel's hub at hand\n"), "{asked:?}");
    assert!(!flat(&out).contains("docker exec") && !asked.iter().any(|q| q.contains("docker exec")), "{out}");
    assert!(asked[2].starts_with("\nYour login to Beszel's hub\n"), "{asked:?}");
    assert!(asked[2].contains("has users already"), "{asked:?}");
    assert_eq!(server.fixture.asked_secret().len(), 1);
    // nothing installed, no first user made, nothing of the owner's written
    assert!(!server.fixture.commands_run().iter().any(|c| c.starts_with("docker compose")), "{out}");
    assert!(!server.host.exists(Path::new(install::DIR)));
    assert_eq!(hub.asked("POST /api/beszel/create-user"), 0);
    assert!(!server.host.exists(Path::new("/srv/beszel/data/config.yml")));
    let config = config(&server);
    assert_eq!(config.beszel.container.as_deref(), Some("metrics-hub"));
    assert_eq!(config.beszel.password.unwrap().expose(), "FAKE-owner-pw");
    // moi's socket is in a directory of its own inside the owner's folder
    assert!(read(&server, agent::UNIT).contains("Environment=LISTEN=/srv/beszel/sockets/moi/moi-server.sock\n"));
    assert_eq!(
        hub.systems(),
        [
            ("nas".to_string(), "192.0.2.7".to_string(), "up".to_string()),
            ("old-agent".to_string(), "/beszel_socket/beszel.sock".to_string(), "paused".to_string()),
            ("myserver".to_string(), SERVER_SOCKET.to_string(), "pending".to_string()),
        ]
    );
    assert!(open.is_empty(), "{open:?}");
    // a login that does not work is not kept
    let wrong = build.open("beszel-existing-wrong");
    common::write_config(&wrong.fixture, BASE, Some("[secrets]\n"));
    machine(&wrong);
    hub.serve(&wrong.fixture, HUB);
    answers(&wrong, &["y", "", EMAIL, "FAKE-wrong-pw"]);
    let (out, open) = run(&wrong, Answers::default(), false, false);
    assert!(flat(&out).contains("That login does not work"), "{out}");
    assert_eq!(open, ["no login to Beszel's hub, so moi cannot add this server to it: `moi init beszel` asks again"]);
    assert!(!read(&wrong, "/etc/moi/secrets.toml").contains("FAKE-wrong-pw"));
}

// ------------------------------------------------------------- a hub of the owner's that does not fit

/// A hub of the owner's as it stood on a real server: the shared folder, and no port published, so
/// the agent dialed its container's address and was rewritten and restarted after every boot.
fn owners_hub_without_a_port() -> server::Container {
    server::container("metrics-hub", "henrygd/beszel:0.21.2")
        .exposes(8090)
        .bind("/srv/beszel/data", "/beszel_data")
        .bind("/srv/beszel/sockets", "/beszel_socket")
        .compose("metrics", "hub")
        .on("web")
}

/// Beszel on, with that hub and the owner's login to it. `UP` brings moi's own beside it.
fn on_with_a_hub_that_does_not_fit(test: &str) -> (Server, FakeHub, FakeHub) {
    let mut build = server::named("shared");
    build.container(owners_hub_without_a_port());
    let server = build.open(test);
    let text = format!(
        "{BASE}\n[beszel]\nenabled = true\ncontainer = \"metrics-hub\"\nemail = \"{EMAIL}\"\npassword = \"secret:beszel_password\"\n"
    );
    common::write_config(&server.fixture, &text, Some("[secrets]\nbeszel_password = \"FAKE-owner-pw\"\n"));
    machine(&server);
    let theirs = FakeHub::with_user(EMAIL, "FAKE-owner-pw");
    theirs.serve(&server.fixture, HUB_INSIDE);
    theirs.add_system("nas", "192.0.2.7", "up");
    let ours = FakeHub::fresh();
    ours.serve(&server.fixture, HUB);
    let mut after = server::named("shared");
    after.container(owners_hub_without_a_port());
    after.container(made_container());
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    (server, theirs, ours)
}

fn replace_question(server: &Server) -> Vec<String> {
    server.fixture.asked().iter().filter(|q| q.contains("Replace it with moi's own?")).map(|q| flat(q)).collect()
}

/// One question, with what does not fit and what it costs, what a yes does and what cannot be
/// moved. A yes installs moi's own hub, makes this server's system and the agent again in it, and
/// stops and removes the old container; its data is not touched.
#[test]
fn a_hub_of_the_owners_that_does_not_fit_is_asked_about_once_and_a_yes_puts_mois_own_in_its_place() {
    let (server, theirs, ours) = on_with_a_hub_that_does_not_fit("beszel-replace-yes");
    answers(&server, &["y", ""]);
    let (out, open) = run(&server, Answers::default(), false, false);
    let asked = replace_question(&server);
    assert_eq!(asked.len(), 1, "{:?}", server.fixture.asked());
    let q = &asked[0];
    assert!(q.contains("Beszel's hub in the container metrics-hub, which is yours"), "{q}");
    assert!(q.contains("it publishes no port on this server, so the agent here can dial it only at its container's address, which Docker gives anew at every start: the agent is rewritten and restarted after every boot."), "{q}");
    assert!(q.contains("moi stops and removes the container metrics-hub, then installs its own hub henrygd/beszel:0.21.2 in /opt/services/beszel"), "{q}");
    assert!(q.contains("makes what is moi's again in it (this server's system, and the agent on this server). The names, the cards, the monitors and the checks that lead to metrics-hub lead to moi's own afterwards."), "{q}");
    assert!(q.contains("Its data stays where it is, as data nobody uses, which the daily cleanup looks at."), "{q}");
    assert!(q.contains("Not moved: what the old hub recorded"), "{q}");
    assert!(q.contains("the agent answers on its socket in the shared folder only, and no longer dials the hub. moi does not ask again"), "{q}");
    assert!(q.contains("`moi init beszel --no-beszel` takes moi's own away again; the container metrics-hub does not come back by itself"), "{q}");
    assert!(open.is_empty(), "{open:?}\n{out}");
    // moi's own, with the owner's address as its first user, this server in it, and the agent dialing its port
    assert_eq!(config(&server).beszel.container.as_deref(), Some("beszel"));
    assert_eq!(config(&server).beszel.email.as_deref(), Some(EMAIL));
    assert!(read(&server, "/opt/services/beszel/compose.yaml").contains("127.0.0.1:8090:8090"));
    assert_eq!(ours.systems().len(), 1);
    assert!(read(&server, agent::UNIT).contains("Environment=HUB_URL=http://127.0.0.1:8090\n"));
    assert!(read(&server, agent::UNIT).contains("LISTEN=/opt/services/beszel/beszel_socket/moi/moi-server.sock"));
    // the old container stopped and removed, its volumes not; nothing of the old hub's was changed
    let requests = server.fixture.docker_requests();
    assert!(requests.iter().any(|r| r.starts_with("POST /containers/metrics-hub/stop")), "{requests:?}");
    assert!(requests.iter().any(|r| r == "DELETE /containers/metrics-hub?force=true"), "{requests:?}");
    assert_eq!(theirs.systems().len(), 1, "the owner's own system is still the only one in the old hub");
    let changes = server.host.changes().take();
    let gone = changes.iter().find(|c| c.what == "the container metrics-hub").expect("said");
    assert_eq!(
        gone.after.as_deref(),
        Some("stopped and removed. Its data stays where it is, as data nobody uses, which the daily cleanup looks at.")
    );
    assert!(gone.undo.as_deref().unwrap_or_default().starts_with("`moi undo "), "{gone:?}");
}

/// A name of moi's that leads to a container: at home or public.
fn name_of(name: &str, public: bool, container: &str) -> cestmoi::routes::Entry {
    cestmoi::routes::Entry {
        name: name.into(),
        public,
        container: container.into(),
        to: cestmoi::proxy::To::Container { name: container.into(), port: 8090 },
        app: "Beszel".into(),
        who: if public { cestmoi::routes::Who::Me } else { cestmoi::routes::Who::Anyone },
        health: "/api/health".into(),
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

/// The services check, as the daemon runs it.
fn services_check(server: &Server) -> cestmoi::checks::CheckResult {
    let config = Arc::new(config(server));
    let check = cestmoi::checks::enabled(&config).into_iter().find(|c| c.name() == "services").expect("on");
    cestmoi::checks::run(&server.host, &config, &db(server), &check, cestmoi::checks::Mode::Dry).unwrap()
}

/// Seen on a real server: the owner's hub was the container `beszel`, in a Compose project with
/// its own agent, with a public name, a name at home and a probe of the services check. After the
/// yes moi's own was made while the old one still had the name, so it became `moi-beszel`; the
/// public name and the probe went on naming a container that was gone ("beszel (no IP)", by
/// email), the name at home changed, and the old agent went on running. The old one goes first
/// now, with what belongs to it, and moi's own takes its name: nothing that names it changes.
#[test]
fn mois_own_hub_takes_the_name_of_the_one_it_replaces_and_everything_that_names_it_stays_right() {
    let project = "/opt/services/monitoring/beszel";
    let theirs = || {
        server::container("beszel", "henrygd/beszel:0.21.2")
            .exposes(8090)
            .bind("/opt/services/monitoring/beszel/data", "/beszel_data")
            .bind("/opt/services/monitoring/beszel/sockets", "/beszel_socket")
            .compose("beszel", "beszel")
            .label("com.docker.compose.project.working_dir", project)
            .on("web")
    };
    let agent_of_theirs = || {
        server::container("beszel-agent", "henrygd/beszel-agent:0.21.2")
            .compose("beszel", "beszel-agent")
            .label("com.docker.compose.project.working_dir", project)
            .on("web")
    };
    let mut build = server::named("shared");
    build.container(theirs());
    build.container(agent_of_theirs());
    build.file(&format!("{project}/compose.yaml"), "services:\n  beszel:\n    image: henrygd/beszel\n");
    let server = build.open("beszel-replace-same-name");
    let text = format!(
        "{BASE}\n[beszel]\nenabled = true\ncontainer = \"beszel\"\nemail = \"{EMAIL}\"\npassword = \"secret:beszel_password\"\n\n[boot]\ncompose_up = [\"{project}\", \"/opt/services/wiki\"]\n\n[checks.services]\nenabled = true\nnetwork = \"web\"\nhttp = [\n  {{ name = \"beszel\", target = \"beszel\", path = \"8090/api/health\" }},\n  {{ name = \"agent\", target = \"beszel-agent\", path = \"45876/\" }},\n]\n"
    );
    common::write_config(&server.fixture, &text, Some("[secrets]\nbeszel_password = \"FAKE-owner-pw\"\n"));
    machine(&server);
    let old = FakeHub::with_user(EMAIL, "FAKE-owner-pw");
    old.serve(&server.fixture, HUB_INSIDE);
    let ours = FakeHub::fresh();
    ours.serve(&server.fixture, HUB);
    let mut book = cestmoi::routes::Book::load(&db(&server));
    book.put(name_of("beszel.home", false, "beszel"));
    book.put(name_of("metrics.example.com", true, "beszel"));
    book.save(&db(&server));
    // between the old container and moi's own there is none: the services check runs right then
    let between = server::named("shared");
    let mut after = server::named("shared");
    after.container(made_container());
    let seen: Arc<std::sync::Mutex<Option<String>>> = Arc::default();
    let (fixture, host, said) = (server.fixture.clone(), server.host.clone(), seen.clone());
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(
        UP,
        Arc::new(move || {
            between.engine(&fixture);
            let mid = Server { host: host.clone(), fixture: fixture.clone() };
            *said.lock().unwrap() = Some(services_check(&mid).message);
            after.engine(&fixture);
        }),
    );
    answers(&server, &["y", ""]);
    let (out, open) = run(&server, Answers::default(), false, false);
    assert!(open.is_empty(), "{open:?}\n{out}");
    // the question names what goes with the hub
    let asked = replace_question(&server);
    assert_eq!(asked.len(), 1, "{:?}", server.fixture.asked());
    assert!(
        asked[0].contains(&format!(
            "moi stops and removes the container beszel and, with it, beszel-agent (the rest of its Compose project in {project}), then installs its own hub"
        )),
        "{}",
        asked[0]
    );
    // the old hub and its agent went before moi's own was made, which has the name
    let requests = server.fixture.docker_requests();
    let at = |what: &str| requests.iter().position(|r| r == what).unwrap_or_else(|| panic!("{what}: {requests:?}"));
    assert!(at("DELETE /containers/beszel?force=true") < at("DELETE /containers/beszel-agent?force=true"));
    assert_eq!(ran(&server, UP), 1);
    assert!(read(&server, "/opt/services/beszel/compose.yaml").contains("container_name: beszel\n"));
    assert_eq!(config(&server).beszel.container.as_deref(), Some("beszel"));
    assert_eq!(ours.systems().len(), 1);
    // while there was no hub, the services check said nothing of it: no "down", no email
    let mid = seen.lock().unwrap().clone().expect("the check ran while the hub was away");
    assert!(!mid.contains("beszel"), "{mid}");
    // the names lead where they led, under the names they had
    let book = cestmoi::routes::Book::load(&db(&server));
    let leads = |name: &str| book.entry(name).map(|e| (e.container.clone(), e.to.clone()));
    let to = cestmoi::proxy::To::Container { name: "beszel".into(), port: 8090 };
    assert_eq!(leads("beszel.home"), Some(("beszel".into(), to.clone())));
    assert_eq!(leads("metrics.example.com"), Some(("beszel".into(), to)));
    assert!(book.labels.is_empty(), "{:?}", book.labels);
    // the probe of the hub asks the same name; the one of the agent moi removed is gone
    let toml = read(&server, "/etc/moi/moi.toml");
    assert!(toml.contains("{ name = \"beszel\", target = \"beszel\", path = \"8090/api/health\" },"), "{toml}");
    assert!(!toml.contains("beszel-agent"), "{toml}");
    let after_it = services_check(&server);
    assert!(!after_it.message.contains("beszel"), "{}", after_it.message);
    // nothing of the old project is left for a boot to bring up
    assert_eq!(config(&server).boot.compose_up, ["/opt/services/wiki"]);
    let changes = server.host.changes().take();
    let what: Vec<&str> = changes.iter().map(|c| c.what.as_str()).collect();
    for said in
        ["the container beszel", "the container beszel-agent", &format!("what moi brings up at boot: {project}")]
    {
        assert!(what.contains(&said), "{said}: {what:?}");
    }
    let agent = changes.iter().find(|c| c.what == "the container beszel-agent").unwrap();
    assert_eq!(agent.why, "it belongs to Beszel's hub in the container beszel, which moi's own replaces");
    assert!(agent.undo.as_deref().unwrap_or_default().starts_with("`moi undo "), "{agent:?}");
    // nothing is asked again, and nothing more changes
    let (_, open) = run(&server, Answers::default(), false, false);
    assert_eq!(replace_question(&server).len(), 1);
    assert!(open.is_empty(), "{open:?}");
}

/// Where the old container has another name than moi's own takes, what named it is led to moi's
/// own: the name at home stays the name it was, a public name keeps everything but its route, and
/// the probes of the services check ask the new container.
#[test]
fn what_named_the_old_hub_names_mois_own_where_the_names_differ() {
    let (server, _, ours) = on_with_a_hub_that_does_not_fit("beszel-replace-follow");
    let text = read(&server, "/etc/moi/moi.toml");
    let with = format!(
        "{text}\n[checks.services]\nenabled = true\nnetwork = \"web\"\nhttp = [\n  {{ name = \"metrics\", target = \"metrics-hub\", path = \"8090/api/health\" }},\n]\n"
    );
    server.host.write(Path::new("/etc/moi/moi.toml"), with.as_bytes(), 0o644).unwrap();
    let mut book = cestmoi::routes::Book::load(&db(&server));
    book.put(name_of("metrics-hub.home", false, "metrics-hub"));
    book.put(name_of("metrics.example.com", true, "metrics-hub"));
    book.no_card.push("metrics-hub".into());
    book.save(&db(&server));
    // the engine after `up`: moi's own, and the old one gone
    let mut after = server::named("shared");
    after.container(made_container());
    let fixture = server.fixture.clone();
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    answers(&server, &["y", ""]);
    let (out, open) = run(&server, Answers::default(), false, false);
    assert!(open.is_empty(), "{open:?}\n{out}");
    assert_eq!(config(&server).beszel.container.as_deref(), Some("beszel"));
    assert_eq!(ours.systems().len(), 1);
    let book = cestmoi::routes::Book::load(&db(&server));
    let to = cestmoi::proxy::To::Container { name: "beszel".into(), port: 8090 };
    for name in ["metrics-hub.home", "metrics.example.com"] {
        let entry = book.entry(name).unwrap_or_else(|| panic!("{name}: {:?}", book.names));
        assert_eq!((entry.container.as_str(), &entry.to), ("beszel", &to), "{name}");
    }
    assert_eq!(book.labels.get("beszel").map(String::as_str), Some("metrics-hub"), "the name at home stays");
    assert_eq!(book.no_card, ["beszel"]);
    let toml = read(&server, "/etc/moi/moi.toml");
    assert!(toml.contains("{ name = \"metrics\", target = \"beszel\", path = \"8090/api/health\" },"), "{toml}");
    let changes = server.host.changes().take();
    let probe = changes.iter().find(|c| c.what == "checks.services in /etc/moi/moi.toml").expect("said");
    assert_eq!(probe.before.as_deref(), Some("the probe metrics asked the container metrics-hub"));
    assert_eq!(probe.after.as_deref(), Some("asks the container beszel"));
    assert_eq!(probe.why, "moi's own in the container beszel replaced the container metrics-hub");
}

/// A no is remembered and never asked again, by `moi init` or by `moi doctor --fix`; moi works with
/// what the hub has: the agent on its socket, and no address written into its unit.
#[test]
fn a_no_to_replacing_the_hub_is_remembered_and_the_agent_no_longer_dials_it() {
    let (server, theirs, _) = on_with_a_hub_that_does_not_fit("beszel-replace-no");
    // before the answer: as it was, dialed at the address its container has
    beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(read(&server, agent::UNIT).contains(&format!("Environment=HUB_URL=http://{HUB_INSIDE}\n")));
    answers(&server, &["n"]);
    run(&server, Answers::default(), false, false);
    assert_eq!(replace_question(&server).len(), 1);
    assert_eq!(config(&server).beszel.container.as_deref(), Some("metrics-hub"));
    assert_eq!(ran(&server, UP), 0);
    assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(kept.standing.problem(), None, "{kept:?}");
    let unit = read(&server, agent::UNIT);
    assert!(!unit.contains("HUB_URL") && !unit.contains("TOKEN_FILE"), "{unit}");
    assert!(unit.contains("Environment=LISTEN=/srv/beszel/sockets/moi/moi-server.sock\n"), "{unit}");
    assert_eq!(theirs.systems().len(), 2);
    // a boot later the hub's container has another address: nothing of the agent's changes
    server.host.changes().take();
    let restarts = ran(&server, "systemctl restart moi-metrics-agent.service");
    beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), restarts);
    assert_eq!(server.host.changes().take().len(), 0);
    // never asked again
    answers(&server, &["y", "y", "y"]);
    run(&server, Answers::default(), false, false);
    let (_, out) = moi(&server, &["doctor", "--fix"]);
    assert_eq!(replace_question(&server).len(), 1, "{out}\n{:?}", server.fixture.asked());
    assert_eq!(config(&server).beszel.container.as_deref(), Some("metrics-hub"));
    // the flag is the way back: moi's own, and the old container stays without a question at a terminal
    let (out, _) = run(&server, Answers { beszel_own_hub: true, ..Answers::default() }, true, false);
    assert_eq!(config(&server).beszel.container.as_deref(), Some("beszel"), "{out}");
    assert!(flat(&out).contains("The container metrics-hub stays as it is, beside moi's own"), "{out}");
    assert!(!server.fixture.docker_requests().iter().any(|r| r.starts_with("DELETE ")));
}

/// Nobody at a terminal, or `--yes`: nothing is replaced and nothing removed, and the question
/// waits, named with its command, in what init leaves open and on moi's screen.
#[test]
fn without_a_terminal_a_hub_that_does_not_fit_is_left_as_it_is_and_the_question_waits() {
    let (server, theirs, _) = on_with_a_hub_that_does_not_fit("beszel-replace-nobody");
    for yes in [false, true] {
        let (_, open) = run(&server, Answers::default(), yes, false);
        assert_eq!(server.fixture.asked(), Vec::<String>::new());
        assert_eq!(ran(&server, UP), 0);
        assert_eq!(config(&server).beszel.container.as_deref(), Some("metrics-hub"));
        assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
        let line = open.iter().find(|line| line.contains("does not fit moi")).unwrap_or_else(|| panic!("{open:?}"));
        assert_eq!(
            line,
            "Beszel's hub in the container metrics-hub is yours and does not fit moi (it publishes no port on this server): whether moi's own replaces it is asked by `moi init beszel` at a terminal (or `--beszel-own-hub`)"
        );
    }
    assert_eq!(theirs.systems().len(), 2);
    // init stored it for moi's screen, and the daemon's look finds the same
    assert_eq!(cestmoi::fit::waiting(&db(&server)).len(), 1);
    let waiting = cestmoi::fit::look(&server.host, &config(&server), &db(&server));
    assert_eq!(waiting.len(), 1, "{waiting:?}");
    assert_eq!(waiting[0].1, "moi init beszel");
    assert!(waiting[0].0.starts_with("Beszel's hub in the container metrics-hub is yours and does not fit moi"));
}

/// A hub with neither the folder nor a port, while Beszel is off: `--yes` installs nothing and
/// removes nothing; at a terminal a yes to the one question removes the container that has
/// `beszel`, and installs moi's own under the name it leaves free.
#[test]
fn a_hub_without_a_socket_folder_is_not_edited_and_a_yes_replaces_it() {
    let theirs = || {
        server::container("beszel", "henrygd/beszel:latest")
            .exposes(8090)
            .bind("/srv/beszel/data", "/beszel_data")
            .on("web")
    };
    let mut build = server::named("shared");
    build.container(theirs());
    let server = build.open("beszel-no-folder");
    common::write_config(&server.fixture, BASE, Some("[secrets]\n"));
    machine(&server);
    let (_, open) = run(&server, Answers { beszel: true, ..Answers::default() }, true, false);
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(
        open[0].contains("it shares no folder with this server") && open[0].contains("--beszel-own-hub"),
        "{open:?}"
    );
    assert!(!server.host.exists(Path::new(install::DIR)));
    assert!(!config(&server).beszel.enabled);
    assert!(
        server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")),
        "{:?}",
        server.fixture.docker_requests()
    );
    let hub = FakeHub::fresh();
    hub.serve(&server.fixture, HUB);
    let mut after = server::named("shared");
    after.container(made_container());
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    answers(&server, &["y", "y", EMAIL, ""]);
    let (out, _) = run(&server, Answers::default(), false, false);
    let asked = replace_question(&server);
    assert_eq!(asked.len(), 1, "{:?}", server.fixture.asked());
    assert!(asked[0].contains("it shares no folder with this server (a volume at /beszel_socket, as in Beszel's own example), so it cannot reach an agent that has no port, and moi cannot put this server into it; it publishes no port on this server"), "{}", asked[0]);
    assert!(read(&server, "/opt/services/beszel/compose.yaml").contains("container_name: beszel\n"), "{out}");
    assert_eq!(config(&server).beszel.container.as_deref(), Some("beszel"));
    assert_eq!(hub.systems().len(), 1);
    let requests = server.fixture.docker_requests();
    assert!(requests.iter().any(|r| r == "DELETE /containers/beszel?force=true"), "{requests:?}");
    assert_eq!(ran(&server, UP), 1, "after the old container went");
}

#[test]
fn a_config_yml_in_the_hubs_data_keeps_moi_from_adding_a_system() {
    let (server, hub) = set_up("beszel-config-yml", &|_| {});
    server.host.create_dir_all(Path::new("/opt/services/beszel/beszel_data"), 0o755).unwrap();
    server
        .host
        .write(Path::new("/opt/services/beszel/beszel_data/config.yml"), b"systems:\n  - name: nas\n", 0o644)
        .unwrap();
    let (out, open) = run(&server, Answers::default(), true, false);
    assert!(hub.systems().is_empty(), "{:?}", hub.systems());
    let said = "/opt/services/beszel/beszel_data/config.yml makes Beszel delete every system it does not list, with its history, at each start: moi adds no system until you removed it, then `moi init beszel`";
    assert!(flat(&out).contains(said), "{out}");
    assert_eq!(open, [said]);
    // the file is the owner's: moi neither writes nor removes it
    assert_eq!(read(&server, "/opt/services/beszel/beszel_data/config.yml"), "systems:\n  - name: nas\n");
    // the same where the hub keeps its data in a named volume
    let mut build = server::named("shared");
    build.container(
        server::container("beszel", "henrygd/beszel:0.21.2")
            .exposes(8090)
            .volume("beszel_data", "/beszel_data")
            .bind("/srv/beszel/sockets", "/beszel_socket")
            .on("web"),
    );
    let in_volume = build.open("beszel-config-yml-volume");
    let found =
        install::named(&cestmoi::docker::Docker::new(Arc::clone(&in_volume.host)), "beszel", Some("web")).unwrap();
    assert_eq!(found.data.as_deref(), Some(Path::new("/var/lib/docker/volumes/beszel_data/_data")));
    in_volume.host.create_dir_all(Path::new("/var/lib/docker/volumes/beszel_data/_data"), 0o755).unwrap();
    in_volume
        .host
        .write(Path::new("/var/lib/docker/volumes/beszel_data/_data/config.yml"), b"systems: []\n", 0o644)
        .unwrap();
    assert!(beszel::lists_systems(in_volume.host.as_ref(), &found).is_some());
    // removed, the next look adds the system
    server.host.remove_file(Path::new("/opt/services/beszel/beszel_data/config.yml")).unwrap();
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(kept.standing.waiting.is_empty(), "{kept:?}");
    assert_eq!(hub.systems().len(), 1);
}

#[test]
fn a_hub_that_refuses_the_login_is_said_and_the_new_one_is_asked_for() {
    let (server, hub) = set_up("beszel-refused", &|_| {});
    hub.state().users[0].1 = "FAKE-new-pw".to_string();
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(kept.standing.problem(), None);
    assert_eq!(kept.standing.waiting.len(), 1);
    assert!(kept.standing.waiting[0].0.starts_with("Beszel's hub does not take moi's login"), "{kept:?}");
    assert_eq!(kept.standing.waiting[0].1, "moi init beszel");
    // without a terminal nothing is asked; at one, the new login is tried and kept
    let (_, open) = run(&server, Answers::default(), true, false);
    assert_eq!(
        open,
        [
            "Beszel's hub does not take the login moi has, so moi cannot keep this server in it: `moi init beszel` at a terminal asks for the new one"
        ]
    );
    answers(&server, &["", EMAIL, "FAKE-new-pw", ""]);
    run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    assert!(
        asked.iter().any(|q| q.contains("does not take the login moi has")),
        "the question says why it is asked: {asked:?}"
    );
    assert_eq!(config(&server).beszel.password.unwrap().expose(), "FAKE-new-pw");
    assert_eq!(hub.systems().len(), 1);
}

/// The owner's rule (QA pass 4): moi runs what it can. Without the login at hand, a yes makes the
/// superuser that sets a new one: the address, and the password typed hidden twice, go to the hub
/// through Docker, and the password is never shown, kept or recorded.
#[test]
fn without_the_login_at_hand_moi_makes_the_superuser_and_never_shows_its_password() {
    let (server, hub) = set_up("beszel-superuser", &|_| {});
    hub.state().users[0].1 = "FAKE-new-pw".to_string();
    let password = "FAKE-super-pw-4d1";
    let line = format!("/beszel superuser upsert {EMAIL} {password}");
    let canned = common::scratch_path("beszel-superuser-case")
        .join("docker/exec/beszel")
        .join(format!("{}.out", cestmoi::host::FixtureHost::command_key(&line)));
    std::fs::create_dir_all(canned.parent().unwrap()).unwrap();
    std::fs::write(&canned, "Successfully saved superuser\n").unwrap();
    // yes; the address; the password twice; then the owner's login with the new password
    answers(&server, &["y", EMAIL, password, password, EMAIL, "FAKE-new-pw", ""]);
    let (out, open) = run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    let question = flat(&asked.iter().find(|q| q.contains("Make a superuser")).cloned().unwrap_or_default());
    assert!(
        question.contains("Make a superuser of the hub's database now, to set a new password with?")
            && question.contains("typed hidden and twice")
            && question.contains("The password is never shown and never kept"),
        "{asked:?}"
    );
    // both passwords hidden, and the login's
    assert_eq!(server.fixture.asked_secret().len(), 3);
    assert!(
        server.fixture.docker_sent().iter().any(|(_, body)| String::from_utf8_lossy(body).contains(password)),
        "made through Docker's API"
    );
    assert!(flat(&out).contains(&format!("Done: {EMAIL} is a superuser of the hub's database.")), "{out}");
    assert!(flat(&out).contains("Open the hub's admin page and sign in as"), "{out}");
    assert!(open.is_empty(), "{open:?}");
    assert_eq!(config(&server).beszel.password.unwrap().expose(), "FAKE-new-pw");
    // the password is nowhere: not printed, not in the questions, not in moi log, not in a file of moi's
    let (_, log) = moi(&server, &["log"]);
    assert!(flat(&log).contains(&format!("a superuser {EMAIL} of the hub's database")), "{log}");
    for (what, text) in [("output", out.as_str()), ("moi log", log.as_str()), ("the questions", &asked.join("\n"))] {
        assert!(!text.contains(password), "{what} shows the password: {text}");
    }
    for file in ["/etc/moi/moi.toml", "/etc/moi/secrets.toml"] {
        assert!(!read(&server, file).contains(password), "{file}");
    }
}

// ------------------------------------------------------------------------------------- the devbox

/// Sweep 5 of QA pass 5: a devbox moi first finds asleep, with no record of a look that saw it awake,
/// has no "since": moi says when it found it asleep, and that before is not known (`tests/records.rs`
/// names this case).
#[test]
fn a_devbox_found_asleep_with_no_record_has_no_since() {
    let (server, _hub) = set_up("beszel-devbox-found-asleep", &|_| {});
    let vm = Arc::new(std::sync::Mutex::new("stopped idle"));
    devbox(&server, Some(fake::KEY), &vm);
    // the first look gives the devbox its system in the hub; the next finds it asleep
    beszel::keep(&server.host, &config(&server), &db(&server));
    let asleep = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(asleep.standing.asleep, "{asleep:?}");
    assert_eq!(asleep.standing.since, None, "{asleep:?}");
    assert!(
        asleep.done.iter().any(|line| line.starts_with("the devbox sleeps (found asleep at ")
            && line.contains(", when before is not known)")),
        "{asleep:?}"
    );
    assert!(!asleep.done.iter().any(|line| line.contains("(since ")), "{asleep:?}");
    // after a look that saw it awake, the next that finds it asleep knows since when
    *vm.lock().unwrap() = "running idle";
    beszel::keep(&server.host, &config(&server), &db(&server));
    *vm.lock().unwrap() = "stopped idle";
    let again = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(again.standing.since.is_some(), "{again:?}");
}

#[test]
fn the_devbox_gets_a_relay_and_a_system_and_is_paused_while_it_sleeps() {
    let (server, hub) = set_up("beszel-devbox", &|_| {});
    let vm = Arc::new(std::sync::Mutex::new("running idle"));
    devbox(&server, Some(fake::KEY), &vm);
    let look = || beszel::keep(&server.host, &config(&server), &db(&server));
    let kept = look();
    assert_eq!(kept.standing.problem(), None, "{kept:?}");
    assert!(kept.standing.waiting.is_empty(), "{kept:?}");
    // the relay: a socket in the shared folder, systemd's own proxy to the agent's port in the VM
    let socket = read(&server, "/etc/systemd/system/moi-metrics-relay.socket");
    assert!(socket.contains("ListenStream=/opt/services/beszel/beszel_socket/moi/moi-devbox.sock\n"), "{socket}");
    let service = read(&server, "/etc/systemd/system/moi-metrics-relay.service");
    assert!(
        service.contains("ExecStart=/usr/lib/systemd/systemd-socket-proxyd --exit-idle-time=10min 10.0.0.10:45876\n"),
        "{service}"
    );
    assert!(!server.fixture.commands_run().iter().any(|c| c.contains("iptables") || c.contains("incus")));
    let devbox_status = || hub.systems().into_iter().find(|s| s.1 == DEVBOX_SOCKET).unwrap().2;
    assert_eq!(hub.systems().len(), 2);
    assert_eq!(hub.systems()[1].0, "devbox");
    assert_eq!(kept.standing.parts(), "hub, agent and relay");
    // awake and never paused by moi: nothing is set
    hub.set_status(DEVBOX_SOCKET, "up");
    look();
    assert_eq!(devbox_status(), "up");
    // asleep is not down: paused, and not a problem
    *vm.lock().unwrap() = "stopped idle";
    let asleep = look();
    assert_eq!(devbox_status(), "paused");
    assert_eq!(asleep.standing.problem(), None);
    assert!(asleep.standing.asleep);
    assert_eq!(asleep.standing.parts(), "hub, agent and relay; devbox: asleep, paused in Beszel");
    // said in the journal at info, with since when
    assert!(
        asleep
            .done
            .iter()
            .any(|line| line.starts_with("the devbox sleeps (since ")
                && line.ends_with("): its system paused in the hub")),
        "{asleep:?}"
    );
    // what the daemon's look did is recorded as a change, there for `moi log`
    let changes = server.host.changes().take();
    let paused = changes.last().expect("recorded");
    assert_eq!(
        (paused.what.as_str(), paused.after.as_deref()),
        ("system devbox", Some("paused: the hub does not ask it"))
    );
    assert!(paused.why.starts_with("the devbox sleeps (since "), "{paused:?}");
    let again = look();
    assert!(server.host.changes().take().is_empty());
    assert!(again.done.is_empty(), "said once: {again:?}");
    // asleep is devbox's own word, whatever the gateway calls it: stopped with its memory saved and
    // the gateway still saying it runs, as seen on a real server
    *vm.lock().unwrap() = "stopped running";
    look();
    assert_eq!(devbox_status(), "paused");
    // neither asleep nor awake: nothing changes, and what was said is said once
    *vm.lock().unwrap() = "Frozen idle";
    let frozen = look();
    assert_eq!(devbox_status(), "paused");
    assert_eq!(
        frozen.done,
        [
            "the devbox's system is neither paused nor resumed: Incus says the VM devbox is frozen; the gateway says vm Frozen, phase idle"
        ]
    );
    assert!(look().done.is_empty());
    // awake: `pending`, which is how the hub dials again
    *vm.lock().unwrap() = "running idle";
    look();
    let changes = server.host.changes().take();
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(changes[0].before.as_deref(), Some("paused while the devbox slept"));
    assert_eq!(changes[0].after.as_deref(), Some("pending: the hub asks it again from its next round"));
    assert_eq!(devbox_status(), "pending");
    // only what moi paused is resumed: a system its owner paused stays paused, and is said while the
    // devbox is awake
    hub.set_status(DEVBOX_SOCKET, "paused");
    let theirs = look();
    assert_eq!(devbox_status(), "paused");
    assert!(!theirs.standing.asleep);
    assert!(
        theirs
            .standing
            .problem()
            .unwrap()
            .starts_with("the devbox's system: paused in Beszel while the devbox is awake"),
        "{theirs:?}"
    );
    // the server's own system is never paused
    assert_eq!(hub.systems()[0].2, "pending");
}

#[test]
fn a_devbox_without_the_agent_or_with_an_old_key_waits_for_devbox_up() {
    let (server, hub) = set_up("beszel-devbox-key", &|_| {});
    let vm = Arc::new(std::sync::Mutex::new("running idle"));
    devbox(&server, None, &vm);
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(
        kept.standing.waiting,
        [("the devbox has no metrics agent yet: it gets one with".to_string(), "moi devbox up".to_string())]
    );
    // the relay is there for it; the system comes with the agent
    assert!(server.host.exists(Path::new("/etc/systemd/system/moi-metrics-relay.socket")));
    assert_eq!(hub.systems().len(), 1);
    assert!(!server.fixture.commands_run().iter().any(|c| c.contains("incus")), "the VM is never changed from here");
    // `moi status` says it, from what the look stored
    let (_, status) = moi(&server, &["status"]);
    assert!(
        status.contains("metrics: the devbox has no metrics agent yet: it gets one with `moi devbox up`"),
        "{status}"
    );
    // an agent that lets in another key than the hub's
    devbox(&server, Some(fake::OTHER_KEY), &vm);
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(kept.standing.waiting[0].1, "moi devbox up");
    assert!(kept.standing.waiting[0].0.contains("an old key of the hub"), "{kept:?}");
    assert_eq!(hub.systems().len(), 1);
    // the key `moi devbox up` passes on is the hub's
    assert_eq!(beszel::hub_key(&server.host, &config(&server)).unwrap(), fake::KEY);
}

#[test]
fn the_devboxs_history_is_named_before_it_goes_and_relay_and_system_go_with_the_devbox() {
    let (server, hub) = set_up("beszel-devbox-down", &|_| {});
    let vm = Arc::new(std::sync::Mutex::new("running idle"));
    devbox(&server, Some(fake::KEY), &vm);
    beszel::keep(&server.host, &config(&server), &db(&server));
    hub.add_system("nas", "192.0.2.7", "up");
    let said = beszel::with_devbox(&server.host, &config(&server)).unwrap();
    assert!(said.contains("the system devbox in Beszel") && said.contains("its metrics history"), "{said}");
    server.host.changes().take();
    let done = beszel::without_devbox(&server.host, &config(&server), &db(&server)).unwrap();
    assert!(done.is_empty(), "{done:?}");
    let changes: Vec<String> = server.host.changes().take().into_iter().map(|c| c.what).collect();
    assert_eq!(changes, ["the relay moi-metrics-relay.socket", "system devbox"]);
    assert!(!server.host.exists(Path::new("/etc/systemd/system/moi-metrics-relay.socket")));
    assert!(!server.host.exists(Path::new("/etc/systemd/system/moi-metrics-relay.service")));
    let left: Vec<String> = hub.systems().into_iter().map(|s| s.0).collect();
    assert_eq!(left, ["myserver", "nas"]);
    assert_eq!(beszel::with_devbox(&server.host, &config(&server)), None);
    // a devbox that went without `moi devbox down`: the daemon's look takes both away
    devbox(&server, Some(fake::KEY), &vm);
    beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(hub.systems().len(), 3);
    server.host.remove_file(Path::new("/etc/devbox/devbox.toml")).unwrap();
    server.host.changes().take();
    beszel::keep(&server.host, &config(&server), &db(&server));
    let changes: Vec<String> = server.host.changes().take().into_iter().map(|c| c.what).collect();
    assert_eq!(changes, ["the relay moi-metrics-relay.socket", "system devbox"]);
    assert!(!server.host.exists(Path::new("/etc/systemd/system/moi-metrics-relay.socket")));
    assert_eq!(hub.systems().len(), 2);
}

// ------------------------------------------------------------------------------------------ traps

#[test]
fn a_hub_that_lost_its_key_gives_the_new_one_to_the_servers_agent_and_the_devbox_waits() {
    let (server, hub) = set_up("beszel-new-key", &|_| {});
    let vm = Arc::new(std::sync::Mutex::new("running idle"));
    devbox(&server, Some(fake::KEY), &vm);
    let first = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(!first.new_key);
    assert_eq!(agent::key(server.host.as_ref()).as_deref(), Some(fake::KEY));
    // the hub came back from a backup without its key file and made a new key
    hub.state().key = fake::OTHER_KEY.to_string();
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(kept.new_key);
    assert_eq!(agent::key(server.host.as_ref()).as_deref(), Some(fake::OTHER_KEY));
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), 2);
    assert_eq!(kept.standing.waiting.len(), 1);
    assert!(kept.standing.waiting[0].0.contains("an old key of the hub"), "{kept:?}");
    assert_eq!(kept.standing.waiting[0].1, "moi devbox up");
    assert!(!beszel::keep(&server.host, &config(&server), &db(&server)).new_key);
}

#[test]
fn what_does_not_work_is_one_line_named_by_its_part_and_the_check_says_it_too() {
    let (server, hub) = set_up("beszel-broken", &|_| {});
    beszel::keep(&server.host, &config(&server), &db(&server));
    // the agent stopped
    server.fixture.add_command_failing("systemctl is-active --quiet moi-metrics-agent.service", 3, "");
    server.fixture.add_command_failing("systemctl restart moi-metrics-agent.service", 1, "Job failed");
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(kept.standing.problem().unwrap().starts_with("the agent: "), "{kept:?}");
    let (_, status) = moi(&server, &["status"]);
    assert!(status.contains("metrics: the agent: "), "{status}");
    let (code, check) = moi(&server, &["check", "services"]);
    assert_eq!(code, 1, "{check}");
    assert!(check.contains("moi-metrics-agent.service (not running) "), "{check}");
    // the hub does not answer
    hub.state().broken = true;
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(kept.standing.problem().unwrap().starts_with("the hub: "), "{kept:?}");
    let (_, check) = moi(&server, &["check", "services"]);
    assert!(check.contains("beszel (Beszel's hub does not answer) "), "{check}");
}

#[test]
fn a_shared_folder_only_root_may_pass_is_said_asked_about_and_let_through_after_a_yes() {
    // seen on a real server: the folder the hub shares was `drwx------ root root`, so the agent could
    // not make its socket inside moi's own folder, and the hub had no reading all day
    let (server, hub) = set_up("beszel-root-only", &|_| {});
    let shared = Path::new("/opt/services/beszel/beszel_socket");
    server.host.create_dir_all(shared.parent().unwrap(), 0o755).unwrap();
    server.host.create_dir_all(shared, 0o700).unwrap();
    server.host.set_mode(shared, 0o700).unwrap();
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    let problem = kept.standing.problem().unwrap();
    assert_eq!(
        problem,
        "the agent: /opt/services/beszel/beszel_socket is drwx------ root root (0700): the agent (user moi-metrics) cannot reach its socket through it; `moi init beszel` asks to add o+x to /opt/services/beszel/beszel_socket (others may pass through, not list or read it)"
    );
    // nothing is changed without a question, and `moi status` says it
    assert_eq!(server.host.metadata(shared).unwrap().mode & 0o777, 0o700);
    let (_, status) = moi(&server, &["status"]);
    assert!(
        status.contains("metrics: the agent: /opt/services/beszel/beszel_socket is drwx------ root root"),
        "{status}"
    );
    // without a terminal nothing is asked and nothing changes
    run(&server, Answers::default(), true, false);
    assert_eq!(server.host.metadata(shared).unwrap().mode & 0o777, 0o700);
    // a no changes nothing
    answers(&server, &["n"]);
    run(&server, Answers::default(), false, false);
    assert_eq!(server.host.metadata(shared).unwrap().mode & 0o777, 0o700);
    let asked = server.fixture.asked();
    let question = asked.iter().find(|q| q.contains("Let the agent through?")).expect("asked");
    assert!(flat(question).contains("If yes: Add o+x to /opt/services/beszel/beszel_socket (others may pass through, not list or read it); nothing else of the folder changes."), "{question}");
    // a yes adds o+x and nothing else, recorded as a change, and the agent is set up behind it
    server.host.changes().take();
    answers(&server, &["y"]);
    run(&server, Answers::default(), false, false);
    assert_eq!(server.host.metadata(shared).unwrap().mode & 0o777, 0o701);
    let changes = server.host.changes().take();
    let let_in = changes.iter().find(|c| c.what == "/opt/services/beszel/beszel_socket").expect("recorded");
    assert_eq!(let_in.before.as_deref(), Some("drwx------ (0700)"));
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(kept.standing.problem(), None, "{kept:?}");
    assert_eq!(hub.systems().len(), 1);
}

#[test]
fn a_system_the_hub_has_no_reading_from_is_a_problem_with_the_agents_own_words() {
    let (server, hub) = set_up("beszel-no-reading", &|_| {});
    beszel::keep(&server.host, &config(&server), &db(&server));
    // the agent runs, as systemd says, and the hub has had no reading for ten minutes
    let now = cestmoi::host::unix_seconds(server.host.now());
    let ten_minutes_ago = cestmoi::host::format_rfc3339(
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(now - 600).unwrap()),
    )
    .replace('T', " ");
    for system in &mut hub.state().systems {
        system["status"] = serde_json::json!("down");
        system["updated"] = serde_json::json!(ten_minutes_ago);
    }
    server.fixture.add_command(
        "journalctl -u moi-metrics-agent.service -n 50 -o cat --no-pager",
        0,
        "INFO Starting SSH server addr=/beszel_socket/moi/moi-server.sock network=unix\nWARN SSH server failed to start err=\"remove /beszel_socket/moi/moi-server.sock: permission denied\"\n",
    );
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(
        kept.standing.problem().as_deref(),
        Some(
            "this server's system: no reading: down, the hub cannot reach it; the agent cannot make its socket: permission denied on /beszel_socket/moi"
        )
    );
    // `metrics: ok` is the hub's word, not systemd's
    let (_, status) = moi(&server, &["status"]);
    assert!(status.contains("metrics: this server's system: no reading"), "{status}");
    // the check says it in words that stay the same from one minute to the next: Uptime Kuma tells once
    let (code, check) = moi(&server, &["check", "services"]);
    assert_eq!(code, 1, "{check}");
    assert!(check.contains("myserver in Beszel (no reading in Beszel) "), "{check}");
    // up, with a reading a minute ago: fine again
    let a_minute_ago = cestmoi::host::format_rfc3339(
        std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(now - 60).unwrap()),
    );
    for system in &mut hub.state().systems {
        system["status"] = serde_json::json!("up");
        system["updated"] = serde_json::json!(a_minute_ago);
    }
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(kept.standing.problem(), None, "{kept:?}");
}

#[test]
fn a_server_with_a_btrfs_or_zfs_pool_is_told_what_the_agent_asks_of_it() {
    let (server, _) = without_hub("beszel-pools");
    let flags = Answers { beszel: true, beszel_email: Some(EMAIL.to_string()), ..Answers::default() };
    let (out, _) = run(&server, flags.clone(), true, false);
    assert!(!flat(&out).contains("every minute"), "a server without a pool is told nothing: {out}");
    let mountinfo = "\
22 1 8:2 / / rw,relatime - ext4 /dev/sda2 rw
42 22 8:33 / /mnt/backup rw - btrfs /dev/sdc1 rw
43 22 0:51 / /tank rw - zfs tank rw
";
    server.host.create_dir_all(Path::new("/proc/self"), 0o755).unwrap();
    server.host.write(Path::new("/proc/self/mountinfo"), mountinfo.as_bytes(), 0o444).unwrap();
    let (out, _) = run(&server, flags, true, false);
    assert!(
        flat(&out).contains("Beszel's agent asks about its ZFS pools and its btrfs file systems every minute"),
        "{out}"
    );
    assert!(flat(&out).contains("whether disks that are spun down stay asleep was not proven"), "{out}");
}

#[test]
fn the_other_drives_are_named_to_the_agent_and_nothing_of_dockers_is() {
    let (server, _) = set_up("beszel-drives", &|_| {});
    let mountinfo = "\
22 1 8:2 / / rw,relatime - ext4 /dev/sda2 rw
30 22 8:1 / /boot/efi rw - vfat /dev/sda1 rw
40 22 8:17 / /mnt/media rw - ext4 /dev/sdb1 rw
41 22 8:17 / /srv/also-media rw - ext4 /dev/sdb1 rw
42 22 8:33 / /mnt/backup rw - btrfs /dev/sdc1 rw
43 22 0:50 / /var/lib/docker/overlay2/x/merged rw - overlay overlay rw
44 22 7:0 / /snap/core/1 ro - squashfs /dev/loop0 ro
45 22 8:49 / /mnt/with\\040space rw - ext4 /dev/sdd1 rw
";
    server.host.create_dir_all(Path::new("/proc/self"), 0o755).unwrap();
    server.host.write(Path::new("/proc/self/mountinfo"), mountinfo.as_bytes(), 0o444).unwrap();
    assert_eq!(agent::drives(server.host.as_ref()), ["/mnt/backup", "/mnt/media"]);
    beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(read(&server, agent::UNIT).contains("Environment=EXTRA_FILESYSTEMS=/mnt/backup,/mnt/media\n"));
}

/// 6W of QA pass 6: at every boot "the daemon's job metrics changed the service
/// moi-metrics-agent.service: running with other settings → enabled at boot and running … because the
/// hub's key, or the drives and groups the agent reads, are not what the service had". The same
/// machine after a reboot, its disks under other kernel names and its mounts listed in another order,
/// is the same machine: nothing is written, nothing restarted, nothing said. What does differ is said
/// key by key.
#[test]
fn a_reboot_that_changed_nothing_changes_nothing_of_the_agents_service() {
    let (server, _) = set_up("beszel-boot-same", &|_| {});
    let mounts = |text: &str| {
        server.host.create_dir_all(Path::new("/proc/self"), 0o755).unwrap();
        server.host.write(Path::new("/proc/self/mountinfo"), text.as_bytes(), 0o444).unwrap();
    };
    mounts(
        "\
22 1 8:2 / / rw,relatime - ext4 /dev/sda2 rw
40 22 8:17 / /mnt/media rw - ext4 /dev/sdb1 rw
41 22 8:17 / /srv/also-media rw - ext4 /dev/sdb1 rw
42 22 259:1 / /mnt/backup rw - btrfs /dev/nvme0n1p1 rw
",
    );
    beszel::keep(&server.host, &config(&server), &db(&server));
    let unit = read(&server, agent::UNIT);
    assert!(unit.contains("Environment=EXTRA_FILESYSTEMS=/mnt/backup,/mnt/media\n"), "{unit}");
    let restarts = ran(&server, "systemctl restart moi-metrics-agent.service");
    server.host.changes().take();
    // the next boot: sda and sdb changed places, the NVMe disk has another number, and the kernel
    // lists the mounts in the order they came up this time
    mounts(
        "\
22 1 8:18 / / rw,relatime - ext4 /dev/sdb2 rw
42 22 259:3 / /mnt/backup rw - btrfs /dev/nvme1n1p1 rw
41 22 8:1 / /srv/also-media rw - ext4 /dev/sda1 rw
40 22 8:1 / /mnt/media rw - ext4 /dev/sda1 rw
",
    );
    beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(read(&server, agent::UNIT), unit);
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), restarts);
    let said: Vec<String> = server.host.changes().take().iter().map(|c| c.what.clone()).collect();
    assert_eq!(said, Vec::<String>::new());

    // a drive more is a change, and it says which setting differs, before and after
    mounts(
        "\
22 1 8:18 / / rw,relatime - ext4 /dev/sdb2 rw
42 22 259:3 / /mnt/backup rw - btrfs /dev/nvme1n1p1 rw
40 22 8:1 / /mnt/media rw - ext4 /dev/sda1 rw
43 22 8:33 / /mnt/photos rw - ext4 /dev/sdc1 rw
",
    );
    beszel::keep(&server.host, &config(&server), &db(&server));
    let changes = server.host.changes().take();
    let change = changes.iter().find(|c| c.what.starts_with("the service moi-metrics-agent.service")).expect("said");
    assert_eq!(change.before.as_deref(), Some("EXTRA_FILESYSTEMS=/mnt/backup,/mnt/media"));
    assert_eq!(
        change.after.as_deref(),
        Some("EXTRA_FILESYSTEMS=/mnt/backup,/mnt/media,/mnt/photos; restarted with it")
    );
    assert_eq!(change.why, "the drives mounted on this server besides its own disk are not the ones the service named");
}

/// 6W: a hub that publishes its port on the server is dialed there, where it is after every boot;
/// its address on the Docker network is whichever was free when it started. One that publishes
/// none is dialed at that address.
#[test]
fn the_hub_is_dialed_where_it_is_after_every_boot() {
    let (server, _) = set_up("beszel-hub-published", &|build| {
        build.container(server::container("hub-of-mine", "henrygd/beszel:0.21.2").publishes(8090).on("web"));
        build.container(server::container("inside", "henrygd/beszel:0.21.2").exposes(8090).on("web"));
    });
    let docker = cestmoi::docker::Docker::new(server.host.clone());
    let url = |container: &str| install::named(&docker, container, Some("web")).unwrap().url;
    assert_eq!(url("hub-of-mine").as_deref(), Some("http://127.0.0.1:8090"));
    assert_eq!(url("beszel"), Some(format!("http://{HUB}")));
    assert_eq!(url("inside"), Some(format!("http://{HUB_INSIDE}")));
}

/// Seen on a real server: after a boot Docker gave the hub's container another address, and moi
/// wrote the agent's service again ("HUB_URL=http://172.20.0.9:8090 → HUB_URL=http://172.20.0.7:8090")
/// and restarted it. moi's own hub answers on a port of the server itself, which no boot moves.
#[test]
fn a_boot_that_gives_the_hubs_container_another_address_changes_nothing_of_the_agents_service() {
    let (server, _) = set_up("beszel-boot-address", &|_| {});
    beszel::keep(&server.host, &config(&server), &db(&server));
    let unit = read(&server, agent::UNIT);
    assert!(unit.contains("Environment=HUB_URL=http://127.0.0.1:8090\n"), "{unit}");
    let restarts = ran(&server, "systemctl restart moi-metrics-agent.service");
    server.host.changes().take();
    // the next boot: the hub's container came up with another address on the shared network
    let mut after = server::named("shared");
    let mut moved = made_container();
    moved.0["NetworkSettings"]["Networks"]["web"]["IPAddress"] = serde_json::json!("172.20.64.9");
    after.container(moved);
    after.engine(&server.fixture);
    let docker = cestmoi::docker::Docker::new(server.host.clone());
    let address = docker.container("beszel").unwrap()["NetworkSettings"]["Networks"]["web"]["IPAddress"].clone();
    assert_eq!(address, "172.20.64.9");
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(kept.standing.problem(), None, "{kept:?}");
    assert_eq!(read(&server, agent::UNIT), unit);
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), restarts);
    let said: Vec<String> = server.host.changes().take().iter().map(|c| c.what.clone()).collect();
    assert_eq!(said, Vec::<String>::new());
}

/// A hub moi installed before its port was published gets the port at the daemon's next look: two
/// lines in moi's compose file, the container made again once, said as a change, and the agent
/// dialing the port from then on. The port is the first that is free on this server, and kept.
#[test]
fn a_hub_moi_installed_before_gets_its_port_on_the_server_once_as_a_change() {
    let mut build = server::named("shared");
    build.container(made_before());
    let old = install::compose("web", "beszel", 8090).replace("    ports:\n      - \"127.0.0.1:8090:8090\"\n", "");
    assert!(!old.contains("ports"), "{old}");
    build.file("/opt/services/beszel/compose.yaml", &old);
    let server = build.open("beszel-port-later");
    let text = format!(
        "{BASE}\n[beszel]\nenabled = true\ncontainer = \"beszel\"\nemail = \"{EMAIL}\"\npassword = \"secret:beszel_password\"\n"
    );
    common::write_config(&server.fixture, &text, Some("[secrets]\nbeszel_password = \"FAKE-beszel-pw\"\n"));
    machine(&server);
    let hub = FakeHub::with_user(EMAIL, "FAKE-beszel-pw");
    hub.serve(&server.fixture, HUB_INSIDE);
    hub.serve(&server.fixture, "127.0.0.1:8091");
    // something else on this server listens on 8090 already
    server.fixture.add_command(
        "ss -tulpnH",
        0,
        "tcp LISTEN 0 4096 0.0.0.0:8090 0.0.0.0:* users:((\"wiki\",pid=411,fd=3))\n",
    );
    let mut after = server::named("shared");
    after.container(made_before().publishes_on("127.0.0.1", 8091, 8090));
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));

    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(kept.standing.problem(), None, "{kept:?}");
    let now = read(&server, "/opt/services/beszel/compose.yaml");
    assert_eq!(now, install::compose("web", "beszel", 8091), "nothing else of the file changed");
    assert_eq!(ran(&server, UP), 1);
    assert_eq!(db(&server).setting(install::PORT_KEPT).as_deref(), Some("8091"));
    let changes = server.host.changes().take();
    let change = changes.iter().find(|c| c.what == "Beszel's hub in /opt/services/beszel").expect("said");
    assert!(change.after.as_deref().unwrap_or_default().contains("127.0.0.1:8091"), "{change:?}");
    assert!(change.why.contains("which Docker gives anew at every start"), "{change:?}");
    assert!(read(&server, agent::UNIT).contains("Environment=HUB_URL=http://127.0.0.1:8091\n"));
    // once: the next look changes nothing, and the port is the kept one whatever listens by then
    let restarts = ran(&server, "systemctl restart moi-metrics-agent.service");
    beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(ran(&server, UP), 1);
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), restarts);
    assert_eq!(server.host.changes().take().len(), 0);
    assert_eq!(install::port(server.host.as_ref(), &db(&server)), 8091);
}

// ---------------------------------------------------------------------------------- outside, and off

#[test]
fn reaching_it_from_outside_is_asked_defaults_to_no_and_a_no_makes_nothing() {
    let (server, _) = set_up("beszel-outside", &|_| {});
    let text = read(&server, "/etc/moi/moi.toml");
    server
        .host
        .write(
            Path::new("/etc/moi/moi.toml"),
            format!("{text}\n[cloudflare]\ndomain = \"example.com\"\n").as_bytes(),
            0o644,
        )
        .unwrap();
    assert!(look(&server).missing.contains(&"whether Beszel is reached from outside your home".to_string()));
    answers(&server, &[""]);
    let (out, open) = run(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    let question = asked.last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        question.starts_with(
            "Beszel from outside your home Now: Beszel's hub is reached at home only, at http://beszel.home."
        ),
        "{question}"
    );
    assert!(question.contains("first Cloudflare's sign-in, which lets in your email address alone"), "{question}");
    assert!(question.ends_with("Reach it from outside? [y/N]"), "{question}");
    assert!(open.is_empty(), "{open:?}\n{out}");
    assert!(look(&server).set.contains(&"Beszel is reached at home only, as you chose".to_string()));
    // nothing was asked of Cloudflare and no secret was asked for
    assert!(server.fixture.asked_secret().is_empty());
    // decided: not asked again
    let (_, open) = run(&server, Answers::default(), true, false);
    assert!(open.is_empty(), "{open:?}");
    assert_eq!(server.fixture.asked().len(), asked.len());
}

#[test]
fn turning_it_off_removes_what_moi_runs_and_asks_about_what_holds_history() {
    let (server, hub) = set_up("beszel-off", &|_| {});
    server.host.create_dir_all(Path::new(install::DIR), 0o755).unwrap();
    server
        .host
        .write(&Path::new(install::DIR).join("compose.yaml"), install::compose("web", "beszel", 8090).as_bytes(), 0o644)
        .unwrap();
    beszel::keep(&server.host, &config(&server), &db(&server));
    hub.add_system("nas", "192.0.2.7", "up");
    assert!(server.host.exists(Path::new(agent::UNIT)));
    // `--yes` never answers a question about history: the agent goes, the systems and the hub stay
    let (out, _) = run(&server, Answers { no_beszel: true, ..Answers::default() }, true, false);
    assert!(!server.host.exists(Path::new(agent::UNIT)));
    assert!(!server.host.exists(&agent::PROGRAM.dir()));
    assert!(!read(&server, "/etc/passwd").contains("moi-metrics"));
    assert_eq!(hub.systems().len(), 2);
    assert!(server.host.exists(&Path::new(install::DIR).join("compose.yaml")));
    assert!(flat(&out).contains("Beszel's hub stays, with what it recorded"), "{out}");
    assert!(!config(&server).beszel.enabled);
    assert!(!server.fixture.commands_run().iter().any(|c| c.contains("compose") && c.contains("down")));
    assert_eq!(look(&server).set, ["no Beszel, as you chose"]);
    // at a terminal both are asked, the hub last; moi's systems go, the owner's stays
    let (other, hub) = set_up("beszel-off-asked", &|_| {});
    other.host.create_dir_all(Path::new(install::DIR), 0o755).unwrap();
    other
        .host
        .write(&Path::new(install::DIR).join("compose.yaml"), install::compose("web", "beszel", 8090).as_bytes(), 0o644)
        .unwrap();
    other.fixture.add_command("docker compose --project-directory /opt/services/beszel down", 0, "");
    beszel::keep(&other.host, &config(&other), &db(&other));
    hub.add_system("nas", "192.0.2.7", "up");
    answers(&other, &["y", "y", "y"]);
    run(&other, Answers::default(), false, true);
    let asked = other.fixture.asked();
    assert!(asked[0].starts_with("\nBeszel\n"), "{asked:?}");
    assert!(asked[0].ends_with("Turn it off? [y/N] "), "{asked:?}");
    let systems = asked[1].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(systems.contains("Now: the hub in the container beszel shows myserver"), "{systems}");
    assert!(systems.ends_with("Remove them from the hub? [y/N]"), "{systems}");
    let hub_question = asked[2].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(hub_question.starts_with("The hub moi installed in /opt/services/beszel"), "{hub_question}");
    assert!(hub_question.contains("deletes /opt/services/beszel, with everything the hub recorded"), "{hub_question}");
    let changes = other.host.changes().take();
    assert!(
        changes.iter().any(|c| c.what == "Beszel's hub in /opt/services/beszel" && c.after.is_none()),
        "{changes:#?}"
    );
    assert_eq!(hub.systems(), [("nas".to_string(), "192.0.2.7".to_string(), "up".to_string())]);
    assert_eq!(ran(&other, "docker compose --project-directory /opt/services/beszel down"), 1);
    assert!(!other.host.exists(Path::new(install::DIR)));
}

#[test]
fn a_public_name_beszel_has_is_said_on_a_named_run_and_enter_never_takes_it_away() {
    let (server, _) = set_up("beszel-outside-kept", &|_| {});
    let text = read(&server, "/etc/moi/moi.toml");
    server
        .host
        .write(
            Path::new("/etc/moi/moi.toml"),
            format!("{text}\n[cloudflare]\ndomain = \"example.com\"\n").as_bytes(),
            0o644,
        )
        .unwrap();
    // what an earlier `moi init beszel` recorded after making the name
    db(&server).set_setting("init.beszel_outside", "metrics.example.com");
    answers(&server, &["", "", ""]);
    let asked = server.fixture.asked().len();
    let (out, _) = run(&server, Answers::default(), false, true);
    assert!(
        flat(&out)
            .contains("Beszel is reached from outside at https://metrics.example.com, behind Cloudflare's sign-in."),
        "{out}"
    );
    assert!(
        !server.fixture.asked()[asked..].iter().any(|q| q.contains("Reach it from outside?")),
        "{:?}",
        server.fixture.asked()
    );
    assert_eq!(db(&server).setting("init.beszel_outside").as_deref(), Some("metrics.example.com"));
}

/// H of QA pass 3: a release of moi that brings another release of Beszel's agent starts it even while
/// the hub does not answer, says it as a new release, and leaves the rest of the unit as it was.
#[test]
fn a_new_release_of_the_agent_runs_at_the_next_look_even_while_the_hub_does_not_answer() {
    let (server, hub) = set_up("beszel-new-release", &|_| {});
    beszel::keep(&server.host, &config(&server), &db(&server));
    let current = agent::PROGRAM.path().display().to_string();
    let unit = read(&server, agent::UNIT);
    assert!(unit.contains(&format!("ExecStart={current}\n")), "{unit}");
    // the unit an older moi wrote: the release before
    let old = current.replace(agent::PROGRAM.version, "0.0.1");
    let before = unit.replace(&format!("ExecStart={current}\n"), &format!("ExecStart={old}\n"));
    server.host.write(Path::new(agent::UNIT), before.as_bytes(), 0o644).unwrap();
    server.host.changes().take();
    let restarts = ran(&server, "systemctl restart moi-metrics-agent.service");
    hub.state().broken = true;
    let kept = beszel::keep(&server.host, &config(&server), &db(&server));
    assert!(kept.standing.problem().unwrap().starts_with("the hub: "), "{kept:?}");
    assert_eq!(read(&server, agent::UNIT), unit, "only the program changed");
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), restarts + 1);
    let changes = server.host.changes().take();
    let change = changes.iter().find(|c| c.what.contains(agent::SERVICE)).expect("the restart is a change");
    assert!(change.why.starts_with("this release of moi brings Beszel's agent "), "{change:?}");
    assert_eq!(change.before.as_deref(), Some(format!("running {old}").as_str()));
    // the next look has nothing to do
    beszel::keep(&server.host, &config(&server), &db(&server));
    assert_eq!(ran(&server, "systemctl restart moi-metrics-agent.service"), restarts + 1);
}
