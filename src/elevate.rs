//! Running as root without typing `sudo` (ARCHITECTURE.md § Security, Running as root).
//!
//! A command that needs root, started by another user, is started again through `sudo` with the same
//! arguments: sudo asks for the password, and the command runs as if it had been typed after `sudo`.
//! moi's own variables (`MOI_CONFIG`, `MOI_SECRETS`, `MOI_SECRET_*`) and the terminal's (`MOI_PLAIN` and
//! [`crate::ui::VARIABLES`]: `NO_COLOR`, `COLUMNS`, …) go along by name; nothing else does.

use std::path::Path;

use crate::cli::{Cli, Command, ConfigCommand, McpCommand, SshCommand};
use crate::error::Error;
use crate::host::{Cmd, Host};
use crate::state::history::is_root;

/// Where sudo is looked for, in order.
pub const SUDO: [&str; 2] = ["/usr/bin/sudo", "/bin/sudo"];

/// Set in the environment of the moi that sudo starts, so that a sudo that does not make root is not
/// tried again in a loop.
pub const ELEVATED: &str = "MOI_ELEVATED";

/// What `moi` does with a parsed command line.
#[derive(Debug)]
pub enum Decision {
    /// Run the command in this process.
    Run,
    /// Run this instead (sudo, then moi with the same arguments) and exit with its exit code.
    Sudo(Cmd),
}

/// Every command reads or changes root's files (`/etc/moi`, the state dir, the system), except these.
pub fn needs_root(command: &Command) -> bool {
    !matches!(
        command,
        Command::Completions { .. }
            | Command::Screen
            | Command::Man
            | Command::Config(ConfigCommand::Path)
            | Command::Mcp(McpCommand::Commands)
            | Command::App(crate::cli::AppCommand::Serve { .. })
            | Command::Terminal(_)
            | Command::Ssh(SshCommand::Session)
    )
}

/// Whether and how to start again through sudo. `exe` is this binary, `args` the command line after
/// the program name, `env` the names of the variables set in this process.
///
/// Not elevated: root; a command that needs no root; `MOI_NO_SUDO` set (to anything but `0`); a fixture
/// machine (`MOI_ROOT`), which is not this machine.
pub fn decide(host: &dyn Host, cli: &Cli, exe: &Path, args: &[String], env: &[String]) -> Result<Decision, Error> {
    let off = host.env("MOI_NO_SUDO").is_some_and(|v| !v.is_empty() && v != "0");
    if !needs_root(&cli.command) || off || host.env("MOI_ROOT").is_some() || is_root(host) {
        return Ok(Decision::Run);
    }
    if host.env(ELEVATED).is_some() {
        return Err(Error::Usage(
            "needs root: sudo ran moi, but not as root (sudo may be set up to run commands as another user): log in as root (`su -`), then run it again".into(),
        ));
    }
    let Some(sudo) = SUDO.iter().find(|path| host.exists(Path::new(path))) else {
        return Err(Error::Usage(
            "needs root: run it as root (there is no sudo on this server): log in as root (`su -`), then run it again"
                .into(),
        ));
    };
    let mut keep: Vec<&str> = env
        .iter()
        .map(String::as_str)
        .filter(|name| {
            // SSH's: `moi firewall apply` arranges its way back when the user is connected over SSH
            matches!(*name, "MOI_CONFIG" | "MOI_SECRETS" | "MOI_PLAIN" | "SSH_CONNECTION" | "SSH_CLIENT" | "SSH_TTY")
                || name.starts_with("MOI_SECRET_")
                || crate::ui::VARIABLES.contains(name)
        })
        .chain([ELEVATED])
        .collect();
    keep.sort_unstable();
    keep.dedup();
    let cmd = Cmd::new(*sudo)
        .arg(format!("--preserve-env={}", keep.join(",")))
        .arg("--")
        .arg(exe.display().to_string())
        .args(args.iter().cloned())
        .env(ELEVATED, "1");
    Ok(Decision::Sudo(cmd))
}
