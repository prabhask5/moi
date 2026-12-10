//! devbox (ARCHITECTURE.md § devbox): moi embeds devbox's library `devbox-core` and offers its host
//! commands as `moi devbox …`, run through moi's own [`Host`], firewall and records — and observes
//! devbox like any other workload (the submodules).
//!
//! Everything devbox prints here is rendered by `devbox_core::render`, so `moi devbox` says what
//! `devbox` says, byte for byte. What moi adds is around it: the system access, the prompts, the
//! firewall rules in moi's own rules file, the monitors, and the records afterwards.

pub mod dns;
pub mod records;
pub mod router;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use crate::firewall::file::DEVBOX;
use crate::firewall::ports::{Port, Ports, Proto};
use crate::state::db::Db;
use devbox_core::commands::{self, Failed, Front, Shown, UpExtras, UpFlags};
pub use devbox_core::commands::{Done, Keys, Ntfy};
use devbox_core::firewall::{self as dfw, Change, Manager, Rule};
use devbox_core::render;
use devbox_core::setup::{self, DownOptions, Paths, StatusOptions, UpOptions, Yes};
use devbox_core::system::{self as dsys, System};

use crate::config::Config;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::state::StateDir;

/// What devbox's editor is called among moi's names: the app of its name on the LAN.
pub const APP: &str = "devbox";

/// Where devbox keeps its host configuration.
pub const CONFIG: &str = "/etc/devbox/devbox.toml";

/// Whether the devbox integration is on: `[devbox] enabled`, or by itself where devbox is set up.
pub fn enabled(host: &dyn Host, config: &Config) -> bool {
    config.devbox.enabled.unwrap_or_else(|| host.exists(Path::new(CONFIG)))
}

/// devbox's host configuration, when the integration is on and the file reads.
pub fn host_config(host: &dyn Host, config: &Config) -> Option<toml::Table> {
    if !enabled(host, config) {
        return None;
    }
    host.read_to_string(Path::new(CONFIG)).ok()?.parse().ok()
}

/// Whether the server's own shell through devbox's gateway is on, and the command that reaches it:
/// read off devbox's own `devbox.toml` (a `[host_shell]` table while it is on), so nothing is asked.
/// `None` without devbox.
pub fn host_shell(host: &dyn Host, config: &Config) -> Option<Option<String>> {
    let found = host_config(host, config)?;
    if !found.get("host_shell").is_some_and(toml::Value::is_table) {
        return Some(None);
    }
    let ssh = found.get("hosts").and_then(|hosts| hosts.get("ssh")).and_then(toml::Value::as_str).unwrap_or("devbox");
    Some(Some(format!("ssh {}@{ssh}", devbox_core::setup::host_shell::SSH_USER)))
}

