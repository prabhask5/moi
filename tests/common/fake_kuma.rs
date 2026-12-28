//! A stand-in for Uptime Kuma: its socket API over Engine.IO long-polling and its push endpoint, kept in
//! memory. It behaves the way Kuma's `server/server.js` does for the events moi uses — which is this
//! file's reading of that code; the integration job (`tests/monitors_sync.rs`, ignored tests) is what
//! checks moi against real Kuma servers.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use cestmoi::host::{FixtureHost, HttpHandler};
use cestmoi::monitors::Inventory;
use serde_json::{Value, json};

#[derive(Default)]
pub struct State {
    pub version: String,
    pub users: Vec<(String, String)>,
    /// A user with two-factor authentication.
    pub two_factor: bool,
    pub monitors: BTreeMap<i64, Value>,
    pub notifications: Vec<Value>,
    pub tags: Vec<Value>,
    /// (tag id, monitor id)
    pub monitor_tags: Vec<(i64, i64)>,
    next_id: i64,
    /// session id → (logged in, packets waiting to be polled)
    sessions: BTreeMap<String, (bool, Vec<String>)>,
    /// Every event received, as `name args…`.
    pub events: Vec<String>,
    /// Every push received, as `token status msg`.
    pub pushes: Vec<String>,
    /// `add` fails for monitors with this name.
    pub refuse_name: Option<String>,
    /// The next event of this name is carried out and never acknowledged: the answer is lost.
    pub lose_answer: Option<String>,
    /// So many sign-ins to come are refused, as Kuma does with more than 20 in a minute.
    pub too_many: usize,
    /// Kuma is restarting: every request gets a 503.
    pub down: bool,
    /// As Kuma 2 (`await sendInfo(socket)` in its `connection` handler, 2.5.13): `info` comes in a
    /// later poll than the join, and an event that arrives before it is dropped, never answered.
    pub handlers_after_info: bool,
    /// Sessions whose `info` has been polled (with `handlers_after_info`, those that are answered).
    ready: std::collections::BTreeSet<String>,
    /// Sessions owed an `info` at their next poll.
    info_owed: std::collections::BTreeSet<String>,
    pub pings_sent: usize,
    pub pongs: usize,
    /// The settings of every test notification sent.
    pub tests: Vec<Value>,
    /// What the mail server or push service answers a test with, when it refuses it.
    pub refuse_test: Option<String>,
    /// The status pages by slug: `{config, groups}` as they were saved.
    pub pages: BTreeMap<String, Value>,
    /// The time, where a test gives one: with it a 1.x keeps a copy of a push monitor that is stopped
    /// within its interval of its start, as Kuma 1.23.17 does (2.5.13 does not).
    pub clock: Option<Arc<dyn Fn() -> i64 + Send + Sync>>,
    /// monitor id → when it last started, and the name it had then.
    started: BTreeMap<i64, (i64, String)>,
    /// The names of the copies left inside: each alerts once more, under that name.
    pub copies: Vec<String>,
}

#[derive(Clone)]
pub struct FakeKuma(pub Arc<Mutex<State>>);

