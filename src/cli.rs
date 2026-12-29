//! Command-line interface: argument definitions and dispatch.
//!
//! `src/main.rs` only calls [`run`].
//!
//! Output contract: results on stdout (human text, or one JSON document with `--json` that always has
//! an `ok` field), diagnostics and log lines on stderr, exit codes as in `error`.

mod app;
pub use app::{AppCommand, TerminalCommand};

use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;

use clap::{Args, Parser, Subcommand};
use serde_json::json;

use crate::config::{Dur, Paths};
use crate::error::Error;
use crate::host::{Cmd, FixtureHost, Host, RealHost};
use crate::log::{Level, Logger};
use crate::redact::Masker;
use crate::state::StateDir;
use crate::state::history::{self, History};

/// moi — run a Linux server from one binary.
#[derive(Debug, Parser)]
#[command(name = "moi", version = crate::VERSION_LONG, about, long_about = None, propagate_version = true, disable_help_subcommand = true)]
pub struct Cli {
    /// Config file
    #[arg(long, global = true, env = "MOI_CONFIG", default_value = "/etc/moi/moi.toml")]
    pub config: PathBuf,

    /// Secrets file [default: secrets.toml next to the config file]
    #[arg(long, global = true, env = "MOI_SECRETS")]
    pub secrets: Option<PathBuf>,

    /// Machine-readable JSON output where supported
    #[arg(long, global = true)]
    pub json: bool,

    /// Only print warnings and errors
    #[arg(long, short, global = true)]
    pub quiet: bool,

    #[command(subcommand)]
    pub command: Command,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Discover the server, write config, install the service, take the first snapshot
    Init(InitArgs),
    /// Capture the full server state into the versioned state dir
    Snapshot(SnapshotArgs),
    /// Every change moi made (what, before → after, why, the copy and the undo) and the snapshots
    Log {
        /// Only the entries that mention this (a name, a container, a monitor), from all that are kept
        what: Option<String>,
        /// Number of entries
        #[arg(short = 'n', default_value_t = 40)]
        count: usize,
        /// Only one kind of entry
        #[arg(long, value_enum)]
        only: Option<LogKind>,
    },
    /// What moi kept before it removed or replaced something, and emptying it for good
    Archive {
        #[command(subcommand)]
        action: Option<ArchiveCommand>,
    },
    /// Undo a change moi made, by the code its undo names (without one: what can be undone)
    Undo {
        /// The code `moi log` and the change's undo name
        code: Option<String>,
        /// Do it without asking (without a terminal, nothing is undone unless this is given)
        #[arg(long)]
        yes: bool,
    },
    /// Show what changed in a snapshot (default: the latest)
    Diff {
        /// Revision (git syntax, e.g. HEAD~3)
        #[arg(default_value = "HEAD")]
        rev: String,
        /// Show secret values instead of masking them (root only)
        #[arg(long)]
        show_secrets: bool,
    },
    /// Regenerate CONTEXT.md for AI assistants, or share it with an expiring link
    Context {
        #[command(subcommand)]
        action: Option<ContextCommand>,
    },
    /// Edit your notes merged into CONTEXT.md
    Notes,
    /// Find what is not backed up, not restorable, lost on reboot, or on the wrong disk
    Audit {
        /// Take a path in /etc (and what is under it) out of the backup again
        #[arg(long, value_name = "PATH")]
        forget: Option<String>,
    },
    /// Show what is left over that is nobody's and how it goes, and remove it now after a yes
    Clean {
        /// Remove only this one, as the list names it, without asking: naming it is the answer
        #[arg(long, value_name = "WHAT")]
        only: Option<String>,
    },
    /// Keep something that is left over as yours: the cleanup leaves it from then on
    Keep {
        /// Its path, its unit or its container, as `moi clean` lists it; or key:<name>, a key into the devbox
        #[arg(required_unless_present = "list", conflicts_with = "list")]
        name: Option<String>,
        /// What you kept
        #[arg(long)]
        list: bool,
    },
    /// The data that can be had again: list it, declare a path, keep one in the backup, take either back
    Data {
        #[command(subcommand)]
        action: Option<DataCommand>,
    },
    /// Your apps, everything that has a name: whether each is up, its last day, its version; restart, stop
    /// or start one
    Apps {
        /// Only the apps that are in this state: up, down, starting, updating, stopped, unwatched, asleep
        #[arg(long, value_name = "STATE")]
        only: Option<String>,
        #[command(subcommand)]
        action: Option<app::AppsCommand>,
    },
    /// What of this server is reached from outside: public names, open ports, the firewall's rules
    Exposure,
    /// The server's memory, processor, heat, swap and disks, now and over the last day
    Metrics,
    /// AdGuard Home, as moi reads it
    #[command(subcommand)]
    Adguard(app::AdguardCommand),
    /// moi's app on your phone and in your browser: who is signed in and what rings (`moi init app`)
    #[command(subcommand)]
    App(app::AppCommand),
    /// The shell of moi's app (run by systemd as the server's user)
    #[command(subcommand, hide = true)]
    Terminal(app::TerminalCommand),
    /// Run health checks
    Check(CheckArgs),
    /// Uptime Kuma monitors
    #[command(subcommand)]
    Monitors(MonitorsCommand),
    /// Back up databases and identity data locally and off-site
    Backup(BackupArgs),
    /// Install the newest release of moi: the daemon, the app and the connector start again on it, and the
    /// release before comes back by itself if they are not well. moi does this each night by itself. (The
    /// images of your containers are `moi updates`.)
    Update {
        /// This release instead of the newest; also an older one, to go back to it
        #[arg(long, value_name = "VERSION", conflicts_with = "auto")]
        release: Option<String>,
        /// Say what would be done, and change nothing
        #[arg(long, conflicts_with = "auto")]
        dry_run: bool,
        /// Ask nothing: install it
        #[arg(long, conflicts_with = "auto")]
        yes: bool,
        /// Whether moi updates itself each night, between 04:00 and 05:00 [default: on]
        #[arg(long, value_name = "on|off", value_parser = ["on", "off"])]
        auto: Option<String>,
        /// Tell the monitor how the last update went
        #[arg(long, hide = true, conflicts_with_all = ["auto", "release", "dry_run", "yes"])]
        report: bool,
    },
    /// The images of your containers: which ones moi keeps up to date, and what is newer. moi updates
    /// each night, after the backup: it copies what an app keeps, waits until the app is well on its
    /// new image, and puts everything back if it is not
    Updates {
        #[command(subcommand)]
        action: Option<UpdatesCommand>,
    },
    /// Upload the encrypted state bundle off-site
    Push {
        /// Push even if nothing changed
        #[arg(long)]
        force: bool,
    },
    /// Download the latest state bundle (on a new machine)
    Pull {
        /// restic repository URL (default: from config)
        #[arg(long)]
        repository: Option<String>,
    },
    /// Rebuild this machine from a state bundle and the data backup
    Restore(RestoreArgs),
    /// Check that everything that should run, runs (also after every boot)
    Verify,
    /// The stacks moi brings up after a boot: list them, take one off or put one back
    Boot {
        #[command(subcommand)]
        action: Option<BootCommand>,
    },
    /// Print what you must keep outside the server to rebuild it
    RecoveryCard,
    /// Host firewall rules managed by moi
    #[command(subcommand)]
    Firewall(FirewallCommand),
    /// Configuration
    #[command(subcommand)]
    Config(ConfigCommand),
    /// Set, list and unset secrets in secrets.toml without editing it
    #[command(subcommand)]
    Secret(SecretCommand),
    /// Daemon status, last results and next scheduled jobs
    Status,
    /// What this system is, and which parts of moi work on it; offers to install what is missing
    Doctor {
        /// Fix what loses nothing and needs no decision at once (what a part in use lacks, moi's
        /// service, SELinux labels on moi's files), and ask before the rest
        #[arg(long)]
        fix: bool,
    },
    /// Run the daemon (used by moi.service)
    Daemon,
    /// Remove moi, then ask about each thing it made outside itself, and whether its history and archive go too
    Uninstall,
    /// SSH to this server itself from anywhere, through a tunnel (keys for the devbox: `moi devbox ssh`)
    #[command(subcommand)]
    Ssh(SshCommand),
    /// What moi has at Cloudflare: the tunnel, its rules, records, applications and policies
    #[command(subcommand)]
    Cloudflare(CloudflareCommand),
    /// Names for the apps: one on the LAN for every container with a page, public ones by `route add`
    #[command(subcommand)]
    Route(RouteCommand),
    /// The certificate for the names that are answered at home: what there is, or a new one now
    #[command(subcommand)]
    Certificate(CertificateCommand),
    /// Set up and run a devbox (devbox's own commands, with moi's firewall and records)
    #[command(subcommand)]
    Devbox(DevboxCommand),
    /// moi's connector for Claude and ChatGPT: what a session may run, and its grants
    #[command(subcommand)]
    Mcp(McpCommand),
    /// Print a shell completion script (bash, zsh, fish)
    Completions { shell: clap_complete::Shell },
    /// How the server is, at a glance: what `moi` shows without a command
    #[command(hide = true)]
    Screen,
    /// Print the man page (roff)
    #[command(hide = true)]
    Man,
}

/// `devbox`'s host commands, with its flags, defaults and help (`--json` is moi's global flag):
/// `tests/suite/devbox.rs` (`moi_devbox_is_devbox`) holds the two together.
#[derive(Debug, Subcommand)]
pub enum DevboxCommand {
    /// Set up or rebuild everything on this server
    Up(Box<DevboxUpArgs>),
    /// Remove what `devbox up` set up on this server; the devbox's VM stays unless you ask for it to go
    Down {
        /// Show what would be removed and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Do not ask: remove it, and keep the devbox's VM
        #[arg(long)]
        yes: bool,
    },
    /// Install the newest release of devbox, set it up, and go back if that fails
    Update {
        /// Install this release (a tag such as v1.3.0) instead of the newest, or go back to it
        #[arg(long, value_name = "TAG")]
        release: Option<String>,
        /// Show what would be done and change nothing
        #[arg(long)]
        dry_run: bool,
        /// Do not ask before updating
        #[arg(long)]
        yes: bool,
    },
    /// Show the devbox, gateway, routing and health on one screen
    Status {
        /// Show instead what the gateway decided about sleep and waking in the last 24 hours,
        /// with the reason for each
        #[arg(long)]
        why: bool,
        /// With --why: every decision of the last 24 hours, not only the latest
        #[arg(long, requires = "why")]
        all: bool,
    },
    /// Put the devbox to sleep now, its memory saved; it wakes from DevRex or a terminal
    Sleep {
        /// Do not ask when an agent is at work or a program runs: sleep anyway
        #[arg(long, conflicts_with = "if_idle")]
        yes: bool,
        /// Sleep only when nothing would stop an idle sleep
        #[arg(long)]
        if_idle: bool,
    },
    /// Wake the devbox now, from the memory it saved when it went to sleep
    Wake,
    /// Run every check and print the fix for each failure
    Doctor {
        /// Then fix what devbox can: at once what loses nothing and needs no decision, and the
        /// rest after a question each; then check again
        #[arg(long)]
        fix: bool,
    },
    /// Give the link that makes a passkey, which signs you in to DevRex; once, for 10 minutes
    Passkey,
    /// The computers that may `ssh devbox`, and how SSH stands: SSH to the devbox (this server itself: `moi ssh`)
    #[command(subcommand)]
    Ssh(DevboxSshCommand),
    /// What devbox kept before it removed or replaced something, and emptying it
    Archive {
        #[command(subcommand)]
        action: Option<ArchiveCommand>,
    },
    /// Show every change devbox made here, with what made it and why
    Log {
        /// Only the changes that say this word
        word: Option<String>,
    },
}

impl DevboxCommand {
    /// The command's name, as devbox's `commands::HOST_COMMANDS` names it.
    pub fn name(&self) -> &'static str {
        match self {
            DevboxCommand::Up(_) => "up",
            DevboxCommand::Down { .. } => "down",
            DevboxCommand::Update { .. } => "update",
            DevboxCommand::Status { .. } => "status",
            DevboxCommand::Sleep { .. } => "sleep",
            DevboxCommand::Wake => "wake",
            DevboxCommand::Doctor { .. } => "doctor",
            DevboxCommand::Passkey => "passkey",
            DevboxCommand::Ssh(_) => "ssh",
            DevboxCommand::Archive { .. } => "archive",
            DevboxCommand::Log { .. } => "log",
        }
    }
}

/// `archive clean`, for `moi archive` and `moi devbox archive` alike: the same flags as devbox's.
#[derive(Subcommand, Debug, Clone)]
pub enum ArchiveCommand {
    /// Remove what it holds for good, once you type delete
    Clean {
        /// Only what was kept longer ago than this: 30d, 12h, 2w
        #[arg(long, value_name = "AGE", value_parser = archive_age)]
        older_than: Option<u64>,
        /// Show what would go, and remove nothing
        #[arg(long)]
        dry_run: bool,
    },
}

/// `--older-than`'s value, in seconds: devbox's reading of an age.
fn archive_age(text: &str) -> Result<u64, String> {
    devbox_core::archive::age(text)
        .ok_or_else(|| format!("{text} is not an age: a number of hours, days or weeks, as 12h, 30d or 2w"))
}

impl ArchiveCommand {
    /// What devbox's `archive` command is asked to do.
    fn devbox(action: Option<&Self>) -> devbox_core::commands::Archive {
        match action {
            None => devbox_core::commands::Archive::List,
            Some(Self::Clean { older_than, dry_run }) => {
                devbox_core::commands::Archive::Clean(devbox_core::archive::Clean {
                    older_than: *older_than,
                    dry_run: *dry_run,
                })
            }
        }
    }
}

