//! Terminal, the shell of moi's app (ARCHITECTURE.md § The app, Terminal): who gets in, the conversation
//! with tmux, and the connection of a page, over real sockets with a tmux that says what a test wrote.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use cestmoi::app::session::Client;
use cestmoi::app::terminal::{self, Shells};
use cestmoi::app::ws::{self, Message};
use cestmoi::host::Host;
use cestmoi::mcp::http::Request;
use serde_json::{Value, json};

use crate::common;
use crate::connector::{ORIGIN, Phone, Server, server};

// ------------------------------------------------------------------------------------- WebSocket

/// A frame as a browser sends one.
fn frame(last: bool, op: u8, data: &[u8]) -> Vec<u8> {
    let mut out = vec![if last { 0x80 } else { 0 } | op];
    match data.len() {
        n @ 0..=125 => out.push(0x80 | n as u8),
        n @ 126..=0xffff => {
            out.push(0x80 | 126);
            out.extend((n as u16).to_be_bytes());
        }
        n => {
            out.push(0x80 | 127);
            out.extend((n as u64).to_be_bytes());
        }
    }
    let mask = [7u8, 99, 0, 255];
    out.extend(mask);
    out.extend(data.iter().zip(mask.iter().cycle()).map(|(b, m)| b ^ m));
    out
}

fn asks(path: &str, origin: &str) -> Request {
    let headers = [
        ("upgrade", "websocket"),
        ("connection", "Upgrade"),
        ("sec-websocket-version", "13"),
        ("sec-websocket-key", "dGhlIHNhbXBsZSBub25jZQ=="),
        ("origin", origin),
    ];
    Request {
        method: "GET".into(),
        path: path.into(),
        headers: headers.iter().map(|(n, v)| ((*n).to_string(), (*v).to_string())).collect(),
        ..Request::default()
    }
}

#[test]
fn a_websocket_is_spoken_as_a_browser_speaks_it() {
    // the example of RFC 6455, 1.3
    let head = ws::accepted(&asks("/x", ORIGIN)).unwrap();
    assert!(
        head.starts_with("HTTP/1.1 101 ") && head.contains("sec-websocket-accept: s3pPLMBiTxaQ9kYGzzhZRbK+xOo=\r\n"),
        "{head}"
    );
    let mut old = asks("/x", ORIGIN);
    old.headers.retain(|(n, _)| n != "sec-websocket-version");
    assert!(ws::accepted(&old).is_none());

    let read = |bytes: Vec<u8>| ws::read(&mut std::io::Cursor::new(bytes));
    assert_eq!(read(frame(true, 1, "é".as_bytes())).unwrap(), Message::Text("é".into()));
    for n in [0, 125, 126, 70_000] {
        assert_eq!(read(frame(true, 2, &vec![b'x'; n])).unwrap(), Message::Binary(vec![b'x'; n]));
    }
    // in parts, with a ping between them
    let mut parts = std::io::Cursor::new([frame(false, 1, b"on"), frame(true, 9, b"?"), frame(true, 0, b"e")].concat());
    assert_eq!(ws::read(&mut parts).unwrap(), Message::Ping(b"?".to_vec()));
    // what a browser never sends ends it
    let unmasked = vec![0x81, 2, b'h', b'i'];
    let huge = [vec![0x82, 0xff], u64::MAX.to_be_bytes().to_vec(), vec![0; 8]].concat();
    for wrong in [
        unmasked,
        huge,
        frame(true, 0, b"x"),
        frame(true, 3, b""),
        frame(false, 9, b""),
        vec![0xc1, 0x80, 0, 0, 0, 0],
        frame(true, 1, &[0xff]),
    ] {
        assert!(read(wrong.clone()).is_err(), "{wrong:?}");
    }
    let whole = std::io::Cursor::new([frame(false, 1, b"on"), frame(true, 0, b"e")].concat());
    assert_eq!(ws::read(&mut { whole }).unwrap(), Message::Text("one".into()));
}

// ------------------------------------------------------------------------------------- tmux

/// tmux's side of the conversation, up to the first picture.
fn answers(turn: u32, state: &str, above: &str, under: &str, screen: &str) -> Vec<String> {
    let block = |n: u32, text: &str| -> Vec<String> {
        let mut lines = vec![format!("%begin 1766500000 {n} 1")];
        lines.extend(text.lines().map(str::to_string));
        lines.push(format!("%end 1766500000 {n} 1"));
        lines
    };
    [
        block(1, ""),
        vec!["%session-changed $0 moi".to_string(), r"%extended-output %0 0 : too early".to_string()],
        block(2, ""),
        block(3, ""),
        block(4, &format!("moi-state {turn} {state}")),
        block(5, above),
        block(6, under),
        block(7, screen),
    ]
    .concat()
}

/// A pane of a shell that shows nothing yet.
const EMPTY: &str = "%0 0 0 0 0 0 0 1 0 0 1 0 0 0 0 0 0 23 0";

