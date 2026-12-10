//! Routes in a real Traefik 3 and a real Nginx Proxy Manager with a small web server behind them
//! (`scripts/it-services.sh`; ARCHITECTURE.md § Proxy routes). The same life of a route runs against
//! both, and every answer is asked of the proxy itself with a client moi shares no code with.
//!
//! moi runs on a fixture host whose files are the directory the Traefik container watches and whose
//! Docker engine tells what the real one says of the containers; its network is the real one.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::{Read, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host, HttpHandler, RealHost};
use cestmoi::net::Client;
use cestmoi::proxy::traefik::{self, FILE};
use cestmoi::proxy::{self, Applied, Error, Kind, Login, Owner, Paths, Proxy, Route, Scheme, To, Write};
use serde_json::{Value, json};

const WEB: &str = "moi-it-web";
const DYNAMIC: &str = "/etc/traefik/dynamic";
const DONE: Applied = Applied { changed: true, in_force: true, why_not: None };
const SAME: Applied = Applied { changed: false, in_force: true, why_not: None };

fn docker(args: &[&str]) -> String {
    let out = Command::new("docker").args(args).output().unwrap();
    assert!(out.status.success(), "docker {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap()
}

/// What `curl` gets: the status, the `Location` and the body. `--path-as-is`, so a path arrives as it
/// is spelled here.
fn curl(args: &[&str]) -> (u16, String, String) {
    let out = Command::new("curl")
        .args(["-sk", "--path-as-is", "--http1.1", "--max-time", "10", "-w", "\n%{http_code} %{redirect_url}"])
        .args(args)
        .output()
        .unwrap();
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    let (body, last) = text.rsplit_once('\n').unwrap_or(("", &text));
    let (status, location) = last.split_once(' ').unwrap_or((last, ""));
    (status.parse().unwrap_or(0), location.to_string(), body.to_string())
}

/// A proxy as a visitor reaches it.
#[derive(Clone, Copy)]
struct Doors {
    http: u16,
    https: u16,
}

impl Doors {
    fn http(self, name: &str, path: &str) -> (u16, String, String) {
        curl(&["-H", &format!("Host: {name}"), &format!("http://127.0.0.1:{}{path}", self.http)])
    }

    /// Over TLS, asking for the name in the handshake, as a browser or a tunnel that is told the name does.
    fn https(self, name: &str, path: &str) -> (u16, String, String) {
        let port = self.https;
        curl(&["--resolve", &format!("{name}:{port}:127.0.0.1"), &format!("https://{name}:{port}{path}")])
    }
}

/// The fixture host's network is the real one. A request moi makes over TLS arrives here in plain (a
/// fixture connection plays the TLS layer), so those ports are asked with curl, which does the real
/// handshake with the name moi asked for and trusts any certificate, as moi does there. The fixture
/// host's clock is not the real one either: where moi waits between two questions about a route, no
/// time passes, so the half second passes here, after each such question.
fn real_network(tls_ports: Vec<u16>) -> HttpHandler {
    Arc::new(move |authority, raw| {
        let port: u16 = authority.rsplit_once(':').unwrap().1.parse().unwrap();
        let text = String::from_utf8_lossy(raw);
        let path = text.split(' ').nth(1).unwrap().to_string();
        if path.starts_with("/.well-known/moi-") {
            std::thread::sleep(Duration::from_millis(500));
        }
        if tls_ports.contains(&port) {
            let name = text.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap().trim().to_string();
            let (status, _, body) =
                curl(&["--resolve", &format!("{name}:{port}:127.0.0.1"), &format!("https://{name}:{port}{path}")]);
            return format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                .into_bytes();
        }
        let mut stream = std::net::TcpStream::connect(authority).unwrap();
        stream.write_all(raw).unwrap();
        let mut response = Vec::new();
        stream.read_to_end(&mut response).unwrap();
        response
    })
}

/// A fixture host that sees these real containers as Docker describes them. `root` is where the host's
/// files are: a Traefik's watched directory is mounted from below it, and is given to moi by the path
/// it has on this host.
fn host_with(root: &Path, containers: &[&str], tls_ports: Vec<u16>) -> (Arc<FixtureHost>, Arc<dyn Host>, Docker) {
    std::fs::create_dir_all(root).unwrap();
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("docker")).unwrap().with_overlay(root).unwrap());
    let prefix = root.display().to_string();
    let mut list = Vec::new();
    for name in containers {
        let mut inspect: Value = serde_json::from_str(&docker(&["inspect", name])).unwrap();
        let mut inspect = inspect[0].take();
        for mount in inspect["Mounts"].as_array_mut().into_iter().flatten() {
            if let Some(below) = mount["Source"].as_str().and_then(|s| s.strip_prefix(&prefix)) {
                mount["Source"] = json!(below);
            }
        }
        list.push(json!({
            "Id": inspect["Id"], "Names": [inspect["Name"]], "Image": inspect["Config"]["Image"],
            "State": "running", "Labels": inspect["Config"]["Labels"],
        }));
        for key in [inspect["Id"].as_str().unwrap(), name] {
            fixture.set_docker(&format!("/containers/{key}/json"), &inspect.to_string());
        }
    }
    fixture.set_docker("/containers/json", &Value::Array(list).to_string());
    fixture.set_docker("/services", "[]");
    let networks: Vec<Value> = docker(&["network", "ls", "--format", "{{.Name}} {{.Driver}}"])
        .lines()
        .filter_map(|l| l.split_once(' '))
        .map(|(name, driver)| json!({ "Name": name, "Driver": driver }))
        .collect();
    fixture.set_docker("/networks", &Value::Array(networks).to_string());
    fixture.set_http(real_network(tls_ports));
    fixture.set_now(std::time::SystemTime::now());
    let host: Arc<dyn Host> = fixture.clone();
    (fixture, host.clone(), Docker::new(host))
}

