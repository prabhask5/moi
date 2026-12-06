//! devbox (ARCHITECTURE.md § devbox): moi embeds devbox's library `devbox-core` and offers its host
//! commands as `moi devbox …`, run through moi's own [`Host`], firewall and records — and observes
//! devbox like any other workload (the submodules).
//!
//! Everything devbox prints here is rendered by `devbox_core::render`, so `moi devbox` says what
//! `devbox` says, byte for byte. What moi adds is around it: the system access, the prompts, the
//! firewall rules in moi's own rules file, the monitors, and the records afterwards.

pub mod dns;
pub mod records;

use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use devbox_core::firewall::{self as dfw, Change, Manager, Rule};
use devbox_core::render;
use devbox_core::setup::phone::NtfyOptions;
use devbox_core::setup::update::{UpdateOptions, UpdateOutcome};
use devbox_core::setup::{
    self, Confirm, DownOptions, PasswordKind, PasswordOptions, Paths, Plan, SecretString, StatusOptions, UpOptions,
    Yes, files,
};
use devbox_core::system::{self as dsys, System};

use crate::config::Config;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::state::StateDir;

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

/// Where devbox's gateway says how it is: asleep counts as healthy there.
pub fn health_url(host: &dyn Host, config: &Config) -> Option<String> {
    let code = host_config(host, config)?.get("hosts")?.get("code")?.as_str()?.to_string();
    Some(format!("https://{code}/__devbox/health"))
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

/// The line in front of devbox's rules in moi's rules file. There is no end marker: devbox's own
/// `moi` manager (which `devbox doctor` uses, and a standalone `devbox` on this host) puts the rules
/// directly in front of the first `INPUT` rule, and the file must be what it would write.
const MARKER: &str = "# devbox: the gateway's ports, kept by `moi devbox up`";
/// The markers of devbox 1's block, taken out with what was between them.
const OLD_BEGIN: &str = "# devbox: begin";
const OLD_END: &str = "# devbox: end";

/// A rules file with devbox's rules in it (`Some`, with something to let in) or without them: the
/// marker line and one `-A INPUT` line per port, exactly as devbox writes them itself, in front of
/// the first `INPUT` rule, where they are reached before whatever ends the chain (else at the end).
/// Every earlier rule of devbox's goes: devbox 1's block (its rule was in `DOCKER-USER`) and rules a
/// standalone `devbox` put there.
pub fn rules_with(existing: &str, rule: Option<&Rule>) -> String {
    let mut kept: Vec<&str> = Vec::new();
    let mut inside = false;
    for line in existing.lines() {
        let trimmed = line.trim();
        if trimmed == OLD_BEGIN {
            inside = true;
        } else if trimmed == OLD_END {
            inside = false;
        } else if !inside && trimmed != MARKER && !files::is_ours(line) {
            kept.push(line);
        }
    }
    let Some(rule) = rule.filter(|rule| !rule.allow.is_empty()) else {
        return if kept.is_empty() { String::new() } else { kept.join("\n") + "\n" };
    };
    let at = kept.iter().position(|l| l.starts_with("-A INPUT ")).unwrap_or(kept.len());
    let mut out: Vec<String> = kept[..at].iter().map(ToString::to_string).collect();
    out.push(MARKER.to_string());
    out.extend(rule.allow.iter().map(files::iptables_line));
    out.extend(kept[at..].iter().map(ToString::to_string));
    out.join("\n") + "\n"
}

/// moi's firewall manager for devbox: the rules live in moi's own rules file, marked, and
/// are applied the way `moi firewall apply` applies everything — saved rules first, and over SSH the
/// rollback timer and the typed confirmation.
pub struct MoiFirewall {
    pub host: Arc<dyn Host>,
    pub config: Config,
    pub state: StateDir,
    /// False during a rebuild: the block is put into the rules file, and the firewall phase that
    /// follows applies the whole file once.
    pub apply: bool,
}

impl std::fmt::Debug for MoiFirewall {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "MoiFirewall({})", self.config.firewall.rules_v4)
    }
}