fn hear(client: &mut Client, lines: &[String]) -> (String, String) {
    let (mut show, mut tell) = (Vec::new(), String::new());
    for line in lines {
        let heard = client.heard(line.as_bytes());
        show.extend(heard.show);
        tell.push_str(&heard.tell);
    }
    (String::from_utf8_lossy(&show).into_owned(), tell)
}

#[test]
fn what_the_session_prints_and_what_is_typed_pass_byte_for_byte() {
    let (mut client, ask) = Client::new((80, 24));
    assert!(ask.starts_with("refresh-client -f pause-after=1\nresize-window -t =moi: -x 80 -y 24\ndisplay-message -p -t =moi: 'moi-state 0 #{pane_id} "), "{ask}");
    assert!(!client.ready());
    // a new session draws nothing
    let (show, _) = hear(&mut client, &answers(0, EMPTY, "", "", ""));
    assert_eq!(show, "");
    assert!(client.ready());
    // every byte, tmux's escapes undone; another pane's are nobody's
    let printed = |text: &str| vec![format!("%extended-output %0 3 : {text}"), "%output %7 not here".to_string()];
    let (show, _) = hear(&mut client, &printed(r"\033[31mred\033[0m \134 : é\015\012"));
    assert_eq!(show, "\x1b[31mred\x1b[0m \\ : é\r\n");
    // a question to the terminal is tmux's to answer, also when it comes in two parts
    let (show, _) = hear(&mut client, &printed(r"a\033[6nb\033[cc\033[>0qd\033[18te\033[2"));
    assert_eq!(show, "abcde");
    let (show, _) = hear(&mut client, &printed(r"5;80Hf\033[8;5;10tg\033[1 qh"));
    assert_eq!(show, "\x1b[25;80Hf\x1b[8;5;10tg\x1b[1 qh");
    // that pasted text is marked is kept with the pane, for the next time
    let (show, tell) = hear(&mut client, &printed(r"\033[?2004h$ "));
    assert_eq!((show.as_str(), tell.as_str()), ("\x1b[?2004h$ ", "set-option -p -t %0 @moi_paste 1\n"));
    // typed: as it came, long pastes in parts
    assert_eq!(client.typed("\x02é\r".as_bytes()), "send-keys -t %0 -H 02 c3 a9 0d\n");
    assert_eq!(client.typed(&[b'x'; 450]).lines().count(), 3);
    // the page's own change of size: the session gets it, and nothing is drawn again
    assert_eq!(client.used((80, 24)), None);
    assert_eq!(client.used((100, 30)).as_deref(), Some("resize-window -t =moi: -x 100 -y 30\n"));
    assert_eq!(client.used((0, 0)), None, "a page that says no size");
    assert!(client.heard(b"%exit").over);
}

#[test]
fn on_coming_back_the_session_is_drawn_as_it_was() {
    // a shell: the lines above go where the page scrolls back to
    let (mut client, _) = Client::new((80, 4));
    let (show, _) =
        hear(&mut client, &answers(0, "%0 2 2 1 0 0 0 1 0 0 1 0 0 0 0 0 0 3 1", "one\ntwo", "", "three\n$ "));
    assert_eq!(
        show,
        "one\x1b[0m\r\ntwo\x1b[0m\r\n\r\n\r\n\r\n\x1b[H\x1b[J\x1b[1;1Hthree\x1b[0m\x1b[2;1H$ \x1b[0m\x1b[2;3H\x1b[?2004h"
    );
    // a full-screen program with the mouse and no cursor: the shell's screen lies under it
    let (mut client, _) = Client::new((80, 4));
    let (show, _) =
        hear(&mut client, &answers(0, "%0 0 0 3 1 5 1 0 1 0 1 0 0 1 0 1 0 2 0", "", "$ less\nunder", "page\n\n\n:"));
    assert_eq!(
        show,
        "\r\n\r\n\r\n\x1b[H\x1b[J\x1b[1;1H$ less\x1b[0m\x1b[2;1Hunder\x1b[0m\x1b[2;6H\x1b[?1049h\x1b[H\x1b[J\x1b[1;1Hpage\x1b[0m\x1b[4;1H:\x1b[0m\x1b[4;1H\x1b7\x1b[1;3r\x1b8\x1b[?1h\x1b[?1002h\x1b[?1006h\x1b[?25l"
    );
    // what is on the screen is never taken for tmux's own words
    let (mut client, _) = Client::new((80, 4));
    let (show, _) =
        hear(&mut client, &answers(0, "%0 0 0 2 0 0 0 1 0 0 1 0 0 0 0 0 0 3 0", "", "", "%exit\n%output %0 x"));
    assert!(show.contains("%exit") && show.contains("%output %0 x") && client.ready(), "{show:?}");

    // a page too slow for what is printed: tmux gives up the rest, and all of it is drawn again
    let (show, tell) = hear(&mut client, &["%pause %0".to_string()]);
    assert_eq!(show, "");
    assert!(tell.starts_with("refresh-client -A '%0:continue'\ndisplay-message -p "), "{tell}");
    assert!(client.ready(), "keys still reach the program");
    assert_eq!(client.typed(b"\x03"), "send-keys -t %0 -H 03\n");
    let (show, _) = hear(&mut client, &answers(1, "%0 1 0 1 0 0 0 1 0 0 1 0 0 0 0 0 0 3 0", "last", "", "$"));
    assert!(show.contains("\x1b[H\x1b[J\x1b[3Jlast\x1b[0m\r\n"), "{show:?}");
}

