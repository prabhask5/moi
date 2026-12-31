//! The processes this command was started from, itself first, as `/proc` has them: whether sshd is one of
//! them (`firewall::over_ssh`), and whether a command that holds moi's change lock is (`mcp::lock`). And of any
//! process, whether the one that started it is gone (`app::terminal`).

use std::path::Path;

use super::Host;

/// How far up is looked: a loop in a broken `/proc` ends here.
const DEPTH: usize = 64;

/// One of them.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Process {
    pub pid: u32,
    /// What the kernel calls it (`sshd-session`).
    pub name: String,
}

impl Process {
    /// A variable of the environment it was started with. Only root reads another user's.
    pub fn env(&self, host: &dyn Host, name: &str) -> Option<String> {
        let all = host.read(Path::new(&format!("/proc/{}/environ", self.pid))).ok()?;
        let start = format!("{name}=");
        all.split(|byte| *byte == 0)
            .find_map(|one| one.strip_prefix(start.as_bytes()))
            .map(|value| String::from_utf8_lossy(value).into_owned())
    }
}

/// What the kernel calls a process, and the one it was started from: the system's first (1) once that is gone.
fn born(host: &dyn Host, pid: u32) -> Option<(String, u32)> {
    let stat = host.read_to_string(Path::new(&format!("/proc/{pid}/stat"))).ok()?;
    // `pid (comm) state ppid …`: comm may hold spaces and parentheses, so it ends at the last `)`
    let (head, rest) = stat.rsplit_once(')')?;
    let name = head.split_once('(').map_or("", |(_, name)| name).to_string();
    Some((name, rest.split_whitespace().nth(1)?.parse().ok()?))
}

/// Whether what started this process is gone: the kernel gave it to the system's first.
pub fn orphaned(host: &dyn Host, pid: u32) -> bool {
    born(host, pid).is_some_and(|(_, parent)| parent == 1)
}

/// This process and those it was started from, up to the first of the system.
pub fn of_this(host: &dyn Host) -> Vec<Process> {
    let mut all = Vec::new();
    let mut next = host.read_link(Path::new("/proc/self")).ok().and_then(|p| p.to_str()?.parse::<u32>().ok());
    while let Some(pid) = next.filter(|_| all.len() < DEPTH) {
        let Some((name, parent)) = born(host, pid) else { break };
        all.push(Process { pid, name });
        next = Some(parent).filter(|parent| *parent > 1);
    }
    all
}