fn proxy_dir() -> PathBuf {
    PathBuf::from(std::env::var("MOI_IT_PROXY_DIR").expect("MOI_IT_PROXY_DIR"))
}

/// One of the two Traefiks of `scripts/it-services.sh`, its directory emptied of what an earlier test
/// left.
fn traefik_at(name: &str, doors: Doors) -> (Arc<dyn Host>, Docker, PathBuf) {
    let root = proxy_dir().join(name);
    let dynamic = root.join(&DYNAMIC[1..]);
    for entry in std::fs::read_dir(&dynamic).unwrap() {
        std::fs::remove_file(entry.unwrap().path()).unwrap();
    }
    let (_, host, docker) = host_with(&root, &[&format!("moi-it-{name}"), WEB], vec![doors.https]);
    (host, docker, dynamic)
}

fn until(what: &str, done: impl Fn() -> bool) {
    let start = Instant::now();
    while !done() {
        assert!(start.elapsed() < Duration::from_secs(60), "{what}: not within a minute");
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn route(host: &str, to: To) -> Route {
    Route { host: host.into(), to, scheme: Scheme::Http, paths: Paths::All, key: format!("it:{host}") }
}

fn web() -> To {
    To::Container { name: WEB.into(), port: 80 }
}

/// A refused path in the spellings a visitor may try. Each must be refused, over every scheme.
const REFUSED: [&str; 16] = [
    "/pg",
    "/pg/",
    "/PG/x",
    "/Pg",
    "//pg/",
    "///pg/x",
    "/x/../pg/",
    "/./pg/",
    "/%70g/",
    "/x/%2e%2e/pg",
    "/pg%2fsecret",
    "/%2fpg/",
    "/x/..%2fpg/",
    "/x\\..\\pg/",
    "/pg;a=1/",
    "/ADMIN.PHP",
];

/// 403 from the proxy; a NUL in the path may be refused by the proxy as no request at all.
fn refused(status: u16, path: &str) -> bool {
    status == 403 || (status == 400 && path.contains("%00"))
}

/// The life of a route, the same on both proxies: put, put again, refused paths, only some paths, a
/// redirect, a name that is taken, the proxy restarted, removal. `theirs` is a name somebody else made
/// a route for before.
fn the_life_of_a_route(proxy: &dyn Proxy, doors: Doors, container: &str, theirs: &str) {
    let through = |name: &str, path: &str| {
        let (status, _, body) = doors.http(name, path);
        // the web server says which request it got
        (status, body.lines().find(|l| l.starts_with("GET ")).unwrap_or_default().to_string())
    };
    // ---- a name somebody else answers is said, and not touched
    let before = doors.http(theirs, "/");
    assert_eq!(before.0, 200);
    match proxy.put(&route(theirs, web())) {
        Err(Error::Taken { host, .. }) => assert_eq!(host, theirs),
        other => panic!("{other:?}"),
    }
    assert!(matches!(proxy.remove(theirs), Ok(SAME)));
    assert_eq!(doors.http(theirs, "/").0, 200);
    // ---- put: in force when it returns, and nothing to do the second time
    let app = route("app.test", web());
    assert_eq!(proxy.put(&app).unwrap(), DONE);
    assert_eq!(through("app.test", "/some/page?x=1"), (200, "GET /some/page?x=1 HTTP/1.1".to_string()));
    assert_eq!(proxy.put(&app).unwrap(), SAME);
    // ---- changed: paths that are refused, in every spelling
    let refusing = Route { paths: Paths::Refuse(vec!["/pg".into(), "/admin.php".into()]), ..app.clone() };
    assert_eq!(proxy.put(&refusing).unwrap(), DONE);
    for path in REFUSED.iter().chain(["/pg%00", "/pg%3b/"].iter()) {
        let (status, got) = through("app.test", path);
        assert!(refused(status, path) && got.is_empty(), "{path}: HTTP {status}, the web server got {got:?}");
    }
    for path in ["/", "/pgx", "/ok/pg/", "/ok?x=/pg/&y=1", "/admin-php"] {
        assert_eq!(through("app.test", path), (200, format!("GET {path} HTTP/1.1")), "{path}");
    }
    assert_eq!(proxy.put(&refusing).unwrap(), SAME);
    // ---- changed again: only these paths, which is a protection
    let only = Route { paths: Paths::Only(vec!["/rest".into(), "/auth/v1".into()]), ..app.clone() };
    assert_eq!(proxy.put(&only).unwrap(), DONE);
    for path in ["/rest", "/rest/", "/rest/v1/items?select=*", "/auth/v1/token"] {
        assert_eq!(through("app.test", path), (200, format!("GET {path} HTTP/1.1")), "{path}");
    }
    for path in [
        "/",
        "/index.html",
        "/restx",
        "/REST/",
        "/auth/",
        "/auth/v2",
        "/pg/",
        "/rest/../pg/",
        "/rest/%2e%2e/pg/",
        "/rest/..%2fpg/",
        "/rest%2f..%2fpg/",
        "/rest/..;/pg/",
        "/rest\\..\\pg/",
        "/rest;/../pg",
        "/x/../pg/rest",
    ] {
        let (status, got) = through("app.test", path);
        assert!(status == 403 && got.is_empty(), "{path}: HTTP {status}, the web server got {got:?}");
    }
    // ---- a redirect instead of a target
    let old = route("old.test", To::Redirect("https://new.example.com/start".into()));
    assert_eq!(proxy.put(&old).unwrap(), DONE);
    let (status, location, _) = doors.http("old.test", "/any/page");
    assert_eq!((status, location.as_str()), (302, "https://new.example.com/start"));
    // ---- whose each name is
    let names = proxy.list().unwrap();
    let owner = |host: &str| names.iter().find(|n| n.host == host).map(|n| n.owner.clone());
    assert_eq!(owner("app.test"), Some(Owner::Moi("it:app.test".into())));
    assert_eq!(owner("old.test"), Some(Owner::Moi("it:old.test".into())));
    assert_eq!(owner(theirs), Some(Owner::Other));
    // ---- the proxy restarted: the routes are there, and nothing is to do
    docker(&["restart", container]);
    until("the proxy answers again", || through("app.test", "/rest").0 == 200 && proxy.list().is_ok());
    assert_eq!(through("app.test", "/pg/").0, 403);
    assert_eq!(doors.http("old.test", "/").0, 302);
    assert_eq!(proxy.put(&only).unwrap(), SAME);
    assert_eq!(proxy.put(&old).unwrap(), SAME);
    // ---- removed: the proxy no longer sends the name to the web server, and theirs is as it was
    assert_eq!(proxy.remove("app.test").unwrap(), DONE);
    assert_eq!(proxy.remove("old.test").unwrap(), DONE);
    assert_eq!(proxy.remove("old.test").unwrap(), SAME);
    assert_eq!(through("app.test", "/rest").1, "");
    assert_ne!(doors.http("old.test", "/").0, 302);
    assert_eq!(doors.http(theirs, "/").0, before.0);
    assert!(proxy.list().unwrap().iter().all(|n| n.owner == Owner::Other));
}

const TRAEFIK: Doors = Doors { http: 8480, https: 8443 };
/// Two tests write into the first Traefik's directory: one at a time.
static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
const TRAEFIK_HTTPS: Doors = Doors { http: 8481, https: 8444 };
const NPM: Doors = Doors { http: 8580, https: 8543 };

/// A router a person wrote into a file of their own.
fn hand_made(dynamic: &Path, name: &str) {
    let text = format!(
        "http:\n  routers:\n    theirs:\n      rule: Host(`{name}`)\n      service: theirs\n  services:\n    theirs:\n      loadBalancer:\n        servers:\n          - url: http://{WEB}:80\n"
    );
    std::fs::write(dynamic.join("theirs.yml"), text).unwrap();
}

#[test]
#[ignore = "needs MOI_IT services (Traefik 3 on port 8480 with its directory under MOI_IT_PROXY_DIR)"]
fn the_life_of_a_route_in_a_real_traefik() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (host, docker, dynamic) = traefik_at("traefik", TRAEFIK);
    hand_made(&dynamic, "theirs.test");
    until("Traefik has read the hand-made file", || TRAEFIK.http("theirs.test", "/").0 == 200);
    let found = proxy::find(&host, &docker);
    assert_eq!(
        (found[0].kind, found[0].container.as_str(), &found[0].write),
        (Kind::Traefik, "moi-it-traefik", &Write::Ready)
    );
    let traefik = proxy::open(&host, &docker, Kind::Traefik, None).unwrap();
    the_life_of_a_route(traefik.as_ref(), TRAEFIK, "moi-it-traefik", "theirs.test");
    // moi's file went with its last route
    assert!(!dynamic.join(FILE).exists());
}

#[test]
#[ignore = "needs MOI_IT services (Traefik 3 on ports 8480 and 8443 with its directory under MOI_IT_PROXY_DIR)"]
fn a_refusal_holds_over_https_too_and_a_broken_file_of_somebody_else_s_is_named_and_repaired() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (host, docker, dynamic) = traefik_at("traefik", TRAEFIK);
    let traefik = proxy::open(&host, &docker, Kind::Traefik, None).unwrap();
    // ---- both schemes: asked over each by moi, and refused over each
    let both = Route {
        scheme: Scheme::Both,
        paths: Paths::Refuse(vec!["/pg".into(), "/admin.php".into()]),
        ..route("both.test", web())
    };
    assert_eq!(traefik.put(&both).unwrap(), DONE);
    for path in REFUSED {
        assert_eq!(TRAEFIK.http("both.test", path).0, 403, "http {path}");
        assert_eq!(TRAEFIK.https("both.test", path).0, 403, "https {path}");
    }
    assert_eq!((TRAEFIK.http("both.test", "/").0, TRAEFIK.https("both.test", "/").0), (200, 200));
    // HTTPS only: plain HTTP is not answered and not redirected
    let secure = Route { scheme: Scheme::Https, ..route("secure.test", web()) };
    assert_eq!(traefik.put(&secure).unwrap(), DONE);
    assert_eq!((TRAEFIK.http("secure.test", "/").0, TRAEFIK.https("secure.test", "/").0), (404, 200));
    // ---- what Dokploy writes for an application without a domain stops every reload
    let dokploy = dynamic.join("blog-x1y2z3.yml");
    std::fs::write(&dokploy, "http:\n  routers: {}\n  services: {}\n").unwrap();
    let applied = traefik.put(&route("late.test", web())).unwrap();
    assert_eq!((applied.changed, applied.in_force), (true, false), "{applied:?}");
    let why = applied.why_not.unwrap();
    assert!(why.starts_with(&format!("Traefik reloads nothing because of {DYNAMIC}/blog-x1y2z3.yml: ")), "{why}");
    // what was in force stays in force
    assert_eq!((TRAEFIK.http("both.test", "/").0, TRAEFIK.http("late.test", "/").0), (200, 404));
    let broken = traefik::broken(host.as_ref(), &docker);
    assert_eq!(broken.len(), 1, "{broken:?}");
    assert!(traefik::repair(host.as_ref(), &broken[0].file, Path::new("/var/lib/moi/archive/proxy")).unwrap());
    assert_eq!(std::fs::read_to_string(&dokploy).unwrap(), "");
    // nothing to write any more: the file was right, and is in force now
    until("Traefik reloads after the repair", || TRAEFIK.http("late.test", "/").0 == 200);
    assert_eq!(traefik.put(&route("late.test", web())).unwrap(), SAME);
    for name in ["both.test", "secure.test", "late.test"] {
        assert_eq!(traefik.remove(name).unwrap(), DONE);
    }
    std::fs::remove_file(&dokploy).unwrap();
    std::fs::remove_dir_all(proxy_dir().join("traefik/var")).unwrap();
}

