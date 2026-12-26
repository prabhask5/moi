//! The real machine. With a root prefix other than `/` it only does file access under that prefix (a
//! mounted target during restore, a scratch tree in tests) and refuses to run commands or log, because
//! those would act on the machine moi runs on, not on the tree it was pointed at.

use std::fs;
use std::io::{self, Read, Write};
use std::net::{TcpStream, ToSocketAddrs};
use std::os::unix::net::UnixStream;
use std::os::unix::process::ExitStatusExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use super::{Cmd, CmdOutput, Conn, FsUsage, Host, Metadata, Pipes, RawTerminal};
use super::{label, rooted};

const JOURNAL_SOCKET: &str = "/run/systemd/journal/socket";

#[derive(Debug, Clone)]
pub struct RealHost {
    root: PathBuf,
    /// Directories that are moi's own, where no SELinux label is set after a write.
    own: std::sync::Arc<super::label::Own>,
    /// The changes moi made through this host (`Host::changes`).
    changes: std::sync::Arc<crate::talk::Record>,
}

impl Default for RealHost {
    fn default() -> Self {
        Self::new()
    }
}

impl RealHost {
    /// The machine itself, rooted at `/`.
    pub fn new() -> Self {
        Self { root: PathBuf::from("/"), own: std::sync::Arc::default(), changes: std::sync::Arc::default() }
    }

    /// File access confined to `root`.
    pub fn with_root(root: &Path) -> Self {
        Self { root: root.to_path_buf(), own: std::sync::Arc::default(), changes: std::sync::Arc::default() }
    }

    fn is_system(&self) -> bool {
        self.root == Path::new("/")
    }

    fn real(&self, path: &Path, follow_last: bool) -> io::Result<PathBuf> {
        if self.is_system() {
            if !path.is_absolute() {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("path must be absolute: {}", path.display()),
                ));
            }
            return Ok(path.to_path_buf());
        }
        Ok(rooted::resolve(&[&self.root], path, follow_last)?.real)
    }

    /// Whether what is written at `path` gets an SELinux label set (`host::label`).
    fn labels(&self, path: &Path) -> bool {
        self.is_system() && label::wanted(self, &self.own, path)
    }

    fn label(&self, path: &Path, below: bool) {
        if self.labels(path) {
            label::put(self, path, below);
        }
    }

    fn refuse(&self, what: &str) -> io::Error {
        io::Error::new(
            io::ErrorKind::Unsupported,
            format!("refusing to {what}: this host is confined to {}", self.root.display()),
        )
    }
}