impl MoiFirewall {
    fn put(&self, rule: Option<&Rule>, summary: String, apply: bool) -> Result<Change, dfw::Error> {
        let file = PathBuf::from(&self.config.firewall.rules_v4);
        let io = |source: io::Error| dfw::Error::Io { path: file.clone(), source };
        let existing = self.host.read_to_string(&file).unwrap_or_default();
        let wanted = rules_with(&existing, rule);
        let in_force = || {
            self.state
                .open_db(self.host.as_ref())
                .and_then(|db| {
                    crate::firewall::state(self.host.as_ref(), &self.config, &db, crate::firewall::Family::V4)
                })
                .is_ok_and(|state| state == crate::firewall::State::InSync)
        };
        if existing == wanted && (!self.apply || in_force()) {
            return Ok(Change { changed: false, summary, restore: Vec::new() });
        }
        if apply && !self.apply {
            if let Some(dir) = file.parent() {
                self.host.create_dir_all(dir, 0o755).map_err(io)?;
            }
            self.host.write(&file, wanted.as_bytes(), 0o644).map_err(io)?;
        } else if apply {
            if existing != wanted {
                if let Some(dir) = file.parent() {
                    self.host.create_dir_all(dir, 0o755).map_err(io)?;
                }
                self.host.write(&file, wanted.as_bytes(), 0o644).map_err(io)?;
            }
            let failed = |why: String| dfw::Error::Command { line: "moi firewall apply".to_string(), why };
            let db = self.state.open_db(self.host.as_ref()).map_err(|e| failed(e.to_string()))?;
            if let Err(e) = crate::firewall::apply_guarded(&self.host, &self.config, &self.state, &db) {
                // not in force: the file goes back to what it was, so that the two agree again
                let _ = self.host.write(&file, existing.as_bytes(), 0o644);
                return Err(failed(e.to_string()));
            }
        }
        // nothing to restore from: `down` calls `remove`
        Ok(Change { changed: true, summary, restore: Vec::new() })
    }

    fn summary(&self, rule: &Rule) -> String {
        format!(
            "allow {} in {} (moi's rules file, applied by moi with its rollback)",
            rule.what(),
            self.config.firewall.rules_v4
        )
    }
}

impl Manager for MoiFirewall {
    fn describe(&self) -> &str {
        "moi"
    }

    fn check(&self, _system: &dyn System, rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(Some(rule), self.summary(rule), false)
    }

    fn ensure(&self, _system: &dyn System, rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(Some(rule), self.summary(rule), true)
    }

    fn remove(&self, _system: &dyn System, _rule: &Rule) -> Result<Change, dfw::Error> {
        self.put(None, format!("no rules of devbox's in {}", self.config.firewall.rules_v4), true)
    }
}

// ------------------------------------------------------------------------------------------------ the commands

/// What `moi devbox up` takes: devbox's own flags.
#[derive(Debug, Clone, Default)]
pub struct UpArgs {
    pub options: UpOptions,
    pub wake_password_file: Option<PathBuf>,
    pub ntfy_token_file: Option<PathBuf>,
    pub dry_run: bool,
    pub yes: bool,
    /// The Cloudflare API token moi keeps the SSH host's record with ([`dns::token`]).
    pub dns_token: Option<crate::config::Secret>,
    /// `--adopt-dns`: take over a record of the SSH host that is not moi's.
    pub adopt_dns: bool,
}

/// What is asked when there is no GitHub token: `devbox up`'s question, naming moi's command.
const GITHUB_TOKEN_QUESTION: &str = "\
There is no GitHub token on this host, so the VM would not clone or sync your repositories.
Make one at https://github.com/settings/tokens/new?scopes=repo,read:org&description=devbox
with the scopes repo, and read:org for repositories of organizations; or run `gh auth login`
and then moi devbox up again. It is kept in /etc/devbox/github-token (mode 0600).
GitHub token (not shown; Enter to go on without): ";

/// devbox's own words for the record it leaves to the owner; moi's DNS step stands in their place.
const LEFT_TO_YOU_DNS: &str = "left to you: a DNS record ";

/// devbox's plan text with moi's DNS step in place of its "left to you: a DNS record …", and the
/// count of changes with moi's added.
fn with_dns(text: &str, devbox_changes: usize, dns: Option<&dns::Plan>) -> String {
    let Some(dns) = dns else { return text.to_string() };
    let mut out = String::new();
    for line in text.lines() {
        if line.trim_start().starts_with(LEFT_TO_YOU_DNS) {
            for said in &dns.lines {
                out.push_str("    ");
                out.push_str(said);
                out.push('\n');
            }
            continue;
        }
        out.push_str(line);
        out.push('\n');
    }
    let total = devbox_changes + dns.changes.len();
    if total == devbox_changes {
        return out;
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

/// A command's text and exit code (0, or 1 for an unhealthy `doctor` or a rolled back `update`),
/// and whether it changed something that the records should follow.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub code: u8,
    pub changed: bool,
}

/// What the commands need of moi.
#[derive(Debug)]
pub struct Cx<'a> {
    pub host: &'a Arc<dyn Host>,
    pub config: &'a Config,
    pub state: &'a StateDir,
}