/// Whether devbox's VM is awake, from the gateway's answer kept in `moi.db` ([`health_kept`]); only
/// where that answer does not say (no answer, or a gateway that does not tell), Incus is asked, which
/// never wakes the VM (ARCHITECTURE.md § The whole). `None` without devbox, `Some(None)` when neither says.
pub fn awake(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<Option<bool>> {
    let found = host_config(host.as_ref(), config)?;
    let said = health_kept(host, config, db).and_then(|h| match h["vm"].as_str()? {
        "running" => Some(true),
        "stopped" => Some(false),
        _ => None,
    });
    if said.is_some() {
        return Some(said);
    }
    let name = found.get("instance").and_then(toml::Value::as_str).unwrap_or("devbox");
    let paths = Paths::default();
    let found = devbox_core::incus::Incus::new(&DevboxHost(host.as_ref()), &paths.incus_socket).instance(name);
    Some(found.ok().flatten().map(|instance| instance.status == "Running"))
}

/// Where devbox's gateway says how it is: asleep counts as healthy there.
pub fn health_url(host: &dyn Host, config: &Config) -> Option<String> {
    let code = host_config(host, config)?.get("hosts")?.get("code")?.as_str()?.to_string();
    Some(format!("https://{code}/__devbox/health"))
}

/// How long the gateway has to say how it is: it listens on this host and answers from what it knows.
const HEALTH_TIMEOUT: Duration = Duration::from_secs(2);

/// What devbox's gateway says is wrong, in its own stable sentences (a storage pool that is nearly
/// full among them), for the screen and `moi status`. Asked where the gateway listens on this host,
/// with a time limit; the gateway wakes no VM for it. `None` without devbox and when the gateway
/// gives no answer, which is the "Devbox" monitor's to report.
pub fn problems(host: &Arc<dyn Host>, config: &Config) -> Option<Vec<String>> {
    let health = health(host, config)?;
    Some(health["problems"].as_array()?.iter().filter_map(|p| p.as_str().map(str::to_string)).collect())
}

/// The setting in `moi.db` that holds the gateway's last answer and when it was asked.
const HEALTH_KEPT: &str = "devbox.health";
/// How long the gateway's answer stands for the daemon's jobs and the screen: the job `metrics` and every
/// write of the screen share one request a minute.
const HEALTH_FOR: i64 = 60;

/// What the gateway said of itself, asked at most once a minute by the daemon's jobs and the screen
/// together: an answer (or no answer) younger than [`HEALTH_FOR`] is read from `moi.db`.
pub fn health_kept(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<serde_json::Value> {
    let now = crate::host::unix_seconds(host.now());
    if let Some(kept) = db.setting(HEALTH_KEPT)
        && let Ok(kept) = serde_json::from_str::<serde_json::Value>(&kept)
        && let Some(at) = kept["at"].as_i64()
        && (0..HEALTH_FOR).contains(&(now - at))
    {
        return Some(kept["answer"].clone()).filter(|answer| !answer.is_null());
    }
    health_asked(host, config, db)
}

/// The gateway asked now, and its answer kept for [`health_kept`]: the `metrics` job, which must see
/// the VM fall asleep when it does, asks this way every minute, and the screen written after it reads
/// what it kept.
pub fn health_asked(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<serde_json::Value> {
    let now = crate::host::unix_seconds(host.now());
    let answer = health(host, config);
    let stored = serde_json::json!({ "at": now, "answer": answer });
    db.set_setting(HEALTH_KEPT, &stored.to_string());
    answer
}

/// [`problems`] from the answer [`health_kept`] gives.
pub fn problems_kept(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<Vec<String>> {
    let health = health_kept(host, config, db)?;
    Some(health["problems"].as_array()?.iter().filter_map(|p| p.as_str().map(str::to_string)).collect())
}

/// How the VM is (`running` or `stopped`, and its phase), from the gateway asked now ([`health_asked`]).
pub fn vm_now(host: &Arc<dyn Host>, config: &Config, db: &Db) -> Option<(String, String)> {
    let health = health_asked(host, config, db)?;
    Some((health["vm"].as_str()?.to_string(), health["phase"].as_str().unwrap_or("idle").to_string()))
}

/// What the gateway says of itself, asked where it listens on this host; it answers from what it
/// knows and wakes no VM.
fn health(host: &Arc<dyn Host>, config: &Config) -> Option<serde_json::Value> {
    let found = host_config(host.as_ref(), config)?;
    let (address, port) = found.get("gateway")?.get("listen")?.as_str()?.rsplit_once(':')?;
    let address = if matches!(address, "" | "0.0.0.0" | "[::]") { "127.0.0.1" } else { address };
    let url = format!("http://{address}:{port}/__devbox/health");
    // unhealthy may come with another status than 200: the body says what is wrong either way
    let answer = crate::net::Client::new(Arc::clone(host)).with_timeout(HEALTH_TIMEOUT).send("GET", &url, &[], None);
    serde_json::from_str(&answer.ok()?.text()).ok()
}

// ------------------------------------------------------------------------------------------------ the adapter

/// devbox's view of the machine a moi host stands for: `devbox_core::system::System`, method for
/// method the moi method of the same name (the embedding contract in devbox's own documentation). Only the types differ,
/// a command with a working directory becomes `env -C <dir> …`, because moi's commands have none, and
/// the file `/dev/stdin` is read through [`Host::stdin_line`].
#[derive(Debug)]
pub struct DevboxHost<'a>(pub &'a dyn Host);

/// The file devbox reads standard input from: here, the host's standard input, line by line.
const STDIN: &str = "/dev/stdin";

#[derive(Debug)]
struct Connection(Box<dyn host::Conn>);

impl Read for Connection {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        self.0.read(buffer)
    }
}

impl Write for Connection {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.0.write(data)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl dsys::Conn for Connection {
    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.0.set_timeout(timeout)
    }
}

impl System for DevboxHost<'_> {
    fn run(&self, command: &dsys::Command) -> io::Result<dsys::Output> {
        let mut cmd = match &command.cwd {
            Some(dir) => Cmd::new("env").arg("-C").arg(dir.to_string_lossy().into_owned()).arg(command.program.clone()),
            None => Cmd::new(command.program.clone()),
        };
        cmd = cmd.args(command.args.iter().cloned());
        for (name, value) in &command.env {
            cmd = cmd.env(name.clone(), value.clone());
        }
        if let Some(input) = &command.stdin {
            cmd = cmd.stdin(input.clone());
        }
        if let Some(limit) = command.timeout {
            cmd = cmd.timeout(limit);
        }
        let output = self.0.run(&cmd)?;
        Ok(dsys::Output {
            code: Some(output.status),
            timed_out: output.timed_out,
            stdout: output.stdout,
            stderr: output.stderr,
        })
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        // devbox reads standard input as this file (`devbox ssh keys add -`); moi's is the host's
        if path == Path::new(STDIN) {
            let mut text = String::new();
            while let Some(line) = self.0.stdin_line()? {
                text.push_str(&line);
                text.push('\n');
            }
            return Ok(text.into_bytes());
        }
        self.0.read(path)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<String>> {
        self.0.read_dir(path)
    }

    fn exists(&self, path: &Path) -> bool {
        self.0.exists(path)
    }

    fn metadata(&self, path: &Path) -> io::Result<dsys::Metadata> {
        let meta = self.0.metadata(path)?;
        Ok(dsys::Metadata {
            kind: match meta.kind {
                host::FileKind::File => dsys::FileKind::File,
                host::FileKind::Dir => dsys::FileKind::Dir,
                host::FileKind::Symlink => dsys::FileKind::Symlink,
                host::FileKind::Other => dsys::FileKind::Other,
            },
            size: meta.size,
            mode: meta.mode,
            uid: meta.uid,
            gid: meta.gid,
            mtime: meta.mtime,
        })
    }

    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        self.0.read_link(path)
    }

    fn write(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        // moi's write does not create directories; devbox's does
        if let Some(dir) = path.parent() {
            self.0.create_dir_all(dir, 0o755)?;
        }
        self.0.write(path, data, mode)
    }

    fn append(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        if let Some(dir) = path.parent() {
            self.0.create_dir_all(dir, 0o755)?;
        }
        self.0.append(path, data, mode)
    }

    fn create_dir_all(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.0.create_dir_all(path, mode)
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        // devbox's contract: a file that is not there is removed
        match self.0.remove_file(path) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }

    fn symlink(&self, target: &Path, path: &Path) -> io::Result<()> {
        self.0.symlink(target, path)
    }

    fn set_mode(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.0.set_mode(path, mode)
    }

    fn set_owner(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        self.0.set_owner(path, uid, gid)
    }

    fn connect_unix(&self, path: &Path) -> io::Result<Box<dyn dsys::Conn>> {
        Ok(Box::new(Connection(self.0.connect_unix(path)?)))
    }

    fn env(&self, name: &str) -> Option<String> {
        self.0.env(name)
    }

    fn now(&self) -> SystemTime {
        self.0.now()
    }

    fn monotonic(&self) -> Duration {
        self.0.monotonic()
    }

    fn sleep(&self, duration: Duration) {
        self.0.sleep(duration);
    }

    fn random_bytes(&self, count: usize) -> io::Result<Vec<u8>> {
        self.0.random_bytes(count)
    }
}

// ------------------------------------------------------------------------------------------------ the firewall

/// devbox's ports as moi's.
fn ports_of(rule: &Rule) -> Vec<Port> {
    rule.allow
        .iter()
        .map(|allow| Port {
            port: allow.port,
            proto: Proto::Tcp,
            from: allow.source.clone(),
            to: allow.address.clone(),
        })
        .collect()
}

/// A rules file with devbox's rules in it (`Some`, with something to let in) or without them, exactly
/// as devbox writes them itself (`firewall::file::with_ports` for the owner `devbox`).
pub fn rules_with(existing: &str, rule: Option<&Rule>) -> String {
    crate::firewall::file::with_ports(existing, DEVBOX, &rule.map(ports_of).unwrap_or_default())
}

/// moi's firewall manager for devbox: the gateway's ports are let in by whichever firewall is in
/// charge of the server (`firewall::ports`) — moi's rules file, applied the way `moi firewall apply`
/// applies everything, or the firewalld or ufw that runs there.
#[derive(Debug)]
pub struct MoiFirewall {
    pub ports: Box<dyn Ports>,
}

impl MoiFirewall {
    fn put(&self, wanted: &[Port], apply: bool) -> Result<Change, dfw::Error> {
        match self.ports.set(DEVBOX, wanted, apply) {
            Ok(change) => Ok(Change { changed: change.changed, summary: change.summary }),
            Err(crate::firewall::ports::Error::Io { path, source }) => Err(dfw::Error::Io { path, source }),
            Err(crate::firewall::ports::Error::Command { line, why }) => Err(dfw::Error::Command { line, why }),
        }
    }
}

impl Manager for MoiFirewall {
    /// What devbox writes into `devbox.toml` as its firewall manager, and asks again in `doctor`:
    /// `moi` and `ufw` are managers devbox has itself and checks the same rules with; `firewalld` it
    /// does not know, and says so instead of checking.
    fn describe(&self) -> &str {
        self.ports.name()
    }

    fn check(&self, _system: &dyn System, rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(&ports_of(rule), false)
    }

    fn ensure(&self, _system: &dyn System, rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(&ports_of(rule), true)
    }

    fn remove(&self, _system: &dyn System, _rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(&[], true)
    }
}

// ------------------------------------------------------------------------------------------------ the commands
//
// Each command's flow (its questions, live steps and text) is devbox's own, `devbox_core::commands`,
// run as `moi devbox`; what is here is moi's part around it: the firewall manager, the SSH host's
// DNS record, the "Devbox updates" monitor, and the errors in moi's terms.

/// How moi puts devbox's questions: through its own host, which pauses the terminal while it asks.
fn ask(host: &dyn Host, question: &str, secret: bool) -> Option<String> {
    let limit = Duration::from_secs(600);
    if secret { host.ask_secret(question, limit) } else { host.ask(question, limit) }.ok().flatten()
}

/// Runs one of devbox's commands as `moi devbox`, on moi's host.
///
/// # Errors
///
/// [`Error::Usage`] with devbox's message when the command stopped.
pub fn run<T>(host: &dyn Host, command: impl FnOnce(&Front<'_>) -> Result<T, Failed>) -> Result<T, Error> {
    let system = DevboxHost(host);
    let ask = |question: &str, secret: bool| ask(host, question, secret);
    let front = Front { system: &system, program: "moi devbox", ask: &ask };
    command(&front).map_err(|failed| Error::Usage(failed.message))
}

/// What `moi devbox up` takes: devbox's own options and flags, and moi's DNS settings.
#[derive(Debug, Clone, Default)]
pub struct UpArgs {
    pub options: UpOptions,
    pub flags: UpFlags,
    /// The Cloudflare API token moi keeps the SSH host's record with ([`dns::token`]).
    pub dns_token: Option<crate::config::Secret>,
    /// `--router-port` / `--no-router-port`: whether moi opens the router's port through UPnP.
    pub router_port: Option<bool>,
}

/// devbox's own words for the port it leaves to the owner; moi's UPnP step stands in their place
/// where the router offers that.
/// The line goes on with this server's address or a word on where to find it, and names the
/// gateway's port last: `… to 192.168.1.20 port 2222 (…)`.
const LEFT_TO_YOU_ROUTER: &str = "left to you: on your router's port forwarding page, forward TCP port 22 ";

/// The gateway's port in devbox's router line: the number after its last " port ".
fn router_line_port(line: &str) -> Option<u16> {
    let (_, after) = line.rsplit_once(" port ")?;
    after.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()
}

/// What moi does about the router's port, as the plan shows it.
#[derive(Debug)]
struct RouterPlan {
    lines: Vec<String>,
    /// The port is to be opened once the plan is agreed to: what the look found, and the gateway's port.
    open: Option<(router::Looked, u16)>,
}

/// devbox's own words for the record it leaves to the owner; moi's DNS step stands in their place.
const LEFT_TO_YOU_DNS: &str = "left to you: at your DNS provider: an A record ";

/// devbox's plan text with moi's steps in place of its "left to you: at your DNS provider: …" and
/// "left to you: on your router's port forwarding page …", and the count of changes with moi's added.
fn with_moi(text: &str, devbox_changes: usize, dns: Option<&dns::Plan>, router: Option<&RouterPlan>) -> String {
    let mut out = String::new();
    for line in text.lines() {
        let replaced = match (dns, router) {
            (Some(dns), _) if line.trim_start().starts_with(LEFT_TO_YOU_DNS) => Some(&dns.lines),
            (_, Some(router)) if line.trim_start().starts_with(LEFT_TO_YOU_ROUTER) => Some(&router.lines),
            _ => None,
        };
        match replaced {
            Some(lines) => {
                for said in lines {
                    out.push_str("    ");
                    out.push_str(said);
                    out.push('\n');
                }
            }
            None => {
                out.push_str(line);
                out.push('\n');
            }
        }
    }
    let added = dns.map_or(0, |dns| dns.changes.len()) + usize::from(router.is_some_and(|r| r.open.is_some()));
    let total = devbox_changes + added;
    if total == devbox_changes {
        return if dns.is_none() && router.is_none() { text.to_string() } else { out };
    }
    let count = |n: usize| match n {
        0 => "\nEverything is already up to date.\n".to_string(),
        1 => "\n1 change.\n".to_string(),
        n => format!("\n{n} changes.\n"),
    };
    let (before, after) = (count(devbox_changes), count(total));
    match out.rfind(&before) {
        Some(at) => format!("{}{after}{}", &out[..at], &out[at + before.len()..]),
        None => out,
    }
}

/// Where `devbox update` reports, when moi keeps the "Devbox updates" monitor: asked before the plan
/// with `false` (only what is known without changing Uptime Kuma), and once more after the plan is
/// agreed to with `true` (the monitor is created when it is missing). `None`: no such monitor.
pub type UpdatesUrl<'a> = &'a mut dyn FnMut(bool, &mut dyn Write) -> Option<String>;

/// What the commands need of moi.
#[derive(Debug)]
pub struct Cx<'a> {
    pub host: &'a Arc<dyn Host>,
    pub config: &'a Config,
    pub paths: &'a crate::config::Paths,
    pub state: &'a StateDir,
}

impl Cx<'_> {
    /// What moi would do about the SSH host's DNS record; `None` where moi has no part in it
    /// (`[devbox] dns = "off"`, or devbox's plan has no record to leave: SSH turned off). A token that is
    /// missing or cannot edit the zone is asked for here, where the plan needs it (not in a dry run, nor
    /// with `--yes`). Left unanswered, `"auto"` leaves the record to the owner and says why. Here too,
    /// before the plan is shown, the owner is asked whether moi may replace a record that is not its
    /// own; `replace` remembers the answer for this run, so that planning again does not ask again.
    fn dns_plan(
        &self,
        args: &UpArgs,
        planned: &setup::UpReport,
        db: &crate::state::db::Db,
        replace: &mut Option<bool>,
    ) -> Result<Option<(crate::cloudflare::Api, dns::Plan)>, Error> {
        use crate::cloudflare::Api;
        use crate::config::DevboxDns;
        let name = planned.ssh_host.as_str();
        let text = render::human(planned);
        let left = text.lines().map(str::trim_start).find(|l| l.starts_with(LEFT_TO_YOU_DNS));
        let Some(left) = left.filter(|_| self.config.devbox.dns != DevboxDns::Off && !name.is_empty()) else {
            return Ok(None);
        };
        let explicit = self.config.devbox.dns == DevboxDns::Cloudflare;
        let refused = |token: &crate::config::Secret| Api::new(self.host, token.clone()).lacks_dns(name);
        let mut token = args.dns_token.clone();
        let mut why = match &token {
            None => Some("there is no Cloudflare API token yet".to_string()),
            // Cloudflare not reached: the plan says so, and another token would not help
            Some(token) => refused(token).unwrap_or_default(),
        };
        if let Some(reason) = why.clone().filter(|_| !args.flags.dry_run && !args.flags.yes) {
            let question = format!(
                "moi can make the DNS record {name} and keep it on this server's address, with a Cloudflare API token: {reason}.\n{}(Changing the permissions of a token you have works too: then type the same one.)\nCloudflare API token (not shown as you type; Enter to keep the record yourself): ",
                crate::cloudflare::token::howto(&self.config.server.name)
            );
            let key = crate::secret::name_for(
                self.host.as_ref(),
                self.paths,
                "cloudflare.api_token",
                crate::cloudflare::token::SECRET,
            );
            let check = |token: &crate::config::Secret| refused(token).unwrap_or_else(|e| Some(e.to_string()));
            if let Some(typed) =
                crate::secret::ask_until_it_works(self.host.as_ref(), self.paths, &key, &question, &check)?
            {
                token = Some(typed);
                why = None;
            }
        }
        let api = Api::new(self.host, token.clone().unwrap_or_else(|| crate::config::Secret::new(String::new())));
        if let Some(why) = why {
            let mut plan = dns::Plan { host: name.to_string(), ..dns::Plan::default() };
            if explicit {
                let why = format!(
                    "[devbox] dns = \"cloudflare\" needs a Cloudflare API token with Zone → DNS → Edit: {why}. `moi devbox up` at a terminal asks for one"
                );
                plan.lines.push(format!("STOP: {why}"));
                plan.stop = Some(why);
            } else {
                plan.lines.push(left.to_string());
                plan.lines.push(format!("  moi does this for you with a Cloudflare API token: {why}. `moi devbox up` asks for one ([devbox] dns = \"off\" in moi.toml: never)"));
            }
            return Ok(Some((api, plan)));
        }
        let public = dns::public(self.host.as_ref());
        let writers = dns::ddns_containers(self.host, name);
        // never agreed to by a flag: `--yes`, a dry run and nobody at a terminal leave the record alone
        let mut may = |question: &str| {
            *replace.get_or_insert_with(|| {
                !args.flags.dry_run
                    && !args.flags.yes
                    && ask(self.host.as_ref(), question, false)
                        .is_some_and(|answer| matches!(answer.trim(), "y" | "Y" | "yes"))
            })
        };
        let plan = dns::plan(&api, name, &public, (explicit, &writers), db, &mut may);
        Ok(Some((api, plan)))
    }

    /// What moi does about the router's port: nothing where devbox's plan has no such step or the
    /// owner said no; devbox's own step, with what is in the way, where the router offers no UPnP or
    /// forwards the port elsewhere; else moi's step. Asked once, the first time the port is free.
    fn router_plan(
        &self,
        args: &UpArgs,
        planned: &setup::UpReport,
        db: &crate::state::db::Db,
        asked: &mut Option<bool>,
    ) -> Option<RouterPlan> {
        use router::Standing;
        let text = render::human(planned);
        let left = text.lines().map(str::trim_start).find(|l| l.starts_with(LEFT_TO_YOU_ROUTER))?;
        let port = router_line_port(left)?;
        let agreed = args.router_port.or(router::kept(db).agreed);
        if agreed == Some(false) {
            return None;
        }
        let looked = router::look(self.host, db, port);
        let external = router::EXTERNAL;
        let said = |line: String| Some(RouterPlan { lines: vec![line], open: None });
        match &looked.standing {
            Standing::NoUpnp => None,
            Standing::Unknown(why) => said(format!("{left}\n      (moi could not ask the router over UPnP: {why})")),
            Standing::Ours(_) => said(format!(
                "the router forwards port {external} to this host's port {port}: opened by moi through UPnP, kept open by the daemon"
            )),
            Standing::Already(_) => said(format!("the router forwards port {external} to this host's port {port}")),
            Standing::Theirs(mapping) => said(format!(
                "{left}\n      (the router forwards port {external} to {} today: moi changes no forwarding it did not make)",
                router::theirs(mapping)
            )),
            Standing::Free => {
                let address = looked.router.as_ref().map(|r| r.address.clone()).unwrap_or_default();
                let yes = agreed == Some(true)
                    || *asked.get_or_insert_with(|| {
                        args.flags.yes
                            || (!args.flags.dry_run
                                && ask(
                                    self.host.as_ref(),
                                    &format!(
                                        "Your router ({address}) lets programs open ports (UPnP). Shall moi open port {external} on it for devbox's SSH (to this server's port {port}) and keep it open? [Y/n] "
                                    ),
                                    false,
                                )
                                .is_some_and(|answer| !matches!(answer.trim(), "n" | "N" | "no")))
                    });
                if !yes {
                    if !args.flags.dry_run {
                        router::answer(db, false);
                    }
                    return None;
                }
                Some(RouterPlan {
                    lines: vec![format!(
                        "moi opens port {external} on the router ({address}, through UPnP) to this host's port {port}, and keeps it open"
                    )],
                    open: Some((looked, port)),
                })
            }
        }
    }

    fn manager(&self) -> Result<Arc<dyn Manager>, Error> {
        use crate::firewall::ports::{self, Charge};
        match ports::in_charge(self.host.as_ref(), Some(self.config)) {
            Charge::Nobody => {
                return Err(Error::Usage(
                    "moi does not manage this server's firewall (firewall.manage is off), and neither firewalld nor ufw runs, so it cannot place devbox's rules.\nSwitch it on in moi.toml ([firewall] manage = true, with the rules files), or let devbox use the firewall that is there: `devbox up --firewall <ufw|nftables|none>`".to_string(),
                ));
            }
            Charge::Moi if !self.config.firewall.chains.iter().any(|chain| chain == "INPUT") => {
                return Err(Error::Usage(format!(
                    "devbox's rules go into the INPUT chain, which moi's firewall does not own (firewall.chains = {:?}).\nAdd \"INPUT\" to firewall.chains in moi.toml, with the INPUT rules this server needs in {}, or let devbox use another firewall: `devbox up --firewall <ufw|nftables|none>`",
                    self.config.firewall.chains, self.config.firewall.rules_v4
                )));
            }
            _ => {}
        }
        Ok(Arc::new(MoiFirewall { ports: ports::ports(self.host, self.config, self.state, true)? }))
    }
}

