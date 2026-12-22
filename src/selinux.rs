//! SELinux, where it is on (Fedora, Rocky Linux): what state it is in, the labels of what a rebuild
//! brought back, the label a container's volume needs, and the recent denials that concern moi
//! (ARCHITECTURE.md § Firewalls and SELinux, SELinux).
//!
//! moi never turns SELinux off and never tells anyone to. The label of a single file moi writes is
//! set where files are written (`host::label`); what is here works on whole directories, and only on
//! directories moi made.

use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::Serialize;

use crate::host::{Cmd, Host};

/// The type a container may read and write, shared between containers (what `:z` on a volume sets).
pub const CONTAINER_FILE: &str = "container_file_t";

/// How SELinux stands on this machine.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum Mode {
    Enforcing,
    Permissive,
}

/// `None` where the kernel has no SELinux, or it is disabled.
pub fn mode(host: &dyn Host) -> Option<Mode> {
    let text = host.read_to_string(Path::new(crate::host::label::ENFORCE)).ok()?;
    Some(if text.trim() == "1" { Mode::Enforcing } else { Mode::Permissive })
}

/// Give a tree that a rebuild just brought back the labels the policy has for its paths. restic
/// keeps a file's label and puts it back, which is right between two machines with the same policy;
/// from a system without SELinux there is none to put back, and the files have the label of whatever
/// created them. Types the policy calls customizable (a container's volume) are left as they are.
/// Returns what `restorecon` said when it failed.
pub fn relabel(host: &dyn Host, tree: &Path) -> Result<(), String> {
    let cmd = Cmd::new("restorecon").args(["-R", &tree.to_string_lossy()]).timeout(Duration::from_secs(1800));
    match host.run(&cmd) {
        Ok(out) if out.success() => Ok(()),
        Ok(out) => Err(out.stderr_str().trim().lines().last().unwrap_or("it failed").to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// [`relabel`], saying whether a label was wrong: `restorecon -v` names each file it relabels, and
/// names none where every label was the policy's already.
pub fn relabel_said(host: &dyn Host, tree: &Path) -> Result<bool, String> {
    let cmd = Cmd::new("restorecon").args(["-R", "-v", &tree.to_string_lossy()]).timeout(Duration::from_secs(1800));
    match host.run(&cmd) {
        Ok(out) if out.success() => Ok(out.stdout_str().lines().any(|line| line.starts_with("Relabeled "))),
        Ok(out) => Err(out.stderr_str().trim().lines().last().unwrap_or("it failed").to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// Directories that are never a volume to label, whoever asks: the system's own, and every home.
fn never(host: &dyn Host, dir: &Path) -> bool {
    const SYSTEM: [&str; 20] = [
        "/", "/bin", "/boot", "/dev", "/etc", "/home", "/lib", "/lib64", "/media", "/mnt", "/opt", "/proc", "/root",
        "/run", "/sbin", "/srv", "/sys", "/tmp", "/usr", "/var",
    ];
    // a system directory itself, and everything of people's: `/home`, root's home
    if SYSTEM.iter().any(|system| dir == Path::new(system)) || dir.starts_with("/home") || dir.starts_with("/root") {
        return true;
    }
    // a home directory somewhere else
    let passwd = host.read_to_string(Path::new("/etc/passwd")).unwrap_or_default();
    if passwd.lines().filter_map(|line| line.split(':').nth(5)).any(|home| dir == Path::new(home)) {
        return true;
    }
    // a file system of its own (a media disk): the device differs from the directory above
    let device = |path: &Path| host.metadata(path).ok().map(|m| m.dev);
    dir.parent().is_some_and(|parent| device(dir) != device(parent))
}

/// Label a directory for containers (`container_file_t`, shared), with everything in it: what a
/// container moi installs needs of its volume where Docker runs with SELinux. **Only a directory moi
/// made**: `made` lists the directories the caller created (or a rebuild brought back), and `dir`
/// must be one of them or lie inside one. Never a system directory, a home directory or a file system
/// of its own, whatever `made` says: relabelling a home locks its owner out, and a media disk takes
/// hours. Where SELinux is off this does nothing. `Ok(true)` when a label was set.
pub fn label_volume(host: &dyn Host, dir: &Path, made: &[PathBuf]) -> Result<bool, String> {
    if mode(host).is_none() {
        return Ok(false);
    }
    if !made.iter().any(|made| dir.starts_with(made)) {
        return Err(format!("{} is not a directory moi made: its labels are its owner's", dir.display()));
    }
    if !host.exists(dir) {
        return Err(format!("{} is not there", dir.display()));
    }
    if never(host, dir) {
        return Err(format!(
            "{} is a system directory, a home or a disk of its own: moi does not relabel it",
            dir.display()
        ));
    }
    let cmd = Cmd::new("chcon").args(["-R", "-t", CONTAINER_FILE, &dir.to_string_lossy()]);
    match host.run(&cmd.timeout(Duration::from_secs(1800))) {
        Ok(out) if out.success() => Ok(true),
        Ok(out) => Err(out.stderr_str().trim().lines().last().unwrap_or("chcon failed").to_string()),
        Err(e) => Err(e.to_string()),
    }
}

/// The label programs have (`bin_t`).
const PROGRAM: &str = "bin_t";

/// Give a program moi installed in its own directory the label programs have. The policy's label
/// for a file below `/usr/local/lib` is a library's, and systemd starts a library's file without
/// leaving its own domain, where it may not, for one, connect to a port: cloudflared never reached
/// Cloudflare. With `semanage` the rule is written into the policy's local file contexts, so a
/// relabel of the disk keeps it; without it the label is set on the file alone. Where SELinux is
/// off this does nothing.
pub fn program(host: &dyn Host, path: &Path) {
    if mode(host).is_none() {
        return;
    }
    let file = path.to_string_lossy();
    let run = |program: &str, args: &[&str]| {
        host.run(&Cmd::new(program).args(args.iter().copied()).timeout(Duration::from_secs(120)))
            .is_ok_and(|out| out.success())
    };
    if !run("semanage", &["fcontext", "-a", "-t", PROGRAM, &file]) {
        // already there from an earlier install, or no semanage on this machine
        run("semanage", &["fcontext", "-m", "-t", PROGRAM, &file]);
    }
    run("chcon", &["-t", PROGRAM, &file]);
}

/// Whether the Docker engine here confines containers with SELinux (`docker info`, SecurityOptions).
pub fn docker_confines(security_options: &[String]) -> bool {
    security_options.iter().any(|option| option.contains("name=selinux"))
}

/// Something SELinux refused.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Denial {
    /// Unix time.
    pub at: i64,
    /// What was refused: `read`, `execute`, …
    pub what: String,
    /// The program.
    pub by: String,
    /// The file or thing it was refused on.
    pub on: String,
    /// The label of the program, and of the thing.
    pub source: String,
    pub target: String,
    /// Whether it was only logged (permissive).
    pub permissive: bool,
}

impl Denial {
    /// Whether the thing's label can explain it. Not `connectto`: that is about the domain of the
    /// program listening on a socket, which no `restorecon` of a file changes.
    pub fn of_a_label(&self) -> bool {
        self.what != "connectto"
    }
}

impl Denial {
    pub fn line(&self) -> String {
        format!(
            "{} {} for {} on {} ({} → {}){}",
            crate::host::format_rfc3339(
                std::time::UNIX_EPOCH + Duration::from_secs(u64::try_from(self.at).unwrap_or(0))
            ),
            self.what,
            self.by,
            self.on,
            self.source,
            self.target,
            if self.permissive { ", logged only" } else { "" }
        )
    }
}

/// The words that make a denial moi's concern: its own program and directories, the connector it
/// runs, devbox's gateway.
const CONCERNS: [&str; 3] = ["moi", "cloudflared", "devbox"];

/// One `avc:  denied` line of the audit log or the kernel log, if it concerns moi.
fn denial(line: &str, fallback: i64) -> Option<Denial> {
    let (_, rest) = line.split_once("avc:  denied  { ")?;
    let (what, rest) = rest.split_once(" }")?;
    let field = |key: &str| {
        let at = rest.find(&format!(" {key}="))? + key.len() + 2;
        let value = &rest[at..];
        Some(match value.strip_prefix('"') {
            Some(quoted) => quoted.split('"').next().unwrap_or_default().to_string(),
            None => value.split_whitespace().next().unwrap_or_default().to_string(),
        })
    };
    let by = field("comm").unwrap_or_default();
    let on = field("path").or_else(|| field("name")).unwrap_or_else(|| field("tclass").unwrap_or_default());
    let exe = field("exe").unwrap_or_default();
    let concerns = |text: &str| text.split(|c: char| !c.is_ascii_alphanumeric()).any(|part| CONCERNS.contains(&part));
    if !(concerns(&by) || concerns(&on) || concerns(&exe)) {
        return None;
    }
    // `audit(1765300000.123:456)`
    let at = line
        .split_once("audit(")
        .and_then(|(_, stamp)| stamp.split(['.', ':']).next()?.parse().ok())
        .unwrap_or(fallback);
    // only the type says what a label allows; the rest of it is the same on every line
    let kind =
        |context: Option<String>| context.and_then(|c| c.split(':').nth(2).map(str::to_string)).unwrap_or_default();
    Some(Denial {
        at,
        what: what.trim().to_string(),
        by,
        on,
        source: kind(field("scontext")),
        target: kind(field("tcontext")),
        permissive: field("permissive").as_deref() == Some("1"),
    })
}

/// How far back `moi doctor` looks.
pub const RECENT: Duration = Duration::from_secs(24 * 3600);
/// How much of the audit log is read: its end.
const LOG_TAIL: u64 = 4 * 1024 * 1024;

/// The denials of the last day that concern moi, oldest first, each kind once (the latest). From the
/// audit log where auditd writes one, else from the kernel's log. Empty where SELinux is off.
pub fn denials(host: &dyn Host) -> Vec<Denial> {
    if mode(host).is_none() {
        return Vec::new();
    }
    let now = crate::host::unix_seconds(host.now());
    let log = Path::new("/var/log/audit/audit.log");
    let text = match host.metadata(log) {
        Ok(meta) => {
            use std::io::Read;
            let mut text = Vec::new();
            if let Ok(mut file) = host.open(log) {
                // the end of the log is the recent part
                let skip = meta.size.saturating_sub(LOG_TAIL);
                let _ = std::io::copy(&mut file.by_ref().take(skip), &mut std::io::sink());
                let _ = file.read_to_end(&mut text);
            }
            String::from_utf8_lossy(&text).into_owned()
        }
        Err(_) => {
            let cmd =
                Cmd::new("journalctl").args(["-k", "--since", "-24h", "-o", "short-unix", "--no-pager", "-g", "avc:"]);
            host.run(&cmd.timeout(Duration::from_secs(20))).map(|out| out.stdout_str().into_owned()).unwrap_or_default()
        }
    };
    let since = now - i64::try_from(RECENT.as_secs()).unwrap_or(0);
    let mut found: Vec<Denial> = Vec::new();
    for line in text.lines() {
        // the kernel log's lines start with their time
        let stamp = line.split(['.', ' ']).next().and_then(|s| s.parse().ok()).unwrap_or(now);
        let Some(denial) = denial(line, stamp).filter(|d| d.at >= since) else { continue };
        found.retain(|known| (&known.what, &known.by, &known.on) != (&denial.what, &denial.by, &denial.on));
        found.push(denial);
    }
    found
}

/// What `moi doctor` says about SELinux: its state, and the recent denials. Empty where it is off.
pub fn report(host: &dyn Host) -> String {
    let Some(mode) = mode(host) else { return String::new() };
    let state = match mode {
        Mode::Enforcing => "enforcing",
        Mode::Permissive => "permissive (denials are logged, not enforced)",
    };
    let mut text =
        format!("\nSELinux: {state}. What moi writes outside its own directories gets the label of its place.\n");
    let denials = denials(host);
    if denials.is_empty() {
        text.push_str("No denial in the last 24 hours concerns moi.\n");
        return text;
    }
    text.push_str(&format!("Denied in the last 24 hours, concerning moi ({}):\n", denials.len()));
    for denial in denials.iter().rev().take(10).rev() {
        text.push_str(&format!("  {}\n", denial.line()));
    }
    if denials.iter().any(|denial| !denial.of_a_label()) {
        text.push_str("A program in a container may not connect to a program of this server's: that is the policy itself, which no label changes. Beszel's agent dials its hub instead once `moi init beszel` has run with this release.\n");
    }
    let paths: Vec<&str> = denials
        .iter()
        .filter(|denial| denial.of_a_label())
        .map(|denial| denial.on.as_str())
        .filter(|on| on.starts_with('/') && host.exists(Path::new(on)))
        .collect();
    if paths.is_empty() {
        text.push_str("None names a file of this server, so there is no label to put right; SELinux stays on.\n");
    } else {
        text.push_str(&format!(
            "On this server, moi doctor --fix gives {} the label the policy has for it (restorecon); SELinux stays on.\n",
            paths.join(", ")
        ));
    }
    text
}
