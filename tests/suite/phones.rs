//! Pushes to an iPhone app that is closed (ARCHITECTURE.md § The app, An iPhone app): who registers, what
//! the relay is sent, and what moi makes of its answers. The relay is a server of this file, which opens
//! what was sealed as the phone does, and checks who signed it as the dashboard does.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::collections::{BTreeMap, VecDeque};
use std::io::Write;
use std::net::{IpAddr, TcpListener};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use cestmoi::app::activity::Activities;
use cestmoi::app::phones::{self, Failed, Target};
use cestmoi::app::{devices, push};
use cestmoi::backup::progress::{self, Step};
use cestmoi::host::{FixtureHost, Host};
use cestmoi::mcp::b64;
use cestmoi::state::db::Db;
use ring::agreement::{ECDH_P256, EphemeralPrivateKey, UnparsedPublicKey, agree_ephemeral};
use ring::rand::SystemRandom;
use ring::signature::ECDSA_P256_SHA256_FIXED;
use serde_json::{Value, json};

use crate::connector::{Phone, Server, call, granted, server};

const RELAY: &str = "ci.example.org";
const AT: &str = "203.0.113.9";

/// An address the relay gave, one for each number.
fn address(n: u8) -> String {
    format!("https://{RELAY}/hooks/apps/push/{}", b64::url(&[n; 32]))
}

/// What the relay was sent.
#[derive(Clone, Debug)]
struct Got {
    path: String,
    head: BTreeMap<String, String>,
    body: Vec<u8>,
}

impl Got {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap()
    }
}