impl Cx<'_> {
    /// What moi would do about the SSH host's DNS record; `None` where the record is left to the
    /// owner (`[devbox] dns = "off"`, no token, or with `"auto"` no zone of the token's), and where
    /// devbox's plan has no record to leave (SSH turned off).
    fn dns_plan(
        &self,
        args: &UpArgs,
        planned: &setup::UpReport,
        db: &crate::state::db::Db,
    ) -> Option<(crate::ssh::cloudflare::Api, dns::Plan)> {
        use crate::config::DevboxDns;
        let name = planned.ssh_host.as_str();
        let wanted = render::human(planned).lines().any(|l| l.trim_start().starts_with(LEFT_TO_YOU_DNS));
        if self.config.devbox.dns == DevboxDns::Off || name.is_empty() || !wanted {
            return None;
        }
        let explicit = self.config.devbox.dns == DevboxDns::Cloudflare;
        let Some(token) = args.dns_token.clone() else {
            if !explicit {
                return None;
            }
            let why = format!(
                "[devbox] dns = \"cloudflare\" needs a Cloudflare API token with Zone → DNS → Edit: put it into secrets.toml as {}",
                crate::ssh::API_TOKEN_SECRET
            );
            let plan = dns::Plan {
                host: name.to_string(),
                lines: vec![format!("STOP: {why}")],
                stop: Some(why),
                ..dns::Plan::default()
            };
            let api = crate::ssh::cloudflare::Api::new(self.host, crate::config::Secret::new(String::new()));
            return Some((api, plan));
        };
        let api = crate::ssh::cloudflare::Api::new(self.host, token);
        let public = dns::public(self.host.as_ref());
        let writers = dns::ddns_containers(self.host, name);
        dns::plan(&api, name, &public, args.adopt_dns, explicit, &writers, db).map(|plan| (api, plan))
    }

    fn manager(&self) -> Result<Arc<dyn Manager>, Error> {
        if !self.config.firewall.manage {
            return Err(Error::Usage(
                "moi does not manage this server's firewall (firewall.manage is off), so it cannot place devbox's rules.\nSwitch it on in moi.toml ([firewall] manage = true, with the rules files), or let devbox use the firewall that is there: `devbox up --firewall <host-firewall|ufw|nftables|none>`".to_string(),
            ));
        }
        if !self.config.firewall.chains.iter().any(|chain| chain == "INPUT") {
            return Err(Error::Usage(format!(
                "devbox's rules go into the INPUT chain, which moi's firewall does not own (firewall.chains = {:?}).\nAdd \"INPUT\" to firewall.chains in moi.toml, with the INPUT rules this server needs in {}, or let devbox use another firewall: `devbox up --firewall <host-firewall|ufw|nftables|none>`",
                self.config.firewall.chains, self.config.firewall.rules_v4
            )));
        }
        Ok(Arc::new(MoiFirewall {
            host: Arc::clone(self.host),
            config: self.config.clone(),
            state: self.state.clone(),
            apply: true,
        }))
    }

    fn ask(&self, question: &str) -> Option<String> {
        self.host.ask(question, Duration::from_secs(600)).ok().flatten()
    }

    fn ask_secret(&self, question: &str) -> Option<String> {
        self.host.ask_secret(question, Duration::from_secs(600)).ok().flatten()
    }

    fn agreed(&self, question: &str) -> bool {
        matches!(self.ask(question).unwrap_or_default().trim(), "y" | "Y" | "yes")
    }

    /// A secret from a file (its first line), or asked for twice.
    fn password(&self, file: Option<&PathBuf>, what: &str, may_ask: bool) -> Result<Option<SecretString>, String> {
        if let Some(file) = file {
            let text = self.host.read_to_string(file).map_err(|e| format!("{}: {e}", file.display()))?;
            let line = text.lines().next().unwrap_or_default().to_string();
            if line.is_empty() {
                return Err(format!("{} is empty", file.display()));
            }
            return Ok(Some(SecretString::new(line)));
        }
        if !may_ask {
            return Ok(None);
        }
        let first = self
            .ask_secret(&format!("{what} (not shown as you type): "))
            .ok_or_else(|| format!("{what} is needed and nobody is there to ask: pass it in a file"))?;
        if first.is_empty() {
            return Err(format!("{what} must not be empty"));
        }
        if self.ask_secret(&format!("{what}, again: ")).as_deref() != Some(first.as_str()) {
            return Err("the two do not match".to_string());
        }
        Ok(Some(SecretString::new(first)))
    }
}

