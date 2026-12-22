//! The relay to the devbox VM's agent: a socket in the folder the hub shares with the server, and
//! systemd's own `systemd-socket-proxyd` behind it, which passes every connection on to the agent's
//! port in the VM (ARCHITECTURE.md § Beszel (The devbox in the dashboard)).
//!
//! One way, from the hub to the VM, and on this machine only: no port is opened and no firewall rule
//! made. It goes past devbox's gateway, so the hub asking every minute is not activity and keeps no VM
//! awake; a VM that sleeps does not answer, and nothing here wakes it.

use std::path::Path;

use super::agent::{active, systemctl};
use crate::host::Host;
use crate::talk::{Change, Place, changed};

pub const SOCKET_UNIT: &str = "moi-metrics-relay.socket";
pub const SERVICE: &str = "moi-metrics-relay.service";
const SOCKET_FILE: &str = "/etc/systemd/system/moi-metrics-relay.socket";
const SERVICE_FILE: &str = "/etc/systemd/system/moi-metrics-relay.service";
/// The socket the hub reaches the devbox's agent at, in the shared folder.
pub const SOCKET: &str = "moi-devbox.sock";
/// Where every system with systemd has the program: it comes in the package `systemd` itself
/// (looked up on Debian, Ubuntu, Fedora, Rocky Linux, Arch and openSUSE).
pub const PROXY: &str = "/usr/lib/systemd/systemd-socket-proxyd";

/// The socket's unit: systemd listens, and starts the service at the first connection.
pub fn socket_unit(socket: &Path) -> String {
    format!(
        "# Written by moi; it goes with the devbox (`moi devbox down`) or with Beszel (`moi init`).\n\
         [Unit]\n\
         Description=Where Beszel's hub reaches the devbox's agent (moi)\n\
         \n\
         [Socket]\n\
         ListenStream={}\n\
         SocketMode=0666\n\
         \n\
         [Install]\n\
         WantedBy=sockets.target\n",
        socket.display()
    )
}

/// The service's unit: the proxy to the agent's port in the VM, as nobody, and gone again when
/// nothing went through it for a while.
pub fn service_unit(address: &str) -> String {
    format!(
        "# Written by moi; it goes with the devbox (`moi devbox down`) or with Beszel (`moi init`).\n\
         [Unit]\n\
         Description=Relay from Beszel's hub to the devbox's agent (moi)\n\
         Requires={SOCKET_UNIT}\n\
         After={SOCKET_UNIT}\n\
         \n\
         [Service]\n\
         ExecStart={PROXY} --exit-idle-time=10min {address}:{port}\n\
         DynamicUser=yes\n\
         NoNewPrivileges=yes\n\
         ProtectSystem=strict\n\
         ProtectHome=yes\n\
         PrivateTmp=yes\n",
        port = devbox_core::metrics::PORT
    )
}

/// Whether the relay's units are on this machine.
pub fn there(host: &dyn Host) -> bool {
    host.exists(Path::new(SOCKET_FILE)) || host.exists(Path::new(SERVICE_FILE))
}

pub fn listening(host: &dyn Host) -> bool {
    active(host, SOCKET_UNIT)
}

/// The relay in place: `socket` listens, and what comes in goes to `address`, the VM's. What it changes
/// is recorded (`crate::talk`) as it happens; the lines it returns are what is left to say (none today).
///
/// # Errors
/// What stands in the way, in words for the user.
pub fn up(host: &dyn Host, socket: &Path, address: &str) -> Result<Vec<String>, String> {
    if address.parse::<std::net::Ipv4Addr>().is_err() {
        return Err(format!("devbox's configuration gives no address of the devbox ({address:?}): `moi devbox up`"));
    }
    if !host.exists(Path::new(PROXY)) {
        return Err(format!("{PROXY} is not on this system: the relay to the devbox's agent cannot run"));
    }
    let there_before = there(host);
    let wanted = [(SOCKET_FILE, socket_unit(socket)), (SERVICE_FILE, service_unit(address))];
    let mut rewritten = false;
    for (file, text) in &wanted {
        if host.read_to_string(Path::new(file)).ok().as_deref() != Some(text.as_str()) {
            host.write(Path::new(file), text.as_bytes(), 0o644).map_err(|e| format!("cannot write {file}: {e}"))?;
            rewritten = true;
        }
    }
    let undo = "none needed: moi removes it when the devbox goes; `moi init beszel --no-beszel` removes it too";
    if rewritten {
        systemctl(host, &["daemon-reload"])?;
        systemctl(host, &["enable", SOCKET_UNIT])?;
        // the service too: one that runs holds the address it was started with
        let _ = systemctl(host, &["stop", SERVICE]);
        systemctl(host, &["restart", SOCKET_UNIT])?;
        let was = there_before.then_some("listening, with another address or socket");
        let mut change = Change::new(
            Place::Server,
            format!("the relay {SOCKET_UNIT} ({SOCKET_FILE}, {SERVICE_FILE})"),
            "there is a devbox, and Beszel's hub reaches the agent in it only through this relay",
        )
        .after(format!(
            "listening at {} and passing the hub's questions on to the devbox's agent at {address}; no port is opened",
            socket.display()
        ))
        .undo(undo);
        if let Some(was) = was {
            change = change.before(was);
        }
        changed(host, change);
    } else if !listening(host) {
        systemctl(host, &["enable", SOCKET_UNIT])?;
        systemctl(host, &["restart", SOCKET_UNIT])?;
        changed(
            host,
            Change::new(Place::Server, format!("the relay {SOCKET_UNIT}"), "it should listen for the hub, and did not")
                .before("stopped")
                .after("listening")
                .undo(undo),
        );
    }
    Ok(Vec::new())
}

/// The relay gone: both units and the socket.
///
/// # Errors
/// A step that failed.
pub fn down(host: &dyn Host) -> Result<(), String> {
    if !there(host) {
        return Ok(());
    }
    let socket = host
        .read_to_string(Path::new(SOCKET_FILE))
        .ok()
        .and_then(|text| text.lines().find_map(|line| line.strip_prefix("ListenStream=").map(str::to_string)));
    let _ = systemctl(host, &["disable", "--now", SOCKET_UNIT]);
    let _ = systemctl(host, &["stop", SERVICE]);
    for file in [SOCKET_FILE, SERVICE_FILE] {
        match host.remove_file(Path::new(file)) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("cannot remove {file}: {e}")),
            _ => {}
        }
    }
    systemctl(host, &["daemon-reload"])?;
    // a unit that failed once stays among the failed ones, file gone or not
    let _ = systemctl(host, &["reset-failed", SOCKET_UNIT, SERVICE]);
    if let Some(socket) = socket {
        let _ = host.remove_file(Path::new(&socket));
    }
    Ok(())
}
