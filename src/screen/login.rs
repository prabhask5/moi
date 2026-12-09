//! moi's screen at login (ARCHITECTURE.md § The screen): the shell runs `moi`, and the system's own
//! welcome text is off. Set up only after a yes at a terminal, and put back by `moi uninstall`.
//!
//! What was changed is written into moi's own script, so that it can be undone whatever became of the
//! state directory.

use std::path::Path;

use crate::error::Error;
use crate::host::{FileKind, Host};

/// What login shells of the `sh` family read.
pub const SCRIPT: &str = "/etc/profile.d/moi.sh";
/// What fish reads, where it is installed.
const FISH: &str = "/etc/fish/conf.d/moi.fish";
/// What zsh reads on systems where it does not read `/etc/profile` (Debian, Ubuntu).
const ZSH: &str = "/etc/zsh/zprofile";
const ZSH_BLOCK: &str =
    "# moi:begin (removed by `moi uninstall`)\n[ -r /etc/profile.d/moi.sh ] && . /etc/profile.d/moi.sh\n# moi:end\n";
/// The login message of the verification after a boot, for servers without moi's screen.
pub const MESSAGE: &str = "/run/motd.d/50-moi";

const SYSTEM: &str = "/etc/update-motd.d";
/// The system's scripts whose place moi's screen takes. Others stay: "restart required", a file system
/// check that is due, a new release, and whatever the owner wrote.
const REPLACED: [&str; 8] = [
    "00-header",
    "10-help-text",
    "10-uname",
    "50-landscape-sysinfo",
    "50-motd-news",
    "88-esm-announce",
    "90-updates-available",
    "91-contract-ua-esm-status",
];

pub fn installed(host: &dyn Host) -> bool {
    host.exists(Path::new(SCRIPT))
}

/// The system's scripts that show something now.
fn shown(host: &dyn Host) -> Vec<String> {
    REPLACED
        .iter()
        .map(|name| format!("{SYSTEM}/{name}"))
        .filter(|path| host.metadata(Path::new(path)).is_ok_and(|m| m.mode & 0o111 != 0))
        .collect()
}

/// zsh's own file, when it needs a line of moi's.
fn zsh_needs_it(host: &dyn Host) -> Option<String> {
    let text = host.read_to_string(Path::new(ZSH)).ok()?;
    let reads_profile = text.lines().any(|l| !l.trim_start().starts_with('#') && l.contains("/etc/profile"));
    (!reads_profile).then_some(text)
}

/// The question `moi init` asks: it names everything that is not moi's and would change.
pub fn question(host: &dyn Host) -> String {
    let mut changes = String::new();
    let off = shown(host);
    if !off.is_empty() {
        let names: Vec<&str> = off.iter().filter_map(|p| p.rsplit('/').next()).collect();
        changes.push_str(&format!("This turns off the system's own text ({SYSTEM}: {}).\n", names.join(", ")));
    }
    if zsh_needs_it(host).is_some() {
        changes.push_str(&format!("This adds a line to {ZSH}.\n"));
    }
    if !changes.is_empty() {
        changes.push_str("`moi uninstall` puts it back.\n");
    }
    format!(
        "moi can greet you with its own screen when you log in: how the server is, at a glance.\n{changes}Show it at login? [Y/n] "
    )
}

fn script(binary: &str, record: &[String]) -> String {
    let record: String = record.iter().map(|line| format!("# {line}\n")).collect();
    format!(
        "# Written by `moi init`, removed by `moi uninstall`: moi's screen at login.\n# Once per login, for people only; `touch ~/.hushlogin` turns it off for one user.\n{record}case $- in\n*i*)\n    if [ -z \"${{MOI_GREETED-}}\" ] && [ -z \"${{SUDO_USER-}}\" ] && [ -t 1 ] && [ ! -e \"$HOME/.hushlogin\" ] && [ -x {binary} ]; then\n        export MOI_GREETED=1\n        {binary} || :\n    fi\n    ;;\nesac\n"
    )
}

/// What moi's script says was changed: `off <path> <mode>` and `link <path> <target>`.
fn recorded(host: &dyn Host) -> Vec<String> {
    host.read_to_string(Path::new(SCRIPT))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("# "))
        .filter(|l| l.starts_with("off /") || l.starts_with("link /"))
        .map(str::to_string)
        .collect()
}