#[derive(Clone, Copy)]
enum Answer {
    Is(&'static str),
    /// Not the relay's: of a proxy before it.
    Proxy(&'static str),
    Hangs,
    /// After a second.
    Late(&'static str),
    /// Once the test lets go of it.
    Held(&'static str),
}

/// The relay of a test, and what it answers next to each address; after that it takes everything.
#[derive(Default)]
struct Relay {
    got: Mutex<Vec<Got>>,
    next: Mutex<BTreeMap<String, VecDeque<Answer>>>,
    let_go: AtomicBool,
}

impl Relay {
    fn start(host: &FixtureHost) -> Arc<Self> {
        let this = Arc::new(Self::default());
        let relay = Arc::clone(&this);
        host.set_name(RELAY, AT.parse().unwrap());
        host.set_http_at(
            &format!("{AT}:443"),
            Arc::new(move |_, request| {
                let end = request.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
                let text = String::from_utf8(request[..end].to_vec()).unwrap();
                let mut lines = text.lines();
                let path = lines.next().unwrap().split(' ').nth(1).unwrap().to_string();
                let head = lines
                    .filter_map(|l| l.split_once(": "))
                    .map(|(n, v)| (n.to_ascii_lowercase(), v.to_string()))
                    .collect();
                let is = relay.next.lock().unwrap().get_mut(&path).and_then(VecDeque::pop_front);
                relay.got.lock().unwrap().push(Got { path, head, body: request[end + 4..].to_vec() });
                match is.unwrap_or(Answer::Is("201 Created")) {
                    Answer::Is(said) => {
                        format!("HTTP/1.1 {said}\r\nX-Push-Relay: 1\r\nContent-Length: 0\r\n\r\n").into_bytes()
                    }
                    Answer::Proxy(said) => format!("HTTP/1.1 {said}\r\nContent-Length: 0\r\n\r\n").into_bytes(),
                    Answer::Late(said) => {
                        std::thread::sleep(Duration::from_secs(1));
                        format!("HTTP/1.1 {said}\r\nX-Push-Relay: 1\r\nContent-Length: 0\r\n\r\n").into_bytes()
                    }
                    Answer::Held(said) => {
                        soon("it is let go", || relay.let_go.load(Ordering::SeqCst));
                        format!("HTTP/1.1 {said}\r\nX-Push-Relay: 1\r\nContent-Length: 0\r\n\r\n").into_bytes()
                    }
                    Answer::Hangs => {
                        std::thread::sleep(Duration::from_secs(20));
                        Vec::new()
                    }
                }
            }),
        );
        this
    }

    fn answers(&self, n: u8, all: &[Answer]) {
        let path = address(n)[8 + RELAY.len()..].to_string();
        self.next.lock().unwrap().insert(path, all.iter().copied().collect());
    }

    fn got(&self, n: u8) -> Vec<Got> {
        self.got.lock().unwrap().iter().filter(|g| address(n).ends_with(&g.path)).cloned().collect()
    }

    /// Wait until so many came to an address.
    fn wait(&self, n: u8, many: usize) -> Vec<Got> {
        soon(&format!("{many} pushes to {n}"), || self.got(n).len() >= many);
        self.got(n)
    }
}

/// The phone's side of a subscription: it opens one push, as its notification service would.
struct Keys {
    mine: EphemeralPrivateKey,
    public: Vec<u8>,
}

const KUMA: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";
const AUTH: [u8; 16] = [7; 16];

impl Keys {
    fn new() -> Self {
        let mine = EphemeralPrivateKey::generate(&ECDH_P256, &SystemRandom::new()).unwrap();
        let public = mine.compute_public_key().unwrap().as_ref().to_vec();
        Self { mine, public }
    }

    fn json(&self) -> Value {
        json!({ "p256dh": b64::url(&self.public), "auth": b64::url(&AUTH) })
    }

    fn opens(self, sealed: &[u8]) -> Value {
        let (salt, rest) = sealed.split_at(16);
        let (sender, text) = rest[5..].split_at(65);
        let shared = agree_ephemeral(self.mine, &UnparsedPublicKey::new(&ECDH_P256, sender), <[u8]>::to_vec).unwrap();
        let (key, nonce) = push::keys(&shared, &AUTH, &self.public, sender, salt);
        let key = ring::aead::LessSafeKey::new(ring::aead::UnboundKey::new(&ring::aead::AES_128_GCM, &key).unwrap());
        let mut text = text.to_vec();
        let nonce = ring::aead::Nonce::assume_unique_for_key(nonce);
        let open = key.open_in_place(nonce, ring::aead::Aad::empty(), &mut text).unwrap();
        serde_json::from_slice(open.strip_suffix(b"\x02").unwrap()).unwrap()
    }
}

fn soon(what: &str, is: impl Fn() -> bool) {
    for _ in 0..1000 {
        if is() {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("it never came to: {what}");
}

fn db(s: &Server) -> Db {
    cestmoi::state::StateDir::new("/var/lib/moi").open_db(s.cx.host.as_ref()).unwrap()
}

/// moi with its app, a user who is signed in, and a relay.
fn moi(test: &str) -> (Server, Phone, Arc<Relay>) {
    let mut s = server(test, "");
    let phone = Phone::new();
    s.first_passkey(&phone);
    let relay = Relay::start(&s.fixture);
    (s, phone, relay)
}

fn token(s: &Server, name: &str) -> (String, String) {
    let (made, word) = devices::make_token(s.cx.host.as_ref(), &db(s), name, 1).unwrap();
    (made.id, word)
}

fn ask(s: &Server, token: &str, method: &str, path: &str, body: &Value) -> (u16, Value) {
    let auth = format!("Bearer {token}");
    let body = if body.is_null() { String::new() } else { body.to_string() };
    let r = s.send(method, &format!("/api/v1/{path}"), &[("authorization", &auth)], body.as_bytes());
    (r.status, serde_json::from_slice(&r.body).unwrap_or(Value::Null))
}

fn register(s: &Server, token: &str, body: &Value) {
    let (status, said) = ask(s, token, "POST", "push/app", body);
    assert_eq!((status, said), (200, json!({ "ok": true })), "{body}");
}

fn device(n: u8, wants: &[&str]) -> Value {
    json!({ "endpoint": address(n), "keys": Keys::new().json(), "wants": wants })
}

fn activity(n: u8, about: &str) -> Value {
    json!({ "kind": "activity", "endpoint": address(n), "about": about })
}

fn starts(n: u8, wants: &[&str]) -> Value {
    json!({ "kind": "activity_start", "endpoint": address(n), "wants": wants })
}

/// What is registered: the kind and the number of its address.
fn there(s: &Server) -> Vec<String> {
    ["device", "activity", "activity_start"]
        .iter()
        .flat_map(|kind| phones::targets(&db(s), kind))
        .map(|t| format!("{} {}", t.kind, b64::from_url(t.endpoint.rsplit('/').next().unwrap()).unwrap()[0]))
        .collect()
}

#[test]
fn an_iphone_app_registers_with_its_token_and_goes_with_it() {
    let (mut s, _, relay) = moi("phones-register");
    let (id, app) = token(&s, "iPhone app");
    let (_, second) = token(&s, "Another");
    // what the app names to its relay is what a browser names to its push service
    let key = s.json("/api/v1/instance")["push_key"].as_str().unwrap().to_string();
    assert_eq!(b64::from_url(&key).unwrap().len(), 65);
    assert_eq!(s.json("/api/v1/push")["key"], key);
    register(&s, &app, &device(1, &["asks", "of a newer app"]));
    register(&s, &app, &device(1, &["asks", "of a newer app"]));
    register(&s, &app, &activity(3, "backup"));
    register(&s, &app, &json!({ "kind": "activity_start", "endpoint": address(2), "of_later": 1 }));
    assert_eq!(there(&s), ["device 1", "activity 3", "activity_start 2"]);
    let kept = phones::targets(&db(&s), "device").remove(0);
    assert_eq!((kept.app.as_str(), kept.name.as_str()), (id.as_str(), "iPhone app"));
    assert!(kept.wants("asks") && !kept.wants("down"));
    // said again without `wants`, it wants everything
    register(&s, &app, &json!({ "endpoint": address(1), "keys": Keys::new().json() }));
    assert!(phones::targets(&db(&s), "device")[0].wants("down"));

    let keys = Keys::new().json();
    for wrong in [
        json!({ "keys": keys }),
        json!({ "endpoint": "https://web.push.apple.com/FAKE", "keys": keys }),
        json!({ "endpoint": address(1) }),
        json!({ "endpoint": address(1), "keys": { "p256dh": keys["p256dh"], "auth": "short" } }),
        json!({ "endpoint": address(1), "keys": keys, "kind": "watch" }),
        json!({ "endpoint": address(1), "keys": keys, "kind": 7 }),
        json!({ "endpoint": address(1), "keys": keys, "wants": "asks" }),
        json!({ "endpoint": address(1), "keys": keys, "about": "backup" }),
        json!({ "endpoint": address(1), "kind": "activity" }),
    ] {
        let (status, said) = ask(&s, &app, "POST", "push/app", &wrong);
        assert_eq!((status, &said["error"]["code"]), (400, &json!("not_understood")), "{wrong}");
    }
    // a browser has pushes of its own, and another app forgets nothing of this one's
    let mine = s.post("/api/v1/push/app", &device(1, &[]));
    assert_eq!((mine.0, &mine.1["error"]["code"]), (403, &json!("not_allowed")));
    assert_eq!(ask(&s, &second, "DELETE", "push/app", &json!({ "endpoint": address(1) })).0, 200);
    assert_eq!(there(&s).len(), 3);
    assert_eq!(ask(&s, &app, "DELETE", "push/app", &json!({ "endpoint": address(1) })).0, 200);
    assert_eq!(there(&s), ["activity 3", "activity_start 2"]);

    // a token that is stopped takes all of it along
    register(&s, &second, &device(1, &[]));
    assert_eq!(s.act(None, "token stop", json!({ "id": id })).0, 200);
    assert_eq!(there(&s), ["device 1"]);
    assert!(relay.got.lock().unwrap().is_empty());
}

/// Only an address as a relay gives one is taken: whoever holds a token has moi ask it.
#[test]
fn only_an_address_of_a_relay_is_one() {
    let key = b64::url(&[1; 32]);
    let short = b64::url(&[1; 31]);
    for (address, name) in [
        (format!("https://ci.example.com/hooks/apps/push/{key}"), Some("ci.example.com")),
        (format!("http://ci.example.com/hooks/apps/push/{key}"), None),
        (format!("https://ci.example.com:8443/hooks/apps/push/{key}"), None),
        (format!("https://me@ci.example.com/hooks/apps/push/{key}"), None),
        (format!("https://127.0.0.1/hooks/apps/push/{key}"), None),
        (format!("https://2130706433/hooks/apps/push/{key}"), None),
        (format!("https://[::1]/hooks/apps/push/{key}"), None),
        (format!("https://localhost/hooks/apps/push/{key}"), None),
        (format!("https://ci.example.com/admin/hooks/apps/push/{key}"), None),
        (format!("https://ci.example.com/hooks/apps/push/{key}?x=1"), None),
        (format!("https://ci.example.com/hooks/apps/push/{key}/x"), None),
        (format!("https://ci.example.com/hooks/apps/push/{short}"), None),
        (format!("https://{}.com/hooks/apps/push/{key}", "a".repeat(300)), None),
        (format!("https:///hooks/apps/push/{key}"), None),
        (format!("/hooks/apps/push/{key}"), None),
        (String::new(), None),
    ] {
        assert_eq!(phones::relay(&address), name, "{address}");
    }
}

#[test]
fn one_token_registers_no_more_than_a_few() {
    let (s, _, _) = moi("phones-limits");
    let (_, app) = token(&s, "iPhone app");
    let (_, other) = token(&s, "Another");
    register(&s, &other, &device(100, &[]));
    for n in 1..=6 {
        register(&s, &app, &device(n, &[]));
    }
    // the oldest go, and nothing of another's
    assert_eq!(there(&s), ["device 100", "device 3", "device 4", "device 5", "device 6"]);
    for n in 20..50 {
        register(&s, &app, &activity(n, "backup"));
    }
    assert_eq!(phones::targets(&db(&s), "activity").len(), 16);
    // and all of them together have an end, also with many tokens
    let mut status = 200;
    for t in 0..20 {
        let (_, word) = token(&s, &format!("token {t}"));
        for n in 0..16 {
            let endpoint = format!("https://{RELAY}/hooks/apps/push/{}", b64::url(&[[t, n]; 16].concat()));
            status = ask(
                &s,
                &word,
                "POST",
                "push/app",
                &json!({ "kind": "activity", "endpoint": endpoint, "about": "backup" }),
            )
            .0;
        }
    }
    assert_eq!(status, 409);
    let all: usize = ["device", "activity"].iter().map(|k| phones::targets(&db(&s), k).len()).sum();
    assert_eq!(all, 200);
    // what is there already can still be said again
    register(&s, &app, &activity(49, "backup"));
}

/// A session asks: the phone gets what a browser gets, sealed for it, and signed by this server.
#[test]
fn an_approval_rings_an_iphone_app_that_is_closed() {
    let (mut s, mut phone, relay) = moi("phones-approval");
    let (_, word) = token(&s, "iPhone app");
    let keys = Keys::new();
    register(&s, &word, &json!({ "endpoint": address(1), "keys": keys.json(), "wants": ["asks"] }));
    register(&s, &word, &device(2, &["down"]));
    let app = granted(&mut s, &mut phone, "write");
    let planned = call(&s, &app, "moi_plan", json!({ "command": "data forget /etc/dokploy" }));
    let plan = planned["structuredContent"]["plan"]["id"].as_str().unwrap().to_string();
    let waiting = call(&s, &app, "moi_apply", json!({ "plan": plan }));
    let id = waiting["structuredContent"]["waiting"].as_str().unwrap().to_string();
    assert_eq!(waiting["structuredContent"]["sent"], json!(["iPhone app"]));

    let got = relay.wait(1, 1).remove(0);
    let web = push::sent(&db(&s)).pop().unwrap();
    assert!(!String::from_utf8_lossy(&got.body).contains("asks"), "nobody on the way reads it");
    assert_eq!(
        keys.opens(&got.body),
        json!({
            "title": web.title, "body": web.words, "url": format!("/approve/{id}"), "kind": "asks",
            "about": format!("approval {id}"), "thread": "asks", "category": "asks", "level": "time-sensitive", "badge": 1,
        })
    );
    let head = |name: &str| got.head.get(name).map_or("", String::as_str);
    assert_eq!((head("host"), head("content-encoding"), head("urgency")), (RELAY, "aes128gcm", "high"));
    assert_eq!(head("topic").len(), 32);
    assert!(head("ttl").parse::<i64>().unwrap() > 600);

    // who signed it is who the app named to the relay
    let (claims, key) = head("authorization").strip_prefix("vapid t=").unwrap().split_once(", k=").unwrap();
    assert_eq!(s.json("/api/v1/instance")["push_key"], key);
    let (signed, mark) = claims.rsplit_once('.').unwrap();
    ring::signature::UnparsedPublicKey::new(&ECDSA_P256_SHA256_FIXED, b64::from_url(key).unwrap())
        .verify(signed.as_bytes(), &b64::from_url(mark).unwrap())
        .unwrap();
    let claims: Value = serde_json::from_slice(&b64::from_url(signed.split('.').nth(1).unwrap()).unwrap()).unwrap();
    assert_eq!(claims["aud"], format!("https://{RELAY}"));

    // the test goes to all of the app's own, whatever they want, and not again at once
    let (_, said) = ask(&s, &word, "POST", "push/app/test", &Value::Null);
    assert_eq!(said, json!({ "sent": 2, "failed": 0, "removed": 0, "error": null }));
    let (status, said) = ask(&s, &word, "POST", "push/app/test", &Value::Null);
    assert_eq!((status, &said["error"]["code"]), (429, &json!("wait")));
    assert_eq!((relay.got(1).len(), relay.got(2).len()), (2, 1));
    assert_eq!(relay.got(2)[0].head["urgency"], "normal");
}

#[test]
fn what_is_down_rings_as_on_the_web() {
    let push = |about: &str, urgent| push::Push {
        title: "Media is down".into(),
        words: "x".repeat(9000),
        go: "/apps/media".into(),
        about: about.into(),
        lasts: 3600,
        urgent,
    };
    let down = phones::alert(&push("monitor 7", true), 0);
    assert_eq!((&down.payload["kind"], &down.payload["level"]), (&json!("down"), &json!("time-sensitive")));
    assert!(down.payload.get("badge").is_none() && down.lasts == 3600 && down.high);
    // what Apple takes is 4096 bytes, with the sealed ones as base64 in them
    let text = down.payload.to_string();
    assert!(text.len() <= 2600 && text.len() > 1500 && down.payload["body"].as_str().unwrap().ends_with('…'));
    let keys = Keys::new();
    let sealed = push::seal(text.as_bytes(), &b64::url(&keys.public), &b64::url(&AUTH)).unwrap();
    assert!(sealed.len() <= 2800, "{}", sealed.len());
    for (about, kind) in
        [("boot", "down"), ("window w", "window"), ("sign-in x", "who"), ("passcode", "who"), ("test", "test")]
    {
        assert_eq!(phones::kind(&push(about, false)), kind);
    }
    assert_eq!(phones::alert(&push("boot", false), 2).payload["badge"], 2);
}

/// Uptime Kuma's last word on everything it watches.
fn answers(s: &Server, up: bool) {
    let bytes = s.fixture.read(Path::new(KUMA)).unwrap();
    s.fixture.write(Path::new(KUMA), &bytes, 0o644).unwrap();
    let kuma = rusqlite::Connection::open(s.fixture.real_path(Path::new(KUMA)).unwrap()).unwrap();
    let now = cestmoi::host::unix_seconds(s.cx.host.now()) + i64::from(up);
    kuma.execute(
        "INSERT INTO heartbeat (important, monitor_id, status, msg, time, ping, duration, down_count)
         SELECT 1, id, ?1, '', datetime(?2, 'unixepoch'), 1, 0, 0 FROM monitor WHERE type <> 'group' AND type <> 'push'",
        [i64::from(up), now],
    )
    .unwrap();
}

/// Uptime Kuma's own word reaches an iPhone app also where no browser rings.
#[test]
fn an_app_that_is_down_rings_an_iphone_that_wants_to_hear_it() {
    let (s, _, relay) = moi("phones-down");
    let (_, word) = token(&s, "iPhone app");
    register(&s, &word, &device(1, &["down"]));
    register(&s, &word, &device(2, &["asks"]));
    let bytes = s.fixture.read(Path::new(KUMA)).unwrap();
    s.fixture.write(Path::new(KUMA), &bytes, 0o644).unwrap();
    let kuma = rusqlite::Connection::open(s.fixture.real_path(Path::new(KUMA)).unwrap()).unwrap();
    let turn = |up: bool| {
        let monitor = "(SELECT id FROM monitor WHERE type <> 'group' AND type <> 'push' AND active = 1 LIMIT 1)";
        let row = format!(
            "INSERT INTO heartbeat (important, monitor_id, status, msg, time, ping, duration, down_count) VALUES (1, {monitor}, ?1, 'connect ECONNREFUSED 172.18.0.4:80', '2026-11-26 17:00:00', 1, 0, 0)"
        );
        kuma.execute(&row, [i64::from(up)]).unwrap();
    };
    turn(true);
    let mut watch = cestmoi::app::alerts::Watch::default();
    watch.look(&s.cx);
    for (up, says, urgency) in [(false, "is down", "high"), (true, "is up again", "normal")] {
        turn(up);
        let keys = Keys::new();
        register(&s, &word, &json!({ "endpoint": address(1), "keys": keys.json(), "wants": ["down"] }));
        watch.look(&s.cx);
        let got = relay.wait(1, 1 + usize::from(up)).pop().unwrap();
        assert_eq!(got.head["urgency"], urgency);
        let said = keys.opens(&got.body);
        assert!(said["title"].as_str().unwrap().ends_with(says) && said["kind"] == "down", "{said}");
    }
    assert!(relay.got(2).is_empty());
}

/// One push to a relay.
fn tried(host: &Arc<dyn Host>, origin: &str, n: u8, tries: u32, patience: Duration) -> Result<(), Failed> {
    let keys = Keys::new();
    let to = Target {
        endpoint: address(n),
        kind: "device".into(),
        p256dh: b64::url(&keys.public),
        auth: b64::url(&AUTH),
        wants: None,
        about: String::new(),
        app: "1".into(),
        name: "iPhone app".into(),
    };
    let push = phones::alert(&push::Push { lasts: 60, ..push::the_test() }, 0);
    phones::deliver(host, origin, "vapid t=FAKE, k=FAKE", &to, &push, tries, patience, &|| true)
}

const OWN: &str = "https://moi.example.com";

#[test]
fn what_the_relay_answers_is_taken_for_what_it_says() {
    let overlay = crate::common::scratch("phones-answers");
    let fixture = Arc::new(crate::common::minimal().with_overlay(&overlay).unwrap());
    let relay = Relay::start(&fixture);
    let host: Arc<dyn Host> = fixture.clone();
    let began = host.now();
    let waited = || host.now().duration_since(began).unwrap();
    let patience = Duration::from_secs(1);
    let tried = |n, tries| tried(&host, OWN, n, tries, patience);

    // gone: never again
    relay.answers(1, &[Answer::Is("410 Gone")]);
    assert_eq!(tried(1, 4), Err(Failed::Gone));
    assert_eq!((relay.got(1).len(), waited()), (1, Duration::ZERO));
    // it stumbles: again, after 2 and 8 seconds, or when it says
    relay.answers(2, &[Answer::Is("429 Too Many"), Answer::Is("503 Not Now\r\nRetry-After: 20")]);
    assert_eq!(tried(2, 4), Ok(()));
    assert_eq!((relay.got(2).len(), waited()), (3, Duration::from_secs(22)));
    let lasts: Vec<String> = relay.got(2).iter().map(|g| g.head["ttl"].clone()).collect();
    assert_eq!(lasts, ["60", "58", "38"], "what is late is worth less");
    // what is wrong for good is not tried again, and is said without the address
    for said in [
        "404 Not Found",
        "403 Forbidden",
        "413 Too Long",
        "502 Bad Gateway",
        "302 Found\r\nLocation: http://127.0.0.1/",
    ] {
        let before = relay.got(3).len();
        relay.answers(3, &[Answer::Is(said)]);
        let Err(Failed::Why(why)) = tried(3, 4) else { panic!("it is refused") };
        assert_eq!(why, format!("the relay of the app answered {}", &said[..3]));
        assert_eq!(relay.got(3).len(), before + 1);
    }
    // what a proxy answers while the dashboard starts anew is not the relay's: nobody is gone, nothing is final
    for said in ["404 Not Found", "410 Gone", "502 Bad Gateway", "200 OK"] {
        let before = relay.got(4).len();
        relay.answers(4, &[Answer::Proxy(said), Answer::Proxy(said)]);
        assert_eq!((tried(4, 4), relay.got(4).len()), (Ok(()), before + 3), "{said}");
    }
    // and one that is worth nothing any more is given up: 2 + 8 + 32 seconds are past its minute with one more
    relay.answers(1, &[Answer::Is("503 Not Now"); 9]);
    let before = relay.got(1).len();
    assert!(tried(1, 9).is_err());
    assert_eq!(relay.got(1).len(), before + 4);
}

/// The name of a relay leads to nothing on this machine, and into this network only where it is of the
/// server's own family.
#[test]
fn a_relay_is_no_way_into_the_server() {
    let overlay = crate::common::scratch("phones-places");
    let fixture = Arc::new(crate::common::minimal().with_overlay(&overlay).unwrap());
    let relay = Relay::start(&fixture);
    let host: Arc<dyn Host> = fixture.clone();
    let got = Arc::new(Mutex::new(0));
    for (at, stranger, family) in [
        ("203.0.113.9", true, true),
        ("192.168.1.10", false, true),
        ("100.100.1.2", false, true),
        ("fd00::1", false, true),
        ("127.0.0.1", false, false),
        ("::1", false, false),
        ("::ffff:127.0.0.1", false, false),
        ("0.0.0.0", false, false),
        ("169.254.169.254", false, false),
        ("fe80::1", false, false),
        ("224.0.0.1", false, false),
    ] {
        let ip: IpAddr = at.parse().unwrap();
        fixture.set_name(RELAY, ip);
        let count = Arc::clone(&got);
        fixture.set_http_at(
            &format!("{ip}:443"),
            Arc::new(move |_, _| {
                *count.lock().unwrap() += 1;
                b"HTTP/1.1 201 Created\r\nX-Push-Relay: 1\r\nContent-Length: 0\r\n\r\n".to_vec()
            }),
        );
        for (own, may) in [("https://moi.example.com", stranger), ("https://moi.example.org", family)] {
            let before = *got.lock().unwrap();
            let is = tried(&host, own, 1, 1, Duration::from_secs(1));
            assert_eq!((is.is_ok(), *got.lock().unwrap() > before), (may, may), "{at} for {own}: {is:?}");
        }
    }
    // a server without a family of its own has none at home
    fixture.set_name(RELAY, "192.168.1.10".parse().unwrap());
    assert!(tried(&host, "https://org", 1, 1, Duration::from_secs(1)).is_err());
    assert!(relay.got(1).is_empty());
}

/// Whoever answers with a byte now and then holds nobody for longer than the whole time.
#[test]
fn a_relay_that_drips_has_an_end() {
    let overlay = crate::common::scratch("phones-drip");
    std::fs::create_dir_all(overlay.join("etc/ssl/certs")).unwrap();
    let fixture = Arc::new(crate::common::minimal().with_overlay(&overlay).unwrap());
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    fixture.set_name(RELAY, AT.parse().unwrap());
    fixture.set_tcp_at(&format!("{AT}:443"), listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for stream in listener.incoming().map_while(Result::ok) {
            std::thread::spawn(move || {
                let mut stream = stream;
                // a TLS record that never comes whole
                let mut drips = [22, 3, 3, 0x40, 0].into_iter().chain(std::iter::repeat(0));
                while stream.write_all(&[drips.next().unwrap_or(0)]).is_ok() {
                    std::thread::sleep(Duration::from_millis(50));
                }
            });
        }
    });
    let trusted = include_bytes!("../fixtures/certificate/example.crt");
    fixture.write(Path::new("/etc/ssl/certs/ca-certificates.crt"), trusted, 0o644).unwrap();
    let host: Arc<dyn Host> = fixture.clone();
    let began = Instant::now();
    let is = tried(&host, OWN, 1, 1, Duration::from_millis(600));
    let took = began.elapsed();
    assert!(matches!(is, Err(Failed::Why(ref why)) if why.contains("could not be reached")), "{is:?}");
    assert!((Duration::from_millis(500)..Duration::from_secs(3)).contains(&took), "{took:?}");
}

/// One address the relay does not know is forgotten; one that hangs holds up neither the others, nor a
/// browser, nor who caused it.
#[test]
fn a_phone_that_is_gone_is_forgotten_and_one_that_hangs_holds_up_nobody() {
    let (mut s, _, relay) = moi("phones-gone");
    let rings = crate::connector::rings(&mut s, "201 Created");
    let (_, word) = token(&s, "iPhone app");
    for n in 1..=3 {
        register(&s, &word, &device(n, &["who"]));
    }
    relay.answers(1, &[Answer::Hangs; 9]);
    relay.answers(2, &[Answer::Is("410 Gone")]);
    let browsers = rings.sent.lock().unwrap().len();
    let began = Instant::now();
    s.cookie = None;
    assert_eq!(s.post("/api/v1/signin", &json!({ "passcode": crate::connector::PASSCODE })).0, 200);
    relay.wait(3, 1);
    soon("the browser rings", || rings.sent.lock().unwrap().len() > browsers);
    assert!(began.elapsed() < Duration::from_secs(8), "the others waited for the one that hangs");
    soon("the one that is gone is forgotten", || there(&s) == ["device 1", "device 3"]);
}

/// An address that hangs has a few at once and keeps the newest that wait; another gets everything.
#[test]
fn what_waits_for_one_takes_nothing_from_another() {
    let (s, _, relay) = moi("phones-many");
    let (id, word) = token(&s, "iPhone app");
    for n in 1..=2 {
        register(&s, &word, &device(n, &[]));
    }
    relay.answers(1, &[Answer::Hangs; 200]);
    let config = cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap().config;
    let (db, all) = (db(&s), phones::targets(&db(&s), "device"));
    for n in 0..60 {
        let push = phones::alert(&push::Push { about: format!("monitor {n}"), ..push::the_test() }, 0);
        for to in &all {
            phones::behind(&s.cx.host, &config, &db, OWN, to.clone(), push.clone());
        }
        // (the healthy one is not asked for more at once than it takes)
        relay.wait(2, n + 1);
    }
    assert_eq!(relay.got(1).len(), 4);
    assert_eq!(id, all[0].app);
}

/// What is tried again goes nowhere once its token is stopped, or its app wants none any more.
#[test]
fn nothing_is_tried_again_for_an_app_that_is_out() {
    let (s, _, relay) = moi("phones-out");
    let (host, db) = (&s.cx.host, db(&s));
    let config = cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap().config;
    for (n, stop) in [(1, Some(true)), (2, Some(false)), (3, None)] {
        let (id, word) = token(&s, "iPhone app");
        register(&s, &word, &device(n, &[]));
        relay.answers(n, &[Answer::Late("503 Not Now")]);
        let to = phones::targets(&db, "device").remove(0);
        phones::behind(host, &config, &db, OWN, to, phones::alert(&push::the_test(), 0));
        relay.wait(n, 1);
        match stop {
            Some(true) => assert!(devices::remove_token(&db, &id).unwrap()),
            Some(false) => {
                assert_eq!(ask(&s, &word, "DELETE", "push/app", &json!({ "endpoint": address(n) })).0, 200);
            }
            None => {}
        }
    }
    relay.wait(3, 2); // (the one that stays is tried again)
    std::thread::sleep(Duration::from_secs(1));
    assert_eq!((relay.got(1).len(), relay.got(2).len()), (1, 1));
}

/// What is tried again gives way to a newer one about the same: it would stand over it.
#[test]
fn what_is_late_does_not_stand_over_what_is_newer() {
    let (s, _, relay) = moi("phones-late");
    let (_, word) = token(&s, "iPhone app");
    let config = cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap().config;
    register(&s, &word, &device(1, &[]));
    relay.answers(1, &[Answer::Late("503 Not Now"), Answer::Late("503 Not Now")]);
    let db = db(&s);
    let to = phones::targets(&db, "device").remove(0);
    let send = |about: &str| {
        let push = phones::alert(&push::Push { about: about.into(), ..push::the_test() }, 0);
        phones::behind(&s.cx.host, &config, &db, OWN, to.clone(), push);
    };
    let topic = |got: &Got| got.head["topic"].clone();
    send("monitor 1"); // it is down, and that stumbles
    relay.wait(1, 1);
    send("monitor 2"); // so does this, about something else
    relay.wait(1, 2);
    send("monitor 1"); // it is up again
    relay.wait(1, 4);
    std::thread::sleep(Duration::from_secs(1));
    let got: Vec<String> = relay.got(1).iter().map(topic).collect();
    assert_eq!(got.len(), 4, "{got:?}");
    assert_eq!((&got[2], &got[3]), (&got[0], &got[1]), "the newer one, and the other one again");
}

/// Where too many wait, none goes that another gave way to: neither would arrive.
#[test]
fn what_took_another_s_place_is_not_dropped() {
    let (s, _, relay) = moi("phones-full");
    let (_, word) = token(&s, "iPhone app");
    let config = cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap().config;
    for n in 1..=2 {
        register(&s, &word, &device(n, &[]));
        relay.answers(n, &[Answer::Held("503 Not Now"); 4]);
    }
    let db = db(&s);
    let all = phones::targets(&db, "device");
    let send = |n: u8, about: &str| {
        let push = phones::alert(&push::Push { about: about.into(), ..push::the_test() }, 0);
        let topic = push.topic.clone().unwrap();
        let to = all.iter().find(|t| t.endpoint == address(n)).unwrap().clone();
        phones::behind(&s.cx.host, &config, &db, OWN, to, push);
        topic
    };
    // each of the others comes once to the first iPhone, and twice to the second
    let sent = [1, 2].map(|n| {
        for late in 0..4 {
            send(n, &format!("late {late}"));
        }
        relay.wait(n, 4);
        let newer = send(n, "late 0");
        let twice = |about: String| {
            if n == 2 {
                send(n, &about);
            }
            send(n, &about)
        };
        let others: Vec<String> = (0..50).map(|other| twice(format!("other {other}"))).collect();
        (n, newer, others)
    });
    relay.let_go.store(true, Ordering::SeqCst);
    for (n, newer, others) in sent {
        // four that stumbled, three of them again, the newer one, and the others but one
        relay.wait(n, 4 + 3 + 1 + 49);
        let got: Vec<String> = relay.got(n).iter().map(|g| g.head["topic"].clone()).collect();
        let came = |topic: &String| got.iter().filter(|t| *t == topic).count();
        assert_eq!(came(&newer), 2, "the one that stumbled, and the newer one");
        let missing: Vec<usize> = (0..50).filter(|i| came(&others[*i]) == 0).collect();
        assert_eq!(missing, [if n == 1 { 0 } else { 49 }], "the oldest that no other gave way to");
    }
}

/// What the database does not do is said: a switch that is off must not ring on.
#[test]
fn what_is_not_kept_is_said() {
    let (s, ..) = moi("phones-kept");
    let (_, word) = token(&s, "iPhone app");
    register(&s, &word, &device(1, &[]));
    let db = db(&s);
    let no =
        |on: &str| format!("CREATE TRIGGER no_{on} BEFORE {on} ON app_phones BEGIN SELECT RAISE(ABORT, 'full'); END");
    db.conn().execute_batch(&format!("{}; {}", no("DELETE"), no("INSERT"))).unwrap();
    let auth = format!("Bearer {word}");
    let gone = json!({ "endpoint": address(1) });
    for (method, body) in [("DELETE", gone), ("POST", device(2, &[]))] {
        let r = s.send(method, "/api/v1/push/app", &[("authorization", &auth)], body.to_string().as_bytes());
        let said: Value = serde_json::from_slice(&r.body).unwrap();
        assert_eq!((r.status, &said["error"]["code"]), (503, &json!("not_ready")), "{method}");
        let again: Vec<_> = r.headers.iter().filter(|(name, _)| name == "retry-after").collect();
        assert_eq!(again.len(), 1, "{method}: {again:?}");
    }
}

// ------------------------------------------------------------------------------- what goes on

fn aps(got: &Got) -> Value {
    assert_eq!(got.head["content-type"], "application/json");
    got.json()["aps"].clone()
}

#[test]
fn a_backup_stands_on_the_lock_screen_from_its_beginning_to_its_end() {
    let (s, _, relay) = moi("phones-backup");
    let (_, word) = token(&s, "iPhone app");
    register(&s, &word, &starts(1, &["backup"]));
    let mut activities = Activities::default();
    activities.look(&s.cx);
    let db = db(&s);
    let now = cestmoi::host::unix_seconds(s.cx.host.now());
    let run = progress::begin(&db, now, Some("Cloudflare"));
    activities.look(&s.cx);
    let got = relay.wait(1, 1).remove(0);
    let start = aps(&got);
    assert_eq!((&start["event"], &start["attributes-type"]), (&json!("start"), &json!("MoiActivityAttributes")));
    assert_eq!(start["attributes"], json!({ "what": "backup", "about": "backup", "url": "/server/backups" }));
    assert_eq!(start["alert"], json!({ "title": "Backing up", "body": "Databases" }));
    let state = &start["content-state"];
    assert_eq!(
        (&state["state"], &state["text"], &state["started_at"]),
        (&json!("running"), &json!("Databases"), &json!(now))
    );
    assert_eq!((got.head["urgency"].as_str(), got.head["ttl"].as_str()), ("high", "600"));

    // the app registers it: it is told how it is now, then only what differs, and progress not at every look
    register(&s, &word, &activity(3, "backup"));
    activities.look(&s.cx);
    let first = aps(&relay.wait(3, 1)[0]);
    assert_eq!(first["event"], "update");
    assert!(first["content-state"]["version"].as_i64() >= state["version"].as_i64());
    activities.look(&s.cx);
    progress::at(&db, Step::Files, "2 databases");
    activities.look(&s.cx);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((relay.got(3).len(), relay.got(1).len()), (1, 1), "it is started once, and told calmly");

    progress::end(&db, 2, None);
    drop(run);
    activities.look(&s.cx);
    let last = aps(&relay.wait(3, 2)[1]);
    assert_eq!((&last["event"], &last["content-state"]["state"]), (&json!("end"), &json!("done")));
    assert_eq!(last["dismissal-date"].as_i64().unwrap() - last["timestamp"].as_i64().unwrap(), 300);
    assert_eq!(there(&s), ["activity_start 1"]);
}

/// An update says which app and how far; and a moment in which nobody can say it is not its end.
#[test]
fn an_update_goes_on_while_docker_does_not_answer() {
    use cestmoi::app::apps;
    let (s, _, relay) = moi("phones-update");
    let (_, word) = token(&s, "iPhone app");
    register(&s, &word, &starts(1, &["update"]));
    let mut activities = Activities::default();
    activities.look(&s.cx);
    apps::work("bookorbit", apps::State::Updating, "Copying its data", 0.42);
    activities.look(&s.cx);
    let start = aps(&relay.wait(1, 1)[0]);
    assert_eq!(start["attributes"], json!({ "what": "update", "about": "update:bookorbit", "url": "/apps/bookorbit" }));
    let state = &start["content-state"];
    assert_eq!((&state["text"], &state["done"]), (&json!("Copying its data"), &json!(0.42)));
    register(&s, &word, &activity(3, "update:bookorbit"));
    activities.look(&s.cx);
    assert_eq!(aps(&relay.wait(3, 1)[0])["event"], "update");
    // Docker is busy with the image, or has no container of the app for a moment
    let docker = Path::new(cestmoi::docker::DEFAULT_SOCKET);
    s.fixture.set_unix(docker, Arc::new(|| Err(std::io::ErrorKind::TimedOut.into())));
    activities.look(&s.cx);
    activities.look(&s.cx);
    s.fixture.unset_unix(docker);
    activities.look(&s.cx);
    std::thread::sleep(Duration::from_millis(200));
    assert_eq!((relay.got(3).len(), relay.got(1).len()), (1, 1), "it neither ended nor began a second time");
    assert_eq!(there(&s), ["activity 3", "activity_start 1"]);
    apps::worked("bookorbit", true);
    activities.look(&s.cx);
    assert_eq!(aps(&relay.wait(3, 2)[1])["event"], "end");
}

/// What waits for a yes, and what began before anybody looked.
#[test]
fn an_approval_stands_there_until_it_is_answered() {
    let (mut s, mut phone, relay) = moi("phones-asks");
    let (_, word) = token(&s, "iPhone app");
    register(&s, &word, &json!({ "kind": "activity_start", "endpoint": address(1) }));
    let mut activities = Activities::default();
    activities.look(&s.cx);
    let app = granted(&mut s, &mut phone, "write");
    let planned = call(&s, &app, "moi_plan", json!({ "command": "data forget /etc/dokploy" }));
    let plan = planned["structuredContent"]["plan"]["id"].as_str().unwrap().to_string();
    let waiting = call(&s, &app, "moi_apply", json!({ "plan": plan }));
    let id = waiting["structuredContent"]["waiting"].as_str().unwrap().to_string();
    // a daemon that has just begun does not start again what it did not see begin
    Activities::default().look(&s.cx);
    activities.look(&s.cx);
    let start = aps(&relay.wait(1, 1)[0]);
    let about = format!("approval:{id}");
    assert_eq!(start["attributes"], json!({ "what": "approval", "about": about, "url": format!("/approve/{id}") }));
    let state = &start["content-state"];
    assert_eq!(state["state"], "waits");
    assert!(
        state["title"].as_str().unwrap().ends_with('?') && state["ends_at"].as_i64() > state["started_at"].as_i64()
    );
    // one the app started itself is not started a second time
    register(&s, &word, &activity(3, &about));
    activities.look(&s.cx);
    let update = aps(&relay.wait(3, 1)[0]);
    assert_eq!(update["stale-date"].as_i64().unwrap(), update["content-state"]["ends_at"].as_i64().unwrap() + 60);
    assert_eq!(s.act(None, "deny", json!({ "id": id })).0, 200);
    activities.look(&s.cx);
    let end = aps(&relay.wait(3, 2)[1]);
    assert_eq!((&end["event"], &end["content-state"]["state"]), (&json!("end"), &json!("ended")));
    assert_eq!(end["dismissal-date"], end["timestamp"]);
    assert_eq!(relay.got(1).len(), 1);
}

/// After a reboot: which apps are still away, begun by the first look of a moi that began after it.
#[test]
fn after_a_reboot_it_says_who_is_still_away() {
    let (s, _, relay) = moi("phones-boot");
    let (_, word) = token(&s, "iPhone app");
    register(&s, &word, &starts(1, &["boot"]));
    let up = |seconds: u32| {
        s.fixture.write(Path::new("/proc/uptime"), format!("{seconds}.00 1.00\n").as_bytes(), 0o644).unwrap();
    };
    // long after it, nothing
    Activities::default().look(&s.cx);
    up(40);
    let mut activities = Activities::default();
    answers(&s, false);
    activities.look(&s.cx);
    let start = aps(&relay.wait(1, 1)[0]);
    assert_eq!(start["attributes"], json!({ "what": "boot", "about": "boot", "url": "/" }));
    let state = &start["content-state"];
    assert_eq!((&state["state"], &state["title"]), (&json!("running"), &json!("The server is starting")));
    assert!(state["text"].as_str().unwrap().contains("still away") && state["done"].as_f64().unwrap() < 1.0, "{state}");
    // a moi that begins anew within the ten minutes does not say it a second time
    up(60);
    Activities::default().look(&s.cx);
    register(&s, &word, &activity(3, "boot"));
    activities.look(&s.cx);
    assert_eq!(aps(&relay.wait(3, 1)[0])["event"], "update");
    // everything answers: that can be read for a while
    answers(&s, true);
    activities.look(&s.cx);
    let end = aps(&relay.wait(3, 2)[1]);
    let state = &end["content-state"];
    assert_eq!(
        (&end["event"], &state["state"], &state["title"]),
        (&json!("end"), &json!("done"), &json!("Everything is up"))
    );
    // and where ten minutes are over with one still away, it ends, and that rings (alerts)
    up(601);
    register(&s, &word, &activity(4, "boot"));
    Activities::default().look(&s.cx);
    let end = aps(&relay.wait(4, 1)[0]);
    assert_eq!((&end["event"], &end["content-state"]["state"]), (&json!("end"), &json!("ended")));
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(relay.got(1).len(), 1);
}

/// What did not arrive is owed: the start of an activity while it is news, and its end until it is told.
#[test]
fn what_an_activity_was_not_told_is_owed() {
    let (s, _, relay) = moi("phones-owed");
    let (_, word) = token(&s, "iPhone app");
    register(&s, &word, &starts(1, &["backup"]));
    let mut activities = Activities::default();
    activities.look(&s.cx);
    let never = [Answer::Is("503 Not Now"); 4];
    let db = db(&s);
    let now = || cestmoi::host::unix_seconds(s.cx.host.now());
    relay.answers(1, &never);
    let run = progress::begin(&db, now(), None);
    activities.look(&s.cx);
    relay.wait(1, 4);
    let settles = || std::thread::sleep(Duration::from_millis(300));
    settles();
    activities.look(&s.cx);
    settles();
    assert_eq!(relay.got(1).len(), 4, "not at every look");
    s.cx.host.sleep(Duration::from_secs(31));
    activities.look(&s.cx);
    assert_eq!(aps(&relay.wait(1, 5)[4])["event"], "start");
    settles();

    register(&s, &word, &activity(3, "backup"));
    activities.look(&s.cx);
    relay.wait(3, 1);
    settles();
    relay.answers(3, &never);
    progress::end(&db, 2, None);
    drop(run);
    activities.look(&s.cx);
    relay.wait(3, 5);
    settles();
    assert_eq!(there(&s), ["activity 3", "activity_start 1"], "it still stands there, and says that it runs");
    // also by the moi after this one
    let mut activities = Activities::default();
    activities.look(&s.cx);
    assert_eq!(aps(&relay.wait(3, 6)[5])["event"], "end");
    soon("it is over", || there(&s) == ["activity_start 1"]);
    activities.look(&s.cx);
    settles();
    assert_eq!((relay.got(1).len(), relay.got(3).len()), (5, 6));
}
