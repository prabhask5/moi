//! A fake AdGuard Home for `FixtureHost`: its web API as the real one answers it (v1.0.2, and with
//! `legacy` the status codes and fields of v0.107.43), and its DNS server over TCP, answering from the
//! rewrites. Everything a test wants to assert afterwards is in its state: the rewrites, the settings
//! it was sent, how many logins were tried, every request in order.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use cestmoi::host::{FixtureHost, HttpHandler};
use serde_json::{Value, json};

pub const USERNAME: &str = "owner";
pub const PASSWORD: &str = "FAKEadguardpassword";
pub const FILTER_URL: &str = "https://adguardteam.github.io/HostlistsRegistry/assets/filter_1.txt";

#[derive(Debug)]
pub struct State {
    pub version: String,
    /// Answer as v0.107.43 does: 403 without a session, 400 for a wrong login, rewrites without `enabled`.
    pub legacy: bool,
    /// The first-time setup is done.
    pub set_up: bool,
    /// The login that is accepted; none on a set-up server means it answers anybody.
    pub login: Option<(String, String)>,
    pub sessions: Vec<String>,
    /// Logins that were tried, right or wrong.
    pub logins: u32,
    wrong: u32,
    /// Too many wrong logins: every login is refused with 429.
    pub locked: bool,
    pub rewrites: Vec<Value>,
    /// What the first-time setup says about port 53 (empty: free).
    pub dns_port_says: String,
    /// What the setup was given: `web`, `dns`.
    pub configured: Value,
    /// Path → the last body sent there, for the settings calls.
    pub settings: BTreeMap<String, Value>,
    pub filters: Vec<Value>,
    pub dhcp: Value,
    /// `/control/dhcp/find_active_dhcp`'s `v4.other_server`; `Null` answers 500.
    pub other_dhcp: Value,
    /// It reaches its own DNS servers: a name without a rewrite gets an address (else NXDOMAIN).
    pub upstream: bool,
    /// The addresses that asked it something, as `/control/stats` lists them.
    pub clients: Vec<String>,
    /// `METHOD /path`, in order.
    pub requests: Vec<String>,
    next_session: u32,
}

#[derive(Debug, Clone)]
pub struct FakeAdGuard(Arc<Mutex<State>>);

fn respond(status: u16, headers: &str, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status} X\r\n{headers}Content-Length: {}\r\n\r\n{body}", body.len()).into_bytes()
}

fn ok(body: &Value) -> Vec<u8> {
    respond(200, "Content-Type: application/json\r\n", &body.to_string())
}

impl FakeAdGuard {
    /// One that is set up, with the login [`USERNAME`] / [`PASSWORD`], AdGuard's own two filter
    /// lists, no rewrites and DHCP off.
    pub fn new() -> Self {
        Self(Arc::new(Mutex::new(State {
            version: "v1.0.2".to_string(),
            legacy: false,
            set_up: true,
            login: Some((USERNAME.to_string(), PASSWORD.to_string())),
            sessions: Vec::new(),
            logins: 0,
            wrong: 0,
            locked: false,
            rewrites: Vec::new(),
            dns_port_says: String::new(),
            configured: Value::Null,
            settings: BTreeMap::new(),
            filters: vec![
                json!({ "id": 1, "name": "AdGuard DNS filter", "url": FILTER_URL, "enabled": true }),
                json!({ "id": 2, "name": "AdAway Default Blocklist", "url": "https://example.invalid/2.txt", "enabled": false }),
            ],
            dhcp: json!({
                "enabled": false, "interface_name": "",
                "v4": { "gateway_ip": "", "subnet_mask": "", "range_start": "", "range_end": "", "lease_duration": 0 },
                "leases": [], "static_leases": [],
            }),
            other_dhcp: json!({ "found": "no" }),
            upstream: false,
            clients: Vec::new(),
            requests: Vec::new(),
            next_session: 1,
        })))
    }

    /// One that still shows its first-time setup page.
    pub fn fresh() -> Self {
        let fake = Self::new();
        {
            let mut state = fake.state();
            state.set_up = false;
            state.login = None;
        }
        fake
    }