#[derive(Debug, Subcommand)]
pub enum DevboxSshCommand {
    /// List the keys that are let in, add one or remove one
    Keys {
        #[command(subcommand)]
        action: Option<DevboxKeysAction>,
    },
    /// The SSH host, the gateway's host key and whether the devbox lets the gateway in
    Status,
    /// Lift the gateway's SSH ban of an address (`moi devbox status` lists the banned ones)
    Unban {
        /// The address, like 203.0.113.7
        address: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum DevboxKeysAction {
    /// Let a key in: a public key line, a file that holds one, or - to read it from standard input
    Add {
        /// The key, the file, or - for standard input
        #[arg(allow_hyphen_values = true)]
        key: String,
        /// The computer's name [default: the key's comment]
        #[arg(long)]
        name: Option<String>,
    },
    /// Take a key away, by its name or its fingerprint
    Remove {
        /// The name or the fingerprint
        which: String,
    },
}

#[derive(Debug, Clone, Copy, clap::ValueEnum)]
pub enum DevboxTokenSource {
    Gh,
    Env,
}

/// The flags of `devbox up`, but for `--firewall` and `--kuma-monitor`: the firewall is always moi's
/// here, and so is the health monitor (`[devbox] monitor`).
#[allow(clippy::struct_excessive_bools)] // one for each switch of `devbox up`
#[derive(Debug, Args)]
pub struct DevboxUpArgs {
    /// The domain: DevRex is at dev.<domain>, the editor at code.<domain>, SSH at devbox.<domain>
    #[arg(long)]
    pub domain: Option<String>,
    /// DevRex's host, when it is not dev.<domain>
    #[arg(long, value_name = "HOST")]
    pub dev_host: Option<String>,
    /// The editor's host, when it is not code.<domain>
    #[arg(long, value_name = "HOST")]
    pub code_host: Option<String>,
    /// The SSH host, when it is not devbox.<domain>
    #[arg(long, value_name = "HOST")]
    pub ssh_host: Option<String>,
    /// The Incus instance [default: devbox]
    #[arg(long, value_name = "NAME")]
    pub instance: Option<String>,
    /// The devbox's vCPUs, of a new one or the one that is there [default: 3]
    #[arg(long)]
    pub cpu: Option<u32>,
    /// The devbox's memory, of a new one or the one that is there [default: 5GiB]
    #[arg(long)]
    pub memory: Option<String>,
    /// The devbox's disk, of a new one or the one that is there: a size, never smaller than it is,
    /// or auto, with which this server's disk is 85% full when the devbox's is [default: 60GiB]
    #[arg(long)]
    pub disk: Option<String>,
    /// Restart the devbox now for another size, instead of giving it at its next sleep
    #[arg(long)]
    pub now: bool,
    /// Image of a new devbox's VM [default: images:ubuntu/26.04/cloud]
    #[arg(long)]
    pub image: Option<String>,
    /// The user in the devbox [default: the user who ran sudo]
    #[arg(long)]
    pub user: Option<String>,
    /// Your dotfiles repository, cloned into the devbox and applied
    #[arg(long, value_name = "GIT URL")]
    pub dotfiles: Option<String>,
    /// Idle time before the devbox sleeps (the default is devbox's own, `devbox_core::config::SLEEP_IDLE`)
    #[arg(long, value_name = "DURATION", help = format!("Idle time before the devbox sleeps [default: {}]", devbox_core::config::SLEEP_IDLE))]
    pub idle: Option<String>,
    /// Agents not to install (claude, codex, opencode; `none` installs all three again)
    #[arg(long, value_name = "AGENTS", value_delimiter = ',')]
    pub no_agents: Vec<String>,
    /// The Docker network Traefik is on [default: the bridge network found on its container]
    #[arg(long, value_name = "NAME")]
    pub traefik_network: Option<String>,
    /// An Uptime Kuma push monitor's URL, which every update reports to [default: moi's "Devbox Updates" monitor]
    #[arg(long, value_name = "URL")]
    pub kuma_updates_url: Option<String>,
    /// Give the devbox this server's GitHub token: from gh, or from the environment
    #[arg(long, value_name = "SOURCE")]
    pub github_token_from: Option<DevboxTokenSource>,
    /// SSH public keys for a new devbox's user [default: the keys you log in with]
    #[arg(long, value_name = "FILE")]
    pub ssh_keys: Option<PathBuf>,
    /// A directory with devbox built for the devbox, instead of a release
    #[arg(long, value_name = "DIR")]
    pub binaries: Option<PathBuf>,
    /// Leave a sleeping devbox asleep when all it lacks is this server's new release; the gateway brings that in
    /// when it next wakes (what `devbox update` runs)
    #[arg(long, hide = true)]
    pub keep_asleep: bool,
    /// The release to install, on this server when it has none and in the devbox [default: the newest final
    /// release]
    #[arg(long, value_name = "TAG")]
    pub release: Option<String>,
    /// Stop when devbox is not installed on this server, instead of installing a release
    #[arg(long)]
    pub no_install: bool,
    /// Install the metrics agent (Beszel's) in the devbox for a hub: the hub's public key, one `ssh-ed25519 …` line
    #[arg(long, value_name = "PUBLIC KEY", conflicts_with = "no_metrics")]
    pub metrics_key: Option<String>,
    /// Remove the metrics agent from the devbox
    #[arg(long)]
    pub no_metrics: bool,
    /// The port the gateway's SSH server listens on [default: 2222]
    #[arg(long, value_name = "PORT")]
    pub ssh_port: Option<u16>,
    /// The port the gateway's HTTP listener takes [default: 8080]
    #[arg(long, value_name = "PORT")]
    pub http_port: Option<u16>,
    /// Remove what closed terminals in the devbox left, automatically [default: as it is; on for a new devbox]
    #[arg(long, value_name = "on|off", value_parser = ["on", "off"])]
    pub cleanup: Option<String>,
    /// Open port 22 on the router through UPnP, where the router offers it, without asking
    #[arg(long, conflicts_with = "no_router_port")]
    pub router_port: bool,
    /// Never open the router's port: forwarding it stays with you
    #[arg(long)]
    pub no_router_port: bool,
    /// Show what would change and change nothing
    #[arg(long)]
    pub dry_run: bool,
    /// Do not ask before applying
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Subcommand)]
pub enum RouteCommand {
    /// Give an app a name on the internet under your domain at Cloudflare (photos.example.com): a DNS
    /// record and this server's tunnel at Cloudflare, a sign-in in front of it if only you may open
    /// it, the route in your reverse proxy, and a monitor. Shows the plan and asks before anything
    /// changes; what a flag leaves out is asked at a terminal
    Add(Box<RouteAddArgs>),
    /// Every name, at home and public, and why a container has none
    List {
        /// Also the containers on whose ports no web page was found
        #[arg(long)]
        all: bool,
    },
    /// Change a name: a public one's name, port, sign-in or paths; a name at home's first part or
    /// port, switched off or on, shown on Homepage or not
    Edit(Box<RouteEditArgs>),
    /// Take a public name away at once: its route in the proxy first (nothing reaches the app
    /// through it from then on), then its DNS record and sign-in at Cloudflare, and its monitor
    Remove {
        /// The public name
        name: String,
    },
    /// Follow a name from the internet (or the home network) to its container, step by step, and say
    /// where it stops; changes nothing
    Test {
        /// The name
        name: String,
    },
    /// moi's own reverse proxy, for a server that has none: Traefik, on ports 80 and 443
    #[command(subcommand)]
    Proxy(RouteProxyCommand),
}

#[derive(Debug, Subcommand)]
pub enum UpdatesCommand {
    /// Keep these containers up to date
    Watch {
        /// The containers, as `moi updates` lists them
        #[arg(required = true)]
        containers: Vec<String>,
    },
    /// Update these no more
    Unwatch {
        /// The containers, as `moi updates` lists them
        #[arg(required = true)]
        containers: Vec<String>,
    },
    /// Look and update now, as each night
    Now {
        /// Only this container; without one, every container moi keeps up to date
        container: Option<String>,
    },
    /// Take a newer release that moi does not take by itself: one your compose file pins, a new major
    /// version. Asks first
    Bump {
        /// The container
        container: String,
        /// The tag to go to; default: the newest release
        #[arg(long, value_name = "TAG")]
        to: Option<String>,
        /// Ask nothing: update it
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum RouteProxyCommand {
    /// Install Traefik as this server's reverse proxy, where none runs and nothing else has ports 80
    /// and 443, and write every name into it
    Install {
        /// Ask nothing: install it
        #[arg(long)]
        yes: bool,
    },
    /// Take the Traefik moi installed away. moi remembers every name and writes it into the next
    /// reverse proxy that runs here, moi's own or another's
    Remove {
        /// Ask nothing: remove it
        #[arg(long)]
        yes: bool,
    },
}

/// What a public name is like; what is left out is asked at a terminal.
#[derive(Debug, Args)]
pub struct RouteSettings {
    /// Its public name: a word (`photos` becomes photos.<your domain>) or the whole name; default:
    /// the app's usual name
    #[arg(long, value_name = "NAME")]
    pub name: Option<String>,
    /// The port of the app's web page inside its container, when moi found none or another; default:
    /// the port where moi found a web page
    #[arg(long, value_name = "PORT")]
    pub port: Option<u16>,
    /// Who may open it. `me`: only you; Cloudflare asks for a sign-in (a code e-mailed to you) before
    /// anyone reaches the app. `anyone`: everybody on the internet; only the app's own login protects
    /// it. Default: me
    #[arg(long, value_enum)]
    pub who: Option<crate::routes::Who>,
    /// With `--who me`: your e-mail address, the only one the sign-in lets in; Cloudflare sends the
    /// codes there. Asked once, then remembered
    #[arg(long, value_name = "ADDRESS")]
    pub email: Option<String>,
    /// The path Uptime Kuma's monitor opens to see whether the app is well (like /health); with
    /// `--who me` it is open to everybody so that the monitor reaches it. `none` for none; default: the
    /// app's known one
    #[arg(long, value_name = "PATH")]
    pub health: Option<String>,
    /// With `--who me`: paths that phone apps or other servers must reach without the sign-in (like
    /// /api/), commas or spaces between; each, and everything below it, is open to everybody.
    /// `none` for none; default: what the app is known to need
    #[arg(long, value_name = "PATHS")]
    pub public: Option<String>,
    /// Paths the proxy refuses through this public name, however they are spelled (like /admin);
    /// at home they still work. Commas or spaces between, `none` for none
    #[arg(long, value_name = "PATHS")]
    pub block: Option<String>,
    /// The only paths this public name lets through; every other is refused. `/` alone is the first
    /// page and nothing below it. Commas or spaces between, `none` for every path
    #[arg(long, value_name = "PATHS")]
    pub only: Option<String>,
    /// A word the page at the health path must hold for the monitor to say the app is well
    #[arg(long, value_name = "WORD")]
    pub keyword: Option<String>,
    /// How the public name is reached from your home network. `direct`: AdGuard Home answers it with
    /// this server's own address, and the proxy gets a certificate from Let's Encrypt for it, so
    /// nothing goes through Cloudflare at home. `cloudflare`: through Cloudflare, as from anywhere
    #[arg(long, value_name = "HOW", value_parser = ["direct", "cloudflare"])]
    pub at_home: Option<String>,
    /// Whether the monitor sends the key the app publishes to every browser (an anon or publishable key),
    /// read from the app each time and never kept by moi. `publishable`: it does, at the app's health
    /// path for that key; `none`: it sends no key. A secret key is never sent
    #[arg(long, value_name = "KEY", value_parser = ["publishable", "none"])]
    pub health_key: Option<String>,
    /// Ask nothing: what no flag says takes its default, and the plan is made without asking. It never
    /// answers whether something moi did not make (a route, a record, a sign-in) is replaced: then
    /// nothing is made
    #[arg(long)]
    pub yes: bool,
}

#[derive(Debug, Args)]
pub struct RouteAddArgs {
    /// The container whose app gets the name (`moi route list --all` shows them); asked for when
    /// left out
    pub container: Option<String>,
    #[command(flatten)]
    pub settings: RouteSettings,
    /// For an app that serves video (a media server), which Cloudflare's terms do not let through
    /// its network on the free plan: `public` makes the name all the same, `home` keeps the app at home
    /// only. Default: home
    #[arg(long, value_enum)]
    pub video: Option<crate::routes::public::Video>,
    /// Your domain at Cloudflare (example.com) for this name, when moi does not know it yet
    /// (`moi init domain` sets it for good)
    #[arg(long, value_name = "DOMAIN")]
    pub domain: Option<String>,
}

#[derive(Debug, Args)]
pub struct RouteEditArgs {
    /// The name as `moi route list` shows it; for a name at home, its first part or the container
    /// do too
    pub route: String,
    #[command(flatten)]
    pub settings: RouteSettings,
    /// A name at home: answer it again (after `--off`)
    #[arg(long, conflicts_with = "off")]
    pub on: bool,
    /// A name at home: stop answering it; its route goes from the proxy, and the daemon does not
    /// make it again until `--on`
    #[arg(long)]
    pub off: bool,
    /// A name at home: whether Homepage shows a card for it. `no`: its card goes and moi makes none
    /// again; `yes`: moi makes it again
    #[arg(long, value_name = "yes|no", value_parser = ["yes", "no"])]
    pub homepage: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum CertificateCommand {
    /// The names it is for, until when it holds, and why the last try failed
    Status,
    /// Ask Let's Encrypt for it now, whatever its dates say
    Renew,
    /// What the ACME client calls for the proof in DNS
    #[command(hide = true)]
    Dns {
        /// `present` or `cleanup`
        action: String,
        /// The record's name
        name: String,
        /// The record's value: random text, which may begin with a dash
        #[arg(allow_hyphen_values = true)]
        value: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum CloudflareCommand {
    /// Every piece moi has there, what is wrong with it, and what the API token lacks
    Status,
    /// Make moi's own R2 buckets, for the backups and for `moi context share`, and guard the free limits
    R2 {
        /// Back up off this server to R2 (without it, asked at a terminal)
        #[arg(long)]
        backup: bool,
        /// Share context through R2 (without it, asked at a terminal)
        #[arg(long)]
        context: bool,
        /// The name of the backups' bucket (default: moi-<server>-backup)
        #[arg(long, value_name = "NAME")]
        backup_bucket: Option<String>,
        /// The name of the bucket for context shares (default: moi-<server>-context)
        #[arg(long, value_name = "NAME")]
        context_bucket: Option<String>,
        /// A file with the buckets' Access Key ID on its first line and the Secret Access Key on its second
        #[arg(long, value_name = "FILE")]
        keys_from: Option<PathBuf>,
        /// Ask nothing: what has no flag is a no, and a bucket moi did not make is kept
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum SshCommand {
    /// Make this server's tunnel, the sign-in in front of the name, its rule and record (idempotent)
    Up {
        /// The public host name that answers SSH (default: `[ssh] hostname`, else `ssh.<your domain>`)
        #[arg(long)]
        hostname: Option<String>,
        /// Print the plan without changing anything
        #[arg(long)]
        dry_run: bool,
        /// Don't ask before applying the plan
        #[arg(long)]
        yes: bool,
        /// Who logs in over SSH (default: `[ssh] user`, else who ran it through sudo)
        #[arg(long)]
        user: Option<String>,
        /// Password logins off once a key can log in (the default)
        #[arg(long, overrides_with = "passwords")]
        keys_only: bool,
        /// Password logins stay as they are
        #[arg(long)]
        passwords: bool,
        /// Used by moi itself: apply the way in into this record (the unit behind the rollback timer)
        #[arg(long, hide = true, value_name = "DIR")]
        inner: Option<PathBuf>,
    },
    /// Connector, rule, record, the look from outside, keys
    Status,
    /// Print the one command to run on a computer
    Connect,
    /// Allow a computer's key to log in
    Authorize {
        /// The public key line, or a file that holds it
        key: String,
        /// A name for the key (its comment)
        #[arg(long)]
        name: Option<String>,
    },
    /// Keep a change made over the tunnel
    Confirm,
    /// Remove what `up` made, at Cloudflare and here; nothing is put back
    Down {
        /// Print what would be removed without changing anything
        #[arg(long)]
        dry_run: bool,
        /// Used by moi itself: undo this record (the rollback timer)
        #[arg(long, hide = true, value_name = "DIR")]
        rollback: Option<PathBuf>,
    },
}

/// The completion script for a shell, as packages install it.
pub fn completions(shell: clap_complete::Shell) -> String {
    use clap::CommandFactory;
    let mut out = Vec::new();
    clap_complete::generate(shell, &mut Cli::command(), "moi", &mut out);
    String::from_utf8_lossy(&out).into_owned()
}

/// `moi(1)`.
pub fn man_page() -> String {
    use clap::CommandFactory;
    let mut out = Vec::new();
    // the version line would change the page with every build
    let command = Cli::command().version(env!("CARGO_PKG_VERSION")).long_version(None::<&str>);
    let _ = clap_mangen::Man::new(command).render(&mut out);
    String::from_utf8_lossy(&out).into_owned()
}

#[derive(Debug, Args)]
pub struct InitArgs {
    /// Set up only these groups, asking again about what is already set: server, network, domain, r2,
    /// backup, monitors, adguard, homepage, beszel, login, app, mcp, cleanup; without any, everything missing
    #[arg(value_name = "GROUP")]
    pub groups: Vec<String>,
    /// Print what was found and the configuration; write nothing
    #[arg(long)]
    pub dry_run: bool,
    /// Ask nothing: every question takes its default, and what has none is left open
    #[arg(long)]
    pub yes: bool,
    /// At the start, every line of what each group holds, not one line for each
    #[arg(long)]
    pub verbose: bool,
    /// The Docker network the proxy and the containers with a web page share (made if it is not there)
    #[arg(long, value_name = "NAME")]
    pub network: Option<String>,
    /// Install moi's own reverse proxy (Traefik, on ports 80 and 443) where none runs on this server
    #[arg(long, conflicts_with = "no_proxy")]
    pub proxy: bool,
    /// No reverse proxy of moi's: none is installed, and moi does not ask again
    #[arg(long)]
    pub no_proxy: bool,
    /// Switch backups on, with the nightly archive in this directory
    #[arg(long, value_name = "DIR")]
    pub backup_dir: Option<String>,
    /// Show moi's screen at login, in place of the system's text
    #[arg(long)]
    pub login_screen: bool,
    /// Leave moi's daemon stopped where it is stopped (init says what stays undone)
    #[arg(long)]
    pub no_start: bool,
    /// What names on the home network end in (`home`, `lan`, `internal`, …); asked when left out
    #[arg(long, value_name = "WORD")]
    pub ending: Option<String>,
    /// Your domain at Cloudflare for public names (`none`: no public names); asked when left out
    #[arg(long, value_name = "DOMAIN")]
    pub domain: Option<String>,
    /// Ask again whether moi's catch-all record at Cloudflare takes the place of the one you said stays yours
    #[arg(long)]
    pub ask_catch_all: bool,
    #[command(flatten)]
    pub alerts: crate::init::monitors::Answers,
    #[command(flatten)]
    pub homepage: crate::init::homepage::Answers,
    #[command(flatten)]
    pub app: crate::init::app::Answers,
    #[command(flatten)]
    pub beszel: crate::init::beszel::Answers,
    #[command(flatten)]
    pub adguard: crate::init::adguard::Answers,
}

#[derive(Debug, Args)]
pub struct SnapshotArgs {
    /// Push the state bundle afterwards (if changed)
    #[arg(long)]
    pub push: bool,
    /// Override the state directory
    #[arg(long)]
    pub state: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub struct CheckArgs {
    /// Only this check (resources, storage, services, or a custom check name)
    pub name: Option<String>,
    /// Push results to Uptime Kuma (manual runs never push otherwise)
    #[arg(long)]
    pub push: bool,
    /// storage only: make the disks' current SMART counters their new baseline and acknowledge a failed
    /// self-test (every disk, or the one named by device or serial number)
    #[arg(long, value_name = "DISK", num_args = 0..=1, default_missing_value = "", conflicts_with = "push")]
    pub ack: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum ContextCommand {
    /// Upload CONTEXT.md to the private share bucket and print an expiring link (the first time, asks for
    /// the bucket and sets it up)
    Share {
        /// Link lifetime such as 30m or 2h (default from config, capped at context.share.max_ttl)
        #[arg(long)]
        ttl: Option<Dur>,
        /// Delete every shared copy now (links stop working immediately)
        #[arg(long, conflicts_with_all = ["ttl", "list"])]
        revoke: bool,
        /// List active shares and their expiry
        #[arg(long, conflicts_with = "ttl")]
        list: bool,
    },
}

#[derive(Debug, Subcommand)]
pub enum MonitorsCommand {
    /// Make moi's monitors, put them right and clean them up; ask about monitors in their way
    Sync {
        /// Print what a sync would do and ask, without logging in (reads kuma.db)
        #[arg(long)]
        dry_run: bool,
    },
    /// List monitors and whose each is
    List,
    /// Send a test through every place moi's alerts go
    Test,
    /// Stop watching an app: its monitor is paused until you resume it, and nothing rings
    Pause {
        /// The app, as `moi apps` lists it
        app: String,
    },
    /// Watch an app again
    Resume {
        /// The app, as `moi apps` lists it
        app: String,
    },
    /// Keep your phone quiet about an app that is down; it still shows as down
    Mute {
        /// The app, as `moi apps` lists it
        app: String,
        /// How long: 1h, morning (until 08:00) or up (until it is up again)
        #[arg(long, value_enum, default_value = "1h")]
        r#for: app::MuteFor,
    },
    /// Let your phone ring for an app again
    Unmute {
        /// The app, as `moi apps` lists it
        app: String,
    },
    /// Take over a monitor of moi's: moi stops changing it
    Manual {
        /// The monitor's name in Uptime Kuma, or its id
        name: String,
    },
    /// Give a monitor you took over, or kept, back to moi
    Managed {
        /// The monitor's name in Uptime Kuma, or its id
        name: String,
    },
    /// Give one of moi's monitors your own name, in place (its history stays); moi keeps it
    Rename {
        /// The monitor's name in Uptime Kuma, its id, or what it is for (a container, a public name)
        monitor: String,
        /// The name it is to have
        #[arg(required_unless_present = "default")]
        name: Option<String>,
        /// Give it moi's own name again
        #[arg(long, conflicts_with = "name")]
        default: bool,
    },
}

/// What `moi log --only` leaves.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum LogKind {
    /// What moi changed
    Changes,
    /// What the snapshots found changed on the server
    Snapshots,
    /// What devbox changed by itself
    Devbox,
}

#[derive(Debug, Args)]
pub struct BackupArgs {
    /// Show what would be backed up (paths, dumps, sizes, why) and run every guard, without writing
    #[arg(long)]
    pub dry_run: bool,
    /// Restore-test the latest backup into throwaway containers
    #[arg(long)]
    pub drill: bool,
    /// The backups that were made: size, time, the copy off this server, and what each restore test brought back
    #[arg(long, conflicts_with_all = ["dry_run", "drill"])]
    pub history: bool,
}

#[derive(Debug, Args)]
pub struct RestoreArgs {
    /// Extracted bundle directory (from `moi pull`)
    #[arg(long)]
    pub bundle: Option<PathBuf>,
    /// Print every action without changing anything
    #[arg(long)]
    pub dry_run: bool,
    /// Only these phases (comma separated)
    #[arg(long, value_delimiter = ',')]
    pub only: Vec<String>,
    /// Start at this phase
    #[arg(long)]
    pub from: Option<String>,
    /// Skip these phases (comma separated)
    #[arg(long, value_delimiter = ',')]
    pub skip: Vec<String>,
    /// Don't ask before each phase (never skips disk-format or firewall confirmations)
    #[arg(long)]
    pub yes: bool,
    /// List the phases
    #[arg(long)]
    pub list: bool,
    /// Restore the data from this restic snapshot instead of the latest one
    #[arg(long, value_name = "ID")]
    pub snapshot: Option<String>,
    /// Put back what this phase replaced, from its .pre-moi copies, and undo what else it did
    #[arg(long, value_name = "PHASE", conflicts_with_all = ["only", "from", "skip", "list", "snapshot", "dry_run"])]
    pub undo: Option<String>,
}

#[derive(Debug, Subcommand)]
pub enum FirewallCommand {
    /// Apply the managed chains (auto-rollback when run over SSH)
    Apply,
    /// Show the difference between live and configured rules
    Diff,
    /// Put back the rules a `moi firewall apply` replaced (the saving its change in `moi log` names)
    Restore {
        /// The saving, as `moi log` names it: 2026-11-26T170000Z
        saving: String,
    },
    /// Show which firewall is in charge, what moi opened in it, and the state of moi's own chains
    Status,
    /// Let a port in, in the firewall that is in charge (firewalld, ufw or moi's rules file)
    Open {
        /// The port, with its protocol when it is not TCP: 8080, 8080/tcp, 53/udp
        port: String,
        /// Only from this network (CIDR), instead of from anywhere
        #[arg(long, value_name = "NETWORK")]
        from: Option<String>,
    },
    /// Stop letting in a port that `moi firewall open` opened; no other port is ever closed
    Close {
        /// The port, as it was opened
        port: String,
        /// The network it was opened for
        #[arg(long, value_name = "NETWORK")]
        from: Option<String>,
    },
}

#[derive(Debug, Subcommand)]
pub enum BootCommand {
    /// Take a stack off what moi brings up after a boot
    Remove {
        /// The stack's directory, as `moi boot` lists it
        dir: String,
    },
    /// Put a stack back on what moi brings up after a boot
    Add {
        /// The directory of the stack's compose file
        dir: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum DataCommand {
    /// Declare a path data that can be had again: never backed up, never a gap, never cleaned up
    Fungible {
        /// The directory
        path: String,
        /// Why it can be had again, shown wherever the path is
        #[arg(long, value_name = "REASON")]
        why: Option<String>,
    },
    /// Keep a path in the backup, from the next one on
    Keep {
        /// The directory
        path: String,
    },
    /// Take a path out of the backup, or out of the data that can be had again
    Forget {
        /// The directory
        path: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum SecretCommand {
    /// Store a secret: asked for without echo, or from --stdin or --from-file
    Set {
        /// Secret name (letters, digits and _), as in "secret:NAME"
        name: String,
        /// Read the value from one line of standard input
        #[arg(long, conflicts_with = "from_file")]
        stdin: bool,
        /// Read the value from a file (a trailing newline is dropped)
        #[arg(long, value_name = "PATH")]
        from_file: Option<PathBuf>,
    },
    /// List the secrets and the settings that use them (never their values)
    List,
    /// Show a secret's value: at the server's terminal only (or in moi's app, after your passkey)
    Show {
        /// The name, as `moi secret list` has it
        name: String,
    },
    /// Remove a secret
    Unset {
        /// Secret name
        name: String,
    },
}

#[derive(Debug, Subcommand)]
pub enum McpCommand {
    /// Every command and what it is to a session: read, write, waits for you, or not offered
    Commands,
    /// Who holds which grant, and the windows open
    Grants,
    /// End a grant: its next call is refused, a running exec command stopped
    Revoke {
        /// The grant's id, from `moi mcp grants`
        grant: String,
    },
    /// A one-time link that makes a passkey for moi's app, for a new device or when every one is lost
    Passkey,
    /// Set or change the moi PIN, for devices where no passkey works
    Pin,
}

#[derive(Debug, Subcommand)]
pub enum ConfigCommand {
    /// Validate config and secrets, print the effective config (secrets masked)
    Check,
    /// Print the path of the config and secrets files
    Path,
}

/// `moi mcp commands`: the table of `mcp::tiers`.
fn mcp_commands(cli: &Cli, out: &mut dyn Write) -> Result<(), Error> {
    let rows = crate::mcp::commands();
    if cli.json {
        writeln!(out, "{}", json!({ "ok": true, "commands": rows }))?;
        return Ok(());
    }
    let width = rows.iter().filter_map(|r| r["command"].as_str()).map(str::len).max().unwrap_or(0);
    for r in &rows {
        let command = r["command"].as_str().unwrap_or_default();
        let tier = r["tier"].as_str().unwrap_or_default();
        let why = r["why"].as_str().map(|w| format!(": {w}")).unwrap_or_default();
        writeln!(out, "{command:width$}  {tier}{why}")?;
    }
    Ok(())
}

fn mcp(cli: &Cli, command: &McpCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::mcp::{auth, store};
    let paths = cli.paths();
    let loaded = crate::config::load(host.as_ref(), &paths)?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let s = store::Store::new(&db);
    let now = store::now(host.as_ref());
    match command {
        McpCommand::Grants => {
            let grants = s.grants(now)?;
            let windows = s.windows(now)?;
            if cli.json {
                writeln!(out, "{}", json!({ "ok": true, "grants": grants, "windows": windows }))?;
                return Ok(());
            }
            if grants.is_empty() {
                writeln!(out, "No grant: nobody may use moi through its connector.")?;
            }
            for g in &grants {
                let days = (g.until - now) / 86_400;
                writeln!(out, "{}  {}  {}, {} days left  ({})", g.id, g.name, g.level.name(), days, g.app)?;
                for w in windows.iter().filter(|w| w.grant == g.id) {
                    writeln!(out, "    a {} window, {} left", w.kind, crate::mcp::words::left(w.until - now))?;
                }
            }
            Ok(())
        }
        McpCommand::Revoke { grant } => {
            if s.end_grant(grant, now)? {
                writeln!(out, "Ended: its next call is refused.")?;
                Ok(())
            } else {
                Err(Error::Usage(format!("no grant {grant} is live: `moi mcp grants` lists them")))
            }
        }
        McpCommand::Passkey => {
            let name = crate::mcp::app::hostname(&loaded)
                .ok_or_else(|| Error::Usage("moi's app has no name: `moi init app` gives it one".into()))?;
            let link = format!("https://{name}/setup/{}", auth::setup_link(host.as_ref(), &db).map_err(Error::Usage)?);
            writeln!(out, "Open this on the device to add, within 15 minutes; it works once:\n\n  {link}\n")?;
            // for a phone's camera, where somebody looks at it
            if host.at_terminal()
                && let Some(code) = crate::qr::encode(&link)
            {
                writeln!(out, "{}", crate::qr::drawn(&code))?;
            }
            Ok(())
        }
        McpCommand::Pin => {
            if !host.at_terminal() {
                return Err(Error::Usage("the PIN is typed at a terminal: run `moi mcp pin` there".into()));
            }
            let question = crate::talk::Question::secret("Your moi PIN", "PIN", "the PIN stays as it is.").now(
                "moi's pages ask for it only on a device where no passkey works: 6 digits; 5 wrong tries lock it for 15 minutes.",
            );
            let Some(first) = crate::talk::ask_line(host.as_ref(), &question) else { return Ok(()) };
            let again = crate::talk::Question::secret("The same PIN again", "PIN", "the PIN stays as it is.");
            let Some(second) = crate::talk::ask_line(host.as_ref(), &again) else { return Ok(()) };
            if first != second {
                return Err(Error::Usage("the two PINs are not the same: nothing changed".into()));
            }
            auth::set_pin(host.as_ref(), &db, first.trim()).map_err(Error::Usage)?;
            writeln!(out, "The moi PIN is set.")?;
            Ok(())
        }
        McpCommand::Commands => Ok(()),
    }
}

/// Parse arguments and run the command. Returns the process exit code.
///
/// A command that needs root, started by another user, is started again through sudo
/// ([`crate::elevate`]); this process then only waits for it and passes its exit code on.
pub fn run() -> ExitCode {
    let cli = command_line(std::env::args_os().collect()).unwrap_or_else(|e| e.exit());
    let ui = install_terminal(&cli);
    let stdout = std::io::stdout();
    let mut locked = stdout.lock();
    let mut out =
        if cli.json || !cli.command.reports() { ui.out(&mut locked) } else { ui.out_highlighted(&mut locked) };
    let result = select_host().and_then(|host| match elevate(&cli, host.as_ref())? {
        crate::elevate::Decision::Run => {
            let activity = cli.command.activity().map(|(title, why)| ui.command(title, why));
            let done = execute(&cli, host, &mut out);
            if let Some(activity) = activity {
                activity.finish(done.is_ok() || matches!(done, Err(Error::ProblemsFound)));
            }
            done.map(|()| ExitCode::SUCCESS)
        }
        crate::elevate::Decision::Sudo(cmd) => {
            let code = host.run_interactive(&cmd).map_err(|e| Error::host("cannot start sudo", e))?;
            Ok(ExitCode::from(u8::try_from(code).unwrap_or(2)))
        }
    });
    match result {
        Ok(code) => code,
        Err(e) => {
            report_error(&cli, &e, &mut out);
            ExitCode::from(e.exit_code())
        }
    }
}

/// The command line; without a command it is the screen. Help is asked for as devbox's is
/// ([`devbox_core::help`]): with `--help`, and `help` is no command.
fn command_line(mut args: Vec<std::ffi::OsString>) -> Result<Cli, clap::Error> {
    use clap::error::ErrorKind;
    use clap::{CommandFactory, FromArgMatches};
    let given = |args: &[std::ffi::OsString]| {
        devbox_core::help::parse(&Cli::command(), args.to_vec()).and_then(|given| Cli::from_arg_matches(&given))
    };
    given(&args).or_else(|e| {
        if !matches!(e.kind(), ErrorKind::MissingSubcommand | ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand) {
            return Err(e);
        }
        // `moi devbox` lacks one too: there `screen` is none, and the first error stands
        args.push("screen".into());
        given(&args).map_err(|_| e)
    })
}

/// The terminal this process prints on ([`crate::ui`]): colour on stdout when it is a terminal, the
/// live region (spinners, bars, the time left) on stderr when that is one. `--quiet`, `MOI_PLAIN`,
/// `NO_COLOR`, `TERM=dumb`, `CI` or a pipe turn parts off; output for programs never changes. Like
/// [`select_host`], this reads the process environment directly.
fn install_terminal(cli: &Cli) -> &'static crate::ui::Ui {
    use std::io::IsTerminal;
    let width = rustix::termios::tcgetwinsize(std::io::stderr()).ok().map(|size| usize::from(size.ws_col));
    let mut style = crate::ui::Style::detect(
        "moi",
        &|name| std::env::var(name).ok(),
        std::io::stdout().is_terminal(),
        std::io::stderr().is_terminal(),
        width.filter(|width| *width > 0),
    );
    // the daemon's stderr is the journal's, and --quiet asks for nothing but problems
    if cli.quiet || matches!(cli.command, Command::Daemon) {
        style.live = false;
    }
    crate::ui::install(crate::ui::Ui::new(style, Box::new(std::io::stderr())));
    // the width is asked at every redraw: a phone turned or a window resized is drawn at its new width
    crate::ui::current()
        .measure(|| rustix::termios::tcgetwinsize(std::io::stderr()).ok().map(|size| usize::from(size.ws_col)));
    crate::ui::current()
}

impl Command {
    /// The command as the user types it, for the record of what it changed: `moi init`, `moi
    /// monitors sync`.
    pub fn label(&self) -> String {
        let debug = format!("{self:?}");
        let mut words = Vec::new();
        let mut rest = debug.as_str();
        while words.len() < 2 {
            let end = rest.find(|c: char| !c.is_alphanumeric()).unwrap_or(rest.len());
            let word = &rest[..end];
            // `InitArgs { … }` holds flags, not a subcommand
            if word.is_empty() || !word.starts_with(|c: char| c.is_uppercase()) || word.ends_with("Args") {
                break;
            }
            let mut kebab = String::new();
            for (n, c) in word.chars().enumerate() {
                if c.is_uppercase() && n > 0 {
                    kebab.push('-');
                }
                kebab.push(c.to_ascii_lowercase());
            }
            words.push(kebab);
            match rest[end..].strip_prefix('(') {
                Some(next) => rest = next,
                None => break,
            }
        }
        format!("moi {}", words.join(" "))
    }

    /// The command as one activity on a terminal: what it is doing and why it takes a while, shown when
    /// it runs for more than a moment, with how long it took at the end. `None` for a command that is
    /// instant, keeps the terminal for itself (an editor, the daemon, stdin) or prints data.
    fn activity(&self) -> Option<(&'static str, Option<&'static str>)> {
        Some(match self {
            Command::Init(args) if args.dry_run => (
                "Discovering this server",
                Some("Reading disks, mounts, Docker, Traefik and the firewall; nothing is changed"),
            ),
            Command::Init(_) => (
                "Setting moi up on this server",
                Some("Writing the configuration from what runs here, then the first snapshot and the service"),
            ),
            Command::Snapshot(_) => (
                "Taking a snapshot of the server",
                Some("Recording packages, units, Docker, files, disks and the network into the versioned state"),
            ),
            Command::Audit { .. } => ("Auditing what is backed up, restorable and kept across reboots", None),
            Command::Context { action: None } => {
                ("Writing CONTEXT.md", Some("Describing what this server runs, for AI assistants"))
            }
            Command::Context { action: Some(_) } => ("Working on the share link", None),
            Command::Check(_) => ("Running health checks", None),
            Command::Monitors(MonitorsCommand::Test) => (
                "Sending a test alert",
                Some("Uptime Kuma sends one through every place moi's alerts go, and waits for each to be taken"),
            ),
            // a list reads what is there: it shows no spinner
            Command::Monitors(MonitorsCommand::List) => return None,
            Command::Monitors(MonitorsCommand::Mute { .. } | MonitorsCommand::Unmute { .. }) => return None,
            Command::Monitors(MonitorsCommand::Pause { .. } | MonitorsCommand::Resume { .. }) => {
                ("Changing the monitor", Some("Talking to Uptime Kuma"))
            }
            Command::Monitors(MonitorsCommand::Rename { .. }) => {
                ("Renaming the monitor", Some("Changing its name in Uptime Kuma, in place: its history stays"))
            }
            Command::Monitors(_) => (
                "Syncing Uptime Kuma monitors",
                Some("Talking to Uptime Kuma: adopting the monitors that exist and creating the ones that are missing"),
            ),
            Command::Backup(args) if args.dry_run => ("Planning the backup", Some("Measuring what would be backed up")),
            Command::Backup(args) if args.drill => {
                ("Restoring the latest backup into a scratch directory", Some("Proving the backup can be restored"))
            }
            Command::Backup(_) => ("Backing up", None),
            Command::Update { auto: Some(_), .. } | Command::Update { report: true, .. } => return None,
            Command::Update { .. } => (
                "Updating moi",
                Some("The newest release is downloaded, checked and tried; then moi starts again on it"),
            ),
            Command::Updates { action: Some(UpdatesCommand::Watch { .. } | UpdatesCommand::Unwatch { .. }) } => {
                return None;
            }
            Command::Updates { action: Some(_) } => (
                "Updating containers",
                Some(
                    "Their registries are asked; an app that has something newer stops for a copy, starts on the new image and is waited for",
                ),
            ),
            Command::Apps { action: Some(app::AppsCommand::Show { .. }), .. } => {
                ("Looking at the app", Some("Its containers, what they use and the last day of their logs are read"))
            }
            Command::Apps { action: Some(app::AppsCommand::Stop { .. }), .. } => ("Stopping the app", None),
            Command::Apps { action: Some(_), .. } => {
                ("Starting the app", Some("Its containers start, and its own health check is waited for"))
            }
            Command::Exposure => {
                ("Looking at what is open", Some("The names, the ports that listen and the firewall's rules are read"))
            }
            Command::Updates { action: None } => {
                ("Looking at the images of your containers", Some("Each one's registry is asked what it has now"))
            }
            Command::Push { .. } => ("Uploading the encrypted state bundle", None),
            Command::Pull { .. } => ("Downloading the state bundle", None),
            Command::Restore(_) => ("Restoring this server", None),
            Command::Verify => ("Verifying that the rebuild survived the reboot", None),
            Command::Firewall(_) => ("Working on the firewall", None),
            Command::Config(ConfigCommand::Check) => ("Checking the configuration and secrets", None),
            Command::Uninstall => ("Uninstalling moi", None),
            Command::Ssh(SshCommand::Up { .. }) => (
                "Setting up SSH from anywhere",
                Some(
                    "Making this server's tunnel at Cloudflare, connecting it, and putting a sign-in, a rule and a record on the name",
                ),
            ),
            Command::Certificate(CertificateCommand::Renew) => (
                "Asking Let's Encrypt for the certificate",
                Some("A record at Cloudflare proves the names are yours; Let's Encrypt waits until its servers see it"),
            ),
            Command::Certificate(_) => return None,
            Command::Cloudflare(CloudflareCommand::R2 { .. }) => ("Setting up moi's R2 buckets", None),
            Command::Cloudflare(_) => ("Looking at what moi has at Cloudflare", None),
            Command::Route(RouteCommand::Add(_) | RouteCommand::Edit(_)) => (
                "Working on a name",
                Some("Asking Cloudflare and the proxy, then the sign-in first and the route in the proxy last"),
            ),
            Command::Route(RouteCommand::Remove { .. }) => ("Taking a public name away", None),
            Command::Route(RouteCommand::Test { .. }) => (
                "Following the name to its container",
                Some("DNS, Cloudflare, the tunnel, Access, the proxy, the container"),
            ),
            Command::Route(RouteCommand::Proxy(RouteProxyCommand::Install { .. })) => {
                ("Installing a reverse proxy", Some("Docker loads Traefik's image, and every name is written into it"))
            }
            Command::Route(RouteCommand::Proxy(RouteProxyCommand::Remove { .. })) => {
                ("Taking moi's reverse proxy away", None)
            }
            Command::Route(RouteCommand::List { .. }) => ("Looking at the names", None),
            Command::Ssh(_) => ("Working on SSH to this server", None),
            // devbox's own titles for its commands (`commands::HOST_COMMANDS`); `ssh` reads keys from
            // stdin, `sleep`, `pair` and `password` ask: those have none
            Command::Devbox(command) => devbox_core::commands::host_command(command.name())?.activity?,
            // the rest are instant, interactive or data
            Command::Log { .. }
            | Command::Undo { .. }
            | Command::Archive { .. }
            | Command::Diff { .. }
            | Command::Notes
            | Command::RecoveryCard
            | Command::Config(_)
            | Command::Secret(_)
            | Command::Boot { .. }
            | Command::Status
            | Command::Doctor { .. }
            | Command::Clean { .. }
            | Command::Metrics
            | Command::Adguard(_)
            | Command::App(_)
            | Command::Terminal(_)
            | Command::Apps { action: None, .. }
            | Command::Keep { .. }
            | Command::Data { .. }
            | Command::Daemon
            | Command::Completions { .. }
            | Command::Mcp(_)
            | Command::Screen
            | Command::Man => return None,
        })
    }

    /// Whether what it prints is a report for people, which gets colour on a terminal; not for data
    /// (a diff, the history, a script, the config as moi reads it).
    fn reports(&self) -> bool {
        !matches!(
            self,
            Command::Log { .. }
                | Command::Archive { action: None }
                | Command::Diff { .. }
                | Command::RecoveryCard
                | Command::Config(_)
                | Command::Completions { .. }
                | Command::Mcp(McpCommand::Commands | McpCommand::Grants)
                | Command::App(_)
                | Command::Terminal(_)
                | Command::Screen
                | Command::Man
                | Command::Daemon
        )
    }
}

/// The process's own facts [`crate::elevate::decide`] needs: this binary, the arguments as given, and
/// the names of the variables set (part of argument parsing: see [`select_host`]).
fn elevate(cli: &Cli, host: &dyn Host) -> Result<crate::elevate::Decision, Error> {
    let exe = std::env::current_exe().map_err(|e| Error::host("cannot find moi's own binary", e))?;
    let args: Vec<String> = std::env::args_os().skip(1).map(|a| a.to_string_lossy().into_owned()).collect();
    let env: Vec<String> = std::env::vars_os().filter_map(|(name, _)| name.into_string().ok()).collect();
    crate::elevate::decide(host, cli, &exe, &args, &env)
}

/// The machine to act on: the real one, or — when `MOI_ROOT` names a fixture directory
/// (`tests/fixtures/hosts/<name>`) — a fake one that never runs a command or touches the real system.
/// Its writes go to `MOI_ROOT_OVERLAY` if set and are refused otherwise.
///
/// This, [`elevate`] and argument parsing are the only places that read the process environment directly;
/// everything after goes through the host.
fn select_host() -> Result<Arc<dyn Host>, Error> {
    let Some(root) = std::env::var_os("MOI_ROOT") else { return Ok(Arc::new(RealHost::new())) };
    let root = PathBuf::from(root);
    let ctx = |e| Error::host(format!("MOI_ROOT={}", root.display()), e);
    let mut host = FixtureHost::open(&root).map_err(ctx)?;
    if let Some(overlay) = std::env::var_os("MOI_ROOT_OVERLAY") {
        host = host.with_overlay(Path::new(&overlay)).map_err(ctx)?;
    }
    let passed = |name: &str| name.starts_with("MOI_") || name == "EDITOR" || name == "VISUAL";
    for (name, value) in std::env::vars().filter(|(name, _)| passed(name)) {
        host.set_env(&name, &value);
    }
    Ok(Arc::new(host))
}

/// The words of a command as an undo text writes it: split at spaces, a "quoted" or 'quoted' part
/// one word, as a shell takes it (devbox quotes a key line with single quotes); a quote of the other
/// kind inside one is a letter, and so is a character after a backslash outside them.
pub fn split_words(text: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut word = String::new();
    let mut quoted: Option<char> = None;
    let mut chars = text.chars();
    while let Some(c) = chars.next() {
        match c {
            // outside quotes a backslash makes the next character a letter (`'Ada'\''s'` is Ada's)
            '\\' if quoted.is_none() => word.extend(chars.next()),
            '"' | '\'' if quoted.is_none() => quoted = Some(c),
            c if quoted == Some(c) => quoted = None,
            ' ' if quoted.is_none() => {
                if !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
            }
            _ => word.push(c),
        }
    }
    if !word.is_empty() {
        words.push(word);
    }
    words
}

/// Whether moi's command line takes these words (after `moi`): what `moi --help` knows.
///
/// # Errors
/// clap's own words for what is wrong.
pub fn parses(words: &[String]) -> Result<(), String> {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    parse(&words).map(|_| ())
}

/// `moi undo`: what can be undone, or one change undone (ARCHITECTURE.md § How moi talks).
/// `moi archive` and `moi archive clean`.
/// `moi update`: moi itself (ARCHITECTURE.md § Distribution, moi updates itself).
fn update(
    cli: &Cli,
    ask: &crate::update::Ask,
    auto: Option<&str>,
    report: bool,
    host: &Arc<dyn Host>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    use crate::update::{self, Outcome};
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    if report {
        update::push(host, &loaded);
        return Ok(());
    }
    if let Some(auto) = auto {
        let said = update::auto(host.as_ref(), &loaded, auto == "on")?;
        if cli.json {
            print_json(out, &json!({ "ok": true, "auto": auto == "on" }));
        } else {
            let _ = writeln!(out, "{said}");
        }
        keep_changes(cli, host.as_ref(), &format!("moi update --auto {auto}"), out);
        return Ok(());
    }
    let went = update::run(host, &loaded, ask)?;
    if matches!(went.outcome, Outcome::Failed | Outcome::Unknown) {
        return Err(Error::Usage(went.message));
    }
    if cli.json {
        let mut doc = json!(went);
        doc["ok"] = json!(went.ok());
        print_json(out, &doc);
    } else {
        let _ = writeln!(out, "{}.", loaded.masker.mask(&went.message));
    }
    if went.outcome == Outcome::PutBack { Err(Error::ProblemsFound) } else { Ok(()) }
}

/// `moi updates`: the list, what is on it, and an update by hand (ARCHITECTURE.md § Updates).
fn updates(cli: &Cli, action: Option<&UpdatesCommand>, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::updates::{self, Kept};
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let cx = crate::routes::Cx { host: &host, loaded: &loaded, state: &state, db: &db };
    let docker = crate::docker::Docker::new(Arc::clone(&host));
    let mut ones = updates::list(&host, &docker, &loaded.config).map_err(Error::Usage)?;
    updates::seed(&cx, &mut ones);
    let find = |name: &str| {
        updates::named(&ones, name).cloned().ok_or_else(|| {
            Error::Usage(format!(
                "no container here is called {name}, so nothing was changed: `moi updates` lists them"
            ))
        })
    };
    match action {
        None => {
            let kept = Kept::load(&db);
            let stale: Vec<&updates::One> = ones
                .iter()
                .filter(|one| one.not.is_none() && !updates::fresh(host.as_ref(), &kept, &one.key))
                .collect();
            let kept = updates::look(&host, &docker, &loaded.config, &db, &stale);
            if cli.json {
                print_json(out, &updates::json(&ones, &kept));
            } else {
                let _ = write!(out, "{}", loaded.masker.mask(&updates::render(&host, &loaded.config, &ones, &kept)));
            }
            Ok(())
        }
        Some(UpdatesCommand::Watch { containers } | UpdatesCommand::Unwatch { containers }) => {
            let on = matches!(action, Some(UpdatesCommand::Watch { .. }));
            // every name first: a wrong one changes nothing
            let mut wanted = Vec::new();
            for name in containers {
                let one = find(name)?;
                if let (true, Some(why)) = (on, &one.not) {
                    return Err(Error::Usage(format!(
                        "moi cannot keep {} up to date, so nothing was changed: {why}",
                        one.container
                    )));
                }
                wanted.push(one);
            }
            let there = &loaded.config.updates.watch;
            for one in wanted.iter().filter(|one| (there.contains(&one.key) || one.watched) == on) {
                let is = if on { "kept up to date by moi" } else { "not updated by moi" };
                let _ = writeln!(out, "{} is {is} already: nothing was changed.", one.container);
            }
            let why =
                if on { "you asked for it (`moi updates watch`)" } else { "you asked for it (`moi updates unwatch`)" };
            updates::watch(&cx, &wanted.iter().collect::<Vec<_>>(), on, why).map_err(Error::Usage)?;
            Ok(())
        }
        Some(UpdatesCommand::Now { container }) => {
            let only = container.as_deref().map(find).transpose()?;
            if let Some(why) = only.as_ref().and_then(|one| one.not.as_ref()) {
                return Err(Error::Usage(format!("moi does not update it, so nothing was changed: {why}")));
            }
            let report = updates::run(&cx, &docker, only.as_ref().map(|one| one.key.as_str())).map_err(Error::Usage)?;
            if cli.json {
                let mut doc = json!(report);
                doc["ok"] = json!(report.failed.is_empty());
                print_json(out, &doc);
            } else {
                let lines = report.updated.iter().chain(&report.failed).chain(&report.waiting).chain(&report.unknown);
                for line in lines {
                    let _ = writeln!(out, "{}", loaded.masker.mask(line));
                }
                if report.updated.is_empty() && report.failed.is_empty() {
                    let looked = crate::init::count(report.looked, "app", "apps");
                    let _ = writeln!(out, "{looked} looked at: nothing new to take.");
                }
            }
            if report.failed.is_empty() { Ok(()) } else { Err(Error::ProblemsFound) }
        }
        Some(UpdatesCommand::Bump { container, to, yes }) => {
            let one = find(container)?;
            let said = updates::bump(&cx, &docker, &one, to.as_deref(), *yes).map_err(Error::Usage)?;
            let _ = writeln!(out, "{}", loaded.masker.mask(&said));
            Ok(())
        }
    }
}

fn archive(cli: &Cli, action: Option<&ArchiveCommand>, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    // before moi kept anything there is no state directory, and so nothing in the archive: said, never
    // an error about a database
    if !host.exists(&state.db()) {
        if cli.json {
            print_json(out, &crate::archive::json(&[]));
        } else {
            let _ = writeln!(out, "moi's archive is empty: moi has kept nothing on this server yet.");
        }
        return Ok(());
    }
    let db = state.open_db(host.as_ref())?;
    let entries = crate::archive::entries(host.as_ref(), &state, Some(&db));
    match action {
        None if cli.json => print_json(out, &crate::archive::json(&entries)),
        None => {
            let _ = out.write_all(crate::archive::list(host.as_ref(), &entries).as_bytes());
        }
        Some(ArchiveCommand::Clean { older_than, dry_run }) => {
            let asked = crate::archive::Clean { older_than: *older_than, dry_run: *dry_run };
            crate::archive::clean(host.as_ref(), &db, &entries, asked, out);
            drop(db);
            keep_changes(cli, host.as_ref(), "moi archive clean", out);
        }
    }
    Ok(())
}

fn undo(cli: &Cli, code: Option<&str>, yes: bool, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::undo;
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let db = state.open_db(host.as_ref())?;
    let zone = crate::daemon::zone::load(host.as_ref());
    let when = |time: i64| {
        crate::state::history::display_time_in(
            &zone,
            &crate::host::format_rfc3339(
                std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(time).unwrap_or(0)),
            ),
        )
    };
    let Some(code) = code else {
        let list = undo::list(&db, 40);
        if cli.json {
            print_json(out, &json!({ "ok": true, "undoable": list }));
        } else if list.is_empty() {
            let _ = writeln!(out, "nothing moi changed can be undone by moi: `moi log` shows every change");
        } else {
            for u in &list {
                let done = u.done.map(|d| format!(" (undone {})", when(d))).unwrap_or_default();
                let _ = writeln!(
                    out,
                    "{}  {}  {}, by {}{done}\n          `moi undo {}` {}",
                    u.code,
                    when(u.time),
                    u.what,
                    u.by,
                    u.code,
                    u.does
                );
            }
        }
        return Ok(());
    };
    let Some((action, done)) = undo::stored(&db, code) else {
        return Err(Error::Usage(format!(
            "no change of moi's has the undo code {code}: `moi undo` lists those that have one"
        )));
    };
    if let Some(done) = done {
        return Err(Error::Usage(format!(
            "{code} was undone {}: what that did is in `moi log`, with its own way back",
            when(done)
        )));
    }
    // a copy it needs that `moi archive clean` removed: said, rather than failing on a missing file
    if let Some(why) =
        crate::archive::removed_for(host.as_ref(), &db, &serde_json::to_string(&action).unwrap_or_default())
    {
        return Err(Error::Usage(format!("{code} cannot be undone: {why}")));
    }
    let question = crate::talk::Question::yes_no("Undo a change of moi's", "Undo it?", "nothing changes")
        .now(format!("the change {code} is in force"))
        .yes(format!("moi {}", action.describe()))
        .undo(match action.inverse() {
            Some(back) => format!("`moi undo {}`, which this prints when it is done", undo::code(&back)),
            None => {
                "none needed beyond what this prints when it is done: where there is a way back, it names its command"
                    .to_string()
            }
        });
    let go = yes || crate::talk::ask_yes_no(host.as_ref(), &question, false) == Some(true);
    if !go {
        if host.at_terminal() {
            let _ = writeln!(out, "nothing was undone");
            return Ok(());
        }
        return Err(Error::Usage(format!(
            "nothing was undone: `moi undo {code}` at a terminal asks first, or `moi undo {code} --yes`"
        )));
    }
    let cx = undo::Cx { host: &host, loaded: &loaded, state: &state, db: &db };
    let back = undo::run(&cx, &action).map_err(Error::Usage)?;
    undo::done(&db, code, crate::host::unix_seconds(host.now()));
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("the change {code}"),
            format!("you asked for it with `moi undo {code}`"),
        )
        .before("in force")
        .after(format!("undone: moi {}", action.describe()))
        .undo(
            back.unwrap_or_else(|| "none: this one has no way back of its own; `moi log` shows how it was".to_string()),
        ),
    );
    if cli.json {
        print_json(out, &json!({ "ok": true, "undone": code }));
    }
    Ok(())
}

/// Parse a command line (without the program name). For tests and embedding; `run` is the real entry.
pub fn parse(args: &[&str]) -> Result<Cli, String> {
    command_line(std::iter::once("moi").chain(args.iter().copied()).map(Into::into).collect())
        .map_err(|e| e.to_string())
}

/// Run one parsed command against a host, writing its result to `out`.
pub fn execute(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    execute_by(cli, host, out, &cli.command.label()).0
}

/// [`execute`], with what made its changes named `by` (a session of the connector: `Claude: moi route
/// add`), and the changes it made. On a host that only plans, nothing is stored or summed up.
pub fn execute_by(
    cli: &Cli,
    host: Arc<dyn Host>,
    out: &mut dyn Write,
    by: &str,
) -> (Result<(), Error>, Vec<crate::talk::Change>) {
    let result = {
        // the daemon is no run that ends and then writes its changes down: each of its jobs is one
        let _by = (!matches!(cli.command, Command::Daemon)).then(|| crate::talk::by(by.to_string()));
        // the list of what can be undone changes nothing, and does not wait for a change that runs
        let lists = matches!(cli.command, Command::Undo { code: None, .. });
        let label = if lists { String::new() } else { cli.command.label() };
        let _change = match crate::mcp::lock::take(host.as_ref(), &label, by) {
            Ok(guard) => guard,
            Err(e) => return (Err(e), Vec::new()),
        };
        dispatch(cli, Arc::clone(&host), out)
    };
    let changes = keep_changes(cli, host.as_ref(), by, out);
    (result, changes)
}

/// What the command changed: summed up at the end of its output, grouped by where (not with `--json`,
/// whose document stands alone), and stored for `moi log` where there is a state directory
/// (ARCHITECTURE.md § How moi talks).
fn keep_changes(cli: &Cli, host: &dyn Host, by: &str, out: &mut dyn Write) -> Vec<crate::talk::Change> {
    let changes = crate::undo::taken(host, by);
    if changes.is_empty() || host.planning() {
        return changes;
    }
    if !cli.json {
        let _ = write!(out, "\n{}", crate::talk::summary(&changes, crate::talk::width()));
    }
    let Ok(loaded) = crate::config::load(host, &cli.paths()) else { return changes };
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if state.ensure(host).is_ok()
        && let Ok(db) = state.open_db(host)
        && let Err(e) = crate::talk::store(&db, host.now(), &changes)
    {
        let _ = writeln!(out, "The changes above could not be kept for `moi log`: {e}");
    }
    changes
}

/// `moi devbox up` as another command runs it as one of its steps (`moi init`, turning Beszel on):
/// the same command the user would type, with the same questions.
///
/// # Errors
/// As `moi devbox up`.
pub fn devbox_up(
    host: &Arc<dyn Host>,
    paths: &crate::config::Paths,
    yes: bool,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let mut args = vec![
        "moi".to_string(),
        "--config".to_string(),
        paths.config.display().to_string(),
        "--secrets".to_string(),
        paths.secrets.display().to_string(),
        "devbox".to_string(),
        "up".to_string(),
    ];
    if yes {
        args.push("--yes".to_string());
    }
    let cli = Cli::try_parse_from(args).map_err(|e| Error::Usage(e.to_string()))?;
    dispatch(&cli, Arc::clone(host), out)
}

fn dispatch(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    // a secret moi.toml refers to and nobody entered is asked for by whichever command is run first
    if !cli.json && cli.command.asks_for_missing_secrets() {
        crate::secret::ask_for_missing(host.as_ref(), &cli.paths())?;
    }
    match &cli.command {
        Command::Config(cmd) => config(cli, cmd, host, out),
        Command::Secret(SecretCommand::Show { name }) => app::show(cli, name, &host, out),
        Command::Secret(cmd) => secret(cli, cmd, host, out),
        Command::Boot { action } => boot(cli, action.as_ref(), host, out),
        Command::Snapshot(args) => snapshot(cli, args, host, out),
        Command::Log { what, count, only } => log(cli, what.as_deref(), (*count, *only), host, out),
        Command::Undo { code, yes } => undo(cli, code.as_deref(), *yes, host, out),
        Command::Update { release, dry_run, yes, auto, report } => {
            let ask = crate::update::Ask { release: release.clone(), dry_run: *dry_run, yes: *yes };
            update(cli, &ask, auto.as_deref(), *report, &host, out)
        }
        Command::Updates { action } => updates(cli, action.as_ref(), host, out),
        Command::Archive { action } => archive(cli, action.as_ref(), host, out),
        Command::Diff { rev, show_secrets } => diff(cli, rev, *show_secrets, host, out),
        Command::Notes => notes(cli, host, out),
        Command::Audit { forget: Some(path) } => audit_forget(cli, path, host, out),
        Command::Audit { forget: None } => audit(cli, host, out),
        Command::Clean { only: Some(what) } => clean_one(cli, what, host, out),
        Command::Clean { only: None } => clean(cli, host, out),
        Command::Apps { action: Some(app::AppsCommand::Show { app }), .. } => app::one(cli, app, &host, out),
        Command::Apps { action, only } => app::apps(cli, action.as_ref(), only.as_deref(), &host, out),
        Command::Exposure => exposure(cli, &host, out),
        Command::Metrics => app::metrics(cli, &host, out),
        Command::Adguard(app::AdguardCommand::Status) => app::adguard(cli, &host, out),
        Command::App(action) => app::app(cli, action, &host, out),
        Command::Terminal(app::TerminalCommand::Serve) => app::terminal(&host),
        Command::Keep { name, list } => keep(cli, name.as_deref(), *list, host, out),
        Command::Data { action } => data(cli, action.as_ref(), host, out),
        Command::Context { action: None } => context(cli, host, out),
        Command::Context { action: Some(ContextCommand::Share { ttl, revoke, list }) } => {
            context_share(cli, *ttl, *revoke, *list, host, out)
        }
        Command::Check(args) => check(cli, args, host, out),
        Command::Monitors(MonitorsCommand::Pause { app }) => app::watch(cli, app, false, &host, out),
        Command::Monitors(MonitorsCommand::Resume { app }) => app::watch(cli, app, true, &host, out),
        Command::Monitors(MonitorsCommand::Mute { app, r#for }) => app::mute(cli, app, Some(*r#for), &host, out),
        Command::Monitors(MonitorsCommand::Unmute { app }) => app::mute(cli, app, None, &host, out),
        Command::Monitors(command) => monitors(cli, command, host, out),
        Command::Daemon => {
            let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
            crate::daemon::Daemon::new(host, loaded)?.run()
        }
        Command::Status => status(cli, host, out),
        Command::Doctor { fix } => doctor(cli, *fix, host, out),
        Command::Firewall(command) => firewall(cli, command, host, out),
        Command::Init(args) => init(cli, args, host, out),
        Command::Uninstall => uninstall(cli, host, out),
        Command::Backup(args) => backup(cli, args, host, out),
        Command::Push { force } => push(cli, *force, host, out),
        Command::Pull { repository } => pull(cli, repository.as_deref(), host, out),
        Command::RecoveryCard => {
            let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
            let card = crate::bundle::recovery_card(host.as_ref(), &loaded.config, &cli.paths().config);
            // belt and braces: whatever was assembled goes through the masker that knows every secret
            let card = loaded.masker.mask(&card);
            if cli.json {
                print_json(out, &json!({ "ok": true, "card": card }));
            } else {
                let _ = write!(out, "{card}");
                recovery_values(cli, &loaded, host.as_ref(), out)?;
            }
            Ok(())
        }
        Command::Verify => verify(cli, host, out),
        Command::Ssh(command) => ssh(cli, command, host, out),
        Command::Certificate(command) => certificate(cli, command, host, out),
        Command::Cloudflare(CloudflareCommand::Status) => {
            let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
            let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
            state.ensure(host.as_ref())?;
            let report = crate::cloudflare::keep(&host, &loaded, &state.open_db(host.as_ref())?, false);
            if cli.json {
                print_json(out, &json!({ "ok": report.problems.is_empty(), "cloudflare": report }));
            } else {
                let _ = write!(out, "{}", loaded.masker.mask(&crate::cloudflare::render(&report)));
            }
            if report.problems.is_empty() { Ok(()) } else { Err(Error::ProblemsFound) }
        }
        Command::Cloudflare(CloudflareCommand::R2 {
            backup,
            context,
            backup_bucket,
            context_bucket,
            keys_from,
            yes,
        }) => {
            use crate::cloudflare::r2::setup;
            if cli.json {
                return Err(Error::Usage(
                    "`moi cloudflare r2` asks questions and has no --json: `moi cloudflare status --json` shows the buckets".to_string(),
                ));
            }
            // a flag is a yes; without one the question is asked, and `--yes` makes that a no
            let answers = setup::Answers {
                backup: backup.then_some(true),
                context: context.then_some(true),
                backup_bucket: backup_bucket.clone(),
                context_bucket: context_bucket.clone(),
                keys_from: keys_from.clone(),
                yes: *yes,
                from_init: false,
                repair_context: false,
            };
            setup::group(&host, &cli.paths(), out, &answers).map(|_| ())
        }
        Command::Route(command) => route(cli, command, host, out),
        Command::Devbox(command) => devbox(cli, command, host, out),
        Command::Completions { shell } => {
            let _ = write!(out, "{}", completions(*shell));
            Ok(())
        }
        Command::Screen => screen(cli, host.as_ref(), out),
        Command::Mcp(McpCommand::Commands) => mcp_commands(cli, out),
        Command::Mcp(command) => mcp(cli, command, host, out),
        Command::Man => {
            let _ = write!(out, "{}", man_page());
            Ok(())
        }
        Command::Restore(args) => restore(cli, args, host, out),
    }
}

impl Command {
    /// Whether the command asks for the secrets `moi.toml` refers to that are defined nowhere, before it
    /// loads it. Every command a person runs that needs the configuration does. Not those that look at
    /// the configuration or the secrets themselves, dry runs (they write nothing), what runs without a
    /// person (the daemon, `ssh up`'s unit), and those that work without a configuration or fill it
    /// themselves first (`init`, a rebuild).
    fn asks_for_missing_secrets(&self) -> bool {
        match self {
            Command::Config(_)
            | Command::Secret(_)
            | Command::Daemon
            | Command::Doctor { .. }
            | Command::Init(_)
            | Command::Uninstall
            | Command::Certificate(CertificateCommand::Dns { .. })
            | Command::Pull { .. }
            | Command::Restore(_)
            | Command::Completions { .. }
            | Command::Screen
            | Command::Man
            | Command::Monitors(MonitorsCommand::Sync { dry_run: true, .. })
            | Command::Ssh(
                SshCommand::Up { dry_run: true, .. }
                | SshCommand::Up { inner: Some(_), .. }
                | SshCommand::Down { dry_run: true, .. }
                | SshCommand::Down { rollback: Some(_), .. },
            )
            | Command::Devbox(
                DevboxCommand::Down { dry_run: true, .. } | DevboxCommand::Update { dry_run: true, .. },
            ) => false,
            Command::Devbox(DevboxCommand::Up(args)) => !args.dry_run,
            Command::Backup(args) => !args.dry_run,
            _ => true,
        }
    }
}

impl Cli {
    /// The config and secrets files this invocation uses.
    pub fn paths(&self) -> Paths {
        Paths::new(self.config.clone(), self.secrets.clone())
    }

    /// The logger for this invocation: journal under systemd, stderr otherwise; `--quiet` keeps only
    /// warnings and errors.
    fn logger(&self, host: Arc<dyn Host>) -> Logger {
        let min = if self.quiet { Level::Warning } else { Level::Info };
        Logger::new(host, "moi").with_min_level(min)
    }
}

/// Print a value for `--json`: one pretty-printed document on stdout.
fn print_json(out: &mut dyn Write, value: &serde_json::Value) {
    // A closed pipe (`moi … --json | head`) is not an error worth reporting.
    let _ = writeln!(out, "{}", serde_json::to_string_pretty(value).unwrap_or_default());
}

/// Errors go to stderr for people and, with `--json`, also to stdout as `{"ok": false, "error": …}` so a
/// consumer always gets a document.
fn report_error(cli: &Cli, e: &Error, out: &mut dyn Write) {
    // The command worked and already printed what it found; only the exit code says "problems".
    if matches!(e, Error::ProblemsFound) {
        return;
    }
    let message = match e {
        Error::ConfigInvalid(diagnostics) => {
            for d in diagnostics {
                eprintln!("{d}");
            }
            let n = diagnostics.len();
            format!("configuration is invalid ({n} error{})", if n == 1 { "" } else { "s" })
        }
        other => other.to_string(),
    };
    eprintln!("moi: {message}");
    if cli.json {
        let mut error = json!({ "kind": e.kind(), "message": message, "exit_code": e.exit_code() });
        if let Error::ConfigInvalid(diagnostics) = e {
            error["diagnostics"] = json!(diagnostics);
        }
        print_json(out, &json!({ "ok": false, "error": error }));
    }
}

fn config(cli: &Cli, cmd: &ConfigCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let paths = cli.paths();
    match cmd {
        ConfigCommand::Path => {
            if cli.json {
                print_json(out, &json!({ "ok": true, "config": paths.config, "secrets": paths.secrets }));
            } else {
                let _ = writeln!(out, "config   {}\nsecrets  {}", paths.config.display(), paths.secrets.display());
            }
        }
        ConfigCommand::Check => {
            let loaded = crate::config::load(host.as_ref(), &paths)?;
            let log = cli.logger(host).with_masker(loaded.masker.clone());
            if cli.json {
                print_json(
                    out,
                    &json!({
                        "ok": true,
                        "files": { "config": paths.config, "secrets": paths.secrets },
                        "secrets_resolved": loaded.secrets_resolved,
                        "warnings": loaded.warnings,
                        "config": loaded.effective_json(),
                    }),
                );
            } else {
                let _ = write!(out, "{}", loaded.effective_toml());
            }
            for w in &loaded.warnings {
                log.warn(&w.to_string(), &[]);
            }
            let secrets = match loaded.secrets_resolved {
                0 => "no secrets used".to_string(),
                1 => "1 secret resolved, masked above".to_string(),
                n => format!("{n} secrets resolved, masked above"),
            };
            log.info(&format!("{}: ok ({secrets})", paths.config.display()), &[]);
        }
    }
    Ok(())
}

/// `moi boot`: the stacks moi brings up after a boot, how each stands, and whether it ran before the
/// last look; `remove` and `add` change the list as changes.
fn boot(cli: &Cli, action: Option<&BootCommand>, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let paths = cli.paths();
    let loaded = crate::config::load(host.as_ref(), &paths)?;
    let config = &loaded.config;
    match action {
        Some(BootCommand::Remove { dir }) => {
            let db = StateDir::new(PathBuf::from(&config.state.dir)).open_db(host.as_ref()).ok();
            crate::boot::take_off(
                &host,
                config,
                &paths,
                db.as_ref(),
                dir,
                "you asked for it with `moi boot remove`",
                crate::boot::Also::default(),
            )
            .map_err(Error::Usage)?;
            if cli.json {
                print_json(out, &json!({"ok": true, "removed": dir}));
            }
            Ok(())
        }
        Some(BootCommand::Add { dir }) => {
            let db = StateDir::new(PathBuf::from(&config.state.dir)).open_db(host.as_ref()).ok();
            let added = crate::boot::put_on(&host, config, &paths, db.as_ref(), dir).map_err(Error::Usage)?;
            if cli.json {
                print_json(out, &json!({"ok": true, "added": added}));
            } else if !added {
                let _ =
                    writeln!(out, "{dir} is brought up at boot already: nothing to change, and nothing was changed");
            }
            Ok(())
        }
        None => {
            let stacks = crate::boot::stacks(host.as_ref(), config);
            let running = crate::boot::running(&host);
            let db = StateDir::new(PathBuf::from(&config.state.dir)).open_db(host.as_ref()).ok();
            let stopped = db.as_ref().and_then(crate::boot::stopped_before).map(|(s, _)| s).unwrap_or_default();
            let state = |dir: &String| match &running {
                None => "Docker does not answer",
                Some(up) if up.contains(dir) => "runs: brought up after a boot",
                Some(_) if stopped.contains(dir) => "stopped by you: left stopped after a boot",
                Some(_) => "not running: brought up after the next boot",
            };
            if cli.json {
                let list: Vec<serde_json::Value> =
                    stacks.iter().map(|d| json!({"dir": d, "state": state(d)})).collect();
                print_json(out, &json!({"ok": true, "stacks": list}));
                return Ok(());
            }
            if stacks.is_empty() {
                let _ = writeln!(out, "moi brings up no stack after a boot (boot.compose_up is empty)");
                return Ok(());
            }
            let width = stacks.iter().map(String::len).max().unwrap_or(0);
            for dir in &stacks {
                let _ = writeln!(out, "{dir:width$}  {}", state(dir));
            }
            // a directory of this server's, written out: never one to fill in
            let _ = writeln!(
                out,
                "`moi boot remove {}` takes that one off, and so on for each; a stack you stop stays stopped after a boot",
                stacks[0]
            );
            Ok(())
        }
    }
}

fn secret(cli: &Cli, cmd: &SecretCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::secret;
    let paths = cli.paths();
    match cmd {
        SecretCommand::Set { name, stdin, from_file } => {
            if !secret::valid_name(name) {
                return Err(Error::Usage(format!("`{name}` cannot be a secret name: use letters, digits and _ only")));
            }
            let value = secret::read_value(host.as_ref(), &paths, name, *stdin, from_file.as_deref())?;
            secret::set(host.as_ref(), &paths, name, &value, "you ran `moi secret set`")?;
            let referenced = secret::referenced(host.as_ref(), &paths, name);
            let kuma = secret::try_kuma_login(&host, &paths, name).unwrap_or(None);
            if cli.json {
                print_json(out, &json!({ "ok": true, "set": name, "referenced": referenced, "kuma_login": kuma }));
            } else {
                // the change itself is shown by its record
                if !referenced {
                    let _ = writeln!(
                        out,
                        "no setting in {} refers to {name} yet: a setting uses it as \"secret:{name}\"",
                        paths.config.display()
                    );
                }
                if let Some(kuma) = kuma {
                    let _ = writeln!(out, "{kuma}");
                }
            }
            Ok(())
        }
        SecretCommand::Unset { name } => {
            let used: Vec<String> = secret::references(host.as_ref(), &paths)
                .unwrap_or_default()
                .into_iter()
                .filter(|r| r.name == *name)
                .map(|r| r.key)
                .collect();
            let why = if used.is_empty() {
                "you ran `moi secret unset`".to_string()
            } else {
                format!("you ran `moi secret unset`; {} can no longer be read until it is set again", used.join(", "))
            };
            // its value is kept in moi's archive, so that the undo can be run
            let removed = secret::unset(host.as_ref(), &paths, name, &why)?.is_some();
            if cli.json {
                print_json(out, &json!({ "ok": true, "name": name, "removed": removed }));
            } else if !removed {
                let _ = writeln!(out, "{name} is not in {}", paths.secrets.display());
            }
            if removed { Ok(()) } else { Err(Error::ProblemsFound) }
        }
        SecretCommand::Show { .. } => Ok(()),
        SecretCommand::List => {
            let entries = secret::list(host.as_ref(), &paths)?;
            let missing = entries.iter().filter(|e| e.state == secret::State::Missing).count();
            if cli.json {
                print_json(out, &json!({ "ok": true, "missing": missing, "secrets": entries }));
            } else {
                let _ = write!(out, "{}", secret::render(&entries));
            }
            if missing == 0 { Ok(()) } else { Err(Error::ProblemsFound) }
        }
    }
}

fn snapshot(cli: &Cli, args: &SnapshotArgs, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let log = cli.logger(Arc::clone(&host)).with_masker(loaded.masker.clone());
    let state_root = args.state.clone().unwrap_or_else(|| PathBuf::from(&loaded.config.state.dir));
    let state = StateDir::new(state_root);
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let config = Arc::new(loaded.config);
    let (report, commit) = crate::snapshot::capture(&host, &config, &state, &db, &loaded.masker)?;

    for failed in report.failed() {
        let error = failed.error.as_deref().unwrap_or_default();
        log.warn(&format!("{}: {error} (previous capture kept)", failed.name), &[("collector", &failed.name)]);
    }
    // the bundle goes off-site only if what it holds changed
    let pushed = if args.push { Some(crate::bundle::push(&host, &config, &state, &db, false)?) } else { None };
    let saved = pushed.as_ref().map(|p| *p == crate::bundle::Pushed::Saved);
    if cli.json {
        let mut answer = json!({ "ok": true, "state": state.state(), "snapshot": report, "commit": commit });
        if let Some(saved) = saved {
            answer["pushed"] = json!(saved);
        }
        print_json(out, &answer);
    } else {
        let _ = write!(out, "snapshot saved to {}: {} files, ", state.state().display(), report.stable_files);
        let _ = match &commit {
            Some(c) => writeln!(out, "recorded {}\n  {}", &c.id[..10.min(c.id.len())], c.subject),
            None => writeln!(out, "no configuration changes"),
        };
        match saved {
            Some(true) => {
                let _ = writeln!(out, "moi's state is saved off this server too, for `moi pull` on a new one");
            }
            Some(false) => {
                let _ = writeln!(out, "moi's state off this server is already current: nothing was uploaded");
            }
            None => {}
        }
    }
    Ok(())
}

/// The history of this server, or `None` (after saying so) when no snapshot was taken yet.
fn open_history(cli: &Cli, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<Option<(History, Masker)>, Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if !host.exists(&state.state().join(".git")) {
        if cli.json {
            print_json(out, &json!({ "ok": true, "commits": [] }));
        } else {
            let _ = writeln!(out, "no history yet: run `moi snapshot`");
        }
        return Ok(None);
    }
    Ok(Some((History::open(host.as_ref(), &state)?, loaded.masker)))
}

fn log(
    cli: &Cli,
    what: Option<&str>,
    (count, only): (usize, Option<LogKind>),
    host: Arc<dyn Host>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    // a search looks through everything kept, then shows the newest `count` that match
    let wanted = what.map(str::to_lowercase);
    let mentions = |text: &str| wanted.as_ref().is_none_or(|w| text.to_lowercase().contains(w.as_str()));
    let commits: Vec<_> = if host.exists(&state.state().join(".git")) {
        History::open(host.as_ref(), &state)?
            .log(if wanted.is_some() { usize::MAX } else { count })?
            .into_iter()
            .filter(|c| mentions(&c.subject))
            .take(count)
            .collect()
    } else {
        Vec::new()
    };
    let changes = if host.exists(&state.db()) {
        let db = state.open_db(host.as_ref())?;
        // the repairs that fixed it by themselves are shown here with why: `moi status` has said enough
        crate::heal::seen(&db);
        crate::talk::stored(&db, what, count)?
    } else {
        Vec::new()
    };
    // what devbox changed by itself (its daily update), from its own file: one log, two files
    let mut devbox_changes: Vec<_> = crate::devbox::kept_changes(host.as_ref())
        .into_iter()
        .filter(|kept| {
            let c = &kept.change;
            mentions(&format!(
                "{} {} {} {} {} {}",
                c.what,
                c.before.as_deref().unwrap_or_default(),
                c.after.as_deref().unwrap_or_default(),
                c.why,
                c.by,
                c.undo.as_deref().unwrap_or_default()
            ))
        })
        .collect();
    // a change is shown once: one that both records hold (moi made it inside a devbox command) is
    // moi's, and one a record holds twice is its first
    let seconds = |time: &str| crate::host::parse_rfc3339(time).map_or(0, crate::host::unix_seconds);
    let same = crate::devbox::same_change;
    let mut once: Vec<crate::talk::Kept> = Vec::new();
    for kept in changes {
        if !once.iter().any(|shown| same(shown, &kept)) {
            once.push(kept);
        }
    }
    let changes = once;
    devbox_changes.retain(|kept| !changes.iter().any(|shown| same(shown, kept)));
    // the newest `count` of all of them together, whichever kind they are
    let (mut commits, mut changes) = (commits, changes);
    let shows = |kind: LogKind| only.is_none_or(|only| only == kind);
    commits.retain(|_| shows(LogKind::Snapshots));
    changes.retain(|_| shows(LogKind::Changes));
    devbox_changes.retain(|_| shows(LogKind::Devbox));
    devbox_changes.sort_by_key(|kept| std::cmp::Reverse(seconds(&kept.time)));
    let times = commits.iter().map(|c| &c.time);
    let times = times.chain(changes.iter().chain(&devbox_changes).map(|kept| &kept.time));
    let mut times: Vec<i64> = times.map(|time| seconds(time)).collect();
    times.sort_unstable_by_key(|at| std::cmp::Reverse(*at));
    if let Some(from) = times.get(count.saturating_sub(1)).copied().filter(|_| count > 0) {
        commits.retain(|c| seconds(&c.time) >= from);
        changes.retain(|kept| seconds(&kept.time) >= from);
        devbox_changes.retain(|kept| seconds(&kept.time) >= from);
    }
    if cli.json {
        print_json(
            out,
            &json!({ "ok": true, "commits": commits, "changes": changes, "devbox_changes": devbox_changes }),
        );
        return Ok(());
    }
    if commits.is_empty() && changes.is_empty() && devbox_changes.is_empty() {
        let _ = match what {
            Some(what) => writeln!(out, "nothing kept mentions {what}: `moi log` shows everything"),
            None => writeln!(
                out,
                "no history yet: `moi snapshot` records how the server is, and every change moi makes is kept here"
            ),
        };
        return Ok(());
    }
    // newest first, the two kinds by their time, as the server's clock shows it, with its zone
    let zone = crate::daemon::zone::load(host.as_ref());
    let shown = |time: &str| history::display_time_in(&zone, time);
    let mut lines: Vec<(i64, String)> =
        commits.iter().map(|c| (seconds(&c.time), format!("{}  snapshot: {}\n", shown(&c.time), c.subject))).collect();
    let devbox_file = crate::devbox::kept_file(host.as_ref());
    let theirs = devbox_changes.iter().map(|kept| (kept, true));
    for (kept, devbox_s) in changes.iter().map(|kept| (kept, false)).chain(theirs) {
        let c = &kept.change;
        let when = shown(&kept.time);
        let pad = " ".repeat(when.chars().count() + 2);
        // an update reads as one: what was updated, from which release to which
        let updated = match (c.what.as_str(), &c.before, &c.after) {
            (devbox_core::kept::RELEASE, Some(from), Some(to)) if !from.is_empty() => {
                Some(format!("{when}  devbox updated from {from} to {to} ({})\n", devbox_core::kept::notes(to)))
            }
            ("moi", Some(from), Some(to)) => Some(format!(
                "{when}  moi updated from {} to {}\n",
                from.trim_start_matches("moi "),
                to.trim_start_matches("moi ")
            )),
            _ => None,
        };
        let mut text = updated.unwrap_or_default();
        text.push_str(&format!(
            "{}  {} changed {} ({})\n{pad}{}\n{pad}because {}\n",
            when,
            c.by,
            c.what,
            c.place.title(),
            c.transition(),
            c.why
        ));
        if let Some(copy) = &c.copy {
            text.push_str(&format!("{pad}the old one is in {copy}\n"));
        }
        if let Some(undo) = &c.undo {
            text.push_str(&format!("{pad}undo: {undo}\n"));
        }
        if devbox_s {
            text.push_str(&format!("{pad}kept by devbox, in {}\n", devbox_file.display()));
        }
        lines.push((seconds(&kept.time), text));
    }
    // by the moment itself, not by how each record writes it
    lines.sort_by_key(|line| std::cmp::Reverse(line.0));
    let width = crate::talk::width();
    for (n, (_, text)) in lines.iter().take(count).enumerate() {
        let _ = match width {
            0..60 => write!(out, "{}{}", if n > 0 { "\n" } else { "" }, narrow(text, width)),
            _ => write!(out, "{text}"),
        };
    }
    Ok(())
}

/// An entry of the log for a phone: the time on a line of its own, and what happened under it, broken
/// between words, with what goes on set further in.
fn narrow(entry: &str, width: usize) -> String {
    let mut text = String::new();
    let (when, rest) = entry.split_once("  ").unwrap_or(("", entry));
    text.push_str(when);
    text.push('\n');
    for line in rest.lines() {
        for (n, part) in crate::talk::wrap(line.trim_start(), width.saturating_sub(4).max(16)).iter().enumerate() {
            text.push_str(&format!("{}{part}\n", if n == 0 { "  " } else { "    " }));
        }
    }
    text
}

fn diff(cli: &Cli, rev: &str, show_secrets: bool, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    if show_secrets && !history::is_root(host.as_ref()) {
        return Err(Error::Usage("--show-secrets needs root (the state dir holds the server's secrets)".into()));
    }
    let Some((history, masker)) = open_history(cli, &host, out)? else { return Ok(()) };
    let (commit, changes) = history.show(rev)?;
    let shown = |path: &str, text: &str| {
        if show_secrets { text.to_string() } else { masker.mask(&crate::redact::text_of(path, text)) }
    };
    let as_text = |bytes: &Option<Vec<u8>>| match bytes {
        None => Some(String::new()),
        Some(b) if !b.iter().take(8192).any(|x| *x == 0) => Some(String::from_utf8_lossy(b).into_owned()),
        Some(_) => None,
    };
    let mut files = Vec::new();
    // The manifest only repeats, as hashes, what the other files show.
    for c in changes.iter().filter(|c| c.path != "snapshot/files.manifest.tsv") {
        let path = history::host_path(&c.path).unwrap_or(&c.path).to_string();
        let body = match (as_text(&c.old), as_text(&c.new)) {
            (Some(old), Some(new)) => shown(&path, &crate::state::diff::unified(&old, &new, 3)),
            _ => "Binary file changed\n".to_string(),
        };
        files.push((c.status, path, body));
    }
    if cli.json {
        let files: Vec<_> =
            files.iter().map(|(status, path, diff)| json!({ "status": status, "path": path, "diff": diff })).collect();
        print_json(out, &json!({ "ok": true, "commit": commit, "files": files, "secrets_shown": show_secrets }));
        return Ok(());
    }
    let when = history::local(host.as_ref(), &commit.time);
    let _ = writeln!(out, "commit {}\nDate:   {when}\n\n    {}\n", commit.id, commit.subject);
    for (status, path, _) in &files {
        let _ = writeln!(out, "{}\t{path}", status.letter());
    }
    for (status, path, body) in &files {
        let (old, new) = match status {
            history::Status::Added => ("/dev/null", path.as_str()),
            history::Status::Deleted => (path.as_str(), "/dev/null"),
            history::Status::Modified => (path.as_str(), path.as_str()),
        };
        let _ = write!(out, "\n--- {old}\n+++ {new}\n{body}");
    }
    if !show_secrets {
        let _ = writeln!(out, "\n(secrets are masked; `moi diff {rev} --show-secrets` shows them)");
    }
    Ok(())
}

fn notes(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if !host.exists(&state.snapshot()) {
        return Err(Error::Usage(
            "no snapshot yet: run `moi snapshot` first (notes are attached to what it finds)".into(),
        ));
    }
    crate::state::notes::update(host.as_ref(), &state)?;
    let path = state.notes();
    let real = host.real_path(&path).map_err(|e| Error::host(format!("cannot open {}", path.display()), e))?;

    // $VISUAL, then $EDITOR (either may carry arguments), then whatever is installed
    let configured: Vec<String> =
        ["VISUAL", "EDITOR"].iter().filter_map(|v| host.env(v)).filter(|v| !v.trim().is_empty()).collect();
    let candidates: Vec<String> = if configured.is_empty() { vec!["nano".into(), "vi".into()] } else { configured };
    let mut edited = false;
    for candidate in &candidates {
        let mut words = candidate.split_whitespace();
        let Some(program) = words.next() else { continue };
        let cmd = Cmd::new(program).args(words).arg(real.display().to_string());
        match host.run_interactive(&cmd) {
            Ok(0) => {
                edited = true;
                break;
            }
            Ok(code) => return Err(Error::Usage(format!("{program} exited with status {code}: notes not recorded"))),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Error::host(format!("cannot run {program}"), e)),
        }
    }
    if !edited {
        return Err(Error::Usage(format!(
            "no editor found ({}): set EDITOR, or edit {} yourself and run `moi snapshot`",
            candidates.join(", "),
            path.display()
        )));
    }
    let commit = history::record(host.as_ref(), &state)?;
    if cli.json {
        print_json(out, &json!({ "ok": true, "notes": path, "commit": commit }));
    } else {
        let _ = match &commit {
            Some(c) => writeln!(out, "notes saved: recorded {}", &c.id[..10.min(c.id.len())]),
            None => writeln!(out, "notes unchanged"),
        };
    }
    Ok(())
}

fn audit(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let config = Arc::new(loaded.config);
    if !host.exists(&state.snapshot()) {
        state.ensure(host.as_ref())?;
        let db = state.open_db(host.as_ref())?;
        crate::snapshot::capture(&host, &config, &state, &db, &loaded.masker)?;
    }
    let audit = crate::audit::look(&host, &config, &state, &loaded.masker)?;
    // the context file embeds the audit and lists its gaps under "Attention"; where nothing can be written
    // (a full disk) the answer is still given
    let kept = crate::audit::keep(host.as_ref(), &state, &audit)
        .and_then(|()| crate::context::write(host.as_ref(), &config, &state, &loaded.masker));
    let gaps = audit.gaps();
    if cli.json {
        print_json(out, &json!({ "ok": true, "gaps": gaps, "file": state.audit(), "audit": audit }));
    } else {
        for section in &audit.sections {
            let mut lines: Vec<String> = Vec::new();
            // a list that follows a printed finding is its list: shown under it, cut after ten lines
            let mut shown = false;
            for block in &section.blocks {
                match block {
                    crate::audit::Block::Finding { level: crate::audit::Level::Gap, text } => {
                        lines.push(format!("  ✗ {text}"));
                        shown = true;
                    }
                    crate::audit::Block::Code { text } if shown => {
                        let all: Vec<&str> = text.lines().collect();
                        lines.extend(all.iter().take(10).map(|l| format!("      {l}")));
                        if all.len() > 10 {
                            lines.push(format!("      … {} more in the full report", all.len() - 10));
                        }
                        shown = false;
                    }
                    _ => shown = false,
                }
            }
            if !lines.is_empty() {
                let _ = writeln!(out, "{}\n{}", section.title, lines.join("\n"));
            }
        }
        let _ = writeln!(
            out,
            "{} — {}",
            match gaps {
                0 => "no gaps".to_string(),
                1 => "1 gap, with the command that closes it".to_string(),
                n => format!("{n} gaps, each with the command that closes it"),
            },
            match &kept {
                Ok(_) => format!("everything looked at is in the full report: {}", state.audit().display()),
                Err(e) => format!("the full report could not be written: {e}"),
            }
        );
        // the custom files in /etc: kept after a yes, a group at a time; nobody edits moi.toml for it
        if host.at_terminal() && !cli.quiet && !audit.etc.is_empty() {
            let db = state.open_db(host.as_ref())?;
            let added = crate::audit::etc::offer(host.as_ref(), &loaded.paths, &db, &audit.etc, &audit.etc_in_backup)?;
            if added > 0 {
                let _ = writeln!(
                    out,
                    "{added} file(s) in /etc are kept in the backup from the next one on, and put back by a restore."
                );
                audit_again(cli, &host);
            }
        }
        // the directories outside the backup, whatever their size: kept, declared replaceable or removed
        let large = crate::audit::large::uncovered(&audit);
        if host.at_terminal() && !cli.quiet && !large.is_empty() {
            let db = state.open_db(host.as_ref())?;
            let settled = crate::audit::large::offer(&host, &loaded.paths, &state, &db, &large, out)?;
            if settled > 0 {
                let _ = writeln!(out, "{settled} director(ies) settled: they are no gap any more.");
                audit_again(cli, &host);
            }
        }
    }
    if gaps > 0 { Err(Error::ProblemsFound) } else { Ok(()) }
}

/// After the card, at a terminal: the values of its secrets once, for a password manager, after a
/// yes; then whether they are kept off this server, which moi remembers so `moi status` stops
/// reminding.
fn recovery_values(
    cli: &Cli,
    loaded: &crate::config::Loaded,
    host: &dyn Host,
    out: &mut dyn Write,
) -> Result<(), Error> {
    use crate::talk::Question;
    let paths = cli.paths();
    let secrets = crate::bundle::card_secrets(host, &loaded.config, &paths.config);
    if secrets.is_empty() {
        return Ok(());
    }
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host)?;
    let db = state.open_db(host)?;
    let missing = crate::bundle::not_kept_off(host, &loaded.config, &paths.config, &db);
    if missing.is_empty() {
        if let Some((at, _)) = crate::bundle::kept_off(&db) {
            let zone = crate::daemon::zone::load(host);
            let _ = writeln!(
                out,
                "\nYou said on {} that their values are kept somewhere that is not this server.",
                crate::monitors::day(&zone, at)
            );
        }
        return Ok(());
    }
    if !host.at_terminal() {
        return Ok(());
    }
    let names = missing.join(", ");
    let show = Question::yes_no(
        "The values of the card's secrets",
        "Show them now, once?",
        "nothing is shown; the card names them only, and `moi recovery-card` asks again.",
    )
    .now(format!(
        "{names}: their values are on this server only, in {}, and that file is inside the backup they unlock.",
        paths.secrets.display()
    ))
    .yes("moi prints them here, once, for your password manager; nothing is written anywhere, and the screen keeps them only until you clear it.");
    if crate::talk::ask_yes_no(host, &show, false) == Some(true) {
        let _ = writeln!(out);
        for (label, name) in &secrets {
            let value = crate::config::secret_named(host, &paths, name)
                .map_or_else(|| "(not set on this server)".to_string(), |v| v.expose().to_string());
            let _ = writeln!(out, "  {label} ({name}): {value}");
        }
        let _ = writeln!(out);
    }
    let kept = Question::yes_no(
        "Where the card's secrets are kept",
        "Are their values kept somewhere that is not this server?",
        "`moi status` goes on reminding you, until `moi recovery-card` hears a yes.",
    )
    .now(format!("{names}: without their values, no backup of this server can be read on a new one."))
    .yes("moi remembers it, and `moi status` stops reminding you.");
    if crate::talk::ask_yes_no(host, &kept, false) == Some(true) {
        let all: Vec<String> = secrets.into_iter().map(|(_, name)| name).collect();
        crate::bundle::keep_off(host, &db, &all);
        let _ = writeln!(out, "Remembered: `moi status` no longer reminds you of the recovery card.");
    }
    Ok(())
}

/// `moi audit --forget PATH`: the undo of a yes to keeping files in /etc.
fn audit_forget(cli: &Cli, path: &str, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let mut gone = crate::audit::etc::forget(host.as_ref(), &loaded.paths, &loaded.config.restore.etc_paths, path)?;
    // a no said before is forgotten too: `moi audit` asks about those files again
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let db = state.open_db(host.as_ref()).ok();
    let mut unasked = match &db {
        Some(db) => crate::audit::etc::forget_no(host.as_ref(), db, path),
        None => Vec::new(),
    };
    // a large directory: out of backup.paths and data.fungible, and asked about again
    for what in crate::audit::large::forget(host.as_ref(), &loaded.paths, &loaded.config, db.as_ref(), path)? {
        if what == "the no to asking" {
            unasked.push(path.to_string());
        } else {
            gone.push(format!("{path} ({what})"));
        }
    }
    // a file that changes by itself: its changes are entries of the history again
    let recorded = db.as_ref().map(|db| crate::snapshot::forget_by_itself(db, path)).unwrap_or_default();
    if !recorded.is_empty() {
        crate::talk::changed(
            host.as_ref(),
            crate::talk::Change::new(
                crate::talk::Place::Server,
                format!("the history of {}", recorded.join(", ")),
                "you ran `moi audit --forget` for it",
            )
            .before("out of the history: it changed by itself, several times with no command before it")
            .after("every change of it is an entry again, from the next snapshot on")
            .undo("none needed: a file that changes by itself again is taken out again after as many snapshots"),
        );
    }
    if cli.json {
        let mut answer = json!({ "ok": true, "forgotten": gone, "asked_again": unasked });
        if !recorded.is_empty() {
            answer["in_history_again"] = json!(recorded);
        }
        print_json(out, &answer);
    } else if !recorded.is_empty() {
        let _ = writeln!(out, "in the history again from the next snapshot on: {}", recorded.join(", "));
    } else if gone.is_empty() && !unasked.is_empty() {
        let _ = writeln!(out, "`moi audit` at a terminal asks about these again: {}", unasked.join(", "));
    } else if gone.is_empty() {
        let _ = writeln!(out, "nothing under {path} is in `restore.etc_paths`, so nothing changed");
    } else {
        let _ = writeln!(
            out,
            "out of the backup from the next one on: {}. `moi audit` at a terminal offers them again",
            gone.join(", ")
        );
    }
    Ok(())
}

/// `moi clean`: what is left over, and at a terminal the same step `moi init` ends with.
/// `moi keep`: something left over is the user's from now on; `--list` shows what is.
/// The audit once more after an answer that closes one of its gaps, so that its report and the
/// screen's count are right at once. Only where an audit was made before; one that fails says
/// nothing here (`moi audit` does).
fn audit_again(cli: &Cli, host: &Arc<dyn Host>) {
    let Ok(loaded) = crate::config::load(host.as_ref(), &cli.paths()) else { return };
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if host.exists(&state.audit()) {
        let _ = crate::audit::run(host, &Arc::new(loaded.config), &state, &loaded.masker);
    }
}

fn keep(cli: &Cli, name: Option<&str>, list: bool, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let Some(name) = name.filter(|_| !list) else {
        let (kept, gone, dropped) = crate::clean::kept_list(&host, &loaded.config, &state, &db);
        if cli.json {
            print_json(out, &json!({ "ok": true, "kept": kept, "no_longer_here": gone, "dropped": dropped }));
        } else if kept.is_empty() && gone.is_empty() {
            let _ = writeln!(out, "Nothing is kept: `moi keep <name>` keeps something `moi clean` lists.");
        } else {
            let _ = writeln!(out, "Kept by you, and left alone by the cleanup:");
            for what in &kept {
                let _ = writeln!(out, "  {what}");
            }
            for what in &gone {
                let _ = writeln!(out, "  {what}  (not left over now: something uses it again)");
            }
            let _ = writeln!(out, "`moi undo` lists the code that takes each back.");
        }
        return Ok(());
    };
    let what = crate::clean::keep_named(&host, &loaded.config, &state, &db, name)?;
    if !name.starts_with("key:") {
        audit_again(cli, &host);
    }
    if cli.json {
        print_json(out, &json!({ "ok": true, "kept": what }));
    } else if name.starts_with("key:") {
        let _ = writeln!(
            out,
            "kept as yours: {what}. moi's screen says no more that it was not used, and `moi keep --list` shows it."
        );
    } else {
        let _ = writeln!(out, "kept as yours: {what}. The cleanup leaves it, and `moi keep --list` shows it.");
    }
    Ok(())
}

/// `moi data`: the paths that can be had again, and the three decisions about a directory.
fn data(cli: &Cli, action: Option<&DataCommand>, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::audit::large;
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let config = &loaded.config;
    match action {
        None => {
            let declared = large::declared(host.as_ref(), config);
            if cli.json {
                print_json(out, &json!({ "ok": true, "fungible": declared }));
                return Ok(());
            }
            if declared.is_empty() {
                let _ = writeln!(
                    out,
                    "No path is declared data that can be had again: `moi data fungible <path> --why <reason>` declares one."
                );
                return Ok(());
            }
            let _ = writeln!(out, "Data that can be had again: never backed up, never a gap, never cleaned up.");
            for d in &declared {
                let size = d.bytes.map_or_else(|| "not there".to_string(), crate::audit::human);
                let why = if d.why.is_empty() {
                    format!("no reason given (`moi data fungible {} --why \"…\"` gives it one)", d.path)
                } else {
                    d.why.clone()
                };
                let _ = writeln!(out, "  {}  {size}\n      {why}", d.path);
            }
            let _ = writeln!(
                out,
                "`moi data forget <path>` takes one back, `moi data keep <path>` puts a directory into the backup."
            );
            Ok(())
        }
        Some(DataCommand::Fungible { path, why }) => {
            large::fungible(host.as_ref(), &loaded.paths, config, path, why.as_deref())?;
            audit_again(cli, &host);
            if cli.json {
                print_json(out, &json!({ "ok": true, "fungible": path }));
            } else {
                let _ =
                    writeln!(out, "{path} is data that can be had again: not backed up, not a gap, never cleaned up.");
            }
            Ok(())
        }
        Some(DataCommand::Keep { path }) => {
            let added = large::keep(host.as_ref(), &loaded.paths, config, path)?;
            audit_again(cli, &host);
            if cli.json {
                print_json(out, &json!({ "ok": true, "kept": path, "changed": added }));
            } else if added {
                let _ = writeln!(out, "{path} is in the backup from the next one on.");
            } else {
                let _ = writeln!(out, "{path} is in the backup already: nothing to change, and nothing was changed.");
            }
            Ok(())
        }
        Some(DataCommand::Forget { path }) => {
            let state = StateDir::new(PathBuf::from(&config.state.dir));
            let db = state.open_db(host.as_ref()).ok();
            let gone = large::forget(host.as_ref(), &loaded.paths, config, db.as_ref(), path)?;
            audit_again(cli, &host);
            if cli.json {
                print_json(out, &json!({ "ok": true, "forgotten": gone }));
            } else if gone.is_empty() {
                let _ = writeln!(
                    out,
                    "{path} is neither in `backup.paths` nor in `data.fungible`: nothing to change (`moi data` lists what is declared)."
                );
            } else {
                let _ = writeln!(out, "{path} is out of {}: `moi audit` looks at it again.", gone.join(" and "));
            }
            Ok(())
        }
    }
}

fn clean(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let config = Arc::new(loaded.config);
    if cli.json {
        let found = crate::clean::survey(&host, &config, &state, Some(&db));
        print_json(out, &json!({ "ok": true, "would_free": found.marked_bytes(), "leftovers": found }));
        return Ok(());
    }
    // a backup only when something that would go holds data the last one does not hold as it is now
    let mut backup = || {
        let mut phases = BackupPhases::default();
        let report = crate::backup::run::run(&host, &config, &loaded.paths, &state, &db, &loaded.masker, &mut |line| {
            phases.see(line)
        });
        let ok = report.as_ref().is_ok_and(|report| report.ok);
        phases.end(ok);
        ok
    };
    let (_, done) = crate::clean::run(&host, &config, &state, &db, &mut backup, out);
    if !host.at_terminal() {
        let _ = writeln!(
            out,
            "\nNothing is removed here without a terminal: the daily cleanup removes what goes by itself, and `moi clean` at a terminal does it now."
        );
    }
    if done.failed.is_empty() { Ok(()) } else { Err(Error::ProblemsFound) }
}

/// `moi clean --only <what>`: one thing that is left over, removed as after a yes to its question.
fn clean_one(cli: &Cli, what: &str, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let done = crate::clean::remove_one(&host, &loaded.config, &state, &db, what, out)?;
    if cli.json {
        print_json(out, &json!({ "ok": done.failed.is_empty(), "removed": done.removed, "failed": done.failed }));
    }
    if done.failed.is_empty() { Ok(()) } else { Err(Error::ProblemsFound) }
}

fn context(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let log = cli.logger(Arc::clone(&host)).with_masker(loaded.masker.clone());
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let config = Arc::new(loaded.config);
    if !host.exists(&state.snapshot()) {
        state.ensure(host.as_ref())?;
        let db = state.open_db(host.as_ref())?;
        crate::snapshot::capture(&host, &config, &state, &db, &loaded.masker)?;
    }
    let written = crate::context::write(host.as_ref(), &config, &state, &loaded.masker)?;
    for failed in &written.failed_copies {
        log.warn(&format!("copy not written: {failed}"), &[]);
    }
    if cli.json {
        print_json(out, &json!({ "ok": true, "context": written }));
    } else {
        let attention = match written.warnings {
            0 => "nothing needs attention".to_string(),
            1 => "1 item needs attention".to_string(),
            n => format!("{n} items need attention"),
        };
        let _ = writeln!(out, "{} written ({} KB, {attention})", written.path.display(), written.bytes.div_ceil(1024));
        for copy in &written.copies {
            let _ = writeln!(out, "copy: {copy}");
        }
    }
    Ok(())
}

fn context_share(
    cli: &Cli,
    ttl: Option<Dur>,
    revoke: bool,
    list: bool,
    host: Arc<dyn Host>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    use crate::context::share;
    let mut loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    if !loaded.config.context.share.enabled {
        if share::setup::has_section(host.as_ref(), &cli.paths()) {
            let switch = Switch {
                section: "context.share",
                key: "enabled",
                what: "sharing CONTEXT.md",
                off: "`moi context share` makes no link",
                on: "`moi context share` makes links to CONTEXT.md again, in the bucket it names; where it names none, moi asks for the bucket and its keys first",
                command: "moi context share",
            };
            let asked = if cli.json {
                Err(Error::Usage(format!(
                    "{} is switched off (context.share.enabled = false), and nothing was changed: `moi context share` at a terminal, without --json, asks whether to switch it on",
                    switch.what
                )))
            } else {
                asked_to_switch(&host, &cli.paths(), &switch)
            };
            asked.map_err(|e| match e {
                Error::Usage(why) => Error::Share(why),
                other => other,
            })?;
            // a section with its bucket and keys is switched on; one without them is set up, as a first
            // share's is, which writes it whole
            loaded = match set_switch(&host, &cli.paths(), &switch) {
                Ok(()) => crate::config::load(host.as_ref(), &cli.paths())?,
                Err(_) => share::setup::run(&host, &cli.paths(), &loaded, true, out)?,
            };
        } else if !cli.json && !revoke && !list {
            // the first share sets its bucket up; there is nothing to list or revoke before it
            loaded = share::setup::run(&host, &cli.paths(), &loaded, false, out)?;
        }
    }
    let log = cli.logger(Arc::clone(&host)).with_masker(loaded.masker.clone());
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let config = Arc::new(loaded.config);
    // say "not set up" before touching anything
    share::Bucket::new(&host, &config.context.share)?;
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    if revoke {
        let deleted = share::revoke(&host, &config, &db)?;
        log.log(Level::Notice, "context shares revoked", &[("deleted", &deleted.to_string())]);
        if cli.json {
            print_json(out, &json!({ "ok": true, "revoked": deleted }));
        } else {
            let _ = match deleted {
                0 => writeln!(out, "nothing was shared"),
                1 => writeln!(out, "1 shared copy deleted: its link no longer works"),
                n => writeln!(out, "{n} shared copies deleted: their links no longer work"),
            };
        }
        return Ok(());
    }
    if list {
        let active = share::list(&host, &config, &db)?;
        if cli.json {
            print_json(out, &json!({ "ok": true, "shares": active }));
        } else if active.is_empty() {
            let _ = writeln!(out, "no active shares");
        } else {
            for a in &active {
                let _ = writeln!(out, "{}  expires {}", a.key, history::near(host.as_ref(), &a.expires));
            }
        }
        return Ok(());
    }
    if !host.exists(&state.snapshot()) {
        crate::snapshot::capture(&host, &config, &state, &db, &loaded.masker)?;
    }
    let shared = match share::share(&host, &config, &state, &db, &loaded.masker, ttl) {
        Ok(shared) => shared,
        // the bucket refuses its keys: at a terminal, the user is asked whether to set it up again
        Err(e) if share::Bucket::refused(&e) && !cli.json && host.at_terminal() => {
            let _ = writeln!(out, "{e}");
            let question = share_again(&config.context.share.bucket)
                .yes("moi asks for the bucket and its keys (or makes its own with the Cloudflare token it has), tries them, and writes [context.share]; then it shares");
            if crate::talk::ask_yes_no(host.as_ref(), &question, true) != Some(true) {
                return Err(e);
            }
            let again = crate::config::load(host.as_ref(), &cli.paths())?;
            let again = share::setup::run(&host, &cli.paths(), &again, true, out)?;
            let config = Arc::new(again.config);
            share::share(&host, &config, &state, &db, &again.masker, ttl)?
        }
        Err(e) => return Err(e),
    };
    // an unexpected share should be noticed: it is always in the journal
    log.log(
        Level::Notice,
        &format!("context shared, expires {}", history::near(host.as_ref(), &shared.expires)),
        &[("key", &shared.key)],
    );
    // and, with `notify`, on the server's freshness monitor (when there is one)
    if config.context.share.notify {
        let message = format!("context shared, expires {}", history::near(host.as_ref(), &shared.expires));
        let _ = crate::monitors::push(&host, &config, &db, "freshness:snapshot", "up", &message);
    }
    if let Some(lifecycle) =
        shared.lifecycle.as_deref().filter(|l| l.starts_with("not set") || l.starts_with("skipped"))
    {
        log.warn(
            &format!("bucket lifecycle rule {lifecycle}; moi still deletes shared copies itself when they expire"),
            &[],
        );
    }
    if cli.json {
        print_json(out, &json!({ "ok": true, "share": shared }));
    } else {
        let _ = writeln!(
            out,
            "{}\nexpires {} (in {}); `moi context share --revoke` ends it now",
            shared.url,
            history::near(host.as_ref(), &shared.expires),
            shared.ttl
        );
    }
    Ok(())
}

fn check(cli: &Cli, args: &CheckArgs, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::checks;
    if args.ack.is_some() && args.name.as_deref() != Some("storage") {
        return Err(Error::Usage(
            "--ack acknowledges SMART counters and goes with the storage check: moi check storage --ack [disk]"
                .to_string(),
        ));
    }
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let config = Arc::new(loaded.config);
    let all = checks::enabled(&config);
    let selected: Vec<_> = match &args.name {
        None => all,
        Some(name) => {
            let names: Vec<String> = all.iter().map(|c| c.name()).collect();
            let found: Vec<_> = all.into_iter().filter(|c| c.name() == *name).collect();
            if found.is_empty() {
                let known = if names.is_empty() {
                    "none are enabled in moi.toml".to_string()
                } else {
                    format!("enabled: {}", names.join(", "))
                };
                return Err(Error::Usage(format!("no such check: {name} ({known})")));
            }
            found
        }
    };
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    if let Some(target) = &args.ack {
        return acknowledge(cli, host.as_ref(), &config, &db, Some(target.as_str()).filter(|t| !t.is_empty()), out);
    }
    let mut results = Vec::new();
    for c in &selected {
        // a manual run looks without recording, so the daemon's deltas and counters stay as they are
        let mut result = checks::run(&host, &config, &db, c, checks::Mode::Dry)?;
        // the screen shows what the user just saw, not the daemon's older word
        // which misses this one where nothing can be kept (a full disk): the answer is what was asked for
        let _ = checks::remember(host.as_ref(), &db, &result);
        if args.push {
            result.pushed = Some(checks::push(&host, &config, &db, &result));
            let line = format!("{}: {}", result.status.as_str(), result.message);
            Logger::new(Arc::clone(&host), &crate::checks::journal_tag(&c.name()))
                .with_masker(loaded.masker.clone())
                .info(&line, &[("check", &result.name)]);
        }
        results.push(result);
    }
    let down = results.iter().filter(|r| r.status == checks::Status::Down).count();
    if cli.json {
        print_json(out, &json!({ "ok": true, "down": down, "checks": results }));
    } else {
        if results.is_empty() {
            let _ = writeln!(
                out,
                "no checks are enabled: add [checks.resources], [checks.storage], [checks.services] or [[checks.custom]] to moi.toml"
            );
        }
        for r in &results {
            // one check prints exactly `status: message`; several are told apart by name
            let prefix = if results.len() > 1 { format!("[{}] ", r.name) } else { String::new() };
            let _ = writeln!(out, "{prefix}{}: {}", r.status.as_str(), r.message);
            if let Some(pushed) = r.pushed.as_deref().filter(|p| *p != "ok") {
                let _ = writeln!(out, "{prefix}{pushed}");
            }
        }
    }
    if down > 0 { Err(Error::ProblemsFound) } else { Ok(()) }
}

/// `moi check storage --ack [disk]`: the only manual run that writes the check's memory.
fn acknowledge(
    cli: &Cli,
    host: &dyn Host,
    config: &crate::config::Config,
    db: &crate::state::db::Db,
    target: Option<&str>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let done = crate::checks::acknowledge(host, config, db, target)?;
    let unread = done.iter().filter(|d| d.skipped.is_some()).count();
    if cli.json {
        print_json(out, &json!({ "ok": true, "acknowledged": done }));
    } else {
        if done.is_empty() {
            let _ = writeln!(out, "no disks to acknowledge");
        }
        for disk in &done {
            let name = disk.device.rsplit('/').next().unwrap_or(&disk.device);
            let serial = disk.serial.as_deref().map(|s| format!(" {s}")).unwrap_or_default();
            let line = match &disk.skipped {
                Some(why) => format!("not acknowledged: {why}"),
                None => {
                    let said: Vec<String> = disk
                        .changes
                        .iter()
                        .map(|c| format!("{} {} → {}", c.counter, c.from, c.to))
                        .chain(disk.self_test.clone())
                        .collect();
                    if said.is_empty() {
                        "baseline set to the current values (nothing had risen)".to_string()
                    } else {
                        format!("acknowledged {}", said.join(", "))
                    }
                }
            };
            let _ = writeln!(out, "{name}{serial}: {line}");
        }
    }
    if unread > 0 { Err(Error::ProblemsFound) } else { Ok(()) }
}

/// The monitor of moi's a word means: its name or id in Uptime Kuma, what it is for (`photos`,
/// `books.example.com`), or moi's own name for it, which `moi monitors list` shows beside the user's.
fn pick_mine<'a>(
    host: &dyn Host,
    config: &crate::config::Config,
    docker: &crate::docker::Docker,
    db: &crate::state::db::Db,
    inventory: &'a crate::monitors::Inventory,
    name: &str,
) -> Result<&'a crate::monitors::KumaMonitor, Error> {
    let e = match pick_monitor(host, inventory, name) {
        Ok(m) => return Ok(m),
        Err(e) => e,
    };
    // a name some monitor has is that monitor's, and a name two have is asked about, or named back with
    // their ids: moi's own names stand in only for a name no monitor has now
    if inventory.monitors.iter().any(|m| m.name == name) {
        return Err(e);
    }
    let of = |owner: &str| inventory.monitors.iter().find(|m| m.owner_key() == Some(owner));
    if let Some(m) = inventory
        .monitors
        .iter()
        .find(|m| m.owner_key().and_then(|owner| owner.split_once(':')).is_some_and(|(_, what)| what == name))
    {
        return Ok(m);
    }
    let look = crate::monitors::look(host, config, docker, db, inventory, false)?;
    look.wanted
        .rows
        .iter()
        .filter(|row| {
            crate::monitors::names::same(row.default.as_deref().unwrap_or(&row.name), name)
                || crate::monitors::names::same(&row.name, name)
        })
        .find_map(|row| of(&row.owner))
        .ok_or(e)
}

/// The monitor a name or an id means. A name two monitors have is asked about.
fn pick_monitor<'a>(
    host: &dyn Host,
    inventory: &'a crate::monitors::Inventory,
    name: &str,
) -> Result<&'a crate::monitors::KumaMonitor, Error> {
    if let Some(m) = name.parse::<i64>().ok().and_then(|id| inventory.by_id(id)) {
        return Ok(m);
    }
    let named: Vec<&crate::monitors::KumaMonitor> = inventory.monitors.iter().filter(|m| m.name == name).collect();
    match named.as_slice() {
        [] => Err(Error::Usage(format!(
            "Uptime Kuma has no monitor \"{name}\" (`moi monitors list` shows them; an id works too)"
        ))),
        [one] => Ok(one),
        several => {
            let choice = crate::talk::Choice::new(
                format!("Which monitor named \"{name}\" this command changes"),
                several.iter().map(|m| (format!("id {}", m.id), format!("a {} monitor", m.kind))),
                0,
            )
            .now(format!("Uptime Kuma has {} monitors named \"{name}\"", several.len()));
            let id = crate::talk::ask_choice(host, &choice).map(|n| several[n].id);
            several.iter().find(|m| Some(m.id) == id).copied().ok_or_else(|| {
                let ids: Vec<String> = several.iter().map(|m| m.id.to_string()).collect();
                Error::Usage(format!(
                    "{} monitors are named \"{name}\": say which by its id ({})",
                    several.len(),
                    ids.join(", ")
                ))
            })
        }
    }
}

fn monitors(cli: &Cli, command: &MonitorsCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::monitors::{self, Answer, Whose};
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let docker = crate::docker::Docker::new(Arc::clone(&host));
    let config = &loaded.config;
    match command {
        MonitorsCommand::Sync { dry_run } => {
            let (plan, done) = if *dry_run {
                // a dry run needs no login: Kuma's own database says what it has
                let inventory = monitors::local_inventory(host.as_ref(), config, &docker)?;
                let look = monitors::look(host.as_ref(), config, &docker, &db, &inventory, false)?;
                (monitors::plan_for(config, &db, &look, &inventory)?, None)
            } else {
                let mut kuma = crate::secret::kuma_login(&host, config, &loaded.paths, !cli.json)?;
                // only somebody at a terminal is asked: without one nothing happens to a monitor of another's
                let mut ask = |question: &monitors::Question| -> Option<Answer> {
                    if cli.json {
                        return None;
                    }
                    monitors::put(host.as_ref(), question)
                };
                let synced = monitors::sync(&host, config, &state, &db, &mut kuma, &|_| true, &mut ask, &mut |gone| {
                    !cli.json && monitors::put_gone(host.as_ref(), gone)
                })?;
                // the screen says so at once, where a daemon keeps one
                if host.exists(Path::new(crate::screen::FACTS)) {
                    let _ = crate::screen::write(&host, config, &loaded.paths.config, &state, &loaded.masker, false);
                }
                if synced.plan.changes() > 0 {
                    let log = Logger::new(Arc::clone(&host), "moi").with_masker(loaded.masker.clone());
                    log.info(&format!("monitors sync: {}", synced.report.summary()), &[("job", "monitors-sync")]);
                }
                (synced.plan, Some((synced.report, kuma.version.clone())))
            };
            if cli.json {
                let mut answer = json!({
                    "ok": true, "dry_run": dry_run, "changes": plan.changes(), "plan": plan.steps,
                    "questions": plan.questions, "notes": plan.notes, "warnings": plan.warnings,
                });
                if let Some((report, version)) = &done {
                    answer["result"] = json!(report);
                    answer["kuma"] = json!(version);
                }
                print_json(out, &answer);
            } else {
                // what a sync changed is shown as it happens and summed up at the end (talk::changed);
                // a dry run says the same lines as what it would change
                if *dry_run {
                    let _ = write!(out, "{}", plan.render());
                }
                for failure in done.iter().flat_map(|(report, _)| &report.failed) {
                    let _ = writeln!(out, "failed: {}: {}", failure.monitor, failure.error);
                }
                for question in &plan.questions {
                    let _ = writeln!(
                        out,
                        "{}: \"{}\" ({}) is not moi's and {}: replace it with moi's monitor for {}, or keep it as yours?{}",
                        if *dry_run { "would ask" } else { "not asked" },
                        question.monitor,
                        question.kind,
                        question.why,
                        monitors::what(&question.owner),
                        if *dry_run {
                            ""
                        } else {
                            " Nothing is made for it until `moi monitors sync` at a terminal has asked you."
                        }
                    );
                }
                for note in &plan.notes {
                    let _ = writeln!(out, "note: {note}");
                }
                for warning in &plan.warnings {
                    let _ = writeln!(out, "warning: {warning}");
                }
                let _ = match &done {
                    Some((report, _)) => writeln!(out, "{}", report.summary()),
                    None if plan.changes() == 0 => writeln!(out, "{}", monitors::apply::Report::default().summary()),
                    None => writeln!(out, "{} changes (dry run: nothing was changed)", plan.changes()),
                };
            }
            if done.is_some_and(|(report, _)| !report.failed.is_empty()) { Err(Error::ProblemsFound) } else { Ok(()) }
        }
        // these are about an app, not a monitor (`cli/app.rs`)
        MonitorsCommand::Pause { .. }
        | MonitorsCommand::Resume { .. }
        | MonitorsCommand::Mute { .. }
        | MonitorsCommand::Unmute { .. } => Ok(()),
        MonitorsCommand::Test => {
            let names = &config.monitors.kuma.notifications;
            let mut tested = monitors::alerts::test_devices(&host, config, &db);
            if names.is_empty() && tested.is_empty() {
                return Err(Error::Usage(format!(
                    "{}: no place for alerts (an email address, a phone) is chosen for moi's monitors. `moi init monitors` on this server asks how it should tell you",
                    monitors::NOBODY
                )));
            }
            if !names.is_empty() {
                let mut kuma = crate::secret::kuma_login(&host, config, &loaded.paths, !cli.json)?;
                tested.splice(0..0, monitors::alerts::test(&mut kuma, names).map_err(Error::Monitors)?);
            }
            let failed = tested.iter().filter(|t| !t.ok).count();
            if cli.json {
                print_json(out, &json!({ "ok": failed == 0, "tested": tested }));
            } else {
                for test in &tested {
                    let _ = match &test.error {
                        None => writeln!(out, "sent    {} ({})", test.notification, test.place),
                        Some(why) => {
                            writeln!(out, "failed  {} ({}): {}", test.notification, test.place, loaded.masker.mask(why))
                        }
                    };
                }
                let _ = if failed == 0 {
                    writeln!(
                        out,
                        "A test went through every place moi's alerts go, titled \"{}\" where the place has a title: look whether each arrived (an email can take a minute, and may be in the spam folder). One that did not arrive: `moi init monitors` on this server sets it up again",
                        monitors::alerts::TEST_TITLE
                    )
                } else {
                    writeln!(
                        out,
                        "{failed} of {} could not be sent, so alerts would not arrive that way either: `moi init monitors` on this server sets them up again",
                        tested.len()
                    )
                };
            }
            if failed > 0 { Err(Error::ProblemsFound) } else { Ok(()) }
        }
        MonitorsCommand::List => {
            let inventory = monitors::live_inventory(&host, config, &docker)?;
            let look = monitors::look(host.as_ref(), config, &docker, &db, &inventory, false)?;
            let plan = monitors::plan_for(config, &db, &look, &inventory)?;
            let owners = monitors::owners(&inventory, &monitors::bindings(&db)?);
            // moi's own name, where the user gave the monitor another
            let defaults: std::collections::BTreeMap<&str, &str> =
                look.wanted.rows.iter().filter_map(|row| Some((row.owner.as_str(), row.default.as_deref()?))).collect();
            let rows: Vec<serde_json::Value> = inventory
                .monitors
                .iter()
                .map(|m| {
                    let status = if m.active { m.last_status.clone().unwrap_or_else(|| "no data".to_string()) } else { "paused".to_string() };
                    let (whose, owner) = match m.whose() {
                        Whose::Moi(key) if owners.contains_key(&m.id) => ("moi", Some(key)),
                        Whose::Moi(key) => ("copy", Some(key)),
                        Whose::Manual => ("manual", m.owner_key()),
                        Whose::Other => ("other", None),
                    };
                    let asks = plan.questions.iter().any(|q| q.kuma_id == m.id);
                    // whose another's is, where its tag says (another tool that makes monitors)
                    let tag = m.tags.iter().find(|t| !matches!(t.as_str(), "moi" | "manual")).cloned();
                    let default_name = owner.and_then(|o| defaults.get(o).copied()).filter(|d| *d != m.name);
                    json!({ "id": m.id, "name": m.name, "default_name": default_name, "type": m.kind, "status": status, "whose": whose, "owner": owner, "asks": asks, "watchdog": m.is_watchdog(), "tag": tag })
                })
                .collect();
            if cli.json {
                print_json(out, &json!({ "ok": true, "db": inventory.db, "monitors": rows }));
            } else {
                let cells: Vec<[String; 4]> = rows
                    .iter()
                    .map(|r| {
                        let owner = r["owner"].as_str().unwrap_or_default();
                        let whose = match r["whose"].as_str().unwrap_or_default() {
                            "moi" => format!("moi's, for {}", monitors::what(owner)),
                            "copy" => format!("a copy of moi's for {}: moi leaves it alone", monitors::what(owner)),
                            "manual" => "yours (tag `manual`)".to_string(),
                            _ if r["watchdog"] == true => "somebody else's (watchdog)".to_string(),
                            _ if r["asks"] == true => {
                                "somebody else's, where moi wants one: `moi monitors sync` asks".to_string()
                            }
                            _ if r["tag"].is_string() => {
                                let tag = r["tag"].as_str().unwrap_or_default();
                                format!("{tag}'s (its tag `{tag}`)")
                            }
                            _ => "somebody else's".to_string(),
                        };
                        let name = r["name"].as_str().unwrap_or_default();
                        [
                            match r["default_name"].as_str() {
                                Some(moi_s) => format!("{name} (moi's name: {moi_s})"),
                                None => name.to_string(),
                            },
                            r["type"].as_str().unwrap_or_default().to_string(),
                            r["status"].as_str().unwrap_or_default().to_string(),
                            whose,
                        ]
                    })
                    .collect();
                let _ = write!(out, "{}", monitors::table(["MONITOR", "TYPE", "STATUS", "WHOSE"], &cells));
            }
            Ok(())
        }
        MonitorsCommand::Rename { monitor, name, default } => {
            let mut kuma = crate::secret::kuma_login(&host, config, &loaded.paths, !cli.json)?;
            let inventory = kuma.inventory().map_err(Error::Monitors)?;
            let m = pick_mine(host.as_ref(), config, &docker, &db, &inventory, monitor)?;
            let Whose::Moi(owner) = m.whose() else {
                return Err(Error::Usage(format!(
                    "\"{}\" is not a monitor of moi's, so its name is yours to change in Uptime Kuma: `moi monitors list` shows whose each monitor is",
                    m.name
                )));
            };
            let owner = owner.to_string();
            let look = monitors::look(host.as_ref(), config, &docker, &db, &inventory, false)?;
            let Some(row) = look.wanted.rows.iter().find(|row| row.owner == owner) else {
                return Err(Error::Usage(format!(
                    "moi wants no monitor for {} any more, so it keeps no name for \"{}\": `moi monitors sync` deletes it",
                    monitors::what(&owner),
                    m.name
                )));
            };
            let moi_s = row.default.clone().unwrap_or_else(|| row.name.clone());
            let new = if *default { moi_s.clone() } else { name.clone().unwrap_or_default().trim().to_string() };
            if new.is_empty() {
                return Err(Error::Usage("a monitor's name cannot be empty, and nothing was changed".to_string()));
            }
            if let Some(other) = monitors::names::clash(&look.wanted, &owner, &new) {
                return Err(Error::Usage(format!(
                    "\"{new}\" is the name of moi's monitor of {} already (capitals and spaces aside), and nothing was changed: give this one another",
                    monitors::what(&other.owner)
                )));
            }
            if new == m.name && (*default || row.default.is_some()) {
                let _ =
                    writeln!(out, "\"{}\" has that name already: nothing to change, and nothing was changed.", m.name);
                return Ok(());
            }
            let it = monitors::what(&owner);
            // one change, Uptime Kuma's, with the rename's undo: never two changes, the
            // second with an edit by hand as its undo
            monitors::names::set(&db, &owner, (!*default).then_some(new.as_str()));
            if *default {
                monitors::names::because(
                    &owner,
                    "you gave it moi's own name back with `moi monitors rename --default`",
                );
            }
            // renamed in place by a sync of this one monitor: its history stays
            let synced =
                monitors::sync(&host, config, &state, &db, &mut kuma, &|o| o == owner, &mut |_| None, &mut |_| false)?;
            if !synced.report.failed.is_empty() {
                return Err(Error::Usage(format!(
                    "Uptime Kuma did not take the new name ({}): moi keeps it, and the next sync tries again",
                    synced.report.failed.iter().map(|f| f.error.as_str()).collect::<Vec<_>>().join("; ")
                )));
            }
            let _ = writeln!(out, "The monitor of {it} is called \"{new}\" now.");
            Ok(())
        }
        MonitorsCommand::Manual { name } | MonitorsCommand::Managed { name } => {
            let mut kuma = crate::secret::kuma_login(&host, config, &loaded.paths, !cli.json)?;
            let inventory = kuma.inventory().map_err(Error::Monitors)?;
            let m = pick_mine(host.as_ref(), config, &docker, &db, &inventory, name)?;
            let owners = monitors::owners(&inventory, &monitors::bindings(&db)?);
            let said = if matches!(command, MonitorsCommand::Manual { .. }) {
                let Whose::Moi(owner) = m.whose() else {
                    return Err(Error::Usage(format!(
                        "\"{}\" is not a monitor of moi's: it is yours already, and moi does not change it. `moi monitors list` shows whose each monitor is",
                        m.name
                    )));
                };
                let fed = owners.contains_key(&m.id);
                if fed && m.kind == "push" {
                    return Err(Error::Usage(format!(
                        "\"{}\" is a push monitor: only moi sends it reports (from {}), so as yours it would go silent, or moi would make a second one. To be without its alerts, pause it in Uptime Kuma (Pause, on the monitor's page): moi leaves a monitor you paused as it is",
                        m.name,
                        monitors::what(owner)
                    )));
                }
                monitors::apply::export_once(host.as_ref(), &state, &db, &mut kuma).map_err(Error::Monitors)?;
                monitors::apply::hand_over(&mut kuma, &db, &inventory, m.id, fed.then_some(owner))
                    .map_err(Error::Monitors)?;
                crate::talk::changed(
                    host.as_ref(),
                    crate::talk::Change::new(
                        crate::talk::Place::Kuma,
                        format!("monitor \"{}\"", m.name),
                        format!("you ran `moi monitors manual {name}`"),
                    )
                    .before(format!("moi's, for {} (tag `moi`)", monitors::what(owner)))
                    .after("yours (tag `manual`): moi no longer changes it")
                    .undo(format!("`moi monitors managed {}`", m.id)),
                );
                format!(
                    "\"{}\" is yours now (tag `manual`): moi no longer changes it, and makes no other monitor for what it watches. Change or delete it in Uptime Kuma as you like. `moi monitors managed {}` gives it back to moi",
                    m.name, m.id
                )
            } else {
                if m.whose() != Whose::Manual {
                    return Err(Error::Usage(format!(
                        "\"{}\" does not have the tag `manual`, so there is nothing to give back to moi. `moi monitors list` shows whose each monitor is",
                        m.name
                    )));
                }
                monitors::apply::export_once(host.as_ref(), &state, &db, &mut kuma).map_err(Error::Monitors)?;
                monitors::apply::take_back(&mut kuma, &inventory, m.id, m.owner_key().is_some())
                    .map_err(Error::Monitors)?;
                crate::talk::changed(
                    host.as_ref(),
                    crate::talk::Change::new(
                        crate::talk::Place::Kuma,
                        format!("monitor \"{}\"", m.name),
                        format!("you ran `moi monitors managed {name}`"),
                    )
                    .before("yours (tag `manual`)")
                    .after(match m.owner_key() {
                        Some(owner) => format!("moi's again, for {} (tag `moi`)", monitors::what(owner)),
                        None => "without the tag `manual`".to_string(),
                    })
                    .undo(format!("`moi monitors manual {}`", m.id)),
                );
                match m.owner_key() {
                    Some(owner) => format!(
                        "\"{}\" is moi's again, for {}: the next `moi monitors sync` (or the service, within minutes) puts its settings back to moi's, and it keeps its history",
                        m.name,
                        monitors::what(owner)
                    ),
                    None => format!(
                        "\"{}\" no longer has the tag `manual`. moi did not make it, so it stays yours; if it watches the same thing as a monitor moi wants, `moi monitors sync` asks whether moi's replaces it",
                        m.name
                    ),
                }
            };
            if cli.json {
                print_json(out, &json!({ "ok": true, "monitor": m.name, "id": m.id, "message": said }));
            } else {
                let _ = writeln!(out, "{said}");
            }
            Ok(())
        }
    }
}

/// `moi` alone. It runs at login, as whoever logs in: problems are on it, not in the exit code.
fn screen(cli: &Cli, host: &dyn Host, out: &mut dyn Write) -> Result<(), Error> {
    use crate::screen;
    let facts = screen::read(host);
    if facts.is_none() && !host.exists(&cli.paths().config) {
        return Err(Error::Usage(
            "this server is not set up yet: `moi init` does that, `moi --help` lists the commands".into(),
        ));
    }
    if cli.json {
        let live = screen::live(host, facts.as_ref());
        print_json(out, &json!({ "ok": true, "live": live, "facts": facts }));
    } else {
        let _ = write!(out, "{}", screen::show(host, crate::ui::current().style()));
    }
    Ok(())
}

/// What the user has still to do that is no fault: the recovery card's secrets, until the user
/// says their values are kept off this server.
fn reminders(host: &Arc<dyn Host>, cli: &Cli, config: Option<&crate::config::Config>) -> Vec<String> {
    let shared = Arc::clone(host);
    let host = host.as_ref();
    let Some(config) = config else { return Vec::new() };
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    if !host.exists(&state.db()) {
        return Vec::new();
    }
    let Ok(db) = state.open_db(host) else { return Vec::new() };
    crate::bundle::reminder(host, config, &cli.paths().config, &db)
        .into_iter()
        .chain(crate::boot::reminders(host, config, &db))
        .chain(crate::cloudflare::rivals::in_the_way_lines(&crate::docker::Docker::new(shared), &db))
        .collect()
}

/// How devbox's VM is now, in devbox's line, as the screen shows it ([`crate::devbox::now_kept`]).
fn devbox_now(host: &Arc<dyn Host>, config: Option<&crate::config::Config>) -> Option<String> {
    let config = config?;
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    if !host.exists(&state.db()) {
        return None;
    }
    crate::devbox::now_kept(host, config, &state.open_db(host.as_ref()).ok()?)
}

/// The problem of a daemon that runs another release than the `moi` installed: an installer
/// replaces the binary, and the daemon that runs goes on without anything of the new release.
fn daemon_outdated(status: &serde_json::Value) -> Option<String> {
    let runs = status["version"].as_str()?;
    let installed = env!("CARGO_PKG_VERSION");
    (runs != installed).then(|| {
        format!("daemon: runs moi {runs}, and moi {installed} is installed: `moi doctor --fix` starts it again with {installed}")
    })
}

use crate::screen::draw::took;

/// When a job that has no time of its own runs: what starts it.
fn started_by(job: &str) -> &'static str {
    match job {
        "snapshot" => "after the next change on the server",
        "boot" | "verify" => "after the next boot",
        "firewall" => "when the firewall's rules change",
        name if name.starts_with("heal:") => "when its rule fires",
        _ => "when something asks for it",
    }
}

/// A job's lines on `moi status`: its last run, local with the zone (`ok at 03:32 EST,
/// took 1m 38s: …`), kept across the daemon's restarts, and when it runs next.
fn job_lines(host: &dyn Host, job: &serde_json::Value) -> String {
    let name = job["name"].as_str().unwrap_or_default();
    let last = &job["last"];
    let state = if job["running"].as_bool() == Some(true) {
        "running now".to_string()
    } else if let Some(status) = last["status"].as_str() {
        let at = last["at"].as_str().map(|at| format!(" at {}", history::near(host, at))).unwrap_or_default();
        let took = last["duration_ms"]
            .as_u64()
            .filter(|ms| *ms > 0)
            .map(|ms| format!(", took {}", took(ms)))
            .unwrap_or_default();
        let said = last["message"].as_str().filter(|m| !m.is_empty()).map(|m| format!(": {m}")).unwrap_or_default();
        format!("{status}{at}{took}{said}")
    } else {
        "not run yet".to_string()
    };
    let next = match job["next"].as_str() {
        Some(next) => format!("next {}", history::near(host, next)),
        None => format!("runs {}", started_by(name)),
    };
    format!("  {name:<18} {state}\n  {:<18} {next}\n", "")
}

fn status(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let asked = crate::daemon::ask(host.as_ref(), &json!({ "cmd": "status" }));
    let Some(status) = asked else {
        // no daemon: say so, and show what the last one left in moi.db
        let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
        let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
        let mut last: Vec<serde_json::Value> = Vec::new();
        if host.exists(&state.db()) {
            let db = state.open_db(host.as_ref())?;
            let mut stmt = db
                .conn()
                .prepare(
                    "SELECT job, last_run, last_status, last_message, last_duration_ms FROM schedule_runs ORDER BY job",
                )
                .map_err(|e| Error::Db(e.to_string()))?;
            let rows = stmt
                .query_map([], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, i64>(1)?,
                        r.get::<_, Option<String>>(2)?,
                        r.get::<_, Option<String>>(3)?,
                        r.get::<_, Option<i64>>(4)?,
                    ))
                })
                .map_err(|e| Error::Db(e.to_string()))?;
            for (job, at, status, message, duration) in rows.flatten() {
                let at = crate::host::format_rfc3339(
                    std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(at).unwrap_or(0)),
                );
                last.push(json!({
                    "name": job,
                    "last": { "at": at, "status": status, "message": message, "duration_ms": duration },
                }));
            }
        }
        let devbox = crate::devbox::problems(&host, &loaded.config);
        let devbox_now = devbox_now(&host, Some(&loaded.config));
        let told = told(&host, Some(&loaded.config));
        if cli.json {
            let not_working = not_working(host.as_ref(), Some(&loaded.config));
            let mut status = json!({
                "ok": true, "running": false, "jobs": last, "not_working": not_working, "alerts": told,
                "paused_monitors": paused_monitors(&host, Some(&loaded.config)),
                "repaired": repaired(&host, Some(&loaded.config)),
                "fights": fought(&host, Some(&loaded.config)),
                "reminders": reminders(&host, cli, Some(&loaded.config)),
            });
            if let Some(problems) = &devbox {
                status["devbox_problems"] = json!(problems);
            }
            if let Some(now) = &devbox_now {
                status["devbox_now"] = json!(now);
            }
            print_json(out, &status);
        } else {
            let _ = writeln!(out, "daemon: not running: {}. `moi doctor --fix` starts it", crate::init::STOPPED_MEANS);
            if let Some(told) = &told {
                let _ = writeln!(out, "{}", alerts_line(told));
            }
            for line in not_working(host.as_ref(), Some(&loaded.config)) {
                let _ = writeln!(out, "{line}");
            }
            if let Some(now) = &devbox_now {
                let _ = writeln!(out, "devbox: {now}");
            }
            if let Some(disk) = crate::devbox::vm_disk(&host, &loaded.config) {
                let _ = writeln!(out, "devbox: its VM's disk {disk}");
            }
            for problem in devbox.iter().flatten() {
                let _ = writeln!(out, "devbox: {problem}");
            }
            for line in repaired(&host, Some(&loaded.config))
                .into_iter()
                .chain(paused_monitors(&host, Some(&loaded.config)))
                .chain(fought(&host, Some(&loaded.config)))
                .chain(reminders(&host, cli, Some(&loaded.config)))
            {
                let _ = writeln!(out, "{line}");
            }
            if let Some(line) = archive_line(&host, Some(&loaded.config)) {
                let _ = writeln!(out, "{line}");
            }
            for job in &last {
                // nothing runs while the daemon is stopped: only the last run is said
                let lines = job_lines(host.as_ref(), job);
                let _ = write!(out, "{}", lines.lines().next().map(|l| format!("{l}\n")).unwrap_or_default());
            }
        }
        return Err(Error::ProblemsFound);
    };
    let config = crate::config::load(host.as_ref(), &cli.paths()).ok().map(|loaded| loaded.config);
    let not_working = not_working(host.as_ref(), config.as_ref());
    // what devbox's gateway says is wrong (§ devbox, Health): only where devbox is and the gateway answers
    let devbox = config.as_ref().and_then(|config| crate::devbox::problems(&host, config));
    let devbox_now = devbox_now(&host, config.as_ref());
    let told = told(&host, config.as_ref());
    // a boot that still settles: what is not back yet is starting, here as on the screen
    let starting: Option<String> = with_db(&host, config.as_ref(), |db| {
        crate::restore::verify::starting_line(host.as_ref(), db).into_iter().collect()
    })
    .pop();
    if cli.json {
        let mut status = status;
        if let Some(line) = &starting {
            status["starting"] = json!(line);
        }
        if let Some(now) = &devbox_now {
            status["devbox_now"] = json!(now);
        }
        status["ok"] = json!(true);
        status["not_working"] = json!(not_working);
        status["alerts"] = json!(told);
        status["paused_monitors"] = json!(paused_monitors(&host, config.as_ref()));
        status["repaired"] = json!(repaired(&host, config.as_ref()));
        status["fights"] = json!(fought(&host, config.as_ref()));
        status["reminders"] = json!(reminders(&host, cli, config.as_ref()));
        if let Some(problems) = &devbox {
            status["devbox_problems"] = json!(problems);
        }
        print_json(out, &status);
        return Ok(());
    }
    let when = |v: &serde_json::Value| v.as_str().map(|t| history::near(host.as_ref(), t)).unwrap_or_default();
    let _ = writeln!(
        out,
        "daemon: running since {} (moi {})",
        when(&status["started"]),
        status["version"].as_str().unwrap_or_default()
    );
    if let Some(line) = &starting {
        let _ = writeln!(out, "{line}");
    }
    if let Some(line) = daemon_outdated(&status) {
        let _ = writeln!(out, "{line}");
    }
    let mut down = 0;
    for job in status["jobs"].as_array().into_iter().flatten() {
        if matches!(job["last"]["status"].as_str(), Some("down" | "failed")) {
            down += 1;
        }
        let _ = write!(out, "{}", job_lines(host.as_ref(), job));
    }
    if let Some(told) = &told {
        let _ = writeln!(out, "{}", alerts_line(told));
    }
    for line in &not_working {
        let _ = writeln!(out, "{line}");
    }
    if let Some(now) = &devbox_now {
        let _ = writeln!(out, "devbox: {now}");
    }
    if let Some(disk) = config.as_ref().and_then(|config| crate::devbox::vm_disk(&host, config)) {
        let _ = writeln!(out, "devbox: its VM's disk {disk}");
    }
    for problem in devbox.iter().flatten() {
        let _ = writeln!(out, "devbox: {problem}");
    }
    let fights = fought(&host, config.as_ref());
    for line in repaired(&host, config.as_ref())
        .into_iter()
        .chain(paused_monitors(&host, config.as_ref()))
        .chain(fights.iter().cloned())
        .chain(reminders(&host, cli, config.as_ref()))
    {
        let _ = writeln!(out, "{line}");
    }
    if let Some(line) = archive_line(&host, config.as_ref()) {
        let _ = writeln!(out, "{line}");
    }
    let state = config.as_ref().map(|config| StateDir::new(PathBuf::from(&config.state.dir)));
    if let Some(last) = state.and_then(|state| crate::update::last(host.as_ref(), &state)) {
        let zone = crate::daemon::zone::load(host.as_ref());
        let _ = writeln!(out, "moi's last update, {}: {}", zone.stamp(last.at), last.message);
    }
    if down > 0 || !fights.is_empty() { Err(Error::ProblemsFound) } else { Ok(()) }
}