impl Host for RealHost {
    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        fs::read(self.real(path, true)?)
    }

    fn open(&self, path: &Path) -> io::Result<Box<dyn io::Read + Send>> {
        Ok(Box::new(fs::File::open(self.real(path, true)?)?))
    }

    fn create(&self, path: &Path, mode: u32) -> io::Result<Box<dyn io::Write + Send>> {
        use std::os::unix::fs::OpenOptionsExt;
        let file =
            fs::OpenOptions::new().write(true).create(true).truncate(true).mode(mode).open(self.real(path, true)?)?;
        file.set_permissions(std::os::unix::fs::PermissionsExt::from_mode(mode))?;
        // the label is the path's, not the contents': it can be set before the file is filled
        self.label(path, false);
        Ok(Box::new(file))
    }

    fn append(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        use std::io::Write;
        use std::os::unix::fs::OpenOptionsExt;
        fs::OpenOptions::new().append(true).create(true).mode(mode).open(self.real(path, true)?)?.write_all(data)
    }

    fn lock(&self, path: &Path) -> io::Result<Option<Box<dyn std::any::Any + Send>>> {
        use std::os::unix::fs::OpenOptionsExt;
        let file =
            fs::OpenOptions::new().write(true).create(true).truncate(false).mode(0o600).open(self.real(path, true)?)?;
        match rustix::fs::flock(&file, rustix::fs::FlockOperation::NonBlockingLockExclusive) {
            Ok(()) => Ok(Some(Box::new(file))),
            Err(rustix::io::Errno::WOULDBLOCK) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        Ok(rooted::to_metadata(&fs::metadata(self.real(path, true)?)?))
    }

    fn symlink_metadata(&self, path: &Path) -> io::Result<Metadata> {
        Ok(rooted::to_metadata(&fs::symlink_metadata(self.real(path, false)?)?))
    }

    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        fs::read_link(self.real(path, false)?)
    }

    fn read_dir(&self, path: &Path) -> io::Result<Vec<String>> {
        let mut names = rooted::dir_names(&self.real(path, true)?)?;
        names.sort_unstable();
        Ok(names)
    }

    fn write(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        rooted::write_atomic(&self.real(path, true)?, data, mode)?;
        self.label(path, false);
        Ok(())
    }

    fn overwrite(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        rooted::overwrite(&self.real(path, true)?, data)
    }

    fn create_dir_all(&self, path: &Path, mode: u32) -> io::Result<()> {
        // only what this call creates is labelled, never a directory that was there
        let made = if self.labels(path) { label::first_missing(self, path) } else { None };
        rooted::create_dir_all(&self.real(path, true)?, mode)?;
        if let Some(made) = made {
            label::put(self, &made, true);
        }
        Ok(())
    }

    fn own(&self, dir: &Path) {
        self.own.add(dir);
    }

    fn remove_file(&self, path: &Path) -> io::Result<()> {
        fs::remove_file(self.real(path, false)?)
    }

    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        fs::remove_dir(self.real(path, false)?)
    }

    fn symlink(&self, target: &Path, path: &Path) -> io::Result<()> {
        rooted::symlink(target, &self.real(path, false)?)?;
        self.label(path, false);
        Ok(())
    }

    fn set_mode(&self, path: &Path, mode: u32) -> io::Result<()> {
        rooted::set_mode(&self.real(path, true)?, mode)
    }

    fn set_owner(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        std::os::unix::fs::chown(self.real(path, true)?, Some(uid), Some(gid))
    }

    fn real_path(&self, path: &Path) -> io::Result<PathBuf> {
        self.real(path, true)
    }

    fn run(&self, cmd: &Cmd) -> io::Result<CmdOutput> {
        if !self.is_system() {
            return Err(self.refuse(&format!("run `{}`", cmd.line())));
        }
        let mut child = Command::new(&cmd.program)
            .args(&cmd.args)
            .envs(cmd.env.iter().map(|(k, v)| (k, v)))
            .stdin(if cmd.stdin.is_some() { Stdio::piped() } else { Stdio::null() })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| io::Error::new(e.kind(), format!("cannot run `{}`: {e}", cmd.program)))?;

        // Pipes are drained on threads so a chatty child can never block on a full pipe while we wait.
        let stdin = child.stdin.take().zip(cmd.stdin.clone()).map(|(mut pipe, data)| {
            thread::spawn(move || {
                let _ = pipe.write_all(&data);
            })
        });
        let stdout = child.stdout.take().map(drain);
        let stderr = child.stderr.take().map(drain);

        let deadline = cmd.timeout.map(|t| Instant::now() + t);
        let mut timed_out = false;
        let mut pause = Duration::from_millis(1);
        let status = loop {
            if let Some(status) = child.try_wait()? {
                break status;
            }
            if deadline.is_some_and(|d| Instant::now() >= d) {
                timed_out = true;
                let _ = child.kill();
                break child.wait()?;
            }
            thread::sleep(pause);
            pause = (pause * 2).min(Duration::from_millis(20));
        };
        if let Some(t) = stdin {
            let _ = t.join();
        }
        let collect = |t: Option<thread::JoinHandle<Vec<u8>>>| t.and_then(|t| t.join().ok()).unwrap_or_default();
        Ok(CmdOutput {
            status: status.code().or_else(|| status.signal().map(|s| 128 + s)).unwrap_or(-1),
            stdout: collect(stdout),
            stderr: collect(stderr),
            timed_out,
        })
    }

    fn run_interactive(&self, cmd: &Cmd) -> io::Result<i32> {
        // The terminal's live region steps aside while the terminal is someone else's.
        crate::ui::current().pause(|| {
            if !self.is_system() {
                return Err(self.refuse(&format!("run `{}`", cmd.line())));
            }
            let status =
                Command::new(&cmd.program).args(&cmd.args).envs(cmd.env.iter().map(|(k, v)| (k, v))).status()?;
            Ok(status.code().or_else(|| status.signal().map(|s| 128 + s)).unwrap_or(-1))
        })
    }

    fn raw_terminal(&self) -> io::Result<RawTerminal> {
        use rustix::termios::{OptionalActions, tcgetattr, tcgetwinsize, tcsetattr};
        struct Restore(rustix::termios::Termios);
        impl Drop for Restore {
            fn drop(&mut self) {
                let _ = tcsetattr(io::stdin(), OptionalActions::Drain, &self.0);
            }
        }
        let before = tcgetattr(io::stdin())?;
        let mut raw = before.clone();
        raw.make_raw();
        tcsetattr(io::stdin(), OptionalActions::Now, &raw)?;
        Ok(RawTerminal {
            read: Box::new(io::stdin()),
            // past the line buffer of `io::stdout`: what is shown is not lines
            write: Box::new(fs::File::from(rustix::io::dup(io::stdout())?)),
            size: Box::new(|| {
                tcgetwinsize(io::stdin()).map_or((80, 24), |size| (size.ws_col.max(1), size.ws_row.max(1)))
            }),
            restore: Box::new(Restore(before)),
        })
    }

    fn converse(&self, cmd: &Cmd) -> io::Result<Pipes> {
        struct Ended(std::process::Child);
        impl Drop for Ended {
            fn drop(&mut self) {
                let _ = self.0.wait();
            }
        }
        if !self.is_system() {
            return Err(self.refuse(&format!("run `{}`", cmd.line())));
        }
        let mut child = Command::new(&cmd.program)
            .args(&cmd.args)
            .envs(cmd.env.iter().map(|(k, v)| (k, v)))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let (Some(write), Some(read)) = (child.stdin.take(), child.stdout.take()) else {
            return Err(io::Error::other("no pipes"));
        };
        Ok(Pipes { read: Box::new(read), write: Box::new(write), child: Box::new(Ended(child)) })
    }

    fn connect_unix(&self, path: &Path) -> io::Result<Box<dyn Conn>> {
        if !self.is_system() {
            return Err(self.refuse(&format!("connect to {}", path.display())));
        }
        Ok(Box::new(UnixStream::connect(path)?))
    }

    fn stdin_line(&self) -> io::Result<Option<String>> {
        use std::io::BufRead;
        let mut line = String::new();
        if io::stdin().lock().read_line(&mut line)? == 0 {
            return Ok(None);
        }
        Ok(Some(line.trim_end_matches(['\r', '\n']).to_string()))
    }

    fn watch(&self, dirs: &[PathBuf]) -> io::Result<Box<dyn super::Watch>> {
        // like file access, watching works inside a confined root: paths are mapped in and back out
        inotify::watch(self.root.clone(), dirs)
    }

    fn listen_unix(&self, path: &Path, mode: u32) -> io::Result<Box<dyn super::Listener>> {
        if !self.is_system() {
            return Err(self.refuse(&format!("listen on {}", path.display())));
        }
        bind_unix(path, mode)
    }

    fn handed_socket(&self) -> io::Result<Box<dyn super::Listener>> {
        use std::os::fd::AsFd;
        if !self.is_system() {
            return Err(self.refuse("take the service manager's socket"));
        }
        let socket = io::stdin().as_fd().try_clone_to_owned()?;
        if rustix::net::sockopt::socket_acceptconn(&socket).ok() != Some(true) {
            return Err(io::Error::other("systemd starts this with its socket (moi-terminal.socket)"));
        }
        Ok(Box::new(std::os::unix::net::UnixListener::from(socket)))
    }

    fn listen_tcp(&self, address: &str) -> io::Result<Box<dyn super::Listener>> {
        if !self.is_system() {
            return Err(self.refuse(&format!("listen on {address}")));
        }
        bind_tcp(address)
    }

    fn notify(&self, state: &str) -> io::Result<bool> {
        let Some(target) = std::env::var_os("NOTIFY_SOCKET").filter(|t| !t.is_empty()) else { return Ok(false) };
        if !self.is_system() {
            return Err(self.refuse("notify the service manager"));
        }
        let socket = std::os::unix::net::UnixDatagram::unbound()?;
        let name = target.to_string_lossy();
        match name.strip_prefix('@') {
            // an abstract socket (no file): Linux only
            Some(_abstract_name) => {
                #[cfg(target_os = "linux")]
                {
                    use std::os::linux::net::SocketAddrExt;
                    let address = std::os::unix::net::SocketAddr::from_abstract_name(_abstract_name.as_bytes())?;
                    socket.send_to_addr(state.as_bytes(), &address)?;
                }
                #[cfg(not(target_os = "linux"))]
                return Err(io::Error::new(io::ErrorKind::Unsupported, "abstract notify sockets exist on Linux only"));
            }
            None => {
                socket.send_to(state.as_bytes(), Path::new(&target))?;
            }
        }
        Ok(true)
    }

    fn statvfs(&self, path: &Path) -> io::Result<FsUsage> {
        let stat = rustix::fs::statvfs(self.real(path, true)?)?;
        Ok(FsUsage {
            block_size: stat.f_frsize,
            blocks: stat.f_blocks,
            blocks_free: stat.f_bfree,
            blocks_available: stat.f_bavail,
            inodes: stat.f_files,
            inodes_free: stat.f_ffree,
        })
    }

    fn connect_tcp(&self, host: &str, port: u16, timeout: Duration) -> io::Result<Box<dyn Conn>> {
        if !self.is_system() {
            return Err(self.refuse(&format!("connect to {host}:{port}")));
        }
        let mut last = io::Error::new(io::ErrorKind::NotFound, format!("{host} does not resolve"));
        for address in (host, port).to_socket_addrs()? {
            match TcpStream::connect_timeout(&address, timeout) {
                Ok(stream) => return Ok(Box::new(stream)),
                Err(e) => last = e,
            }
        }
        Err(last)
    }

    fn udp_ask(&self, address: &str, port: u16, payload: &[u8], wait: Duration) -> io::Result<Vec<(String, Vec<u8>)>> {
        if !self.is_system() {
            return Err(self.refuse(&format!("send to {address}:{port}")));
        }
        let socket = std::net::UdpSocket::bind(("0.0.0.0", 0))?;
        socket.send_to(payload, (address, port))?;
        answers(&socket, wait)
    }

    fn dhcp_discover(
        &self,
        broadcast: std::net::Ipv4Addr,
        payload: &[u8],
        wait: Duration,
    ) -> io::Result<Vec<(String, Vec<u8>)>> {
        use rustix::net::{AddressFamily, SocketType, ipproto, sockopt};
        if !self.is_system() {
            return Err(self.refuse(&format!("send a DHCP discover to {broadcast}")));
        }
        // port 68 on every address, beside the system's own DHCP client: a server answers a discover
        // there, to the broadcast address while the client has none. Sent to the network's own
        // broadcast address, the discover leaves by that network's card with the card's address as
        // its sender; one from 0.0.0.0 to such an address is dropped by Linux as a martian.
        let fd = rustix::net::socket(AddressFamily::INET, SocketType::DGRAM, Some(ipproto::UDP))?;
        sockopt::set_socket_reuseaddr(&fd, true)?;
        sockopt::set_socket_broadcast(&fd, true)?;
        rustix::net::bind(&fd, &std::net::SocketAddrV4::new(std::net::Ipv4Addr::UNSPECIFIED, 68))?;
        let socket = std::net::UdpSocket::from(fd);
        socket.send_to(payload, (broadcast, 67))?;
        answers(&socket, wait)
    }

    fn resolve(&self, name: &str, timeout: Duration) -> io::Result<Vec<std::net::IpAddr>> {
        if let Ok(ip) = name.parse() {
            return Ok(vec![ip]);
        }
        if !self.is_system() {
            return Err(self.refuse(&format!("resolve {name}")));
        }
        // the system resolver has no timeout of its own: ask on a thread and stop waiting
        let (tx, rx) = std::sync::mpsc::channel();
        let query = name.to_string();
        std::thread::Builder::new().name("moi-resolve".into()).spawn(move || {
            let _ =
                tx.send((query.as_str(), 0).to_socket_addrs().map(|found| found.map(|a| a.ip()).collect::<Vec<_>>()));
        })?;
        match rx.recv_timeout(timeout) {
            Ok(Ok(found)) if found.is_empty() => {
                Err(io::Error::new(io::ErrorKind::NotFound, format!("{name} does not resolve")))
            }
            Ok(found) => found,
            Err(_) => Err(io::Error::new(io::ErrorKind::TimedOut, format!("resolving {name} timed out"))),
        }
    }

    fn sleep(&self, duration: Duration) {
        std::thread::sleep(duration);
    }

    fn monotonic(&self) -> Duration {
        static START: std::sync::OnceLock<std::time::Instant> = std::sync::OnceLock::new();
        START.get_or_init(std::time::Instant::now).elapsed()
    }

    fn random_bytes(&self, count: usize) -> io::Result<Vec<u8>> {
        let mut buf = vec![0u8; count];
        fs::File::open("/dev/urandom")?.read_exact(&mut buf)?;
        Ok(buf)
    }

    fn now(&self) -> SystemTime {
        SystemTime::now()
    }

    fn env(&self, name: &str) -> Option<String> {
        std::env::var(name).ok()
    }

    fn journal(&self, fields: &[(String, String)]) -> io::Result<()> {
        if !self.is_system() {
            return Err(self.refuse("write to the journal"));
        }
        let socket = std::os::unix::net::UnixDatagram::unbound()?;
        socket.send_to(&crate::log::encode_journal(fields), JOURNAL_SOCKET)?;
        Ok(())
    }
}