#[test]
#[ignore = "needs MOI_IT services (a Traefik 3 that redirects all plain HTTP, on ports 8481 and 8444)"]
fn a_tunnel_reaches_a_proxy_that_redirects_all_http_over_https_and_not_in_circles() {
    let (host, docker, _) = traefik_at("traefik-https", TRAEFIK_HTTPS);
    let traefik = proxy::open(&host, &docker, Kind::Traefik, None).unwrap();
    // a name for plain HTTP cannot be answered by this Traefik at all: said, nothing written
    match traefik.put(&route("lan.test", web())) {
        Err(Error::Missing(why)) => {
            assert!(why.contains("redirects everything on its entry point web to websecure"), "{why}")
        }
        other => panic!("{other:?}"),
    }
    let public = Route { scheme: Scheme::Https, ..route("public.test", web()) };
    assert_eq!(traefik.put(&public).unwrap(), DONE);
    // a tunnel that speaks HTTP to the proxy is sent to the address the visitor is already at: the
    // visitor's browser asks the tunnel again, and again, whatever the tunnel says of the scheme
    let location = |args: &[&str]| curl(&[args, &["-H", "Host: public.test", "http://127.0.0.1:8481/page"]].concat());
    for said in [&[][..], &["-H", "X-Forwarded-Proto: https"][..]] {
        let (status, to, _) = location(said);
        assert_eq!((status, to.as_str()), (301, "https://public.test/page"));
    }
    // a tunnel that speaks HTTPS to the proxy and asks for the name gets the site
    let (status, _, body) = TRAEFIK_HTTPS.https("public.test", "/page");
    assert_eq!(status, 200);
    assert!(body.contains("GET /page HTTP/1.1"), "{body}");
    assert_eq!(traefik.remove("public.test").unwrap(), DONE);
}