/// `moi status`'s line for moi's archive: its size, and the commands that list and empty it.
fn archive_line(host: &Arc<dyn Host>, config: Option<&crate::config::Config>) -> Option<String> {
    let config = config?;
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    let entries = crate::archive::entries(host.as_ref(), &state, None);
    crate::archive::status_line(&entries).map(|line| format!("archive: {line}"))
}

/// `moi status`'s lines for the repairs a heal rule made by itself that fixed it, until `moi log`
/// showed them (ARCHITECTURE.md § Daemon (Heal rules)).
fn repaired(host: &Arc<dyn Host>, config: Option<&crate::config::Config>) -> Vec<String> {
    with_db(host, config, |db| {
        let zone = crate::daemon::zone::load(host.as_ref());
        crate::heal::unseen(db)
            .iter()
            .map(|r| format!("repaired by itself: {}. `moi log {}` says why", r.repaired(&zone), r.failed))
            .collect()
    })
}

/// `moi status`'s lines for the monitors moi paused because what they watch is gone.
fn paused_monitors(host: &Arc<dyn Host>, config: Option<&crate::config::Config>) -> Vec<String> {
    with_db(host, config, |db| crate::monitors::paused_lines(host.as_ref(), db))
}

/// `moi status`'s lines for what something else keeps changing: moi's DNS records, and the reports
/// of a push monitor of moi's.
fn fought(host: &Arc<dyn Host>, config: Option<&crate::config::Config>) -> Vec<String> {
    with_db(host, config, |db| {
        let now = crate::routes::unix(host.as_ref());
        let mut lines: Vec<String> =
            crate::cloudflare::rivals::fights(db, now).into_iter().map(|line| format!("dns: {line}")).collect();
        lines.extend(crate::monitors::foreign(db).into_iter().map(|line| format!("monitors: {line}")));
        // the router's port, as the last try from outside found it
        let router = crate::devbox::router::kept(db);
        if let Some((why, _)) = router.problem {
            lines.push(format!("router: {why}"));
        }
        lines
    })
}