/// moi's part of `up`, around devbox's: the "Devbox updates" monitor's URL, and the SSH host's DNS
/// record in place of the one devbox leaves to the owner.
struct MoiUp<'a, 'u> {
    cx: &'a Cx<'a>,
    args: &'a UpArgs,
    updates: UpdatesUrl<'u>,
    /// Whether moi gives the monitor's URL (the owner did not pass `--kuma-updates-url`).
    mine: bool,
    db: crate::state::db::Db,
    dns: Option<(crate::cloudflare::Api, dns::Plan)>,
    /// What the owner answered when asked whether moi may replace a record that is not its own.
    replace: Option<bool>,
    router: Option<RouterPlan>,
    /// What the owner answered about the router's port, for planning again.
    router_asked: Option<bool>,
}

impl UpExtras for MoiUp<'_, '_> {
    fn prepare(&mut self, options: &mut UpOptions, agreed: bool, out: &mut dyn Write) {
        if self.mine && options.kuma_updates_url.is_none() {
            options.kuma_updates_url = (self.updates)(agreed, out);
        }
    }

    fn plan(&mut self, planned: &setup::UpReport, text: String) -> Result<Shown, String> {
        self.dns = self.cx.dns_plan(self.args, planned, &self.db, &mut self.replace).map_err(|e| e.to_string())?;
        self.router = self.cx.router_plan(self.args, planned, &self.db, &mut self.router_asked);
        let plan = self.dns.as_ref().map(|(_, plan)| plan);
        let opens = usize::from(self.router.as_ref().is_some_and(|r| r.open.is_some()));
        Ok(Shown {
            text: with_moi(&text, planned.changes, plan, self.router.as_ref()),
            changes: plan.map_or(0, |plan| plan.changes.len()) + opens,
            stop: plan.and_then(|plan| plan.stop.clone()),
        })
    }

