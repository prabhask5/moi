//! The sockets this machine listens on, as `ss` gives them: one reader for every part that asks who
//! holds a port (the tunnel's metrics port, port 53 for AdGuard Home, the page of an app on the
//! host's network). Without `ss`, or without root, nobody is named (docs/sources.md).

use std::path::Path;

use crate::host::Host;

/// A socket that listens, or a UDP socket that is bound.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Socket {
    /// `tcp` or `udp`.
    pub protocol: String,
    /// The address it listens on, as `ss` prints it (`127.0.0.53%lo`, `0.0.0.0`, `*`, `[::]`).
    pub address: String,
    pub port: u16,
    /// The first program that holds it, where the kernel tells (it tells root).
    pub process: Option<String>,
    pub pid: Option<u32>,
}

/// Every socket that listens, TCP and UDP (`ss -tulpnH`).
pub fn listening(host: &dyn Host) -> Vec<Socket> {
    let table = crate::snapshot::run_tool(host, "ss", &["-tulpnH"]).unwrap_or_default();
    table
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (protocol, (address, port)) = (*fields.first()?, fields.get(4)?.rsplit_once(':')?);
            let users = line.split_once("users:((").map_or("", |(_, rest)| rest);
            Some(Socket {
                protocol: protocol.to_string(),
                address: address.to_string(),
                port: port.parse().ok()?,
                process: users.split('"').nth(1).map(str::to_string),
                pid: users
                    .split_once("pid=")
                    .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()),
            })
        })
        .collect()
}

/// The cgroup a process runs in, as `/proc/<pid>/cgroup` gives it.
fn cgroup(host: &dyn Host, pid: u32) -> Option<String> {
    host.read_to_string(Path::new(&format!("/proc/{pid}/cgroup"))).ok()
}

/// The systemd unit a process runs in: the last part of its cgroup that is a service or a scope.
pub fn unit_of(host: &dyn Host, pid: u32) -> Option<String> {
    cgroup(host, pid)?
        .lines()
        .filter_map(|line| line.rsplit_once(':'))
        .flat_map(|(_, path)| path.split('/'))
        .rfind(|part| part.ends_with(".service") || part.ends_with(".scope"))
        .map(str::to_string)
}

/// The TCP ports the processes of the container with this id listen on, in order: its cgroup names
/// the container (`docker-<id>.scope` with systemd's driver, `/docker/<id>` with cgroupfs). The way
/// to see where an app on the host's network really has its page, whatever its image says.
pub fn of_container(host: &dyn Host, sockets: &[Socket], id: &str) -> Vec<u16> {
    if id.is_empty() {
        return Vec::new();
    }
    let mut ports: Vec<u16> = sockets
        .iter()
        .filter(|s| s.protocol == "tcp")
        .filter(|s| s.pid.and_then(|pid| cgroup(host, pid)).is_some_and(|group| group.contains(id)))
        .map(|s| s.port)
        .collect();
    ports.sort_unstable();
    ports.dedup();
    ports
}
