//! moi's app: the state its pages are drawn from, what its buttons do, who may use it, what rings.
//! ARCHITECTURE.md § The app. The server is `connector::server`, on the atlas fixture.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{BufRead, BufReader, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cestmoi::app::{acts, alerts, apps, devices, metrics, push};
use cestmoi::host::Host;
use cestmoi::mcp::serve::{Answers, Here};
use cestmoi::mcp::{app, b64};
use cestmoi::state::db::Db;
use serde_json::{Value, json};
use sha2::Digest;

use crate::connector::{ORIGIN, Phone, Server, granted, rings, server};

fn signed_in(test: &str, extra: &str) -> (Server, Phone) {
    let mut s = server(test, extra);
    let phone = Phone::new();
    s.first_passkey(&phone);
    (s, phone)
}

fn db(s: &Server) -> Db {
    cestmoi::state::StateDir::new("/var/lib/moi").open_db(s.cx.host.as_ref()).unwrap()
}

fn app_of(s: &Server, id: &str) -> Value {
    s.cx.live.stale(&[]);
    // the parts are read again behind the first answer
    for _ in 0..100 {
        s.json("/api/state");
        std::thread::sleep(Duration::from_millis(10));
        let state = s.json("/api/state");
        if let Some(a) = state["apps"].as_array().and_then(|all| all.iter().find(|a| a["id"] == id)) {
            return a.clone();
        }
    }
    panic!("no app {id}");
}