#[test]
#[ignore = "needs MOI_IT services (Traefik 3 on port 8443)"]
fn a_proxy_on_this_machine_is_asked_over_tls_for_a_name_without_trusting_its_certificate() {
    // the real handshake of moi's own client, with the certificate Traefik makes up for itself
    let host: Arc<dyn Host> = Arc::new(RealHost::new());
    let client = Client::new(host).with_timeout(Duration::from_secs(10));
    let url = format!("https://127.0.0.1:{}/", TRAEFIK.https);
    let answer = client.clone().unverified().send_as("GET", &url, Some("nobody.test"), &[], None).unwrap();
    assert_eq!(answer.status, 404);
    // and everywhere else the certificate is checked
    assert!(client.send_as("GET", &url, Some("nobody.test"), &[], None).is_err());
}

/// One request to the real Nginx Proxy Manager's API, as a person's browser makes it.
fn npm_api(token: &str, method: &str, path: &str, body: Option<&Value>) -> Value {
    let url = format!("http://127.0.0.1:8581/api{path}");
    let text = body.map(Value::to_string).unwrap_or_default();
    let mut args = vec!["-X", method, "-H", "Content-Type: application/json"];
    let bearer = format!("Authorization: Bearer {token}");
    if !token.is_empty() {
        args.extend(["-H", &bearer]);
    }
    if body.is_some() {
        args.extend(["-d", &text]);
    }
    args.push(&url);
    serde_json::from_str(&curl(&args).2).unwrap_or(Value::Null)
}