    /// devbox is in place: now the record that names it.
    fn applied(&mut self, _: &setup::UpReport, out: &mut dyn Write) -> Result<bool, String> {
        let mut changed = false;
        if self.args.router_port == Some(false) {
            // the owner forwards it: what moi opened goes, and the question is not asked again
            for line in router::close(self.cx.host, &self.db, false) {
                let _ = writeln!(out, "Router: {line}");
            }
            router::answer(&self.db, false);
        }
        if let Some((looked, port)) = self.router.as_ref().and_then(|r| r.open.as_ref()) {
            router::answer(&self.db, true);
            // a router that refuses leaves devbox as it is: the step is the owner's again, and said
            match router::open(&self.db, looked, *port) {
                Ok(said) => {
                    let _ = writeln!(out, "Router: {said}");
                    changed = true;
                }
                Err(why) => {
                    let _ = writeln!(
                        out,
                        "Router: {why}. Forward TCP port {} to {}:{port} (this server) yourself, {}",
                        router::EXTERNAL,
                        looked.client,
                        crate::lan::router_page(self.cx.host.as_ref())
                    );
                }
            }
        }
        let Some((api, plan)) = &self.dns else { return Ok(changed) };
        if plan.changes.is_empty() {
            return Ok(changed);
        }
        for line in dns::apply(api, plan, &self.db)? {
            let _ = writeln!(out, "{line}");
        }
        Ok(true)
    }
}

