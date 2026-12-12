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

/// Whether this server's address on the LAN is set on the server itself: `Some(false)` where it is a
/// lease from a DHCP server (`ip` marks such an address `dynamic`), `None` where `ip` does not say.
/// A reservation on the router is a lease too, and ends with the router's DHCP server.
pub fn fixed(host: &dyn Host, lan: &Lan) -> Option<bool> {
    let out = host
        .run(&Cmd::new("ip").args(["-j", "-4", "addr", "show", "dev", &lan.interface]).timeout(Duration::from_secs(10)))
        .ok()
        .filter(|out| out.status == 0)?;
    let links: serde_json::Value = serde_json::from_str(&out.stdout_str()).ok()?;
    let address = lan.address.to_string();
    let info = links
        .as_array()?
        .iter()
        .flat_map(|link| link["addr_info"].as_array().into_iter().flatten())
        .find(|info| info["local"].as_str() == Some(address.as_str()))?;
    Some(info["dynamic"] != true)
}

/// How the network of this server is set: by netplan, NetworkManager or systemd-networkd, as their
/// files and programs are there. For the steps that set its address on it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Keeper {
    Netplan,
    NetworkManager,
    Networkd,
}

pub fn keeper(host: &dyn Host) -> Keeper {
    let netplan = host
        .read_dir(std::path::Path::new("/etc/netplan"))
        .is_ok_and(|names| names.iter().any(|n| n.ends_with(".yaml") || n.ends_with(".yml")));
    if netplan {
        Keeper::Netplan
    } else if host.exists(std::path::Path::new("/usr/bin/nmcli")) {
        Keeper::NetworkManager
    } else {
        Keeper::Networkd
    }
}

/// The steps that set this server's address on itself, so that it keeps it when the router hands out
/// no addresses any more.
pub fn fix_address_steps(host: &dyn Host, lan: &Lan) -> crate::talk::Steps {
    let bits = lan.network.map_or(24, |(_, bits)| bits);
    let gateway = lan.gateway.map_or_else(|| "<your router's address>".to_string(), |g| g.to_string());
    let (address, interface) = (lan.address, &lan.interface);
    let steps = crate::talk::Steps::new(
        format!("On this server: keep the address {address} for good"),
        format!("moi asks `ip` again: {address} is no longer a lease (no `dynamic` beside it)"),
        "moi says it is still a lease and does not go on: the router's DHCP server stays on, and nothing changes",
    )
    .why(format!(
        "{address} is a lease from the router's DHCP server. Once that is off, the lease is not renewed, and this server, which then answers every device at home, would lose its address. A reservation on the router does not help: with its DHCP server off, it hands out nothing, reserved or not."
    ));
    match keeper(host) {
        Keeper::Netplan => steps
            .step("Open the file in /etc/netplan/ that names this network card (`ls /etc/netplan`), as root.")
            .at(
                format!("Under {interface}:, put dhcp4: false and these lines in place of what is there for IPv4:"),
                format!(
                    "dhcp4: false\n       addresses: [{address}/{bits}]\n       routes:\n         - to: default\n           via: {gateway}\n       nameservers:\n         addresses: [{gateway}]"
                ),
            )
            .careful(
                "Run `sudo netplan try` and press Enter when it asks.",
                "if the connection to this server breaks, do not press anything: netplan puts the old settings back by itself after 120 seconds",
            ),
        Keeper::NetworkManager => steps.at(
            "Run on this server (one line):",
            format!(
                "sudo nmcli connection modify \"$(nmcli -g GENERAL.CONNECTION device show {interface})\" ipv4.method manual ipv4.addresses {address}/{bits} ipv4.gateway {gateway} ipv4.dns {gateway} && sudo nmcli connection up \"$(nmcli -g GENERAL.CONNECTION device show {interface})\""
            ),
        ),
        Keeper::Networkd => steps
            .step(format!("Open the file in /etc/systemd/network/ that names {interface} (`ls /etc/systemd/network`), as root."))
            .at(
                "In its [Network] part, put these lines in place of DHCP=yes:",
                format!("Address={address}/{bits}\n     Gateway={gateway}\n     DNS={gateway}"),
            )
            .step("Run `sudo networkctl reload`."),
    }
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