fn with_db(
    host: &Arc<dyn Host>,
    config: Option<&crate::config::Config>,
    read: impl FnOnce(&crate::state::db::Db) -> Vec<String>,
) -> Vec<String> {
    let Some(config) = config else { return Vec::new() };
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    if !host.exists(&state.db()) {
        return Vec::new();
    }
    state.open_db(host.as_ref()).map(|db| read(&db)).unwrap_or_default()
}

/// Who is told when something breaks, as the last look at Uptime Kuma stored it. `None` where there is
/// no configuration or no state yet, and where no look has stored it.
fn told(host: &Arc<dyn Host>, config: Option<&crate::config::Config>) -> Option<crate::monitors::Told> {
    let config = config?;
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    if !host.exists(&state.db()) {
        return None;
    }
    let db = state.open_db(host.as_ref()).ok()?;
    Some(crate::monitors::who_is_told(config, &db)).filter(|told| !told.unknown)
}

/// The line of `moi status` that says where alerts go, or that they go nowhere.
fn alerts_line(told: &crate::monitors::Told) -> String {
    match told.nobody() {
        Some(nobody) => format!("alerts: {nobody} (`moi init` asks how this server should tell you)"),
        None => format!("alerts: {}", told.sentence()),
    }
}

/// One line for each part in use that does not work on this system (`moi doctor` has the rest). Without
/// a configuration nothing is in use yet.
fn not_working(host: &dyn Host, config: Option<&crate::config::Config>) -> Vec<String> {
    let Some(config) = config else { return Vec::new() };
    let system = crate::system::detect(host);
    let mut lines: Vec<String> = crate::system::parts::survey(host, &system, Some(config))
        .iter()
        .filter(|finding| finding.broken())
        .map(crate::system::parts::Finding::line)
        .collect();
    // Beszel, as the daemon's last look found it (ARCHITECTURE.md § Beszel): nothing is asked here
    if config.beszel.enabled
        && let Ok(db) = StateDir::new(PathBuf::from(&config.state.dir)).open_db(host)
        && let Some(standing) = crate::beszel::standing(&db)
    {
        lines.extend(standing.problem().map(|problem| format!("metrics: {problem}")));
        lines.extend(standing.waiting.iter().map(|(what, command)| format!("metrics: {what} `{command}`")));
    }
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    if host.exists(&state.db())
        && let Ok(db) = state.open_db(host)
    {
        lines.extend(
            crate::routes::recheck::kept(&db)
                .iter()
                .map(|wrong| format!("routes: {} (`{}`)", wrong.line(), wrong.command())),
        );
    }
    lines
}

