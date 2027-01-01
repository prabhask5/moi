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

use crate::connector::{ORIGIN, PASSCODE, Phone, Server, granted, rings, said, server, sign_up};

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
        s.json("/api/v1/state");
        std::thread::sleep(Duration::from_millis(10));
        let state = s.json("/api/v1/state");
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
fn a_page_from_before_an_address_moved_is_led_to_the_app_and_loads_itself_anew() {
    let (s, _) = signed_in("app-old-page", "");
    for path in ["/api/state", "/api/live", "/api/graph?metric=mem&range=24h"] {
        let page = s.send("GET", path, &[("sec-fetch-site", "same-origin")], b"");
        let to = page.headers.iter().find(|(name, _)| name == "location").map(|(_, to)| to.as_str());
        assert_eq!((page.status, to), (303, Some("/")), "{path}");
        // a script is told where the API is
        let script = s.send("GET", path, &[], b"");
        assert_eq!(script.status, 404, "{path}");
        assert!(String::from_utf8_lossy(&script.body).contains("/api/v1/openapi.json"));
    }
}

#[test]
fn the_state_holds_what_the_pages_draw() {
    let (s, _) = signed_in("app-state", "");
    let d = s.json("/api/v1/state");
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
    let again = s.json("/api/v1/state");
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
    let text = s.json("/api/v1/state").to_string();
    let file = std::fs::read_to_string(crate::common::fixture_dir("atlas").join("root/etc/moi/secrets.toml")).unwrap();
    for (name, value) in file.lines().filter_map(|l| l.split_once(" = ")) {
        let value = value.trim_matches('"');
        if value.len() > 8 && !name.contains("username") {
            assert!(!text.contains(value), "{name} is in the state");
        }
    }
    assert!(!text.contains("restic") && text.contains("kuma_password"));
    // each is called what it is, once
    let list = s.json("/api/v1/state")["secrets"]["list"].clone();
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
    let d = s.json("/api/v1/state");
    assert_eq!((&d["adguard"], &d["devbox"]), (&Value::Null, &Value::Null));
    assert_eq!(d["metrics"]["source"], "moi");
}

#[test]
fn an_app_that_shows_only_the_connector_has_no_other_page_or_button() {
    let (mut s, mut phone) = signed_in("app-only-mcp", "");
    let config = s.fixture.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let config = config.replace("[app]\nenabled = true", "[app]\nenabled = true\npages = \"mcp\"");
    s.fixture.write(Path::new("/etc/moi/moi.toml"), config.as_bytes(), 0o600).unwrap();
    let d = s.json("/api/v1/state");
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
    assert_eq!(s.json("/api/v1/graph?metric=mem&range=24h")["error"]["code"], "not_done");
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
        "context share new-address",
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
    for path in ["/", "/api/v1/state", "/mcp", "/oauth/authorize", "/demo"] {
        assert_eq!(s.get(path).status, 404, "{path}");
    }
    assert_eq!(s.json("/health")["ok"], false);
}

/// `/demo` is there for anybody unless it was turned off, and changes nothing of the app's own addresses.
#[test]
fn the_demo_is_an_address_of_its_own() {
    let (s, _) = signed_in("app-demo", "");
    for path in ["/demo", "/demo/apps/media"] {
        let r = s.get(path);
        assert_eq!(r.status, 200, "{path}");
        assert!(
            String::from_utf8(r.body).unwrap().contains(r#"apple-mobile-web-app-title" content="moi demo""#),
            "{path}"
        );
    }
    assert!(String::from_utf8(s.get("/apps/media").body).unwrap().contains("<title>moi</title>"));
    let config = s.fixture.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let config = config.replace("[app]\nenabled = true", "[app]\nenabled = true\ndemo = false");
    s.fixture.write(Path::new("/etc/moi/moi.toml"), config.as_bytes(), 0o600).unwrap();
    assert_eq!(s.get("/demo/apps/media").status, 404);
}

// ------------------------------------------------------------------------------------ the buttons

/// The page and moi work out what a passkey is asked for each by itself: they must agree.
#[test]
fn what_is_risky_is_named_as_the_page_names_it() {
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
        ("token make", json!({ "name": "iPhone app" }), Some("token make")),
        ("token stop", json!({ "id": "t1" }), None),
        ("apps restart", json!({ "app": "media" }), None),
        ("backup", json!({}), None),
        ("mcp revoke", json!({ "grant": "g1" }), None),
    ];
    for (what, about, purpose) in cases {
        assert_eq!(acts::risky(what, &about).as_deref(), purpose, "{what} {about}");
    }
}

/// The context link is one address: copied again it shows today's description for another hour, and what
/// shows nothing answers everybody alike.
#[test]
fn the_context_link_is_one_address_that_opens_for_an_hour() {
    let (mut s, _) = signed_in("app-context-link", "");
    let settings = |s: &Server| {
        s.cx.live.stale(&["links"]);
        s.json("/api/v1/state");
        std::thread::sleep(Duration::from_millis(50));
        s.json("/api/v1/state")["settings"].clone()
    };
    assert_eq!(settings(&s)["link"], Value::Null, "nobody copied it yet");

    let (status, made) = s.act(None, "context share", json!({}));
    assert_eq!(status, 200, "{made}");
    let link = made["link"].as_str().unwrap().to_string();
    let parts = |link: &str| {
        let rest = link.strip_prefix("https://moi.example.com/context/").expect("a name of the app's");
        let (word, ending) = rest.split_once("?v=").expect("an ending with a name and a value");
        assert!(!ending.is_empty() && ending.bytes().all(|b| b.is_ascii_digit()), "{link}");
        (word.to_string(), ending.to_string())
    };
    let (word, first) = parts(&link);
    assert!(word.len() == 22 && word.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b)), "{word}");
    let path = format!("/context/{word}");

    // whoever has it reads the masked description as text, with no sign-in, and nothing keeps it
    let stranger = |path: &str| s.send("GET", path, &[], b"");
    let r = stranger(&path);
    let text = String::from_utf8(r.body.clone()).unwrap();
    assert_eq!(r.status, 200);
    assert!(text.starts_with("# Server context: atlas\n"), "{text}");
    assert_eq!(r.get("content-type"), Some("text/plain; charset=utf-8"));
    assert_eq!((r.get("cache-control"), r.get("x-robots-tag")), (Some("no-store"), Some("noindex, nofollow")));
    let secrets = s.fixture.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap();
    for value in secrets.lines().filter_map(|l| l.split_once(" = ")?.1.trim_matches('"').strip_prefix("FAKE")) {
        assert!(!text.contains(&format!("FAKE{value}")), "a secret is in it");
    }
    let head = s.send("HEAD", &path, &[], b"");
    assert_eq!(head.status, 200);
    let l = settings(&s)["link"].clone();
    assert_eq!(
        (l["address"].as_str(), l["open"].as_bool(), l["read"].as_i64()),
        (Some(link.as_str()), Some(true), Some(1))
    );
    assert_eq!(settings(&s)["links"][0]["id"], made["id"], "it is one of the open ones");
    // the ending is only for who fetches it: with it, with another and without one it shows the same
    for ending in [format!("?v={first}"), "?v=1".into()] {
        assert_eq!(stranger(&format!("{path}{ending}")).body, r.body, "{ending}");
    }

    // half an hour later it is copied again: the same address with another ending, so that a chat that kept
    // what the address answered before opens it anew, and the hour begins anew
    s.fixture.advance(Duration::from_secs(1800));
    let (_, again) = s.act(None, "context share", json!({}));
    let link = again["link"].as_str().unwrap().to_string();
    let (same, second) = parts(&link);
    assert_eq!((&same, &again["id"]), (&word, &made["id"]));
    assert_ne!(second, first, "the ending is the one a chat may have kept");
    s.fixture.advance(Duration::from_secs(3000));
    assert_eq!(s.send("GET", &path, &[], b"").status, 200);
    s.fixture.advance(Duration::from_secs(700));

    // its hour is over: the words are in the page itself, and a guess is told the same
    let closed = s.send("GET", &path, &[], b"");
    let words = String::from_utf8(closed.body.clone()).unwrap();
    assert_eq!(closed.status, 404);
    assert!(words.contains("This link is closed") && words.contains("send you the link it copies"), "{words}");
    assert!(!words.contains("atlas") && !words.contains("example.com"), "it names nothing of the server: {words}");
    for guess in ["/context", "/context/", "/context/x", "/context/x/y", "/context/%00"] {
        let r = s.send("GET", guess, &[], b"");
        assert_eq!((r.status, &r.body, &r.headers), (404, &closed.body, &closed.headers), "{guess}");
    }
    assert!(db(&s).setting("context_link_copy").is_none(), "the copy went with its hour");

    // ended, it stays the same address; given another, the old one is over for good
    s.act(None, "context share", json!({}));
    let (status, said) = s.act(None, "context share revoke", json!({ "id": made["id"] }));
    assert_eq!(status, 200, "{said}");
    assert_eq!(s.send("GET", &path, &[], b"").status, 404);
    assert_eq!(parts(settings(&s)["link"]["address"].as_str().unwrap()).0, word);
    s.act(None, "context share", json!({}));
    let (status, said) = s.act(None, "context share new-address", json!({}));
    assert_eq!(status, 200, "{said}");
    assert_eq!(s.send("GET", &path, &[], b"").status, 404);
    let l = settings(&s)["link"].clone();
    let moved = l["address"].as_str().unwrap();
    assert!(!moved.contains(&word) && !moved.contains('?') && l["open"] == false && l["until"].is_null(), "{l}");
    let (_, new) = s.act(None, "context share", json!({}));
    assert_eq!(format!("https://moi.example.com/context/{}", parts(new["link"].as_str().unwrap()).0), moved);
    assert_eq!(s.send("GET", &path, &[], b"").status, 404, "the old address stays closed");
}