#[test]
#[ignore = "needs MOI_IT services (Nginx Proxy Manager 2 on ports 8580 and 8581, MOI_IT_NPM_EMAIL and MOI_IT_NPM_PASSWORD)"]
fn the_life_of_a_route_in_a_real_nginx_proxy_manager() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let login = Login {
        email: std::env::var("MOI_IT_NPM_EMAIL").expect("MOI_IT_NPM_EMAIL"),
        password: std::env::var("MOI_IT_NPM_PASSWORD").expect("MOI_IT_NPM_PASSWORD"),
    };
    let root = common::scratch("proxy-it-npm");
    let (_, host, docker) = host_with(&root, &["moi-it-npm", WEB], Vec::new());
    let found = proxy::find(&host, &docker);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(found[0].write, Write::WithLogin { api: "http://127.0.0.1:8581".into() });
    // a wrong login is told apart from a server that does not answer
    let wrong = Login { email: login.email.clone(), password: "FAKE-wrong-password".into() };
    let open = |login: &Login| proxy::open(&host, &docker, Kind::NginxProxyManager, Some(login));
    assert!(matches!(open(&wrong), Err(Error::Login(_))));
    let npm = open(&login).unwrap();
    // an entry a person made, and whatever an earlier run left
    let token = npm_api("", "POST", "/tokens", Some(&json!({ "identity": login.email, "secret": login.password })));
    let token = token["token"].as_str().unwrap().to_string();
    for entry in npm_api(&token, "GET", "/nginx/proxy-hosts", None).as_array().unwrap() {
        npm_api(&token, "DELETE", &format!("/nginx/proxy-hosts/{}", entry["id"]), None);
    }
    let theirs =
        json!({ "domain_names": ["theirs.test"], "forward_scheme": "http", "forward_host": WEB, "forward_port": 80 });
    let theirs = npm_api(&token, "POST", "/nginx/proxy-hosts", Some(&theirs));
    assert!(theirs["id"].is_u64(), "{theirs}");
    until("nginx has the person's entry", || NPM.http("theirs.test", "/").2.contains("GET / HTTP/1.1"));
    the_life_of_a_route(npm.as_ref(), NPM, "moi-it-npm", "theirs.test");
    // ---- moi's mark is in a field that comes back when a person saves the entry in the page: the page
    // sends every field of the entry it was given
    assert_eq!(npm.put(&route("kept.test", web())).unwrap(), DONE);
    let entries = npm_api(&token, "GET", "/nginx/proxy-hosts", None);
    let mine = entries.as_array().unwrap().iter().find(|e| e["domain_names"][0] == "kept.test").unwrap();
    let mut saved = serde_json::Map::new();
    for field in [
        "domain_names",
        "forward_scheme",
        "forward_host",
        "forward_port",
        "access_list_id",
        "caching_enabled",
        "block_exploits",
        "allow_websocket_upgrade",
        "certificate_id",
        "ssl_forced",
        "http2_support",
        "hsts_enabled",
        "hsts_subdomains",
        "advanced_config",
        "meta",
    ] {
        saved.insert(field.into(), mine[field].clone());
    }
    saved.insert("locations".into(), json!([]));
    saved.insert("block_exploits".into(), json!(true));
    let after = npm_api(&token, "PUT", &format!("/nginx/proxy-hosts/{}", mine["id"]), Some(&Value::Object(saved)));
    assert_eq!(after["advanced_config"], mine["advanced_config"], "{after}");
    let names = npm.list().unwrap();
    assert_eq!(names.iter().find(|n| n.host == "kept.test").unwrap().owner, Owner::Moi("it:kept.test".into()));
    // and what the person switched on is put right again
    assert_eq!(npm.put(&route("kept.test", web())).unwrap(), DONE);
    assert_eq!(npm.remove("kept.test").unwrap(), DONE);
    npm_api(&token, "DELETE", &format!("/nginx/proxy-hosts/{}", theirs["id"]), None);
}