/// `moi doctor`: what this system is, and for each part of moi whether it works here. It needs no
/// configuration (it can be run before `moi init`), and changes nothing but what the user says yes to.
fn doctor(cli: &Cli, fix: bool, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::system::parts;
    let system = crate::system::detect(host.as_ref());
    let paths = cli.paths();
    let exists = host.exists(&paths.config);
    let config = crate::config::load(host.as_ref(), &paths).ok().filter(|_| exists).map(|loaded| loaded.config);
    let mut findings = parts::survey(host.as_ref(), &system, config.as_ref());
    if cli.json {
        let mut doc = parts::json(host.as_ref(), &system, &findings);
        doc["ok"] = json!(true);
        doc["selinux"] =
            json!({ "mode": crate::selinux::mode(host.as_ref()), "denials": crate::selinux::denials(host.as_ref()) });
        if let Some(config) = config.as_ref().filter(|config| config.monitors.kuma.enabled)
            && let Ok(kuma) = crate::monitors::connect(&host, config)
            && !kuma.version.is_empty()
        {
            doc["kuma"] = json!({ "version": kuma.version });
        }
        doc["firewall"] = match &config {
            Some(config) => {
                json!(crate::firewall::ports::look(&host, config, &StateDir::new(PathBuf::from(&config.state.dir))))
            }
            None => json!({ "in_charge": crate::firewall::ports::in_charge(host.as_ref(), None) }),
        };
        print_json(out, &doc);
    } else {
        let server = crate::host::short_hostname(host.as_ref());
        // the links bucket, asked once: its answer is the part's, and below what doctor --fix offers
        let share_tried = config.as_ref().filter(|c| c.context.share.enabled).and_then(|config| {
            let bucket = crate::context::share::Bucket::new(&host, &config.context.share).ok()?;
            Some(match bucket.list() {
                Ok(_) => Ok(()),
                Err(e) => {
                    let refused = crate::context::share::Bucket::refused(&e);
                    Err((refused, bucket.explained(e)))
                }
            })
        });
        let mut extra: Vec<(&str, String)> = Vec::new();
        if let Some(Err((_, why))) = &share_tried {
            let why = match why {
                Error::Share(why) => why.clone(),
                other => other.to_string(),
            };
            extra.push(("record", format!("context share does not work: {why}")));
        }
        parts::with_problems(&mut findings, crate::screen::read(host.as_ref()).as_ref(), &extra);
        let _ = write!(out, "{}", parts::overview(&server, &system, &findings));
        if exists && config.is_none() {
            let _ = writeln!(
                out,
                "\n{} does not load, so no part counts as in use: `moi config check` says what is wrong in it.",
                paths.config.display()
            );
        }
        // which ports moi opened in the firewall in charge, and what SELinux refused lately
        if let Some(config) = &config {
            let state = StateDir::new(PathBuf::from(&config.state.dir));
            let standing = crate::firewall::ports::look(&host, config, &state);
            if standing.in_charge != crate::firewall::ports::Charge::Nobody {
                let _ = writeln!(out, "\nFirewall: {}.", standing.phrase());
                for line in standing.ports() {
                    let _ = writeln!(out, "  {line}");
                }
            }
        }
        let _ = write!(out, "{}", crate::selinux::report(host.as_ref()));
        // which Uptime Kuma is in front of moi, and what it does with moi's monitors: the same for
        // every version, since no monitor of moi's has a repeat
        if let Some(config) = config.as_ref().filter(|config| config.monitors.kuma.enabled)
            && let Ok(kuma) = crate::monitors::connect(&host, config)
            && !kuma.version.is_empty()
        {
            let _ = writeln!(out, "\n{}.", crate::monitors::alerts_line(&kuma.version));
        }
        // the router's port for devbox, tried from outside the home once a day
        if let Some(config) = &config {
            let state = StateDir::new(PathBuf::from(&config.state.dir));
            if host.exists(&state.db())
                && let Ok(db) = state.open_db(host.as_ref())
            {
                let now = crate::routes::unix(host.as_ref());
                let kept = crate::devbox::router::kept(&db);
                let zone = crate::daemon::zone::load(host.as_ref());
                let said = crate::devbox::router::prove_daily(&host, config, &paths, &db, now)
                    .map(|proved| proved.line())
                    .or_else(|| kept.problem.clone().map(|(why, _)| why))
                    .or_else(|| kept.reached_line(&zone));
                if let Some(said) = said {
                    let _ = writeln!(out, "\nRouter: {said}.");
                }
            }
        }
        let mut fixed = fix && fix_what_loses_nothing(host.as_ref(), &paths, &findings, config.as_ref(), out);
        // moi's tunnel connector: said first, as nothing that leads a name to this server works without it
        if let crate::cloudflare::tunnel::Standing::NotConnected(why) = crate::cloudflare::tunnel::standing(&host) {
            let _ = writeln!(
                out,
                "\nmoi's tunnel connector ({}) is not connected to Cloudflare, so no public name of moi's reaches this server: {why}",
                crate::cloudflare::tunnel::SERVICE
            );
            if fix {
                match crate::cloudflare::tunnel::repair(&host) {
                    Ok(connections) => {
                        let _ = writeln!(out, "It is connected again ({connections} connections to Cloudflare).");
                        fixed = true;
                    }
                    Err(why) => {
                        let _ = writeln!(out, "{why}");
                    }
                }
            } else {
                let _ = writeln!(
                    out,
                    "`moi doctor --fix` takes a free port for it, starts it again and waits until it connects."
                );
            }
        }
        // the names moi keeps, asked as they are served: one saved before its checks existed is found here
        if let Some(config) = &config {
            fixed |= recheck_names(&host, config, fix, out);
            doubled_names(&host, &paths, out);
            names_to_take_over(&host, &paths, out);
            two_proxies(&host, &paths, out);
            instead_of_watchtower(&host, &paths, out);
        }
        // what is nobody's and still works: asked about once, at a terminal; the rest goes by itself
        if let Some(config) = &config
            && host.at_terminal()
            && !cli.json
        {
            let state = StateDir::new(PathBuf::from(&config.state.dir));
            if let Ok(db) = state.open_db(host.as_ref()) {
                crate::clean::offer_each(&host, config, &state, &db, "moi doctor", out);
            }
        }
        // a daemon of another release than the one installed: started again with `--fix`
        if let Some(status) = crate::daemon::ask(host.as_ref(), &json!({ "cmd": "status" }))
            && let Some(line) = daemon_outdated(&status)
        {
            if fix {
                let runs = status["version"].as_str().unwrap_or_default().to_string();
                match host.run(&crate::host::Cmd::new("systemctl").args(["restart", "moi.service"])) {
                    Ok(done) if done.status == 0 => {
                        crate::talk::changed(
                            host.as_ref(),
                            crate::talk::Change::new(
                                crate::talk::Place::Server,
                                "moi's daemon (moi.service)",
                                "`moi doctor --fix`: it ran another release than the one installed",
                            )
                            .before(format!("runs moi {runs}"))
                            .after(format!("runs moi {}", env!("CARGO_PKG_VERSION")))
                            .undo("none needed: it is the release installed"),
                        );
                        fixed = true;
                    }
                    _ => {
                        let _ = writeln!(out, "{line}; it could not be started again");
                    }
                }
            } else {
                let _ = writeln!(out, "{line}");
            }
        }
        // each use of the R2 keys is tried, not only claimed: the links bucket here
        if let (Some(config), Some(tried)) = (config.as_ref(), &share_tried) {
            match tried {
                Ok(()) => {
                    let _ = writeln!(
                        out,
                        "context share: works (the bucket {} takes its keys)",
                        config.context.share.bucket
                    );
                }
                Err((refused, why)) => {
                    let _ = match why {
                        Error::Share(why) => writeln!(out, "context share: does not work: {why}"),
                        other => writeln!(out, "context share: does not work: {other}"),
                    };
                    // doctor --fix asks the question itself, as `moi context share` does,
                    // instead of sending the user there
                    if fix && *refused && host.at_terminal() && !cli.json {
                        let question = share_again(&config.context.share.bucket).yes(
                            "moi asks for the bucket and its keys (or makes its own with the Cloudflare token it has), tries them, and writes [context.share]",
                        );
                        if crate::talk::ask_yes_no(host.as_ref(), &question, true) == Some(true) {
                            let loaded = crate::config::load(host.as_ref(), &paths)?;
                            match crate::context::share::setup::run(&host, &paths, &loaded, true, out) {
                                Ok(_) => {
                                    let _ =
                                        writeln!(out, "context share: set up again; `moi context share` makes a link");
                                    fixed = true;
                                }
                                Err(why) => {
                                    let _ = writeln!(out, "context share: not set up again: {why}");
                                }
                            }
                        }
                    }
                }
            }
        }
        // the INPUT chain, where a port to this server is let in, on a server whose firewall is moi's own
        // but leaves it out: said, and with --fix at a terminal asked, never sent to moi.toml
        if let Some(config) = config.as_ref()
            && crate::firewall::input::missing(host.as_ref(), config)
        {
            let what = if crate::devbox::enabled(host.as_ref(), config) {
                "devbox's ports (SSH, DevRex and the editor)"
            } else {
                "the ports moi lets in"
            };
            if fix && host.at_terminal() && !cli.json {
                let state = StateDir::new(PathBuf::from(&config.state.dir));
                match crate::firewall::input::ensure(&host, &paths, config, &state, (what, "")) {
                    Ok(_) => {
                        let _ = writeln!(
                            out,
                            "firewall: moi's firewall owns INPUT now, with the rules it had: it can let {what} in"
                        );
                        fixed = true;
                    }
                    Err(why) => {
                        let _ = writeln!(out, "firewall: {why}");
                    }
                }
            } else {
                let _ = writeln!(
                    out,
                    "firewall: nothing is let in for {what}: moi's firewall does not own the INPUT chain, where a port to this server is let in. `moi doctor --fix` at a terminal shows the rules INPUT has and asks whether moi's firewall may own it"
                );
            }
        }
        // a server held up by its swap: the setting is the kernel's, so it is the user's to change
        if crate::screen::read(host.as_ref())
            .is_some_and(|facts| facts.problems.iter().any(|p| p.what.contains(crate::checks::SWAP_READ_BACK)))
        {
            let _ = write!(out, "\n{}", crate::checks::swap_steps(host.as_ref()).render(crate::talk::width()));
        }
        if parts::offer(host.as_ref(), &system, &findings, config.is_some(), fix, out) || fixed {
            findings = parts::survey(host.as_ref(), &system, config.as_ref());
            let _ = write!(out, "\n{}", parts::overview(&server, &system, &findings));
        }
        // a stack of the boot list the user stopped: whether to take it off, asked once
        if let Some(config) = &config
            && let Ok(db) = StateDir::new(PathBuf::from(&config.state.dir)).open_db(host.as_ref())
        {
            // an app of the user's that does not fit moi: whether moi's own replaces it, asked once
            if fix && !cli.json {
                crate::fit::ask_in_doctor(&host, &paths, config, &db, out)?;
            }
            crate::cloudflare::rivals::ask_in_the_way(&host, config, &paths, &db, out);
            crate::boot::ask_about_stopped(&host, config, &paths, &db, out);
            // the monitors moi paused: whether to delete each now, asked of somebody at a terminal
            if config.monitors.kuma.enabled
                && host.at_terminal()
                && !crate::monitors::paused(host.as_ref(), &db).is_empty()
            {
                ask_about_paused_monitors(&host, config, &paths, &db, out);
            }
            // a card of the user's in Homepage that opens one of moi's names and shows another
            // container: asked once, here too
            if fix
                && host.at_terminal()
                && !cli.json
                && config.homepage.on()
                && let Ok(loaded) = crate::config::load(host.as_ref(), &paths)
            {
                let state = StateDir::new(PathBuf::from(&config.state.dir));
                let cx = crate::routes::Cx { host: &host, loaded: &loaded, state: &state, db: &db };
                let docker = crate::docker::Docker::new(Arc::clone(&host));
                if let Some(summary) = crate::homepage::cards::keep(&cx, &docker).and_then(|synced| synced.summary()) {
                    let _ = writeln!(out, "moi: {}", loaded.masker.mask(&summary));
                }
            }
        }
    }
    if findings.iter().any(parts::Finding::broken) { Err(Error::ProblemsFound) } else { Ok(()) }
}

/// A part of moi switched off in `moi.toml` (`enabled = false`) that a command needs.
struct Switch {
    section: &'static str,
    key: &'static str,
    /// What it is: "the devbox integration".
    what: &'static str,
    /// What being off means now.
    off: &'static str,
    /// What switching it on does.
    on: &'static str,
    /// The command that asks, typed as the user types it.
    command: &'static str,
}

/// Nobody edits `moi.toml`: a part switched off that a command needs is asked about at a terminal; a
/// yes switches it on, as a change whose undo is one `moi undo`. Without a terminal, or after a no,
/// the error names the command that asks.
fn switch_on(host: &Arc<dyn Host>, paths: &crate::config::Paths, switch: &Switch) -> Result<(), Error> {
    asked_to_switch(host, paths, switch)?;
    set_switch(host, paths, switch)
}

/// [`switch_on`]'s question: `Ok` after a yes.
fn asked_to_switch(host: &Arc<dyn Host>, paths: &crate::config::Paths, switch: &Switch) -> Result<(), Error> {
    let Switch { section, key, what, off, on, command } = switch;
    let stays = format!(
        "{what} is switched off ({section}.{key} = false), and nothing was changed: `{command}` at a terminal asks whether to switch it on"
    );
    if !host.at_terminal() {
        return Err(Error::Usage(stays));
    }
    let question = crate::talk::Question::yes_no(
        format!("{what}, switched off"),
        "Switch it on?",
        format!("it stays off, and nothing runs. `{command}` asks again."),
    )
    .now(format!("{section}.{key} = false in {}: {off}.", paths.config.display()))
    .yes(format!("moi sets {section}.{key} to true in {}: {on}.", paths.config.display()))
    .undo(crate::undo::LISTED);
    if crate::talk::ask_yes_no(host.as_ref(), &question, false) != Some(true) {
        return Err(Error::Usage(stays));
    }
    Ok(())
}

/// [`switch_on`]'s change: `section.key` true in `moi.toml`, kept only where the file still loads.
fn set_switch(host: &Arc<dyn Host>, paths: &crate::config::Paths, switch: &Switch) -> Result<(), Error> {
    let Switch { section, key, what, .. } = switch;
    crate::init::edit::apply(host.as_ref(), paths, |text| crate::init::edit::set(text, section, key, "true"))?;
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("{section}.{key} in {}", paths.config.display()),
            format!("you said yes to switching {what} on"),
        )
        .before("false")
        .after("true")
        .undo(crate::undo::command(crate::undo::Action::ConfigSet {
            section: (*section).to_string(),
            key: (*key).to_string(),
            value: Some("false".to_string()),
        })),
    );
    Ok(())
}

/// `moi doctor` at a terminal: each monitor moi paused, and whether to delete it now. Only those are
/// synced; the rest stays for `moi monitors sync` and the daemon.
fn ask_about_paused_monitors(
    host: &Arc<dyn Host>,
    config: &crate::config::Config,
    paths: &Paths,
    db: &crate::state::db::Db,
    out: &mut dyn Write,
) {
    use crate::monitors;
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    let paused: Vec<String> =
        monitors::bindings(db).unwrap_or_default().into_iter().filter(|b| b.paused_by_moi).map(|b| b.owner).collect();
    let keep = |owner: &str| paused.iter().any(|p| p == owner);
    let synced = crate::secret::kuma_login(host, config, paths, true).and_then(|mut kuma| {
        monitors::sync(host, config, &state, db, &mut kuma, &keep, &mut |_| None, &mut |gone| {
            monitors::put_gone(host.as_ref(), gone)
        })
    });
    if let Err(e) = synced {
        let _ = writeln!(out, "monitors: the paused ones were not asked about ({e}): `moi monitors sync` asks");
    }
}

/// The question `moi context share` and `moi doctor --fix` ask when the links bucket refuses its keys;
/// each says its own yes.
fn share_again(bucket: &str) -> crate::talk::Question {
    crate::talk::Question::yes_no(
        "The links bucket of `moi context share`",
        "Set it up again?",
        "nothing changes: [context.share] stays as it is, and sharing fails the same way until it is set up again.",
    )
    .now(format!("the bucket {bucket} refuses what [context.share] holds, so no link can be made"))
    .undo("`moi log` shows each setting it writes with how it was before, and `moi undo` lists each with the code that puts it back")
}

/// A Watchtower beside moi's own updates: whether moi takes its list over, and whether it goes.
fn instead_of_watchtower(host: &Arc<dyn Host>, paths: &Paths, out: &mut dyn Write) {
    let Ok(loaded) = crate::config::load(host.as_ref(), paths) else { return };
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if !host.exists(&state.db()) {
        return;
    }
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let cx = crate::routes::Cx { host, loaded: &loaded, state: &state, db: &db };
    for line in crate::updates::watchtower::settle(&cx, &crate::docker::Docker::new(Arc::clone(host))) {
        let _ = writeln!(out, "\n{}", loaded.masker.mask(&line));
    }
}

/// Another reverse proxy beside moi's Traefik: which of them carries the names is asked at a terminal.
fn two_proxies(host: &Arc<dyn Host>, paths: &Paths, out: &mut dyn Write) {
    let Ok(loaded) = crate::config::load(host.as_ref(), paths) else { return };
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if !host.exists(&state.db()) {
        return;
    }
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let cx = crate::routes::Cx { host, loaded: &loaded, state: &state, db: &db };
    for line in crate::proxy::own::settle(&cx, &docker) {
        let _ = writeln!(out, "\n{}", loaded.masker.mask(&line));
    }
}

fn names_to_take_over(host: &Arc<dyn Host>, paths: &Paths, out: &mut dyn Write) {
    let Ok(loaded) = crate::config::load(host.as_ref(), paths) else { return };
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if !host.exists(&state.db()) {
        return;
    }
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let cx = crate::routes::Cx { host, loaded: &loaded, state: &state, db: &db };
    let opened = crate::routes::open(&cx, &docker, false).ok();
    let mut book = crate::routes::Book::load(&db);
    let Ok(seen) = crate::routes::lan::look(&cx, &docker, &mut book, opened.as_ref()) else { return };
    for one in seen.iter().filter(|s| s.over.is_some()) {
        let (Some(name), Some(source)) = (&one.name, &one.over) else { continue };
        let key = format!("{TAKE_OVER_ASKED}{name}");
        if db.setting(&key).is_some() {
            continue;
        }
        if !host.at_terminal() {
            let _ = writeln!(
                out,
                "\nNames: {name} is answered by a route moi did not make ({source}): `moi doctor` at a terminal asks once whether moi's route takes its place."
            );
            continue;
        }
        let change = crate::routes::lan::Change { ask: true, ..Default::default() };
        match crate::routes::lan::change(&cx, &docker, name, &change) {
            Ok((_, said)) => {
                db.set_setting(&key, if said.is_empty() { "no" } else { "yes" });
                for line in said {
                    let _ = writeln!(out, "\nNames: {line}.");
                }
            }
            Err(why) => {
                let _ = writeln!(out, "\nNames: {name}: {why}");
            }
        }
    }
}

/// The setting that keeps the answer to `moi doctor`'s question about a name, so it is asked once.
const TAKE_OVER_ASKED: &str = "route-take-over-asked:";

/// `moi doctor`'s look for a name moi routes that another route answers too: at a terminal, which
/// one stays; otherwise each is said, with what it leads to.
fn doubled_names(host: &Arc<dyn Host>, paths: &Paths, out: &mut dyn Write) {
    let Ok(loaded) = crate::config::load(host.as_ref(), paths) else { return };
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    if !host.exists(&state.db()) {
        return;
    }
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let cx = crate::routes::Cx { host, loaded: &loaded, state: &state, db: &db };
    let Ok(opened) = crate::routes::open(&cx, &docker, false) else { return };
    let said = if host.at_terminal() {
        crate::routes::doubles::ask(&cx, &opened)
    } else {
        crate::routes::doubles::look(&cx, &opened).iter().map(crate::routes::doubles::Double::line).collect()
    };
    for line in said {
        let _ = writeln!(out, "\nNames: {line}.");
    }
}

/// `moi doctor`'s look at the names moi keeps (`routes::recheck`): each that does not work as it is
/// saved, with the command that puts it right; with `fix`, that command is run after a yes at a
/// terminal. Whether anything was put right.
fn recheck_names(host: &Arc<dyn Host>, config: &crate::config::Config, fix: bool, out: &mut dyn Write) -> bool {
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    if !host.exists(&state.db()) {
        return false;
    }
    let Ok(db) = state.open_db(host.as_ref()) else { return false };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let book = crate::routes::Book::load(&db);
    let wrong = crate::routes::recheck::look(host, &docker, config.network.shared.as_deref(), &book, &db);
    let mut fixed = false;
    for one in &wrong {
        let _ = writeln!(out, "\nNames: {}.", one.line());
        let Some((flag, value)) = &one.fix else {
            let _ = writeln!(out, "`{}` follows the name and says where it stops.", one.command());
            continue;
        };
        if !fix {
            let _ = writeln!(out, "`{}` puts it right (`moi doctor --fix` asks first).", one.command());
            if !one.says.is_empty() {
                let _ = writeln!(out, "Then: {}.", one.says);
            }
            continue;
        }
        let undo = match (flag.as_str(), value.as_str()) {
            ("--health-key", "publishable") => format!("`moi route edit {} --health-key none`", one.name),
            // the value it has now, written out, never "<the old value>"
            (flag, _) => {
                let entry = book.entry(&one.name);
                let old = match flag {
                    "--port" => {
                        entry.map(|e| book.ports.get(&e.container).copied().unwrap_or_else(|| e.port()).to_string())
                    }
                    "--health" => {
                        entry.map(|e| if e.health.is_empty() { "none".to_string() } else { e.health.clone() })
                    }
                    _ => None,
                };
                match old {
                    Some(old) => format!("`moi route edit {} {flag} {old}`", one.name),
                    None => format!(
                        "none needed now: the change it makes says the whole command that puts {} back",
                        one.name
                    ),
                }
            }
        };
        let does =
            if one.says.is_empty() { "the name leads where its app answers".to_string() } else { one.says.clone() };
        let question = crate::talk::Question::yes_no(
            format!("The name {}", one.name),
            "Put it right?",
            format!("it stays as it is, and the screen and `moi status` say so. `{}` does it later.", one.command()),
        )
        .now(format!("{}.", one.why))
        .yes(format!("`moi route edit {} {flag} {value}`: {does}.", one.name))
        .undo(undo);
        if crate::talk::ask_yes_no(host.as_ref(), &question, true) != Some(true) {
            continue;
        }
        let edit = parse(&["route", "edit", &one.name, flag, value, "--yes"]).map_err(Error::Usage);
        match edit.and_then(|edit| dispatch(&edit, Arc::clone(host), out)) {
            Ok(()) => fixed = true,
            Err(e) => {
                let _ = writeln!(out, "{} was not put right: {e}", one.name);
            }
        }
    }
    if fixed {
        crate::routes::recheck::look(
            host,
            &docker,
            config.network.shared.as_deref(),
            &crate::routes::Book::load(&db),
            &db,
        );
        crate::daemon::judge_again(host.as_ref(), &["routes"]);
    }
    fixed
}