fn http(status: &str, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=UTF-8\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

fn decode(text: &str) -> String {
    let bytes = text.as_bytes();
    let (mut out, mut i) = (Vec::new(), 0);
    while i < bytes.len() {
        if bytes[i] == b'%'
            && i + 2 < bytes.len()
            && let Ok(byte) = u8::from_str_radix(&text[i + 1..i + 3], 16)
        {
            out.push(byte);
            i += 3;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

impl State {
    /// A push monitor is stopped (an edit, a pause, a resume all do it first): within its interval of
    /// its start, a 1.x cannot take back the timer of its first look.
    fn stopped(&mut self, id: i64) {
        let Some(now) = self.clock.as_ref().map(|clock| clock()) else { return };
        let interval = self.monitors.get(&id).and_then(|m| m["interval"].as_i64()).unwrap_or(60);
        if let Some((at, name)) = self.started.remove(&id)
            && self.version.starts_with('1')
            && now - at < interval
        {
            self.copies.push(name);
        }
    }

    fn start(&mut self, id: i64) {
        let Some(now) = self.clock.as_ref().map(|clock| clock()) else { return };
        if let Some(monitor) = self.monitors.get(&id).filter(|m| m["type"] == "push") {
            let name = monitor["name"].as_str().unwrap_or_default().to_string();
            self.started.insert(id, (now, name));
        }
    }
}

impl FakeKuma {
    /// An empty Kuma of this version with one user.
    pub fn new(version: &str, username: &str, password: &str) -> Self {
        let state = State {
            version: version.to_string(),
            users: vec![(username.to_string(), password.to_string())],
            next_id: 100,
            ..State::default()
        };
        Self(Arc::new(Mutex::new(state)))
    }

    /// Fill it with what an inventory says Kuma has.
    pub fn seed(&self, inventory: &Inventory) {
        let mut state = self.0.lock().unwrap();
        for (id, name) in &inventory.notifications {
            let kind = inventory.kinds.get(name).map_or("webhook", String::as_str);
            let config = json!({ "name": name, "type": kind }).to_string();
            state
                .notifications
                .push(json!({ "id": id, "name": name, "active": true, "isDefault": false, "config": config }));
        }
        for (id, name) in &inventory.tags {
            state.tags.push(json!({ "id": id, "name": name, "color": "#000000" }));
        }
        for m in &inventory.monitors {
            let notifications: serde_json::Map<String, Value> = inventory
                .notifications
                .iter()
                .filter(|(_, n)| m.notifications.contains(n))
                .map(|(id, _)| (id.to_string(), json!(true)))
                .collect();
            state.monitors.insert(
                m.id,
                json!({
                    "id": m.id, "name": m.name, "type": m.kind, "active": m.active, "interval": m.interval, "maxretries": m.retries.unwrap_or(0),
                    "pushToken": m.push_token, "docker_container": m.docker_container, "docker_host": m.docker_host, "url": m.url, "parent": m.parent, "hostname": m.hostname, "port": m.port,
                    "dns_resolve_server": m.dns_server, "dns_resolve_type": m.dns_type, "description": m.description,
                    "notificationIDList": notifications, "accepted_statuscodes": ["200-299"],
                    // what a seeded monitor does not say, Kuma does not say either
                    "retryInterval": m.retry_interval, "resendInterval": m.resend,
                }),
            );
            for tag in &m.tags {
                if let Some((id, _)) = inventory.tags.iter().find(|(_, name)| name == tag) {
                    state.monitor_tags.push((*id, m.id));
                }
            }
        }
    }

    /// Be the network of this fixture host.
    pub fn serve(&self, fixture: &FixtureHost) {
        let kuma = self.clone();
        let handler: HttpHandler = Arc::new(move |_authority, raw| kuma.answer(raw));
        fixture.set_http(handler);
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Events that change something, in order.
    pub fn changes(&self) -> Vec<String> {
        let reads =
            ["login", "getTags", "getMonitor", "getMonitorList", "needSetup", "getStatusPage", "testNotification"];
        self.state().events.iter().filter(|e| !reads.contains(&e.split(' ').next().unwrap())).cloned().collect()
    }

    pub fn monitor_named(&self, name: &str) -> Option<Value> {
        self.state().monitors.values().find(|m| m["name"] == name).cloned()
    }

    pub fn tags_of(&self, monitor: i64) -> Vec<String> {
        let state = self.state();
        state
            .monitor_tags
            .iter()
            .filter(|(_, m)| *m == monitor)
            .filter_map(|(t, _)| state.tags.iter().find(|tag| tag["id"] == *t)?["name"].as_str().map(str::to_string))
            .collect()
    }

    fn answer(&self, raw: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(raw);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let mut first = head.lines().next().unwrap_or_default().split_whitespace();
        let (method, target) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        let (path, query) = target.split_once('?').unwrap_or((target, ""));
        let param = |name: &str| query.split('&').find_map(|pair| pair.strip_prefix(&format!("{name}="))).map(decode);
        let mut state = self.0.lock().unwrap();
        if state.down {
            return http("503 Service Unavailable", "restarting");
        }
        if let Some(token) = path.strip_prefix("/api/push/") {
            let known = state.monitors.values().any(|m| m["pushToken"] == token && m["active"] != false);
            if !known {
                return http("404 Not Found", r#"{"ok":false,"msg":"Monitor not found or not active."}"#);
            }
            state.pushes.push(format!(
                "{token} {} {}",
                param("status").unwrap_or_default(),
                param("msg").unwrap_or_default()
            ));
            return http("200 OK", r#"{"ok":true}"#);
        }
        if path != "/socket.io/" {
            return http("404 Not Found", "not found");
        }
        let Some(sid) = param("sid") else {
            let sid = format!("sid{}", state.sessions.len() + 1);
            state.sessions.insert(sid.clone(), (false, Vec::new()));
            return http(
                "200 OK",
                &format!(
                    r#"0{{"sid":"{sid}","upgrades":["websocket"],"pingInterval":25000,"pingTimeout":20000,"maxPayload":1000000}}"#
                ),
            );
        };
        if !state.sessions.contains_key(&sid) {
            return http("400 Bad Request", r#"{"code":1,"message":"Session ID unknown"}"#);
        }
        if method == "GET" {
            // the join is polled first and `info` in the poll after it, as Kuma 2 sends them
            let joining = state.sessions[&sid].1.iter().any(|p| p.starts_with("40"));
            if !joining && state.info_owed.remove(&sid) {
                let info = json!(["info", { "primaryBaseURL": null, "serverTimezone": "UTC" }]);
                state.sessions.get_mut(&sid).unwrap().1.push(format!("42{info}"));
            }
            let waiting = std::mem::take(&mut state.sessions.get_mut(&sid).unwrap().1);
            if waiting.iter().any(|p| p.starts_with(r#"42["info""#)) {
                state.ready.insert(sid.clone());
            }
            if waiting.is_empty() {
                // nothing to say: the real server would hold the poll until its ping is due
                state.pings_sent += 1;
                return http("200 OK", "2");
            }
            return http("200 OK", &waiting.join("\u{1e}"));
        }
        for packet in body.split('\u{1e}') {
            if packet == "40" && state.handlers_after_info {
                state.sessions.get_mut(&sid).unwrap().1.push(format!(r#"40{{"sid":"{sid}-io"}}"#));
                state.info_owed.insert(sid.clone());
            } else if packet == "40" {
                let info = json!(["info", { "primaryBaseURL": null, "serverTimezone": "UTC" }]);
                state
                    .sessions
                    .get_mut(&sid)
                    .unwrap()
                    .1
                    .extend([format!(r#"40{{"sid":"{sid}-io"}}"#), format!("42{info}")]);
            } else if packet == "3" {
                state.pongs += 1;
            } else if packet == "1" {
                state.sessions.remove(&sid);
            } else if let Some(rest) = packet.strip_prefix("42") {
                if state.handlers_after_info && !state.ready.contains(&sid) {
                    // no handler yet: socket.io drops the event
                    continue;
                }
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                let (id, json_text) = rest.split_at(digits);
                let mut items: Vec<Value> = serde_json::from_str(json_text).unwrap();
                let event = items.remove(0).as_str().unwrap().to_string();
                let (answer, after) = state.handle(&sid, &event, &items);
                let lost = state.lose_answer.as_deref() == Some(event.as_str());
                if lost {
                    state.lose_answer = None;
                }
                let Some(session) = state.sessions.get_mut(&sid) else { continue };
                if !lost {
                    session.1.push(format!("43{id}[{answer}]"));
                }
                session.1.extend(after);
            }
        }
        http("200 OK", "ok")
    }
}

impl State {
    fn monitor_list(&self) -> Value {
        let list: serde_json::Map<String, Value> = self
            .monitors
            .iter()
            .map(|(id, m)| {
                let mut m = m.clone();
                let tags: Vec<Value> = self
                    .monitor_tags
                    .iter()
                    .filter(|(_, monitor)| monitor == id)
                    .filter_map(|(tag, _)| self.tags.iter().find(|t| t["id"] == *tag))
                    .map(|t| json!({ "tag_id": t["id"], "monitor_id": id, "value": "", "name": t["name"], "color": t["color"] }))
                    .collect();
                m["tags"] = json!(tags);
                (id.to_string(), m)
            })
            .collect();
        Value::Object(list)
    }

    fn next(&mut self) -> i64 {
        self.next_id += 1;
        self.next_id
    }

    /// (acknowledgement, events emitted afterwards)
    fn handle(&mut self, sid: &str, event: &str, args: &[Value]) -> (Value, Vec<String>) {
        // passwords never go into the log of events
        let shown: Vec<String> =
            if event == "login" || event == "setup" { Vec::new() } else { args.iter().map(Value::to_string).collect() };
        self.events.push(format!("{event} {}", shown.join(" ")).trim_end().to_string());
        let emit = |name: &str, value: Value| format!("42{}", json!([name, value]));
        match event {
            "needSetup" => return (json!(self.users.is_empty()), Vec::new()),
            "setup" => {
                if !self.users.is_empty() {
                    return (
                        json!({ "ok": false, "msg": "Uptime Kuma has been initialized. If you want to run setup again, please delete the database." }),
                        Vec::new(),
                    );
                }
                self.users.push((args[0].as_str().unwrap().to_string(), args[1].as_str().unwrap().to_string()));
                return (json!({ "ok": true, "msg": "Added Successfully." }), Vec::new());
            }
            "login" if self.too_many > 0 => {
                self.too_many -= 1;
                return (json!({ "ok": false, "msg": "Too frequently, try again later." }), Vec::new());
            }
            "login" => {
                let (user, password) = (
                    args[0]["username"].as_str().unwrap_or_default(),
                    args[0]["password"].as_str().unwrap_or_default(),
                );
                if !self.users.iter().any(|(u, p)| u == user && p == password) {
                    return (json!({ "ok": false, "msg": "Incorrect username or password." }), Vec::new());
                }
                if self.two_factor {
                    return (json!({ "tokenRequired": true }), Vec::new());
                }
                self.sessions.get_mut(sid).unwrap().0 = true;
                let after = vec![
                    emit("monitorList", self.monitor_list()),
                    emit(
                        "info",
                        json!({ "version": self.version, "latestVersion": self.version, "primaryBaseURL": null, "serverTimezone": "UTC" }),
                    ),
                    emit("notificationList", json!(self.notifications)),
                    emit("dockerHostList", json!([])),
                    emit("heartbeatList", json!([1, [], true])),
                ];
                return (json!({ "ok": true, "token": "FAKE.jwt.token" }), after);
            }
            _ => {}
        }
        if !self.sessions.get(sid).is_some_and(|s| s.0) {
            return (json!({ "ok": false, "msg": "You are not logged in." }), Vec::new());
        }
        let id_arg = args.first().and_then(Value::as_i64).unwrap_or_default();
        let answer = match event {
            "getTags" => json!({ "ok": true, "tags": self.tags }),
            "addTag" => {
                let tag = json!({ "id": self.next(), "name": args[0]["name"], "color": args[0]["color"] });
                self.tags.push(tag.clone());
                json!({ "ok": true, "tag": tag })
            }
            "addMonitorTag" => {
                self.monitor_tags.push((args[0].as_i64().unwrap(), args[1].as_i64().unwrap()));
                json!({ "ok": true, "msg": "Added Successfully." })
            }
            "deleteMonitorTag" => {
                let (tag, monitor) = (args[0].as_i64().unwrap(), args[1].as_i64().unwrap());
                self.monitor_tags.retain(|pair| *pair != (tag, monitor));
                json!({ "ok": true, "msg": "Deleted Successfully." })
            }
            "addNotification" => {
                let mut settings = args[0].clone();
                // applied once by the real server, never stored
                settings["applyExisting"] = json!(false);
                let id = match args[1].as_i64() {
                    Some(id) if self.notifications.iter().any(|n| n["id"] == id) => id,
                    Some(_) => return (json!({ "ok": false, "msg": "notification not found" }), Vec::new()),
                    None => self.next(),
                };
                let saved = json!({
                    "id": id, "name": settings["name"], "active": true, "userId": 1,
                    "isDefault": settings["isDefault"].as_bool().unwrap_or(false), "config": settings.to_string(),
                });
                self.notifications.retain(|n| n["id"] != id);
                self.notifications.push(saved);
                self.notifications.sort_by_key(|n| n["id"].as_i64());
                return (
                    json!({ "ok": true, "msg": "Saved.", "id": id }),
                    vec![emit("notificationList", json!(self.notifications))],
                );
            }
            "deleteNotification" => {
                let before = self.notifications.len();
                self.notifications.retain(|n| n["id"] != id_arg);
                if self.notifications.len() == before {
                    return (json!({ "ok": false, "msg": "notification not found" }), Vec::new());
                }
                // Kuma's database takes it off every monitor with it
                for monitor in self.monitors.values_mut() {
                    if let Some(list) = monitor["notificationIDList"].as_object_mut() {
                        list.remove(&id_arg.to_string());
                    }
                }
                return (
                    json!({ "ok": true, "msg": "Deleted" }),
                    vec![emit("notificationList", json!(self.notifications))],
                );
            }
            "deleteStatusPage" => {
                if self.pages.remove(args[0].as_str().unwrap_or_default()).is_some() {
                    json!({ "ok": true })
                } else {
                    json!({ "ok": false, "msg": "No slug?" })
                }
            }
            "testNotification" => {
                self.tests.push(args[0].clone());
                match &self.refuse_test {
                    Some(why) => json!({ "ok": false, "msg": why }),
                    None => json!({ "ok": true, "msg": "Sent Successfully." }),
                }
            }
            "getStatusPage" => match self.pages.get(args[0].as_str().unwrap_or_default()) {
                Some(page) => json!({ "ok": true, "config": page["config"] }),
                None => json!({ "ok": false, "msg": "No slug?" }),
            },
            "addStatusPage" => {
                let (title, slug) = (args[0].as_str().unwrap_or_default(), args[1].as_str().unwrap_or_default());
                if title.is_empty() || slug.is_empty() {
                    json!({ "ok": false, "msg": "Please input all fields" })
                } else if self.pages.contains_key(slug) {
                    json!({ "ok": false, "msg": "SQLITE_CONSTRAINT: UNIQUE constraint failed: status_page.slug" })
                } else {
                    self.pages.insert(
                        slug.to_string(),
                        json!({ "config": { "slug": slug, "title": title, "theme": "auto" }, "groups": [] }),
                    );
                    json!({ "ok": true, "msg": "successAdded", "slug": slug })
                }
            }
            "saveStatusPage" => {
                let slug = args[0].as_str().unwrap_or_default().to_string();
                let two = self.version.starts_with('2');
                // 2.x refuses a page whose analytics type is anything but null or one it knows
                let known = self.pages.contains_key(&slug);
                if !known {
                    json!({ "ok": false, "msg": "No slug?" })
                } else if two && !args[1].get("analyticsType").is_some_and(Value::is_null) {
                    json!({ "ok": false, "msg": "Invalid analytics type" })
                } else if !args[1]["domainNameList"].is_array() {
                    json!({ "ok": false, "msg": "Invalid array" })
                } else {
                    self.pages.insert(slug, json!({ "config": args[1], "icon": args[2], "groups": args[3] }));
                    json!({ "ok": true, "publicGroupList": args[3] })
                }
            }
            "getMonitorList" => return (json!({ "ok": true }), vec![emit("monitorList", self.monitor_list())]),
            "add" => {
                let mut monitor = args[0].clone();
                // what the real server would choke on
                let two = self.version.starts_with('2');
                let unknown = monitor
                    .as_object()
                    .unwrap()
                    .keys()
                    .find(|k| !two && ["conditions", "rabbitmqNodes"].contains(&k.as_str()))
                    .cloned();
                if let Some(column) = unknown {
                    json!({ "ok": false, "msg": format!("table monitor has no column named {column}") })
                } else if two && !monitor["conditions"].is_array() {
                    json!({ "ok": false, "msg": "SQLITE_CONSTRAINT: NOT NULL constraint failed: monitor.conditions" })
                } else if !monitor["accepted_statuscodes"].is_array()
                    || monitor["name"].as_str().is_none_or(str::is_empty)
                {
                    json!({ "ok": false, "msg": "Invalid monitor" })
                } else if self.refuse_name.as_deref() == monitor["name"].as_str() {
                    json!({ "ok": false, "msg": "database is locked" })
                } else {
                    let id = self.next();
                    monitor["id"] = json!(id);
                    monitor["active"] = json!(true);
                    self.monitors.insert(id, monitor);
                    self.start(id);
                    json!({ "ok": true, "msg": "Added Successfully.", "monitorID": id })
                }
            }
            "getMonitor" => match self.monitors.get(&id_arg) {
                Some(m) => json!({ "ok": true, "monitor": m }),
                None => json!({ "ok": false, "msg": "Monitor not found" }),
            },
            "editMonitor" => {
                let id = args[0]["id"].as_i64().unwrap_or_default();
                match self.monitors.get_mut(&id) {
                    Some(monitor) => {
                        let runs = monitor["active"] != json!(false);
                        *monitor = args[0].clone();
                        if runs {
                            self.stopped(id);
                            self.start(id);
                        }
                        json!({ "ok": true, "msg": "Saved.", "monitorID": id })
                    }
                    None => json!({ "ok": false, "msg": "Monitor not found" }),
                }
            }
            "pauseMonitor" | "resumeMonitor" => match self.monitors.get_mut(&id_arg) {
                Some(m) => {
                    m["active"] = json!(event == "resumeMonitor");
                    self.stopped(id_arg);
                    if event == "resumeMonitor" {
                        self.start(id_arg);
                    }
                    json!({ "ok": true, "msg": "Done" })
                }
                None => json!({ "ok": false, "msg": "Monitor not found" }),
            },
            "deleteMonitor" => {
                if self.monitors.remove(&id_arg).is_some() {
                    self.monitor_tags.retain(|(_, m)| *m != id_arg);
                    json!({ "ok": true, "msg": "Deleted Successfully." })
                } else {
                    json!({ "ok": false, "msg": "Monitor not found" })
                }
            }
            other => json!({ "ok": false, "msg": format!("unknown event {other}") }),
        };
        (answer, Vec::new())
    }
}

/// What Uptime Kuma does with a push monitor, by its own rules (server/model/monitor.js and
/// api-router.js, versions 1.23.17 and 2.0.2), from the monitor's fields as moi left them: each beat,
/// as `(second, status, told)`. `two`: Kuma 2, whose handler for a pushed beat counts the downs in a
/// row and tells again after `resendInterval` of them; 1.23's tells of a pushed beat only when the
/// status changes ("DOWN -> DOWN = not important") and never reads `resendInterval` there.
/// Kuma 2's own look runs on its own timer, which a pushed beat does not start again (2.5.13: the
/// handler of `/api/push/:pushToken` stores the beat and arms nothing), so while a monitor is down
/// its looks write their "No heartbeat in the time window" beats between moi's reports, and both
/// count towards the repeat: it can come every 13 minutes where 30 is set.
/// `pushes` are moi's reports, `(second, up)`, in order. A pushed status is the beat's, as sent; the
/// monitor's own look, `interval` after an up and `retryInterval` after
/// anything else, finds "no heartbeat in the time window" when the last beat was not up, and is then
/// down or, with retries left, pending. Kuma tells of up → down, down → up and pending → down, never of
/// pending → up, and again after `resendInterval` downs in a row.
#[must_use]
pub fn push_rules(monitor: &Value, pushes: &[(u64, bool)], until: u64, two: bool) -> Vec<(u64, &'static str, bool)> {
    let field = |key: &str| monitor[key].as_u64().unwrap_or(0);
    let (interval, retry, maxretries, resend) =
        (field("interval"), field("retryInterval"), field("maxretries"), field("resendInterval"));
    let mut beats: Vec<(u64, &'static str, bool)> = Vec::new();
    let (mut retries, mut downs) = (0, 0);
    let mut look = interval;
    let mut pushes = pushes.iter().peekable();
    let mut beat = |at: u64, up: bool, pushed: bool, beats: &mut Vec<(u64, &'static str, bool)>| -> u64 {
        let before = beats.last().map(|b| b.1);
        let status = if up {
            retries = 0;
            "up"
        } else if !pushed && maxretries > 0 && retries < maxretries {
            retries += 1;
            "pending"
        } else {
            "down"
        };
        let mut told =
            matches!((before, status), (Some("up") | None, "down") | (Some("down"), "up") | (Some("pending"), "down"));
        if status == "down" {
            if told {
                downs = 0;
            } else if two || !pushed {
                downs += 1;
                if resend > 0 && downs >= resend {
                    told = true;
                    downs = 0;
                }
            }
        }
        beats.push((at, status, told));
        at + if status == "up" { interval } else { retry.max(1) }
    };
    loop {
        let next_push = pushes.peek().map(|p| p.0);
        match next_push {
            Some(at) if at <= look && at <= until => {
                let up = pushes.next().unwrap().1;
                let next = beat(at, up, true, &mut beats);
                if !two {
                    look = next;
                }
            }
            _ if look <= until => {
                // the monitor's own look: an up within the interval waits for the rest of it
                let last = beats.last().copied();
                match last {
                    Some((at, "up", _)) if look - at <= interval => look = at + interval + 1,
                    _ => look = beat(look, false, false, &mut beats),
                }
            }
            _ => return beats,
        }
    }
}