/// `moi devbox up`: devbox's `up`, with moi's firewall manager, the push URL of moi's "Devbox
/// updates" monitor where moi keeps one, and the SSH host's DNS record.
pub fn up(cx: &Cx<'_>, args: &UpArgs, updates: UpdatesUrl<'_>, out: &mut dyn Write) -> Result<Done, Error> {
    let mut options = args.options.clone();
    options.paths = Paths::from_env(&DevboxHost(cx.host.as_ref()));
    options.firewall_manager = Some(cx.manager()?);
    options.firewall = None;
    let mine = options.kuma_updates_url.is_none();
    let db = cx.state.open_db(cx.host.as_ref())?;
    let mut extras = MoiUp { cx, args, updates, mine, db, dns: None, replace: None, router: None, router_asked: None };
    run(cx.host.as_ref(), |front| commands::up(front, options, &args.flags, &mut extras, out))
}

/// `moi devbox down`: devbox's `down`, with the rules out of moi's file. Whether the VM goes too is
/// devbox's question, answered by typing its name; `--yes` and no terminal keep it. moi's record of
/// the SSH host goes with the rest: deleted, and nothing put back.
pub fn down(
    cx: &Cx<'_>,
    (dry_run, yes): (bool, bool),
    dns_token: Option<crate::config::Secret>,
    out: &mut dyn Write,
) -> Result<Done, Error> {
    let options = DownOptions {
        paths: Paths::from_env(&DevboxHost(cx.host.as_ref())),
        delete_vm: false,
        dry_run,
        firewall_manager: Some(cx.manager()?),
    };
    // said before devbox's question: what moi has of the devbox in Beszel goes with it
    let metrics = crate::beszel::with_devbox(cx.host, cx.config);
    if let Some(what) = &metrics {
        let goes = if dry_run { "would go too" } else { "goes too" };
        let _ = writeln!(out, "moi: {goes}: {what}");
    }
    let done = run(cx.host.as_ref(), |front| commands::down(front, &options, yes, out))?;
    if !done.changed && !dry_run {
        // not agreed to: nothing was undone, so the record stays too
        return Ok(done);
    }
    let db = cx.state.open_db(cx.host.as_ref())?;
    if metrics.is_some() && !dry_run {
        match crate::beszel::without_devbox(cx.host, cx.config, &db) {
            Ok(lines) => {
                for line in lines {
                    let _ = writeln!(out, "moi: {line}");
                }
            }
            Err(why) => {
                let _ = writeln!(out, "moi: {why}");
            }
        }
    }
    let would = if dry_run { "would be: " } else { "" };
    for line in router::close(cx.host, &db, dry_run) {
        let _ = writeln!(out, "Router: {would}{line}");
    }
    if let Some(kept) = dns::kept(&db) {
        let Some(token) = dns_token else {
            return Err(failed(
                "down",
                format!(
                    "moi keeps the DNS record of {} and has no Cloudflare API token to take it away with ({} in secrets.toml)",
                    kept.host,
                    crate::cloudflare::token::SECRET
                ),
            ));
        };
        let api = crate::cloudflare::Api::new(cx.host, token);
        for line in dns::undo(&api, &db, dry_run).map_err(|why| failed("down", why))? {
            let _ = writeln!(out, "DNS: {would}{line}");
        }
    }
    Ok(done)
}