/// `moi doctor --fix`, before the packages: what loses nothing and needs no decision. moi's service
/// where there is a configuration and it does not run, and the label the policy has for each file
/// SELinux refused moi (or cloudflared, or devbox's gateway) lately. Whether anything changed.
fn fix_what_loses_nothing(
    host: &dyn Host,
    paths: &crate::config::Paths,
    findings: &[crate::system::parts::Finding],
    config: Option<&crate::config::Config>,
    out: &mut dyn Write,
) -> bool {
    let secrets = paths.secrets.as_path();
    let configured = config.is_some();
    let mut changed = false;
    // moi's own rules are not applied where another firewall is in charge: the setting that says
    // otherwise only misleads, and turning it off loses nothing
    if let Some(config) = config.filter(|c| c.firewall.manage)
        && crate::firewall::ports::in_charge(host, Some(config)).theirs()
    {
        match crate::firewall::ports::manage_off(host, &paths.config) {
            Ok(true) => {
                let charge = crate::firewall::ports::in_charge(host, Some(config)).name();
                crate::talk::changed(
                    host,
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("firewall.manage in {}", paths.config.display()),
                        format!("`moi doctor --fix`: {charge} is the firewall in charge here and keeps the rules, so moi's own rules would never be applied"),
                    )
                    .before("true")
                    .after(format!("false: {charge} keeps the rules"))
                    .undo(format!("none needed while {charge} is in charge: `moi firewall status` shows what it lets in")),
                );
                changed = true;
            }
            Ok(false) => {}
            Err(why) => {
                let _ = writeln!(
                    out,
                    "
{why}"
                );
            }
        }
    }
    // secrets other users may read: closed to root alone
    if let Ok(meta) = host.metadata(secrets)
        && meta.mode & 0o077 != 0
    {
        match host.set_mode(secrets, meta.mode & 0o700) {
            Ok(()) => {
                crate::talk::changed(
                    host,
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("who may read {}", secrets.display()),
                        "`moi doctor --fix`: it holds your passwords and tokens, and other users of this server could read it",
                    )
                    .before(format!("mode {:04o}: other users too", meta.mode))
                    .after(format!("mode {:04o}: only root", meta.mode & 0o700))
                    .undo(crate::undo::command(crate::undo::Action::Mode {
                        path: secrets.display().to_string(),
                        mode: meta.mode & 0o7777,
                    })),
                );
                changed = true;
            }
            Err(why) => {
                let _ = writeln!(
                    out,
                    "\n{} holds your secrets and other users may still read it: {why}. `moi doctor --fix` tries again",
                    secrets.display()
                );
            }
        }
    }
    let service_runs = host
        .run(&crate::host::Cmd::new("systemctl").args(["is-active", "--quiet", "moi.service"]))
        .is_ok_and(|done| done.success());
    let systemd = findings.iter().any(|f| f.key == "service" && f.state == crate::system::parts::State::Works);
    if configured && systemd && !service_runs {
        match crate::init::install_service(host) {
            Ok(_) => changed = true,
            Err(why) => {
                let _ = writeln!(
                    out,
                    "\nmoi.service is not running, so nothing checks or backs up this server, and it could not be started: {why}. `journalctl -u moi.service` says more"
                );
            }
        }
    }
    let mut labelled: Vec<String> = Vec::new();
    for denial in crate::selinux::denials(host) {
        let path = Path::new(&denial.on);
        if !denial.of_a_label() || !path.is_absolute() || !host.exists(path) || labelled.contains(&denial.on) {
            continue;
        }
        match crate::selinux::relabel_said(host, path) {
            // the label was the policy's already (the denial is an old one): nothing changed
            Ok(false) => {}
            Ok(true) => {
                crate::talk::changed(
                    host,
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("the SELinux label of {}", denial.on),
                        "`moi doctor --fix`: SELinux refused a program of moi's access to it, because its label was not the one SELinux's policy has for that place",
                    )
                    .before("a label the policy does not have for it")
                    .after("the label SELinux's policy has for it (`restorecon`)")
                    .undo("none needed: `restorecon` only puts back what the policy says"),
                );
                changed = true;
            }
            Err(why) => {
                let _ = writeln!(
                    out,
                    "\n{}: SELinux refused moi access to it, and its label could not be put right: {why}. `moi doctor --fix` tries again",
                    denial.on
                );
            }
        }
        labelled.push(denial.on);
    }
    changed
}

/// The user's own ports, opened with `moi firewall open`.
const BY_HAND: &str = "owner";

fn firewall(cli: &Cli, command: &FirewallCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::firewall::ports::{self, Charge, Port};
    use crate::firewall::{self, Family, State};
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let config = &loaded.config;
    let state = StateDir::new(PathBuf::from(&config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    // a port, in whichever firewall is in charge
    if let FirewallCommand::Open { port, from } | FirewallCommand::Close { port, from } = command {
        let mut wanted = Port::parse(port)
            .ok_or_else(|| Error::Usage(format!("`{port}` is not a port: write it as 8080, 8080/tcp or 53/udp")))?;
        wanted.from.clone_from(from);
        // moi's own firewall without INPUT: asked for at a terminal (opening only; nothing of moi's is
        // in a chain it does not own, so there is nothing to close)
        let taken = if matches!(command, FirewallCommand::Open { .. }) {
            let what = format!("port {port}");
            let then = format!(", then `moi firewall open {port}` again");
            crate::firewall::input::ensure(&host, &loaded.paths, config, &state, (&what, &then))?
        } else {
            config.clone()
        };
        let door = ports::ports(&host, &taken, &state, true)?;
        let change = if matches!(command, FirewallCommand::Open { .. }) {
            door.allow(BY_HAND, &wanted)?
        } else {
            door.stop(BY_HAND, &wanted)?
        };
        let in_force = door.in_force(&wanted)?;
        ports::record(&host, config, &state);
        if cli.json {
            print_json(
                out,
                &json!({ "ok": true, "in_charge": door.name(), "changed": change.changed, "in_force": in_force, "what": change.summary }),
            );
        } else {
            // a change is shown by its record, as it happens and in the summary
            if !change.changed {
                let _ = writeln!(out, "nothing changed: {}", change.summary);
            }
            // a plan has opened nothing yet: its change says what would be
            if host.planning() {
                return Ok(());
            }
            let _ = writeln!(
                out,
                "{} is {} by {} now",
                wanted.what(),
                if in_force { "let in" } else { "not let in" },
                door.name()
            );
        }
        return Ok(());
    }
    // the firewall of the system's own that runs is in charge: moi's chains are not applied next to it
    let standing = ports::record(&host, config, &state);
    if standing.in_charge.theirs() || standing.in_charge == Charge::Nobody {
        let theirs = standing.in_charge.theirs();
        if cli.json {
            print_json(
                out,
                &json!({ "ok": true, "managed": false, "in_charge": standing.in_charge, "zone": standing.zone, "opened": standing.opened }),
            );
        } else if theirs {
            let _ = writeln!(out, "in charge: {}", standing.phrase());
            for line in standing.ports() {
                let _ = writeln!(out, "  {line}");
            }
            if config.firewall.manage {
                let _ = writeln!(
                    out,
                    "moi.toml says moi manages the firewall (firewall.manage), but moi applies no rules of its own beside {}: on this server, moi doctor --fix turns that setting off",
                    standing.in_charge.name()
                );
            }
        } else {
            let _ = writeln!(
                out,
                "no firewall is in charge of this server: firewalld and ufw do not run, and moi does not manage one (firewall.manage is off)"
            );
        }
        return match command {
            FirewallCommand::Status => Ok(()),
            _ if theirs => Err(Error::Usage(ports::left_alone(standing.in_charge))),
            _ => {
                // nobody's firewall is in charge: whether moi's own is, is asked, never left to an edit
                let switch = Switch {
                    section: "firewall",
                    key: "manage",
                    what: "moi's own firewall",
                    off: "no firewall is in charge of this server, and moi applies no rules",
                    on: "moi applies the chains in firewall.chains from its rules files (written by `moi init` from the rules in force), now and after every boot; over SSH an apply is rolled back unless you confirm it",
                    command: if matches!(command, FirewallCommand::Diff) {
                        "moi firewall diff"
                    } else {
                        "moi firewall apply"
                    },
                };
                switch_on(&host, &cli.paths(), &switch)?;
                // the configuration as it is now, with moi's firewall in charge
                firewall(cli, command, host, out)
            }
        };
    }
    match command {
        FirewallCommand::Status => {
            let mut states = Vec::new();
            for family in Family::ALL {
                states.push((family, firewall::state(host.as_ref(), config, &db, family)?));
            }
            if cli.json {
                let families: Vec<_> = states.iter().map(|(f, s)| json!({ "family": f, "state": s })).collect();
                print_json(
                    out,
                    &json!({ "ok": true, "managed": true, "in_charge": standing.in_charge, "chains": config.firewall.chains, "families": families, "opened": standing.opened }),
                );
            } else {
                let _ = writeln!(out, "managed chains: {}", config.firewall.chains.join(", "));
                for (family, state) in &states {
                    let _ = writeln!(out, "{}: {}", family.name(), state.describe());
                }
                for line in standing.ports() {
                    let _ = writeln!(out, "opened by moi: {line}");
                }
            }
            if states.iter().all(|(_, s)| matches!(s, State::InSync | State::Unavailable)) {
                Ok(())
            } else {
                Err(Error::ProblemsFound)
            }
        }
        FirewallCommand::Diff => {
            let mut all = String::new();
            for family in Family::ALL {
                all.push_str(&firewall::diff(host.as_ref(), config, &db, family)?);
            }
            if cli.json {
                print_json(out, &json!({ "ok": true, "differs": !all.is_empty(), "diff": all }));
            } else if all.is_empty() {
                let _ = writeln!(
                    out,
                    "no difference: the managed chains are what moi applied, and the rules files have not changed"
                );
            } else {
                let _ = write!(out, "{all}");
            }
            if all.is_empty() { Ok(()) } else { Err(Error::ProblemsFound) }
        }
        FirewallCommand::Restore { saving } => {
            // the rules of the saving are in force already: nothing is restored, and nothing recorded
            if firewall::in_force(host.as_ref(), config, &state, saving) {
                if cli.json {
                    print_json(out, &json!({ "ok": true, "restored": [] }));
                } else {
                    let _ =
                        writeln!(out, "nothing changed: the rules in force are those of the saving {saving} already");
                }
                return Ok(());
            }
            let files = firewall::restore_saving(host.as_ref(), &state, saving)?;
            if cli.json {
                print_json(out, &json!({ "ok": true, "restored": files.iter().map(|(_, f)| f).collect::<Vec<_>>() }));
            }
            crate::talk::changed(
                host.as_ref(),
                crate::talk::Change::new(
                    crate::talk::Place::Server,
                    format!("the firewall's chains {}", config.firewall.chains.join(", ")),
                    format!("you ran `moi firewall restore {saving}`"),
                )
                .before(format!("the rules of {} and {}", config.firewall.rules_v4, config.firewall.rules_v6))
                .after(format!("the rules there were before the apply, saved in {}", firewall::saved_in(&files)))
                .undo("`moi firewall apply`"),
            );
            Ok(())
        }
        FirewallCommand::Apply => {
            // a rules file with a mistake stops it before anything is read or changed
            for family in Family::ALL {
                firewall::rules(host.as_ref(), config, family)?;
            }
            // nothing to change: nothing is applied, and nothing is recorded
            let mut differs = String::new();
            for family in Family::ALL {
                differs.push_str(&firewall::diff(host.as_ref(), config, &db, family)?);
            }
            if differs.is_empty() {
                if cli.json {
                    print_json(out, &json!({ "ok": true, "changed": false }));
                } else {
                    let _ = writeln!(
                        out,
                        "nothing to change, and nothing was changed: the managed chains are what the rules files say"
                    );
                }
                return Ok(());
            }
            let log = Logger::new(Arc::clone(&host), "moi").with_masker(loaded.masker.clone());
            let live_before: Vec<String> =
                Family::ALL.iter().map(|f| firewall::live(host.as_ref(), config, *f).unwrap_or_default()).collect();
            let firewall::Guarded { applied, saved } = match firewall::apply_guarded(&host, config, &state, &db) {
                Ok(done) => done,
                Err(e) => {
                    if matches!(&e, Error::Usage(why) if why.starts_with("not confirmed")) {
                        log.warn("firewall: rules applied over SSH were not confirmed and have been rolled back", &[]);
                    }
                    return Err(e);
                }
            };
            let summary: Vec<String> =
                applied.iter().map(|a| format!("{} rules ({})", a.rules, a.family.name())).collect();
            log.info(
                &format!("firewall: applied {} to {}", summary.join(", "), config.firewall.chains.join(", ")),
                &[],
            );
            if cli.json {
                print_json(
                    out,
                    &json!({ "ok": true, "applied": applied, "saved": saved.iter().map(|(_, f)| f).collect::<Vec<_>>() }),
                );
            }
            crate::talk::changed(
                host.as_ref(),
                crate::talk::Change::new(
                    crate::talk::Place::Server,
                    format!("the firewall's chains {}", config.firewall.chains.join(", ")),
                    format!(
                        "you ran `moi firewall apply`: the rules files {} and {} are put in force",
                        config.firewall.rules_v4, config.firewall.rules_v6
                    ),
                )
                .before("the rules that were in force (saved)")
                .after({
                    // the rules in force before and after, each family: what was added and taken away
                    let mut lines = Vec::new();
                    for (family, before) in Family::ALL.iter().zip(&live_before) {
                        let after = firewall::live(host.as_ref(), config, *family).unwrap_or_default();
                        let changed = firewall::changed_lines(&crate::state::diff::unified(before, &after, 0));
                        if !changed.is_empty() {
                            lines.push(format!("{}:\n{changed}", family.name()));
                        }
                    }
                    if lines.is_empty() {
                        format!("{}; the rules in force are the same as before", summary.join(", "))
                    } else {
                        format!("{}; the rules that differ:\n{}", summary.join(", "), lines.join("\n"))
                    }
                })
                .copy(firewall::saved_in(&saved))
                .undo(firewall::put_back(&saved)),
            );
            Ok(())
        }
        FirewallCommand::Open { .. } | FirewallCommand::Close { .. } => Ok(()),
    }
}

fn init(cli: &Cli, args: &InitArgs, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::init::{self, groups};
    use crate::talk::{Change, Place};
    let paths = cli.paths();
    // what this system is and which parts of moi work on it, before anything else
    let system = crate::system::detect(host.as_ref());
    if !system.systemd {
        return Err(Error::Usage(
            "moi runs as a systemd service, and this system does not run systemd: it cannot be set up here (`moi doctor` says what moi sees)".to_string(),
        ));
    }
    if !cli.json {
        use crate::system::parts;
        let exists = host.exists(&paths.config);
        let config = crate::config::load(host.as_ref(), &paths).ok().filter(|_| exists).map(|loaded| loaded.config);
        let findings = parts::survey(host.as_ref(), &system, config.as_ref());
        let server = crate::host::short_hostname(host.as_ref());
        // `moi init <group>` is about that group: the whole table is plain `moi init`'s, about 80
        // lines that a named run does not print before its own question
        if args.groups.is_empty() || config.is_none() {
            let _ = writeln!(out, "{}", parts::overview(&server, &system, &findings));
        }
        // the same installation `moi doctor` offers; a dry run and `--yes` ask nothing
        if !args.dry_run && !args.yes && parts::offer(host.as_ref(), &system, &findings, config.is_some(), false, out) {
            let _ = writeln!(out);
        }
    }
    let found = init::discover(&host);
    let first = !host.exists(&paths.config);
    // a set-up server: the dry run takes the real run's path as far as it goes without answers, the
    // groups as they stand and what a run would ask; the whole file is shown only where there is none
    if args.dry_run && !first {
        crate::config::load(host.as_ref(), &paths)?;
        let flags = groups::Flags { yes: true, json: cli.json, ..groups::Flags::default() };
        let session = groups::Session {
            host: &host,
            paths: &paths,
            flags: &flags,
            found: &found,
            change: false,
            first,
            out: &mut Vec::new(),
            open: Vec::new(),
            cleanup: None,
            linked: false,
        };
        let standings = groups::standings(&session);
        let would_ask: Vec<(&groups::Group, Vec<String>)> = standings
            .iter()
            .filter(|(group, standing)| {
                !standing.missing.is_empty() && (args.groups.is_empty() || args.groups.iter().any(|g| g == group.key))
            })
            .map(|(group, standing)| (*group, standing.missing.clone()))
            .collect();
        let overview = groups::overview(&session, args.verbose, &[]);
        if cli.json {
            let groups_json: serde_json::Map<String, serde_json::Value> =
                standings.iter().map(|(group, standing)| (group.key.to_string(), json!(standing))).collect();
            let keys: Vec<&str> = would_ask.iter().map(|(group, _)| group.key).collect();
            print_json(
                out,
                &json!({ "ok": true, "written": false, "config": paths.config, "groups": groups_json, "would_ask": keys }),
            );
            return Ok(());
        }
        let _ = writeln!(
            out,
            "{} is there, and `moi init` never writes over it. Each group of it (the word in brackets is its name; ✓ set, • to do):",
            paths.config.display()
        );
        for line in overview {
            let _ = writeln!(out, "  {line}");
        }
        if would_ask.is_empty() {
            let _ = writeln!(out, "\nNothing to do: a run would change nothing.");
        } else {
            let asks = groups::still_missing_text(&would_ask).replacen("still missing", "a run would ask about", 1);
            let _ = writeln!(out, "\n{asks}\nNothing changes without your answers to those questions.");
        }
        return Ok(());
    }
    if args.dry_run {
        let observed = init::observed::observe(&host, &found, false);
        let text = init::config_text(&found, &observed, None);
        let files: Vec<&PathBuf> = observed.files.iter().map(|(path, _, _)| path).collect();
        let asked: Vec<&str> = groups::askable();
        if cli.json {
            print_json(
                out,
                &json!({ "ok": true, "written": false, "found": found, "config": text, "files": files, "unanswered": observed.unanswered, "asks": asked }),
            );
        } else {
            let _ = writeln!(out, "{} would be:\n", paths.config.display());
            let _ = write!(out, "{text}");
            let _ = writeln!(out);
            let why = "the first `moi init` on this server writes what it found";
            let mut would = Vec::new();
            if first {
                would.push(
                    Change::new(Place::Server, paths.config.display().to_string(), why)
                        .before("none: no such file")
                        .after("the configuration above")
                        .undo("`moi uninstall` asks whether it goes"),
                );
                for path in &files {
                    would.push(
                        Change::new(Place::Server, path.display().to_string(), why)
                            .before("none: no such file")
                            .after("the firewall's rules as they are now, so that moi's first apply changes nothing")
                            .undo("`moi uninstall` asks whether it goes"),
                    );
                }
                if !host.exists(&paths.secrets) {
                    would.push(
                        Change::new(Place::Server, paths.secrets.display().to_string(), why)
                            .before("none: no such file")
                            .after("a file only root can read, for the passwords and keys moi is given")
                            .undo("`moi uninstall` asks whether it goes"),
                    );
                }
                would.push(
                    Change::new(
                        Place::Server,
                        init::UNIT_PATH,
                        "moi runs as a service: its checks, backups and monitors",
                    )
                    .before(if host.exists(Path::new(init::UNIT_PATH)) {
                        format!("{} there", init::UNIT_PATH)
                    } else {
                        "none: no such file".to_string()
                    })
                    .after("enabled and running")
                    .undo("`moi uninstall`"),
                );
            }
            for change in &would {
                let _ = writeln!(out, "{}", change.would());
            }
            let _ = writeln!(out, "\nand `moi init` would then ask about:");
            let _ =
                writeln!(out, "{}", groups::menu().lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n"));
        }
        return Ok(());
    }
    let flags = groups::Flags {
        yes: args.yes,
        json: cli.json,
        network: args.network.clone(),
        proxy: (args.proxy || args.no_proxy).then_some(args.proxy),
        backup_dir: args.backup_dir.clone(),
        login_screen: args.login_screen,
        ending: args.ending.clone(),
        domain: args.domain.clone(),
        ask_catch_all: args.ask_catch_all,
        alerts_flags: args.alerts.clone(),
        app_flags: args.app.clone(),
        beszel_flags: args.beszel.clone(),
        homepage_flags: args.homepage.clone(),
        adguard: args.adguard.clone(),
    };
    let mut unanswered: Vec<String> = Vec::new();
    if first {
        // the first configuration: what the machine shows, written before the first question
        let observed = init::observed::observe(&host, &found, !args.yes);
        // nothing is written if the service could not be installed afterwards
        init::binary(host.as_ref())?;
        let text = init::config_text(&found, &observed, None);
        let dir = paths.config.parent().unwrap_or(Path::new("/etc/moi"));
        host.create_dir_all(dir, 0o755).map_err(|e| Error::host(format!("cannot create {}", dir.display()), e))?;
        host.write(&paths.config, text.as_bytes(), 0o644)
            .map_err(|e| Error::host(format!("cannot write {}", paths.config.display()), e))?;
        let why = "the first `moi init` on this server writes what it found";
        let delete = |path: &Path| crate::undo::file(path, None);
        crate::talk::changed(
            host.as_ref(),
            Change::new(Place::Server, paths.config.display().to_string(), why)
                .before("none: no such file")
                .after("moi's configuration, written from what runs here; the questions that follow change it")
                .undo(delete(&paths.config)),
        );
        for (path, content, mode) in &observed.files {
            if let Some(parent) = path.parent() {
                host.create_dir_all(parent, 0o755)
                    .map_err(|e| Error::host(format!("cannot create {}", parent.display()), e))?;
            }
            host.write(path, content, *mode).map_err(|e| Error::host(format!("cannot write {}", path.display()), e))?;
            crate::talk::changed(
                host.as_ref(),
                Change::new(Place::Server, path.display().to_string(), why)
                    .before("none: no such file")
                    .after("the firewall's rules as they are now, so that moi's first apply changes nothing")
                    .undo(delete(path)),
            );
        }
        if !host.exists(&paths.secrets) {
            let note = "# secrets.toml — the values behind the `secret:NAME` references in moi.toml, as NAME = \"value\".\n# Only root can read this file; moi never prints what is in it.\n";
            host.write(&paths.secrets, note.as_bytes(), 0o600)
                .map_err(|e| Error::host(format!("cannot write {}", paths.secrets.display()), e))?;
            crate::talk::changed(
                host.as_ref(),
                Change::new(Place::Server, paths.secrets.display().to_string(), why)
                    .before("none: no such file")
                    .after("a file only root can read, for the passwords and keys moi is given; empty for now")
                    .undo(delete(&paths.secrets)),
            );
        }
        unanswered = observed.unanswered;
    }
    // what is there must be a configuration moi accepts
    let mut before = crate::config::load(host.as_ref(), &paths)?;
    // a path declared without its reason gets the one this look finds, as a first run writes it
    if !first && !args.dry_run {
        let bare: Vec<&String> = before
            .config
            .data
            .fungible
            .iter()
            .filter(|path| !before.config.data.fungible_reason.contains_key(*path) && found.fungible.contains(path))
            .collect();
        for path in &bare {
            let why = init::fungible_why(&found, path);
            let said = "`moi init` found why it can be had again, and it had no reason";
            crate::audit::large::give_reason(host.as_ref(), &paths, &before.config, path, &why, said)?;
        }
        if !bare.is_empty() {
            before = crate::config::load(host.as_ref(), &paths)?;
        }
    }
    let suggestions = if first { Vec::new() } else { init::suggestions(&found, &before.config) };
    let mut session = groups::Session {
        host: &host,
        paths: &paths,
        flags: &flags,
        found: &found,
        change: false,
        first,
        out,
        open: Vec::new(),
        cleanup: None,
        linked: false,
    };
    // a later run: what is set, what is missing, and the groups the user wants to change
    let askable = groups::askable();
    if let Some(unknown) = args.groups.iter().find(|g| !askable.contains(&g.as_str())) {
        return Err(Error::Usage(format!(
            "`{unknown}` is not a group of moi init, so nothing was asked. The groups:\n{}",
            groups::menu().lines().map(|l| format!("  {l}")).collect::<Vec<_>>().join("\n")
        )));
    }
    let mut chosen: Vec<String> = args.groups.clone();
    if !first && !cli.json {
        let named_only = !args.groups.is_empty();
        session.tell(&if named_only {
            format!(
                "{} is there. The group{} you named:",
                paths.config.display(),
                if args.groups.len() == 1 { "" } else { "s" }
            )
        } else {
            format!(
                "{} is there. Each group of it (the word in brackets is its name; ✓ set, • to do):",
                paths.config.display()
            )
        });
        for line in groups::overview(&session, args.verbose, &args.groups) {
            // a short line is cut to the width; every line of `--verbose` is wrapped
            if args.verbose {
                session.tell(&format!("  {line}"));
            } else {
                session.say(&format!("  {line}"));
            }
        }
        let missing = groups::standings(&session).iter().any(|(_, standing)| !standing.missing.is_empty());
        if !missing {
            session.tell("Nothing to do.");
        }
        if chosen.is_empty() && !args.yes && host.at_terminal() {
            let question = crate::talk::Question::text(
                "Change a group as well?",
                "Group names, or Enter to go on:",
                if missing {
                    "only the groups marked • are asked about".to_string()
                } else {
                    "nothing is asked, and nothing changes".to_string()
                },
            )
            .now("each group is above; one you do not name is not asked about and does not change (`moi init --verbose` shows all each holds).")
            .yes(format!(
                "the groups you name (with spaces between them) are asked again, from the start:\n{}",
                groups::menu()
            ));
            if let groups::Reply::Said(answer) = session.answer(&question) {
                chosen =
                    answer.split([' ', ',']).filter(|w| groups::askable().contains(w)).map(str::to_string).collect();
            }
        }
    }
    // each group this run asks is a step of it, numbered from the first to the last
    // groups named on the command line are the run's, and nothing else; the passwords and keys first
    let named = !args.groups.is_empty();
    let plan = groups::planned(&session, &chosen, named);
    let of = plan.len() + 1;
    let run = |session: &mut groups::Session<'_>, stage: groups::Stage| -> Result<(), Error> {
        for (n, planned) in plan.iter().enumerate().filter(|(_, p)| p.group.stage == stage) {
            groups::step(session, planned, n + 2, of, &chosen)?;
        }
        Ok(())
    };
    // what was written and found, before the first question about it
    if first && !cli.json {
        let mut seen = vec![
            init::count(found.disks.len(), "disk", "disks"),
            init::count(found.data_roots.len(), "directory with data", "directories with data"),
        ];
        if found.docker {
            seen.push("Docker".to_string());
        }
        if let Some(url) = &found.kuma_url {
            seen.push(format!("Uptime Kuma at {url}"));
        }
        session.tell(&format!("moi found on this server: {}.", seen.join(", ")));
    }
    if !cli.json {
        for (device, why) in &found.disks_left_out {
            session.tell(&format!("{device} is not checked for disk health (SMART): {why}."));
        }
    }
    init::credentials::section(&mut session, &plan, named, 1, of)?;
    run(&mut session, groups::Stage::Configuration)?;
    // the snapshot and the service, with the configuration as the groups left it: on the first run,
    // and for a configuration that was written by hand or came back with a restore and has no service
    let loaded = crate::config::load(host.as_ref(), &paths)?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let mut service: Option<String> = None;
    let mut snapshot_files: Option<usize> = None;
    if first || (!host.exists(Path::new(init::UNIT_PATH)) && init::binary(host.as_ref()).is_ok()) {
        state.ensure(host.as_ref())?;
        let db = state.open_db(host.as_ref())?;
        if first || !host.exists(&state.snapshot()) {
            let (report, _) =
                crate::snapshot::capture(&host, &Arc::new(loaded.config.clone()), &state, &db, &loaded.masker)?;
            snapshot_files = Some(report.stable_files);
            crate::talk::changed(
                host.as_ref(),
                Change::new(
                    Place::Server,
                    format!("the history of this server in {}", state.state().display()),
                    "the first `moi init`: every later change of the server is told from this one",
                )
                .before("none: no snapshot of this server yet")
                .after(format!("a first snapshot: {} files of its setup", report.stable_files))
                .undo("`moi uninstall` asks whether the history goes too"),
            );
        }
        // the service last: its first act is a check cycle, and it should find the snapshot there; this
        // boot is on record first, so that the service's first start is not taken for one
        crate::daemon::record_boot(host.as_ref(), &db)?;
        service = Some(init::install_service(host.as_ref())?);
    }
    if !cli.json && !unanswered.is_empty() {
        session.tell(&format!(
            "\nThese apps did not answer when moi asked them just now, so moi does not ask them whether they are well yet (their lines in [checks.services] of {} start with #; remove the # once they answer):",
            paths.config.display()
        ));
        for app in &unanswered {
            session.tell(&format!("  {app}"));
        }
    }
    // init ends with the daemon running: one stopped before an upgrade (or by hand) is started again,
    // unless the user masked it or said --no-start
    if service.is_none() {
        init::start_daemon(&mut session, args.no_start);
    }
    // what needs the service: the screen at login, and at the very end the cleanup
    if let Ok(binary) = init::binary(host.as_ref()) {
        // a screen at login that is there is kept as it is, with this binary, without a question: an
        // update of the system may have brought its own text back
        if crate::screen::login::installed(host.as_ref()) {
            crate::screen::login::install(host.as_ref(), binary)?;
        }
        run(&mut session, groups::Stage::Running)?;
    } else if plan.iter().any(|p| p.group.key == "cleanup") {
        session.cleanup = Some(
            "moi is not installed where a service can start it, so the cleanup did not run: `moi clean` once it is"
                .to_string(),
        );
    }
    let open = std::mem::take(&mut session.open);
    let cleanup = session.cleanup.take();
    // what a run that named its groups did not ask about, with the command that does
    let still = if named { groups::still_missing(&session, &plan) } else { Vec::new() };
    let still_keys: Vec<&str> = still.iter().map(|(group, _)| group.key).collect();
    if cli.json {
        let standings: serde_json::Map<String, serde_json::Value> = groups::standings(&session)
            .into_iter()
            .map(|(group, standing)| (group.key.to_string(), json!(standing)))
            .collect();
        let mut document = json!({ "ok": true, "written": first, "config": paths.config, "groups": standings, "open": open, "still_missing": still_keys });
        if first {
            document["secrets"] = json!(paths.secrets);
            document["found"] = json!(found);
            document["unanswered"] = json!(unanswered);
            document["snapshot_files"] = json!(snapshot_files);
            document["service"] = json!(service);
        } else {
            document["suggestions"] = json!(suggestions);
        }
        print_json(session.out, &document);
        return Ok(());
    }
    if !open.is_empty() {
        session.say("\nleft open:");
        for line in &open {
            session.tell(&format!("  {line}"));
        }
    }
    if let Some(cleanup) = &cleanup {
        session.tell(&format!("\nThe cleanup: {cleanup}."));
    }
    if !still.is_empty() {
        session.tell(&format!("\n{}", groups::still_missing_text(&still)));
    }
    if first {
        session.say("\nnext:");
        let mut next = vec![
            ("moi".to_string(), "how the server is, at a glance"),
            ("moi audit".to_string(), "what is not backed up, or would not survive a reboot"),
            (format!("less {}", state.context().display()), "this server, described for an AI assistant"),
        ];
        if found.kuma_url.is_some() {
            next.push(("moi monitors sync --dry-run".to_string(), "what Uptime Kuma would be given"));
        }
        // side by side where both fit on the line, else what it does under the command
        let column = next.iter().map(|(command, _)| command.chars().count()).max().unwrap_or(0) + 3;
        let wide = next.iter().all(|(_, what)| 2 + column + what.chars().count() <= crate::talk::width());
        for (command, what) in next {
            if wide {
                session.say(&format!("  {command:<column$}{what}"));
            } else {
                session.say(&format!("  {command}"));
                session.tell(&format!("      {what}"));
            }
        }
    }
    Ok(())
}

fn certificate(cli: &Cli, command: &CertificateCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::certificate;
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    if let CertificateCommand::Dns { action, name, value } = command {
        return certificate::dns_proof(&host, &loaded, action, name, value.as_deref().unwrap_or_default())
            .map_err(|why| Error::Usage(loaded.masker.mask(&why)));
    }
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let mut failed = None;
    if matches!(command, CertificateCommand::Renew) {
        let cx = crate::routes::Cx { host: &host, loaded: &loaded, state: &state, db: &db };
        let docker = crate::docker::Docker::new(Arc::clone(&host));
        let names = crate::house::home_names(&db);
        match certificate::ensure(&cx, &docker, &names, true) {
            Ok(_) => {
                // AdGuard Home answers a name with this server once the certificate covers it
                let synced = crate::house::sync(&cx, &docker, None);
                failed = synced.problems.into_iter().next();
            }
            Err(why) => failed = Some(why),
        }
    }
    let now = crate::routes::unix(host.as_ref());
    let record = certificate::kept(&db);
    let problem = failed.or_else(|| record.problem.clone());
    if cli.json {
        print_json(
            out,
            &json!({
                "ok": problem.is_none(),
                "names": record.names,
                "wanted": record.wanted,
                "until": (!record.names.is_empty()).then(|| certificate::date(record.not_after)),
                "days_left": record.days_left(now),
                "problem": problem.as_deref().map(|why| loaded.masker.mask(why)),
            }),
        );
    } else {
        for line in certificate::status(&db, now) {
            let _ = writeln!(out, "{}", loaded.masker.mask(&line));
        }
    }
    if problem.is_some() { Err(Error::ProblemsFound) } else { Ok(()) }
}

fn uninstall(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    // a configuration that no longer loads must not keep moi from being removed
    let loaded = crate::config::load(host.as_ref(), &cli.paths()).ok();
    let config = loaded.as_ref().map(|l| &l.config);
    let state = StateDir::new(config.map_or_else(|| PathBuf::from("/var/lib/moi"), |c| PathBuf::from(&c.state.dir)));
    // the service goes first: the daemon makes nothing again while what moi made outside goes
    let own = crate::init::uninstall(host.as_ref(), config);
    let mut done = own.removed;
    let outside = if cli.json {
        crate::uninstall::Outside::default()
    } else {
        crate::uninstall::outside(&host, loaded.as_ref(), &state)
    };
    // for `--json`: everything removed; on the terminal what moi changed itself is in the summary
    let mut said = own.said;
    said.extend(outside.said);
    done.extend(outside.removed);
    // systemd-resolved as it was before moi made room for AdGuard Home: after the questions, so that
    // its listener comes back once moi's AdGuard Home has let port 53 go
    if host.exists(state.root())
        && let Ok(db) = state.open_db(host.as_ref())
    {
        let back = crate::house::resolved_back(host.as_ref(), &db);
        said.extend(back.iter().cloned());
        done.extend(back);
    }
    let config_dir = cli.paths().config.parent().map(|p| p.display().to_string()).unwrap_or_default();
    let mut kept = vec![format!("{config_dir} (your configuration and secrets)")];
    kept.extend(outside.kept);
    if host.exists(state.root()) {
        // history, archive and bindings cannot be brought back: the one who answers must mean this
        // server, and without a terminal nobody answers
        let name = config.map_or_else(|| crate::host::short_hostname(host.as_ref()), |c| c.server.name.clone());
        let root = state.root().display().to_string();
        let question = crate::talk::Question::text(
            format!("moi's history and archive in {root}"),
            format!("Type the server's name, \"{name}\", to delete them, or Enter to keep them:"),
            format!("{root} stays: if moi is installed again, it carries on from this history."),
        )
        .now(format!(
            "{root} holds every snapshot of this server's setup (`moi log`), the copies of what moi replaced or removed (the archive), and the record of every change moi made."
        ))
        .yes(format!("moi deletes {root}. The copies in the archive go with it, so nothing moi replaced can be put back from them."))
        .undo("none from this server; a backup moi made off this server holds a copy of the history (`moi pull` brings it back).");
        if crate::typed::word(host.as_ref(), &question, &name) {
            crate::init::remove_tree(host.as_ref(), state.root())
                .map_err(|e| Error::host(format!("cannot delete {root}"), e))?;
            let line = format!("deleted {root} (moi's history and archive)");
            said.push(line.clone());
            done.push(line);
            // the record of this run has nowhere left to be kept, and must not make the directory again:
            // it is shown here, and only here
            let changes = crate::undo::taken(host.as_ref(), &cli.command.label());
            if !cli.json && !changes.is_empty() {
                let _ = writeln!(out, "{}", crate::talk::summary(&changes, crate::talk::width()));
            }
        } else {
            kept.push(format!("{root} (history and archive)"));
        }
    }
    if cli.json {
        print_json(out, &json!({ "ok": true, "removed": done, "kept": kept }));
    } else {
        if done.is_empty() && host.changes().is_empty() {
            let _ = writeln!(out, "moi was not installed here: nothing was removed.");
        }
        for line in &said {
            let _ = writeln!(out, "{line}");
        }
        for line in &kept {
            let _ = writeln!(out, "kept: {line}");
        }
        let _ = writeln!(out, "Nothing moi did not make was touched.");
    }
    Ok(())
}

/// `moi backup --history`.
fn backup_history(
    cli: &Cli,
    host: &dyn Host,
    db: &crate::state::db::Db,
    masker: &crate::redact::Masker,
    out: &mut dyn Write,
) -> Result<(), Error> {
    use crate::backup::history::{drills, runs};
    const SHOWN: usize = 30;
    let (runs, drills) = (runs(db, SHOWN), drills(db, 10));
    if cli.json {
        print_json(out, &json!({ "ok": true, "runs": runs, "drills": drills }));
        return Ok(());
    }
    if runs.is_empty() {
        let _ = writeln!(out, "no backup was made yet: `moi backup` makes one, `moi init backup` sets them up");
    }
    let zone = crate::daemon::zone::load(host);
    let when = |at: i64| format!("{} {}", crate::monitors::day(&zone, at), crate::monitors::clock(&zone, at));
    for run in &runs {
        let took = if run.seconds < 60 { format!("{} s", run.seconds) } else { format!("{} min", run.seconds / 60) };
        let size = crate::audit::human(u64::try_from(run.bytes).unwrap_or(0));
        let away = match run.offsite.as_deref() {
            Some("ok") => ", copied off this server",
            Some("failed") => ", NOT copied off this server",
            Some("not reached") => ", failed before its copy off this server",
            _ => "",
        };
        let how = if run.ok { String::new() } else { format!("  FAILED: {}", run.said) };
        let _ = writeln!(out, "{}  {size}, {took}{away}{}", when(run.at), masker.mask(&how));
    }
    for drill in &drills {
        let how = if drill.ok { "can be restored" } else { "COULD NOT BE RESTORED" };
        let _ = writeln!(out, "\nrestore test of {}, {}: {how}", drill.dir, when(drill.at));
        for line in &drill.lines {
            let _ = writeln!(out, "  {}", masker.mask(line));
        }
    }
    Ok(())
}

fn backup(cli: &Cli, args: &BackupArgs, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::backup::{plan::Plan, run};
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let config = Arc::new(loaded.config);
    if args.history {
        return backup_history(cli, host.as_ref(), &db, &loaded.masker, out);
    }
    if args.drill {
        let report = crate::backup::drill::run(&host, &config, &state, &db)?;
        if cli.json {
            print_json(out, &json!({ "ok": true, "drill": report }));
        } else {
            let _ = writeln!(out, "drill of {}", report.dir);
            for line in &report.lines {
                let _ = writeln!(out, "  {line}");
            }
            let _ = writeln!(
                out,
                "{}",
                if report.ok { "the backup can be restored" } else { "THE BACKUP COULD NOT BE RESTORED" }
            );
        }
        return if report.ok { Ok(()) } else { Err(Error::ProblemsFound) };
    }
    if !args.dry_run {
        let json = cli.json;
        let mut phases = BackupPhases::default();
        // on a terminal the steps and the changes are all there is: the log lines go to the journal,
        // and nothing is written beside the live region; piped or quiet, the plain lines stay
        let live = crate::ui::current().live();
        let report = run::run(&host, &config, &loaded.paths, &state, &db, &loaded.masker, &mut |line| {
            phases.see(line);
            if !json && !live {
                let _ = writeln!(out, "{line}");
            }
        });
        phases.end(report.as_ref().is_ok_and(|report| report.ok));
        let report = report?;
        if cli.json {
            print_json(out, &json!({ "ok": true, "backup": report }));
        }
        return if report.ok { Ok(()) } else { Err(Error::ProblemsFound) };
    }
    // ---- dry run: the plan and the guards, nothing written to the backup directory
    if !host.exists(&state.snapshot()) {
        crate::snapshot::capture(&host, &config, &state, &db, &loaded.masker)?;
    }
    let docker = crate::docker::Docker::new(Arc::clone(&host));
    let view = crate::snapshot::View::new(host.as_ref(), &state);
    let (plan, _) = Plan::make(host.as_ref(), &config, &docker, &view);
    let backup = &config.backup;
    let mut guards: Vec<(bool, String)> = Vec::new();
    if !backup.enabled {
        guards.push((false, "backups are not switched on yet: `moi init backup` sets them up".to_string()));
    }
    if let Some(mount) = &backup.require_mount {
        let mounted = crate::snapshot::mounts(host.as_ref()).iter().any(|m| m.target == *mount);
        guards.push((mounted, format!("{mount} is {}mounted", if mounted { "" } else { "not " })));
    }
    // past the limit a run makes room from the oldest: only a backup too big by itself fails one
    let zone = crate::daemon::zone::load(host.as_ref());
    let mut for_room: Vec<String> = Vec::new();
    if let Some(dir) = &backup.local_dir {
        let total = run::tree_size(host.as_ref(), Path::new(dir));
        let limit = backup.max_local.bytes();
        let said =
            format!("local backups use {} of {} allowed", crate::audit::human(total), crate::audit::human(limit));
        let aged =
            crate::host::unix_seconds(host.now()) - i64::try_from(backup.keep_local.as_secs()).unwrap_or(i64::MAX);
        let runs = run::may_go(host.as_ref(), &db, backup, dir, &zone, "");
        let last = run::last_run(host.as_ref(), dir, &zone)
            .map(|name| run::tree_size(host.as_ref(), &Path::new(dir).join(name)));
        if last.is_some_and(|size| size > limit) {
            guards
                .push((false, format!("{said}, and the last one alone is {}", crate::audit::human(last.unwrap_or(0)))));
        } else if total <= limit {
            guards.push((true, said));
        } else {
            // the next run is taken to be as big as the last
            let mut left = total.saturating_add(last.unwrap_or(0));
            for (name, size) in runs {
                if run::older_than(&name, &zone, aged) {
                    left = left.saturating_sub(size);
                } else if left > limit {
                    left = left.saturating_sub(size);
                    for_room.push(name);
                }
            }
            guards.push((true, format!("{said}: the oldest go at the next run to make room")));
        }
    }
    for dump in plan.dumps.iter().filter(|d| d.container.is_none()) {
        guards.push((false, format!("{} is not running, so its database cannot be copied: start it first", dump.name)));
    }
    let failing = guards.iter().filter(|(ok, _)| !ok).count();
    if cli.json {
        let guards: Vec<_> = guards.iter().map(|(ok, text)| json!({ "ok": ok, "guard": text })).collect();
        print_json(out, &json!({ "ok": true, "dry_run": true, "plan": plan, "guards": guards }));
    } else {
        let _ = writeln!(out, "databases (dumped through docker exec, compressed):");
        for dump in &plan.dumps {
            let state = if dump.container.is_some() { String::new() } else { "  NOT RUNNING".to_string() };
            let _ = writeln!(out, "  {:<28} {:<9} user {}{state}", dump.name, dump.engine, dump.user);
        }
        let _ = writeln!(out, "paths:");
        for root in &plan.roots {
            let _ = writeln!(
                out,
                "  {:<52} {:>9}  {:>6} files  {}",
                root.path,
                crate::audit::human(root.bytes),
                root.files,
                root.why
            );
        }
        if !plan.biggest.is_empty() {
            let _ = writeln!(out, "the biggest in them:");
            for big in &plan.biggest {
                let _ = writeln!(out, "  {:<52} {:>9}", big.path, crate::audit::human(big.bytes));
            }
        }
        if !plan.missing.is_empty() {
            let _ = writeln!(out, "not on this machine (skipped):");
            for path in &plan.missing {
                let _ = writeln!(out, "  {path}");
            }
        }
        let _ = writeln!(out, "left out:");
        for (path, why) in &plan.excluded {
            let _ = writeln!(out, "  {path:<52} {why}");
        }
        let _ = writeln!(out, "guards:");
        for (ok, text) in &guards {
            let _ = writeln!(out, "  {} {text}", if *ok { "ok  " } else { "FAIL" });
        }
        // what a real run would change, in the words of the changes it records
        let mut would = Vec::new();
        if let Some(dir) = &backup.local_dir {
            let files: u64 = plan.roots.iter().map(|r| r.files).sum();
            would.push(
                crate::talk::Change::new(
                    crate::talk::Place::Server,
                    format!("a new backup in {dir}"),
                    "a run keeps a copy of what makes this server itself",
                )
                .before("none: a new directory, named for the run")
                .after(format!("{} database dumps and about {files} files", plan.dumps.len()))
                .undo("none needed: it goes by itself once it is older than how long backups are kept here"),
            );
            let limit =
                crate::host::unix_seconds(host.now()) - i64::try_from(backup.keep_local.as_secs()).unwrap_or(i64::MAX);
            for name in &for_room {
                would.push(
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("the backup {}", Path::new(dir).join(name).display()),
                        format!(
                            "the backups on this server would add up to more than {} (`backup.max_local`), and it is the oldest",
                            crate::audit::human(backup.max_local.bytes())
                        ),
                    )
                    .before("kept")
                    .undo(if backup.offsite.enabled {
                        "none here: the copies off this server go back further"
                    } else {
                        "none: it cannot be brought back"
                    }),
                );
            }
            for name in host.read_dir(Path::new(dir)).unwrap_or_default() {
                if run::older_than(&name, &zone, limit) {
                    would.push(
                        crate::talk::Change::new(
                            crate::talk::Place::Server,
                            format!("the backup {}", Path::new(dir).join(&name).display()),
                            format!("it is older than {}, how long backups are kept on this server", backup.keep_local),
                        )
                        .before("kept")
                        .undo(
                            "none: a backup older than `backup.keep_local` is gone; the off-site copies keep it longer",
                        ),
                    );
                }
            }
        }
        if backup.offsite.enabled {
            let (place, there) = crate::backup::offsite::place(&db);
            would.push(
                crate::talk::Change::new(
                    place,
                    format!("the backups in {there}"),
                    "a run copies what changed off this server",
                )
                .before("the snapshots of earlier runs, which stay as they were")
                .after("one more snapshot")
                .undo("none needed: it goes by itself once it is older than how long backups are kept off this server"),
            );
        }
        if !would.is_empty() {
            let _ = writeln!(out, "a real run (`moi backup`):");
            for change in &would {
                let _ = writeln!(out, "  {}", change.would());
            }
        }
    }
    if failing > 0 { Err(Error::ProblemsFound) } else { Ok(()) }
}

/// A backup's phases on a terminal's live region, told from the lines of its log: which one runs, the
/// last thing it did, and why it takes time. Nothing when the terminal shows nothing live.
#[derive(Debug, Default)]
struct BackupPhases {
    phase: &'static str,
    task: Option<crate::ui::Task>,
}

impl BackupPhases {
    fn see(&mut self, line: &str) {
        use crate::ui::Tone;
        // `[2026-11-26 12:00:00] message`, as backup.sh wrote it
        let message = line.split_once("] ").map_or(line, |(_, message)| message);
        let phase = if message.starts_with("Dumping") {
            Some((
                "dumps",
                "Dumping the databases",
                "Each database is dumped inside its own container, then compressed",
            ))
        } else if message.starts_with("Archiving") {
            Some((
                "archive",
                "Archiving what makes this server itself",
                "Configs and app state into one archive; media, downloads and caches are left out on purpose",
            ))
        } else if message.starts_with("offsite:") {
            Some((
                "offsite",
                "Uploading off-site with restic",
                "Encrypted, and only what changed since the last backup: the first upload is the long one",
            ))
        } else {
            None
        };
        // an upload that is not due is a step that did not run, and says so
        if let Some(why) =
            message.strip_prefix("offsite: ").and_then(|m| m.strip_prefix(crate::backup::offsite::SKIPPED))
        {
            self.end(true);
            self.phase = "offsite";
            // the reason in brackets: it reads on from the title, not into it
            crate::ui::current().task("Off-site: not this time").skip(Some(&format!("({why})")));
            return;
        }
        if let Some((name, title, why)) = phase
            && name != self.phase
        {
            self.end(true);
            self.phase = name;
            self.task = Some(crate::ui::current().task(title).explain(why));
        }
        match &self.task {
            Some(task) if message.contains("ERROR") => task.note(Tone::Bad, message),
            Some(task) => task.say(message.trim_start_matches("offsite: ")),
            None => {}
        }
    }

    fn end(&mut self, ok: bool) {
        if let Some(task) = self.task.take() {
            task.end(ok, "with errors");
        }
    }
}

fn push(cli: &Cli, force: bool, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::bundle::{self, Pushed};
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let pushed = bundle::push(&host, &loaded.config, &state, &db, force)?;
    let said = match pushed {
        Pushed::Saved => {
            "moi's state (configuration, history and records) is saved off this server, for `moi pull` on a new one"
        }
        Pushed::Unchanged => {
            "nothing was uploaded: moi's state has not changed since the last upload (`moi push --force` uploads it anyway)"
        }
    };
    if cli.json {
        print_json(out, &json!({ "ok": true, "pushed": pushed == Pushed::Saved }));
    } else {
        let _ = writeln!(out, "{said}");
    }
    Ok(())
}

fn pull(cli: &Cli, repository: Option<&str>, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::backup::offsite::Restic;
    // a machine being rebuilt has no configuration yet; one that has, has the repository in it
    let loaded = crate::config::load(host.as_ref(), &cli.paths()).ok();
    let offsite = loaded.as_ref().map(|l| &l.config.backup.offsite).filter(|o| o.enabled);
    // a new machine at a terminal: the repository is asked for, as the password and the keys are
    let asked = if repository.is_none() && offsite.is_none() && host.at_terminal() {
        let question = crate::talk::Question::text(
            "Where this server's backups are (the restic repository)",
            "Repository:",
            "nothing is downloaded; `moi pull` asks again.",
        )
        .now("this machine has no moi configuration yet, so moi does not know where the old server's backups are.")
        .yes("moi downloads the newest copy of the old server's moi state from there (its configuration, history and records), for `moi restore`. Your recovery card has it on the line \"restic repository URL\"; for Cloudflare R2 it starts with s3:https://.");
        crate::talk::ask_line(host.as_ref(), &question).filter(|url| !url.is_empty())
    } else {
        None
    };
    let repository = repository.or(asked.as_deref());
    let restic = match (repository, offsite) {
        (None, Some(offsite)) => Restic::new(&host, offsite)?,
        (Some(url), configured) => {
            // the password and the access keys come from the environment — or are asked for
            let mut env = vec![("RESTIC_REPOSITORY".to_string(), url.to_string())];
            let have_password = host.env("RESTIC_PASSWORD").is_some() || host.env("RESTIC_PASSWORD_FILE").is_some();
            if let Some(offsite) = configured.filter(|o| o.repository.as_ref().is_some_and(|r| r.expose() == url)) {
                return pull_with(cli, Restic::new(&host, offsite)?, &host, loaded.as_ref(), out);
            }
            if !have_password {
                let question = crate::talk::Question::secret(
                    "The backups' password (the restic repository's)",
                    "Repository password:",
                    "nothing is downloaded: the backups cannot be opened without it.",
                )
                .now(format!("the backups at {url} are encrypted with the password chosen when they were first made."))
                .yes("moi opens the backups with it, only for this download; it is not stored. Your recovery card has it.");
                match crate::talk::ask_line(host.as_ref(), &question).filter(|p| !p.is_empty()) {
                    Some(password) => env.push(("RESTIC_PASSWORD".to_string(), password)),
                    None => {
                        return Err(Error::Usage(
                            "the backups cannot be opened without their password, and nothing was downloaded: run `moi pull` again at a terminal and type it (it is on your recovery card), or set RESTIC_PASSWORD (and for R2 the keys AWS_ACCESS_KEY_ID and AWS_SECRET_ACCESS_KEY) before it"
                                .to_string(),
                        ));
                    }
                }
            }
            // the keys of an S3 repository, unless restic finds them by itself; Enter leaves them out
            let keys = ["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"];
            let elsewhere = ["AWS_PROFILE", "AWS_SHARED_CREDENTIALS_FILE"].iter().any(|name| host.env(name).is_some());
            if url.starts_with("s3:") && !elsewhere && keys.iter().any(|name| host.env(name).is_none()) {
                for (n, name) in keys.into_iter().enumerate() {
                    let question = if n == 0 {
                        crate::talk::Question::text(
                            "The key to the bucket the backups are in: its Access Key ID",
                            "Access Key ID:",
                            "moi tries without keys, which works only where restic finds them by itself.",
                        )
                        .now(format!("the backups at {url} are in a bucket that wants a key and its secret."))
                        .yes("moi uses them only for this download; they are not stored. Your recovery card has them; or make new ones as below.")
                        .after_steps(crate::cloudflare::r2::keys(
                            "the backup bucket (the last part of the repository's address)",
                        ))
                    } else {
                        crate::talk::Question::secret(
                            "The key's Secret Access Key",
                            "Secret Access Key:",
                            "moi tries without it, which works only where restic finds it by itself.",
                        )
                        .yes("moi uses it only for this download; it is not stored.")
                    };
                    let Some(value) = crate::talk::ask_line(host.as_ref(), &question).filter(|v| !v.is_empty()) else {
                        break;
                    };
                    env.push((name.to_string(), value));
                }
            }
            Restic::with_env(&host, env)
        }
        (None, None) => {
            return Err(Error::Usage(
                "moi does not know where this server's backups are, and nothing was downloaded: run `moi pull` at a terminal on this machine (it asks for the address on your recovery card, its password and its keys)".to_string(),
            ));
        }
    };
    pull_with(cli, restic, &host, loaded.as_ref(), out)
}

fn pull_with(
    cli: &Cli,
    restic: crate::backup::offsite::Restic,
    host: &Arc<dyn Host>,
    loaded: Option<&crate::config::Loaded>,
    out: &mut dyn Write,
) -> Result<(), Error> {
    let root = loaded.map_or_else(|| PathBuf::from("/var/lib/moi"), |l| PathBuf::from(&l.config.state.dir));
    host.create_dir_all(&root, 0o700).map_err(|e| Error::host(format!("cannot create {}", root.display()), e))?;
    let pulled = crate::bundle::pull(host, &restic, &root)?;
    // the copy is a change like any: what it is, how big, and when moi takes it away
    let size = crate::backup::run::tree_size(host.as_ref(), Path::new(&pulled.dir));
    crate::talk::changed(
        host.as_ref(),
        crate::talk::Change::new(
            crate::talk::Place::Server,
            pulled.dir.clone(),
            format!(
                "`moi pull`: the moi state of {} from {}, for `moi restore`",
                pulled.host,
                history::local(host.as_ref(), &pulled.time)
            ),
        )
        .before("none: a new directory, named for this pull")
        .after(format!(
            "a copy of moi's state, {}; moi's daily job removes it {} days after it was pulled, except the newest copy",
            crate::audit::human(size),
            crate::bundle::PULLED_DAYS
        ))
        .undo("none needed: `moi restore` reads it, and the daily job takes it away; `moi pull` brings it again"),
    );
    if cli.json {
        print_json(out, &json!({ "ok": true, "dir": pulled.dir, "host": pulled.host, "time": pulled.time }));
    } else {
        let _ = writeln!(
            out,
            "the moi state of {} from {} (its configuration, history and records, for `moi restore`) is downloaded to {}",
            pulled.host,
            history::local(host.as_ref(), &pulled.time),
            pulled.dir
        );
        let _ = writeln!(
            out,
            "next, on this machine: `moi restore --dry-run` shows what a rebuild from it would do, and changes nothing"
        );
    }
    Ok(())
}

/// The newest directory `moi pull` restored a bundle into: `<state root>/restore/<time>`, whose names sort by time.
fn newest_bundle(host: &dyn Host, cli: &Cli) -> Option<PathBuf> {
    let root = crate::config::load(host, &cli.paths())
        .map_or_else(|_| PathBuf::from("/var/lib/moi"), |l| PathBuf::from(&l.config.state.dir))
        .join("restore");
    let mut found = host.read_dir(&root).ok()?;
    found.sort();
    found
        .into_iter()
        .rev()
        .map(|name| root.join(name))
        .find(|dir| host.metadata(dir).is_ok_and(|meta| meta.kind == crate::host::FileKind::Dir))
}

fn restore(cli: &Cli, args: &RestoreArgs, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::restore::{self, Options, PHASES};
    if let Some(phase) = &args.undo {
        let undone = restore::undo_phase(&host, phase, args.yes).map_err(Error::Usage)?;
        if cli.json {
            print_json(out, &json!({ "ok": true, "undone": phase, "files": undone }));
        } else {
            let _ = writeln!(out, "the phase {phase} is undone: {undone} file(s) as they were before it");
        }
        return Ok(());
    }
    if args.list {
        if cli.json {
            let phases: Vec<_> = PHASES.iter().map(|(name, what)| json!({ "name": name, "what": what })).collect();
            print_json(out, &json!({ "ok": true, "phases": phases }));
        } else {
            for (name, what) in PHASES {
                let _ = writeln!(out, "{name:<14} {what}");
            }
        }
        return Ok(());
    }
    // without --bundle: the newest one `moi pull` brought, said, so that nobody copies a directory's name
    let newest = if args.bundle.is_none() { newest_bundle(host.as_ref(), cli) } else { None };
    let Some(bundle) = args.bundle.as_ref().or(newest.as_ref()) else {
        return Err(Error::Usage(
            "nothing to rebuild from yet: this machine has no copy of the old server's moi state. On this machine, `moi pull` downloads the newest (it asks for what your recovery card holds), then `moi restore --dry-run` shows what a rebuild would do".to_string(),
        ));
    };
    if newest.is_some() && !cli.json {
        let _ = writeln!(
            out,
            "rebuilding from the newest copy of the old server's moi state on this machine: {}",
            bundle.display()
        );
    }
    let options = Options {
        dry_run: args.dry_run,
        only: args.only.clone(),
        from: args.from.clone(),
        skip: args.skip.clone(),
        yes: args.yes,
        snapshot: args.snapshot.clone(),
    };
    if cli.json {
        // the phases talk to a person as they go; a machine gets the transcript and the count
        let mut transcript = Vec::new();
        let warnings = restore::restore(&host, bundle, &options, &mut transcript)?;
        let lines: Vec<String> = String::from_utf8_lossy(&transcript).lines().map(str::to_string).collect();
        print_json(out, &json!({ "ok": true, "dry_run": args.dry_run, "warnings": warnings, "log": lines }));
    } else {
        restore::restore(&host, bundle, &options, out)?;
    }
    Ok(())
}

/// Shows what a sync would do to the monitors `keep` picks and does it with a Kuma login: running
/// `moi devbox up` is asking for them. Nothing is asked here: a monitor somebody made that is in the way
/// is named with the command that asks.
fn devbox_monitors(
    host: &Arc<dyn Host>,
    config: &crate::config::Config,
    state: &StateDir,
    (paths, may_ask): (&Paths, bool),
    keep: &dyn Fn(&str) -> bool,
    out: &mut dyn Write,
) {
    use crate::monitors;
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    if !config.monitors.kuma.enabled {
        return;
    }
    // Kuma's own file, else Kuma itself: a file that cannot be read never leaves the monitor as
    // it is with nothing said
    let inventory = monitors::local_inventory(host.as_ref(), config, &docker).or_else(|_| {
        // with the login moi keeps: never a question only to look
        crate::secret::kuma_login(host, config, paths, false)
            .and_then(|mut kuma| kuma.inventory().map_err(Error::Monitors))
    });
    let planned = inventory.and_then(|inventory| {
        let look = monitors::look(host.as_ref(), config, &docker, &db, &inventory, false)?;
        monitors::plan_for(config, &db, &look, &inventory)
    });
    let mut plan = match planned {
        Ok(plan) => plan,
        Err(e) => {
            let _ = writeln!(
                out,
                "moi: monitor not looked at now: {}; the daemon's monitors sync puts it right, and `moi monitors sync` does it now",
                e
            );
            return;
        }
    };
    plan.steps.retain(|s| keep(&s.owner));
    plan.questions.retain(|q| keep(&q.owner));
    for step in &plan.steps {
        let _ = writeln!(out, "moi: monitor \"{}\": {} ({})", step.monitor, step.action.as_str(), step.detail);
    }
    for line in plan.waiting() {
        let _ = writeln!(out, "moi: monitor {line}");
    }
    if plan.steps.is_empty() {
        return;
    }
    let applied = crate::secret::kuma_login(host, config, paths, may_ask)
        .and_then(|mut kuma| monitors::sync(host, config, state, &db, &mut kuma, keep, &mut |_| None, &mut |_| false));
    let _ = match applied {
        Ok(synced) if synced.report.failed.is_empty() => {
            writeln!(out, "moi: monitor done ({})", synced.report.summary())
        }
        Ok(synced) => writeln!(
            out,
            "moi: monitor not changed: {}",
            synced.report.failed.iter().map(|f| f.error.clone()).collect::<Vec<_>>().join("; ")
        ),
        Err(e) => {
            writeln!(out, "moi: monitor not changed ({e}): `moi monitors sync` does it once Uptime Kuma can be reached")
        }
    };
}

/// The push URL of the "Devbox Updates" monitor, for `devbox.toml`: remembered already, or found by
/// its owner key in Kuma's own database; with `create`, made in Kuma when there is none.
fn devbox_updates_url(
    host: &Arc<dyn Host>,
    config: &crate::config::Config,
    state: &StateDir,
    (paths, may_ask): (&Paths, bool),
    create: bool,
    out: &mut dyn Write,
) -> Option<String> {
    use crate::monitors::{self, DEVBOX_UPDATES, Whose};
    if !config.monitors.kuma.enabled {
        return None;
    }
    let db = state.open_db(host.as_ref()).ok()?;
    if let Some(url) = monitors::bound_push_url(host, config, &db, DEVBOX_UPDATES) {
        return Some(url);
    }
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let found = monitors::local_inventory(host.as_ref(), config, &docker).ok().and_then(|inventory| {
        inventory.monitors.iter().find(|m| m.whose() == Whose::Moi(DEVBOX_UPDATES)).and_then(|m| m.push_token.clone())
    });
    if let Some(token) = found {
        return monitors::push_url(host, config, &token);
    }
    if !create {
        return None;
    }
    devbox_monitors(host, config, state, (paths, may_ask), &|owner| owner == DEVBOX_UPDATES, out);
    monitors::bound_push_url(host, config, &db, DEVBOX_UPDATES)
}

/// DevRex and the editor at home (ARCHITECTURE.md § The house (`dev` and `code` at home)): after `up`,
/// `dev.<ending>` and `code.<ending>` lead to their public names, and AdGuard Home answers those with
/// this server's own address once the certificate for them is in the proxy; after `down`, all of it is
/// gone again.
fn devbox_house(host: &Arc<dyn Host>, paths: &Paths, state: &StateDir, up: bool, ask: bool, out: &mut dyn Write) {
    use crate::routes;
    let Ok(loaded) = crate::config::load(host.as_ref(), paths) else { return };
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let cx = routes::Cx { host, loaded: &loaded, state, db: &db };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    let found = crate::devbox::host_config(host.as_ref(), &loaded.config);
    let mut book = routes::Book::load(&db);
    let said = |out: &mut dyn Write, line: &str| {
        let _ = writeln!(out, "moi: {}", loaded.masker.mask(line));
    };
    if up {
        use crate::house::Gateway;
        let Some(places) = crate::devbox::places(host.as_ref(), &loaded.config) else { return };
        // only where a name is a route of moi's: without one, nothing answers for it here
        let public: Vec<(Gateway, &String)> = [(Gateway::Dev, &places.host), (Gateway::Code, &places.code)]
            .into_iter()
            .filter(|(_, name)| book.entry(name).is_some_and(|e| e.public))
            .collect();
        if public.is_empty() {
            return;
        }
        // a file of the user's that leads to the gateway as moi's routes do now: offered to go
        let ending = routes::ending(&loaded.config);
        let home = Gateway::BOTH.map(|which| format!("{}.{ending}", which.first()));
        if let (Some(port), Ok(opened)) =
            (found.as_ref().and_then(crate::devbox::gateway_port), routes::open(&cx, &docker, false))
        {
            for line in crate::devbox::hand_made(&cx, &opened, &home, port, ask) {
                said(out, &line);
            }
        }
        for (which, name) in public {
            if let Err(why) = crate::house::gateway_put(&cx, &docker, which, name) {
                said(out, &format!("{}.{ending} was not made: {why}", which.first()));
            }
            if let Some(mut entry) = book.entry(name).cloned().filter(|e| e.home.is_none())
                && crate::house::kept(&db).in_use
            {
                entry.home = Some(true);
                book.put(entry);
                book.save(&db);
            }
        }
    } else {
        for line in
            crate::house::Gateway::BOTH.iter().flat_map(|which| crate::house::gateway_remove(&cx, &docker, *which))
        {
            said(out, &line);
        }
        let apps = crate::house::Gateway::BOTH.map(crate::devbox::app);
        let devbox: Vec<String> = book
            .names
            .iter()
            .filter(|e| e.public && e.container.is_empty() && apps.contains(&e.app.as_str()))
            .map(|e| e.name.clone())
            .collect();
        for name in devbox {
            if let Some(mut entry) = book.take(&name) {
                entry.home = None;
                book.put(entry);
            }
        }
        book.save(&db);
    }
    let synced = crate::house::sync(&cx, &docker, None);
    for line in synced.lines.iter().chain(&synced.problems).chain(&synced.open) {
        said(out, line);
    }
}

/// DevRex and the editor at home, and then their cards in Homepage, which open `dev.<ending>` and
/// `code.<ending>` while those names are there (ARCHITECTURE.md § Homepage cards, devbox).
fn devbox_at_home(host: &Arc<dyn Host>, paths: &Paths, state: &StateDir, up: bool, ask: bool, out: &mut dyn Write) {
    devbox_house(host, paths, state, up, ask, out);
    let Ok(loaded) = crate::config::load(host.as_ref(), paths) else { return };
    let Ok(db) = state.open_db(host.as_ref()) else { return };
    let cx = crate::routes::Cx { host, loaded: &loaded, state, db: &db };
    let docker = crate::docker::Docker::new(Arc::clone(host));
    if let Some(summary) = crate::homepage::cards::keep(&cx, &docker).and_then(|synced| synced.summary()) {
        let _ = writeln!(out, "moi: {}", loaded.masker.mask(&summary));
    }
}

/// moi's part around an `up` or an update of devbox's, whichever command runs it ([`crate::devbox::Around`]).
struct AroundDevbox<'a> {
    host: &'a Arc<dyn Host>,
    /// The configuration with devbox on: what `up` sets up is devbox, also before its own file says so.
    on: crate::config::Config,
    paths: &'a Paths,
    state: &'a StateDir,
    yes: bool,
}