impl crate::talk::Terminal for RealHost {
    fn ask(&self, prompt: &str, timeout: Duration) -> io::Result<Option<String>> {
        // The terminal's live region steps aside while the terminal is someone else's.
        crate::ui::current().pause(|| {
            use std::io::{BufRead, Write};
            if !self.is_system() {
                return Err(self.refuse("ask at the terminal"));
            }
            let mut stderr = io::stderr();
            write!(stderr, "{prompt}")?;
            stderr.flush()?;
            // reading a line cannot be interrupted: read on a thread and stop waiting
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::Builder::new().name("moi-ask".into()).spawn(move || {
                let mut line = String::new();
                let read = io::stdin().lock().read_line(&mut line);
                let _ = tx.send(read.ok().filter(|n| *n > 0).map(|_| line.trim().to_string()));
            })?;
            Ok(rx.recv_timeout(timeout).ok().flatten())
        })
    }

    fn at_terminal(&self) -> bool {
        use std::io::IsTerminal;
        self.is_system() && io::stdin().is_terminal() && io::stderr().is_terminal()
    }

    fn can_choose(&self) -> bool {
        self.at_terminal() && std::env::var("TERM").is_ok_and(|term| !term.is_empty() && term != "dumb")
    }

    fn choose(&self, body: &str, options: &[String], default: usize, timeout: Duration) -> io::Result<Option<usize>> {
        crate::ui::current().pause(|| {
            if !self.is_system() {
                return Err(self.refuse("ask at the terminal"));
            }
            choose::run(body, options, default, timeout)
        })
    }