/// The steps as they are applied: plain lines, or on a terminal one live task per step with what it
/// does and about how long it takes, as `devbox up` shows them.
struct Applying<'a> {
    out: &'a mut dyn Write,
    started: bool,
    /// The number of the last step, for `[3/13]`.
    steps: usize,
    task: Option<crate::ui::Task>,
}

impl Applying<'_> {
    /// Ends the step on the screen: done, or where `up` stopped.
    fn end(&mut self, failed: bool) {
        if let Some(task) = self.task.take() {
            task.end(!failed, "stopped here");
        }
    }
}

/// What a step of `devbox up` does, in plain words, and about how long it takes on a small server
/// (the bar says "taking longer than usual" past it). The same table as devbox's `step_story`.
fn step_story(title: &str) -> (&'static str, u64) {
    match title {
        "Preflight" => ("Checking that this host has what devbox needs", 3),
        "Release" => ("Downloading devbox's release and installing it on this host", 30),
        "Snapshots" => ("Taking a snapshot of the VM first, so that it can be put back as it was", 20),
        "Gateway user and keys" => ("Making the gateway's own user and its SSH keys", 3),
        "Secrets" => ("Storing the wake password and tokens, readable by root only", 2),
        "Incus instance" => (
            "Creating or adjusting the VM in Incus; a new VM downloads its Ubuntu image first, which takes a few minutes",
            90,
        ),
        "Provision the VM" => {
            ("Installing Rex, code-server and devbox inside the VM: the longest step, mostly downloads", 180)
        }
        "Dotfiles" => ("Cloning your dotfiles into the VM and running their installer", 60),
        "Host config" => ("Writing devbox's configuration on this host", 2),
        "Gateway" => ("Installing and starting the gateway service, then checking that it answers", 15),
        "Routing" => ("Pointing Traefik at the gateway for the editor's address", 3),
        "Firewall" => ("Opening the gateway's SSH port in moi's firewall, and nothing else", 3),
        "From the internet" => ("Checking that the devbox can be reached from outside", 10),
        "Monitors" => ("Setting up the Uptime Kuma monitors", 5),
        "Verify" => ("Checking end to end that the editor and SSH answer", 20),
        _ => ("", 10),
    }
}

impl Confirm for Applying<'_> {
    fn confirm(&mut self, _: &Plan) -> bool {
        true
    }

    fn progress(&mut self, step: &str) {
        let ui = crate::ui::current();
        if !self.started {
            let _ = writeln!(self.out);
            self.started = true;
        }
        if !ui.live() {
            let _ = writeln!(self.out, "{step}");
            return;
        }
        // a step starts as " 3. Title"; anything else is a note from inside the step
        let numbered =
            step.trim_start().split_once(". ").and_then(|(number, title)| Some((number.parse::<usize>().ok()?, title)));
        match numbered {
            Some((number, title)) => {
                self.end(false);
                let (explain, secs) = step_story(title);
                let task = ui
                    .task(title)
                    .step(number, self.steps.max(number))
                    .explain(explain)
                    .expect(Duration::from_secs(secs));
                self.task = Some(task);
            }
            None => match &self.task {
                Some(task) => task.note(crate::ui::Tone::Info, step.trim()),
                None => ui.note(crate::ui::Tone::Info, step.trim()),
            },
        }
    }
}

fn failed(command: &str, why: impl std::fmt::Display) -> Error {
    Error::Usage(format!("devbox {command}: {why}"))
}