    /// Be the web page at `address` (`127.0.0.1:8085`) of this fixture host.
    pub fn serve(&self, fixture: &FixtureHost, address: &str) {
        let fake = self.clone();
        let handler: HttpHandler = Arc::new(move |_authority, raw| fake.answer(raw));
        fixture.set_http_at(address, handler);
    }

    /// Be the DNS server at `address` (`127.0.0.1:53`) of this fixture host.
    pub fn serve_dns(&self, fixture: &FixtureHost, address: &str) {
        let fake = self.clone();
        let handler: HttpHandler = Arc::new(move |_authority, raw| fake.resolve(raw));
        fixture.set_http_at(address, handler);
    }

    /// As `serve_dns`, with the first `silent` questions left without an answer (as a question that
    /// goes unanswered while AdGuard Home waits on its own servers).
    pub fn serve_dns_after(&self, fixture: &FixtureHost, address: &str, silent: usize) {
        let fake = self.clone();
        let left = Arc::new(std::sync::atomic::AtomicUsize::new(silent));
        let handler: HttpHandler = Arc::new(move |_authority, raw| {
            let quiet =
                left.fetch_update(std::sync::atomic::Ordering::SeqCst, std::sync::atomic::Ordering::SeqCst, |n| {
                    n.checked_sub(1)
                });
            if quiet.is_ok() { Vec::new() } else { fake.resolve(raw) }
        });
        fixture.set_http_at(address, handler);
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// The rewrites as `name → answer` pairs.
    pub fn rewrites(&self) -> Vec<(String, String)> {
        let pair = |r: &Value| (r["domain"].as_str().unwrap().to_string(), r["answer"].as_str().unwrap().to_string());
        self.state().rewrites.iter().map(pair).collect()
    }

    pub fn add_rewrite(&self, name: &str, answer: &str) {
        let mut state = self.state();
        let rewrite = if state.legacy {
            json!({ "domain": name, "answer": answer })
        } else {
            json!({ "domain": name, "answer": answer, "enabled": true })
        };
        state.rewrites.push(rewrite);
    }

    /// How often `METHOD /path` was asked.
    pub fn asked(&self, request: &str) -> usize {
        self.state().requests.iter().filter(|r| r.as_str() == request).count()
    }

    fn answer(&self, raw: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(raw);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        let mut lines = head.lines();
        let mut first = lines.next().unwrap_or_default().split(' ');
        let (method, path) = (first.next().unwrap_or_default(), first.next().unwrap_or_default());
        let cookie = lines
            .filter_map(|l| l.split_once(": "))
            .find(|(name, _)| name.eq_ignore_ascii_case("cookie"))
            .map(|(_, value)| value.to_string());
        let body: Value = serde_json::from_str(body).unwrap_or(Value::Null);
        let mut state = self.state();
        state.requests.push(format!("{method} {path}"));
        let state = &mut *state;

        if !state.set_up {
            return match (method, path) {
                ("GET", "/control/install/get_addresses") => {
                    ok(&json!({ "web_port": 80, "dns_port": 53, "interfaces": {} }))
                }
                ("POST", "/control/install/check_config") => ok(&json!({
                    "web": { "status": "", "can_autofix": false },
                    "dns": { "status": state.dns_port_says, "can_autofix": !state.dns_port_says.is_empty() },
                    "static_ip": { "static": "", "ip": "", "error": "" },
                })),
                ("POST", "/control/install/configure") => {
                    let login = (
                        body["username"].as_str().unwrap().to_string(),
                        body["password"].as_str().unwrap().to_string(),
                    );
                    state.login = Some(login);
                    state.configured = json!({ "web": body["web"], "dns": body["dns"] });
                    state.set_up = true;
                    respond(200, "", "OK\n")
                }
                _ => respond(302, "Location: /control/install.html\r\n", ""),
            };
        }
        let denied = if state.legacy { respond(403, "", "Forbidden") } else { respond(401, "", "") };
        match (method, path) {
            ("POST", "/control/login") => {
                state.logins += 1;
                if state.locked {
                    return respond(429, "Retry-After: 899\r\n", "auth: blocked for 14m59s\n");
                }
                let given = (body["name"].as_str().unwrap_or_default(), body["password"].as_str().unwrap_or_default());
                if state.login.as_ref().is_some_and(|(name, password)| (name.as_str(), password.as_str()) == given) {
                    let session = format!("agh_session=FAKEsession{:04}", state.next_session);
                    state.next_session += 1;
                    state.sessions.push(session.clone());
                    return respond(200, &format!("Set-Cookie: {session}; Path=/; HttpOnly; SameSite=Lax\r\n"), "OK\n");
                }
                state.wrong += 1;
                state.locked = state.wrong >= 5;
                return respond(if state.legacy { 400 } else { 403 }, "", "invalid username or password\n");
            }
            ("GET", "/control/logout") => {
                state.sessions.retain(|s| Some(s) != cookie.as_ref());
                return respond(302, "Location: /login.html\r\n", "");
            }
            _ => {}
        }
        if state.login.is_some() && !cookie.is_some_and(|c| state.sessions.contains(&c)) {
            return denied;
        }
        match (method, path) {
            ("GET", "/control/status") => ok(&json!({
                "version": state.version, "dns_addresses": ["127.0.0.1", "::1", "192.168.7.2"], "dns_port": 53,
                "http_port": 8085, "protection_enabled": true, "dhcp_available": true, "running": true,
            })),
            ("GET", "/control/rewrite/list") => ok(&Value::Array(state.rewrites.clone())),
            ("POST", "/control/rewrite/add") => {
                // the real one takes the same rewrite a second time, too
                let mut rewrite = json!({ "domain": body["domain"], "answer": body["answer"] });
                if !state.legacy {
                    rewrite["enabled"] = json!(body["enabled"].as_bool().unwrap_or(true));
                }
                state.rewrites.push(rewrite);
                respond(200, "", "")
            }
            ("POST", "/control/rewrite/delete") => {
                state.rewrites.retain(|r| r["domain"] != body["domain"] || r["answer"] != body["answer"]);
                respond(200, "", "")
            }
            ("GET", "/control/filtering/status") => {
                ok(&json!({ "filters": state.filters, "interval": 24, "enabled": true }))
            }
            ("POST", "/control/filtering/add_url") => {
                state.filters.push(json!({ "id": 9, "name": body["name"], "url": body["url"], "enabled": true }));
                respond(200, "", "OK 1 rules\n")
            }
            ("POST", "/control/filtering/set_url") => {
                for filter in &mut state.filters {
                    if filter["url"] == body["url"] {
                        filter["enabled"] = body["data"]["enabled"].clone();
                    }
                }
                respond(200, "", "")
            }
            ("POST", "/control/dns_config" | "/control/filtering/config")
            | ("PUT", "/control/stats/config/update" | "/control/querylog/config/update") => {
                state.settings.insert(path.to_string(), body);
                respond(200, "", "")
            }
            ("GET", "/control/stats") => {
                let top: Vec<Value> = state.clients.iter().map(|c| json!({ c.as_str(): 1 })).collect();
                ok(&json!({ "top_clients": top, "num_dns_queries": top.len() }))
            }
            ("GET", "/control/dhcp/status") => ok(&state.dhcp),
            ("POST", "/control/dhcp/find_active_dhcp") => match &state.other_dhcp {
                Value::Null => respond(500, "", "finding active dhcp: boom\n"),
                other => ok(
                    &json!({ "v4": { "other_server": other }, "v6": { "other_server": { "found": "error", "error": "no ipv6" } } }),
                ),
            },
            ("POST", "/control/dhcp/set_config") => {
                state.dhcp["enabled"] = body["enabled"].clone();
                state.dhcp["interface_name"] = body["interface_name"].clone();
                state.dhcp["v4"] = body["v4"].clone();
                respond(200, "", "")
            }
            _ => respond(404, "", "404 page not found\n"),
        }
    }

    /// One DNS question over TCP, answered from the rewrites: the exact name, else a `*.` rewrite it
    /// falls under, else `NXDOMAIN`.
    fn resolve(&self, raw: &[u8]) -> Vec<u8> {
        let query = &raw[2..];
        let mut labels = Vec::new();
        let mut at = 12;
        while query[at] != 0 {
            let len = usize::from(query[at]);
            labels.push(String::from_utf8_lossy(&query[at + 1..at + 1 + len]).to_ascii_lowercase());
            at += 1 + len;
        }
        let name = labels.join(".");
        let kind = u16::from_be_bytes([query[at + 1], query[at + 2]]);
        let question = &query[12..at + 5];
        let state = self.state();
        let goes = |r: &&Value| {
            let domain = r["domain"].as_str().unwrap_or_default().to_ascii_lowercase();
            r["enabled"] != false
                && (domain == name || domain.strip_prefix('*').is_some_and(|rest| name.ends_with(rest)))
        };
        let matching: Vec<&Value> = state.rewrites.iter().filter(goes).collect();
        let mut records = Vec::new();
        for rewrite in &matching {
            let data = match (kind, rewrite["answer"].as_str().unwrap_or_default().parse::<std::net::IpAddr>()) {
                (1, Ok(std::net::IpAddr::V4(ip))) => ip.octets().to_vec(),
                (28, Ok(std::net::IpAddr::V6(ip))) => ip.octets().to_vec(),
                _ => continue,
            };
            // the name is the question's (a pointer to it), class IN, ttl 10
            let mut record = vec![0xc0, 0x0c];
            record.extend_from_slice(&kind.to_be_bytes());
            record.extend_from_slice(&[0, 1, 0, 0, 0, 10]);
            record.extend_from_slice(&u16::try_from(data.len()).unwrap().to_be_bytes());
            record.extend_from_slice(&data);
            records.push(record);
        }
        if matching.is_empty() && state.upstream && kind == 1 {
            let mut record = vec![0xc0, 0x0c, 0, 1, 0, 1, 0, 0, 0, 10, 0, 4];
            record.extend_from_slice(&[192, 0, 2, 1]);
            records.push(record);
        }
        let code = if matching.is_empty() && !state.upstream { 3 } else { 0 };
        let mut message = vec![query[0], query[1], 0x81, 0x80 | code, 0, 1];
        message.extend_from_slice(&u16::try_from(records.len()).unwrap().to_be_bytes());
        message.extend_from_slice(&[0, 0, 0, 0]);
        message.extend_from_slice(question);
        message.extend(records.concat());
        let mut framed = u16::try_from(message.len()).unwrap().to_be_bytes().to_vec();
        framed.extend(message);
        framed
    }
}

/// A home network on `interface` as moi's own DHCP question (`cestmoi::dhcp`) reads it: the card's
/// IPv4 network (`192.168.7.10/24`) and hardware address, and the DHCP servers that offer an address
/// to a discover on it (none: nobody answers).
pub fn network(fixture: &FixtureHost, interface: &str, cidr: &str, servers: &[std::net::Ipv4Addr]) {
    use cestmoi::host::Host;
    let (address, bits) = cidr.split_once('/').unwrap();
    let address: std::net::Ipv4Addr = address.parse().unwrap();
    let bits: u32 = bits.parse().unwrap();
    let broadcast = std::net::Ipv4Addr::from(u32::from(address) | (u32::MAX >> bits));
    fixture.add_command(
        &format!("ip -4 -o addr show dev {interface}"),
        0,
        &format!("2: {interface}    inet {cidr} brd {broadcast} scope global {interface}\n"),
    );
    let sys = std::path::PathBuf::from(format!("/sys/class/net/{interface}"));
    fixture.create_dir_all(&sys, 0o755).unwrap();
    fixture.write(&sys.join("address"), b"02:00:00:00:00:0a\n", 0o644).unwrap();
    let servers = servers.to_vec();
    fixture.set_udp_at(
        &format!("{broadcast}:67"),
        Arc::new(move |discover: &[u8]| {
            servers
                .iter()
                .map(|server| {
                    let mut offer = discover[..240].to_vec();
                    offer[0] = 2;
                    offer.extend_from_slice(&[53, 1, 2, 54, 4]);
                    offer.extend_from_slice(&server.octets());
                    offer.push(255);
                    (server.to_string(), offer)
                })
                .collect()
        }),
    );
}
