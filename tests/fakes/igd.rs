//! A fake router that offers UPnP (an Internet Gateway Device) for `FixtureHost`: it answers the
//! question on the LAN's multicast address, describes itself, and keeps port mappings as real ones
//! do: a mapping of another machine's is never replaced (718), an unknown port is 714.
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use cestmoi::host::{FixtureHost, HttpHandler, UdpHandler};

pub const ROUTER: &str = "192.168.1.1";
pub const SERVER: &str = "192.168.1.10";
/// What `ip route` prints on the server behind this router.
pub const ROUTES: &str = "default via 192.168.1.1 dev eth0 proto dhcp src 192.168.1.10 metric 100\n192.168.1.0/24 dev eth0 proto kernel scope link src 192.168.1.10 metric 100\n";
const SERVICE: &str = "urn:schemas-upnp-org:service:WANIPConnection:1";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapped {
    pub client: String,
    pub port: u16,
    pub description: String,
    pub lease: u32,
}

#[derive(Debug, Default)]
pub struct State {
    /// External TCP port → where it goes.
    pub mappings: BTreeMap<u16, Mapped>,
    /// Keeps only mappings without an end: a lease is refused with 725.
    pub permanent_only: bool,
    /// Gives no description back, as some routers do.
    pub forgets_descriptions: bool,
    /// Every action asked of it, in order: `AddPortMapping 22 192.168.1.10:2222 86400`.
    pub calls: Vec<String>,
}

#[derive(Debug, Clone, Default)]
pub struct FakeIgd(Arc<Mutex<State>>);

fn respond(status: u16, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status} X\r\nContent-Type: text/xml\r\nContent-Length: {}\r\n\r\n{body}", body.len())
        .into_bytes()
}

fn fault(code: u16, said: &str) -> Vec<u8> {
    respond(
        500,
        &format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><s:Fault><detail><UPnPError xmlns=\"urn:schemas-upnp-org:control-1-0\"><errorCode>{code}</errorCode><errorDescription>{said}</errorDescription></UPnPError></detail></s:Fault></s:Body></s:Envelope>"
        ),
    )
}

fn done(action: &str, inner: &str) -> Vec<u8> {
    respond(
        200,
        &format!(
            "<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\"><s:Body><u:{action}Response xmlns:u=\"{SERVICE}\">{inner}</u:{action}Response></s:Body></s:Envelope>"
        ),
    )
}

fn field(body: &str, name: &str) -> String {
    let open = format!("<{name}>");
    body.split_once(&open)
        .and_then(|(_, rest)| rest.split_once(&format!("</{name}>")))
        .map(|(value, _)| value.to_string())
        .unwrap_or_default()
}

