//! moi's screen at login (ARCHITECTURE.md § The screen): the shell runs `moi`, and the system's own
//! welcome text is off. Set up only after a yes at a terminal, and put back by `moi uninstall`.
//!
//! What was changed is written into moi's own script, so that it can be undone whatever became of the
//! state directory.

use std::path::Path;

use crate::error::Error;
use crate::host::{Cmd, FileKind, Host};
use crate::talk::Question;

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

/// Cockpit's line ("Web console: https://…"): a link of its package into `/run` (Fedora, RHEL and
/// theirs, openSUSE). The link goes, as a link of Ubuntu's does.
const COCKPIT: &str = "/etc/motd.d/cockpit";
/// openSUSE's greeting, which its release package keeps in `/usr`, and the name under which a link to
/// `/dev/null` silences it (pam_motd(8)): moi adds that link and changes nothing of the package's.
const WELCOME: &str = "/usr/lib/motd.d/welcome";
const WELCOME_OFF: &str = "/etc/motd.d/welcome";

/// Ubuntu's timer that fetches news for the login message (`50-motd-news`, above): with moi's screen
/// in its place it has nothing to show, and when it fails `moi verify` would count it.
pub const NEWS_TIMER: &str = "motd-news.timer";

/// Whether a unit is enabled: `systemctl is-enabled` says `enabled`. Without systemctl, or without the
/// unit, it is not.
fn enabled(host: &dyn Host, unit: &str) -> bool {
    host.run(&Cmd::new("systemctl").args(["is-enabled", unit]))
        .is_ok_and(|out| out.success() && String::from_utf8_lossy(&out.stdout).trim() == "enabled")
}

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

fn is_link(host: &dyn Host, path: &str) -> bool {
    host.symlink_metadata(Path::new(path)).is_ok_and(|m| m.kind == FileKind::Symlink)
}

/// The texts of the other systems that show now: links that go, and files that get silenced.
fn others(host: &dyn Host) -> (Vec<String>, Vec<(String, String)>) {
    let links = if is_link(host, COCKPIT) { vec![COCKPIT.to_string()] } else { Vec::new() };
    let nothing_there_yet = host.symlink_metadata(Path::new(WELCOME_OFF)).is_err();
    let silenced = if host.exists(Path::new(WELCOME)) && nothing_there_yet {
        vec![(WELCOME.to_string(), WELCOME_OFF.to_string())]
    } else {
        Vec::new()
    };
    (links, silenced)
}

/// zsh's own file, when it needs a line of moi's.
fn zsh_needs_it(host: &dyn Host) -> Option<String> {
    let text = host.read_to_string(Path::new(ZSH)).ok()?;
    let reads_profile = text.lines().any(|l| !l.trim_start().starts_with('#') && l.contains("/etc/profile"));
    (!reads_profile).then_some(text)
}