impl crate::devbox::Around for AroundDevbox<'_> {
    fn updates_url(&mut self, create: bool, out: &mut dyn Write) -> Option<String> {
        devbox_updates_url(self.host, &self.on, self.state, (self.paths, !self.yes), create, out)
    }

    fn after(&mut self, out: &mut dyn Write) {
        // the monitors: adopted by name, pointed at the health URL — shown, then done, because
        // running `moi devbox up` is asking for them
        if self.on.monitors.kuma.enabled {
            let ask = (self.paths, !self.yes);
            devbox_monitors(self.host, &self.on, self.state, ask, &|owner| owner.starts_with("devbox"), out);
        }
        // Beszel: the relay to the VM's agent and the devbox's system, now and not a minute later
        if self.on.beszel.enabled
            && let Ok(db) = self.state.open_db(self.host.as_ref())
        {
            let kept = crate::beszel::keep(self.host, &self.on, &db);
            for line in kept.done.iter().chain(kept.standing.problem().iter()) {
                let _ = writeln!(out, "moi: Beszel: {line}");
            }
        }
        devbox_at_home(self.host, self.paths, self.state, true, !self.yes && self.host.at_terminal(), out);
    }
}

fn devbox(cli: &Cli, command: &DevboxCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::devbox;
    use devbox_core::commands;
    use devbox_core::metrics::Setting;
    use devbox_core::setup::UpOptions;
    let mut loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    if loaded.config.devbox.enabled == Some(false) {
        let switch = Switch {
            section: "devbox",
            key: "enabled",
            what: "the devbox integration",
            off: "moi leaves devbox alone, and `moi devbox` runs nothing",
            on: "`moi devbox` runs devbox's commands with moi's firewall, monitors and records",
            command: "moi devbox up",
        };
        switch_on(&host, &cli.paths(), &switch)?;
        loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    }
    let loaded = loaded;
    // nothing set up yet: only `up` makes sense, and says what it would do
    if !matches!(command, DevboxCommand::Up(_)) && !host.exists(Path::new(devbox::CONFIG)) {
        let domain = loaded.config.cloudflare.domain.as_deref().unwrap_or("example.com");
        return Err(Error::Usage(format!(
            "devbox is not set up on this server (no {}).\nOn this server, moi devbox up --domain {domain} --dry-run shows what setting it up would do{}: an Incus VM that sleeps when idle, VS Code in the browser and `ssh devbox` — see https://github.com/prabhask5/devbox",
            devbox::CONFIG,
            if loaded.config.cloudflare.domain.is_some() {
                ""
            } else {
                " (with your own domain in place of example.com)"
            }
        )));
    }
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    let cx = devbox::Cx { host: &host, config: &loaded.config, paths: &loaded.paths, state: &state };
    // what `up` sets up is devbox, also before /etc/devbox/devbox.toml says so
    let mut on = loaded.config.clone();
    on.devbox.enabled = Some(true);
    let json = cli.json;
    // `--yes` only `up` and `update` have
    let yes = match command {
        DevboxCommand::Up(args) => args.yes,
        DevboxCommand::Update { yes, .. } => *yes,
        _ => false,
    };
    let mut around = AroundDevbox { host: &host, on, paths: &loaded.paths, state: &state, yes };
    let done = match command {
        DevboxCommand::Up(args) => {
            state.ensure(host.as_ref())?;
            // a devbox of an earlier major is updated first: this one's setup is not for its gateway
            if let Some(tag) = devbox::behind(host.as_ref()) {
                let _ = writeln!(
                    out,
                    "devbox {tag} is installed on this server, and this moi sets up devbox {}: the newest release comes first.\n",
                    devbox_core::CORE_VERSION
                );
                let options = update_options(host.as_ref(), args.release.as_ref(), args.dry_run);
                let done = devbox::update(&cx, &options, (args.yes, json), &mut around, out)?;
                if done.code != 0 || devbox::behind(host.as_ref()).is_some() {
                    return if done.code == 0 { Ok(()) } else { Err(Error::ProblemsFound) };
                }
            }
            let options = UpOptions {
                domain: args.domain.clone(),
                dev_host: args.dev_host.clone(),
                code_host: args.code_host.clone(),
                ssh_host: args.ssh_host.clone(),
                instance: args.instance.clone(),
                cpu: args.cpu,
                memory: args.memory.clone(),
                disk: args.disk.clone(),
                now: args.now,
                image: args.image.clone(),
                user: args.user.clone(),
                dotfiles: args.dotfiles.clone(),
                idle: args.idle.clone(),
                no_agents: args.no_agents.clone(),
                // what is not given here is moi's to decide, in every `up` under moi
                // (`devbox::Cx::moi_options`): the routing, the proxy's network, Beszel's key
                traefik_network: args.traefik_network.clone(),
                kuma_updates_url: args.kuma_updates_url.clone(),
                github_token: args.github_token_from.is_some(),
                keep_asleep: args.keep_asleep,
                ssh_keys: args.ssh_keys.clone(),
                binaries: args.binaries.clone(),
                release: args.release.clone(),
                no_install: args.no_install,
                metrics: match (&args.metrics_key, args.no_metrics) {
                    (Some(key), _) => Setting::On(key.clone()),
                    (None, true) => Setting::Off,
                    (None, false) => Setting::Keep,
                },
                ssh_port: args.ssh_port,
                http_port: args.http_port,
                // neither flag: as it is, so that an `up` for something else keeps what was chosen
                cleanup: args.cleanup.as_deref().map(|on| on == "on"),
                ..UpOptions::default()
            };
            let flags = devbox_core::commands::UpFlags { dry_run: args.dry_run, yes: args.yes };
            let up = devbox::UpArgs {
                options,
                flags,
                dns_token: devbox::dns::token(host.as_ref(), &loaded),
                router_port: match (args.router_port, args.no_router_port) {
                    (true, _) => Some(true),
                    (_, true) => Some(false),
                    _ => None,
                },
            };
            devbox::up(&cx, &up, &mut around, out)?
        }
        DevboxCommand::Down { dry_run, yes } => {
            state.ensure(host.as_ref())?;
            let mut token = devbox::dns::token(host.as_ref(), &loaded);
            if token.is_none() && !*dry_run && devbox::dns::kept(&state.open_db(host.as_ref())?).is_some() {
                let key = &crate::cloudflare::token::secret_name(host.as_ref(), &loaded.paths);
                let question = crate::talk::Question::secret(
                    "The Cloudflare API token, to delete devbox's DNS record",
                    "Cloudflare API token",
                    "nothing is taken down: the record would point at a server without devbox.",
                )
                .after_steps(crate::cloudflare::token::new_token_for(
                    &loaded.config.server.name,
                    &[crate::cloudflare::token::Scope::Devbox],
                ))
                .now("moi made the DNS record of devbox's SSH host at Cloudflare, and has no token stored to delete it with.")
                .yes(format!("moi keeps the token as the secret {key} and deletes the record with it, with the rest of devbox."))
                .undo(format!("`moi secret unset {key}` forgets the token; `moi devbox up` makes the record again."));
                let what = "to delete devbox's DNS record at Cloudflare";
                token = crate::secret::ask_and_store(host.as_ref(), &cli.paths(), (key, what), &question)?;
                if token.is_some() {
                    crate::cloudflare::token::kept(host.as_ref(), &cli.paths())?;
                }
            }
            devbox::down(&cx, (*dry_run, *yes), token, out)?
        }
        DevboxCommand::Update { release, dry_run, yes } => {
            state.ensure(host.as_ref())?;
            let options = update_options(host.as_ref(), release.as_ref(), *dry_run);
            devbox::update(&cx, &options, (*yes, json), &mut around, out)?
        }
        DevboxCommand::Status { why: false, .. } => {
            devbox::run(host.as_ref(), |front| commands::status(front, json, out))?
        }
        DevboxCommand::Status { why: true, all } => {
            devbox::run(host.as_ref(), |front| commands::status_why(front, json, *all, out))?
        }
        DevboxCommand::Wake => {
            let said = devbox::wake(&host, &loaded.config)?;
            if json {
                print_json(out, &json!({ "ok": true, "state": "awake" }));
            } else {
                let _ = writeln!(out, "{said}");
            }
            return Ok(());
        }
        DevboxCommand::Sleep { yes, if_idle } => devbox::run(host.as_ref(), |front| {
            commands::sleep(front, commands::SleepAsked { yes: *yes, if_idle: *if_idle }, out)
        })?,
        DevboxCommand::Archive { action } => devbox::run(host.as_ref(), |front| {
            commands::archive(front, ArchiveCommand::devbox(action.as_ref()), json, out)
        })?,
        DevboxCommand::Log { word } => {
            let more = if host.exists(&state.db()) {
                devbox::made_by_moi(&state.open_db(host.as_ref())?, host.as_ref())?
            } else {
                Vec::new()
            };
            match word.as_deref().filter(|_| json) {
                // devbox's JSON is the whole record, whatever word it is given
                Some(word) => {
                    let mut all = Vec::new();
                    let done =
                        devbox::run(host.as_ref(), |front| commands::log(front, more, (Some(word), json), &mut all))?;
                    print_json(out, &json!(devbox::that_say(&all, word)));
                    done
                }
                None => devbox::run(host.as_ref(), |front| commands::log(front, more, (word.as_deref(), json), out))?,
            }
        }
        DevboxCommand::Doctor { fix: false } => devbox::run(host.as_ref(), |front| commands::doctor(front, json, out))?,
        DevboxCommand::Doctor { fix: true } => {
            state.ensure(host.as_ref())?;
            devbox::doctor_fix(&cx, &mut around, out)?
        }
        DevboxCommand::Passkey => devbox::run(host.as_ref(), |front| commands::passkey(front, json, out))?,
        DevboxCommand::Ssh(DevboxSshCommand::Status) => {
            devbox::run(host.as_ref(), |front| commands::ssh_status(front, json, out))?
        }
        DevboxCommand::Ssh(DevboxSshCommand::Unban { address }) => {
            devbox::run(host.as_ref(), |front| commands::ssh_unban(front, address, json, out))?
        }
        DevboxCommand::Ssh(DevboxSshCommand::Keys { action }) => {
            let keys = match action {
                None => devbox::Keys::List,
                Some(DevboxKeysAction::Add { key, name }) => devbox::Keys::Add { key, name: name.as_deref() },
                Some(DevboxKeysAction::Remove { which }) => devbox::Keys::Remove(which),
            };
            if matches!(keys, devbox::Keys::Add { key: "-", .. }) {
                // as devbox says it: the prompt is for people, so it goes to stderr
                eprintln!("Reading the public key from standard input: paste it, then Enter and Ctrl-D.");
            }
            state.ensure(host.as_ref())?;
            devbox::ssh_keys(&cx, keys, json, out)?
        }
    };
    if let DevboxCommand::Down { dry_run: false, .. } = command
        && done.changed
    {
        devbox_at_home(&host, &cli.paths(), &state, false, false, out);
    }
    if done.changed {
        // moi's records follow: devbox's identity among the backup paths, the snapshot, the context file
        // recorded as a change where it is written
        devbox::records::extend_backup_paths(host.as_ref(), &loaded.config, &loaded.paths);
        if let Ok(now) = crate::config::load(host.as_ref(), &cli.paths()) {
            let config = Arc::new(now.config);
            let recorded = state
                .open_db(host.as_ref())
                .and_then(|db| crate::snapshot::capture(&host, &config, &state, &db, &now.masker))
                .and_then(|_| crate::context::write(host.as_ref(), &config, &state, &now.masker));
            let _ = match recorded {
                Ok(_) => writeln!(out, "moi: snapshot and CONTEXT.md updated"),
                Err(e) => writeln!(out, "moi: the snapshot afterwards failed ({e}): run `moi snapshot`"),
            };
        }
    }
    if done.code == 0 { Ok(()) } else { Err(Error::ProblemsFound) }
}