    fn ask_secret(&self, prompt: &str, timeout: Duration) -> io::Result<Option<String>> {
        // The terminal's live region steps aside while the terminal is someone else's.
        crate::ui::current().pause(|| {
            use rustix::termios::{LocalModes, OptionalActions, tcgetattr, tcsetattr};
            use std::io::{BufRead, Write};
            if !self.is_system() {
                return Err(self.refuse("ask at the terminal"));
            }
            // not a terminal (a pipe, /dev/null): nobody to ask
            let Ok(saved) = tcgetattr(io::stdin()) else {
                return Err(io::Error::new(io::ErrorKind::NotConnected, "standard input is not a terminal"));
            };
            let mut quiet = saved.clone();
            quiet.local_modes.remove(LocalModes::ECHO);
            quiet.local_modes.insert(LocalModes::ECHONL);
            let mut stderr = io::stderr();
            write!(stderr, "{prompt}")?;
            stderr.flush()?;
            tcsetattr(io::stdin(), OptionalActions::Flush, &quiet)?;
            let (tx, rx) = std::sync::mpsc::channel();
            let spawned = std::thread::Builder::new().name("moi-ask".into()).spawn(move || {
                let mut line = String::new();
                let read = io::stdin().lock().read_line(&mut line);
                let _ = tx.send(read.ok().filter(|n| *n > 0).map(|_| line.trim_end_matches(['\r', '\n']).to_string()));
            });
            let answer = spawned.map(|_| rx.recv_timeout(timeout).ok().flatten());
            // whatever happened, the terminal echoes again
            let restored = tcsetattr(io::stdin(), OptionalActions::Now, &saved);
            if answer.as_ref().is_ok_and(Option::is_none) {
                let _ = writeln!(stderr);
            }
            let answer = answer?;
            restored?;
            Ok(answer)
        })
    }

