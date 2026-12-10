//! This server on its home network: its address, the card, the router, the network's range
//! (ARCHITECTURE.md § The house). Read from the routing table, as the monitors read the address.

use std::net::Ipv4Addr;
use std::time::Duration;

use crate::host::{Cmd, Host};

/// Where this server stands on the LAN.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Lan {
    /// The address other machines in the house reach this server at.
    pub address: Ipv4Addr,
    /// The network card the default route leaves by.
    pub interface: String,
    /// The router.
    pub gateway: Option<Ipv4Addr>,
    /// The network and how many leading bits of it are fixed (`192.168.1.0`, 24).
    pub network: Option<(Ipv4Addr, u8)>,
}

impl Lan {
    /// The network as a firewall names it: `192.168.1.0/24`.
    pub fn cidr(&self) -> Option<String> {
        self.network.map(|(network, bits)| format!("{network}/{bits}"))
    }

    pub fn mask(&self) -> Option<Ipv4Addr> {
        let (_, bits) = self.network?;
        Some(Ipv4Addr::from(u32::MAX.checked_shl(32 - u32::from(bits)).unwrap_or(0)))
    }

    /// The addresses a DHCP server here would hand out: the upper part of the network, from .100 in
    /// a network of 254 addresses, never this server's or the router's. `None` where the network is
    /// too small to share or not known.
    pub fn dhcp_range(&self) -> Option<(Ipv4Addr, Ipv4Addr)> {
        let (network, bits) = self.network?;
        if !(16..=28).contains(&bits) {
            return None;
        }
        let base = u32::from(network);
        let size = 1_u32 << (32 - u32::from(bits));
        // the last 60 % of the network, at most 151 addresses, the broadcast address left out
        let first = base + (size * 2 / 5).max(2);
        let last = (base + size - 6).min(first + 150);
        let taken = |a: u32| a == u32::from(self.address) || self.gateway.is_some_and(|g| u32::from(g) == a);
        let (mut first, mut last) = (first, last);
        while first < last && taken(first) {
            first += 1;
        }
        while last > first && taken(last) {
            last -= 1;
        }
        let inside = (first..=last).any(taken);
        (first < last && !inside).then(|| (Ipv4Addr::from(first), Ipv4Addr::from(last)))
    }
}

/// Read where this server stands from `ip route`. `None` on a machine without a default route.
pub fn look(host: &dyn Host) -> Option<Lan> {
    let out = host.run(&Cmd::new("ip").args(["route"]).timeout(Duration::from_secs(10))).ok()?;
    let routes = out.stdout_str().into_owned();
    let field = |line: &str, key: &str| {
        let mut words = line.split_whitespace();
        words.find(|w| *w == key).and_then(|_| words.next()).map(str::to_string)
    };
    let default = routes.lines().find(|l| l.starts_with("default "))?;
    let interface = field(default, "dev")?;
    let gateway = field(default, "via").and_then(|g| g.parse().ok());
    let link = routes
        .lines()
        .filter(|l| !l.starts_with("default ") && field(l, "dev").as_deref() == Some(interface.as_str()))
        .find(|l| field(l, "src").is_some())?;
    let address = field(link, "src")?.parse().ok()?;
    let network = link.split_whitespace().next().and_then(|cidr| {
        let (network, bits) = cidr.split_once('/')?;
        Some((network.parse().ok()?, bits.parse().ok()?))
    });
    Some(Lan { address, interface, gateway, network })
}

/// Where the owner changes the router's settings, for a sentence that starts "On": its page at the
/// router's address, opened in a browser on a device at home. The sign-in is the router's own.
pub fn router_page(host: &dyn Host) -> String {
    match look(host).and_then(|lan| lan.gateway) {
        Some(gateway) => format!(
            "on your router's page: open http://{gateway} in a browser on a device at home and sign in (the login is often on a sticker on the router)"
        ),
        None => "on your router's page: open its address in a browser on a device at home (it is often on a sticker on the router, with the login)".to_string(),
    }
}

/// A phrase as the start of a sentence: its first letter in capitals.
pub fn capital(text: &str) -> String {
    let mut chars = text.chars();
    chars.next().map(|first| first.to_uppercase().collect::<String>() + chars.as_str()).unwrap_or_default()
}