/// `moi devbox up`: devbox's plan, a question, and its application — with moi's firewall manager,
/// and with the push URL of moi's "Devbox updates" monitor where moi keeps one.
pub fn up(cx: &Cx<'_>, args: &UpArgs, updates: UpdatesUrl<'_>, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(cx.host.as_ref());
    let mut options = args.options.clone();
    options.paths = Paths::from_env(&system);
    options.firewall_manager = Some(cx.manager()?);
    options.firewall = None;
    options.dry_run = true;
    options.wake_password =
        cx.password(args.wake_password_file.as_ref(), "the wake password", false).map_err(|why| failed("up", why))?;
    options.ntfy_token =
        cx.password(args.ntfy_token_file.as_ref(), "the ntfy token", false).map_err(|why| failed("up", why))?;
    let mine = options.kuma_updates_url.is_none();
    if mine {
        options.kuma_updates_url = updates(false, out);
    }
    let first = !system.exists(&options.paths.ntfy());
    // first the plan, which asks for nothing and changes nothing
    let looking = crate::ui::current().task("Looking at this host").explain(
        "Reading Incus, Traefik, the firewall and GitHub's releases to work out what to change; nothing is changed yet",
    );
    let planned = setup::up(&system, &options, &mut Yes);
    looking.end(planned.is_ok(), "");
    let mut planned = planned.map_err(|e| Error::Usage(e.to_string()))?;
    // without a GitHub token the VM syncs no repositories: one is asked for, as `devbox up` asks,
    // and the plan made again with it
    if !args.dry_run
        && !args.yes
        && devbox_core::github::token(&system).is_none()
        && let Some(token) =
            cx.ask_secret(GITHUB_TOKEN_QUESTION).map(|t| t.trim().to_string()).filter(|t| !t.is_empty())
    {
        options.new_github_token = Some(SecretString::new(token));
        planned = setup::up(&system, &options, &mut Yes).map_err(|e| Error::Usage(e.to_string()))?;
    }
    let db = cx.state.open_db(cx.host.as_ref())?;
    let dns = cx.dns_plan(args, &planned, &db);
    let _ = write!(out, "{}", with_dns(&render::human(&planned), planned.changes, dns.as_ref().map(|(_, p)| p)));
    if args.dry_run {
        return Ok(Done { code: 0, changed: false });
    }
    if let Some(why) = dns.as_ref().and_then(|(_, p)| p.stop.clone()) {
        return Err(failed("up", format!("{why}\nNothing was changed.")));
    }
    let dns_changes = dns.as_ref().is_some_and(|(_, p)| !p.changes.is_empty());
    let needs_wake = planned.plan.needs_wake_password;
    let changes = planned.changes > 0 || needs_wake || dns_changes;
    if changes && !args.yes && !cx.agreed("Apply? [y/N] ") {
        let _ = writeln!(out, "Nothing was changed.");
        return Ok(Done { code: 0, changed: false });
    }
    // `--yes` agrees to the plan; it never makes up a password
    if needs_wake {
        let wake = cx.password(None, "The password that wakes the VM", !args.yes).map_err(|why| failed("up", why))?;
        options.wake_password = options.wake_password.or(wake);
    }
    if mine && options.kuma_updates_url.is_none() {
        options.kuma_updates_url = updates(true, out);
    }
    options.dry_run = false;
    let steps = planned.plan.steps.iter().map(|step| usize::from(step.number)).max().unwrap_or(0);
    let mut applying = Applying { out, started: false, steps, task: None };
    let applied = setup::up(&system, &options, &mut applying);
    applying.end(applied.is_err());
    let started = applying.started;
    match applied {
        Ok(report) => {
            let _ = write!(out, "{}", render::outcome(&report));
            // devbox is in place: now the record that names it
            let mut changed = report.changes > 0;
            if let Some((api, plan)) = &dns
                && !plan.changes.is_empty()
            {
                for line in dns::apply(api, plan, &db).map_err(|why| failed("up", why))? {
                    let _ = writeln!(out, "{line}");
                }
                changed = true;
            }
            if first && report.outcome == setup::Outcome::Applied {
                welcome(cx, &options.paths, args.yes, out);
            }
            Ok(Done { code: 0, changed })
        }
        Err(e) if started => Err(Error::Usage(format!("devbox up stopped: {e}"))),
        Err(e) => Err(Error::Usage(e.to_string())),
    }
}