    fn changes(&self) -> &crate::talk::Record {
        &self.changes
    }

    fn changed(&self, change: crate::talk::Change) {
        if !super::changes_nothing(&change) {
            self.changes.add(change);
        }
    }
}

/// Bind a unix stream socket, replacing a stale socket file.
pub(crate) fn bind_unix(real: &Path, mode: u32) -> io::Result<Box<dyn super::Listener>> {
    match fs::symlink_metadata(real) {
        Ok(existing) if std::os::unix::fs::FileTypeExt::is_socket(&existing.file_type()) => fs::remove_file(real)?,
        Ok(_) => {
            return Err(io::Error::new(
                io::ErrorKind::AlreadyExists,
                format!("{} exists and is not a socket", real.display()),
            ));
        }
        Err(_) => {}
    }
    let listener = std::os::unix::net::UnixListener::bind(real)?;
    fs::set_permissions(real, std::os::unix::fs::PermissionsExt::from_mode(mode))?;
    Ok(Box::new(listener))
}

/// A TCP listener on `address`; only loopback addresses are taken (what faces the internet is the
/// tunnel in front of it).
pub(crate) fn bind_tcp(address: &str) -> io::Result<Box<dyn super::Listener>> {
    let parsed: std::net::SocketAddr = address.parse().map_err(|e| {
        io::Error::new(io::ErrorKind::InvalidInput, format!("{address} is not an address and port: {e}"))
    })?;
    if !parsed.ip().is_loopback() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{address} is not on this machine alone: moi listens only on 127.0.0.1 or ::1"),
        ));
    }
    Ok(Box::new(std::net::TcpListener::bind(parsed)?))
}

