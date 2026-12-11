//! The tunnel's connector on this machine: Cloudflare's `cloudflared`, pinned, as `moi-tunnel.service`
//! (ARCHITECTURE.md § Cloudflare (The program, The service)). A host service, not a container, so the
//! way in does not depend on Docker; and not `cloudflared.service`, so another connector on the
//! machine, as a service or a container, keeps running beside it and is never touched.
//!
//! The port its metrics are on is moi's to choose and is read in one place, [`metrics`]; nothing points a
//! name at the tunnel before [`wait_connected`] says the connector is connected (ARCHITECTURE.md §
//! Cloudflare (The metrics port, Connected before anything points at it)).

use std::collections::BTreeMap;
use std::ops::RangeInclusive;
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
/// The ports the connector may report on: 20241, cloudflared's own default, while it is free, else
/// the next free one. Another cloudflared on the machine, installed the usual way, holds 20241.
pub const PORTS: RangeInclusive<u16> = 20241..=20260;
/// The metrics answer on this machine only.
const LOOPBACK: &str = "127.0.0.1";
/// How many of the connector's last journal lines a failure shows.
const JOURNAL_LINES: &str = "15";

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

// ------------------------------------------------------------------------------------ the metrics port

/// The address the connector reports on, read from the one place it is kept: the `--metrics` of its
/// unit, which is what the running connector was started with, so the two never disagree. Before
/// there is a unit, the first of [`PORTS`]. `moi check ssh`, `moi cloudflare status` and every wait
/// read it here.
pub fn metrics(host: &dyn Host) -> String {
    address(port(host).unwrap_or(*PORTS.start()))
}

fn address(port: u16) -> String {
    format!("{LOOPBACK}:{port}")
}

/// The port in the unit's `--metrics`.
fn port(host: &dyn Host) -> Option<u16> {
    let unit = host.read_to_string(Path::new(UNIT)).ok()?;
    let mut words = unit.split_whitespace();
    words.find(|word| *word == "--metrics")?;
    words.next()?.rsplit_once(':')?.1.parse().ok()
}

/// A program that listens on a port of this machine.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Holder {
    /// The program's name, as `ss` gives it (`cloudflared`).
    pub process: String,
    pub pid: Option<u32>,
    /// The systemd unit it runs in (`cloudflared.service`), from its cgroup.
    pub unit: Option<String>,
}

impl Holder {
    fn mine(&self) -> bool {
        self.unit.as_deref() == Some(SERVICE)
    }

    /// Who holds the connector's port, in words: "another cloudflared on this server holds the port
    /// moi's connector reports on: cloudflared.service".
    pub fn who(&self) -> String {
        let program = if self.process == "cloudflared" {
            "another cloudflared".to_string()
        } else {
            format!("another program ({})", self.process)
        };
        let which = match (&self.unit, self.pid) {
            (Some(unit), _) => unit.clone(),
            (None, Some(pid)) => format!("process {pid}"),
            (None, None) => self.process.clone(),
        };
        format!("{program} on this server holds the port moi's connector reports on: {which}")
    }
}

/// Who listens on each TCP port of this machine (`ss`, with the process; its unit from its cgroup).
/// Without `ss` nobody is named, and every port counts as free.
fn listeners(host: &dyn Host) -> BTreeMap<u16, Holder> {
    let table = crate::snapshot::run_tool(host, "ss", &["-ltnpH"]).unwrap_or_default();
    table
        .lines()
        .filter_map(|line| {
            let fields: Vec<&str> = line.split_whitespace().collect();
            let port = fields.get(3)?.rsplit_once(':')?.1.parse().ok()?;
            let users = line.split_once("users:((").map_or("", |(_, rest)| rest);
            let process = users.split('"').nth(1).unwrap_or("a program").to_string();
            let pid = users
                .split_once("pid=")
                .and_then(|(_, rest)| rest.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok());
            let unit = pid.and_then(|pid| unit_of(host, pid));
            Some((port, Holder { process, pid, unit }))
        })
        .collect()
}

/// The systemd unit a process runs in: the last part of its cgroup that is a service or a scope.
fn unit_of(host: &dyn Host, pid: u32) -> Option<String> {
    let cgroup = host.read_to_string(Path::new(&format!("/proc/{pid}/cgroup"))).ok()?;
    cgroup
        .lines()
        .filter_map(|line| line.rsplit_once(':'))
        .flat_map(|(_, path)| path.split('/'))
        .filter(|part| part.ends_with(".service") || part.ends_with(".scope"))
        .last()
        .map(str::to_string)
}

/// The port the connector is to report on, and the one it wanted first when another program holds it.
#[derive(Debug, Clone)]
struct Choice {
    port: u16,
    taken: Option<(u16, Holder)>,
}

