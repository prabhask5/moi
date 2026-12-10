//! Whether another DHCP server answers on a network, asked by moi itself before AdGuard Home hands
//! out addresses (ARCHITECTURE.md § The house). AdGuard Home's own question is not enough: v1.0.2
//! sends its discover from 0.0.0.0 to the network's broadcast address, which Linux drops as a
//! martian, so a DHCP server on Linux (most routers) never hears it (measured with dnsmasq).

use std::net::Ipv4Addr;
use std::time::Duration;

use crate::host::{Cmd, Host};

/// How long offers are waited for. dnsmasq pings an address before it offers it and answers about
/// three seconds late (measured with dnsmasq 2.90).
pub const WAIT: Duration = Duration::from_secs(5);

/// The DHCP servers that offered an address on `interface`; empty when none answered within [`WAIT`].
///
/// # Errors
/// What makes the question impossible, in words: the card has no IPv4 address or no hardware address,
/// or the discover could not be sent (port 68 held by another program without sharing it).
pub fn servers(host: &dyn Host, interface: &str) -> Result<Vec<Ipv4Addr>, String> {
    let broadcast = broadcast(host, interface)?;
    let mac = mac(host, interface)?;
    let xid: [u8; 4] = host
        .random_bytes(4)
        .ok()
        .and_then(|b| b.try_into().ok())
        .ok_or_else(|| "no random number for the question".to_string())?;
    let answers = host
        .dhcp_discover(broadcast, &discover(xid, mac), WAIT)
        .map_err(|e| format!("the question could not be sent on {interface}: {e}"))?;
    let mut found: Vec<Ipv4Addr> = answers.iter().filter_map(|(from, packet)| offer(packet, xid, from)).collect();
    found.sort_unstable();
    found.dedup();
    Ok(found)
}

/// The broadcast address of the card's first IPv4 network (`ip -4 -o addr show dev …`: `brd`).
fn broadcast(host: &dyn Host, interface: &str) -> Result<Ipv4Addr, String> {
    let out = host
        .run(&Cmd::new("ip").args(["-4", "-o", "addr", "show", "dev", interface]).timeout(Duration::from_secs(10)))
        .map_err(|e| format!("the addresses of {interface} could not be read: {e}"))?;
    let text = out.stdout_str();
    let mut words = text.split_whitespace();
    words
        .find(|w| *w == "brd")
        .and_then(|_| words.next())
        .and_then(|b| b.parse().ok())
        .ok_or_else(|| format!("{interface} has no IPv4 network"))
}

fn mac(host: &dyn Host, interface: &str) -> Result<[u8; 6], String> {
    let path = std::path::PathBuf::from(format!("/sys/class/net/{interface}/address"));
    let text = host.read_to_string(&path).map_err(|e| format!("the hardware address of {interface}: {e}"))?;
    let bytes: Vec<u8> = text.trim().split(':').filter_map(|b| u8::from_str_radix(b, 16).ok()).collect();
    bytes.try_into().map_err(|_| format!("{interface} has no hardware address"))
}

const COOKIE: [u8; 4] = [99, 130, 83, 99];

/// A DHCPDISCOVER with the broadcast flag (answers come to the broadcast address, port 68).
pub fn discover(xid: [u8; 4], mac: [u8; 6]) -> Vec<u8> {
    let mut packet = vec![0_u8; 236];
    packet[..4].copy_from_slice(&[1, 1, 6, 0]);
    packet[4..8].copy_from_slice(&xid);
    packet[10] = 0x80;
    packet[28..34].copy_from_slice(&mac);
    packet.extend_from_slice(&COOKIE);
    packet.extend_from_slice(&[53, 1, 1, 55, 3, 1, 3, 6, 255]);
    packet.resize(300, 0);
    packet
}

/// The server of an offer to the discover `xid`: its identifier (option 54), else the sender.
pub fn offer(packet: &[u8], xid: [u8; 4], from: &str) -> Option<Ipv4Addr> {
    if packet.len() < 240 || packet[0] != 2 || packet[4..8] != xid || packet[236..240] != COOKIE {
        return None;
    }
    let (mut kind, mut server) = (None, None);
    let mut at = 240;
    while at < packet.len() {
        match packet[at] {
            0 => at += 1,
            255 => break,
            code => {
                let len = usize::from(*packet.get(at + 1)?);
                let value = packet.get(at + 2..at + 2 + len)?;
                match code {
                    53 => kind = value.first().copied(),
                    54 => server = <[u8; 4]>::try_from(value).ok().map(Ipv4Addr::from),
                    _ => {}
                }
                at += 2 + len;
            }
        }
    }
    (kind == Some(2)).then(|| server.or_else(|| from.parse().ok())).flatten()
}
