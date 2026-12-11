//! The tunnel's connector on this machine: Cloudflare's `cloudflared`, pinned, as `moi-tunnel.service`
//! (ARCHITECTURE.md § Cloudflare (The program, The service)). A host service, not a container, so the
//! way in does not depend on Docker; and not `cloudflared.service`, so another connector on the
//! machine, as a service or a container, keeps running beside it and is never touched.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::Value;

use crate::config::Secret;
use crate::host::{Cmd, Host};
use crate::net::Client;
use crate::pinned::Pinned;
use crate::talk::{Change, Place};

/// Cloudflare's release binary, as published on GitHub with its checksums (release notes of the tag).
pub const PROGRAM: Pinned = Pinned {
    name: "cloudflared",
    version: "2026.12.0",
    url: "https://github.com/cloudflare/cloudflared/releases/download/{version}/cloudflared-linux-{cpu}",
    builds: &[
        ("x86_64", "amd64", "55a73f40dfac9bee4a3bde83d8e8ff9364ba35816c4921adca949dc4fb9ba3ef"),
        ("aarch64", "arm64", "113022beb797eb4bb1fa4a32f451aac7ea013dbfad1a55ee22b59c424bf2d373"),
    ],
    member: None,
};
pub const SERVICE: &str = "moi-tunnel.service";
pub const UNIT: &str = "/etc/systemd/system/moi-tunnel.service";
/// The tunnel's secret: root's, mode 0600. systemd hands it to the service as a credential, so the
/// service's own user reads it and nobody else does, and it is on no command line.
pub const TOKEN_FILE: &str = "/etc/moi/tunnel-token";
/// How long a started connector has to reach Cloudflare.
const CONNECT: u64 = 60;

/// The unit: started at boot, always restarted, a user that exists only while it runs, and nothing
/// of the machine writable. `--no-autoupdate`: the version is moi's to choose.
pub fn unit(program: &Path, metrics: &str) -> String {
    format!(
        "# Written by moi (`moi ssh up`); it goes with the tunnel's last rule (`moi ssh down`).\n\
         [Unit]\n\
         Description=Cloudflare Tunnel connector of this server (moi)\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         \n\
         [Service]\n\
         ExecStart={} tunnel --no-autoupdate --metrics {metrics} run --token-file %d/token\n\
         LoadCredential=token:{TOKEN_FILE}\n\
         DynamicUser=yes\n\
         Restart=always\n\
         RestartSec=5\n\
         NoNewPrivileges=yes\n\
         ProtectSystem=strict\n\
         ProtectHome=yes\n\
         PrivateTmp=yes\n\
         PrivateDevices=yes\n\
         ProtectKernelTunables=yes\n\
         ProtectKernelModules=yes\n\
         ProtectControlGroups=yes\n\
         RestrictAddressFamilies=AF_INET AF_INET6 AF_UNIX AF_NETLINK\n\
         RestrictNamespaces=yes\n\
         LockPersonality=yes\n\
         CapabilityBoundingSet=\n\
         SystemCallArchitectures=native\n\
         \n\
         [Install]\n\
         WantedBy=multi-user.target\n",
        program.display()
    )
}

fn systemctl(host: &dyn Host, args: &[&str]) -> Result<(), String> {
    let line = format!("systemctl {}", args.join(" "));
    match host.run(&Cmd::new("systemctl").args(args.iter().copied()).timeout(Duration::from_secs(120))) {
        Ok(out) if out.status == 0 => Ok(()),
        Ok(out) => Err(format!("`{line}` failed: {}", out.stderr_str().trim())),
        Err(e) => Err(format!("`{line}` could not run: {e}")),
    }
}

pub fn running(host: &dyn Host) -> bool {
    host.run(&Cmd::new("systemctl").args(["is-active", "--quiet", SERVICE])).is_ok_and(|o| o.status == 0)
}