impl super::Listener for std::net::TcpListener {
    fn accept(&self) -> io::Result<Box<dyn Conn>> {
        let (stream, _) = std::net::TcpListener::accept(self)?;
        stream.set_nodelay(true)?;
        Ok(Box::new(stream))
    }
}

impl super::Listener for std::os::unix::net::UnixListener {
    fn accept(&self) -> io::Result<Box<dyn Conn>> {
        let (stream, _) = std::os::unix::net::UnixListener::accept(self)?;
        Ok(Box::new(stream))
    }
}

impl Conn for TcpStream {
    fn split(&self) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(self.try_clone()?))
    }

    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(timeout)?;
        self.set_write_timeout(timeout)
    }

    fn close_write(&mut self) -> io::Result<()> {
        self.shutdown(std::net::Shutdown::Write)
    }
}

impl Conn for UnixStream {
    fn split(&self) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(self.try_clone()?))
    }

    fn set_timeout(&mut self, timeout: Option<Duration>) -> io::Result<()> {
        self.set_read_timeout(timeout)?;
        self.set_write_timeout(timeout)
    }

    fn close_write(&mut self) -> io::Result<()> {
        self.shutdown(std::net::Shutdown::Write)
    }
}

fn drain(mut pipe: impl Read + Send + 'static) -> thread::JoinHandle<Vec<u8>> {
    thread::spawn(move || {
        let mut buf = Vec::new();
        let _ = pipe.read_to_end(&mut buf);
        buf
    })
}

#[cfg(target_os = "linux")]
mod inotify {
    use std::collections::{BTreeMap, VecDeque};
    use std::io;
    use std::mem::MaybeUninit;
    use std::os::fd::OwnedFd;
    use std::path::{Path, PathBuf};

    use rustix::fs::inotify::{self, CreateFlags, Reader, WatchFlags};

    #[derive(Debug)]
    struct Inotify {
        fd: OwnedFd,
        /// The host's root on this machine (`/` for the machine itself).
        root: PathBuf,
        /// Watch descriptor → the directory it watches, as the host names it.
        dirs: BTreeMap<i32, PathBuf>,
        /// Changes already read from the kernel and not handed out yet.
        queue: VecDeque<PathBuf>,
    }