/// Wait for what goes on behind an answer.
fn soon(what: &str, is: impl Fn() -> bool) {
    for _ in 0..400 {
        if is() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("it never came to: {what}");
}

/// A request with a token, as an app that was let in sends it.
fn with_token(s: &Server, token: &str, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let auth = format!("Bearer {token}");
    let r = s.send(method, path, &[("authorization", &auth)], body.to_string().as_bytes());
    (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
}

// ------------------------------------------------------------------------------------- the state

#[test]
fn the_state_holds_what_the_pages_draw() {
    let (s, _) = signed_in("app-state", "");
    let d = s.json("/api/state");
    for part in
        ["pages", "host", "needs", "numbers", "apps", "lately", "mcp", "metrics", "secrets", "logs", "settings", "now"]
    {
        assert!(!d[part].is_null(), "no {part}: {d:#}");
    }
    let list = d["apps"].as_array().unwrap();
    assert!(list.len() > 3);
    for a in list {
        for key in ["id", "name", "order", "inks", "address", "who", "state", "day", "version", "no", "muted_until"] {
            assert!(!a[key].is_null(), "{} has no {key}: {a:#}", a["name"]);
        }
        assert_eq!(a["day"].as_array().unwrap().len(), 24);
    }
    // an app keeps its inks, and each has its own address
    let again = s.json("/api/state");
    let inks = |d: &Value| d["apps"].as_array().unwrap().iter().map(|a| a["inks"].clone()).collect::<Vec<_>>();
    assert_eq!(inks(&d), inks(&again));
    let mut ids: Vec<&str> = list.iter().map(|a| a["id"].as_str().unwrap()).collect();
    ids.sort_unstable();
    ids.dedup();
    assert_eq!(ids.len(), list.len());
}

/// No value of a secret is in the state, nor the keys to the backups by name.
#[test]
fn the_state_never_holds_a_secret() {
    let (s, _) = signed_in("app-secrets", "");
    let text = s.json("/api/state").to_string();
    let file = std::fs::read_to_string(crate::common::fixture_dir("atlas").join("root/etc/moi/secrets.toml")).unwrap();
    for (name, value) in file.lines().filter_map(|l| l.split_once(" = ")) {
        let value = value.trim_matches('"');
        if value.len() > 8 && !name.contains("username") {
            assert!(!text.contains(value), "{name} is in the state");
        }
    }
    assert!(!text.contains("restic") && text.contains("kuma_password"));
    // each is called what it is, once
    let list = s.json("/api/state")["secrets"]["list"].clone();
    let mut names: Vec<&str> = list.as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Sonarr") && names.contains(&"Uptime Kuma password"), "{names:?}");
    let all = names.len();
    names.sort_unstable();
    names.dedup();
    assert_eq!(names.len(), all, "{names:?}: {list:#}");
}

/// What the PRESENCE of a part says: without Beszel, AdGuard, a devbox or a backup there is no card.
#[test]
fn what_a_server_does_not_have_is_not_in_the_state() {
    let (s, _) = signed_in("app-absent", "");
    let d = s.json("/api/state");
    assert_eq!((&d["adguard"], &d["devbox"]), (&Value::Null, &Value::Null));
    assert_eq!(d["metrics"]["source"], "moi");
}

#[test]
fn an_app_that_shows_only_the_connector_has_no_other_page_or_button() {
    let (mut s, mut phone) = signed_in("app-only-mcp", "");
    let config = s.fixture.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let config = config.replace("[app]\nenabled = true", "[app]\nenabled = true\npages = \"mcp\"");
    s.fixture.write(Path::new("/etc/moi/moi.toml"), config.as_bytes(), 0o600).unwrap();
    let d = s.json("/api/state");
    assert_eq!((&d["pages"], &d["apps"]), (&json!("mcp"), &json!([])));
    for part in ["metrics", "backups", "adguard", "secrets", "logs", "devbox"] {
        assert!(d[part].is_null(), "{part} is told: {}", d[part]);
    }
    for (path, status) in [
        ("/", 200),
        ("/mcp-sessions", 200),
        ("/approve/x", 200),
        ("/settings", 200),
        ("/apps", 404),
        ("/server", 404),
        ("/server/secrets", 404),
        ("/terminal", 404),
    ] {
        assert_eq!(s.get(path).status, status, "{path}");
    }
    assert_eq!(s.json("/api/graph?metric=mem&range=24h")["ok"], false);
    for what in [
        "apps restart",
        "apps stop",
        "updates now",
        "backup",
        "undo",
        "secret show",
        "secret set",
        "devbox wake",
        "context share",
        "monitors mute",
        "answer",
        "log earlier",
    ] {
        let about = json!({ "app": "x", "id": "kuma_password", "code": "x", "yes": true });
        let (status, said) = s.act(Some(&mut phone), what, about);
        assert_eq!(status, 404, "{what}: {said}");
    }
}

#[test]
fn turned_off_nothing_answers_but_the_health_address() {
    let s = server("app-off", "");
    let config = s.fixture.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let config = config.replace("[app]\nenabled = true", "[app]\nenabled = false");
    s.fixture.write(Path::new("/etc/moi/moi.toml"), config.as_bytes(), 0o600).unwrap();
    for path in ["/", "/api/state", "/mcp", "/oauth/authorize", "/demo"] {
        assert_eq!(s.get(path).status, 404, "{path}");
    }
    assert_eq!(s.json("/health")["ok"], false);
}

/// A browser that is shown the demo stays in it, whatever address of the app it opens; what a chat or an
/// app calls does not change.
#[test]
fn the_demo_takes_the_app_s_own_addresses_with_it() {
    let (mut s, _) = signed_in("app-demo", "");
    let config = s.fixture.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let config = config.replace("[app]\nenabled = true", "[app]\nenabled = true\ndemo = true");
    s.fixture.write(Path::new("/etc/moi/moi.toml"), config.as_bytes(), 0o600).unwrap();
    assert_eq!(s.get("/apps/media").status, 200);
    let cookie = s.cookie.clone().unwrap();
    s.cookie = Some(format!("{cookie}; moi-demo=on"));
    for (path, to) in [("/", "/demo/"), ("/apps/media", "/demo/apps/media"), ("/approve/x", "/demo/approve/x")] {
        let r = s.get(path);
        assert_eq!((r.status, r.get("location")), (303, Some(to)), "{path}");
    }
    assert_eq!(s.get("/api/state").status, 200);
    assert_eq!(s.get("/health").status, 200);
}

// ------------------------------------------------------------------------------------ the buttons

/// The page and moi work out what a passkey is asked for each by itself: they must agree.
#[test]
fn what_is_sensitive_is_named_as_the_page_names_it() {
    let cases = [
        ("answer", json!({ "id": "unit:x", "yes": true }), Some("answer:unit:x")),
        ("answer", json!({ "id": "unit:x", "yes": false }), None),
        ("window more", json!({ "grant": "g1" }), Some("window more:g1")),
        ("window root", json!({ "grant": "g1", "hours": 4 }), Some("window root:g1:4")),
        ("secret show", json!({ "id": "kuma_password" }), Some("secret show:kuma_password")),
        ("secret set", json!({ "id": "kuma_password", "value": "x" }), Some("secret set:kuma_password")),
        ("undo", json!({ "code": "7f3a" }), Some("undo:7f3a")),
        ("approve", json!({ "id": "a1" }), Some("approve:a1")),
        ("passkey remove", json!({ "id": "k1" }), Some("passkey remove:k1")),
        ("pin set", json!({ "pin": "123456" }), Some("pin set")),
        ("pair", json!({ "id": "c1", "yes": true }), Some("pair:c1")),
        ("pair", json!({ "id": "c1", "yes": false }), None),
        ("apps restart", json!({ "app": "media" }), None),
        ("backup", json!({}), None),
        ("mcp revoke", json!({ "grant": "g1" }), None),
    ];
    for (what, about, purpose) in cases {
        assert_eq!(acts::sensitive(what, &about).as_deref(), purpose, "{what} {about}");
    }
}

/// The copied link is the one that was made, whole, and "Revoke" ends it by the id it came with.
#[test]
fn a_context_link_comes_back_whole_and_is_revoked_by_its_id() {
    let (mut s, _) = signed_in("app-context-link", "");
    let kept: Arc<Mutex<Vec<String>>> = Arc::default();
    let seen = Arc::clone(&kept);
    s.fixture.set_http_at(
        "FAKE-share-endpoint.r2.example.com:443",
        Arc::new(move |_, request| {
            let line = String::from_utf8_lossy(request).lines().next().unwrap_or_default().to_string();
            seen.lock().unwrap().push(line);
            b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()
        }),
    );
    let (status, made) = s.act(None, "context share", json!({}));
    assert_eq!(status, 200, "{made}");
    let link = made["link"].as_str().unwrap();
    let (place, signed) = link.split_once('?').unwrap();
    assert!(place.starts_with("https://FAKE-share-endpoint.r2.example.com/") && place.ends_with(".md"), "{link}");
    let signature = signed.split_once("X-Amz-Signature=").unwrap().1;
    assert!(signature.len() == 64 && signature.bytes().all(|b| b.is_ascii_hexdigit()), "{link}");
    assert!(!link.contains("***") && !link.contains('…'), "{link}");

    let (status, said) = s.act(None, "context share revoke", json!({ "id": made["id"] }));
    assert_eq!(status, 200, "{said}");
    let object = place.rsplit('/').next().unwrap();
    assert!(kept.lock().unwrap().iter().any(|l| l.starts_with("DELETE ") && l.contains(object)));
    assert!(cestmoi::context::share::open_links(&db(&s), 0).is_empty());
}

/// Claude takes a connector's address only with its scheme.
#[test]
fn the_connector_s_address_is_one_to_paste() {
    let (s, _) = signed_in("app-connector-address", "");
    assert_eq!(s.json("/api/state")["mcp"]["address"], format!("{ORIGIN}/mcp"));
}

/// Every sensitive button is refused by moi without the passkey, and with one asked for another thing.
#[test]
fn a_sensitive_button_is_refused_without_its_own_passkey() {
    let (mut s, mut phone) = signed_in("app-sensitive", "");
    for (what, about) in [
        ("answer", json!({ "id": "unit:x", "yes": true })),
        ("secret show", json!({ "id": "kuma_password" })),
        ("secret set", json!({ "id": "kuma_password", "value": "FAKEnew" })),
        ("undo", json!({ "code": "0000" })),
        ("passkey remove", json!({ "id": "x" })),
        ("pin set", json!({ "pin": "135790" })),
        ("pair", json!({ "id": "x", "yes": true })),
        ("window root", json!({ "grant": "x", "hours": 1 })),
        ("window more", json!({ "grant": "x" })),
    ] {
        let (status, said) = s.act(None, what, about.clone());
        assert_eq!(status, 403, "{what}: {said}");
        assert!(said.get("value").is_none());
        // a passkey's answer made for signing in, or for the same button on another thing
        for other in ["signin".to_string(), format!("{what}:something-else")] {
            let Ok(proof) = s.proof(&mut phone, &other) else { continue };
            let (status, said) = s.post("/api/act", &json!({ "what": what, "about": about, "proof": proof }));
            assert_eq!(status, 403, "{what} with {other}: {said}");
        }
    }
    assert_eq!(s.json("/api/state")["settings"]["pin"], false);
}

#[test]
fn a_secret_is_shown_after_the_passkey_and_that_is_written_down() {
    let (mut s, mut phone) = signed_in("app-show", "");
    let (status, said) = s.act(Some(&mut phone), "secret show", json!({ "id": "kuma_password" }));
    assert_eq!(status, 200, "{said}");
    let file = s.fixture.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    assert!(file.contains(said["value"].as_str().unwrap()));
    let log = s.moi(&["log"]);
    assert!(log.contains("the secret kuma_password") && log.contains("you, iPhone"), "{log}");
    assert!(!log.contains(said["value"].as_str().unwrap()));
    // the keys to the backups are on the recovery card only
    let backups = file.lines().find_map(|l| l.split_once(" = ").map(|(n, _)| n).filter(|n| n.contains("restic")));
    if let Some(name) = backups {
        assert_eq!(s.act(Some(&mut phone), "secret show", json!({ "id": name })).0, 409);
    }
}

#[test]
fn an_app_is_restarted_stopped_and_started_as_it_was() {
    let (mut s, _) = signed_in("app-restart", "");
    let docker =
        |s: &Server| s.fixture.docker_requests().into_iter().filter(|r| r.starts_with("POST")).collect::<Vec<_>>();
    let id = "bookorbit";
    assert_eq!(app_of(&s, id)["state"], "up");
    let (status, said) = s.act(None, "apps restart", json!({ "app": id }));
    assert_eq!(status, 200, "{said}");
    soon("a restart", || docker(&s).iter().any(|r| r == "POST /containers/bookorbit/restart"));
    soon("its line in the log", || s.moi(&["log"]).contains("restarted"));
    assert!(s.moi(&["log"]).contains("you, iPhone: moi apps"), "{}", s.moi(&["log"]));

    let policy = |s: &Server| {
        s.fixture
            .docker_sent()
            .into_iter()
            .filter(|(p, _)| p.contains("/bookorbit/update"))
            .map(|(_, b)| String::from_utf8(b).unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(s.act(None, "apps stop", json!({ "app": id })).0, 200);
    soon("the stop", || docker(&s).iter().any(|r| r == "POST /containers/bookorbit/stop"));
    soon("stopped on its card", || app_of(&s, id)["state"] == "stopped");
    // it stays off after a reboot too: its policy says so, and moi knows that it is meant to be off
    assert!(policy(&s)[0].contains(r#""Name":"no""#), "{:?}", policy(&s));
    assert!(apps::is_stopped(&db(&s), "bookorbit"));
    assert_eq!(s.act(None, "apps start", json!({ "app": id })).0, 200);
    soon("the start", || docker(&s).iter().any(|r| r == "POST /containers/bookorbit/start"));
    soon("up on its card", || app_of(&s, id)["state"] == "up");
    assert!(!policy(&s)[1].contains(r#""Name":"no""#), "its own policy is back: {:?}", policy(&s));
    assert!(!apps::is_stopped(&db(&s), "bookorbit"));
    let (status, said) = s.act(None, "apps restart", json!({ "app": "nobody" }));
    assert_eq!(status, 409);
    assert!(said["error"].as_str().unwrap().contains("no app here is called nobody"), "{said}");
}

/// An app's own database is part of it; what another container needs too, and the rest of a large
/// project, is not touched with it.
#[test]
fn only_what_belongs_to_an_app_is_part_of_it() {
    let (s, _) = signed_in("app-parts", "");
    let dir = crate::common::fixture_dir("atlas").join("docker/containers");
    let books = std::fs::read_dir(dir)
        .unwrap()
        .filter_map(|e| std::fs::read_to_string(e.unwrap().path().join("json.json")).ok())
        .filter_map(|t| serde_json::from_str::<Value>(&t).ok())
        .find(|c| c["Name"] == "/bookorbit")
        .unwrap();
    // the app itself as it is there, with three others of its project
    let list: Vec<Value> = [
        ("bookorbit", "books-db:service_healthy:false,cache:service_started:false"),
        ("books-db", ""),
        ("cache", ""),
        ("other", "cache:service_started:false"),
    ]
    .iter()
    .map(|(name, needs)| {
        let mut c = books.clone();
        if *name != "bookorbit" {
            c["Id"] = json!(format!("id-{name}"));
            c["Name"] = json!(format!("/{name}"));
            c["Config"]["Labels"]["com.docker.compose.service"] = json!(name);
            c["NetworkSettings"]["Networks"] = json!({});
        }
        c["Config"]["Labels"]["com.docker.compose.depends_on"] = json!(needs);
        c
    })
    .collect();
    let short =
        |c: &Value| json!({ "Id": c["Id"], "Names": [c["Name"]], "State": "running", "Labels": c["Config"]["Labels"] });
    let mut all: Vec<Value> = serde_json::from_str(
        &std::fs::read_to_string(crate::common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    all.retain(|c| c["Id"] != books["Id"]);
    all.extend(list.iter().map(short));
    s.fixture.set_docker("/containers/json", &json!(all).to_string());
    for c in &list {
        s.fixture.set_docker(&format!("/containers/{}/json", c["Id"].as_str().unwrap()), &c.to_string());
    }
    let loaded = cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap();
    let list = apps::list(&s.cx.host, &loaded, &db(&s)).unwrap();
    assert_eq!(list.iter().find(|a| a.id == "bookorbit").unwrap().parts, ["bookorbit", "books-db"]);
    assert_eq!(app_of(&s, "bookorbit")["containers"], 2);
}

/// What the user stopped stays off: a boot and a repair bring up what is left of its Compose project, and
/// the check of the services does not call it trouble. Started again by hand, it is an app like any other.
#[test]
fn nothing_of_moi_s_starts_what_the_user_stopped() {
    let (mut s, _) = signed_in("app-stays-off", "");
    assert_eq!(s.act(None, "apps stop", json!({ "app": "bookorbit" })).0, 200);
    soon("the stop", || apps::is_stopped(&db(&s), "bookorbit"));
    let docker = cestmoi::docker::Docker::new(Arc::clone(&s.cx.host));
    let books = docker.containers_inspect().unwrap().into_iter().find(|c| c["Name"] == "/bookorbit").unwrap();
    let dir = books["Config"]["Labels"]["com.docker.compose.project.working_dir"].as_str().unwrap().to_string();
    let service = books["Config"]["Labels"]["com.docker.compose.service"].as_str().unwrap().to_string();
    let only = apps::to_bring_up(&docker, &db(&s), &dir).unwrap();
    assert!(only.len() > 3 && !only.contains(&service), "{only:?}");
    assert_eq!(apps::to_bring_up(&docker, &db(&s), "/opt/elsewhere").unwrap(), Vec::<String>::new());
    let healer = cestmoi::heal::Healer {
        host: Arc::clone(&s.cx.host),
        docker,
        state: cestmoi::state::StateDir::new("/var/lib/moi"),
        act: true,
    };
    let line = format!("docker compose --project-directory {dir} up -d {}", only.join(" "));
    s.fixture.add_command(&line, 0, "");
    healer.compose_up(&dir, "a test", "none").unwrap();
    assert!(s.fixture.commands_run().contains(&line));
    // started by hand since: it is no longer off
    let id = books["Id"].as_str().unwrap();
    let mut again = books.clone();
    again["State"]["Running"] = json!(true);
    again["State"]["StartedAt"] = json!("2027-01-01T00:00:00Z");
    s.fixture.set_docker(&format!("/containers/{id}/json"), &again.to_string());
    soon("up again", || app_of(&s, "bookorbit")["state"] != "stopped");
    assert!(!apps::is_stopped(&db(&s), "bookorbit"));
}

#[test]
fn a_mute_ends_by_its_time_or_with_the_app() {
    let (mut s, _) = signed_in("app-mute", "");
    let now = cestmoi::host::unix_seconds(s.cx.host.now());
    for (how, until) in [("1h", now + 3600), ("up", 0)] {
        assert_eq!(s.act(None, "monitors mute", json!({ "app": "bookorbit", "for": how })).0, 200);
        soon(how, || apps::mutes(&db(&s)).get("bookorbit") == Some(&until));
        assert!(apps::is_muted(&db(&s), "bookorbit", now));
    }
    assert_eq!(s.act(None, "monitors mute", json!({ "app": "bookorbit", "for": "off" })).0, 200);
    soon("it rings again", || apps::mutes(&db(&s)).is_empty());
    s.act(None, "monitors mute", json!({ "app": "bookorbit", "for": "morning" }));
    soon("until the morning", || !apps::mutes(&db(&s)).is_empty());
    let until = apps::mutes(&db(&s))["bookorbit"];
    let local = cestmoi::daemon::zone::load(s.cx.host.as_ref()).to_local(until);
    assert_eq!(local.rem_euclid(86_400), 8 * 3600);
    assert!((4 * 3600..=28 * 3600).contains(&(until - now)), "{}", until - now);
}

#[test]
fn what_goes_wrong_later_is_told_to_the_device_that_asked() {
    let (s, _) = signed_in("app-trouble", "");
    // the act answered; what fails after that comes over the stream
    let (out, reader) = stream(&s);
    let lines = Arc::new(Mutex::new(String::new()));
    let kept = Arc::clone(&lines);
    std::thread::spawn(move || {
        for line in BufReader::new(reader).lines().map_while(Result::ok) {
            kept.lock().unwrap().push_str(&format!("{line}\n"));
        }
    });
    soon("the state", || lines.lock().unwrap().contains("event: state"));
    let session = devices::sessions(&db(&s))[0].hash.clone();
    s.cx.live.trouble("somebody else", "not for you");
    s.cx.live.trouble(&session, "Docker did not stop it");
    soon("the trouble", || lines.lock().unwrap().contains("Docker did not stop it"));
    assert!(!lines.lock().unwrap().contains("not for you"));
    drop(out);
}

// ------------------------------------------------------------------------------------- the stream

type Pipe = (std::os::unix::net::UnixStream, std::os::unix::net::UnixStream);

/// The stream of the signed-in browser, poured into a pipe: what keeps it open, and what it says.
fn stream(s: &Server) -> Pipe {
    let (mut write, read) = std::os::unix::net::UnixStream::pair().unwrap();
    let keep = write.try_clone().unwrap();
    let req = cestmoi::mcp::http::Request {
        method: "GET".into(),
        path: "/api/live".into(),
        headers: vec![("cookie".into(), s.cookie.clone().unwrap())],
        ..Default::default()
    };
    let here = Here(s.cx.clone());
    assert_eq!(here.answer(&req).get("content-type"), Some("text/event-stream"));
    std::thread::spawn(move || here.pour(&req, &mut write));
    (keep, read)
}

#[test]
fn the_stream_sends_what_changed_and_ends_with_the_sign_in() {
    let (mut s, _) = signed_in("app-stream", "");
    let (_keep, read) = stream(&s);
    let mut lines = BufReader::new(read).lines().map_while(Result::ok);
    let next = |lines: &mut dyn Iterator<Item = String>, name: &str| -> Value {
        while let Some(line) = lines.next() {
            if line == format!("event: {name}") {
                let data = lines.next().unwrap();
                return serde_json::from_str(data.strip_prefix("data: ").unwrap()).unwrap();
            }
        }
        panic!("the stream ended before {name}");
    };
    assert_eq!(next(&mut lines, "state")["settings"]["pin"], false);
    let numbers = next(&mut lines, "numbers");
    assert!(numbers["mem"].is_f64() && numbers["now"].is_i64(), "{numbers}");
    // a change reaches the page by itself
    cestmoi::mcp::auth::set_pin(s.cx.host.as_ref(), &db(&s), "246810").unwrap();
    s.cx.live.stir();
    while next(&mut lines, "state")["settings"]["pin"] != true {}
    // one that the state does not hold is said too: an approval that is open asks for itself again
    s.cx.live.stir();
    next(&mut lines, "moved");
    // signed out: the stream says so and is over
    assert_eq!(s.post("/api/signout", &json!({})).0, 200);
    assert_eq!(next(&mut lines, "signin"), json!({}));
    assert_eq!(s.get("/api/state").status, 401);
}

/// Through moi-app: its own files, the daemon's answers and the stream over real sockets, and what it says
/// when moi has stopped.
#[test]
fn moi_app_hands_everything_to_the_daemon_and_says_when_it_stopped() {
    let (s, _) = signed_in("app-front", "");
    let listener = s.cx.host.listen_unix(Path::new(cestmoi::mcp::serve::SOCKET), 0o660).unwrap();
    let cx = s.cx.clone();
    std::thread::spawn(move || cestmoi::mcp::serve::daemon(listener, Arc::new(Here(cx))));
    // a port that is free
    let at = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let front = s.cx.host.listen_tcp(&at).unwrap();
    let host = s.cx.host.clone();
    std::thread::spawn(move || cestmoi::mcp::serve::http(front, Arc::new(cestmoi::mcp::serve::Forward(host))));
    let ask = |path: &str, more: &str| -> std::net::TcpStream {
        let mut c = std::net::TcpStream::connect(&at).unwrap();
        c.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
        write!(c, "GET {path} HTTP/1.1\r\nhost: moi.example.com\r\nconnection: close\r\n{more}\r\n").unwrap();
        c
    };
    let whole = |mut c: std::net::TcpStream| {
        let mut out = Vec::new();
        c.read_to_end(&mut out).unwrap();
        String::from_utf8_lossy(&out).into_owned()
    };
    let cookie = format!("cookie: {}\r\n", s.cookie.as_ref().unwrap());
    assert!(whole(ask("/", "")).contains("<title>moi</title>"));
    assert!(whole(ask("/api/state", "")).starts_with("HTTP/1.1 401"));
    assert!(whole(ask("/api/state", &cookie)).contains("\"pages\":\"all\""));
    // the stream comes in pieces, as it is written
    let mut live = BufReader::new(ask("/api/live", &cookie));
    let mut head = String::new();
    while live.read_line(&mut head).unwrap() > 2 {}
    assert!(head.contains("transfer-encoding: chunked") && head.contains("text/event-stream"), "{head}");
    let mut seen = String::new();
    while !seen.contains("event: numbers") {
        live.read_line(&mut seen).unwrap();
    }
    assert!(seen.contains("event: state"));
    drop(live);
    // moi stopped: its socket is gone. The pages still open, and are told
    s.fixture.remove_file(Path::new(cestmoi::mcp::serve::SOCKET)).unwrap();
    let state = whole(ask("/api/state", &cookie));
    assert!(state.starts_with("HTTP/1.1 502") && state.contains("\"stopped\":true"), "{state}");
    assert!(whole(ask("/server", &cookie)).contains("<title>moi</title>"));
}

// ------------------------------------------------------------------------------------- getting in

#[test]
fn a_device_stays_signed_in_until_it_was_not_used_for_30_days() {
    let (mut s, mut phone) = signed_in("app-sessions", "");
    for _ in 0..3 {
        s.fixture.advance(Duration::from_secs(29 * 86_400));
        let r = s.get("/api/state");
        assert_eq!(r.status, 200);
        assert!(r.get("set-cookie").unwrap().contains("Max-Age=2592000"), "it gets its whole time again");
    }
    s.fixture.advance(Duration::from_secs(31 * 86_400));
    let r = s.get("/api/state");
    let said: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!((r.status, &said["signin"], &said["again"]), (401, &json!(true), &json!(true)));
    assert_eq!(s.sign(&mut phone, "signin", json!({})).0, 200);
    assert_eq!(s.get("/api/state").status, 200);
}

#[test]
fn a_passkey_that_is_removed_signs_its_devices_out() {
    let (mut s, mut phone) = signed_in("app-passkeys", "");
    let first = s.cookie.clone();
    // the only one stays
    let id = s.json("/api/state")["settings"]["passkeys"][0]["id"].as_str().unwrap().to_string();
    assert_eq!(s.act(Some(&mut phone), "passkey remove", json!({ "id": id })).0, 409);
    // another device, let in with the link of the terminal
    s.cookie = None;
    let other = Phone::new();
    s.first_passkey(&other);
    let second = s.cookie.clone();
    s.cookie = first;
    let keys = s.json("/api/state")["settings"]["passkeys"].clone();
    let gone = keys.as_array().unwrap().iter().find(|k| k["id"] != json!(id)).unwrap()["id"].clone();
    assert_eq!(s.act(Some(&mut phone), "passkey remove", json!({ "id": gone })).0, 200);
    s.cookie = second;
    assert_eq!(s.get("/api/state").status, 401);
}

fn asks_to_come_in(s: &Server) -> (String, String) {
    let verifier = b64::url(&[5u8; 32]);
    let challenge = b64::url(&sha2::Sha256::digest(verifier.as_bytes()));
    let r = s.json(&format!("/api/pairing?name=moi%20for%20iPhone&challenge={challenge}"));
    assert_eq!((&r["state"], &r["name"]), (&json!("asks"), &json!("moi for iPhone")), "{r}");
    let signs: Vec<&str> = r["signs"].as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect();
    assert_eq!(signs, devices::signs(&challenge));
    (verifier, challenge)
}

#[test]
fn an_app_is_let_in_once_by_its_signs_and_its_token_opens_nothing_else() {
    let (mut s, mut phone) = signed_in("app-pair", "");
    let (verifier, challenge) = asks_to_come_in(&s);
    let fetch = |s: &mut Server| s.post("/api/v1/pair", &json!({ "verifier": verifier }));
    // nothing before the yes, and no yes without the passkey
    assert_eq!(fetch(&mut s).0, 202);
    assert_eq!(s.act(None, "pair", json!({ "id": challenge, "yes": true })).0, 403);
    assert_eq!(fetch(&mut s).0, 202);
    assert_eq!(s.act(Some(&mut phone), "pair", json!({ "id": challenge, "yes": true })).0, 200);
    // somebody else's word is worth nothing; the app's own is, once
    assert_eq!(s.post("/api/v1/pair", &json!({ "verifier": b64::url(&[6u8; 32]) })).0, 403);
    let (status, said) = fetch(&mut s);
    assert_eq!(status, 200, "{said}");
    let token = said["token"].as_str().unwrap().to_string();
    assert_eq!(fetch(&mut s).0, 403);
    // it sees what the app sees, and does what needs no passkey
    let (status, state) = with_token(&s, &token, "GET", "/api/v1/state", &Value::Null);
    assert_eq!((status, &state["settings"]["apps"][0]["name"]), (200, &json!("moi for iPhone")));
    let mute = json!({ "what": "monitors mute", "about": { "app": "bookorbit", "for": "1h" } });
    assert_eq!(with_token(&s, &token, "POST", "/api/v1/act", &mute).0, 200);
    soon("its name in the log", || s.moi(&["log"]).contains("you, moi for iPhone"));
    // what is sensitive is refused, however it is said
    for proof in [Value::Null, json!({ "pin": true })] {
        let show = json!({ "what": "secret show", "about": { "id": "kuma_password" }, "proof": proof });
        let (status, said) = with_token(&s, &token, "POST", "/api/v1/act", &show);
        assert_eq!(status, 403, "{said}");
        assert!(said.get("value").is_none());
    }
    // the token is no cookie, no grant of the connector, and opens no page's own way in
    let auth = format!("Bearer {token}");
    let cookie = s.cookie.take();
    assert_eq!(s.send("GET", "/api/state", &[("authorization", &auth)], b"").status, 401);
    assert_eq!(
        s.send("POST", "/mcp", &[("authorization", &auth)], br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#).status,
        401
    );
    // and the cookie is no token
    s.cookie = cookie;
    assert_eq!(s.get("/api/v1/state").status, 401);
    // taken away, it is over at once
    let id = state["settings"]["apps"][0]["id"].clone();
    assert_eq!(s.act(None, "app remove", json!({ "id": id })).0, 200);
    assert_eq!(with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).0, 401);
}

#[test]
fn an_app_that_is_refused_or_too_late_gets_nothing() {
    let (mut s, mut phone) = signed_in("app-pair-no", "");
    let (verifier, challenge) = asks_to_come_in(&s);
    assert_eq!(s.act(None, "pair", json!({ "id": challenge, "yes": false })).0, 200);
    assert_eq!(s.post("/api/v1/pair", &json!({ "verifier": verifier })).0, 403);
    // answered is answered
    assert_eq!(s.act(Some(&mut phone), "pair", json!({ "id": challenge, "yes": true })).0, 409);
    s.fixture.advance(Duration::from_secs(700));
    let (verifier, challenge) = asks_to_come_in(&s);
    s.fixture.advance(Duration::from_secs(700));
    assert_eq!(s.act(Some(&mut phone), "pair", json!({ "id": challenge, "yes": true })).0, 409);
    assert_eq!(s.post("/api/v1/pair", &json!({ "verifier": verifier })).0, 403);
    for bad in ["", "short", "a+b/c=====================================xx"] {
        assert_eq!(s.json(&format!("/api/pairing?name=x&challenge={bad}"))["ok"], false, "{bad}");
    }
}

/// A session of the connector is not the user: none of its tokens opens the app.
#[test]
fn a_chat_s_token_does_not_open_the_app() {
    let (mut s, mut phone) = signed_in("app-chat", "");
    let app = granted(&mut s, &mut phone, "exec");
    s.cookie = None;
    for path in ["/api/state", "/api/v1/state", "/api/v1/live", "/api/v1/approval/x"] {
        let auth = format!("Bearer {}", app.access);
        assert_eq!(s.send("GET", path, &[("authorization", &auth)], b"").status, 401, "{path}");
    }
}

// ----------------------------------------------------------------------------------------- pushes

/// What moi seals, the browser it was sealed for opens (RFC 8291), and nobody else.
#[test]
fn a_push_is_read_by_its_device_only() {
    let rng = ring::rand::SystemRandom::new();
    let mine = ring::agreement::EphemeralPrivateKey::generate(&ring::agreement::ECDH_P256, &rng).unwrap();
    let public = mine.compute_public_key().unwrap();
    let auth = [9u8; 16];
    let sealed = push::seal(b"Media is down", &b64::url(public.as_ref()), &b64::url(&auth)).unwrap();
    assert!(!String::from_utf8_lossy(&sealed).contains("Media"));
    let (salt, rest) = sealed.split_at(16);
    assert_eq!((&rest[..4], rest[4]), (&4096u32.to_be_bytes()[..], 65));
    let (sender, body) = rest[5..].split_at(65);
    let peer = ring::agreement::UnparsedPublicKey::new(&ring::agreement::ECDH_P256, sender);
    let shared = ring::agreement::agree_ephemeral(mine, &peer, <[u8]>::to_vec).unwrap();
    let open = |auth: &[u8]| {
        let (key, nonce) = push::keys(&shared, auth, public.as_ref(), sender, salt);
        let key = ring::aead::LessSafeKey::new(ring::aead::UnboundKey::new(&ring::aead::AES_128_GCM, &key).unwrap());
        let mut body = body.to_vec();
        let nonce = ring::aead::Nonce::assume_unique_for_key(nonce);
        key.open_in_place(nonce, ring::aead::Aad::empty(), &mut body).map(|p| p.to_vec()).ok()
    };
    // the text, and the mark of the last record
    assert_eq!(open(&auth).unwrap(), b"Media is down\x02");
    assert!(open(&[8u8; 16]).is_none());
}

/// RFC 8291, appendix A: the same input gives the keys the standard gives.
#[test]
fn the_keys_of_a_push_are_those_of_the_standard() {
    let of = |t: &str| b64::decode(t).unwrap();
    let (key, nonce) = push::keys(
        &of("kyrL1jIIOHEzg3sM2ZWRHDRB62YACZhhSlknJ672kSs"),
        &of("BTBZMqHH6r4Tts7J_aSIgg"),
        &of("BCVxsr7N_eNgVRqvHtD0zTZsEc6-VV-JvLexhqUzORcxaOzi6-AYWXvTBHm4bjyPjs7Vd8pZGH6SRpkNtoIAiw4"),
        &of("BP4z9KsN6nGRTbVYI_c7VJSPQTBtkgcy27mlmlMoZIIgDll6e3vCYLocInmYWAmS6TlzAC8wEqKK6PBru3jl7A8"),
        &of("DGv6ra1nlYgDCS1FRnbzlw"),
    );
    assert_eq!(b64::url(&key), "oIhVW04MRdy2XN9CiKLxTg");
    assert_eq!(b64::url(&nonce), "4h_95klXJ5E_qnoN");
}

#[test]
fn a_device_that_is_gone_rings_no_more_and_settings_says_so() {
    let (mut s, _) = signed_in("app-gone", "");
    let ring = rings(&mut s, "201 Created");
    assert_eq!(ring.sent.lock().unwrap().len(), 1, "the test goes at once");
    let head = String::from_utf8_lossy(&ring.sent.lock().unwrap()[0]).into_owned().to_lowercase();
    for has in ["authorization: vapid t=", "content-encoding: aes128gcm", "ttl: 300", "urgency: high"] {
        assert!(head.contains(has), "{head}");
    }
    let settings = |s: &Server| s.json("/api/state")["settings"].clone();
    assert_eq!((&settings(&s)["here_rings"], &settings(&s)["none_rings"]), (&json!(true), &json!(false)));
    let gone = rings(&mut s, "410 Gone");
    assert_eq!(gone.sent.lock().unwrap().len(), 1);
    assert_eq!((&settings(&s)["here_rings"], &settings(&s)["none_rings"]), (&json!(false), &json!(true)));
}

/// A push goes to a push service and nowhere else: an address of this network is not one.
#[test]
fn moi_asks_nobody_but_a_push_service() {
    for (address, is) in [
        ("https://web.push.apple.com/QFAKE", true),
        ("https://fcm.googleapis.com/fcm/send/FAKE", true),
        ("https://updates.push.services.mozilla.com/wpush/v2/FAKE", true),
        ("https://wns2-by3p.notify.windows.com/w/?token=FAKE", true),
        ("http://web.push.apple.com/x", false),
        ("https://192.168.1.1/x", false),
        ("https://localhost:8471/api", false),
        ("https://evilpush.apple.com.example/x", false),
        ("https://web.push.apple.com@example.com/x", false),
        ("https://web.push.apple.com:8443/x", false),
        ("https://xfcm.googleapis.com/x", false),
    ] {
        assert_eq!(push::is_service(address), is, "{address}");
    }
}

// ------------------------------------------------------------------------------------- what rings

/// Uptime Kuma's record, as its database has it: monitor 1 is photos, 2 notes, 3 a group.
fn kuma(rows: &[(i64, i64, i64, &str, &str)]) -> rusqlite::Connection {
    let conn = rusqlite::Connection::open_in_memory().unwrap();
    conn.execute_batch(
        "CREATE TABLE monitor (id INTEGER PRIMARY KEY, name TEXT, type TEXT, active INTEGER);
         CREATE TABLE heartbeat (id INTEGER PRIMARY KEY, important INTEGER, monitor_id INTEGER, status INTEGER, msg TEXT, time DATETIME);
         INSERT INTO monitor VALUES (1, 'photos', 'http', 1), (2, 'notes', 'http', 1), (3, 'all', 'group', 1);",
    )
    .unwrap();
    for (id, monitor, status, msg, time) in rows {
        conn.execute("INSERT INTO heartbeat VALUES (?1, 1, ?2, ?3, ?4, ?5)", (id, monitor, status, msg, time)).unwrap();
    }
    conn
}

#[test]
fn a_turn_is_told_once_and_a_first_up_is_no_news() {
    let conn = kuma(&[
        (1, 1, 1, "200 - OK", "2026-12-24 08:00:00"),
        (2, 1, 0, "connect ECONNREFUSED 172.18.0.4:80", "2026-12-24 09:38:00"),
        (3, 3, 0, "", "2026-12-24 09:38:01"),
        (4, 1, 1, "200 - OK", "2026-12-24 09:41:00"),
    ]);
    let turns = alerts::turns(&conn, 0);
    let told: Vec<_> = turns.iter().map(|t| (t.id, t.up, t.name.as_str())).collect();
    assert_eq!(told, [(2, false, "photos"), (4, true, "photos")]);
    assert_eq!(turns[1].at - turns[1].down_since.unwrap(), 180);
    assert!(alerts::turns(&conn, 4).is_empty());
}

/// Kuma's own database, as it is on the server: the first look only learns where the record stands; what
/// turns after it rings, once, and only while a device wants to hear it.
#[test]
fn what_was_down_before_the_first_look_does_not_ring() {
    const KUMA: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";
    let (mut s, _) = signed_in("app-alerts", "");
    let bytes = s.fixture.read(Path::new(KUMA)).unwrap();
    s.fixture.write(Path::new(KUMA), &bytes, 0o644).unwrap();
    let kuma = rusqlite::Connection::open(s.fixture.real_path(Path::new(KUMA)).unwrap()).unwrap();
    let monitor: i64 = kuma
        .query_row("SELECT id FROM monitor WHERE type <> 'group' AND type <> 'push' AND active = 1 LIMIT 1", [], |r| {
            r.get(0)
        })
        .unwrap();
    let turn = |up: bool| {
        kuma.execute(
            "INSERT INTO heartbeat (important, monitor_id, status, msg, time, ping, duration, down_count) VALUES (1, ?1, ?2, 'connect ECONNREFUSED 172.18.0.4:80', '2026-11-26 17:00:00', 1, 0, 0)",
            (monitor, i64::from(up)),
        )
        .unwrap();
    };
    turn(true);
    turn(false);
    let ring = rings(&mut s, "201 Created");
    let rang = || ring.sent.lock().unwrap().len() - 1; // but for the test itself
    let mut watch = alerts::Watch::default();
    watch.look(&s.cx);
    assert_eq!(rang(), 0, "what was down before is not news");
    watch.look(&s.cx);
    assert_eq!(rang(), 0);
    turn(true);
    watch.look(&s.cx);
    assert_eq!(rang(), 1);
    watch.look(&s.cx);
    assert_eq!(rang(), 1, "once");
    turn(false);
    // another daemon goes on where this one was
    alerts::Watch::default().look(&s.cx);
    assert_eq!(rang(), 2);
    // a device that wants no alerts hears none
    assert_eq!(s.act(None, "push down", json!({ "on": false })).0, 200);
    turn(true);
    watch.look(&s.cx);
    assert_eq!(rang(), 2);
}

#[test]
fn what_is_muted_or_stopped_does_not_ring() {
    let (s, _) = signed_in("app-quiet", "");
    let (db, now) = (db(&s), 1_800_000_000);
    let loaded = cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap();
    let mut list = apps::list(&s.cx.host, &loaded, &db).unwrap();
    let id = list[0].id.clone();
    let name = list[0].name.clone();
    list[0].monitor_id = Some(1);
    let turn = |up: bool| alerts::Turn {
        id: 9,
        monitor: 1,
        name: "photos".into(),
        up,
        message: "connect ECONNREFUSED 172.18.0.4:80".into(),
        at: now,
        down_since: up.then_some(now - 180),
    };
    let told = alerts::tells(&turn(false), &list, &db, now).unwrap();
    assert_eq!((told.title.as_str(), told.words.as_str()), (format!("{name} is down").as_str(), "Connection refused."));
    assert_eq!(told.go, format!("/apps/{id}"));
    let told = alerts::tells(&turn(true), &list, &db, now).unwrap();
    assert_eq!(
        (told.title.as_str(), told.words.as_str()),
        (format!("{name} is up again").as_str(), "It was down for 3 minutes.")
    );
    // muted until it is up: silent while it is down, and the mute is over when it is up
    apps::mute(&db, &id, Some(0));
    assert!(alerts::tells(&turn(false), &list, &db, now).is_none());
    assert!(alerts::tells(&turn(true), &list, &db, now).is_none());
    assert!(!apps::is_muted(&db, &id, now));
    apps::mute(&db, &id, Some(now + 60));
    assert!(alerts::tells(&turn(false), &list, &db, now).is_none());
    assert!(alerts::tells(&turn(false), &list, &db, now + 61).is_some());
    apps::mute(&db, &id, None);
    list[0].state = apps::State::Stopped;
    assert!(alerts::tells(&turn(false), &list, &db, now).is_none());
    // a monitor without an app rings with its own name
    let other = alerts::Turn { monitor: 7, name: "Server Backup".into(), ..turn(false) };
    assert_eq!(alerts::tells(&other, &list, &db, now).unwrap().title, "Server Backup is down");
    // what did not come back after a boot is one push
    list[0].state = apps::State::Down;
    let push = alerts::not_back(&[turn(false), other], &list, &db, now).unwrap();
    assert_eq!(push.title, "2 did not come back");
    assert!(push.words.contains(&format!("{name} and Server Backup are still down")), "{}", push.words);
    assert!(alerts::not_back(&[], &list, &db, now).is_none());
}

#[test]
fn an_error_of_a_monitor_is_said_in_words() {
    for (said, words) in [
        ("connect ECONNREFUSED 172.18.0.4:80", "Connection refused."),
        ("timeout of 48000ms exceeded", "It does not answer in time."),
        ("Request failed with status code 502", "It answers 502."),
        ("getaddrinfo ENOTFOUND photos.example.com", "Its name is not found."),
        ("certificate has expired", "Its certificate is not good."),
    ] {
        assert_eq!(apps::plain(said), words);
    }
}

// ---------------------------------------------------------------------------------------- numbers

#[test]
fn a_graph_has_97_readings_and_a_gap_where_nobody_looked() {
    // a reading a minute for the last hour, none for ten minutes in the middle
    let now = 1_800_000_000;
    let points: Vec<(i64, f64)> =
        (0..=60).filter(|m| !(25..35).contains(m)).map(|m| (now - 3600 + m * 60, m as f64)).collect();
    let g = metrics::sampled(&points, now, 3600, 90);
    assert_eq!(g.len(), metrics::POINTS);
    assert_eq!((g[0], g[96]), (Some(0.0), Some(60.0)));
    let gap: Vec<usize> = (0..97).filter(|i| g[*i].is_none()).collect();
    assert!(gap.len() > 10 && gap.iter().all(|i| (38..57).contains(i)), "{gap:?}");
    // nothing is made up where there is nothing
    assert!(metrics::sampled(&[], now, 3600, 90).iter().all(Option::is_none));
    // what is over is not drawn as if it were now
    assert_eq!(metrics::sampled(&[(now - 1800, 5.0)], now, 3600, 90)[96], None);
}

#[test]
fn moi_keeps_a_day_of_its_own_readings() {
    let (s, _) = signed_in("app-metrics", "");
    let db = db(&s);
    let now = cestmoi::host::unix_seconds(s.cx.host.now());
    for minute in 0..(26 * 60) {
        let n = metrics::Numbers { mem: Some(6.0), cpu: Some(10.0), heat: Some(48.0), ..Default::default() };
        metrics::keep(&db, now - (26 * 60 - minute) * 60, &n);
    }
    let kept: i64 = db.conn().query_row("SELECT COUNT(*) FROM metrics", [], |r| r.get(0)).unwrap();
    assert!((24 * 60..=24 * 60 + 20).contains(&kept), "{kept}");
    let g = s.json("/api/graph?metric=mem&range=24h");
    assert_eq!(g["values"].as_array().unwrap().len(), 97);
    assert_eq!(g["values"][50], 6.0);
    assert!(g["max"].as_f64().unwrap() > 15.0);
    assert_eq!(s.json("/api/graph?metric=shoes&range=24h")["ok"], false);
    assert_eq!(s.json("/api/graph?metric=mem&range=1y")["ok"], false);
}

#[test]
fn the_backup_says_how_far_it_is() {
    use cestmoi::backup::progress::{self, Step};
    let (s, _) = signed_in("app-backup", "");
    let db = db(&s);
    let now = cestmoi::host::unix_seconds(s.cx.host.now());
    let step = |s: &Server| {
        s.cx.live.stale(&["backups"]);
        s.json("/api/state");
        std::thread::sleep(Duration::from_millis(60));
        s.json("/api/state")["backups"].clone()
    };
    let running = progress::begin(&db, now, Some("Cloudflare"));
    progress::at(&db, Step::Files, "4 dumped");
    let b = step(&s);
    assert_eq!((&b["running"]["done"], &b["running"]["steps"][0]["note"]), (&json!(1), &json!("4 dumped")), "{b}");
    assert_eq!(b["running"]["steps"][2]["name"], "To Cloudflare");
    progress::at(&db, Step::Away, "212 files");
    progress::end(&db, 4, Some("restic backup failed (1)"));
    drop(running);
    db.conn().execute("INSERT INTO backup_runs (at, status, message) VALUES (?1, 'failed', 'x')", [now]).unwrap();
    let b = step(&s);
    assert!(b["running"].is_null(), "{b}");
    assert_eq!((&b["failed"]["title"], &b["failed"]["done"]), (&json!("It didn't get away"), &json!(2)), "{b}");
}

#[test]
fn the_tick_of_the_daemon_keeps_a_reading_a_minute() {
    let (s, _) = signed_in("app-minute", "");
    metrics::minute(&s.cx, &mut metrics::Counters::default());
    let kept: i64 = db(&s).conn().query_row("SELECT COUNT(*) FROM metrics WHERE mem > 0", [], |r| r.get(0)).unwrap();
    assert_eq!(kept, 1);
    app::tick(&s.cx);
    let _ = (ORIGIN, PathBuf::new());
}

/// A daemon that takes its time has not stopped, and nobody is told so.
#[test]
fn a_daemon_that_is_still_at_it_is_not_said_to_have_stopped() {
    use cestmoi::mcp::http::Request;
    use cestmoi::mcp::serve::{Answers, Forward};

    #[derive(Debug)]
    struct Quiet;
    impl std::io::Read for Quiet {
        fn read(&mut self, _: &mut [u8]) -> std::io::Result<usize> {
            Err(std::io::ErrorKind::WouldBlock.into())
        }
    }
    impl std::io::Write for Quiet {
        fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
            Ok(data.len())
        }
        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    impl cestmoi::host::Conn for Quiet {
        fn set_timeout(&mut self, _: Option<Duration>) -> std::io::Result<()> {
            Ok(())
        }
        fn close_write(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }
    let host = cestmoi::host::FixtureHost::open(&crate::common::fixture_dir("atlas")).unwrap();
    host.set_unix(Path::new(cestmoi::mcp::serve::SOCKET), Arc::new(|| Ok(Box::new(Quiet))));
    let req = Request { method: "POST".into(), path: "/mcp".into(), ..Request::default() };
    let said = Forward(Arc::new(host)).answer(&req);
    let body: Value = serde_json::from_slice(&said.body).unwrap();
    assert_eq!((said.status, &body["stopped"]), (504, &Value::Null), "{body}");
    assert!(body["error"].as_str().unwrap().contains("still at it"), "{body}");
}

/// What the disks move is measured by moi itself, all physical disks together and no partition twice.
#[test]
fn how_fast_the_disks_are_is_measured() {
    let (s, _) = signed_in("app-disks", "");
    let stat = |nvme: u64, sda: u64| {
        let line = |major: u32, name: &str, read: u64, written: u64| {
            format!("{major:>4} 0 {name} 10 0 {read} 5 10 0 {written} 5 0 5 10\n")
        };
        let text = [
            line(259, "nvme0n1", nvme, 0),
            line(259, "nvme0n1p1", nvme, 0),
            line(8, "sda", 1000, sda),
            line(8, "sda1", 1000, sda),
            line(7, "loop0", nvme * 9, 0),
        ]
        .concat();
        s.fixture.write(Path::new("/proc/diskstats"), text.as_bytes(), 0o444).unwrap();
    };
    let mut before = metrics::Counters::default();
    stat(2048, 0);
    assert_eq!(metrics::now(s.cx.host.as_ref(), &mut before).disk, None, "one look says no speed");
    // ten seconds later: 10 MB read from one, 5 MB written to the other
    s.fixture.advance(Duration::from_secs(10));
    stat(2048 + 20_480, 10_240);
    assert_eq!(metrics::now(s.cx.host.as_ref(), &mut before).disk, Some(1.5));
    // the counters start again after a boot: no speed is made up
    s.fixture.advance(Duration::from_secs(10));
    stat(0, 0);
    assert_eq!(metrics::now(s.cx.host.as_ref(), &mut before).disk, None);
    let n = metrics::Numbers { disk: Some(3.0), ..Default::default() };
    metrics::keep(&db(&s), cestmoi::host::unix_seconds(s.cx.host.now()), &n);
    let g = s.json("/api/graph?metric=disk&range=1h");
    assert_eq!((&g["values"][96], &g["max"]), (&json!(3.0), &json!(15.0)), "{g}");
}

fn listed(s: &Server) -> Vec<apps::App> {
    apps::list(&s.cx.host, &cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap(), &db(s)).unwrap()
}

/// An app Uptime Kuma does not ask has a day and a month all the same, from moi's own looks.
#[test]
fn each_app_has_a_month_of_moi_s_own_readings() {
    let (s, _) = signed_in("app-readings", "");
    let mut one: Vec<apps::App> = listed(&s).into_iter().filter(|a| !a.monitor).take(1).collect();
    let db = db(&s);
    let now = cestmoi::host::unix_seconds(s.cx.host.now());
    let first = now / 300 * 300 - 32 * 86_400;
    // written to memory first: nine thousand readings are not what is tested
    db.conn().execute_batch("PRAGMA synchronous = OFF").unwrap();
    for n in 0..=(32 * 288) {
        let at = first + n * 300;
        one[0].memory = Some(0.5);
        one[0].cpu = Some(2.0);
        // down for the hour that began ten hours ago
        one[0].state = if at / 3600 == now / 3600 - 10 { apps::State::Down } else { apps::State::Up };
        metrics::keep_apps(&db, at, &one);
    }
    let count: i64 = db.conn().query_row("SELECT COUNT(*) FROM app_metrics", [], |r| r.get(0)).unwrap();
    assert!((29 * 24 + 288..=30 * 24 + 25 * 12 + 24).contains(&count), "{count}");
    let app = listed(&s).into_iter().find(|a| a.id == one[0].id).unwrap();
    assert_eq!(app.day[13], Some(0), "{:?}", app.day);
    assert_eq!(app.day.iter().filter(|d| **d == Some(1)).count(), 23, "{:?}", app.day);
    let (day, month) = (app.up24.unwrap(), app.up30.unwrap());
    assert!((0.95..0.97).contains(&day) && month > 0.998 && month < 1.0, "{day} {month}");
    for range in ["1h", "24h", "7d", "30d"] {
        let g = s.json(&format!("/api/graph?metric=amem&range={range}&of={}", app.id));
        let got = g["values"].as_array().unwrap().iter().filter(|v| !v.is_null()).count();
        assert!(got > 94, "{range}: {got} of 97");
    }
    // stopped on purpose is not down
    one[0].state = apps::State::Stopped;
    metrics::keep_apps(&db, now, &one);
    let up: Option<f64> =
        db.conn().query_row("SELECT up FROM app_metrics ORDER BY at DESC LIMIT 1", [], |r| r.get(0)).unwrap();
    assert_eq!(up, None);
}

fn used(name: &str, image: &str, project: &str, mem: f64, cpu: f64) -> metrics::Used {
    let container = json!({ "Id": name, "Names": [format!("/{name}")], "Image": image, "State": "running",
        "Labels": { "com.docker.compose.project": project } });
    metrics::Used { name: name.into(), mem, cpu: Some(cpu), container }
}

/// Every container is counted once, with its app or under a name of its own.
#[test]
fn what_an_app_uses_is_all_of_its_containers() {
    let (s, _) = signed_in("app-shares", "");
    let mut apps: Vec<apps::App> = listed(&s).into_iter().take(1).collect();
    let part = apps[0].parts[0].clone();
    let all = [
        used(&part, "example/a", "books", 0.25, 1.04),
        used("books-worker", "example/worker", "books", 0.5, 0.52),
        used("gluetun", "qmcgaw/gluetun", "", 0.125, 0.1),
        used("lonely", "example/lonely", "", 0.0625, 0.1),
    ];
    let left = metrics::share_out(&mut apps, &all);
    assert_eq!((apps[0].memory, apps[0].cpu), (Some(0.75), Some(1.6)));
    let names: Vec<String> = metrics::rest(&left, &cestmoi::deployers::Deployers::default())
        .into_iter()
        .map(|(name, mem, _)| format!("{name} {mem}"))
        .collect();
    assert_eq!(names, ["Gluetun 0.13", "Lonely 0.06"]);
}

/// A tool names what it deploys for itself (`compass-ui-a5b6`): moi says the address, which a person knows.
#[test]
fn what_another_tool_deploys_is_called_by_its_address() {
    let (s, _) = signed_in("app-named", "");
    crate::routes::tool_route(&s.fixture);
    let apps = listed(&s);
    let maps = apps.iter().find(|a| a.address == "maps.example.com").expect("the deployed app");
    assert_eq!((maps.id.as_str(), maps.name.as_str()), ("maps", "Maps"));
    // where several are of one project, what is left without it is the app's own name
    let names = ["my-shop-website-k3v9qa", "my-shop-orders-a81bcz", "my-shop-orders-next-zz01ab", "my-blog-p0o9i8"];
    let names: Vec<String> = names.iter().map(ToString::to_string).collect();
    let own: Vec<Option<String>> = names.iter().map(|n| apps::own_name(n, &names)).collect();
    let own: Vec<&str> = own.iter().map(|n| n.as_deref().unwrap_or("-")).collect();
    assert_eq!(own, ["website", "orders", "orders-next", "blog"]);
    assert_eq!(apps::own_name("my-shop-website-k3v9qa", &names[..1]), None);
}

#[test]
fn a_job_is_red_only_when_it_failed_and_a_weekly_check_says_when() {
    let (s, _) = signed_in("app-jobs", "");
    let ran = |job: &str, status: &str| {
        db(&s)
            .conn()
            .execute(
                "INSERT INTO schedule_runs (job, last_run, last_status, last_message, last_duration_ms) VALUES (?1, 1795000000, ?2, 'OK', 5)",
                (job, status),
            )
            .unwrap();
    };
    for (job, status) in [("check:storage", "up"), ("a", "ok"), ("b", "skipped"), ("c", "failed"), ("d", "down")] {
        ran(job, status);
    }
    s.cx.live.stale(&["logs", "checks"]);
    s.json("/api/state");
    std::thread::sleep(Duration::from_millis(400));
    let d = s.json("/api/state");
    let bad: Vec<&str> = d["logs"]["jobs"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|j| j["ok"] == false)
        .map(|j| j["name"].as_str().unwrap())
        .collect();
    assert_eq!(bad.len(), 2, "{bad:?}");
}

#[test]
fn a_change_says_what_became_of_the_thing() {
    use cestmoi::talk::{Change, Place};
    let line = |place, what: &str, before: Option<&str>, after: Option<&str>| {
        let mut c = Change::new(place, what, "why");
        (c.before, c.after) = (before.map(Into::into), after.map(Into::into));
        cestmoi::app::state::what_changed(&c)
    };
    let (server, kuma) = (Place::Server, Place::Kuma);
    for (said, is) in [
        (
            line(server, "the secret adguard_password", Some("kept in moi's secrets"), Some("shown on this device")),
            "The secret adguard_password shown",
        ),
        (
            line(
                Place::Beszel,
                "system devbox",
                Some("up: the hub asks it every minute"),
                Some("paused: the hub does not ask it"),
            ),
            "Devbox in Beszel: paused",
        ),
        (
            line(
                server,
                "Logs (the container logs)",
                Some("acme/logs:latest, v11.6.3 (c72706ef0535)"),
                Some("acme/logs:latest, v11.6.7 (2bfe2e4a8616)"),
            ),
            "Logs (the container logs): 11.6.3 → 11.6.7",
        ),
        (line(server, "devbox's release", Some("v2.7.0"), Some("v2.8.1")), "Devbox's release: 2.7.0 → 2.8.1"),
        (
            line(
                kuma,
                "monitor \"Server\"",
                Some("no monitor"),
                Some("http monitor: https://a.example.com every 1 minute"),
            ),
            "Monitor \"Server\" added",
        ),
        (line(kuma, "monitor \"Moi\"", Some("watching"), None), "Monitor \"Moi\" removed"),
        (
            line(
                Place::Cloudflare,
                "DNS record a.example.com",
                Some("none: the zone had none"),
                Some("CNAME → the tunnel moi-atlas"),
            ),
            "DNS record a.example.com added",
        ),
        (
            line(
                Place::Cloudflare,
                "moi's state in the R2 bucket moi-atlas",
                Some("the copies pushed before, the last at 084553ad"),
                Some("a new copy of /var/lib/moi/state and /etc/moi (tag moi-bundle)"),
            ),
            "Moi's state in the R2 bucket moi-atlas: a new copy",
        ),
        (
            line(
                server,
                "AdGuard's address",
                Some("10.0.0.4, given by the router a day ago"),
                Some("10.0.0.5, given by the router just now"),
            ),
            "AdGuard's address: 10.0.0.5",
        ),
    ] {
        assert_eq!(said, is);
    }
}

/// What a command of the server prints with `--json`.
fn printed(s: &Server, args: &[&str]) -> Value {
    let line = std::iter::once("moi").chain(["--json"]).chain(args.iter().copied());
    let cli = <cestmoi::cli::Cli as clap::Parser>::try_parse_from(line).unwrap();
    let mut out = Vec::new();
    let done = cestmoi::cli::execute(&cli, s.cx.host.clone(), &mut out);
    if out.is_empty() {
        return json!({ "ok": done.is_ok() });
    }
    serde_json::from_slice(&out).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&out)))
}

/// `moi apps show` tells of one app what the list has no room for: each container with its restarts,
/// the errors of the last day, and why it is on the version it is.
#[test]
fn one_app_is_shown_in_full() {
    let (s, _) = signed_in("app-show", "");
    let list = printed(&s, &["apps"]);
    let first = &list["apps"][0];
    let shown = printed(&s, &["apps", "show", first["id"].as_str().unwrap()]);
    let app = &shown["app"];
    assert_eq!(app["id"], first["id"], "{shown}");
    let part = &app["parts"][0];
    for key in ["name", "image", "state", "started", "restarts"] {
        assert!(!part[key].is_null(), "{key}: {part}");
    }
    assert!(app["errors"].is_array() && app["update"]["reason"].as_str().unwrap().contains("not asked"), "{app}");
    // what a list says of updates is what `moi updates` says: whether moi keeps it up to date
    let key = app["update"]["watched"].as_bool().unwrap();
    assert_eq!((&first["updates"], &app["update"]["watched"]), (&json!(key), &json!(key)));
    assert_eq!(printed(&s, &["apps", "show", "nosuch"])["ok"], false);
    // only those in one state
    let up = printed(&s, &["apps", "--only", "up"]);
    assert!(up["apps"].as_array().unwrap().iter().all(|a| a["state"] == "up"));
    assert_eq!(printed(&s, &["apps", "--only", "shiny"])["ok"], false);
}

/// The numbers say when, in what and how far apart.
#[test]
fn the_numbers_say_their_time_and_unit() {
    let (s, _) = signed_in("app-units", "");
    let m = printed(&s, &["metrics"]);
    assert!(m["at"].is_i64() && m["now"]["swap_max"].is_number(), "{m}");
    for (metric, unit) in [("mem", "GB"), ("cpu", "%"), ("heat", "°C"), ("disk", "MB/s"), ("swap", "GB")] {
        let g = &m["last_24_hours"][metric];
        assert_eq!((&g["unit"], &m["units"][metric]), (&json!(unit), &json!(unit)), "{metric}");
        assert_eq!(g["to"].as_i64().unwrap() - g["from"].as_i64().unwrap(), 86_400);
        let readings = i64::try_from(g["values"].as_array().unwrap().len()).unwrap();
        assert_eq!((readings - 1) * g["step_seconds"].as_i64().unwrap(), 86_400);
    }
}

/// Everything that is reached from outside is in one view, with the firewall's rules as they are.
#[test]
fn what_is_open_is_in_one_view() {
    let (s, _) = signed_in("app-exposure", "");
    let open = printed(&s, &["exposure"]);
    let names: Vec<&str> = open["names"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"compass.example.com"), "another tool's too: {names:?}");
    assert!(names.iter().all(|n| !n.ends_with(".home")), "{names:?}");
    let ports = open["ports"].as_array().unwrap();
    assert!(ports.iter().any(|p| p["port"] == 22 && p["what"] == "sshd"), "{ports:#?}");
    let on = |p: &Value| p["on"].to_string();
    assert!(ports.iter().all(|p| !on(p).contains("127.0.0.1")), "{ports:#?}");
    let chain =
        |name: &str| open["chains"].as_array().unwrap().iter().any(|c| c["chain"] == name && c["family"] == "ipv4");
    assert!(chain("INPUT") && chain("DOCKER-USER"), "{open}");
    assert!(open["not_seen"][0].as_str().unwrap().contains("router"));
}

/// The backups that were made, and what was restored of them to see whether it can be.
#[test]
fn the_backups_that_were_made_are_told() {
    let (s, _) = signed_in("app-backup-history", "");
    let db = db(&s);
    db.conn()
        .execute_batch(
            r#"INSERT INTO backup_runs (at, status, bytes, duration_s, message, offsite, files, dumps)
                 VALUES (1795600000, 'ok', 5000, 90, '/mnt/storage/backups/2026-11-25_0330', 'ok', 212, '["outline-postgres"]');
               INSERT INTO backup_runs (at, status, message) VALUES (1795690000, 'failed', 'off-site backup failed');
               INSERT INTO backup_drills (at, ok, dir, lines)
                 VALUES (1795700000, 1, '/mnt/storage/backups/2026-11-25_0330', '["outline-postgres: restored into a fresh postgres:18: 41 tables"]');"#,
        )
        .unwrap();
    let told = printed(&s, &["backup", "--history"]);
    let (last, first) = (&told["runs"][0], &told["runs"][1]);
    assert_eq!(
        (&last["ok"], &last["offsite"], &last["said"]),
        (&json!(false), &Value::Null, &json!("off-site backup failed"))
    );
    assert_eq!(
        (&first["offsite"], &first["seconds"], &first["dumps"][0]),
        (&json!("ok"), &json!(90), &json!("outline-postgres"))
    );
    assert!(told["drills"][0]["lines"][0].as_str().unwrap().contains("41 tables"), "{told}");
}

/// The version of an app is its own, not the one of the system its image is built on.
#[test]
fn an_app_s_version_is_not_its_base_s() {
    let (s, _) = signed_in("app-version", "");
    let list = printed(&s, &["apps"]);
    for app in list["apps"].as_array().unwrap() {
        assert!(!["22.04", "24.04", "26.04"].contains(&app["version"].as_str().unwrap()), "{app}");
    }
}
