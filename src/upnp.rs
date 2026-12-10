//! The router's port mappings through UPnP (ARCHITECTURE.md § The house (The router port)): find the
//! Internet Gateway Device on the LAN, read one mapping, make one, take one away.
//!
//! Nothing here decides whose a mapping is: [`Router::mapping`] says what the router holds, and the
//! caller (`devbox::router`) maps and unmaps only what its own record names.

use std::net::Ipv4Addr;
use std::sync::Arc;
use std::time::Duration;

use crate::host::Host;
use crate::net::{Client, Url};

/// Where routers listen for the question "who is a gateway here" (SSDP).
const SSDP: (&str, u16) = ("239.255.255.250", 1900);
/// How long answers to that question are waited for: the question asks for one within two seconds.
const SEARCH: Duration = Duration::from_secs(3);
const GATEWAY: &str = "urn:schemas-upnp-org:device:InternetGatewayDevice:1";
/// The services that hold port mappings, in the order they are looked for.
const SERVICES: [&str; 3] = [
    "urn:schemas-upnp-org:service:WANIPConnection:2",
    "urn:schemas-upnp-org:service:WANIPConnection:1",
    "urn:schemas-upnp-org:service:WANPPPConnection:1",
];

/// A router that offers UPnP, and where its port mappings are asked for.
#[derive(Debug, Clone)]
pub struct Router {
    host: Arc<dyn Host>,
    /// The router's address on the LAN.
    pub address: String,
    control: String,
    service: String,
}

/// One port mapping as the router holds it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mapping {
    pub client: String,
    pub port: u16,
    pub description: String,
    /// Seconds until the router drops it; 0 for one that stays.
    pub lease: u32,
}

/// An address of a home network: the only place a gateway's answer is taken from.
fn private(address: &str) -> bool {
    address.parse::<Ipv4Addr>().is_ok_and(|ip| ip.is_private() || ip.is_link_local())
}

/// The text between `<tag>` and `</tag>`, whatever namespace prefix the tag carries.
fn element<'a>(xml: &'a str, tag: &str) -> Option<&'a str> {
    let mut rest = xml;
    loop {
        let open = rest.find('<')?;
        let after = &rest[open + 1..];
        let end = after.find('>')?;
        let name = after[..end].split_whitespace().next().unwrap_or_default();
        let local = name.rsplit(':').next().unwrap_or_default();
        let body = &after[end + 1..];
        if local == tag && !name.starts_with('/') {
            let close = body.find(&format!("</{name}>"))?;
            return Some(body[..close].trim());
        }
        rest = body;
    }
}

fn header<'a>(answer: &'a str, name: &str) -> Option<&'a str> {
    answer.lines().find_map(|line| {
        let (key, value) = line.split_once(':')?;
        key.trim().eq_ignore_ascii_case(name).then(|| value.trim())
    })
}

fn unescape(text: &str) -> String {
    text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'").replace("&amp;", "&")
}

fn escape(text: &str) -> String {
    text.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

/// The router on this LAN that offers UPnP's port mappings: the default gateway when it answers,
/// else the first that does. `None` when none answers; that is no error, most networks have none.
pub fn find(host: &Arc<dyn Host>, gateway: Option<&str>) -> Option<Router> {
    let question = format!(
        "M-SEARCH * HTTP/1.1\r\nHOST: {}:{}\r\nMAN: \"ssdp:discover\"\r\nMX: 2\r\nST: {GATEWAY}\r\n\r\n",
        SSDP.0, SSDP.1
    );
    let mut answers = host.udp_ask(SSDP.0, SSDP.1, question.as_bytes(), SEARCH).unwrap_or_default();
    // a gateway that does not hear the multicast question is asked itself
    if answers.is_empty()
        && let Some(gateway) = gateway
    {
        answers = host.udp_ask(gateway, SSDP.1, question.as_bytes(), SEARCH).unwrap_or_default();
    }
    answers.sort_by_key(|(from, _)| Some(from.as_str()) != gateway);
    answers.into_iter().find_map(|(from, answer)| {
        let answer = String::from_utf8_lossy(&answer).into_owned();
        let location = header(&answer, "location")?;
        described(host, &from, location)
    })
}

/// Read a gateway's description and find the service that holds the mappings. An answer that sends
/// moi to another machine than the one it came from, or from outside the house, is not followed.
fn described(host: &Arc<dyn Host>, from: &str, location: &str) -> Option<Router> {
    let url = Url::parse(location).ok()?;
    if !private(from) || url.host != from || location.starts_with("https:") {
        return None;
    }
    let http = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(5));
    let response = http.send("GET", location, &[], None).ok().filter(crate::net::Response::is_success)?;
    let text = response.text();
    let origin = format!("http://{}", url.authority());
    SERVICES.iter().find_map(|service| {
        let at = text.find(&format!(">{service}<"))?;
        let control = element(&text[at..], "controlURL")?;
        let control = match control {
            path if path.starts_with('/') => format!("{origin}{path}"),
            // an address in full must be the same machine's
            full if Url::parse(full).is_ok_and(|u| u.host == from) && full.starts_with("http:") => full.to_string(),
            full if full.contains("://") => return None,
            relative => format!("{origin}/{relative}"),
        };
        Some(Router { host: Arc::clone(host), address: from.to_string(), control, service: (*service).to_string() })
    })
}