fn failed(command: &str, why: impl std::fmt::Display) -> Error {
    Error::Usage(format!("devbox {command}: {why}"))
}

/// SSH to the VM as data, for the parts of moi that describe the server: the host, the gateway's
/// host key (fingerprint), whether the VM lets the gateway in, and the keys let in by name and
/// fingerprint — never a key, and not when each was last used, which changes by the hour.
pub fn ssh_value(host: &dyn Host) -> Option<serde_json::Value> {
    let system = DevboxHost(host);
    let options = setup::ssh::SshOptions { paths: Paths::from_env(&system) };
    let status = setup::ssh::status(&system, &options).ok()?;
    if status.host.is_empty() {
        return None;
    }
    let keys: Vec<serde_json::Value> = setup::ssh::keys(&system, &options)
        .map(|report| report.keys)
        .unwrap_or_default()
        .into_iter()
        .map(|key| {
            serde_json::json!({ "name": key.name, "kind": key.kind, "fingerprint": key.fingerprint, "paired": key.paired })
        })
        .collect();
    Some(serde_json::json!({
        "host": status.host,
        "host_key": status.host_key,
        "vm_accepts_gateway": status.vm_accepts_gateway,
        "vm_host_key_recorded": status.vm_host_key_recorded,
        "keys": keys,
    }))
}