    fn changes() -> WatchFlags {
        WatchFlags::CREATE
            | WatchFlags::DELETE
            | WatchFlags::CLOSE_WRITE
            | WatchFlags::MOVED_FROM
            | WatchFlags::MOVED_TO
            | WatchFlags::ATTRIB
            | WatchFlags::DELETE_SELF
    }

    impl crate::host::Watch for Inotify {
        fn add(&mut self, dir: &Path) -> io::Result<()> {
            let real = self.root.join(dir.strip_prefix("/").unwrap_or(dir));
            let wd = inotify::add_watch(&self.fd, &real, changes() | WatchFlags::ONLYDIR)?;
            self.dirs.insert(wd, dir.to_path_buf());
            Ok(())
        }

        fn next(&mut self) -> io::Result<PathBuf> {
            loop {
                if let Some(path) = self.queue.pop_front() {
                    return Ok(path);
                }
                // One read hands over every event the kernel has ready, as many as fit: all of them
                // must be taken out of the buffer before it is dropped.
                let mut buffer = [MaybeUninit::<u8>::uninit(); 4096];
                let mut reader = Reader::new(&self.fd, &mut buffer);
                let mut read: Vec<(i32, Option<String>)> = Vec::new();
                loop {
                    let event = reader.next()?;
                    read.push((event.wd(), event.file_name().map(|name| name.to_string_lossy().into_owned())));
                    if reader.is_buffer_empty() {
                        break;
                    }
                }
                for (wd, name) in read {
                    if let Some(dir) = self.dirs.get(&wd) {
                        self.queue.push_back(name.map_or_else(|| dir.clone(), |name| dir.join(name)));
                    }
                }
            }
        }
    }

    pub(super) fn watch(root: PathBuf, dirs: &[PathBuf]) -> io::Result<Box<dyn crate::host::Watch>> {
        let mut watch =
            Inotify { fd: inotify::init(CreateFlags::CLOEXEC)?, root, dirs: BTreeMap::new(), queue: VecDeque::new() };
        for dir in dirs {
            // a directory that is not there (or not a directory) is simply not watched
            let _ = crate::host::Watch::add(&mut watch, dir);
        }
        Ok(Box::new(watch))
    }
}

#[cfg(not(target_os = "linux"))]
mod inotify {
    use std::io;
    use std::path::PathBuf;

    pub(super) fn watch(_root: PathBuf, _dirs: &[PathBuf]) -> io::Result<Box<dyn crate::host::Watch>> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "watching files needs inotify (Linux)"))
    }
}

/// What comes back to `socket` within `wait`: each datagram with the address it came from.
fn answers(socket: &std::net::UdpSocket, wait: Duration) -> io::Result<Vec<(String, Vec<u8>)>> {
    let until = Instant::now() + wait;
    let mut answers = Vec::new();
    let mut buffer = vec![0_u8; 8192];
    loop {
        let left = until.saturating_duration_since(Instant::now());
        if left.is_zero() {
            return Ok(answers);
        }
        socket.set_read_timeout(Some(left))?;
        match socket.recv_from(&mut buffer) {
            Ok((n, from)) => answers.push((from.ip().to_string(), buffer[..n].to_vec())),
            Err(e) if matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut) => {
                return Ok(answers);
            }
            Err(e) => return Err(e),
        }
    }
}

/// The list that is chosen from with the arrow keys (`Host::choose`): drawn on stderr, the terminal in
/// raw mode only while it is shown, and put back however it ends.
mod choose {
    use std::io::{self, Read, Write};
    use std::time::{Duration, Instant};

    use rustix::termios::{OptionalActions, tcgetattr, tcgetwinsize, tcsetattr};

    fn columns() -> usize {
        tcgetwinsize(io::stderr()).ok().map(|s| usize::from(s.ws_col)).filter(|w| *w > 0).unwrap_or(80)
    }

    fn color() -> bool {
        std::env::var_os("NO_COLOR").is_none_or(|v| v.is_empty())
    }

    /// One line of the list, cut to the terminal's width at this redraw.
    fn line(option: &str, selected: bool, width: usize) -> String {
        let room = width.saturating_sub(3).max(1);
        let text: String = option.chars().take(room).collect();
        match (selected, color()) {
            (true, true) => format!("\x1b[1m\x1b[36m❯ {text}\x1b[0m"),
            (true, false) => format!("> {text}"),
            (false, _) => format!("  {text}"),
        }
    }