/// Two devices on one session: it is as wide as the one that is used, and the other one is drawn anew when
/// it is used again.
#[test]
fn a_second_device_uses_the_session_at_its_own_width() {
    let (mut mac, _) = Client::new((120, 40));
    hear(&mut mac, &answers(0, EMPTY, "", "", ""));
    assert!(mac.heard(b"%layout-change @0 b25d,120x40,0,0,0 b25d,120x40,0,0,0 *").show.is_empty());
    assert_eq!(mac.used((120, 40)), None);
    // the phone took it
    mac.heard(b"%layout-change @0 9f21,46x30,0,0,0 9f21,46x30,0,0,0 *");
    let tell = mac.used((120, 40)).unwrap();
    assert!(
        tell.starts_with("resize-window -t =moi: -x 120 -y 40\ndisplay-message -p -t =moi: 'moi-state 1 "),
        "{tell}"
    );
    let (show, _) = hear(&mut mac, &answers(1, "%0 1 2 0 0 0 0 1 0 0 1 0 0 0 0 0 0 39 0", "above", "", "$ "));
    assert!(show.starts_with("\x1b[?1049l") && show.contains("\x1b[3Jabove"), "{show:?}");
    assert_eq!(mac.used((120, 40)), None);
}

// ------------------------------------------------------------------------------------- who gets in

fn app(test: &str, extra: &str) -> (Server, Phone, Arc<Shells>) {
    let mut s = server(test, extra);
    let phone = Phone::new();
    s.first_passkey(&phone);
    let shells = Arc::new(Shells::new(Arc::clone(&s.cx.host)));
    (s, phone, shells)
}

fn send(shells: &Shells, method: &str, path: &str, origin: &str, body: &Value) -> (u16, Value) {
    let r = shells.answer(&Request {
        method: method.into(),
        path: path.into(),
        headers: vec![("origin".into(), origin.into())],
        body: body.to_string().into_bytes(),
        ..Request::default()
    });
    (r.status, serde_json::from_slice(&r.body).unwrap())
}

fn challenge(shells: &Shells) -> String {
    let (status, said) = send(shells, "GET", "/api/v1/terminal/challenge", ORIGIN, &Value::Null);
    assert_eq!(status, 200, "{said}");
    said["get"]["challenge"].as_str().unwrap().to_string()
}

fn pass(shells: &Shells, phone: &mut Phone) -> String {
    let c = challenge(shells);
    let (status, said) =
        send(shells, "POST", "/api/v1/terminal/open", ORIGIN, &json!({ "challenge": c, "credential": phone.get(&c) }));
    assert_eq!(status, 200, "{said}");
    said["pass"].as_str().unwrap().to_string()
}

/// What a page was sent: the kind of each frame, and what was in it.
type Heard = Vec<(u8, Vec<u8>)>;

/// A page on the shell, over a real socket: what it is sent, and a way to send.
struct Page {
    to: UnixStream,
    heard: Arc<Mutex<Heard>>,
    done: Arc<Mutex<bool>>,
}

impl Page {
    fn open(shells: &Arc<Shells>, origin: &str, first: &Value) -> Self {
        let (mine, theirs) = UnixStream::pair().unwrap();
        let (shells, req) = (Arc::clone(shells), asks("/api/v1/terminal/live", origin));
        std::thread::spawn(move || shells.talk(&req, Box::new(theirs)));
        let mut from = mine.try_clone().unwrap();
        let mut page = Self { to: mine, heard: Arc::default(), done: Arc::default() };
        page.says(first);
        let (heard, done) = (Arc::clone(&page.heard), Arc::clone(&page.done));
        std::thread::spawn(move || {
            let mut head = Vec::new();
            let mut byte = [0u8; 1];
            while !head.ends_with(b"\r\n\r\n") && from.read_exact(&mut byte).is_ok() {
                head.push(byte[0]);
            }
            heard.lock().unwrap().push((0, head));
            let mut start = [0u8; 2];
            while from.read_exact(&mut start).is_ok() {
                let mut n = [0u8; 8];
                let length = match start[1] {
                    126 => from.read_exact(&mut n[6..]).map(|()| u64::from_be_bytes(n)),
                    127 => from.read_exact(&mut n).map(|()| u64::from_be_bytes(n)),
                    n => Ok(u64::from(n)),
                };
                let mut data = vec![0u8; length.unwrap() as usize];
                from.read_exact(&mut data).unwrap();
                heard.lock().unwrap().push((start[0] & 0x0f, data));
            }
            *done.lock().unwrap() = true;
        });
        page
    }