/// The devbox status as data, for the parts of moi that describe the server. `None` when devbox
/// is not set up or cannot be asked.
pub fn status_value(host: &dyn Host) -> Option<serde_json::Value> {
    let system = DevboxHost(host);
    setup::status(&system, &StatusOptions { paths: Paths::from_env(&system) }).ok().map(|report| report.0)
}

/// What a rebuild does (ARCHITECTURE.md § devbox): `up` from the restored `/etc/devbox`, with no question asked
/// — the configuration says what the VM is, the secrets hold the password hashes. The instance that
/// `devbox.toml` names is devbox's: used when it is there, created when it is not. An instance that
/// is not devbox's is never set aside here. Returns devbox's own account of it, and its health afterwards.
pub fn rebuild(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    dry_run: bool,
) -> Result<(String, Option<String>), String> {
    let system = DevboxHost(host.as_ref());
    // moi's rules file is only written here (the firewall phase applies it once); a firewalld or ufw
    // that runs on the new machine is asked at once, as on any other day
    let manager: Option<Arc<dyn Manager>> = crate::firewall::ports::ports(host, config, state, false)
        .ok()
        .map(|ports| Arc::new(MoiFirewall { ports }) as Arc<dyn Manager>);
    let options =
        UpOptions { paths: Paths::from_env(&system), firewall_manager: manager, dry_run, ..UpOptions::default() };
    let report = setup::up(&system, &options, &mut Yes).map_err(|e| e.to_string())?;
    let text = if dry_run { render::human(&report) } else { render::outcome(&report) };
    let health = if dry_run {
        None
    } else {
        status_value(host.as_ref()).and_then(|s| s["gateway"]["health"].as_str().map(str::to_string))
    };
    Ok((text, health))
}