// ---- a public name of moi's (ARCHITECTURE.md § Routes): over HTTPS only, and in the place of a route
// of another's after the owner's yes

fn public_name(host: &str) -> Route {
    Route {
        host: host.into(),
        to: web(),
        scheme: Scheme::Https,
        paths: Paths::Refuse(vec!["/pg/".into()]),
        key: format!("public:{host}"),
    }
}

#[test]
#[ignore = "needs MOI_IT services (Traefik 3 on ports 8480 and 8443 with its directory under MOI_IT_PROXY_DIR)"]
fn moi_s_route_answers_in_the_place_of_another_s_in_a_real_traefik_and_only_over_https() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (host, docker, dynamic) = traefik_at("traefik", TRAEFIK);
    // somebody's router for the name, on both entry points, to a server that is not there
    let theirs = "http:\n  routers:\n    theirs:\n      rule: Host(`over.test`)\n      service: theirs\n    theirs-tls:\n      rule: Host(`over.test`)\n      service: theirs\n      tls: {}\n  services:\n    theirs:\n      loadBalancer:\n        servers:\n          - url: http://127.0.0.1:9\n";
    std::fs::write(dynamic.join("theirs.yml"), theirs).unwrap();
    until("Traefik has read the other file", || TRAEFIK.https("over.test", "/").0 == 502);
    let traefik = proxy::open(&host, &docker, Kind::Traefik, None).unwrap();
    let route = public_name("over.test");
    // without the owner's yes the name is theirs
    assert!(matches!(traefik.put(&route), Err(Error::Taken { .. })), "a name of another's was taken");
    let keep = common::scratch("proxy-it-over-traefik");
    assert_eq!(traefik.put_over(&route, &keep).unwrap(), DONE);
    // moi's router answers, the name in the handshake as the tunnel sends it; their file is as it was
    let (status, _, body) = TRAEFIK.https("over.test", "/");
    assert_eq!(status, 200, "{body}");
    assert!(body.contains("GET / HTTP/1.1"), "{body}");
    assert_eq!(std::fs::read_to_string(dynamic.join("theirs.yml")).unwrap(), theirs);
    assert!(refused(TRAEFIK.https("over.test", "/pg/x").0, "/pg/x"));
    // moi's own route never sends HTTP to HTTPS: over HTTP the name is still the other's
    let (status, location, _) = TRAEFIK.http("over.test", "/");
    assert_eq!((status, location.as_str()), (502, ""));
    assert_eq!(traefik.put_over(&route, &keep).unwrap(), SAME);
    // taken away, theirs answers again
    assert_eq!(traefik.remove("over.test").unwrap(), DONE);
    until("the other route answers again", || TRAEFIK.https("over.test", "/").0 == 502);
    std::fs::remove_file(dynamic.join("theirs.yml")).unwrap();
}