    fn says(&mut self, what: &Value) {
        let _ = self.to.write_all(&frame(true, 1, what.to_string().as_bytes()));
    }

    fn types(&mut self, what: &str) {
        self.to.write_all(&frame(true, 2, what.as_bytes())).unwrap();
    }

    fn all(&self, op: u8) -> String {
        let heard = self.heard.lock().unwrap();
        heard.iter().filter(|(o, _)| *o == op).map(|(_, d)| String::from_utf8_lossy(d).into_owned()).collect()
    }

    fn waits(&self, what: &str, is: impl Fn(&Self) -> bool) {
        for _ in 0..800 {
            if is(self) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("it never came to: {what}: {:?}", self.heard.lock().unwrap());
    }

    fn closed_with(&self) -> Option<u16> {
        let heard = self.heard.lock().unwrap();
        heard.iter().find(|(o, _)| *o == 8).map(|(_, d)| u16::from_be_bytes([d[0], d[1]]))
    }
}

/// A tmux that says what a test tells it to: the way to say it, and what it was told.
type Tmux = (Option<std::io::PipeWriter>, Arc<Mutex<Vec<u8>>>);

struct Told(Arc<Mutex<Vec<u8>>>);

impl Write for Told {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.0.lock().unwrap().extend_from_slice(data);
        Ok(data.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn tmux(s: &Server) -> Tmux {
    let (says, saying) = std::io::pipe().unwrap();
    let told = Arc::new(Mutex::new(Vec::new()));
    s.fixture.converse_with(says, Told(Arc::clone(&told)));
    (Some(saying), told)
}

fn say(tmux: &mut Tmux, lines: &[String]) {
    tmux.0.as_mut().unwrap().write_all(format!("{}\n", lines.join("\n")).as_bytes()).unwrap();
}

fn told(tmux: &Tmux) -> String {
    String::from_utf8_lossy(&tmux.1.lock().unwrap()).into_owned()
}

const GONE: &str = "env -u TMUX -u TMUX_PANE -u TMUX_TMPDIR tmux -L moi has-session -t =moi";

#[test]
fn the_shell_opens_for_the_passkey_and_exit_opens_the_next_one() {
    let (s, mut phone, shells) = app("terminal-open", "");
    let pass = pass(&shells, &mut phone);
    let mut first = tmux(&s);
    let mut page = Page::open(&shells, ORIGIN, &json!({ "pass": pass, "size": [46, 30] }));
    page.waits("a handshake", |p| p.all(0).starts_with("HTTP/1.1 101 "));
    page.waits("the size", |_| told(&first).contains("resize-window -t =moi: -x 46 -y 30\n"));
    // typed before the session is there: it gets it once it is
    page.types("ls\r");
    say(&mut first, &answers(0, EMPTY, "", "", ""));
    page.waits("what was typed", |_| told(&first).contains("send-keys -t %0 -H 6c 73 0d\n"));
    say(&mut first, &[r"%extended-output %0 0 : $ ls\015\012notes  photos\015\012".to_string()]);
    page.waits("what it printed", |p| p.all(2) == "$ ls\r\nnotes  photos\r\n");
    page.says(&json!({ "size": [46, 18] }));
    page.waits("the keyboard's size", |_| told(&first).contains("resize-window -t =moi: -x 46 -y 18\n"));
    // `exit`: the page is told, and opens the next one when it is ready
    let mut second = tmux(&s);
    s.fixture.add_command(GONE, 1, "");
    say(&mut first, &["%exit".to_string()]);
    page.waits("the end", |p| p.all(1).contains(r#"{"ended":true}"#));
    assert!(told(&second).is_empty());
    page.says(&json!({ "new": true }));
    page.waits("a new one", |_| told(&second).contains("-x 46 -y 18"));
    say(&mut second, &answers(0, EMPTY, "", "", ""));
    say(&mut second, &[r"%extended-output %0 0 : $ ".to_string()]);
    page.waits("its prompt, on a screen with nothing else on it", |p| p.all(2).ends_with("\x1b[H\x1b[J\x1b[3J$ ")); // words-ok: a terminal's own codes
    assert_eq!(page.closed_with(), None);
}

/// A connection that is lost loses nothing: the page comes back with its pass, without the passkey, for as
/// long as Terminal stays open after the last look.
#[test]
fn a_pass_is_good_for_a_quarter_of_an_hour_after_the_page_is_gone() {
    let (s, mut phone, shells) = app("terminal-pass", "");
    let pass = pass(&shells, &mut phone);
    let first = json!({ "pass": pass, "size": [80, 24] });
    for _ in 0..2 {
        let mut t = tmux(&s);
        let page = Page::open(&shells, ORIGIN, &first);
        say(&mut t, &answers(0, "%0 1 2 0 0 0 0 1 0 0 1 0 0 0 0 0 0 23 0", "before", "", "$ "));
        page.waits("the session as it was", |p| p.all(2).contains("before"));
        page.to.shutdown(std::net::Shutdown::Both).unwrap();
        page.waits("the end", |p| *p.done.lock().unwrap());
        std::thread::sleep(Duration::from_millis(700));
        s.fixture.advance(Duration::from_secs(14 * 60));
    }
    s.fixture.advance(Duration::from_secs(2 * 60));
    let page = Page::open(&shells, ORIGIN, &first);
    page.waits("no", |p| p.closed_with() == Some(4001));
}

/// Nobody else gets in: no pass, another's, another site's page, a passkey's answer that was used, was made
/// for something else, on another origin, by another key, or too late.
#[test]
fn only_the_user_s_passkey_opens_the_shell() {
    let (mut s, mut phone, shells) = app("terminal-refused", "");
    for first in [
        json!({}),
        json!({ "pass": "", "size": [80, 24] }),
        json!({ "pass": "FAKEpass" }),
        json!({ "pass": "../../../etc/passwd" }),
    ] {
        let page = Page::open(&shells, ORIGIN, &first);
        page.waits("no", |p| p.closed_with() == Some(4001));
    }
    let good = pass(&shells, &mut phone);
    let page = Page::open(&shells, "https://evil.example", &json!({ "pass": good, "size": [80, 24] }));
    page.waits("no to another site", |p| p.all(0).starts_with("HTTP/1.1 403 "));

    let open = |body: &Value, origin: &str| send(&shells, "POST", "/api/v1/terminal/open", origin, body);
    // used once
    let c = challenge(&shells);
    let proof = json!({ "challenge": c, "credential": phone.get(&c) });
    assert_eq!(open(&proof, ORIGIN).0, 200);
    assert_eq!(open(&proof, ORIGIN).0, 403);
    // from another site's page
    let c = challenge(&shells);
    assert_eq!(open(&json!({ "challenge": c, "credential": phone.get(&c) }), "https://evil.example").0, 403);
    // for signing in, or for a button of the app
    let signin = s.proof(&mut phone, "signin").unwrap();
    assert_eq!(open(&signin, ORIGIN).0, 403);
    // too late
    let c = challenge(&shells);
    s.fixture.advance(Duration::from_secs(121));
    assert_eq!(open(&json!({ "challenge": c, "credential": phone.get(&c) }), ORIGIN).0, 403);
    // somebody else's key, a page on another origin, a device that did not check who holds it
    let mut stranger = Phone::new();
    let c = challenge(&shells);
    assert_eq!(open(&json!({ "challenge": c, "credential": stranger.get(&c) }), ORIGIN).0, 403);
    phone.origin = "https://moi.example.com.evil.example".into();
    let c = challenge(&shells);
    assert_eq!(open(&json!({ "challenge": c, "credential": phone.get(&c) }), ORIGIN).0, 403);
    (phone.origin, phone.verifies) = (ORIGIN.into(), false);
    let c = challenge(&shells);
    assert_eq!(open(&json!({ "challenge": c, "credential": phone.get(&c) }), ORIGIN).0, 403);
}

/// The daemon, which is root, has no shell to give, whoever asks it for one; and the page's own way there
/// answers only to the passcode, typed for it.
#[test]
fn the_daemon_gives_no_shell() {
    let (mut s, mut phone, shells) = app("terminal-daemon", "");
    for (method, path) in [("GET", "challenge"), ("POST", "open"), ("GET", "live")] {
        let r = s.send(method, &format!("/api/v1/terminal/{path}"), &[("origin", ORIGIN)], b"{}");
        let said: serde_json::Value = serde_json::from_slice(&r.body).unwrap();
        assert!(
            r.status >= 400 && said["error"]["code"].is_string() && said.as_object().unwrap().len() == 1,
            "{path}: {said}"
        );
    }
    assert_eq!(s.json("/api/v1/challenge?purpose=terminal")["error"]["code"], "not_allowed");
    // a passkey opens it at moi-terminal itself; the passcode, which moi checks, gets a pass of moi's
    let (status, said) = s.act(Some(&mut phone), "terminal", json!({}));
    assert_eq!(status, 403, "{said}");
    let ask = |passcode: &str| json!({ "what": "terminal", "about": {}, "proof": { "passcode": passcode } });
    assert_eq!(s.post("/api/v1/act", &ask("000000")).0, 403);
    let (status, said) = s.post("/api/v1/act", &ask(crate::connector::PASSCODE));
    assert_eq!(status, 200, "{said}");
    let first = json!({ "pass": said["pass"], "size": [80, 24] });
    let mut t = tmux(&s);
    let page = Page::open(&shells, ORIGIN, &first);
    say(&mut t, &answers(0, "%0 1 2 0 0 0 0 1 0 0 1 0 0 0 0 0 0 23 0", "before", "", "$ "));
    page.waits("the shell", |p| p.all(2).contains("before"));
    // somebody is signed out: every shell that is open asks once more who it is
    s.fixture.advance(Duration::from_secs(5));
    let id = s.json("/api/v1/state")["settings"]["devices"][0]["id"].clone();
    assert_eq!(s.act(None, "device out", json!({ "id": id })).0, 200);
    page.waits("closed by itself", |p| p.closed_with() == Some(4001));
}

/// The passkeys that open it are in a file for everybody to read and only root to write: public halves,
/// and nothing where the app is off or shows only the connector's pages.
#[test]
fn a_passkey_that_is_removed_and_an_app_turned_off_close_the_shell() {
    let (s, mut phone, shells) = app("terminal-closed", "");
    let file = Path::new(terminal::KEYS);
    let text = s.fixture.read_to_string(file).unwrap();
    let keys: Value = serde_json::from_str(&text).unwrap();
    assert_eq!(
        (&keys["host"], &keys["origin"], &keys["lock"]),
        (&json!("moi.example.com"), &json!(ORIGIN), &json!(900))
    );
    assert_eq!(keys["keys"].as_array().unwrap().len(), 1);
    assert_eq!(s.fixture.metadata(file).unwrap().mode & 0o777, 0o644);
    assert!(!text.contains("iPhone"));

    let pass = pass(&shells, &mut phone);
    let mut t = tmux(&s);
    let page = Page::open(&shells, ORIGIN, &json!({ "pass": pass, "size": [80, 24] }));
    say(&mut t, &answers(0, EMPTY, "", "", ""));
    let mut none = keys.clone();
    none["keys"] = json!([]);
    s.fixture.write(file, none.to_string().as_bytes(), 0o644).unwrap();
    page.waits("closed by itself", |p| p.closed_with() == Some(4001));

    // turned off, or for the connector only: the file goes with the next look
    for (from, to) in [
        ("[app]\nenabled = true", "[app]\nenabled = true\npages = \"mcp\""),
        ("pages = \"mcp\"", "pages = \"all\""),
        ("[app]\nenabled = true", "[app]\nenabled = false"),
    ] {
        let config = s.fixture.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
        s.fixture.write(Path::new("/etc/moi/moi.toml"), config.replace(from, to).as_bytes(), 0o600).unwrap();
        let loaded = cestmoi::config::load(s.cx.host.as_ref(), &s.cx.paths).unwrap();
        let db = cestmoi::state::StateDir::new("/var/lib/moi").open_db(s.cx.host.as_ref()).unwrap();
        terminal::keep_keys(s.cx.host.as_ref(), &loaded, &db, None);
        assert_eq!(s.fixture.exists(file), to.contains("\"all\""), "{to}");
    }
    assert_eq!(send(&shells, "GET", "/api/v1/terminal/challenge", ORIGIN, &Value::Null).0, 503);
}

#[test]
fn without_tmux_the_page_is_told_and_nobody_waits_for_ever() {
    let (s, mut phone, shells) = app("terminal-no-tmux", "");
    let first = json!({ "pass": pass(&shells, &mut phone), "size": [80, 24] });
    let page = Page::open(&shells, ORIGIN, &first);
    page.waits("why", |p| p.all(1).contains("tmux, which keeps the session, cannot be started"));
    page.waits("the end", |p| p.closed_with() == Some(1011));
    // one that ends at once
    let mut t = tmux(&s);
    let page = Page::open(&shells, ORIGIN, &first);
    say(&mut t, &["%begin 1 1 0".into(), "no server".into(), "%error 1 1 0".into(), "%exit".into()]);
    page.waits("why", |p| p.all(1).contains("ended before it had one"));
}

/// Through moi-app, as the browser reaches it: the challenge, the pass and the shell, over its own socket,
/// while the daemon is not there at all.
#[test]
fn moi_app_hands_the_shell_on_also_when_moi_has_stopped() {
    let (s, mut phone, shells) = app("terminal-front", "");
    let listener = s.cx.host.listen_unix(Path::new(terminal::SOCKET), 0o660).unwrap();
    std::thread::spawn(move || terminal::serve(listener.as_ref(), &shells));
    let at = std::net::TcpListener::bind("127.0.0.1:0").unwrap().local_addr().unwrap().to_string();
    let front = s.cx.host.listen_tcp(&at).unwrap();
    let host = s.cx.host.clone();
    std::thread::spawn(move || cestmoi::mcp::serve::http(front, Arc::new(cestmoi::mcp::serve::Forward(host))));
    let ask = |method: &str, path: &str, body: &str| -> Value {
        let mut c = std::net::TcpStream::connect(&at).unwrap();
        write!(c, "{method} {path} HTTP/1.1\r\nhost: moi.example.com\r\norigin: {ORIGIN}\r\nconnection: close\r\ncontent-length: {}\r\n\r\n{body}", body.len()).unwrap();
        let mut out = String::new();
        c.read_to_string(&mut out).unwrap();
        assert!(out.contains("content-security-policy"), "{out}");
        serde_json::from_str(out.split("\r\n\r\n").nth(1).unwrap()).unwrap()
    };
    let c = ask("GET", "/api/v1/terminal/challenge", "")["get"]["challenge"].as_str().unwrap().to_string();
    let pass =
        ask("POST", "/api/v1/terminal/open", &json!({ "challenge": c, "credential": phone.get(&c) }).to_string());
    let mut t = tmux(&s);
    let mut page = std::net::TcpStream::connect(&at).unwrap();
    page.set_read_timeout(Some(Duration::from_secs(10))).unwrap();
    write!(page, "GET /api/v1/terminal/live HTTP/1.1\r\nhost: moi.example.com\r\norigin: {ORIGIN}\r\nconnection: Upgrade\r\nupgrade: websocket\r\nsec-websocket-version: 13\r\nsec-websocket-key: dGhlIHNhbXBsZSBub25jZQ==\r\n\r\n").unwrap();
    let mut head = Vec::new();
    let mut byte = [0u8; 1];
    while !head.ends_with(b"\r\n\r\n") {
        page.read_exact(&mut byte).unwrap();
        head.push(byte[0]);
    }
    assert!(head.starts_with(b"HTTP/1.1 101 "), "{}", String::from_utf8_lossy(&head));
    page.write_all(&frame(true, 1, json!({ "pass": pass["pass"], "size": [80, 24] }).to_string().as_bytes())).unwrap();
    say(&mut t, &answers(0, "%0 0 2 0 0 0 0 1 0 0 1 0 0 0 0 0 0 23 0", "", "", "$ "));
    page.write_all(&frame(true, 2, b"exit\r")).unwrap();
    let mut seen = Vec::new();
    while !String::from_utf8_lossy(&seen).contains("$ ") {
        page.read_exact(&mut byte).unwrap();
        seen.push(byte[0]);
    }
    for _ in 0..500 {
        if told(&t).contains("-H 65 78 69 74 0d") {
            return;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    panic!("what was typed never reached tmux: {}", told(&t));
}

/// moi-terminal as systemd runs it, and moi-app's way to it.
fn served(s: &Server, shells: &Arc<Shells>) {
    let listener = s.cx.host.listen_unix(Path::new(terminal::SOCKET), 0o660).unwrap();
    let shells = Arc::clone(shells);
    std::thread::spawn(move || terminal::serve(listener.as_ref(), &shells));
}

/// A page on it, with what it has been sent once `until` is in there, or once it is closed.
fn visits(s: &Server, first: &Value, until: &str) -> (Box<dyn cestmoi::host::Conn>, String) {
    let mut page = s.cx.host.connect_unix(Path::new(terminal::SOCKET)).unwrap();
    page.set_timeout(Some(Duration::from_secs(10))).unwrap();
    let mut line = serde_json::to_vec(&asks("/api/v1/terminal/live", ORIGIN)).unwrap();
    line.push(b'\n');
    page.write_all(&line).unwrap();
    let _ = page.write_all(&frame(true, 1, first.to_string().as_bytes()));
    let (mut seen, mut part) = (Vec::new(), [0u8; 4096]);
    while !String::from_utf8_lossy(&seen).contains(until) {
        match page.read(&mut part) {
            Ok(n) if n > 0 => seen.extend(&part[..n]),
            _ => break,
        }
    }
    (page, String::from_utf8_lossy(&seen).into_owned())
}

/// A program in tmux's place that runs for real: it says what tmux says of a session, and then does `then`.
fn runs_as_tmux(s: &Server, dir: &Path, then: &str) {
    let said = dir.join("said");
    let lines = answers(0, "%0 1 2 0 0 0 0 1 0 0 1 0 0 0 0 0 0 23 0", "before", "", "$ ");
    std::fs::write(&said, format!("{}\n", lines.join("\n"))).unwrap();
    let program = dir.join("tmux");
    let text = format!("#!/bin/sh\ncase \"$*\" in *has-session*) exit 0 ;; esac\ncat '{}'\n{then}\n", said.display());
    std::fs::write(&program, text).unwrap();
    std::fs::set_permissions(&program, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    s.fixture.set_env("MOI_FIXTURE_TMUX", &program.display().to_string());
}

/// Every page that is left lets go of the program it talked to and of its place: Terminal opens however
/// often it was opened before.
#[test]
fn a_page_that_is_left_gives_its_place_back() {
    let (s, mut phone, shells) = app("terminal-left", "");
    let dir = common::scratch("terminal-left-tmux");
    runs_as_tmux(&s, &dir, "cat >/dev/null");
    served(&s, &shells);
    let first = json!({ "pass": pass(&shells, &mut phone), "size": [80, 24] });
    for visit in 0..80 {
        let (page, seen) = visits(&s, &first, "before");
        assert!(seen.contains("before"), "visit {visit}: {seen:?}");
        drop(page);
        // the next one comes when this one has been noticed to be gone, as a person's does
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// The same where the program does not end by itself: it goes on printing, and nobody reads it any more.
#[test]
fn a_page_that_is_left_while_much_is_printed_gives_its_place_back_too() {
    let (s, mut phone, shells) = app("terminal-left-busy", "");
    let dir = common::scratch("terminal-left-busy-tmux");
    runs_as_tmux(&s, &dir, "exec yes '%extended-output %0 0 : more'");
    let first = json!({ "pass": pass(&shells, &mut phone), "size": [80, 24] });
    let (mine, theirs) = UnixStream::pair().unwrap();
    let (over, ends) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        shells.talk(&asks("/api/v1/terminal/live", ORIGIN), Box::new(theirs));
        let _ = over.send(());
    });
    let mut page = mine;
    page.write_all(&frame(true, 1, first.to_string().as_bytes())).unwrap();
    let mut seen = vec![0u8; 20_000];
    page.read_exact(&mut seen).unwrap();
    drop(page);
    ends.recv_timeout(Duration::from_secs(20)).expect("the page's place is given back");
}

/// With every place taken, one more page is told so, and a request too; when one is left, there is room.
#[test]
fn a_page_there_is_no_room_for_is_told_so() {
    let (s, mut phone, shells) = app("terminal-full", "");
    let dir = common::scratch("terminal-full-tmux");
    runs_as_tmux(&s, &dir, "cat >/dev/null");
    served(&s, &shells);
    let first = json!({ "pass": pass(&shells, &mut phone), "size": [80, 24] });
    let mut open: Vec<_> = (0..32)
        .map(|_| {
            let (page, seen) = visits(&s, &first, "before");
            assert!(seen.contains("before"), "{seen:?}");
            page
        })
        .collect();
    let full = "Terminal is open on as many pages as it takes";
    let (_, seen) = visits(&s, &first, "nothing it is sent");
    assert!(seen.starts_with("HTTP/1.1 101 ") && seen.contains(full), "{seen:?}");
    let front = cestmoi::mcp::serve::Forward(s.cx.host.clone());
    let ask = Request { method: "GET".into(), path: "/api/v1/terminal/challenge".into(), ..Request::default() };
    let said = cestmoi::mcp::serve::Answers::answer(&front, &ask);
    assert!(said.status == 503 && String::from_utf8_lossy(&said.body).contains(full), "{said:?}");
    open.pop();
    for _ in 0..200 {
        if visits(&s, &first, "before").1.contains("before") {
            return;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    panic!("there is no room again");
}

/// What a moi-terminal before this one left in the session is ended when the next one starts, and nothing
/// else: not a client that is drawn in somebody's terminal, not another program's, not this one's own.
#[test]
fn clients_that_an_earlier_service_left_are_ended() {
    let (s, _, shells) = app("terminal-left-over", "");
    let listed =
        "env -u TMUX -u TMUX_PANE -u TMUX_TMPDIR tmux -L moi list-clients -F #{client_pid} #{client_control_mode}";
    s.fixture.add_command(listed, 0, "4001 1\n4002 0\n4003 1\n4004 1\n4005 1\n4006 1\n");
    let starters = [
        (4001, "tmux: client", 1),
        (4002, "tmux: client", 1),
        (4003, "tmux: client", 900),
        (4005, "a) 7 (b", 1),
        (4006, "a) S 1 (b", 900),
    ];
    for (pid, name, parent) in starters {
        let dir = format!("/proc/{pid}");
        s.cx.host.create_dir_all(Path::new(&dir), 0o755).unwrap();
        let stat = format!("{pid} ({name}) S {parent} {pid} {pid} 0 -1\n");
        s.cx.host.write(Path::new(&format!("{dir}/stat")), stat.as_bytes(), 0o644).unwrap();
    }
    for pid in 4001..=4006 {
        s.fixture.add_command(&format!("kill -TERM {pid}"), 0, "");
    }
    served(&s, &shells);
    let ended = || s.fixture.commands_run().into_iter().filter(|c| c.starts_with("kill ")).collect::<Vec<_>>();
    for _ in 0..500 {
        if ended().len() >= 2 {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    std::thread::sleep(Duration::from_millis(100));
    assert_eq!(ended(), ["kill -TERM 4001", "kill -TERM 4005"]);
}

/// With no session there is nothing to end, and a tmux that answers with an error is not taken at its word.
#[test]
fn without_a_session_nothing_is_ended() {
    let (s, _, _) = app("terminal-none-left", "");
    terminal::clear_up(s.cx.host.as_ref());
    let listed =
        "env -u TMUX -u TMUX_PANE -u TMUX_TMPDIR tmux -L moi list-clients -F #{client_pid} #{client_control_mode}";
    s.fixture.add_command(listed, 1, "1 1\n");
    terminal::clear_up(s.cx.host.as_ref());
    assert!(!s.fixture.commands_run().iter().any(|c| c.starts_with("kill ")));
}