/// The port it reports on now (or 20241) while that is free or its own, else the next free one of
/// [`PORTS`].
fn choose(host: &dyn Host) -> Result<Choice, String> {
    let held = listeners(host);
    let free = |port: u16| held.get(&port).is_none_or(Holder::mine);
    let first = port(host).unwrap_or(*PORTS.start());
    if free(first) {
        return Ok(Choice { port: first, taken: None });
    }
    let taken = held.get(&first).map(|holder| (first, holder.clone()));
    match PORTS.clone().find(|port| free(*port)) {
        Some(port) => Ok(Choice { port, taken }),
        None => Err(format!(
            "every port from {} to {} on this server is held by another program (`sudo ss -ltnp` shows which), so moi's tunnel connector has none left to report on whether it is connected. Stop one of them, then run this command again",
            PORTS.start(),
            PORTS.end()
        )),
    }
}

// ------------------------------------------------------------------------------------ connected or not

/// Why the connector is not connected, in words, as far as this machine shows it.
fn cause(host: &dyn Host, last: &Result<u64, String>) -> String {
    if let Some(holder) = listeners(host).get(&port(host).unwrap_or(*PORTS.start())).filter(|h| !h.mine()) {
        return holder.who();
    }
    if !running(host) {
        return format!("{SERVICE} is not running: it stopped, or it stops again right after it starts");
    }
    match last {
        Ok(_) => "it runs, but has no connection to Cloudflare: this server may not reach Cloudflare (outgoing port 7844), or the tunnel's secret is no longer the tunnel's".to_string(),
        Err(why) => format!("it does not answer on {}, where it says whether it is connected ({why})", metrics(host)),
    }
}

/// Wait up to a minute for the connector's first connection to Cloudflare's edge: how many it has, or
/// why it has none, in words. Shown on a terminal while it waits.
fn wait(host: &Arc<dyn Host>) -> Result<u64, String> {
    let task = crate::ui::current()
        .task("waiting for the tunnel to connect to Cloudflare…")
        .explain("no name is pointed at the tunnel before its connector is connected")
        .expect(Duration::from_secs(5));
    let h = host.as_ref();
    // what answers on a port another program holds is that program, not moi's connector
    if let Some(holder) = listeners(h).get(&port(h).unwrap_or(*PORTS.start())).filter(|h| !h.mine()) {
        task.end(false, "another program holds its port");
        return Err(holder.who());
    }
    let address = metrics(h);
    let mut waited = 0;
    let last = loop {
        match ready(host, &address) {
            Ok(n) if n > 0 => {
                task.end(true, "");
                return Ok(n);
            }
            last if waited >= CONNECT => break last,
            _ => {}
        }
        host.sleep(Duration::from_secs(2));
        waited += 2;
    };
    task.end(false, "not connected");
    Err(cause(h, &last))
}

/// Whether moi's connector is connected to Cloudflare, waiting up to a minute for it. Every step that
/// points a name at the tunnel (the catch-all record, `route add`, `ssh up`) calls it after the
/// connector is in place ([`connect`]) and before it changes any record, rule or Access application;
/// on an error it changes nothing at Cloudflare and returns the text as it is: plain words, why where
/// this machine shows it, and the connector's last lines in the journal.
pub fn wait_connected(host: &Arc<dyn Host>) -> Result<u64, String> {
    wait(host).map_err(|why| not_connected(host.as_ref(), &why))
}

fn not_connected(host: &dyn Host, why: &str) -> String {
    format!(
        "moi's tunnel connector ({SERVICE}) is not connected to Cloudflare after {CONNECT} seconds, so moi changed no DNS record, tunnel rule or sign-in at Cloudflare: your names lead where they did before.\nWhy: {why}.\n{}`systemctl status {SERVICE}` shows how it is now. Once it is put right, run the same command again: moi takes a free port for it by itself.",
        journal(host)
    )
}

/// The connector's last lines in the journal, under a line that says where they are from.
fn journal(host: &dyn Host) -> String {
    let command = format!("journalctl -u {SERVICE} -n {JOURNAL_LINES}");
    let lines = host
        .run(&Cmd::new("journalctl").args(["-u", SERVICE, "-n", JOURNAL_LINES]).timeout(Duration::from_secs(20)))
        .ok()
        .filter(|out| out.status == 0)
        .map(|out| out.stdout_str().trim_end().to_string())
        .filter(|text| !text.is_empty());
    match lines {
        Some(text) => {
            let indented: Vec<String> = text.lines().map(|line| format!("  {line}")).collect();
            format!("What {SERVICE} wrote last ({command}):\n{}\n", indented.join("\n"))
        }
        None => format!("{SERVICE} wrote nothing to the journal ({command}).\n"),
    }
}

/// How moi's connector stands, looked at once, without waiting.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Standing {
    /// moi has no connector on this server.
    Absent,
    /// Connected, with this many connections to Cloudflare.
    Connected(u64),
    /// Not connected, and why in words.
    NotConnected(String),
}

/// Whether moi's connector is there and connected: for `moi init`'s look and `moi doctor`.
pub fn standing(host: &Arc<dyn Host>) -> Standing {
    let h = host.as_ref();
    if !h.exists(Path::new(UNIT)) {
        return Standing::Absent;
    }
    if let Some(holder) = listeners(h).get(&port(h).unwrap_or(*PORTS.start())).filter(|h| !h.mine()) {
        return Standing::NotConnected(holder.who());
    }
    match ready(host, &metrics(h)) {
        Ok(n) if n > 0 => Standing::Connected(n),
        last => Standing::NotConnected(cause(h, &last)),
    }
}