#[test]
#[ignore = "needs MOI_IT services (Nginx Proxy Manager 2 on ports 8580 and 8581, MOI_IT_NPM_EMAIL and MOI_IT_NPM_PASSWORD)"]
fn moi_s_route_replaces_another_s_entry_in_a_real_nginx_proxy_manager_and_keeps_a_copy() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let login = Login {
        email: std::env::var("MOI_IT_NPM_EMAIL").expect("MOI_IT_NPM_EMAIL"),
        password: std::env::var("MOI_IT_NPM_PASSWORD").expect("MOI_IT_NPM_PASSWORD"),
    };
    let root = common::scratch("proxy-it-npm-over");
    let (_, host, docker) = host_with(&root, &["moi-it-npm", WEB], Vec::new());
    let npm = proxy::open(&host, &docker, Kind::NginxProxyManager, Some(&login)).unwrap();
    let token = npm_api("", "POST", "/tokens", Some(&json!({ "identity": login.email, "secret": login.password })));
    let token = token["token"].as_str().unwrap().to_string();
    let theirs = json!({ "domain_names": ["over.test"], "forward_scheme": "http", "forward_host": "127.0.0.1", "forward_port": 9 });
    let theirs = npm_api(&token, "POST", "/nginx/proxy-hosts", Some(&theirs));
    assert!(theirs["id"].is_u64(), "{theirs}");
    until("nginx has the other entry", || NPM.http("over.test", "/").0 == 502);
    let route = Route { scheme: Scheme::Http, ..public_name("over.test") };
    assert!(matches!(npm.put(&route), Err(Error::Taken { .. })), "a name of another's was taken");
    let keep = Path::new("/var/lib/moi/archive/routes/it");
    assert_eq!(npm.put_over(&route, keep).unwrap(), DONE);
    let (status, _, body) = NPM.http("over.test", "/");
    assert_eq!(status, 200, "{body}");
    // the entry that was there is kept as the API gave it, and is gone from the proxy
    let kept = host.read_dir(keep).unwrap();
    assert_eq!(kept.len(), 1, "{kept:?}");
    let copy: Value = serde_json::from_str(&host.read_to_string(&keep.join(&kept[0])).unwrap()).unwrap();
    assert_eq!(
        (&copy["kind"], &copy["entry"]["id"], &copy["entry"]["forward_port"]),
        (&json!("proxy host"), &theirs["id"], &json!(9))
    );
    let now = npm_api(&token, "GET", "/nginx/proxy-hosts", None);
    assert!(now.as_array().unwrap().iter().all(|e| e["id"] != theirs["id"]), "{now}");
    assert_eq!(npm.remove("over.test").unwrap(), DONE);
}

// ---- the certificate for the names answered inside the house (ARCHITECTURE.md § The house): what a
// proxy shows for a name once moi put one in, asked with a client that trusts nothing else

/// A certificate for `name` that only this test trusts, made by openssl: where it is, and its parts.
fn made_certificate(dir: &Path, name: &str) -> (PathBuf, cestmoi::certificate::Certificate) {
    std::fs::create_dir_all(dir).unwrap();
    let (key, file) = (dir.join("key.pem"), dir.join("certificate.pem"));
    let made = Command::new("openssl")
        .args(["req", "-x509", "-newkey", "ec", "-pkeyopt", "ec_paramgen_curve:prime256v1", "-nodes", "-days", "2"])
        .args(["-subj", &format!("/CN={name}"), "-addext", &format!("subjectAltName=DNS:{name}")])
        .arg("-keyout")
        .arg(&key)
        .arg("-out")
        .arg(&file)
        .output()
        .unwrap();
    assert!(made.status.success(), "openssl: {}", String::from_utf8_lossy(&made.stderr));
    let chain = std::fs::read_to_string(&file).unwrap();
    let (_, not_after, names) = cestmoi::certificate::read(&chain).expect("openssl made a certificate");
    assert_eq!(names, [name]);
    let certificate =
        cestmoi::certificate::Certificate { names, chain, key: std::fs::read_to_string(&key).unwrap(), not_after };
    (file, certificate)
}

/// Whether the proxy shows, for the name, a certificate that a client trusting only `root` accepts.
fn trusted(doors: Doors, name: &str, root: &Path) -> bool {
    let port = doors.https;
    Command::new("curl")
        .args(["-s", "-o", "/dev/null", "--max-time", "10", "--cacert"])
        .arg(root)
        .args(["--resolve", &format!("{name}:{port}:127.0.0.1"), &format!("https://{name}:{port}/")])
        .status()
        .unwrap()
        .success()
}