/// The question `moi init` asks: it names everything that is not moi's and would change.
pub fn question(host: &dyn Host) -> Question {
    let off = shown(host);
    let mut texts = Vec::new();
    if !off.is_empty() {
        let names: Vec<&str> = off.iter().filter_map(|p| p.rsplit('/').next()).collect();
        texts.push(format!("{SYSTEM}: {}", names.join(", ")));
    }
    let (links, silenced) = others(host);
    texts.extend(links);
    texts.extend(silenced.into_iter().map(|(text, _)| text));
    let mut yes = format!(
        "moi writes {SCRIPT}: whoever logs in to this server (over SSH or at its screen) first sees moi's screen: how the server is, at a glance, and what needs you."
    );
    if !texts.is_empty() {
        yes.push_str(&format!(" The system's own text at login is turned off ({}).", texts.join("; ")));
    }
    if zsh_needs_it(host).is_some() {
        yes.push_str(&format!(" A line is added to {ZSH}, so that zsh shows it too."));
    }
    if enabled(host, NEWS_TIMER) {
        yes.push_str(&format!(
            " {NEWS_TIMER}, which fetches Ubuntu's news for that text, is switched off: nothing would show it."
        ));
    }
    // the question is about what is there: with moi's screen on, whether it stays
    if installed(host) {
        return Question::yes_no(
            "moi's screen when you log in",
            "Keep it at login?",
            format!(
                "moi removes {SCRIPT} and puts the system's own text at login back as it was (moi wrote down what it turned off); this is not asked again."
            ),
        )
        .now(format!("whoever logs in to this server first sees moi's screen ({SCRIPT})."))
        .yes("it stays, as it is now.")
        .undo("`moi init login` and answer yes shows moi's screen again.");
    }
    let now = if texts.is_empty() {
        "when you log in, you see the text the system shows by itself.".to_string()
    } else {
        format!("when you log in, you see the text the system shows by itself ({}).", texts.join("; "))
    };
    Question::yes_no(
        "moi's screen when you log in",
        "Show it at login?",
        "you keep the system's own text at login, and this is not asked again; `moi` shows the same screen whenever you type it.",
    )
    .now(now)
    .yes(yes)
    .undo("`moi init login` and answer no puts the system's text back as it was (moi wrote down what it turned off); `moi uninstall` does it as well.")
}

fn script(binary: &str, record: &[String]) -> String {
    let record: String = record.iter().map(|line| format!("# {line}\n")).collect();
    format!(
        "# Written by `moi init`, removed by `moi uninstall`: moi's screen at login.\n# Once per login, for people only; `touch ~/.hushlogin` turns it off for one user.\n{record}case $- in\n*i*)\n    if [ -z \"${{MOI_GREETED-}}\" ] && [ -z \"${{SUDO_USER-}}\" ] && [ -t 1 ] && [ ! -e \"$HOME/.hushlogin\" ] && [ -x {binary} ]; then\n        export MOI_GREETED=1\n        {binary} || :\n    fi\n    ;;\nesac\n"
    )
}