/// What devbox's update is asked.
fn update_options(
    host: &dyn Host,
    release: Option<&String>,
    dry_run: bool,
) -> devbox_core::setup::update::UpdateOptions {
    devbox_core::setup::update::UpdateOptions {
        paths: devbox_core::setup::Paths::from_env(&crate::devbox::DevboxHost(host)),
        release: release.cloned(),
        dry_run,
    }
}

fn ssh(cli: &Cli, command: &SshCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::ssh;
    let mut loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    // what `up`'s flags chose, for this run and, once it is set up, in moi's [ssh] block
    let mut chose = false;
    if let SshCommand::Up { user, keys_only, passwords, inner: None, .. } = command {
        let ssh = &mut loaded.config.ssh;
        if let Some(user) = user.as_ref().filter(|u| ssh.user.as_ref() != Some(*u)) {
            ssh.user = Some(user.clone());
            chose = true;
        }
        if (*keys_only || *passwords) && ssh.keys_only == *passwords {
            ssh.keys_only = !*passwords;
            chose = true;
        }
    }
    let loaded = loaded;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let cx = ssh::Cx { host: &host, loaded: &loaded, state: &state, db: &db };
    let say = |out: &mut dyn Write, line: &str| {
        let _ = writeln!(out, "{}", loaded.masker.mask(line));
    };
    // after a change: the server's description follows it
    let record = |out: &mut dyn Write| {
        // the configuration as it is now (an `up` may just have written [ssh])
        let Ok(now) = crate::config::load(host.as_ref(), &cli.paths()) else { return };
        let config = Arc::new(now.config);
        match crate::snapshot::capture(&host, &config, &state, &db, &now.masker)
            .and_then(|_| crate::context::write(host.as_ref(), &config, &state, &now.masker))
        {
            Ok(_) => say(out, "snapshot and CONTEXT.md updated"),
            Err(e) => say(out, &format!("the snapshot afterwards failed ({e}): run `moi snapshot`")),
        }
    };
    match command {
        SshCommand::Up { hostname, dry_run, yes, inner, .. } => {
            // the unit behind the rollback timer: the way in only, into the record it was given
            if let Some(archive) = inner {
                let agreed = ssh::load(host.as_ref(), archive).is_some_and(|r| r.agreed);
                let asking = if agreed { ssh::Asking::Agreed } else { ssh::Asking::Nobody };
                let plan = ssh::plan(&cx, hostname.as_deref(), asking)?;
                if let Some(stop) = plan.stopped() {
                    return Err(Error::Usage(stop.text.clone()));
                }
                ssh::apply_path(&cx, &plan, archive).map_err(Error::Usage)?;
                return Ok(());
            }
            let asking = if *dry_run { ssh::Asking::Nobody } else { ssh::Asking::Owner };
            let mut plan = ssh::plan(&cx, hostname.as_deref(), asking)?;
            if chose {
                plan.record_again();
            }
            if cli.json && *dry_run {
                print_json(
                    out,
                    &json!({ "ok": plan.stopped().is_none(), "hostname": plan.settings.hostname, "changes": plan.changes(), "steps": plan.steps }),
                );
            } else {
                let _ = write!(out, "{}", loaded.masker.mask(&ssh::render(&plan)));
            }
            if plan.stopped().is_some() {
                return Err(Error::ProblemsFound);
            }
            if *dry_run || plan.changes() == 0 {
                return Ok(());
            }
            if !*yes {
                let name = &plan.settings.hostname;
                let question = crate::talk::Question::yes_no(
                    format!("SSH to this server from anywhere, through {name}"),
                    "Make these changes?",
                    "nothing changes, on this server or at Cloudflare.",
                )
                .now(format!("the plan above: {} lines marked `change` are what moi would do.", plan.changes()))
                .yes(format!(
                    "moi makes them in that order: the tunnel first, the sign-in next, the DNS record of {name} last, so the name never leads to this server without its sign-in. Each change is shown as it is made."
                ))
                .undo("`moi ssh down` removes what moi made (it puts back nothing it replaced, and asks before turning passwords on again).");
                if crate::talk::ask_yes_no(host.as_ref(), &question, false) != Some(true) {
                    say(out, "nothing was changed");
                    return Ok(());
                }
            }
            let (outcome, archive) = ssh::up(&cx, &plan)?;
            let (done, waiting) = match outcome {
                ssh::Outcome::Applied(done) => (done, false),
                ssh::Outcome::AwaitingConfirmation(done) => (done, true),
            };
            for line in &done {
                say(out, &format!("  {line}"));
            }
            ssh::write_records(&cx, &plan).map_err(Error::Usage)?;
            let mut right = true;
            match ssh::close_passwords(&cx, &plan, &archive) {
                Ok(Some(line)) => say(out, &format!("  {line}")),
                Ok(None) => {}
                Err(why) => {
                    right = false;
                    say(out, &format!("  ✗ {why}"));
                }
            }
            let mut said = ssh::Saying { dry_run: false, said: Vec::new() };
            let why = "you ran `moi ssh up`: a shell in a browser is Terminal in moi's app";
            if let Err(why) = ssh::terminal_gone(&cx, why, &mut said) {
                right = false;
                say(out, &format!("  ✗ {why}"));
            }
            record(out);
            // the proof: the tunnel answers for the public name
            let name = &plan.settings.hostname;
            let task = crate::ui::current()
                .task(&format!("Connecting to https://{name}/ from outside"))
                .explain("as a computer would, through Cloudflare and the tunnel")
                .expect(std::time::Duration::from_secs(5));
            let looked = ssh::handshake(&host, name);
            task.end(looked.is_ok() || looked.as_ref().is_err_and(|e| e.stage == "access"), "no answer");
            let verified = match looked {
                Ok(ms) => {
                    say(out, &format!("  ✓ an SSH server answers at https://{name}/ ({ms} ms)"));
                    true
                }
                Err(e) if e.stage == "access" => {
                    say(
                        out,
                        &format!(
                            "  ✓ the tunnel answers at https://{name}/, behind Cloudflare Access: on your computer, cloudflared signs you in first"
                        ),
                    );
                    true
                }
                Err(e) => {
                    say(
                        out,
                        &format!(
                            "  ✗ the look from outside failed ({}: {}). A new DNS record can take a minute: `moi ssh status` looks again; `moi ssh down` removes everything again",
                            e.stage, e.error
                        ),
                    );
                    false
                }
            };
            if waiting {
                say(
                    out,
                    &format!(
                        "Now open a NEW connection (`ssh {}`) and run `moi ssh confirm` within {} minutes.",
                        plan.settings.alias,
                        ssh::CONFIRM.as_secs() / 60
                    ),
                );
                say(out, "Without it, everything is put back as it was.");
            } else {
                say(out, "next: `moi ssh connect` prints the command that sets up a computer to reach this server");
            }
            if verified && right { Ok(()) } else { Err(Error::ProblemsFound) }
        }
        // done above, before any of moi's own files is read
        SshCommand::Status => {
            let settings = ssh::settings(host.as_ref(), &loaded)?;
            let status = ssh::status(&cx, &settings);
            if cli.json {
                print_json(out, &json!({ "ok": true, "status": status }));
            } else {
                let _ = write!(out, "{}", loaded.masker.mask(&ssh::render_status(&status)));
            }
            if status.up { Ok(()) } else { Err(Error::ProblemsFound) }
        }
        SshCommand::Connect => {
            let settings = ssh::settings(host.as_ref(), &loaded)?;
            let text = ssh::connect(host.as_ref(), &settings)?;
            if cli.json {
                print_json(
                    out,
                    &json!({ "ok": true, "command": text.split("\n\n").next().unwrap_or_default(), "alias": settings.alias, "hostname": settings.hostname }),
                );
            } else {
                let _ = write!(out, "{text}");
            }
            Ok(())
        }
        SshCommand::Authorize { key, name } => {
            let user = loaded
                .config
                .ssh
                .user
                .clone()
                .or_else(|| host.env("SUDO_USER"))
                .filter(|u| !u.is_empty())
                .unwrap_or_else(|| "root".to_string());
            let done = ssh::authorize(host.as_ref(), &user, key, name.as_deref())?;
            if let ssh::Authorized::Added(label, undo) = &done {
                crate::talk::changed(
                    host.as_ref(),
                    crate::talk::Change::new(
                        crate::talk::Place::Server,
                        format!("the keys that may log in as {user} (~{user}/.ssh/authorized_keys)"),
                        "you ran `moi ssh authorize`",
                    )
                    .before("the keys already there")
                    .after(format!("the key {label} may log in too"))
                    .undo(undo.clone()),
                );
            }
            let (added, label) = match &done {
                ssh::Authorized::Added(label, _) => (true, label),
                ssh::Authorized::AlreadyThere(label) => (false, label),
            };
            if cli.json {
                print_json(out, &json!({ "ok": true, "added": added, "user": user, "name": label }));
            } else if !added {
                say(out, &format!("that key is already allowed to log in as {user}: nothing was changed"));
            }
            Ok(())
        }
        SshCommand::Confirm => {
            let said = ssh::confirm(&cx)?;
            if cli.json {
                print_json(out, &json!({ "ok": true, "message": said }));
            } else {
                say(out, &said);
            }
            Ok(())
        }
        SshCommand::Down { dry_run, rollback } => {
            let made_before = host.changes().len();
            let said = match rollback {
                // the timer: what an unconfirmed change over the tunnel replaced is put back
                Some(archive) => ssh::rollback(&cx, archive, *dry_run).map_err(Error::Usage)?,
                None => {
                    if ssh::hostname_of(&cx).is_none() {
                        say(out, "nothing to remove: `moi ssh up` has made nothing on this server");
                        return Ok(());
                    }
                    let mut token = crate::cloudflare::token::stored(host.as_ref(), &loaded);
                    if token.is_none() && !*dry_run {
                        let why = "removing what `moi ssh up` made at Cloudflare needs the API token, and this server has none stored";
                        token = crate::cloudflare::token::request_for(
                            &host,
                            &loaded.paths,
                            &loaded.config.server.name,
                            ssh::hostname_of(&cx).as_deref(),
                            why,
                            &[crate::cloudflare::token::Scope::Ssh],
                        )?
                        .map(|(token, _)| token);
                    }
                    ssh::down(&cx, token, *dry_run).map_err(Error::Usage)?
                }
            };
            if cli.json {
                print_json(out, &json!({ "ok": true, "dry_run": dry_run, "removed": said }));
            } else {
                for line in &said {
                    say(out, &format!("  {line}"));
                }
                if said.is_empty() && host.changes().len() == made_before {
                    say(out, "nothing had been made");
                }
            }
            if !*dry_run {
                record(out);
            }
            Ok(())
        }
    }
}

fn verify(cli: &Cli, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::restore::verify;
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let config = Arc::new(loaded.config);
    // with nothing recorded yet there is nothing to hold the machine to
    if !host.exists(&state.snapshot()) {
        crate::snapshot::capture(&host, &config, &state, &db, &loaded.masker)?;
    }
    let items = verify::verify(&host, &config, &loaded.paths, &state, &db)?;
    if verify::settling(host.as_ref(), &db).is_some() {
        // the boot still settles: its verdict is the daemon's, at the start's limit; the screen says
        // what this look found
        verify::looked(&db, &items);
    } else {
        // one that passes is the verdict; one that fails takes off the boot's record what holds no longer
        verify::clear_what_holds_no_longer(host.as_ref(), &db, &items);
    }
    // the screen says so at once, where a daemon keeps one
    if host.exists(Path::new(crate::screen::FACTS)) {
        let _ = crate::screen::write(&host, &config, &loaded.paths.config, &state, &loaded.masker, false);
    }
    let failed = items.iter().filter(|i| i.failed()).count();
    let starting = items.iter().filter(|i| i.starting).count();
    if cli.json {
        let mut answer = json!({ "ok": true, "failed": failed, "checks": items });
        if starting > 0 {
            answer["starting"] = json!(starting);
        }
        print_json(out, &answer);
    } else {
        let _ = write!(out, "{}", loaded.masker.mask(&verify::render(&items)));
    }
    if failed == 0 { Ok(()) } else { Err(Error::ProblemsFound) }
}

/// `moi exposure`: thin over [`crate::exposure`].
fn exposure(cli: &Cli, host: &Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let cx = crate::routes::Cx { host, loaded: &loaded, state: &state, db: &db };
    let open = crate::exposure::look(&cx, &crate::docker::Docker::new(Arc::clone(host)));
    if cli.json {
        let mut doc = json!(open);
        doc["ok"] = json!(true);
        print_json(out, &doc);
    } else {
        let _ = write!(out, "{}", loaded.masker.mask(&open.render()));
    }
    Ok(())
}

/// `moi route`: thin over [`crate::routes`].
fn route(cli: &Cli, command: &RouteCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    let done = route_do(cli, command, Arc::clone(&host), out);
    // what this changed is judged again before the command ends: the next `moi status` and the screen
    // never show a problem about a name as it was (ARCHITECTURE.md § Routes, Saved names are asked again)
    if matches!(command, RouteCommand::Add(_) | RouteCommand::Edit(_) | RouteCommand::Remove { .. })
        && let Ok(loaded) = crate::config::load(host.as_ref(), &cli.paths())
    {
        let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
        if host.exists(&state.db())
            && let Ok(db) = state.open_db(host.as_ref())
        {
            let docker = crate::docker::Docker::new(Arc::clone(&host));
            let book = crate::routes::Book::load(&db);
            crate::routes::recheck::look(&host, &docker, loaded.config.network.shared.as_deref(), &book, &db);
        }
        crate::daemon::judge_again(host.as_ref(), &["routes"]);
    }
    done
}

/// `moi route proxy`: moi's own Traefik, installed or taken away.
fn route_proxy(
    command: &RouteProxyCommand,
    cx: &crate::routes::Cx<'_>,
    docker: &crate::docker::Docker,
    say: &dyn Fn(&mut dyn Write, &str),
    out: &mut dyn Write,
) -> Result<(), Error> {
    use crate::proxy::own;
    let host = cx.host;
    match command {
        RouteProxyCommand::Install { yes } => {
            if let Some(there) = crate::proxy::find(host, docker).first() {
                say(
                    out,
                    &format!(
                        "A reverse proxy runs here already, the container {}: nothing was changed.",
                        there.container
                    ),
                );
                return Ok(());
            }
            if let Some(why) = own::in_the_way(host.as_ref(), docker) {
                return Err(Error::Usage(why));
            }
            let Some(shared) = &cx.loaded.config.network.shared else {
                return Err(Error::Usage(
                    "no Docker network is chosen for the proxy and your apps to share, so the proxy could reach none of them: `moi init network` asks which, and then about the proxy".to_string(),
                ));
            };
            if !yes {
                let question = own::question(shared, crate::routes::ending(&cx.loaded.config));
                if crate::talk::ask_yes_no(host.as_ref(), &question, true) != Some(true) {
                    say(out, "Nothing was changed: `moi route proxy install --yes` installs it without asking.");
                    return Ok(());
                }
            }
            own::install(host, docker, cx.db, shared).map_err(Error::Usage)?;
            for problem in crate::network::keep(host, docker, &cx.loaded.config, cx.db, true)
                .map(|kept| kept.standing.problems)
                .unwrap_or_default()
            {
                say(out, &problem);
            }
            let kept = crate::routes::lan::keep(cx, docker, true);
            crate::house::sync(cx, docker, None);
            say(out, &kept.summary());
            Ok(())
        }
        RouteProxyCommand::Remove { yes } => {
            if !own::installed(host.as_ref()) {
                return Err(Error::Usage(format!(
                    "moi installed no reverse proxy on this server ({} is not moi's), so nothing was changed",
                    own::DIR
                )));
            }
            let names = crate::routes::Book::load(cx.db).names.len();
            let question = crate::talk::Question::yes_no(
                "moi's reverse proxy, Traefik",
                "Take it away?",
                "it stays, and every name goes on answering.",
            )
            .now(format!("moi's Traefik answers for {} on this server.", crate::init::count(names, "name", "names")))
            .yes("moi removes its container and its directory. No name answers until another reverse proxy runs here: moi remembers every name and writes it into that one within five minutes.")
            .undo("`moi route proxy install`, which gets every name again.");
            if !yes && crate::talk::ask_yes_no(host.as_ref(), &question, false) != Some(true) {
                say(out, "Nothing was changed: `moi route proxy remove --yes` takes it away without asking.");
                return Ok(());
            }
            own::remove(host.as_ref(), cx.db, "you took it away with `moi route proxy remove`").map_err(Error::Usage)
        }
    }
}

fn route_do(cli: &Cli, command: &RouteCommand, host: Arc<dyn Host>, out: &mut dyn Write) -> Result<(), Error> {
    use crate::routes::{self, lan, public};
    let loaded = crate::config::load(host.as_ref(), &cli.paths())?;
    let state = StateDir::new(PathBuf::from(&loaded.config.state.dir));
    state.ensure(host.as_ref())?;
    let db = state.open_db(host.as_ref())?;
    let cx = routes::Cx { host: &host, loaded: &loaded, state: &state, db: &db };
    let docker = crate::docker::Docker::new(Arc::clone(&host));
    let say = |out: &mut dyn Write, line: &str| {
        let _ = writeln!(out, "{}", loaded.masker.mask(line));
    };
    // moi's own Homepage answers to the names it has, and to no other (§ Homepage cards)
    let homepage_names = |out: &mut dyn Write| {
        let names = crate::homepage::install::names(&routes::Book::load(&db));
        match crate::homepage::install::allow(host.as_ref(), &names) {
            Ok(Some(line)) => say(out, &format!("moi: {line}")),
            Ok(None) => {}
            Err(why) => say(out, &format!("moi: Homepage does not answer to its new names yet: {why}")),
        }
    };
    let asked = |settings: &RouteSettings| public::Asked {
        name: settings.name.clone(),
        port: settings.port,
        who: settings.who,
        email: settings.email.clone(),
        health: settings.health.clone(),
        open: settings.public.clone(),
        blocked: settings.block.clone(),
        only: settings.only.clone(),
        keyword: settings.keyword.clone(),
        at_home: settings.at_home.as_deref().map(|how| how == "direct"),
        key: settings.health_key.as_deref().map(|key| key == "publishable"),
        yes: settings.yes,
        ..public::Asked::default()
    };
    // plan, show, ask, make, and the monitor
    let make = |out: &mut dyn Write, asked: &public::Asked| -> Result<Option<String>, Error> {
        let plan = match public::plan(&cx, &docker, asked)? {
            public::Planned::Go(plan) => plan,
            public::Planned::Stop(why, true) => {
                say(out, &why);
                return Ok(None);
            }
            public::Planned::Stop(why, false) => return Err(Error::Usage(why)),
        };
        let name = plan.entry.name.clone();
        // the flags of an edit are the user's word already: the plan is shown, and done
        if asked.answers_itself() {
            for line in &plan.lines {
                say(out, &format!("  {line}"));
            }
        } else {
            let question = crate::talk::Question::yes_no(
                format!("The public name {name}"),
                "Make it?",
                format!("nothing changes: {name} stays as it is."),
            )
            .now(match &asked.editing {
                Some(entry) => format!("{} is a public name of moi's, as `moi route list` shows it.", entry.name),
                None => format!("{name} does not lead to this server; {} is reached only at home.", plan.entry.app),
            })
            .yes(plan.lines.iter().map(|l| format!("- {l}")).collect::<Vec<_>>().join("\n"))
            .undo(format!("`moi route remove {name}` takes it away again, the route in the proxy first."));
            if crate::talk::ask_yes_no(host.as_ref(), &question, false) != Some(true) {
                say(out, &format!("Nothing was changed: {name} was not made."));
                return Ok(None);
            }
        }
        let opened = routes::open(&cx, &docker, true).map_err(Error::Usage)?;
        for line in public::apply(&cx, &opened, &plan).map_err(Error::Usage)? {
            say(out, &format!("  {line}"));
        }
        Ok(Some(plan.entry.name.clone()))
    };
    // what the house needs of a change: the certificate, and AdGuard Home's answers
    let house = |out: &mut dyn Write| {
        let synced = crate::house::sync(&cx, &docker, None);
        for line in &synced.lines {
            say(out, &format!("  done   {line}"));
        }
        for problem in synced.problems.iter().chain(&synced.open) {
            say(out, &format!("  NOT done: {}", loaded.masker.mask(problem)));
        }
    };
    let monitor = |out: &mut dyn Write, name: &str| {
        let key = format!("route:{name}");
        devbox_monitors(&host, &loaded.config, &state, (&loaded.paths, true), &|owner| owner == key, out);
    };
    match command {
        RouteCommand::List { all } => {
            let listing = routes::list(&cx, &docker, *all);
            if cli.json {
                print_json(
                    out,
                    &json!({
                        "ok": listing.stopped.is_none(),
                        "names": listing.rows,
                        "stopped": listing.stopped,
                        "doubles": listing.doubles,
                    }),
                );
            } else {
                let _ = write!(out, "{}", loaded.masker.mask(&listing.render()));
            }
            Ok(())
        }
        RouteCommand::Proxy(command) => route_proxy(command, &cx, &docker, &say, out),
        RouteCommand::Add(args) => {
            // a server without a proxy is asked first whether moi installs one
            if host.at_terminal()
                && !args.settings.yes
                && let Some(shared) = &loaded.config.network.shared
                && crate::proxy::own::wanted(&host, &docker, &db)
            {
                use crate::proxy::own;
                let question = own::question(shared, routes::ending(&loaded.config));
                match crate::talk::ask_yes_no(host.as_ref(), &question, true) {
                    Some(true) => own::install(&host, &docker, &db, shared).map_err(Error::Usage)?,
                    Some(false) => own::decline(&db),
                    None => {}
                }
            }
            let asked = public::Asked {
                container: args.container.clone(),
                video: args.video,
                domain: args.domain.clone(),
                ..asked(&args.settings)
            };
            let Some(name) = make(out, &asked)? else { return Ok(()) };
            if let Some(domain) = name.split_once('.').map(|(_, domain)| domain) {
                let zone = args.domain.clone().unwrap_or_else(|| domain.to_string());
                crate::cloudflare::token::write_section(host.as_ref(), &loaded.paths, Some(&zone))
                    .map_err(Error::Usage)?;
            }
            house(out);
            monitor(out, &name);
            homepage_names(out);
            say(
                out,
                &format!(
                    "{name} is made. `moi route test {name}` follows it from the internet to the container and says where it stops, if it does."
                ),
            );
            Ok(())
        }
        RouteCommand::Edit(args) => {
            let book = routes::Book::load(&db);
            let settings = &args.settings;
            if let Some(entry) = book.entry(&args.route).filter(|e| e.public).cloned() {
                if args.on || args.off {
                    return Err(Error::Usage(format!(
                        "{} is a public name, which is there or not, never switched off; nothing was changed: `moi route remove {}` takes it away",
                        entry.name, entry.name
                    )));
                }
                if let Some(card) = &args.homepage {
                    // the app's own name at home, written out: never a name to fill in
                    let home = book.names.iter().find(|e| !e.public && e.container == entry.container);
                    let what = match home {
                        Some(home) => format!(
                            "`moi route edit {} --homepage {}` changes the card of {}",
                            home.name, card, entry.container
                        ),
                        None => {
                            format!("{} has no name at home, so no card: `moi route list` says why", entry.container)
                        }
                    };
                    return Err(Error::Usage(format!(
                        "{} is a public name, and a card in Homepage belongs to an app's name at home; nothing was changed: {what}",
                        entry.name
                    )));
                }
                let asked = public::Asked { editing: Some(entry.clone()), ..asked(settings) };
                let Some(name) = make(out, &asked)? else { return Ok(()) };
                if name != entry.name {
                    // a new name is a new route: the old one goes once the new one stands
                    let opened = routes::open(&cx, &docker, true).map_err(Error::Usage)?;
                    for line in public::remove(&cx, &opened, &entry.name, true)? {
                        say(out, &format!("  {line}"));
                    }
                    monitor(out, &entry.name);
                }
                house(out);
                monitor(out, &name);
                return Ok(());
            }
            // a name on the LAN: its first part, its port, on or off
            let at_terminal = host.at_terminal() && !settings.yes;
            let typed = |question: &crate::talk::Question| -> Option<String> {
                if !at_terminal {
                    return None;
                }
                crate::talk::ask_line(host.as_ref(), question).filter(|a| !a.is_empty())
            };
            let ending = routes::ending(&loaded.config).to_string();
            let lan_name = routes::Book::load(&db)
                .names
                .iter()
                .find(|e| {
                    !e.public
                        && (e.name == args.route
                            || e.name.split('.').next() == Some(args.route.as_str())
                            || e.container == args.route)
                })
                .map(|e| (e.name.clone(), e.container.clone(), e.port()));
            let mut card = args.homepage.as_deref().map(|word| word == "yes");
            let nothing_said =
                settings.name.is_none() && settings.port.is_none() && !args.on && !args.off && card.is_none();
            let mut change = lan::Change {
                label: settings.name.clone(),
                port: settings.port,
                on: if args.on {
                    Some(true)
                } else if args.off {
                    Some(false)
                } else {
                    None
                },
                // whether moi's route takes the place of one moi did not make is only ever asked
                ask: (nothing_said || args.on) && !settings.yes && host.at_terminal(),
            };
            // a name moi does not have yet has nothing to change but whether it takes the name
            if nothing_said && lan_name.is_some() {
                use crate::talk::Question;
                let (full, container, port) =
                    lan_name.clone().unwrap_or_else(|| (format!("{}.{ending}", args.route), args.route.clone(), 0));
                change.label = typed(
                    &Question::text(
                        format!("The name of {container} at home"),
                        "Its first part:",
                        format!("it stays {full}."),
                    )
                    .now(format!("devices on your home network reach {container} as {full}."))
                    .yes(format!("the name becomes what you type, then .{ending}; {full} stops answering."))
                    // the new name is not known yet: the change that follows names the whole command
                    .undo("none needed now: the change that renames it says the whole command, with the new name, that gives the old one back"),
                );
                change.port = typed(
                    &Question::text(format!("The port of {container}'s page"), "Port:", format!("it stays {port}."))
                        .now(format!("the reverse proxy sends {full} to port {port} of {container}."))
                        .yes("the reverse proxy sends it to the port typed instead."),
                )
                .and_then(|p| p.parse().ok());
                let choice = crate::talk::Choice::new(
                    format!("The name {full}"),
                    [
                        ("Keep it", "it stays as it is".to_string()),
                        ("On", format!("{full} answers at home")),
                        ("Off", format!("{full} stops answering, and the daemon does not make it again")),
                    ],
                    0,
                )
                .undo(format!("`moi route edit {full} --on` or `--off` switches it back."));
                change.on = match crate::talk::ask_choice(host.as_ref(), &choice) {
                    Some(1) => Some(true),
                    Some(2) => Some(false),
                    _ => None,
                };
                if loaded.config.homepage.on() {
                    let choice = crate::talk::Choice::new(
                        format!("{full} on Homepage"),
                        [
                            ("Keep it", "its card stays as it is".to_string()),
                            ("Yes", format!("Homepage shows a card for {full}")),
                            ("No", "its card goes, and moi makes none again".to_string()),
                        ],
                        0,
                    )
                    .undo(format!("`moi route edit {full} --homepage yes` or `no` switches it back."));
                    card = match crate::talk::ask_choice(host.as_ref(), &choice) {
                        Some(1) => Some(true),
                        Some(2) => Some(false),
                        _ => None,
                    };
                }
            }
            if change == lan::Change::default() && card.is_none() {
                return Err(Error::Usage(
                    "nothing was said to change, so nothing was changed: give `--name`, `--port`, `--on`, `--off` or `--homepage yes|no` (a name at home has no sign-in or health path of its own)".to_string(),
                ));
            }
            // the card first: it is found by the name the user typed, which a change may replace
            if let Some(show) = card {
                say(out, &lan::card(&cx, &args.route, show).map_err(Error::Usage)?);
            }
            if change != lan::Change::default() {
                let (_, said) = lan::change(&cx, &docker, &args.route, &change).map_err(Error::Usage)?;
                for line in said {
                    say(out, &line);
                }
            }
            let kept = lan::keep(&cx, &docker, true);
            if let Some(line) = &kept.homepage {
                say(out, &format!("moi: {line}"));
            }
            if let Some(summary) = crate::homepage::cards::keep(&cx, &docker).and_then(|synced| synced.summary()) {
                say(out, &summary);
            }
            // a container put on the shared network stays the daemon's to put back there after it
            // is made again: it joins the ones the user named (§ The shared network)
            let network = &loaded.config.network;
            for (container, on) in &kept.connected {
                if network.shared.as_ref() == Some(on) && !network.connect.contains(container) {
                    crate::init::edit::apply(host.as_ref(), &cli.paths(), |text| {
                        crate::init::edit::append(text, "network", "connect", &crate::secret::quote(container))
                    })?;
                    say(
                        out,
                        &format!(
                            "{container} stays on {on}: the daemon connects it again whenever it is made anew (written as [network] connect)"
                        ),
                    );
                }
            }
            say(out, &kept.summary());
            if kept.problems.is_empty() && kept.stopped.is_none() { Ok(()) } else { Err(Error::ProblemsFound) }
        }
        RouteCommand::Remove { name } => {
            let book = routes::Book::load(&db);
            if book.entry(name).is_some_and(|e| !e.public) {
                return Err(Error::Usage(format!(
                    "{name} is a name at home, which its container has as long as it is there, so nothing was changed: `moi route edit {name} --off` switches it off"
                )));
            }
            let opened = routes::open(&cx, &docker, true).map_err(Error::Usage)?;
            for line in public::remove(&cx, &opened, name, true)? {
                say(out, &format!("  {line}"));
            }
            house(out);
            monitor(out, name);
            homepage_names(out);
            Ok(())
        }
        RouteCommand::Test { name } => {
            let book = routes::Book::load(&db);
            let short = |e: &&routes::Entry| e.name.split('.').next() == Some(name.as_str());
            let opened = routes::open(&cx, &docker, true);
            let way = match book.entry(name).or_else(|| book.names.iter().find(short)) {
                Some(entry) => routes::test::follow(&cx, &docker, opened.as_ref(), entry),
                // one another tool or a person made is followed as far as moi can see it
                None => {
                    let others = opened.as_ref().map(|o| routes::others::list(&cx, &docker, o, &book));
                    let Some(other) = others.unwrap_or_default().into_iter().find(|o| o.name == *name) else {
                        return Err(Error::Usage(format!(
                            "nothing on this server answers for {name}, so there is nothing to follow: `moi route list` shows the names"
                        )));
                    };
                    routes::others::follow(&cx, &docker, &other)
                }
            };
            if cli.json {
                print_json(out, &json!({ "ok": way.ok(), "name": way.name, "stages": way.stages }));
            } else {
                let _ = write!(out, "{}", loaded.masker.mask(&way.render()));
            }
            if way.ok() { Ok(()) } else { Err(Error::ProblemsFound) }
        }
    }
}