/// The end of a first `up`, as devbox ends it: the phone subscribes to the pushes and a test push
/// checks it, then the Rex app's key is let in.
fn welcome(cx: &Cx<'_>, paths: &Paths, yes: bool, out: &mut dyn Write) {
    let system = DevboxHost(cx.host.as_ref());
    let options = NtfyOptions { paths: paths.clone() };
    let sending = crate::ui::current().task("Sending a test push to your phone");
    let sent = setup::phone::test(&system, &options);
    drop(sending);
    match sent {
        Ok(report) => {
            let _ = write!(out, "\n{}", render::human(&report));
        }
        Err(e) => {
            let _ = writeln!(out, "\nThe test push was not sent: {e}");
            return;
        }
    }
    if yes {
        return;
    }
    let got = cx.ask("Did your phone get the test push? [Y/n] ");
    if got.as_deref().is_some_and(|answer| matches!(answer.trim(), "n" | "N" | "no")) {
        let _ = writeln!(
            out,
            "Check that the ntfy app is subscribed to the address above (on that server), and that notifications are allowed for it in the phone's settings. Then `moi devbox ntfy test` sends another."
        );
    }
    let key = cx.ask(
        "\nThe Rex app's public key, to let it in (in Rex: the host's settings, Copy Public Key), or Enter to skip: ",
    );
    if let Some(key) = key.map(|key| key.trim().to_string()).filter(|key| !key.is_empty()) {
        let ssh = setup::ssh::SshOptions { paths: paths.clone() };
        let said = match setup::ssh::add_key(&system, &ssh, &key, Some("rex")) {
            Ok(change) => render::human(&change),
            Err(e) => format!("{e}\nLet it in later with `moi devbox ssh keys add`.\n"),
        };
        let _ = write!(out, "{said}");
    }
}

/// `moi devbox down`: everything `up` changed on the host, back as it was; the rules out of moi's file.
/// The SSH host's record goes with the rest: deleted if moi made it, put back if moi adopted it.
pub fn down(
    cx: &Cx<'_>,
    (destroy, dry_run, yes): (bool, bool, bool),
    dns_token: Option<crate::config::Secret>,
    out: &mut dyn Write,
) -> Result<Done, Error> {
    let system = DevboxHost(cx.host.as_ref());
    let question = "Undo what `devbox up` changed on this host (routing, firewall, config, Incus settings)? [y/N] ";
    if !yes && !dry_run && !cx.agreed(question) {
        let _ = writeln!(out, "Nothing was changed.");
        return Ok(Done { code: 0, changed: false });
    }
    let options =
        DownOptions { paths: Paths::from_env(&system), destroy, dry_run, firewall_manager: Some(cx.manager()?) };
    let task = crate::ui::current()
        .task("Undoing what devbox up changed")
        .explain("Routing, firewall rules, config and Incus settings go back to what was saved before `up`");
    let report = setup::down(&system, &options);
    task.end(report.is_ok(), "stopped");
    let report = report.map_err(|e| Error::Usage(format!("devbox down stopped: {e}")))?;
    let _ = write!(out, "{}", render::human(&report));
    let db = cx.state.open_db(cx.host.as_ref())?;
    if let Some(kept) = dns::kept(&db) {
        let Some(token) = dns_token else {
            return Err(failed(
                "down",
                format!(
                    "moi keeps the DNS record of {} and has no Cloudflare API token to take it away with ({} in secrets.toml)",
                    kept.host,
                    crate::ssh::API_TOKEN_SECRET
                ),
            ));
        };
        let api = crate::ssh::cloudflare::Api::new(cx.host, token);
        let would = if dry_run { "would be: " } else { "" };
        for line in dns::undo(&api, &db, dry_run).map_err(|why| failed("down", why))? {
            let _ = writeln!(out, "DNS: {would}{line}");
        }
    }
    Ok(Done { code: 0, changed: !dry_run })
}