    fn draw(err: &mut io::Stderr, options: &[String], selected: usize, first: bool) -> io::Result<()> {
        if !first && options.len() > 1 {
            // back to the first line of the list
            write!(err, "\x1b[{}A", options.len() - 1)?;
        }
        let width = columns();
        for (n, option) in options.iter().enumerate() {
            write!(err, "\r\x1b[2K{}", line(option, n == selected, width))?;
            if n + 1 < options.len() {
                write!(err, "\r\n")?;
            }
        }
        err.flush()
    }

    /// One byte from stdin, or `None` when the time is up (the reading thread then ends with the next
    /// key, which is lost: as with a line that is asked for and not answered in time).
    fn byte(deadline: Instant) -> Option<u8> {
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::Builder::new()
            .name("moi-choose".into())
            .spawn(move || {
                let mut b = [0u8; 1];
                let _ = tx.send(io::stdin().lock().read(&mut b).ok().filter(|n| *n == 1).map(|_| b[0]));
            })
            .ok()?;
        rx.recv_timeout(deadline.saturating_duration_since(Instant::now())).ok().flatten()
    }

    pub(super) fn run(body: &str, options: &[String], default: usize, timeout: Duration) -> io::Result<Option<usize>> {
        let saved = tcgetattr(io::stdin())?;
        let mut raw = saved.clone();
        raw.make_raw();
        let mut err = io::stderr();
        // the question as written, then the list (raw mode writes \r\n itself)
        write!(err, "{}\r\n", body.trim_end().replace('\n', "\r\n"))?;
        tcsetattr(io::stdin(), OptionalActions::Flush, &raw)?;
        let deadline = Instant::now() + timeout;
        let mut selected = default.min(options.len().saturating_sub(1));
        let mut answer = None;
        let mut interrupted = false;
        let drawn = draw(&mut err, options, selected, true);
        if drawn.is_ok() {
            while let Some(key) = byte(deadline) {
                match key {
                    b'\r' | b'\n' => {
                        answer = Some(selected);
                        break;
                    }
                    3 => {
                        interrupted = true;
                        break;
                    }
                    4 => break,
                    0x1b => {
                        // an arrow: ESC [ A (up) or ESC [ B (down)
                        if byte(deadline) == Some(b'[') {
                            match byte(deadline) {
                                Some(b'A') => selected = selected.checked_sub(1).unwrap_or(options.len() - 1),
                                Some(b'B') => selected = (selected + 1) % options.len(),
                                _ => {}
                            }
                        }
                    }
                    b'k' => selected = selected.checked_sub(1).unwrap_or(options.len() - 1),
                    b'j' => selected = (selected + 1) % options.len(),
                    b'1'..=b'9' if usize::from(key - b'0') <= options.len() => {
                        answer = Some(usize::from(key - b'1'));
                        break;
                    }
                    other => {
                        let typed = char::from(other).to_ascii_lowercase();
                        let starts: Vec<usize> = options
                            .iter()
                            .enumerate()
                            .filter(|(_, o)| o.chars().next().is_some_and(|c| c.to_ascii_lowercase() == typed))
                            .map(|(n, _)| n)
                            .collect();
                        if let [one] = starts.as_slice() {
                            answer = Some(*one);
                            break;
                        }
                    }
                }
                if draw(&mut err, options, selected, false).is_err() {
                    break;
                }
            }
        }
        // the list gives way to the answer, on one line; the terminal is as it was
        if options.len() > 1 {
            let _ = write!(err, "\x1b[{}A", options.len() - 1);
        }
        let _ = write!(err, "\r\x1b[J");
        if let Some(index) = answer {
            let _ = write!(err, "  → {}\r\n", options[index]);
        } else {
            let _ = write!(err, "\r\n");
        }
        let _ = err.flush();
        tcsetattr(io::stdin(), OptionalActions::Now, &saved)?;
        if interrupted {
            // Ctrl-C in raw mode is a key: end as an interrupt would, with the terminal put back
            std::process::exit(130);
        }
        drawn?;
        Ok(answer)
    }
}
