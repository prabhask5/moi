//! Beszel for real (ARCHITECTURE.md § Beszel): the hubs of `scripts/it-services.sh`, each new and
//! without a user, and Beszel's own agent in a container, started here with the environment moi's
//! unit gives it and the key the hub then has. The relay is systemd's own proxy, run with the command
//! line of moi's unit, in front of a second agent that stands in for the devbox VM's. The gateway is
//! played: what it says of the VM is the test's to choose. Ignored without `MOI_IT=1`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cestmoi::beszel::hub::{self, Hub};
use cestmoi::beszel::{self, agent, install, relay};
use cestmoi::config::{self, Paths};
use cestmoi::host::{Host, HttpHandler};
use cestmoi::state::StateDir;
use common::server;

const EMAIL: &str = "moi-it@example.com";
const PASSWORD: &str = "FAKE-Beszel-passw0rd-for-CI!";
/// Where the fixture's Docker says the hub is, and where the played gateway listens.
const HUB: &str = "172.20.64.2:8090";
const GATEWAY: &str = "127.0.0.1:8080";
const SERVER_SOCKET: &str = "/beszel_socket/moi/moi-server.sock";
const DEVBOX_SOCKET: &str = "/beszel_socket/moi/moi-devbox.sock";

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name}"))
}

fn docker(args: &[&str]) {
    let out = Command::new("docker").args(args).output().unwrap();
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
}