/// cloudflared's own word on whether the tunnel is connected: the number of edge connections.
pub fn ready(host: &Arc<dyn Host>, metrics: &str) -> Result<u64, String> {
    let response = Client::new(Arc::clone(host))
        .with_timeout(Duration::from_secs(5))
        .send("GET", &format!("http://{metrics}/ready"), &[], None)
        .map_err(|e| e.to_string())?;
    let answer: Value = serde_json::from_slice(&response.body).unwrap_or(Value::Null);
    match answer["readyConnections"].as_u64() {
        Some(n) => Ok(n),
        None => Err(format!("HTTP {} without a connection count", response.status)),
    }
}

/// Wait for the connector's first edge connection: how many it has, or why it has none.
fn connected(host: &Arc<dyn Host>, metrics: &str) -> Result<u64, String> {
    let mut waited = 0;
    loop {
        match ready(host, metrics) {
            Ok(n) if n > 0 => return Ok(n),
            last if waited >= CONNECT => {
                return Err(last.map_or_else(|e| e, |_| "no edge connections".to_string()));
            }
            _ => {}
        }
        host.sleep(Duration::from_secs(2));
        waited += 2;
    }
}

/// What [`up`] would have to do, in words; empty when the connector is as it should be.
pub fn todo(host: &dyn Host, metrics: &str, token: Option<&Secret>) -> Vec<String> {
    let mut todo = Vec::new();
    if !PROGRAM.installed(host) {
        todo.push(format!(
            "download cloudflared {} from Cloudflare's releases into {} (checked against the checksum moi knows)",
            PROGRAM.version,
            PROGRAM.dir().display()
        ));
    }
    let token_there = host.read_to_string(Path::new(TOKEN_FILE)).ok();
    if token.is_none_or(|t| token_there.as_deref().map(str::trim) != Some(t.expose())) {
        todo.push(format!("the tunnel's secret in {TOKEN_FILE} (root only)"));
    }
    let wanted = unit(&PROGRAM.path(), metrics);
    match host.read_to_string(Path::new(UNIT)).ok() {
        Some(there) if there == wanted => {
            if !running(host) {
                todo.push(format!("start {SERVICE}"));
            }
        }
        Some(_) => todo.push(format!(
            "{SERVICE} on cloudflared {}: restarted, and back on what it runs now if that does not connect",
            PROGRAM.version
        )),
        None => todo.push(format!("{SERVICE}: a host service, started at boot, under a user of its own")),
    }
    todo
}

/// Record a change to the connector on this server (ARCHITECTURE.md § How moi talks).
fn changed(host: &dyn Host, what: String, why: &str, before: Option<String>, after: Option<String>) {
    let mut change = Change::new(Place::Server, what, why)
        .undo("`moi uninstall` removes the connector once nothing of moi's uses the tunnel");
    if let Some(before) = before {
        change = change.before(before);
    }
    if let Some(after) = after {
        change = change.after(after);
    }
    crate::talk::changed(host, change);
}