/// What moi's script says was changed: `off <path> <mode>`, `link <path> <target>` (a link that was
/// removed), `mask <path> <target>` (a link moi added) and `timer <unit> enabled` (a timer moi
/// switched off).
fn recorded(host: &dyn Host) -> Vec<String> {
    host.read_to_string(Path::new(SCRIPT))
        .unwrap_or_default()
        .lines()
        .filter_map(|l| l.strip_prefix("# "))
        .filter(|l| {
            l.starts_with("off /") || l.starts_with("link /") || l.starts_with("mask /") || l.starts_with("timer ")
        })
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
    let (more_links, silenced) = others(host);
    for path in more_links {
        let target = host.read_link(Path::new(&path)).map_err(|e| Error::host(format!("cannot read {path}"), e))?;
        let line = format!("link {path} {}", target.display());
        if !record.contains(&line) {
            record.push(line);
        }
        links.push(path);
    }
    for (_, off) in &silenced {
        let line = format!("mask {off} /dev/null");
        if !record.contains(&line) {
            record.push(line);
        }
    }
    // Ubuntu's news for the login message: nothing shows it any more
    let news = enabled(host, NEWS_TIMER);
    if news {
        let line = format!("timer {NEWS_TIMER} enabled");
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
    for (_, off) in silenced {
        host.create_dir_all(Path::new("/etc/motd.d"), 0o755)
            .map_err(|e| Error::host("cannot create /etc/motd.d", e))?;
        host.symlink(Path::new("/dev/null"), Path::new(&off))
            .map_err(|e| Error::host(format!("cannot write {off}"), e))?;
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
    // a timer that will not stop is left as it is: `moi verify` names its failures as harmless
    if news && crate::system::switch_off(host, &[NEWS_TIMER]) {
        crate::talk::changed(
            host,
            crate::talk::Change::new(
                crate::talk::Place::Server,
                format!("timer {NEWS_TIMER}"),
                "it fetches Ubuntu's news for the login message, which moi's screen replaces: nothing would show it, and when it fails it counts as a failed unit",
            )
            .before("enabled: Ubuntu's news fetched for the login message")
            .after("disabled and stopped, and the failure of motd-news.service forgotten")
            .undo(format!("`moi init login` and answer no, or `moi uninstall`, switches it on again (`sudo systemctl enable --now {NEWS_TIMER}`)")),
        );
    }
    if !news {
        forget_news_failure(host);
    }
    // the screen says how the last boot went, and keeps saying it truthfully
    let _ = host.remove_file(Path::new(MESSAGE));
    Ok(())
}

/// Where moi switched Ubuntu's news timer off (now, or a moi before this one), its service's last
/// failure is forgotten as a change: it does not run any more, and it counted as a failed unit. Called
/// by `moi init login`, `moi doctor --fix` and the daemon's daily job (J of QA pass 3: a server whose
/// timer an older moi switched off kept the failure, because only the switch cleared it). Returns
/// whether it forgot one.
pub fn forget_news_failure(host: &dyn Host) -> bool {
    let news_service = NEWS_TIMER.replace(".timer", ".service");
    let switched_off = recorded(host).iter().any(|line| *line == format!("timer {NEWS_TIMER} enabled"));
    if !(switched_off
        && host
            .run(&Cmd::new("systemctl").args(["is-failed", &news_service]))
            .is_ok_and(|out| String::from_utf8_lossy(&out.stdout).trim() == "failed")
        && host.run(&Cmd::new("systemctl").args(["reset-failed", &news_service])).is_ok_and(|o| o.success()))
    {
        return false;
    }
    crate::talk::changed(
        host,
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("service {news_service}"),
            format!("moi switched {NEWS_TIMER} off, and its last failure still counted as a failed unit (Beszel, `systemctl --failed`)"),
        )
        .before("failed")
        .after("its failure forgotten: it does not run any more")
        .undo(format!("none needed: `moi init login`, answered no, switches {NEWS_TIMER} on again")),
    );
    true
}

/// Undo [`install`]. Returns what was done.
pub fn remove(host: &dyn Host) -> Result<Option<String>, String> {
    if !installed(host) {
        return Ok(None);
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
            // moi's own link goes; one that became something else since is not moi's any more
            "mask" if !host.read_link(file).is_ok_and(|target| target == Path::new(was)) => continue,
            "mask" => host.remove_file(file).is_ok(),
            // a timer moi switched off is switched on again; one that is gone since stays gone
            "timer" => {
                let on = host.run(&Cmd::new("systemctl").args(["enable", "--now", path])).is_ok_and(|o| o.success());
                if on {
                    crate::talk::changed(
                        host,
                        crate::talk::Change::new(
                            crate::talk::Place::Server,
                            format!("timer {path}"),
                            "moi's screen at login is gone, and the system's news for the login message comes back",
                        )
                        .before("disabled by moi")
                        .after("enabled and started")
                        .undo(crate::undo::command(crate::undo::Action::Unit {
                            unit: path.to_string(),
                            active: Some(false),
                            enabled: Some(false),
                        })),
                    );
                }
                on || !host.run(&Cmd::new("systemctl").args(["cat", path])).is_ok_and(|o| o.success())
            }
            _ if host.symlink_metadata(file).is_ok() => continue,
            // a link into a package that was removed since stays away; one into `/run` (or beside
            // itself) leads to what its service writes while it runs, there or not
            _ if was.starts_with('/') && !was.starts_with("/run/") && !host.exists(Path::new(was)) => continue,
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
        return Err(format!(
            "could not put back {}, so {SCRIPT} stays: it holds the record of what moi turned off. `moi uninstall` tries again",
            left.join(", ")
        ));
    }
    match host.remove_file(Path::new(SCRIPT)) {
        Ok(()) => Ok(Some("removed moi's screen from the login; the system's own text is back".to_string())),
        Err(e) => Err(format!(
            "the system's own text is back, but {SCRIPT} could not be removed: {e}. `sudo rm {SCRIPT}` removes it"
        )),
    }
}