/// `moi devbox update`: the newest release of devbox (or `release`), checked, installed and set up
/// by its own `up`, the one before put back if that fails. What runs on the host changes, so the
/// records follow an update and a roll-back alike.
pub fn update(
    cx: &Cx<'_>,
    release: Option<String>,
    (dry_run, yes, json): (bool, bool, bool),
    out: &mut dyn Write,
) -> Result<Done, Error> {
    let system = DevboxHost(cx.host.as_ref());
    let options = UpdateOptions { paths: Paths::from_env(&system), release, dry_run };
    if !yes && !dry_run {
        let plan = UpdateOptions { dry_run: true, ..options.clone() };
        let checking =
            crate::ui::current().task("Checking for a new release").explain("Asking GitHub for devbox's releases");
        let report = setup::update::update(&system, &plan);
        drop(checking);
        let report = report.map_err(|e| failed("update", e))?;
        if report.outcome == UpdateOutcome::UpToDate {
            let _ = write!(out, "{}", shown(&report, json));
            return Ok(Done { code: 0, changed: false });
        }
        let _ = write!(
            out,
            "{}",
            render::human(&report).replace("Nothing was changed: run it without --dry-run to update.\n", "")
        );
        if !cx.agreed("Update devbox? [y/N] ") {
            let _ = writeln!(out, "Nothing was changed.");
            return Ok(Done { code: 0, changed: false });
        }
    }
    let task = crate::ui::current()
        .task("Updating devbox")
        .explain("Download, check, install, restart the gateway and set up again; any failure goes back to the release before")
        .expect(Duration::from_secs(60));
    let report = setup::update::update(&system, &options);
    task.end(report.as_ref().is_ok_and(|report| report.ok()), "went back to the release before");
    let report = report.map_err(|e| failed("update", e))?;
    let _ = write!(out, "{}", shown(&report, json));
    let changed = matches!(report.outcome, UpdateOutcome::Updated | UpdateOutcome::RolledBack);
    Ok(Done { code: u8::from(!report.ok()), changed })
}

fn shown(report: &impl render::Report, json: bool) -> String {
    if json { render::json(report) } else { render::human(report) }
}

pub fn status(host: &dyn Host, json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(host);
    let report =
        setup::status(&system, &StatusOptions { paths: Paths::from_env(&system) }).map_err(|e| failed("status", e))?;
    let _ = write!(out, "{}", shown(&report, json));
    Ok(Done { code: 0, changed: false })
}

pub fn doctor(host: &dyn Host, json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(host);
    let report = setup::doctor(&system, &StatusOptions { paths: Paths::from_env(&system) });
    let _ = write!(out, "{}", shown(&report, json));
    Ok(Done { code: u8::from(!report.ok()), changed: false })
}

/// What `moi devbox ntfy` is asked to do.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Ntfy {
    Show,
    Test,
    Rotate,
}

/// `moi devbox ntfy show|test|rotate`: where pushes to the owner's phone go. A new topic changes a
/// file of devbox's identity, so the records follow `rotate`.
pub fn ntfy(host: &dyn Host, what: Ntfy, json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(host);
    let options = NtfyOptions { paths: Paths::from_env(&system) };
    let report = match what {
        Ntfy::Show => setup::phone::show(&system, &options),
        Ntfy::Test => {
            let _sending = crate::ui::current().task("Sending a test push");
            setup::phone::test(&system, &options)
        }
        Ntfy::Rotate => setup::phone::rotate(&system, &options),
    }
    .map_err(|e| failed("ntfy", e))?;
    let _ = write!(out, "{}", shown(&report, json));
    Ok(Done { code: 0, changed: what == Ntfy::Rotate })
}