/// With the app the command gives the same link, and no bucket is asked for anything.
#[test]
fn the_command_shares_at_the_app_s_address() {
    let (s, _) = signed_in("app-context-command", "");
    let moi = |args: &[&str]| {
        let mut out = Vec::new();
        cestmoi::cli::execute(&cestmoi::cli::parse(args).unwrap(), Arc::clone(&s.cx.host), &mut out)
            .map(|()| String::from_utf8(out).unwrap())
            .map_err(|e| e.to_string())
    };
    assert_eq!(moi(&["context", "share", "--list"]).unwrap(), "no active shares\n");
    let said = moi(&["context", "share", "--ttl", "30m"]).unwrap();
    let link = said.lines().next().unwrap().to_string();
    assert!(link.starts_with("https://moi.example.com/context/") && said.contains("(in 30m)"), "{said}");
    assert!(moi(&["context", "share", "--ttl", "2d"]).unwrap_err().contains("max_ttl"));
    // the list may be read by whoever may not have the link
    let list = moi(&["context", "share", "--list"]).unwrap();
    assert!(list.contains("expires") && !list.contains(link.rsplit('/').next().unwrap()), "{list}");
    assert_eq!(
        moi(&["context", "share", "--revoke"]).unwrap(),
        "the context link is closed: it shows nothing until `moi context share`\n"
    );
    let moved = moi(&["context", "share", "--new-address"]).unwrap();
    assert!(moved.contains("never shows anything again") && !moved.contains(&link), "{moved}");
    assert!(cestmoi::cli::parse(&["context", "share", "--new-address", "--revoke"]).is_err());
}

/// Claude takes a connector's address only with its scheme.
#[test]
fn the_connector_s_address_is_one_to_paste() {
    let (s, _) = signed_in("app-connector-address", "");
    assert_eq!(s.json("/api/v1/state")["mcp"]["address"], format!("{ORIGIN}/mcp"));
}

/// Every risky button is refused by moi without a proof, with a wrong passcode, and with a passkey asked
/// for another thing.
#[test]
fn a_risky_button_is_refused_without_its_own_proof() {
    let (mut s, mut phone) = signed_in("app-sensitive", "");
    for (what, about) in [
        ("answer", json!({ "id": "unit:x", "yes": true })),
        ("secret show", json!({ "id": "kuma_password" })),
        ("secret set", json!({ "id": "kuma_password", "value": "FAKEnew" })),
        ("undo", json!({ "code": "0000" })),
        ("passkey remove", json!({ "id": "x" })),
        ("token make", json!({ "name": "x" })),
        ("window root", json!({ "grant": "x", "hours": 1 })),
        ("window more", json!({ "grant": "x" })),
    ] {
        let (status, said) = s.act(None, what, about.clone());
        assert_eq!((status, &said["error"]["code"]), (403, &json!("needs_proof")), "{what}: {said}");
        assert!(said.get("value").is_none() && said.get("token").is_none());
        // a passkey's answer made for signing in, or for the same button on another thing
        for other in ["signin".to_string(), format!("{what}:something-else")] {
            let Ok(proof) = s.proof(&mut phone, &other) else { continue };
            let (status, said) = s.post("/api/v1/act", &json!({ "what": what, "about": about, "proof": proof }));
            assert_eq!(status, 403, "{what} with {other}: {said}");
        }
    }
    assert_eq!(s.json("/api/v1/state")["settings"]["tokens"], json!([]));
}