/// A container that goes with the test.
struct Container(&'static str);

impl Drop for Container {
    fn drop(&mut self) {
        let _ = Command::new("docker").args(["rm", "-fv", self.0]).output();
    }
}

/// A process that goes with the test.
struct Process(Child);

impl Drop for Process {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Beszel's agent in a container, with every `Environment=` of moi's unit but where it listens: a
/// socket in the folder the hub shares (`listen` as the container sees it), or a port.
fn start_agent(name: &'static str, unit: &str, folder: Option<&str>, listen: &str) -> Container {
    start_agent_of(&var("MOI_IT_BESZEL_AGENT"), name, unit, folder, listen, None)
}

/// The same, of another release. With `dial` (the hub's address from this machine, and the token the
/// unit's credential holds), the agent runs on this machine's network and dials the hub as the unit says.
fn start_agent_of(
    image: &str,
    name: &'static str,
    unit: &str,
    folder: Option<&str>,
    listen: &str,
    dial: Option<(&str, &str)>,
) -> Container {
    let _ = Command::new("docker").args(["rm", "-fv", name]).output();
    let mut args: Vec<String> = ["run", "-d", "--name", name].map(String::from).to_vec();
    if let Some(folder) = folder {
        args.extend(["-v".to_string(), format!("{folder}:/beszel_socket")]);
    }
    if let Some((hub, token)) = dial {
        assert!(unit.contains("\nEnvironment=HUB_URL="), "the unit dials: {unit}");
        assert!(unit.contains("\nLoadCredential=token:/etc/moi/beszel-agent-token\n"), "{unit}");
        assert!(!unit.contains(token), "the token is never in the unit");
        args.extend(["--network", "host", "-e"].map(String::from));
        args.push(format!("TOKEN={token}"));
        args.extend(["-e".to_string(), format!("HUB_URL={hub}")]);
    }
    let mut seen = Vec::new();
    for line in unit.lines() {
        let Some(setting) = line.strip_prefix("Environment=") else { continue };
        let setting = setting.trim_matches('"');
        let name = setting.split('=').next().unwrap();
        seen.push(name.to_string());
        match name {
            "LISTEN" => args.extend(["-e".to_string(), format!("LISTEN={listen}")]),
            // the container has no state directory of systemd's, no credentials, and another way to the hub
            "DATA_DIR" | "TOKEN_FILE" | "HUB_URL" => {}
            _ => args.extend(["-e".to_string(), setting.to_string()]),
        }
    }
    // what the unit must set for the agent to be what moi promises
    for needed in ["LISTEN", "KEY", "SMART_DEVICES", "DISK_USAGE_CACHE"] {
        assert!(seen.iter().any(|name| name == needed), "{needed} in {unit}");
    }
    args.push(image.to_string());
    docker(&args.iter().map(String::as_str).collect::<Vec<_>>());
    Container(name)
}

/// The fixture's network is the real one, and the address its Docker gives the hub is the real hub's.
fn real_network(hub: &str) -> HttpHandler {
    let hub = hub.trim_start_matches("http://").to_string();
    Arc::new(move |authority, raw| {
        use std::io::{Read, Write};
        let to = if authority == HUB { hub.as_str() } else { authority };
        let mut stream = std::net::TcpStream::connect(to).unwrap();
        stream.write_all(raw).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        response
    })
}

/// Wait until the hub says a system has `status`; the hub dials a new system after eleven seconds
/// and asks again every minute.
fn wait_status(hub: &Hub, host: &str, status: &str, within: Duration) {
    let started = Instant::now();
    let mut last = String::new();
    while started.elapsed() < within {
        last = hub.systems().unwrap().into_iter().find(|s| s.host == host).map(|s| s.status).unwrap_or_default();
        if last == status {
            return;
        }
        std::thread::sleep(Duration::from_secs(2));
    }
    panic!("{host} is {last:?} after {within:?}, not {status}");
}

/// One whole record of a system, as the hub's API gives it.
fn record(host: &Arc<dyn Host>, base: &str, socket: &str) -> serde_json::Value {
    let login = serde_json::json!({"identity": EMAIL, "password": PASSWORD}).to_string();
    let headers = vec![("Content-Type".to_string(), "application/json".to_string())];
    let client = cestmoi::net::Client::new(Arc::clone(host));
    let answer = client
        .send("POST", &format!("{base}/api/collections/users/auth-with-password"), &headers, Some(login.as_bytes()))
        .unwrap();
    let token =
        serde_json::from_slice::<serde_json::Value>(&answer.body).unwrap()["token"].as_str().unwrap().to_string();
    let headers = vec![("Authorization".to_string(), token)];
    let answer =
        client.send("GET", &format!("{base}/api/collections/systems/records?perPage=500"), &headers, None).unwrap();
    let list: serde_json::Value = serde_json::from_slice(&answer.body).unwrap();
    list["items"].as_array().unwrap().iter().find(|s| s["host"] == socket).cloned().unwrap()
}

#[test]
#[ignore = "needs the hubs of scripts/it-services.sh (MOI_IT=1)"]
fn a_real_hub_gets_its_first_user_this_server_and_the_devbox_which_is_paused_while_it_sleeps() {
    let (url, dir) = (var("MOI_IT_BESZEL_URL"), var("MOI_IT_BESZEL_DIR"));
    let folder = format!("{dir}/pinned");
    // the server as moi sees it: its own hub's container, whose address is the real hub's
    let mut build = server::named("shared");
    build.container(
        server::container(install::CONTAINER, &format!("{}:{}", install::IMAGE, install::VERSION))
            .exposes(8090)
            .label("moi.made", "beszel")
            .bind("/opt/services/beszel/beszel_data", "/beszel_data")
            .bind("/opt/services/beszel/beszel_socket", "/beszel_socket")
            .on("web"),
    );
    let server = build.open("beszel-it");
    let handler = real_network(&url);
    let vm = Arc::new(Mutex::new("running"));
    // Incus, which says whether the VM sleeps, from the same word as the gateway
    common::incus::serve(&server.fixture, &vm);
    let played = Arc::clone(&vm);
    server.fixture.set_http(Arc::new(move |authority, raw| {
        if authority == GATEWAY {
            let body = format!(
                "{{\"v\":1,\"status\":\"ok\",\"problems\":[],\"vm\":\"{}\",\"phase\":\"idle\",\"checkedAt\":1}}",
                played.lock().unwrap()
            );
            return format!("HTTP/1.1 200 X\r\nContent-Length: {}\r\n\r\n{body}", body.len()).into_bytes();
        }
        handler(authority, raw)
    }));
    // a new hub: the first user through the call its own first page makes, and then never again
    assert_eq!(hub::first_run(&server.host, &format!("http://{HUB}")), Ok(true));
    hub::create_user(&server.host, &format!("http://{HUB}"), EMAIL, PASSWORD).unwrap();
    assert_eq!(hub::first_run(&server.host, &format!("http://{HUB}")), Ok(false));
    assert!(hub::create_user(&server.host, &format!("http://{HUB}"), "other@example.com", PASSWORD).is_err());
    assert!(matches!(
        Hub::login(&server.host, &format!("http://{HUB}"), EMAIL, "FAKE-wrong-passw0rd"),
        Err(hub::Trouble::Refused(_))
    ));
    let text = format!(
        "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[beszel]\nenabled = true\ncontainer = \"beszel\"\nemail = \"{EMAIL}\"\npassword = \"secret:beszel_password\"\n"
    );
    common::write_config(&server.fixture, &text, Some(&format!("[secrets]\nbeszel_password = \"{PASSWORD}\"\n")));
    // the machine does as told: the unit is written, and the agent it describes is started below
    for line in [
        "daemon-reload",
        "enable moi-metrics-agent.service",
        "restart moi-metrics-agent.service",
        "is-active --quiet moi-metrics-agent.service",
        "enable moi-metrics-relay.socket",
        "restart moi-metrics-relay.socket",
        "is-active --quiet moi-metrics-relay.socket",
        "stop moi-metrics-relay.service",
    ] {
        server.fixture.add_command(&format!("systemctl {line}"), 0, "");
    }
    server.fixture.add_command_then("useradd ...", 0, "");
    let passwd = Arc::clone(&server.host);
    server.fixture.on_command(
        "useradd ...",
        Arc::new(move || {
            let text = passwd.read_to_string(Path::new("/etc/passwd")).unwrap();
            let line = "moi-metrics:x:997:997:moi's metrics agent:/nonexistent:/usr/sbin/nologin\n";
            passwd.write(Path::new("/etc/passwd"), format!("{text}{line}").as_bytes(), 0o644).unwrap();
        }),
    );
    server.host.create_dir_all(&agent::PROGRAM.dir(), 0o755).unwrap();
    server.host.write(&agent::PROGRAM.path(), b"FAKE program", 0o755).unwrap();
    server.host.create_dir_all(Path::new("/usr/lib/systemd"), 0o755).unwrap();
    server.host.write(Path::new(relay::PROXY), b"FAKE program", 0o755).unwrap();
    // devbox: the stand-in for its VM's agent is a container with an address of its own, like a VM,
    // on the port devbox gives the agent, letting the hub's key in
    let paths = Paths::new("/etc/moi/moi.toml".into(), None);
    let loaded = config::load(server.host.as_ref(), &paths).unwrap();
    let key = beszel::hub_key(&server.host, &loaded.config).unwrap();
    assert!(agent::is_key(&key), "{key}");
    let port = devbox_core::metrics::PORT.to_string();
    let as_devbox_runs_it = agent::unit(Path::new("/agent"), Path::new("/unused"), &key, &[], &[], None);
    let _vm_agent = start_agent("moi-it-beszel-vm", &as_devbox_runs_it, None, &port);
    let address = || {
        let format = "{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}";
        let out = Command::new("docker").args(["inspect", "-f", format, "moi-it-beszel-vm"]).output().unwrap();
        String::from_utf8(out.stdout).unwrap().trim().to_string()
    };
    let vm_address = address();
    let devbox = format!(
        "domain = \"example.com\"\ninstance = \"devbox\"\nversion = 1\n\n[gateway]\nlisten = \"{GATEWAY}\"\n\n[vm]\naddress = \"{vm_address}\"\n\n[metrics]\nkey = \"{key}\"\n"
    );
    server.host.create_dir_all(Path::new("/etc/devbox"), 0o755).unwrap();
    server.host.write(Path::new("/etc/devbox/devbox.toml"), devbox.as_bytes(), 0o644).unwrap();
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    let db = state.open_db(server.host.as_ref()).unwrap();

    let kept = beszel::keep(&server.host, &loaded.config, &db);
    assert_eq!(kept.standing.problem(), None, "{kept:?}");
    assert!(kept.standing.waiting.is_empty(), "{kept:?}");
    // the agent of the unit moi wrote, for real. It dials the hub with the token moi had the hub make
    // for this server's system, and its socket is in a folder the hub does not share: the hub sees it
    // only because it dials (where SELinux is on, the hub may not connect to a socket of the host's)
    let unit = server.host.read_to_string(Path::new(agent::UNIT)).unwrap();
    let token = server.host.read_to_string(Path::new(agent::TOKEN)).unwrap();
    let apart = format!("{dir}/apart");
    std::fs::create_dir_all(format!("{apart}/moi")).unwrap();
    let _agent = start_agent_of(
        &var("MOI_IT_BESZEL_AGENT"),
        "moi-it-beszel-agent",
        &unit,
        Some(&apart),
        SERVER_SOCKET,
        Some((&url, &token)),
    );
    // the relay: systemd's proxy with the command line of moi's unit, behind the socket of moi's socket unit
    let service = server.host.read_to_string(Path::new("/etc/systemd/system/moi-metrics-relay.service")).unwrap();
    let exec = service.lines().find_map(|line| line.strip_prefix("ExecStart=")).unwrap();
    assert_eq!(exec, format!("{} --exit-idle-time=10min {vm_address}:{port}", relay::PROXY));
    let socket = server.host.read_to_string(Path::new("/etc/systemd/system/moi-metrics-relay.socket")).unwrap();
    assert!(socket.contains("ListenStream=/opt/services/beszel/beszel_socket/moi/moi-devbox.sock\n"), "{socket}");
    let _relay = Process(
        Command::new("systemd-socket-activate")
            .arg("-l")
            .arg(format!("{folder}/moi/moi-devbox.sock"))
            .args(exec.split(' '))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn()
            .unwrap(),
    );

    let open = beszel::open(&server.host, &loaded.config).unwrap();
    assert_eq!(open.info.version, install::VERSION);
    let systems = open.hub.systems().unwrap();
    let mut names: Vec<(&str, &str)> = systems.iter().map(|s| (s.name.as_str(), s.host.as_str())).collect();
    names.sort_unstable();
    assert_eq!(names, [("devbox", DEVBOX_SOCKET), ("myserver", SERVER_SOCKET)]);
    // the hub reaches both: the server's agent on its socket, the VM's through the relay
    wait_status(&open.hub, SERVER_SOCKET, "up", Duration::from_secs(120));
    wait_status(&open.hub, DEVBOX_SOCKET, "up", Duration::from_secs(120));
    let seen = record(&server.host, &url, SERVER_SOCKET);
    assert_eq!(seen["info"]["v"], install::VERSION, "{seen}");
    // the agent keeps the fingerprint it dialed with in its data directory, which on the server is
    // the unit's state directory; here it is the container's
    // (its image has no shell and no `cat`: the file is copied out)
    let copy = format!("{dir}/fingerprint");
    let out = Command::new("docker")
        .args(["cp", "moi-it-beszel-agent:/var/lib/beszel-agent/fingerprint", &copy])
        .output()
        .unwrap();
    assert!(out.status.success(), "{}", String::from_utf8_lossy(&out.stderr));
    let fingerprint = std::fs::read_to_string(&copy).unwrap();
    assert!(!fingerprint.trim().is_empty(), "the agent keeps its fingerprint");
    server.host.create_dir_all(Path::new("/var/lib/moi-metrics-agent"), 0o700).unwrap();
    server.host.write(Path::new(agent::FINGERPRINT), fingerprint.as_bytes(), 0o644).unwrap();
    // a second look changes nothing: the hub's fingerprint is this agent's, and is kept
    server.host.changes().take();
    let again = beszel::keep(&server.host, &loaded.config, &db);
    assert!(again.done.is_empty(), "{again:?}");
    let changes = server.host.changes().take();
    assert!(changes.is_empty(), "{changes:#?}");
    assert_eq!(open.hub.systems().unwrap().len(), 2);

    // asleep is not down: the VM's agent answers nothing (its container frozen, as a VM that sleeps
    // keeps its address), and the system stays paused past the hub's next asking
    *vm.lock().unwrap() = "stopped";
    let asleep = beszel::keep(&server.host, &loaded.config, &db);
    assert!(asleep.standing.asleep && asleep.standing.problem().is_none(), "{asleep:?}");
    docker(&["pause", "moi-it-beszel-vm"]);
    std::thread::sleep(Duration::from_secs(75));
    let now = open.hub.systems().unwrap();
    assert_eq!(now.iter().find(|s| s.host == DEVBOX_SOCKET).unwrap().status, "paused");
    assert_eq!(now.iter().find(|s| s.host == SERVER_SOCKET).unwrap().status, "up");
    // awake again: `pending` is how the hub dials again
    docker(&["unpause", "moi-it-beszel-vm"]);
    *vm.lock().unwrap() = "running";
    server.host.changes().take();
    beszel::keep(&server.host, &loaded.config, &db);
    let awake = server.host.changes().take();
    assert_eq!(awake.len(), 1, "{awake:#?}");
    assert_eq!(
        (awake[0].what.as_str(), awake[0].before.as_deref()),
        ("system devbox", Some("paused while the devbox slept"))
    );
    wait_status(&open.hub, DEVBOX_SOCKET, "up", Duration::from_secs(120));

    // the devbox goes: its system goes from the hub, the server's stays
    beszel::without_devbox(&server.host, &loaded.config, &db).unwrap();
    let gone = server.host.changes().take();
    assert_eq!(gone.len(), 2, "{gone:#?}");
    let left: Vec<String> = open.hub.systems().unwrap().into_iter().map(|s| s.host).collect();
    assert_eq!(left, [SERVER_SOCKET]);
}

/// A hub that was there may be older than the agent moi pins (and Watchtower may move a hub on, which
/// is the other way round and the pair above once it has caught up): the agent of this release behind
/// a hub of the release before the last.
#[test]
#[ignore = "needs the hubs of scripts/it-services.sh (MOI_IT=1)"]
fn an_agent_newer_than_the_hub_is_read_by_it() {
    let (url, dir) = (var("MOI_IT_BESZEL_OLDER_URL"), var("MOI_IT_BESZEL_DIR"));
    let server = server::named("shared").open("beszel-it-older");
    server.fixture.set_http(real_network(&url));
    let (host, base) = (Arc::clone(&server.host), url.clone());
    assert_eq!(hub::first_run(&host, &base), Ok(true));
    hub::create_user(&host, &base, EMAIL, PASSWORD).unwrap();
    let (session, info) = Hub::open(&host, &base, EMAIL, PASSWORD).unwrap();
    assert_ne!(info.version, install::VERSION, "this hub is to be older than the agent");
    assert!(agent::is_key(&info.key), "{}", info.key);
    let unit =
        agent::unit(Path::new("/agent"), Path::new("/beszel_socket/moi/moi-server.sock"), &info.key, &[], &[], None);
    let _agent = start_agent("moi-it-beszel-agent-older", &unit, Some(&format!("{dir}/older")), SERVER_SOCKET);
    session.add("myserver", SERVER_SOCKET).unwrap();
    wait_status(&session, SERVER_SOCKET, "up", Duration::from_secs(120));
    // the hub read what the newer agent sent: its version, and numbers
    let seen = record(&host, &base, SERVER_SOCKET);
    assert_eq!(seen["info"]["v"], install::VERSION, "{seen}");
    // paused and resumed, as moi does it for a devbox
    session.set_status(seen["id"].as_str().unwrap(), "paused").unwrap();
    wait_status(&session, SERVER_SOCKET, "paused", Duration::from_secs(10));
    session.set_status(seen["id"].as_str().unwrap(), "pending").unwrap();
    wait_status(&session, SERVER_SOCKET, "up", Duration::from_secs(120));
}

/// moi moves its own hub on with moi, and an agent follows at its own pace: the devbox's at its next
/// `moi devbox up`. The hub of this release keeps reading an agent of the release before the last.
#[test]
#[ignore = "needs the hubs of scripts/it-services.sh (MOI_IT=1)"]
fn a_hub_newer_than_the_agent_reads_it() {
    let (url, dir) = (var("MOI_IT_BESZEL_NEWER_URL"), var("MOI_IT_BESZEL_DIR"));
    let server = server::named("shared").open("beszel-it-newer");
    server.fixture.set_http(real_network(&url));
    let (host, base) = (Arc::clone(&server.host), url.clone());
    assert_eq!(hub::first_run(&host, &base), Ok(true));
    hub::create_user(&host, &base, EMAIL, PASSWORD).unwrap();
    let (session, info) = Hub::open(&host, &base, EMAIL, PASSWORD).unwrap();
    assert_eq!(info.version, install::VERSION, "this hub is moi's release");
    let unit =
        agent::unit(Path::new("/agent"), Path::new("/beszel_socket/moi/moi-server.sock"), &info.key, &[], &[], None);
    let older = var("MOI_IT_BESZEL_AGENT_OLDER");
    let _agent =
        start_agent_of(&older, "moi-it-beszel-agent-behind", &unit, Some(&format!("{dir}/newer")), SERVER_SOCKET, None);
    session.add("myserver", SERVER_SOCKET).unwrap();
    wait_status(&session, SERVER_SOCKET, "up", Duration::from_secs(120));
    // the hub read what the older agent sent
    let seen = record(&host, &base, SERVER_SOCKET);
    let version = older.rsplit(':').next().unwrap();
    assert_eq!(seen["info"]["v"], version, "{seen}");
}