impl FakeIgd {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn state(&self) -> std::sync::MutexGuard<'_, State> {
        self.0.lock().unwrap()
    }

    /// Something else on the network has the router forward a port.
    pub fn map(&self, external: u16, client: &str, port: u16, description: &str) {
        let mapped = Mapped { client: client.to_string(), port, description: description.to_string(), lease: 0 };
        self.state().mappings.insert(external, mapped);
    }

    /// How often an action was asked.
    pub fn asked(&self, action: &str) -> usize {
        self.state().calls.iter().filter(|call| call.split(' ').next() == Some(action)).count()
    }

    /// Be the router of this fixture's network, and give the fixture its place on it.
    pub fn serve(&self, fixture: &FixtureHost) {
        fixture.add_command("ip route", 0, ROUTES);
        self.serve_as(fixture, ROUTER, &format!("http://{ROUTER}:5000/rootDesc.xml"));
    }

    /// Answer the search from `from`, pointing at `location` for the description.
    pub fn serve_as(&self, fixture: &FixtureHost, from: &str, location: &str) {
        let (from, location) = (from.to_string(), location.to_string());
        let found: UdpHandler = Arc::new(move |_question| {
            let answer = format!(
                "HTTP/1.1 200 OK\r\nCACHE-CONTROL: max-age=120\r\nST: urn:schemas-upnp-org:device:InternetGatewayDevice:1\r\nLOCATION: {location}\r\n\r\n"
            );
            vec![(from.clone(), answer.into_bytes())]
        });
        fixture.set_udp_at("239.255.255.250:1900", found);
        let fake = self.clone();
        let handler: HttpHandler = Arc::new(move |_authority, raw| fake.answer(raw));
        fixture.set_http_at(&format!("{ROUTER}:5000"), handler);
    }

    fn answer(&self, raw: &[u8]) -> Vec<u8> {
        let text = String::from_utf8_lossy(raw);
        let (head, body) = text.split_once("\r\n\r\n").unwrap_or((&text, ""));
        if head.starts_with("GET /rootDesc.xml") {
            return respond(
                200,
                &format!(
                    "<?xml version=\"1.0\"?><root xmlns=\"urn:schemas-upnp-org:device-1-0\"><device><deviceType>urn:schemas-upnp-org:device:InternetGatewayDevice:1</deviceType><deviceList><device><deviceList><device><serviceList><service><serviceType>{SERVICE}</serviceType><serviceId>urn:upnp-org:serviceId:WANIPConn1</serviceId><SCPDURL>/WANIPCn.xml</SCPDURL><controlURL>/ctl/IPConn</controlURL><eventSubURL>/evt/IPConn</eventSubURL></service></serviceList></device></deviceList></device></deviceList></device></root>"
                ),
            );
        }
        if !head.starts_with("POST /ctl/IPConn") {
            return respond(404, "");
        }
        let action = head
            .lines()
            .find_map(|line| line.split_once('#').filter(|_| line.to_lowercase().starts_with("soapaction")))
            .map(|(_, action)| action.trim_matches('"').to_string())
            .unwrap_or_default();
        let external: u16 = field(body, "NewExternalPort").parse().unwrap_or(0);
        let mut state = self.state();
        match action.as_str() {
            "GetExternalIPAddress" => {
                state.calls.push(action.clone());
                done(&action, "<NewExternalIPAddress>203.0.113.7</NewExternalIPAddress>")
            }
            "GetSpecificPortMappingEntry" => {
                state.calls.push(format!("{action} {external}"));
                let forgets = state.forgets_descriptions;
                match state.mappings.get(&external) {
                    None => fault(714, "NoSuchEntryInArray"),
                    Some(mapped) => done(
                        &action,
                        &format!(
                            "<NewInternalPort>{}</NewInternalPort><NewInternalClient>{}</NewInternalClient><NewEnabled>1</NewEnabled><NewPortMappingDescription>{}</NewPortMappingDescription><NewLeaseDuration>{}</NewLeaseDuration>",
                            mapped.port,
                            mapped.client,
                            if forgets { "" } else { mapped.description.as_str() },
                            mapped.lease
                        ),
                    ),
                }
            }
            "AddPortMapping" => {
                let client = field(body, "NewInternalClient");
                let port: u16 = field(body, "NewInternalPort").parse().unwrap_or(0);
                let lease: u32 = field(body, "NewLeaseDuration").parse().unwrap_or(0);
                state.calls.push(format!("{action} {external} {client}:{port} {lease}"));
                if state.permanent_only && lease != 0 {
                    return fault(725, "OnlyPermanentLeasesSupported");
                }
                if state.mappings.get(&external).is_some_and(|there| there.client != client) {
                    return fault(718, "ConflictInMappingEntry");
                }
                let description = field(body, "NewPortMappingDescription");
                state.mappings.insert(external, Mapped { client, port, description, lease });
                done(&action, "")
            }
            "DeletePortMapping" => {
                state.calls.push(format!("{action} {external}"));
                match state.mappings.remove(&external) {
                    Some(_) => done(&action, ""),
                    None => fault(714, "NoSuchEntryInArray"),
                }
            }
            _ => fault(401, "Invalid Action"),
        }
    }
}