/// The connector in place and connected: the program, the secret, the unit. Each change is recorded
/// as it is made; what is returned is left to say (nothing, today). A unit that changes (a new
/// version of the program, another metrics address) is tried and, when it does not connect,
/// replaced by the one before, which is started again.
pub fn up(host: &Arc<dyn Host>, metrics: &str, token: &Secret) -> Result<Vec<String>, String> {
    let h = host.as_ref();
    let done = Vec::new();
    let why = "moi's names at Cloudflare reach this server through its tunnel, and this program connects it";
    if !PROGRAM.installed(h) {
        PROGRAM.install(host)?;
        changed(
            h,
            format!("program cloudflared {}", PROGRAM.version),
            why,
            None,
            Some(format!(
                "in {} (Cloudflare's release, checked against the checksum moi knows)",
                PROGRAM.dir().display()
            )),
        );
    }
    let token_file = Path::new(TOKEN_FILE);
    let new_token = h.read_to_string(token_file).ok().as_deref().map(str::trim) != Some(token.expose());
    if new_token {
        h.write(token_file, format!("{}\n", token.expose()).as_bytes(), 0o600)
            .and_then(|()| h.set_mode(token_file, 0o600))
            .map_err(|e| format!("cannot write {TOKEN_FILE}: {e}"))?;
        changed(
            h,
            format!("file {TOKEN_FILE}"),
            "the tunnel's secret, which the connector runs with",
            None,
            Some("the tunnel's secret (root only)".to_string()),
        );
    }
    let wanted = unit(&PROGRAM.path(), metrics);
    let before = h.read_to_string(Path::new(UNIT)).ok();
    let write =
        |text: &str| h.write(Path::new(UNIT), text.as_bytes(), 0o644).map_err(|e| format!("cannot write {UNIT}: {e}"));
    if before.as_deref() != Some(wanted.as_str()) {
        write(&wanted)?;
        systemctl(h, &["daemon-reload"])?;
        systemctl(h, &["enable", SERVICE])?;
        systemctl(h, &["restart", SERVICE])?;
        match (connected(host, metrics), before) {
            (Ok(n), was) => changed(
                h,
                format!("service {SERVICE} ({UNIT})"),
                why,
                was.map(|_| "another version or setting".to_string()),
                Some(format!(
                    "cloudflared {} enabled at boot and running, {n} connections to Cloudflare",
                    PROGRAM.version
                )),
            ),
            // the one that worked, again
            (Err(why), Some(old)) => {
                write(&old)?;
                systemctl(h, &["daemon-reload"])?;
                systemctl(h, &["restart", SERVICE])?;
                return Err(format!(
                    "{SERVICE} did not connect to Cloudflare within {CONNECT} s as it was to be ({why}): it runs as before again. journalctl -u {SERVICE}"
                ));
            }
            (Err(why), None) => return Err(no_connection(&why)),
        }
    } else if !running(h) || new_token {
        systemctl(h, &["enable", SERVICE])?;
        systemctl(h, &["restart", SERVICE])?;
        let n = connected(host, metrics).map_err(|why| no_connection(&why))?;
        changed(
            h,
            format!("service {SERVICE}"),
            if new_token { "the tunnel's secret changed" } else { "it was not running" },
            Some("stopped, or on the secret before".to_string()),
            Some(format!("running, {n} connections to Cloudflare")),
        );
    }
    // a version that is no longer run has nothing to go back to
    for old in PROGRAM.others(h) {
        PROGRAM.remove(h, &old);
        changed(
            h,
            format!("directory {}", old.display()),
            "a version of cloudflared that is no longer run",
            Some("an older cloudflared".to_string()),
            None,
        );
    }
    Ok(done)
}

fn no_connection(why: &str) -> String {
    format!(
        "{SERVICE} has no connection to Cloudflare after {CONNECT} s ({why}): journalctl -u {SERVICE}. Nothing leads to it yet; `moi ssh up` again goes on from here, `moi ssh down` removes it"
    )
}

/// What [`down`] removes, for a dry run.
pub fn there(host: &dyn Host) -> bool {
    host.exists(Path::new(UNIT)) || host.exists(Path::new(TOKEN_FILE)) || host.exists(&PROGRAM.dir())
}

/// The connector gone: the service, its unit, the secret, every version of the program.
pub fn down(host: &dyn Host) -> Result<(), String> {
    let why = "nothing of moi's goes through this server's tunnel any more";
    if host.exists(Path::new(UNIT)) {
        systemctl(host, &["disable", "--now", SERVICE])?;
        host.remove_file(Path::new(UNIT)).map_err(|e| format!("cannot remove {UNIT}: {e}"))?;
        systemctl(host, &["daemon-reload"])?;
        crate::talk::changed(
            host,
            Change::new(Place::Server, format!("service {SERVICE} ({UNIT})"), why).before("running, enabled at boot"),
        );
    }
    match host.remove_file(Path::new(TOKEN_FILE)) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(format!("cannot remove {TOKEN_FILE}: {e}")),
        _ => {}
    }
    for dir in PROGRAM.others(host).into_iter().chain([PROGRAM.dir()]) {
        if host.exists(&dir) {
            PROGRAM.remove(host, &dir);
            crate::talk::changed(
                host,
                Change::new(Place::Server, format!("directory {}", dir.display()), why)
                    .before("the program cloudflared"),
            );
        }
    }
    // the directory was moi's too if nothing else is in it
    if host.read_dir(Path::new(crate::pinned::DIR)).is_ok_and(|names| names.is_empty()) {
        let _ = host.remove_dir(Path::new(crate::pinned::DIR));
    }
    Ok(())
}