#[test]
#[ignore = "needs MOI_IT services (Traefik 3 on ports 8480 and 8443 with its directory under MOI_IT_PROXY_DIR, openssl)"]
fn a_real_traefik_shows_moi_s_certificate_for_its_name_and_no_longer_once_it_is_removed() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let (host, docker, dynamic) = traefik_at("traefik", TRAEFIK);
    // a file about TLS that somebody else wrote
    let theirs = "tls:\n  options:\n    default:\n      minVersion: VersionTLS12\n";
    std::fs::write(dynamic.join("tls.yml"), theirs).unwrap();
    let traefik = proxy::open(&host, &docker, Kind::Traefik, None).unwrap();
    let name = "video.example.com";
    let (root, certificate) = made_certificate(&common::scratch("proxy-it-traefik-certificate"), name);
    let route = Route { paths: Paths::All, ..public_name(name) };
    assert_eq!(traefik.put(&route).unwrap(), DONE);
    assert!(!trusted(TRAEFIK, name, &root), "Traefik's own certificate is one nobody trusts");
    let place = traefik.certificate_put(&certificate).unwrap();
    until("Traefik shows moi's certificate", || trusted(TRAEFIK, name, &root));
    // the key is for root only, and a renewal goes into the same place
    let key = host.metadata(&Path::new(DYNAMIC).join("moi-certificate.key")).unwrap();
    assert_eq!(key.mode & 0o777, 0o600);
    assert_eq!(traefik.certificate_put(&certificate).unwrap(), place);
    assert!(trusted(TRAEFIK, name, &root));
    traefik.certificate_remove(&place).unwrap();
    until("Traefik shows its own certificate again", || !trusted(TRAEFIK, name, &root));
    let left: Vec<String> =
        std::fs::read_dir(&dynamic).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect();
    assert!(!left.iter().any(|file| file.starts_with("moi-certificate")), "{left:?}");
    assert_eq!(std::fs::read_to_string(dynamic.join("tls.yml")).unwrap(), theirs);
    assert_eq!(traefik.remove(name).unwrap(), DONE);
}

#[test]
#[ignore = "needs MOI_IT services (Nginx Proxy Manager 2 on ports 8543 and 8581, MOI_IT_NPM_EMAIL and MOI_IT_NPM_PASSWORD, openssl)"]
fn a_real_nginx_proxy_manager_shows_moi_s_certificate_and_a_renewed_one_takes_its_place() {
    let _alone = ONE_AT_A_TIME.lock().unwrap_or_else(PoisonError::into_inner);
    let login = Login {
        email: std::env::var("MOI_IT_NPM_EMAIL").expect("MOI_IT_NPM_EMAIL"),
        password: std::env::var("MOI_IT_NPM_PASSWORD").expect("MOI_IT_NPM_PASSWORD"),
    };
    let root = common::scratch("proxy-it-npm-certificate");
    let (_, host, docker) = host_with(&root, &["moi-it-npm", WEB], vec![NPM.https]);
    let npm = proxy::open(&host, &docker, Kind::NginxProxyManager, Some(&login)).unwrap();
    let token = npm_api("", "POST", "/tokens", Some(&json!({ "identity": login.email, "secret": login.password })));
    let token = token["token"].as_str().unwrap().to_string();
    let mine = |token: &str| -> Vec<u64> {
        let all = npm_api(token, "GET", "/nginx/certificates", None);
        let moi = |c: &&Value| c["nice_name"].as_str().is_some_and(|name| name.starts_with("moi: "));
        all.as_array().unwrap().iter().filter(moi).filter_map(|c| c["id"].as_u64()).collect()
    };
    let name = "video.example.com";
    let (trust, certificate) = made_certificate(&root.join("made"), name);
    let route = Route { paths: Paths::All, ..public_name(name) };
    // without a certificate for the name there is nothing to serve it with over HTTPS
    assert!(matches!(npm.put(&route), Err(Error::Missing(_))));
    let first = npm.certificate_put(&certificate).unwrap();
    assert_eq!(mine(&token), [first.parse::<u64>().unwrap()]);
    assert_eq!(npm.put(&route).unwrap(), DONE);
    until("nginx shows moi's certificate", || trusted(NPM, name, &trust));
    // a renewed one is a new entry; the route moves to it, and the old one goes
    let second = npm.certificate_put(&certificate).unwrap();
    assert_ne!(second, first);
    assert_eq!(npm.put(&route).unwrap(), DONE);
    npm.certificate_remove(&first).unwrap();
    assert_eq!(mine(&token), [second.parse::<u64>().unwrap()]);
    assert!(trusted(NPM, name, &trust));
    // while the name is served with it and has no other, it stays, and that is said
    let refused = npm.certificate_remove(&second).unwrap_err();
    assert!(refused.to_string().contains(name), "{refused}");
    assert_eq!(mine(&token).len(), 1);
    assert_eq!(npm.remove(name).unwrap(), DONE);
    npm.certificate_remove(&second).unwrap();
    assert_eq!(mine(&token), Vec::<u64>::new());
    // one that is not there, and one that is not moi's, are no error and are not touched
    npm.certificate_remove(&second).unwrap();
}