/// What can't be undone is said at once, and what is pressed twice is undone once.
#[test]
fn an_undo_is_refused_where_there_is_nothing_to_undo_and_done_once() {
    let (mut s, mut phone) = signed_in("app-undo", "");
    let (status, said) = s.act(Some(&mut phone), "undo", json!({ "code": "0000" }));
    assert_eq!((status, &said["error"]["code"]), (409, &json!("not_done")), "{said}");
    assert!(said["error"]["message"].as_str().unwrap().contains("undo code 0000"), "{said}");

    s.fixture.write(Path::new("/etc/made-by-moi"), b"x", 0o644).unwrap();
    let action = cestmoi::undo::file("/etc/made-by-moi", None);
    let change = cestmoi::talk::Change::new(cestmoi::talk::Place::Server, "a file", "you asked for it").undo(action);
    cestmoi::talk::store(&db(&s), s.cx.host.now(), &[change]).unwrap();
    // the code as the page gets it, from words that go on after it
    s.cx.live.stale(&["logs"]);
    let changes = |s: &Server| s.json("/api/v1/state")["logs"]["changes"].clone();
    soon("the change", || changes(&s)[0]["undo"].is_string());
    let code = changes(&s)[0]["undo"].as_str().unwrap().to_string();
    let made = |s: &Server| cestmoi::talk::stored(&db(s), Some(&format!("the change {code}")), 50).unwrap().len();
    for _ in 0..2 {
        s.act(Some(&mut phone), "undo", json!({ "code": code }));
    }
    soon("the undo", || !s.fixture.exists(Path::new("/etc/made-by-moi")));
    soon("its line in the log", || made(&s) > 0);
    let (status, said) = s.act(Some(&mut phone), "undo", json!({ "code": code }));
    assert_eq!(status, 409, "{said}");
    assert!(said["error"]["message"].as_str().unwrap().contains("was undone"), "{said}");
    assert_eq!(made(&s), 1);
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
    assert!(said["error"]["message"].as_str().unwrap().contains("o app here is called nobody"), "{said}");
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

/// A button is at work until its page can show what it did: the state says so, on every page that is open,
/// and the answer names the turn from which on the state holds the result.
#[test]
fn a_button_is_at_work_until_the_state_holds_what_it_did() {
    let (mut s, _) = signed_in("app-doing", "");
    assert_eq!(s.json("/api/v1/state")["doing"], json!([]));
    let doing = s.cx.live.does("apps stop:jellyfin".into(), "{}".into(), true).unwrap();
    assert_eq!(s.json("/api/v1/state")["doing"], json!(["apps stop:jellyfin"]));
    let before = s.cx.live.turns();
    drop(doing);
    assert!(s.cx.live.turns() > before, "whoever waits hears that it is over");
    assert_eq!(s.json("/api/v1/state")["doing"], json!([]));
    // the first state from the answer's turn on has it: nothing is read behind it any more
    let (status, said) = s.act(None, "monitors mute", json!({ "app": "bookorbit", "for": "1h" }));
    assert_eq!(status, 200);
    let state = s.json("/api/v1/state");
    let muted = |state: &Value| {
        let all = state["apps"].as_array().unwrap().clone();
        all.into_iter().find(|a| a["id"] == "bookorbit").unwrap()["muted_until"].as_i64().unwrap() > 1
    };
    if said["turn"].as_u64().unwrap() == s.cx.live.turns() && state["doing"] == json!([]) {
        assert!(muted(&state), "{state}");
    }
    soon("it is done", || s.json("/api/v1/state")["doing"] == json!([]));
    assert!(muted(&s.json("/api/v1/state")), "no longer at work means that the state has it");
    assert_eq!(cestmoi::app::acts::named("window end", &json!({ "grant": "g1", "kind": "root" })), "window end:g1");
    assert_eq!(cestmoi::app::acts::named("backup", &json!({})), "backup");
}

/// What the kernel keeps for a program only in case it is asked for again is not what the program needs: the files it
/// read, and the names a backup walked past.
#[test]
fn memory_is_what_an_app_holds_and_not_what_the_kernel_keeps_for_it() {
    let (s, _) = signed_in("app-memory", "");
    const MB: u64 = 1024 * 1024;
    let dir = "/sys/fs/cgroup/system.slice/moi.service";
    let stat = format!(
        "anon {}\nfile {}\nkernel {}\nshmem {}\ninactive_file {}\nactive_file {}\nslab_reclaimable {}\n",
        8 * MB,
        1559 * MB,
        573 * MB,
        2 * MB,
        1292 * MB,
        265 * MB,
        571 * MB
    );
    s.fixture.create_dir_all(Path::new(dir), 0o755).unwrap();
    for (file, text) in
        [("memory.current", (2140 * MB).to_string()), ("memory.stat", stat), ("cpu.stat", "usage_usec 5\n".into())]
    {
        s.fixture.write(Path::new(&format!("{dir}/{file}")), text.as_bytes(), 0o644).unwrap();
    }
    let (holds, time) = cestmoi::app::metrics::container(s.cx.host.as_ref(), "moi.service").unwrap();
    assert_eq!(((holds * 1024.0).round() as u64, time), (12, 5));
}

/// Whoever presses again, here or on another device, has it done once: what differs is another thing.
#[test]
fn what_is_at_work_is_not_done_a_second_time() {
    let (mut s, _) = signed_in("app-once", "");
    let restarts =
        |s: &Server| s.fixture.docker_requests().iter().filter(|r| *r == "POST /containers/bookorbit/restart").count();
    let app = json!({ "app": "bookorbit" });
    let first = s.cx.live.does("apps restart:bookorbit".into(), app.to_string(), true).unwrap();
    for _ in 0..5 {
        let (status, said) = s.act(None, "apps restart", app.clone());
        assert_eq!(status, 200, "{said}");
        assert!(said["turn"].is_u64(), "it waits for the same end: {said}");
    }
    assert_eq!(s.json("/api/v1/state")["doing"], json!(["apps restart:bookorbit"]));
    // muted for an hour and rings again: one after the other, never one for the other
    let _hour = s.cx.live.does("monitors mute:bookorbit".into(), r#"{"for":"1h"}"#.into(), true).unwrap();
    assert!(s.cx.live.does("monitors mute:bookorbit".into(), r#"{"for":"off"}"#.into(), true).is_some());
    drop(first);
    assert_eq!(restarts(&s), 0, "none of the five was done");
    assert_eq!(s.act(None, "apps restart", app).0, 200);
    soon("the next one is", || restarts(&s) == 1);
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
    soon("the state", || lines.lock().unwrap().contains("[\"state\"]"));
    let session = devices::sessions(&db(&s))[0].hash.clone();
    s.cx.live.trouble("somebody else", "apps stop:x", "not for you");
    s.cx.live.trouble(&session, "apps stop:jellyfin", "Docker did not stop it");
    soon("the trouble", || lines.lock().unwrap().contains("Docker did not stop it"));
    assert!(!lines.lock().unwrap().contains("not for you"));
    // and by which button, so that its page does not say that it is done
    assert!(lines.lock().unwrap().contains(",\"of\":\"apps stop:jellyfin\"}"));
    drop(out);
}

// ------------------------------------------------------------------------------------- the stream

type Pipe = (std::os::unix::net::UnixStream, std::os::unix::net::UnixStream);

/// The stream of the signed-in browser, poured into a pipe: what keeps it open, and what it says.
fn stream(s: &Server) -> Pipe {
    stream_of(s, vec![("cookie".into(), s.cookie.clone().unwrap())])
}

/// The same, for whoever sends these headers.
fn stream_of(s: &Server, headers: Vec<(String, String)>) -> Pipe {
    let (mut write, read) = std::os::unix::net::UnixStream::pair().unwrap();
    let keep = write.try_clone().unwrap();
    let req = cestmoi::mcp::http::Request {
        method: "GET".into(),
        path: "/api/v1/live".into(),
        headers,
        ..Default::default()
    };
    let here = Here(s.cx.clone());
    assert_eq!(here.answer(&req).get("content-type"), Some("text/event-stream"));
    std::thread::spawn(move || {
        here.pour(&req, &mut write);
        write.shutdown(std::net::Shutdown::Both)
    });
    (keep, read)
}

#[test]
fn the_stream_sends_what_changed_and_ends_with_the_sign_in() {
    let (mut s, _) = signed_in("app-stream", "");
    let (_keep, read) = stream(&s);
    let mut lines = BufReader::new(read).lines().map_while(Result::ok);
    assert_eq!(lines.next().as_deref(), Some("event: ready"));
    let next = |lines: &mut dyn Iterator<Item = String>, name: &str| -> Value {
        while let Some(line) = lines.next() {
            if line == "event: change" {
                let data = lines.next().unwrap();
                let said: Value = serde_json::from_str(data.strip_prefix("data: ").unwrap()).unwrap();
                if said["names"][0] == name {
                    return said[name].clone();
                }
            }
        }
        panic!("the stream ended before {name}");
    };
    let passcode = next(&mut lines, "state")["settings"]["passcode"].clone();
    assert_eq!(passcode["digits"], 6);
    assert!(passcode["mark"].as_str().is_some_and(|m| m.len() >= 8 && !m.contains("$argon2")), "{passcode}");
    let numbers = next(&mut lines, "numbers");
    assert!(numbers["mem"].is_f64() && numbers["now"].is_i64(), "{numbers}");
    // a change reaches the page by itself
    cestmoi::app::passcode::set(s.cx.host.as_ref(), &db(&s), "24681012").unwrap();
    s.cx.live.stir();
    let changed = loop {
        let now = next(&mut lines, "state")["settings"]["passcode"].clone();
        if now["digits"] == 8 {
            break now;
        }
    };
    assert_ne!(changed["mark"], passcode["mark"], "a device knows that its check of the passcode is an old one");
    // one that the state does not hold is said too: an approval that is open asks for itself again
    s.cx.live.stir();
    next(&mut lines, "more");
    // signed out, it is over
    assert_eq!(s.post("/api/v1/signout", &json!({})).0, 200);
    assert!(lines.by_ref().take(20).count() < 20, "the stream goes on");
    assert_eq!(s.get("/api/v1/state").status, 401);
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
    assert!(whole(ask("/api/v1/state", "")).starts_with("HTTP/1.1 401"));
    assert!(whole(ask("/api/v1/state", &cookie)).contains("\"pages\":\"all\""));
    // the stream comes in pieces, as it is written
    let mut live = BufReader::new(ask("/api/v1/live", &cookie));
    let mut head = String::new();
    while live.read_line(&mut head).unwrap() > 2 {}
    assert!(head.contains("transfer-encoding: chunked") && head.contains("text/event-stream"), "{head}");
    let mut seen = String::new();
    while !seen.contains("[\"numbers\"]") {
        assert!(live.read_line(&mut seen).unwrap() > 0, "it ended: {seen}");
    }
    assert!(seen.contains("event: ready") && seen.contains("[\"state\"]"));
    drop(live);
    // moi stopped: its socket is gone. The pages still open, and are told
    s.fixture.remove_file(Path::new(cestmoi::mcp::serve::SOCKET)).unwrap();
    let state = whole(ask("/api/v1/state", &cookie));
    assert!(
        state.starts_with("HTTP/1.1 503") && state.contains("\"code\":\"stopped\"") && state.contains("retry-after"),
        "{state}"
    );
    assert!(whole(ask("/server", &cookie)).contains("<title>moi</title>"));
}

// ------------------------------------------------------------------------------------- getting in

#[test]
fn a_device_stays_signed_in_until_it_was_not_used_for_30_days() {
    let (mut s, mut phone) = signed_in("app-sessions", "");
    for _ in 0..3 {
        s.fixture.advance(Duration::from_secs(29 * 86_400));
        let r = s.get("/api/v1/state");
        assert_eq!(r.status, 200);
        assert!(r.get("set-cookie").unwrap().contains("Max-Age=2592000"), "it gets its whole time again");
    }
    s.fixture.advance(Duration::from_secs(31 * 86_400));
    let r = s.get("/api/v1/state");
    let said: Value = serde_json::from_slice(&r.body).unwrap();
    assert_eq!((r.status, &said["error"]["code"]), (401, &json!("signed_out")));
    assert_eq!(s.sign(&mut phone, "signin", json!({})).0, 200);
    assert_eq!(s.get("/api/v1/state").status, 200);
}

#[test]
fn a_passkey_that_is_removed_signs_its_devices_out() {
    let (mut s, mut phone) = signed_in("app-passkeys", "");
    let first = s.cookie.clone();
    let id = s.json("/api/v1/state")["settings"]["passkeys"][0]["id"].as_str().unwrap().to_string();
    // another device, let in with the link of the terminal
    s.cookie = None;
    s.fixture.advance(Duration::from_secs(5));
    let other = Phone::new();
    s.first_passkey(&other);
    let second = s.cookie.clone();
    s.cookie = first;
    let keys = s.json("/api/v1/state")["settings"]["passkeys"].clone();
    let gone = keys.as_array().unwrap().iter().find(|k| k["id"] != json!(id)).unwrap()["id"].clone();
    assert_eq!(s.act(Some(&mut phone), "passkey remove", json!({ "id": gone })).0, 200);
    s.cookie = second;
    assert_eq!(s.get("/api/v1/state").status, 401);
}

/// Without a passcode the last passkey is the only way in, and stays.
#[test]
fn the_only_way_in_is_not_removed() {
    let (mut s, mut phone) = signed_in("app-only-way", "");
    let id = s.json("/api/v1/state")["settings"]["passkeys"][0]["id"].clone();
    db(&s).conn().execute("DELETE FROM mcp_secrets", []).unwrap();
    assert_eq!(s.act(Some(&mut phone), "passkey remove", json!({ "id": id })).0, 409);
    // the user has only a passkey: it lets them in, and lets them choose a passcode
    s.cookie = None;
    let now = s.json("/api/v1/instance");
    assert_eq!((&now["configured"], &now["passcode"], &now["passkeys"]), (&json!(true), &Value::Null, &json!(true)));
    assert_eq!(s.post("/api/v1/signin", &json!({ "passcode": "123456" })).1["error"]["code"], "no_passcode");
    assert_eq!(s.sign(&mut phone, "signin", json!({})).0, 200);
    assert_eq!(s.post("/api/v1/passcode", &json!({ "new": "8642097" })).1["error"]["code"], "needs_proof");
    let proof = s.proof(&mut phone, "passcode").unwrap();
    assert_eq!(s.post("/api/v1/passcode", &json!({ "new": "8642097", "proof": proof })).0, 200);
    assert_eq!(s.json("/api/v1/instance")["passcode"]["digits"], 7);
    assert_eq!(s.act(Some(&mut phone), "passkey remove", json!({ "id": id })).0, 200);
    s.cookie = None;
    assert_eq!(s.post("/api/v1/signin", &json!({ "passcode": "8642097" })).0, 200);
}

/// The link of `moi app passcode` works once and for ten minutes, and changes nothing but the passcode.
#[test]
fn the_link_from_the_server_sets_a_passcode_once() {
    let (mut s, mut phone) = signed_in("app-link", "");
    let kept = s.cookie.clone();
    let code = s.setup_code();
    s.cookie = None;
    for bad in ["12345", "1234567890123", "12a456", ""] {
        assert_eq!(s.post("/api/v1/setup", &json!({ "code": code, "new": bad })).0, 400, "{bad}");
    }
    assert_eq!(s.post("/api/v1/setup", &json!({ "code": "x", "new": "135790" })).0, 410);
    assert_eq!(s.post("/api/v1/setup", &json!({ "code": code, "new": "135790" })).0, 200);
    assert_eq!(s.get("/api/v1/state").status, 200, "it signs in");
    assert_eq!(s.post("/api/v1/setup", &json!({ "code": code, "new": "135791" })).0, 410);
    assert_eq!(s.get(&format!("/api/v1/setup/{code}")).status, 410);
    let late = s.setup_code();
    s.fixture.advance(Duration::from_secs(601));
    assert_eq!(s.post("/api/v1/setup", &json!({ "code": late, "new": "111111" })).0, 410);
    s.cookie = kept;
    assert_eq!(s.get("/api/v1/state").status, 200, "what was signed in stays");
    assert_eq!(s.sign(&mut phone, "signin", json!({})).0, 200);
    assert_eq!(s.post("/api/v1/signin", &json!({ "passcode": crate::connector::PASSCODE })).0, 403);
}

/// Another passcode is chosen by whoever knows the one there is; the devices stay signed in.
#[test]
fn a_passcode_is_changed_with_the_one_there_is() {
    let (mut s, _) = signed_in("app-passcode", "");
    let change = |was: &str, new: &str| json!({ "new": new, "proof": { "passcode": was } });
    assert_eq!(s.post("/api/v1/passcode", &change("000000", "135790")).1["error"]["code"], "wrong_passcode");
    assert_eq!(s.post("/api/v1/passcode", &change(crate::connector::PASSCODE, "123")).0, 400);
    assert_eq!(s.post("/api/v1/passcode", &change(crate::connector::PASSCODE, "135790246802")).0, 200);
    assert_eq!(s.get("/api/v1/state").status, 200);
    assert_eq!(s.json("/api/v1/instance")["passcode"]["digits"], 12);
}

/// Every device is listed by the browser it is, and signed out by itself or with all the others.
#[test]
fn devices_are_signed_out_one_by_one_or_all_at_once() {
    let (mut s, _) = signed_in("app-devices", "");
    let first = s.cookie.clone();
    let come = |s: &mut Server, agent: &str| {
        s.cookie = None;
        let body = json!({ "passcode": crate::connector::PASSCODE }).to_string();
        let r = s.send("POST", "/api/v1/signin", &[("origin", ORIGIN), ("user-agent", agent)], body.as_bytes());
        s.cookie = r.get("set-cookie").map(|c| c.split(';').next().unwrap().to_string());
        s.cookie.clone()
    };
    let mac = come(
        &mut s,
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/140.0 Safari/537.36",
    );
    let home = come(
        &mut s,
        "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Mobile/15E148",
    );
    s.cookie.clone_from(&first);
    let devices = |s: &Server| s.json("/api/v1/state")["settings"]["devices"].clone();
    let all = devices(&s);
    let names: Vec<&str> = all.as_array().unwrap().iter().map(|d| d["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"Chrome on Mac") && names.contains(&"moi on iPhone"), "{names:?}");
    assert_eq!(all.as_array().unwrap().iter().filter(|d| d["here"] == true).count(), 1);
    let id = all.as_array().unwrap().iter().find(|d| d["name"] == "Chrome on Mac").unwrap()["id"].clone();
    assert_eq!(s.act(None, "device out", json!({ "id": id })).0, 200);
    s.cookie = mac;
    assert_eq!(s.get("/api/v1/state").status, 401);
    s.cookie = first;
    assert_eq!(devices(&s).as_array().unwrap().len(), 2);
    assert_eq!(s.post("/api/v1/signout", &json!({ "everywhere": true })).0, 200);
    s.cookie = home;
    assert_eq!(s.get("/api/v1/state").status, 401);
}

/// A token does what the app does. It lets nobody in or out, and what is risky needs the passcode with it.
#[test]
fn a_token_does_what_the_app_does_and_lets_nobody_in() {
    let (mut s, _) = signed_in("app-token", "");
    let make = json!({ "what": "token make", "about": { "name": "iPhone app" }, "proof": { "passcode": crate::connector::PASSCODE } });
    let (status, said) = s.post("/api/v1/act", &make);
    assert_eq!(status, 200, "{said}");
    let token = said["token"].as_str().unwrap().to_string();
    assert!(token.starts_with("moi_") && token.len() > 40);
    assert_eq!(said["address"], ORIGIN);
    // the token itself is nowhere but in this answer
    let state = s.json("/api/v1/state");
    let one = state["settings"]["tokens"][0].clone();
    assert_eq!((&one["name"], &one["last"]), (&json!("iPhone app"), &Value::Null));
    assert!(token.starts_with(one["starts"].as_str().unwrap()) && !state.to_string().contains(&token));
    let kept: String = db(&s).conn().query_row("SELECT hash FROM app_tokens", [], |r| r.get(0)).unwrap();
    assert!(!token.contains(&kept) && kept.len() == 64);
    // from here on without the browser
    let cookie = s.cookie.take();
    let act = |s: &Server, what: &str, about: Value, proof: Value| {
        with_token(s, &token, "POST", "/api/v1/act", &json!({ "what": what, "about": about, "proof": proof }))
    };
    assert_eq!(with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).0, 200);
    assert_eq!(act(&s, "monitors mute", json!({ "app": "bookorbit", "for": "1h" }), Value::Null).0, 200);
    soon("its name in the log", || s.moi(&["log"]).contains("you, iPhone app"));
    let secret = json!({ "id": "kuma_password" });
    assert_eq!(act(&s, "secret show", secret.clone(), Value::Null).1["error"]["code"], "needs_proof");
    assert_eq!(
        act(&s, "secret show", secret.clone(), json!({ "passcode": "000000" })).1["error"]["code"],
        "wrong_passcode"
    );
    let (status, said) = act(&s, "secret show", secret, json!({ "passcode": crate::connector::PASSCODE }));
    assert!(status == 200 && said["value"].is_string());
    // who may come in is not its to say alone; what is a browser's own not with the passcode either
    let right = json!({ "passcode": crate::connector::PASSCODE });
    for what in acts::OWNER {
        let (status, said) = act(&s, what, json!({ "id": one["id"], "name": "x" }), Value::Null);
        assert_eq!((status, &said["error"]["code"]), (403, &json!("needs_proof")), "{what}");
    }
    for what in acts::BROWSER {
        let (status, said) = act(&s, what, json!({ "on": true }), right.clone());
        assert_eq!((status, &said["error"]["code"]), (403, &json!("not_for_tokens")), "{what}");
    }
    for path in ["passkeys", "push", "rang"] {
        let (status, said) =
            with_token(&s, &token, "POST", &format!("/api/v1/{path}"), &json!({ "new": "111111", "proof": right }));
        assert_eq!((status, &said["error"]["code"]), (403, &json!("not_for_tokens")), "{path}");
    }
    // it is no grant of the connector
    let auth = format!("Bearer {token}");
    let ping = br#"{"jsonrpc":"2.0","id":1,"method":"ping"}"#;
    assert_eq!(s.send("POST", "/mcp", &[("authorization", &auth)], ping).status, 401);
    // its stream ends when it is stopped, and whatever comes with it is shut out
    let (_keep, read) = stream_of(&s, vec![("authorization".into(), auth)]);
    let mut lines = BufReader::new(read).lines().map_while(Result::ok);
    assert_eq!(lines.next().as_deref(), Some("event: ready"));
    s.cookie.clone_from(&cookie);
    assert_eq!(s.act(None, "token stop", json!({ "id": one["id"] })).0, 200);
    assert!(lines.by_ref().take(40).count() < 40, "the stream goes on");
    let (status, said) = with_token(&s, &token, "GET", "/api/v1/state", &Value::Null);
    assert_eq!((status, &said["error"]["code"]), (401, &json!("signed_out")));
    // a cookie beside a token that is no good counts for nothing
    let both = s.send("GET", "/api/v1/state", &[("authorization", "Bearer moi_nothing")], b"");
    assert_eq!(both.status, 401);
}

/// What a token may do only with the passcode in the same request: each address and button, and what
/// each needs to be done.
fn with_the_passcode() -> Vec<(&'static str, Value)> {
    let act = |what: &str, about: Value| ("act", json!({ "what": what, "about": about }));
    vec![
        act("token make", json!({ "name": "Watch" })),
        act("token stop", json!({ "id": "OTHER" })),
        act("device out", json!({ "id": "DEVICE" })),
        act("passkey remove", json!({ "id": "PASSKEY" })),
        ("passcode", json!({ "new": "135790" })),
        ("signout", json!({ "everywhere": true })),
        ("signout", json!({})),
    ]
}

/// A moi with a browser and a passkey, two tokens, and the ids that are in the requests above.
fn with_two_tokens(test: &str) -> (Server, String, impl Fn(&Value) -> Value) {
    let (s, phone) = signed_in(test, "");
    let (_, token) = devices::make_token(s.cx.host.as_ref(), &db(&s), "iPhone app", 1).unwrap();
    let (other, _) = devices::make_token(s.cx.host.as_ref(), &db(&s), "script", 2).unwrap();
    let device = devices::sessions(&db(&s))[0].id().to_string();
    let key = b64::url(&phone.id);
    let filled = move |body: &Value| {
        let text = body.to_string().replace("OTHER", &other.id).replace("DEVICE", &device).replace("PASSKEY", &key);
        serde_json::from_str(&text).unwrap()
    };
    (s, token, filled)
}

fn tries(s: &Server) -> i64 {
    db(s).conn().query_row("SELECT tries FROM mcp_secrets WHERE name = 'passcode'", [], |r| r.get(0)).unwrap()
}

/// How it stands with who may come in: any change of it shows here.
fn who_may(s: &Server) -> String {
    let d = db(s);
    let count = |table: &str| -> i64 {
        d.conn().query_row(&format!("SELECT COUNT(*) FROM {table}"), [], |r| r.get(0)).unwrap()
    };
    let hash: String =
        d.conn().query_row("SELECT value FROM mcp_secrets WHERE name = 'passcode'", [], |r| r.get(0)).unwrap();
    format!("{} {} {} {hash}", count("app_tokens"), count("app_sessions"), count("passkeys"))
}

#[test]
fn a_token_alone_or_with_a_wrong_passcode_changes_nothing_of_who_may_come_in() {
    use cestmoi::app::api::{May, ROUTES};
    let (s, token, filled) = with_two_tokens("app-proof-refused");
    assert_eq!(s.json("/api/v1/instance")["proof"], json!(["passcode"]));
    // every such address and button is among these, so a new one has to be put somewhere
    let these = with_the_passcode();
    let named = |what: &&str| these.iter().any(|(path, body)| *path == *what || body["what"] == **what);
    assert!(acts::OWNER.iter().all(named));
    assert!(ROUTES.iter().filter(|(.., may)| *may == May::Proof).all(|(_, path, _)| named(path)));
    let before = who_may(&s);
    let send = |path: &str, body: &Value| with_token(&s, &token, "POST", &format!("/api/v1/{path}"), body);
    for (path, body) in &these {
        let mut body = filled(body);
        for proof in [Value::Null, json!({}), json!({ "passcode": 402_711 }), json!({ "credential": { "id": "x" } })] {
            body["proof"] = proof;
            let (status, said) = send(path, &body);
            assert_eq!((status, &said["error"]["code"]), (403, &json!("needs_proof")), "{body}");
        }
        // in an address or a header it is none
        body["proof"] = Value::Null;
        let (auth, passcode) = (format!("Bearer {token}"), crate::connector::PASSCODE);
        let headers = [("authorization", auth.as_str()), ("x-passcode", passcode), ("proof", passcode)];
        let r = s.send("POST", &format!("/api/v1/{path}?passcode={passcode}"), &headers, body.to_string().as_bytes());
        assert_eq!(r.status, 403, "{path}");
        assert_eq!(tries(&s), 0, "it was no try");
    }
    let mut body = filled(&these[0].1);
    body["proof"] = json!({ "passcode": "908172" });
    let (status, said) = send("act", &body);
    assert_eq!((status, &said["error"]["code"]), (403, &json!("wrong_passcode")));
    assert_eq!((tries(&s), who_may(&s)), (1, before));
    // neither is anywhere: not in the answer, the log, the journal or the database
    let kept = std::fs::read(s.fixture.real_path(Path::new("/var/lib/moi/moi.db")).unwrap()).unwrap();
    let all = format!(
        "{said}{}{:?}{}",
        s.moi(&["log", "--json"]),
        s.fixture.journal_entries(),
        String::from_utf8_lossy(&kept)
    );
    assert!(!all.contains("908172") && !all.contains(crate::connector::PASSCODE));
}

#[test]
fn many_wrong_passcodes_at_once_are_five_and_a_stopped_token_is_not_asked() {
    let (mut s, token, _) = with_two_tokens("app-proof-many");
    let before = who_may(&s);
    let make = |code: &str| json!({ "what": "token make", "about": { "name": "x" }, "proof": { "passcode": code } });
    let ask = |s: &Server, token: &str, code: &str| with_token(s, token, "POST", "/api/v1/act", &make(code));
    let codes: Mutex<Vec<String>> = Mutex::default();
    std::thread::scope(|all| {
        for i in 0..24 {
            let (s, codes, token, ask) = (&s, &codes, &token, &ask);
            all.spawn(move || {
                let (_, said) = ask(s, token, &format!("9000{i:02}"));
                let error = &said["error"];
                codes.lock().unwrap().push(format!("{} {}", error["code"].as_str().unwrap(), error["wrong"]));
            });
        }
    });
    let codes = codes.into_inner().unwrap();
    let n = |what: &str| codes.iter().filter(|c| *c == what).count();
    assert_eq!((n("wrong_passcode null"), n("wait true"), n("wait false")), (4, 1, 19), "{codes:?}");
    assert_eq!((tries(&s), who_may(&s)), (5, before.clone()));
    // the right one waits too, here and on the page that signs in; what needs none goes on
    let (status, said) = ask(&s, &token, crate::connector::PASSCODE);
    assert_eq!((status, &said["error"]["code"]), (429, &json!("wait")));
    assert_eq!(with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).0, 200);
    assert_eq!(s.get("/api/v1/state").status, 200);
    let cookie = s.cookie.take();
    assert_eq!(s.post("/api/v1/signin", &json!({ "passcode": crate::connector::PASSCODE })).0, 429);
    s.cookie = cookie;
    // a stopped token learns nothing about it, and counts nothing
    s.fixture.advance(Duration::from_secs(31));
    let id = devices::tokens(&db(&s)).iter().find(|t| t.name == "iPhone app").unwrap().id.clone();
    assert!(devices::remove_token(&db(&s), &id).unwrap());
    for code in ["900099", crate::connector::PASSCODE] {
        let (status, said) = ask(&s, &token, code);
        assert_eq!((status, &said["error"]["code"]), (401, &json!("signed_out")));
    }
    assert_eq!(tries(&s), 5);
}

/// A token that is stopped while its request is on the way is a stopped one: nothing is done, and its passcode is
/// no try. Another try holds the only place there is, until this one waits behind it and is stopped.
#[test]
fn a_token_that_is_stopped_while_its_passcode_waits_does_nothing() {
    use cestmoi::app::passcode::{self, No};
    use std::sync::mpsc::channel;
    for (code, risky) in [(crate::connector::PASSCODE, false), ("900001", false), (crate::connector::PASSCODE, true)] {
        let place = format!("app-proof-race-{code}-{risky}");
        let (s, token, filled) = with_two_tokens(&place);
        let id = devices::tokens(&db(&s)).iter().find(|t| t.name == "iPhone app").unwrap().id.clone();
        let (at_it, holds) = channel();
        let (go, may_go) = channel::<()>();
        let now = cestmoi::host::unix_seconds(s.cx.host.now());
        let what = if risky { "secret show" } else { "token make" };
        let body =
            filled(&json!({ "what": what, "about": { "name": "x", "id": "r2_key" }, "proof": { "passcode": code } }));
        let before = who_may(&s);
        let (status, said) = std::thread::scope(|all| {
            let other = db(&s);
            all.spawn(move || {
                let first = std::cell::Cell::new(true);
                let held = || {
                    if first.take() {
                        at_it.send(()).unwrap();
                        may_go.recv().unwrap();
                    }
                    Ok(true)
                };
                passcode::check(&other, crate::connector::PASSCODE, now, &held).unwrap();
            });
            holds.recv().unwrap();
            let asks = all.spawn(|| with_token(&s, &token, "POST", "/api/v1/act", &body));
            // it was let in, and waits for its passcode's turn
            let used = || devices::tokens(&db(&s)).iter().any(|t| t.id == id && t.used.is_some());
            while !used() {
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(devices::remove_token(&db(&s), &id).unwrap());
            go.send(()).unwrap();
            asks.join().unwrap()
        });
        assert_eq!((status, &said["error"]["code"]), (401, &json!("signed_out")), "{said}");
        let after = before.replacen("2 ", "1 ", 1);
        assert_eq!((tries(&s), who_may(&s)), (0, after));
    }
    // stopped while it is looked at: the same, right or wrong
    let (s, ..) = with_two_tokens("app-proof-race-late");
    for code in [crate::connector::PASSCODE, "900001"] {
        let first = std::cell::Cell::new(true);
        assert_eq!(passcode::check(&db(&s), code, 1_000_000, &|| Ok(first.take())), Err(No::Stopped));
        assert_eq!(tries(&s), 0);
    }
}

/// Two changes at once are one after the other: what proved the second is the wrong one by then. And who was
/// stopped within the slow part changes nothing.
#[test]
fn a_passcode_is_changed_in_its_turn() {
    use cestmoi::app::passcode::{self, No};
    let (s, token, _) = with_two_tokens("app-proof-two");
    let old = crate::connector::PASSCODE;
    let send = |new: &str| {
        let body = json!({ "new": new, "proof": { "passcode": old } });
        with_token(&s, &token, "POST", "/api/v1/passcode", &body)
    };
    let all: Vec<(u16, Value)> = std::thread::scope(|t| {
        let both = ["777777", "888888"].map(|new| t.spawn(move || send(new)));
        both.into_iter().map(|one| one.join().unwrap()).collect()
    });
    let won = all.iter().position(|(status, _)| *status == 200).expect("one is changed");
    assert_eq!((all[1 - won].0, &all[1 - won].1["error"]["code"]), (403, &json!("wrong_passcode")), "{all:?}");
    assert_eq!(tries(&s), 0, "it was the right one when it was sent");
    let now = ["777777", "888888"][won];
    passcode::check(&db(&s), now, 1_000_000, &|| Ok(true)).unwrap();

    let asked = std::cell::Cell::new(0);
    let twice = || {
        asked.set(asked.get() + 1);
        Ok(asked.get() < 3)
    };
    let host = s.cx.host.as_ref();
    assert_eq!(passcode::change(host, &db(&s), Some(now), "999999", 1_000_000, &twice), Err(No::Stopped));
    passcode::check(&db(&s), now, 1_000_000, &|| Ok(true)).unwrap();
}

/// A database that cannot say who asks shuts nobody out: an app forgets a token that is refused. And one
/// that cannot be written stops no token, and says so.
#[test]
fn what_cannot_be_looked_up_or_kept_is_said() {
    let (s, token, filled) = with_two_tokens("app-untold");
    let code = json!({ "passcode": crate::connector::PASSCODE });
    let all = db(&s);
    let stop = filled(&json!({ "proof": code, "what": "token stop", "about": { "id": devices::tokens(&all)[0].id } }));
    all.conn()
        .execute_batch("CREATE TRIGGER no BEFORE DELETE ON app_tokens BEGIN SELECT RAISE(ABORT, 'full'); END")
        .unwrap();
    for (path, body) in [("signout", json!({ "proof": code })), ("act", stop)] {
        let (status, said) = with_token(&s, &token, "POST", &format!("/api/v1/{path}"), &body);
        assert!(status >= 400 && said.to_string().contains("still works"), "{path}: {status} {said}");
    }
    assert_eq!(with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).0, 200);
    all.conn().execute_batch("DROP TRIGGER no; ALTER TABLE app_tokens RENAME TO away").unwrap();
    for (method, path) in [("GET", "state"), ("POST", "passcode"), ("POST", "push/app/test")] {
        let (status, said) = with_token(&s, &token, method, &format!("/api/v1/{path}"), &json!({ "proof": code }));
        assert_eq!(status, 503, "{path}: {said}");
    }
    let r = s.send("GET", "/api/v1/state", &[("authorization", &format!("Bearer {token}"))], b"");
    assert_eq!(r.headers.iter().filter(|(name, _)| name == "retry-after").count(), 1, "{:?}", r.headers);
    all.conn().execute_batch("ALTER TABLE away RENAME TO app_tokens").unwrap();
    assert_eq!(with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).0, 200);
}

#[test]
fn a_token_with_the_passcode_does_what_a_signed_in_browser_does() {
    let (mut s, token, filled) = with_two_tokens("app-proof-right");
    let send = |s: &Server, path: &str, body: &Value, code: &str| {
        let mut body = filled(body);
        body["proof"] = json!({ "passcode": code });
        with_token(s, &token, "POST", &format!("/api/v1/{path}"), &body)
    };
    let these = with_the_passcode();
    let old = crate::connector::PASSCODE;
    let state = with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).1;
    let marked: Vec<Value> =
        state["settings"]["tokens"].as_array().unwrap().iter().map(|t| t["this"].clone()).collect();
    assert_eq!(marked, [json!(true), json!(false)]);
    let (status, said) = send(&s, "act", &these[0].1, old);
    let made = said["token"].as_str().unwrap_or_default().to_string();
    assert!(status == 200 && made.starts_with("moi_"), "{said}");
    assert_eq!(with_token(&s, &made, "GET", "/api/v1/state", &Value::Null).0, 200);
    assert_eq!(devices::tokens(&db(&s)).len(), 3);
    assert_eq!(send(&s, "act", &these[1].1, old).0, 200);
    assert_eq!(devices::tokens(&db(&s)).iter().filter(|t| t.name == "script").count(), 0);
    // another passcode: nobody is signed out by it, and the new one counts at once
    let (status, said) = send(&s, "passcode", &json!({ "new": "12" }), old);
    assert_eq!((status, &said["error"]["code"]), (400, &json!("not_understood")));
    assert_eq!(send(&s, "passcode", &these[4].1, old).0, 200);
    assert_eq!(s.get("/api/v1/state").status, 200, "the browser goes on");
    assert_eq!(with_token(&s, &made, "GET", "/api/v1/state", &Value::Null).0, 200, "every token goes on");
    let (status, said) = send(&s, "act", &these[0].1, old);
    assert_eq!((status, &said["error"]["code"]), (403, &json!("wrong_passcode")));
    let new = "135790";
    // a browser needs none for this, and goes on needing none
    assert_eq!(send(&s, "act", &these[2].1, new).0, 200);
    assert_eq!(s.get("/api/v1/state").status, 401, "the browser is out");
    assert_eq!(send(&s, "act", &these[3].1, new).0, 200);
    assert_eq!(db(&s).conn().query_row("SELECT COUNT(*) FROM passkeys", [], |r| r.get::<_, i64>(0)), Ok(0));
    s.cookie = None;
    assert_eq!(s.post("/api/v1/signin", &json!({ "passcode": new })).0, 200);
    assert_eq!(send(&s, "signout", &these[5].1, new).0, 200);
    assert_eq!(s.get("/api/v1/state").status, 401);
    assert_eq!(with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).0, 200, "tokens go on");
    // signing out here is the end of the token that asks, and of no other
    assert_eq!(send(&s, "signout", &these[6].1, new).0, 200);
    assert_eq!(with_token(&s, &token, "GET", "/api/v1/state", &Value::Null).0, 401);
    assert_eq!(with_token(&s, &made, "GET", "/api/v1/state", &Value::Null).0, 200);
}

/// `openapi.json` holds every address and every button, and nothing that is not there; whatever is asked
/// wrongly is refused in the one shape, with a sentence.
#[test]
fn the_api_is_described_whole_and_refuses_in_one_shape() {
    let (mut s, _) = signed_in("app-openapi", "");
    let doc = s.json("/api/v1/openapi.json");
    let mut described: Vec<(String, String)> = Vec::new();
    for (path, methods) in doc["paths"].as_object().unwrap() {
        for (method, about) in methods.as_object().unwrap() {
            assert!(about["summary"].as_str().is_some_and(|w| w.len() > 10), "{method} {path} says nothing");
            assert!(about["responses"]["200"].is_object() || path.ends_with("/live"), "{method} {path}");
            described.push((method.to_uppercase(), path.trim_start_matches("/api/v1/").to_string()));
        }
    }
    let mut there: Vec<(String, String)> =
        cestmoi::app::api::ROUTES.iter().map(|(m, p, _)| ((*m).to_string(), (*p).to_string())).collect();
    described.sort();
    there.sort();
    assert_eq!(described, there);
    let buttons: Vec<&str> = doc["components"]["schemas"]["Act"]["oneOf"]
        .as_array()
        .unwrap()
        .iter()
        .map(|b| b["properties"]["what"]["const"].as_str().unwrap())
        .collect();
    assert_eq!(buttons, acts::ALL);
    // nobody
    s.cookie = None;
    for (method, path, may) in cestmoi::app::api::ROUTES {
        let path = format!("/api/v1/{}", path.replace(['{', '}'], ""));
        let r = s.send(method, &path, &[("origin", ORIGIN)], b"{}");
        let said: Value = serde_json::from_slice(&r.body).unwrap_or(Value::Null);
        if *may != cestmoi::app::api::May::Anybody {
            assert_eq!(r.status, 401, "{method} {path}");
        }
        if r.status != 200 {
            let words = said["error"]["message"].as_str().unwrap_or_default();
            assert!(said["error"]["code"].is_string() && words.ends_with('.') && words.len() > 12, "{path}: {said}");
        }
    }
    let said = s.json("/api/v1/nothing");
    assert_eq!(said["error"]["code"], "not_found");
    assert_eq!(s.send("DELETE", "/api/v1/state", &[("origin", ORIGIN)], b"").status, 405);
    for sent in [&b"{"[..], b"[]", b"what=backup"] {
        let r = s.send("POST", "/api/v1/act", &[("origin", ORIGIN)], sent);
        assert_eq!(r.status, 400, "{}", String::from_utf8_lossy(sent));
    }
    // another site's page
    let r = s.send("POST", "/api/v1/signin", &[("origin", "https://evil.example")], b"{}");
    assert_eq!(r.status, 403);
}

/// A session of the connector is not the user: none of its tokens opens the app.
#[test]
fn a_chat_s_token_does_not_open_the_app() {
    let (mut s, mut phone) = signed_in("app-chat", "");
    let app = granted(&mut s, &mut phone, "exec");
    s.cookie = None;
    for path in ["/api/v1/state", "/api/v1/state", "/api/v1/live", "/api/v1/approval/x"] {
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
    let settings = |s: &Server| s.json("/api/v1/state")["settings"].clone();
    assert_eq!((&settings(&s)["here_rings"], &settings(&s)["none_rings"]), (&json!(true), &json!(false)));
    let gone = rings(&mut s, "410 Gone");
    assert_eq!(gone.sent.lock().unwrap().len(), 1);
    assert_eq!((&settings(&s)["here_rings"], &settings(&s)["none_rings"]), (&json!(false), &json!(true)));
}

/// One switch in Settings: nothing goes to this browser any more, and moi doesn't ask for it back.
#[test]
fn a_browser_that_wants_none_gets_none_and_is_not_asked_again() {
    let (mut s, _) = signed_in("app-hush", "");
    let ring = rings(&mut s, "201 Created");
    let cookie = s.cookie.clone().unwrap();
    let headers = [("origin", ORIGIN), ("cookie", cookie.as_str())];
    assert_eq!(s.send("DELETE", "/api/v1/push", &headers, b"").status, 200);
    let settings = s.json("/api/v1/state")["settings"].clone();
    assert_eq!((&settings["here_rings"], &settings["none_rings"]), (&json!(false), &json!(false)));
    assert_eq!(settings["ringing"], json!([]));
    let sent = ring.sent.lock().unwrap().len();
    assert_eq!(sent, 1, "the test when it was switched on, and nothing since");
}

const SAFARI: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 18_0 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.0 Mobile/15E148 Safari/604.1";
const CHROME: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 15_0) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/143.0.0.0 Safari/537.36";

/// Somebody at another browser: what it is answered, and the cookie it has then.
fn at(s: &Server, agent: &str, cookie: Option<&str>, path: &str, body: &Value) -> (u16, Option<String>) {
    let mut headers = vec![("origin", ORIGIN), ("content-type", "application/json"), ("user-agent", agent)];
    headers.extend(cookie.map(|c| ("cookie", c)));
    let r = s.send("POST", path, &headers, body.to_string().as_bytes());
    (r.status, r.get("set-cookie").map(|c| c.split(';').next().unwrap().to_string()))
}

/// The sign-ins the devices were told of.
fn told(s: &Server) -> Vec<String> {
    said(s).into_iter().filter(|p| p.starts_with("New sign-in")).collect()
}

fn news(name: &str) -> String {
    format!("New sign-in | {name} signed in to moi. If that was not you, sign it out in Settings. | /settings/devices")
}

/// A browser that was not signed in signs in, whichever way it comes: every device hears of it once.
#[test]
fn a_new_sign_in_rings_every_device() {
    let (mut s, mut phone) = signed_in("app-new-sign-in", "");
    let ring = rings(&mut s, "201 Created");
    // it doesn't want to hear that something is down: this is something else
    assert_eq!(s.act(None, "push down", json!({ "on": false })).0, 200);
    let mine = s.cookie.take();
    let (before, heard) = (told(&s).len(), || ring.sent.lock().unwrap().len() - 1); // but for the test itself
    let passcode = json!({ "passcode": PASSCODE });

    // with the passcode
    assert_eq!(at(&s, CHROME, None, "/api/v1/signin", &passcode).0, 200);
    // with a passkey
    let proof = s.proof(&mut phone, "signin").unwrap();
    assert_eq!(at(&s, SAFARI, None, "/api/v1/signin", &proof).0, 200);
    // with the one-time link
    let code = s.setup_code();
    assert_eq!(at(&s, CHROME, None, "/api/v1/setup", &json!({ "code": code, "new": PASSCODE })).0, 200);
    // by letting a chat in
    let chat = sign_up(&s, "Claude");
    let proof = s.proof(&mut phone, &format!("grant:{}", chat.client)).unwrap();
    let grant = json!({ "form": chat.fields("read"), "proof": proof });
    assert_eq!(at(&s, SAFARI, None, "/api/v1/grant", &grant).0, 200);
    let names = ["Chrome on Mac", "Safari on iPhone", "Chrome on Mac", "Safari on iPhone"];
    assert_eq!(told(&s)[before..], names.map(news));
    soon("one push for each", || heard() == 4);
    // a phone that is off has it when it is on again
    let sent = String::from_utf8_lossy(ring.sent.lock().unwrap().last().unwrap()).to_lowercase();
    assert!(sent.contains("ttl: 43200") && !sent.contains("safari"), "{sent}");
    // each says a thing of its own: none takes the place of another
    let all = push::sent(&db(&s));
    let about: std::collections::BTreeSet<_> =
        all.iter().filter(|p| p.title == "New sign-in").map(|p| p.about.clone()).collect();
    assert_eq!(about.len(), before + 4, "{about:?}");

    // the chat of a browser that is signed in is no sign-in
    s.cookie = mine;
    let _ = granted(&mut s, &mut phone, "read");
    assert_eq!(told(&s).len(), before + 4);
}

/// The same browser once more is no news while its session is good; when it had none any more, it is.
#[test]
fn the_same_browser_again_is_no_news_until_its_session_is_over() {
    let (mut s, _) = signed_in("app-same-browser", "");
    let _ring = rings(&mut s, "201 Created");
    s.cookie = None;
    let passcode = json!({ "passcode": PASSCODE });
    let before = told(&s).len();
    let (_, cookie) = at(&s, SAFARI, None, "/api/v1/signin", &passcode);
    assert_eq!(told(&s).len(), before + 1);
    let (status, again) = at(&s, SAFARI, cookie.as_deref(), "/api/v1/signin", &passcode);
    assert_eq!((status, told(&s).len()), (200, before + 1));
    // signed out
    assert_eq!(at(&s, SAFARI, again.as_deref(), "/api/v1/signout", &json!({})).0, 200);
    let (_, cookie) = at(&s, SAFARI, again.as_deref(), "/api/v1/signin", &passcode);
    assert_eq!(told(&s).len(), before + 2);
    // not used for longer than a browser stays signed in
    s.fixture.advance(Duration::from_secs(31 * 86_400));
    assert_eq!(at(&s, SAFARI, cookie.as_deref(), "/api/v1/signin", &passcode).0, 200);
    assert_eq!(told(&s).len(), before + 3);
}

#[test]
fn who_does_not_get_in_is_no_new_sign_in() {
    let (mut s, _) = signed_in("app-no-sign-in", "");
    let _ring = rings(&mut s, "201 Created");
    s.cookie = None;
    let before = told(&s).len();
    assert_eq!(at(&s, SAFARI, None, "/api/v1/signin", &json!({ "passcode": "000000" })).0, 403);
    assert_eq!(at(&s, SAFARI, None, "/api/v1/setup", &json!({ "code": "FAKEcode", "new": PASSCODE })).0, 410);
    // the passcode is right, and moi cannot keep that this browser is in
    let full = "CREATE TRIGGER full BEFORE INSERT ON app_sessions BEGIN SELECT RAISE(FAIL, 'the disk is full'); END";
    db(&s).conn().execute_batch(full).unwrap();
    let (status, cookie) = at(&s, SAFARI, None, "/api/v1/signin", &json!({ "passcode": PASSCODE }));
    assert_eq!((status, cookie), (503, None));
    assert_eq!(told(&s).len(), before);
}

/// Whoever signs in waits for no push service, and one that fails is nothing to them.
#[test]
fn a_sign_in_does_not_wait_for_its_push() {
    let passcode = json!({ "passcode": PASSCODE });
    // no device rings: as ever
    let (mut s, _) = signed_in("app-sign-in-alone", "");
    s.cookie = None;
    assert_eq!(at(&s, SAFARI, None, "/api/v1/signin", &passcode).0, 200);

    let (mut s, _) = signed_in("app-sign-in-at-once", "");
    let _ring = rings(&mut s, "201 Created");
    s.cookie = None;
    let (asked, asks) = std::sync::mpsc::channel();
    let (go_on, waits) = std::sync::mpsc::channel::<()>();
    let (asked, waits) = (Mutex::new(asked), Mutex::new(waits));
    let done = Arc::new(Mutex::new(false));
    let is_done = Arc::clone(&done);
    s.fixture.set_http_at(
        "web.push.apple.com:443",
        Arc::new(move |_, _| {
            asked.lock().unwrap().send(()).unwrap();
            // it doesn't answer until the test lets it, which is after the sign-in was answered
            let _ = waits.lock().unwrap().recv_timeout(Duration::from_secs(60));
            *is_done.lock().unwrap() = true;
            b"HTTP/1.1 500 Oops\r\nContent-Length: 0\r\n\r\n".to_vec()
        }),
    );
    assert_eq!(at(&s, SAFARI, None, "/api/v1/signin", &passcode).0, 200);
    asks.recv_timeout(Duration::from_secs(20)).expect("the push is on its way");
    assert!(!*done.lock().unwrap(), "the sign-in was answered before the push service answered");
    go_on.send(()).unwrap();
    soon("the push service answers", || *done.lock().unwrap());
    drop(go_on);
    assert_eq!(at(&s, SAFARI, None, "/api/v1/signin", &passcode).0, 200);
}

/// The cookie opens moi, and its hash is what is kept of it: neither is in a push, nor in what moi writes down.
#[test]
fn a_new_sign_in_says_nothing_that_opens_moi() {
    let (mut s, _) = signed_in("app-sign-in-says", "");
    let _ring = rings(&mut s, "201 Created");
    s.cookie = None;
    let (_, cookie) = at(&s, SAFARI, None, "/api/v1/signin", &json!({ "passcode": PASSCODE }));
    let cookie = cookie.unwrap().split_once('=').unwrap().1.to_string();
    let hash = cestmoi::mcp::store::hash(&cookie);
    let push = push::sent(&db(&s)).pop().unwrap();
    let id = devices::sessions(&db(&s)).into_iter().find(|x| x.hash == hash).unwrap().id().to_string();
    assert_eq!(push.about, format!("sign-in {id}"));
    let log = s.moi(&["log", "--json"]) + &format!("{push:?}{:?}", s.fixture.journal_entries());
    assert!(!log.contains(&cookie) && !log.contains(&hash), "{log}");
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
    // a device that doesn't ring has nothing to keep this for, and that is said
    assert_eq!(s.act(None, "push down", json!({ "on": false })).0, 409);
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
    let g = s.json("/api/v1/graph?metric=mem&range=24h");
    assert_eq!(g["values"].as_array().unwrap().len(), 97);
    assert_eq!(g["values"][50], 6.0);
    assert!(g["max"].as_f64().unwrap() > 15.0);
    assert_eq!(s.json("/api/v1/graph?metric=shoes&range=24h")["error"]["code"], "not_done");
    assert_eq!(s.json("/api/v1/graph?metric=mem&range=1y")["error"]["code"], "not_done");
}

#[test]
fn the_backup_says_how_far_it_is() {
    use cestmoi::backup::progress::{self, Step};
    let (s, _) = signed_in("app-backup", "");
    let db = db(&s);
    let now = cestmoi::host::unix_seconds(s.cx.host.now());
    let step = |s: &Server| {
        s.cx.live.stale(&["backups"]);
        s.json("/api/v1/state");
        std::thread::sleep(Duration::from_millis(60));
        s.json("/api/v1/state")["backups"].clone()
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

/// One that goes round and round looks like one that has much to do: how long the last one took tells them apart.
#[test]
fn a_backup_that_does_not_end_is_told() {
    use cestmoi::backup::progress;
    let (s, _) = signed_in("app-backup-late", "");
    let (db, host) = (db(&s), s.cx.host.as_ref());
    let now = cestmoi::host::unix_seconds(host.now());
    let hours = |n: i64| now - n * 3600;
    let late = |started: i64| {
        let running = progress::begin(&db, started, Some("Cloudflare"));
        let said = (progress::late(host, &db), progress::read(host, &db).unwrap()["left"].clone());
        drop(running);
        said
    };
    // the first one of all may take a day
    db.conn().execute("DELETE FROM backup_runs", []).unwrap();
    assert_eq!((late(hours(7)).0, late(hours(25)).0), (None, Some((hours(25), None))));
    // after one of two and a half minutes, seven hours are too long, and nobody knows how long it still is
    db.conn()
        .execute("INSERT INTO backup_runs (at, status, message, duration_s) VALUES (?1, 'ok', 'x', 150)", [hours(30)])
        .unwrap();
    assert_eq!(late(hours(2)).0, None);
    assert_eq!(late(hours(7)), (Some((hours(7), Some(150))), Value::Null));
    // after one of two hours they are not
    db.conn().execute("UPDATE backup_runs SET duration_s = 7200", []).unwrap();
    assert_eq!(late(hours(7)).0, None);
    db.conn().execute("UPDATE backup_runs SET duration_s = 150", []).unwrap();
    let _running = progress::begin(&db, hours(7), Some("Cloudflare"));
    // (the daemon looks each minute, and writes down what it saw)
    let loaded = cestmoi::config::load(host, &s.cx.paths).unwrap();
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    cestmoi::screen::write(&s.cx.host, &loaded.config, Path::new("/etc/moi/moi.toml"), &state, &loaded.masker, false)
        .unwrap();
    s.cx.live.stale(&["server", "backups"]);
    soon("it is among what needs you", || s.json("/api/v1/state")["needs"].to_string().contains("doesn't end"));
    let needs = s.json("/api/v1/state")["needs"].clone();
    let one = needs.as_array().unwrap().iter().find(|n| n["title"] == "The backup doesn't end").unwrap();
    assert_eq!(one["go"], "/server/backups");
    assert_eq!(
        one["note"],
        "it has been running for 7h 00m, and the last one took 2m 30s; an update of moi waits for it"
    );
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
    assert_eq!((said.status, &body["error"]["code"]), (504, &json!("still_at_it")), "{body}");
    assert!(body["error"]["message"].as_str().unwrap().contains("still at it"), "{body}");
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
    let g = s.json("/api/v1/graph?metric=disk&range=1h");
    assert_eq!((&g["values"][96], &g["max"]), (&json!(3.0), &json!(15.0)), "{g}");
}

/// One second of a machine is at 69 percent, the next at 27: a page says how busy it is, not what one second was.
#[test]
fn the_numbers_of_now_are_those_of_the_last_quarter_of_a_minute() {
    let (s, _) = signed_in("app-calm", "");
    let host = s.cx.host.as_ref();
    let (mut all, mut idle) = (1_000_000_u64, 800_000_u64);
    let mut second = |busy: u64| {
        s.fixture.advance(Duration::from_secs(1));
        all += 600;
        idle += 600 - 6 * busy;
        let stat = format!("cpu  {} 0 0 {idle} 0 0 0 0 0 0\ncpu0 0 0 0 0 0 0 0 0 0 0\n", all - idle);
        s.fixture.write(Path::new("/proc/stat"), stat.as_bytes(), 0o444).unwrap();
    };
    let mut looks = metrics::Looks::default();
    second(50);
    assert_eq!(looks.now(host).cpu, None, "how busy it is takes two looks");
    let spiky = [69, 62, 41, 29, 63, 37, 27, 42, 68, 30];
    let said: Vec<f64> = spiky
        .iter()
        .cycle()
        .take(60)
        .map(|busy| {
            second(*busy);
            looks.now(host).cpu.unwrap()
        })
        .collect();
    let steps = said.windows(2).skip(15).map(|two| (two[1] - two[0]).abs());
    assert!(steps.clone().fold(0.0, f64::max) <= 4.0, "{said:?}");
    assert!(said.iter().skip(15).all(|n| (40.0..=55.0).contains(n)), "{said:?}");
    // work that really begins is all there after that quarter of a minute
    (0..15).for_each(|_| {
        second(95);
        looks.now(host);
    });
    assert!(looks.now(host).cpu.unwrap() >= 94.0);
    // nobody looked for a while: what was then is not mixed into now
    s.fixture.advance(Duration::from_secs(600));
    second(10);
    assert_eq!(looks.now(host).cpu, None);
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
        let g = s.json(&format!("/api/v1/graph?metric=amem&range={range}&of={}", app.id));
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

/// To look at every container again takes a second on a server with many: a page that opens an app has
/// just been told of all of them.
#[test]
fn a_graph_of_an_app_does_not_look_for_the_app_again() {
    let (s, _) = signed_in("app-graph-kept", "");
    let id = s.json("/api/v1/state")["apps"][0]["id"].as_str().unwrap().to_string();
    let looks = || s.fixture.docker_requests().iter().filter(|r| r.contains("/containers/")).count();
    let (before, since) = (looks(), std::time::Instant::now());
    let g = s.json(&format!("/api/v1/graph?metric=amem&range=24h&of={id}"));
    assert_eq!(g["values"].as_array().unwrap().len(), 97, "{g}");
    // what is older than this is read again behind it
    if since.elapsed() < Duration::from_secs(1) {
        assert_eq!(looks(), before);
    }
    let none = s.json("/api/v1/graph?metric=amem&range=24h&of=nothing");
    assert_eq!(none["error"]["message"], "No app has this name.", "{none}");
    assert!(s.json("/api/v1/state")["apps"][0].get("monitor_id").is_none(), "a page has no use for it");
    assert!(printed(&s, &["apps"])["apps"][0].get("monitor_id").is_none());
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
    s.json("/api/v1/state");
    std::thread::sleep(Duration::from_millis(400));
    let d = s.json("/api/v1/state");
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
    // a graph of a part of something is as high as all of it
    assert_eq!(m["last_24_hours"]["swap"]["max"], m["now"]["swap_max"]);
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

/// What runs in no container of the server is not said to be stopped, and nobody waits for it to come back.
#[test]
fn an_app_without_a_container_is_not_stopped_nor_restarted() {
    let (mut s, _) = signed_in("app-no-container", "");
    // a program of the server itself, which has a name of moi's
    let mut book = cestmoi::routes::Book::load(&db(&s));
    let name = super::alerts::name_of("desk.example.com", true, "", 8080);
    book.put(cestmoi::routes::Entry { app: "Desk".into(), ..name });
    book.save(&db(&s));
    let id = "desk";
    assert_eq!(app_of(&s, id)["containers"], 0);
    for what in ["apps restart", "apps stop", "apps start"] {
        let (status, said) = s.act(None, what, json!({ "app": id }));
        assert_eq!(status, 409, "{what}: {said}");
        assert!(said["error"]["message"].as_str().unwrap().contains("runs without a container"), "{said}");
    }
    assert!(!s.moi(&["log"]).contains("stopped: it stays off"));
}