impl Router {
    /// One call of the service: the answer's body, or the router's error code and words.
    fn call(&self, action: &str, arguments: &[(&str, String)]) -> Result<String, (u32, String)> {
        let mut inner = String::new();
        for (name, value) in arguments {
            inner.push_str(&format!("<{name}>{}</{name}>", escape(value)));
        }
        let body = format!(
            "<?xml version=\"1.0\"?>\r\n<s:Envelope xmlns:s=\"http://schemas.xmlsoap.org/soap/envelope/\" s:encodingStyle=\"http://schemas.xmlsoap.org/soap/encoding/\"><s:Body><u:{action} xmlns:u=\"{}\">{inner}</u:{action}></s:Body></s:Envelope>\r\n",
            self.service
        );
        let headers = [
            ("Content-Type".to_string(), "text/xml; charset=\"utf-8\"".to_string()),
            ("SOAPAction".to_string(), format!("\"{}#{action}\"", self.service)),
        ];
        let http = Client::new(Arc::clone(&self.host)).with_timeout(Duration::from_secs(10));
        let response = http
            .send("POST", &self.control, &headers, Some(body.as_bytes()))
            .map_err(|e| (0, format!("the router ({}) does not answer: {e}", self.address)))?;
        let text = response.text();
        if response.is_success() {
            return Ok(text);
        }
        let code = element(&text, "errorCode").and_then(|code| code.parse().ok()).unwrap_or(0);
        let said = element(&text, "errorDescription").map_or_else(|| format!("HTTP {}", response.status), unescape);
        Err((code, said))
    }

    /// The address the router has on the internet, as it says itself.
    ///
    /// # Errors
    /// The router did not answer or does not say.
    pub fn external_address(&self) -> Result<String, String> {
        let text = self.call("GetExternalIPAddress", &[]).map_err(|(_, said)| said)?;
        element(&text, "NewExternalIPAddress")
            .filter(|address| !address.is_empty())
            .map(str::to_string)
            .ok_or_else(|| format!("the router ({}) did not say its public address", self.address))
    }

    /// What the router does with a TCP port that comes in from the internet; `None`: nothing.
    ///
    /// # Errors
    /// The router did not answer, or refused the question.
    pub fn mapping(&self, external: u16) -> Result<Option<Mapping>, String> {
        let arguments = [
            ("NewRemoteHost", String::new()),
            ("NewExternalPort", external.to_string()),
            ("NewProtocol", "TCP".to_string()),
        ];
        match self.call("GetSpecificPortMappingEntry", &arguments) {
            Ok(text) => Ok(Some(Mapping {
                client: element(&text, "NewInternalClient").unwrap_or_default().to_string(),
                port: element(&text, "NewInternalPort").and_then(|p| p.parse().ok()).unwrap_or(0),
                description: element(&text, "NewPortMappingDescription").map(unescape).unwrap_or_default(),
                lease: element(&text, "NewLeaseDuration").and_then(|l| l.parse().ok()).unwrap_or(0),
            })),
            // 714: no such entry; some routers say 713 or 402 for a port nobody mapped
            Err((713 | 714, _)) => Ok(None),
            Err((402, said)) if said.to_lowercase().contains("invalid arg") => Ok(None),
            Err((_, said)) => {
                Err(format!("the router ({}) did not say what it does with port {external}: {said}", self.address))
            }
        }
    }

    /// Have the router send a TCP port on to `client:port` for `lease` seconds. A router that keeps
    /// only mappings without an end (error 725) gets one of those. Returns the lease it took.
    ///
    /// # Errors
    /// The router refused, in its own words: a port in use by another machine is one of them (718).
    pub fn map(&self, external: u16, client: &str, port: u16, description: &str, lease: u32) -> Result<u32, String> {
        let arguments = |lease: u32| {
            [
                ("NewRemoteHost", String::new()),
                ("NewExternalPort", external.to_string()),
                ("NewProtocol", "TCP".to_string()),
                ("NewInternalPort", port.to_string()),
                ("NewInternalClient", client.to_string()),
                ("NewEnabled", "1".to_string()),
                ("NewPortMappingDescription", description.to_string()),
                ("NewLeaseDuration", lease.to_string()),
            ]
        };
        let refused = |said: String| format!("the router ({}) did not open port {external}: {said}", self.address);
        match self.call("AddPortMapping", &arguments(lease)) {
            Ok(_) => Ok(lease),
            Err((725, _)) if lease != 0 => {
                self.call("AddPortMapping", &arguments(0)).map(|_| 0).map_err(|(_, s)| refused(s))
            }
            Err((_, said)) => Err(refused(said)),
        }
    }

    /// Take a mapping away. One that is not there is no error.
    ///
    /// # Errors
    /// The router did not answer, or refused.
    pub fn unmap(&self, external: u16) -> Result<(), String> {
        let arguments = [
            ("NewRemoteHost", String::new()),
            ("NewExternalPort", external.to_string()),
            ("NewProtocol", "TCP".to_string()),
        ];
        match self.call("DeletePortMapping", &arguments) {
            Ok(_) | Err((714, _)) => Ok(()),
            Err((_, said)) => Err(format!("the router ({}) did not close port {external}: {said}", self.address)),
        }
    }
}