/// Show moi's screen at login and turn the system's text off. Again on a server that has it: the same,
/// for what a package brought back since.
pub fn install(host: &dyn Host, binary: &str) -> Result<(), Error> {
    let write = |path: &str, text: &str| {
        host.write(Path::new(path), text.as_bytes(), 0o644).map_err(|e| Error::host(format!("cannot write {path}"), e))
    };
    let mut record = recorded(host);
    let mut links = Vec::new();
    let mut scripts = Vec::new();
    for path in shown(host) {
        let file = Path::new(&path);
        // a link leads into a package: the link goes, the package's file is left alone
        let is_link = host.symlink_metadata(file).is_ok_and(|m| m.kind == FileKind::Symlink);
        let line = if is_link {
            let target = host.read_link(file).map_err(|e| Error::host(format!("cannot read {path}"), e))?;
            links.push(path.clone());
            format!("link {path} {}", target.display())
        } else {
            let mode = host.metadata(file).map_err(|e| Error::host(format!("cannot read {path}"), e))?.mode;
            scripts.push((path.clone(), mode));
            format!("off {path} {mode:o}")
        };
        if !record.contains(&line) {
            record.push(line);
        }
    }
    // the record first: whatever happens next can be undone
    host.create_dir_all(Path::new("/etc/profile.d"), 0o755)
        .map_err(|e| Error::host("cannot create /etc/profile.d", e))?;
    write(SCRIPT, &script(binary, &record))?;
    for path in links {
        host.remove_file(Path::new(&path)).map_err(|e| Error::host(format!("cannot turn off {path}"), e))?;
    }
    for (path, mode) in scripts {
        host.set_mode(Path::new(&path), mode & !0o111)
            .map_err(|e| Error::host(format!("cannot turn off {path}"), e))?;
    }
    if let Some(text) = zsh_needs_it(host) {
        let gap = if text.is_empty() || text.ends_with('\n') { "" } else { "\n" };
        write(ZSH, &format!("{text}{gap}{ZSH_BLOCK}"))?;
    }
    if host.exists(Path::new("/etc/fish")) {
        host.create_dir_all(Path::new("/etc/fish/conf.d"), 0o755)
            .map_err(|e| Error::host("cannot create /etc/fish/conf.d", e))?;
        write(
            FISH,
            &format!(
                "# Written by `moi init`, removed by `moi uninstall`: moi's screen at login.\nif status is-login; and status is-interactive; and not set -q MOI_GREETED; and not set -q SUDO_USER; and isatty stdout; and not test -e ~/.hushlogin; and test -x {binary}\n    set -gx MOI_GREETED 1\n    {binary}\nend\n"
            ),
        )?;
    }
    // the screen says how the last boot went, and keeps saying it truthfully
    let _ = host.remove_file(Path::new(MESSAGE));
    Ok(())
}

/// Undo [`install`]. Returns what was done.
pub fn remove(host: &dyn Host) -> Vec<String> {
    if !installed(host) {
        return Vec::new();
    }
    let mut left = Vec::new();
    for line in recorded(host) {
        let mut words = line.splitn(3, ' ');
        let (Some(how), Some(path), Some(was)) = (words.next(), words.next(), words.next()) else { continue };
        let file = Path::new(path);
        let back = match how {
            // a package that was removed since took its script along
            "off" if !host.exists(file) => continue,
            "off" => u32::from_str_radix(was, 8).is_ok_and(|mode| host.set_mode(file, mode).is_ok()),
            _ if host.symlink_metadata(file).is_ok() || !host.exists(Path::new(was)) => continue,
            _ => host.symlink(Path::new(was), file).is_ok(),
        };
        if !back {
            left.push(path.to_string());
        }
    }
    if let Ok(text) = host.read_to_string(Path::new(ZSH))
        && text.contains(ZSH_BLOCK)
        && host.write(Path::new(ZSH), text.replace(ZSH_BLOCK, "").as_bytes(), 0o644).is_err()
    {
        left.push(ZSH.to_string());
    }
    let _ = host.remove_file(Path::new(FISH));
    if !left.is_empty() {
        // the script holds the record, so it stays until everything is back
        return vec![format!("could not put back {}: see the record in {SCRIPT}", left.join(", "))];
    }
    match host.remove_file(Path::new(SCRIPT)) {
        Ok(()) => vec!["removed moi's screen from the login; the system's own text is back".to_string()],
        Err(e) => vec![format!("could not remove {SCRIPT}: {e}")],
    }
}