/// What `moi devbox ssh keys` is asked to do.
#[derive(Debug, Clone, Copy)]
pub enum KeyChange<'a> {
    List,
    /// A public key line or a file that holds one, and the computer's name.
    Add {
        key: &'a str,
        name: Option<&'a str>,
    },
    /// A name or a fingerprint.
    Remove(&'a str),
    /// The phone, by a one-time link: the name its key gets.
    Pair(&'a str),
}

/// `moi devbox ssh keys [add|pair|remove]`: the computers that may log in to the VM through the
/// gateway's SSH server. A key added or removed changes who has access, so the records follow.
pub fn ssh_keys(host: &dyn Host, change: &KeyChange<'_>, json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(host);
    let options = setup::ssh::SshOptions { paths: Paths::from_env(&system) };
    let (text, changed) = match *change {
        KeyChange::List => (setup::ssh::keys(&system, &options).map(|report| shown(&report, json)), false),
        KeyChange::Add { key, name } => {
            (setup::ssh::add_key(&system, &options, key, name).map(|report| shown(&report, json)), true)
        }
        KeyChange::Remove(which) => {
            (setup::ssh::remove_key(&system, &options, which).map(|report| shown(&report, json)), true)
        }
        KeyChange::Pair(name) => return ssh_pair(host, name, json, out),
    };
    let _ = write!(out, "{}", text.map_err(|e| failed("ssh", e))?);
    Ok(Done { code: 0, changed })
}

/// `moi devbox ssh connect`: the block to paste on a computer, which pins the gateway's host key and
/// writes `Host <name>` into its `~/.ssh/config`. It changes nothing here.
pub fn ssh_connect(host: &dyn Host, (name, port): (&str, u16), json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(host);
    let options = setup::ssh::SshOptions { paths: Paths::from_env(&system) };
    let report = setup::ssh::connect(&system, &options, Some(name), Some(port)).map_err(|e| failed("ssh", e))?;
    let _ = write!(out, "{}", shown(&report, json));
    Ok(Done { code: 0, changed: false })
}

/// `moi devbox ssh keys pair`: a one-time link (and its QR code) where the phone pastes its key,
/// shown at once; then the wait for the key, which is let in as `add` lets one in, so the records
/// follow.
fn ssh_pair(host: &dyn Host, name: &str, json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(host);
    let options = setup::ssh::SshOptions { paths: Paths::from_env(&system) };
    let link = setup::ssh::pair(&system, &options, name).map_err(|e| failed("ssh", e))?;
    let _ = write!(out, "{}", shown(&link, json));
    let _ = out.flush();
    let waiting = crate::ui::current()
        .task("Waiting for the phone")
        .explain("Scan the code or open the link on the phone; this ends by itself once Rex's key arrives");
    let report = setup::ssh::pair_wait(&system, &options, &link);
    waiting.end(report.is_ok(), "no key came");
    let report = report.map_err(|e| failed("ssh", e))?;
    let _ = write!(out, "{}", shown(&report, json));
    Ok(Done { code: 0, changed: true })
}

/// `moi devbox ssh status`.
pub fn ssh_status(host: &dyn Host, json: bool, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(host);
    let options = setup::ssh::SshOptions { paths: Paths::from_env(&system) };
    let report = setup::ssh::status(&system, &options).map_err(|e| failed("ssh", e))?;
    let _ = write!(out, "{}", shown(&report, json));
    Ok(Done { code: 0, changed: false })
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

/// `moi devbox password wake`.
pub fn password(cx: &Cx<'_>, file: Option<&PathBuf>, out: &mut dyn Write) -> Result<Done, Error> {
    let system = DevboxHost(cx.host.as_ref());
    let new = cx
        .password(file, "The new password that wakes the VM", true)
        .map_err(|why| failed("password", why))?
        .unwrap_or_else(|| SecretString::new(""));
    let options = PasswordOptions { paths: Paths::from_env(&system), kind: PasswordKind::Wake, new };
    let report = setup::password(&system, &options).map_err(|e| failed("password", e))?;
    let _ = write!(out, "{}", render::human(&report));
    Ok(Done { code: 0, changed: true })
}

/// The devbox status as data, for the parts of moi that describe the server. `None` when devbox
/// is not set up or cannot be asked.
pub fn status_value(host: &dyn Host) -> Option<serde_json::Value> {
    let system = DevboxHost(host);
    setup::status(&system, &StatusOptions { paths: Paths::from_env(&system) }).ok().map(|report| report.0)
}

/// What a rebuild does (ARCHITECTURE.md § devbox): `up` from the restored `/etc/devbox`, with no question asked
/// — the configuration says what the VM is, the secrets hold the password hashes. `adopt` when the
/// instance is there already. Returns devbox's own account of it, and its health afterwards.
pub fn rebuild(
    host: &Arc<dyn Host>,
    config: &Config,
    state: &StateDir,
    adopt: bool,
    dry_run: bool,
) -> Result<(String, Option<String>), String> {
    let system = DevboxHost(host.as_ref());
    let manager: Option<Arc<dyn Manager>> = config.firewall.manage.then(|| {
        Arc::new(MoiFirewall { host: Arc::clone(host), config: config.clone(), state: state.clone(), apply: false })
            as Arc<dyn Manager>
    });
    let options = UpOptions {
        paths: Paths::from_env(&system),
        adopt,
        firewall_manager: manager,
        dry_run,
        ..UpOptions::default()
    };
    let report = setup::up(&system, &options, &mut Yes).map_err(|e| e.to_string())?;
    let text = if dry_run { render::human(&report) } else { render::outcome(&report) };
    let health = if dry_run {
        None
    } else {
        status_value(host.as_ref()).and_then(|s| s["gateway"]["health"].as_str().map(str::to_string))
    };
    Ok((text, health))
}