/// The connector put right for `moi doctor --fix`: a free port, the unit written again, restarted, and
/// waited for. The tunnel's secret is the one on this server: a connector whose secret is gone needs
/// the command that made it (`moi init domain`, `moi route add`, `moi ssh up`).
pub fn repair(host: &Arc<dyn Host>) -> Result<u64, String> {
    let h = host.as_ref();
    let token = h
        .read_to_string(Path::new(TOKEN_FILE))
        .map_err(|_| format!("{TOKEN_FILE}, the tunnel's secret, is gone: `sudo moi init domain` puts it back"))?;
    connect(host, &Secret::new(token.trim().to_string()))?;
    // `connect` restarts only what changed: one that runs as it should but is not connected is
    // started again here
    if !matches!(standing(host), Standing::Connected(_)) {
        systemctl(h, &["restart", SERVICE])?;
        crate::talk::changed(
            h,
            Change::new(Place::Server, format!("service {SERVICE}"), "it was not connected to Cloudflare")
                .before("running, not connected")
                .after("started again")
                .undo("nothing to undo: it is the same connector, started again"),
        );
    }
    wait_connected(host)
}

// ------------------------------------------------------------------------------------ in place

/// What [`connect`] would have to do, in words; empty when the connector is as it should be.
pub fn needs(host: &dyn Host, token: Option<&Secret>) -> Vec<String> {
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
    let choice = match choose(host) {
        Ok(choice) => choice,
        Err(why) => {
            todo.push(why);
            return todo;
        }
    };
    if let Some((was, holder)) = &choice.taken {
        todo.push(format!("the connector reports on port {} from now on, not {was}: {}", choice.port, holder.who()));
    }
    let wanted = unit(&PROGRAM.path(), &address(choice.port));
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

/// What [`connect`] would have to do. The metrics address is moi's to choose now: `metrics` is not
/// read.
#[deprecated(note = "moi chooses the metrics port: call `tunnel::needs(host, token)`")]
pub fn todo(host: &dyn Host, _metrics: &str, token: Option<&Secret>) -> Vec<String> {
    needs(host, token)
}

/// The connector in place, connected. The metrics address is moi's to choose now: `metrics` is not
/// read.
#[deprecated(note = "moi chooses the metrics port: call `tunnel::connect(host, token)`")]
pub fn up(host: &Arc<dyn Host>, _metrics: &str, token: &Secret) -> Result<Vec<String>, String> {
    connect(host, token)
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

/// The connector in place and connected: the program, the secret, the unit on a free port. Each
/// change is recorded as it is made; what is returned is left to say (nothing, today). A unit that
/// changes (a new version of the program) is tried and, when it does not connect, replaced by the
/// one before, which is started again; one that moved off a port another program holds has nothing
/// to go back to.
pub fn connect(host: &Arc<dyn Host>, token: &Secret) -> Result<Vec<String>, String> {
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
    let choice = choose(h)?;
    let wanted = unit(&PROGRAM.path(), &address(choice.port));
    let before = h.read_to_string(Path::new(UNIT)).ok();
    let write =
        |text: &str| h.write(Path::new(UNIT), text.as_bytes(), 0o644).map_err(|e| format!("cannot write {UNIT}: {e}"));
    // where it moved from, for what is said when it does not connect there either
    let moved = choice
        .taken
        .as_ref()
        .map(|(was, holder)| format!("{}; moi moved it from port {was} to {}, and there", holder.who(), choice.port));
    if before.as_deref() != Some(wanted.as_str()) {
        write(&wanted)?;
        if let Some((was, holder)) = &choice.taken {
            crate::talk::changed(
                h,
                Change::new(
                    Place::Server,
                    format!("the port {SERVICE} reports on (in {UNIT})"),
                    format!("{}, so moi's connector could not start there", holder.who()),
                )
                .before(address(*was))
                .after(format!("{}: the next free port", address(choice.port)))
                .undo("nothing to undo: the port is moi's to choose, and `moi check ssh` reads the new one"),
            );
        }
        systemctl(h, &["daemon-reload"])?;
        systemctl(h, &["enable", SERVICE])?;
        systemctl(h, &["restart", SERVICE])?;
        match (wait(host), before) {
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
            (Err(cause), Some(old)) if moved.is_none() => {
                write(&old)?;
                systemctl(h, &["daemon-reload"])?;
                systemctl(h, &["restart", SERVICE])?;
                return Err(not_connected(
                    h,
                    &format!("with cloudflared {} {cause}; it runs as it did before again", PROGRAM.version),
                ));
            }
            (Err(cause), _) => {
                return Err(not_connected(h, &moved.map_or(cause.clone(), |moved| format!("{moved} {cause}"))));
            }
        }
    } else if !running(h) || new_token {
        systemctl(h, &["enable", SERVICE])?;
        systemctl(h, &["restart", SERVICE])?;
        let n = wait(host).map_err(|cause| not_connected(h, &cause))?;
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
