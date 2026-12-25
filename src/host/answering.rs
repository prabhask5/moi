//! A host that is the machine, with its questions answered in advance: how a plan is applied.
//!
//! Spec: ARCHITECTURE.md § The connector (Plans). Everything goes to `inner` but the questions:
//! each is answered as the plan was ([`super::dry::question_id`]), a secret by what was typed on the
//! approval page. A question the plan did not ask finds nobody there, so whatever needs it is not done.

use std::collections::BTreeMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, SystemTime};

use super::{Cmd, CmdOutput, Conn, FsUsage, Host, Listener, Metadata, Pipes, RawTerminal, Watch};
use crate::talk::{Change, Record, Terminal};

/// What is told of each change as an apply makes it.
pub type Progress = Arc<dyn Fn(&Change) + Send + Sync>;

pub struct AnsweringHost {
    inner: Arc<dyn Host>,
    answers: BTreeMap<String, String>,
    secrets: BTreeMap<String, String>,
    /// The ids of questions asked that had no answer.
    unanswered: Mutex<Vec<String>>,
    record: Record,
    /// Called with each change as it is made: an apply's progress.
    progress: Option<Progress>,
}

impl std::fmt::Debug for AnsweringHost {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("AnsweringHost").field("inner", &self.inner).finish_non_exhaustive()
    }
}

impl AnsweringHost {
    pub fn new(inner: Arc<dyn Host>, answers: BTreeMap<String, String>, secrets: BTreeMap<String, String>) -> Self {
        Self { inner, answers, secrets, unanswered: Mutex::default(), record: Record::default(), progress: None }
    }

    /// Tell `progress` of each change as it is made.
    #[must_use]
    pub fn with_progress(mut self, progress: Progress) -> Self {
        self.progress = Some(progress);
        self
    }

    /// The questions that were asked and had no answer.
    pub fn unanswered(&self) -> Vec<String> {
        self.unanswered.lock().unwrap_or_else(PoisonError::into_inner).clone()
    }

    fn answer(&self, prompt: &str, secret: bool) -> Option<String> {
        let id = super::dry::question_id(prompt);
        let found = if secret { self.secrets.get(&id) } else { self.answers.get(&id) };
        if found.is_none() {
            self.unanswered.lock().unwrap_or_else(PoisonError::into_inner).push(id);
        }
        found.cloned()
    }
}

impl Terminal for AnsweringHost {
    fn ask(&self, prompt: &str, _timeout: Duration) -> io::Result<Option<String>> {
        Ok(self.answer(prompt, false))
    }

    fn at_terminal(&self) -> bool {
        true
    }

    fn ask_secret(&self, prompt: &str, _timeout: Duration) -> io::Result<Option<String>> {
        Ok(self.answer(prompt, true))
    }

    fn changes(&self) -> &Record {
        &self.record
    }

    fn changed(&self, change: Change) {
        if let Some(progress) = &self.progress {
            progress(&change);
        }
        self.record.keep(change);
    }
}

impl Host for AnsweringHost {
    fn session(&self) -> bool {
        true
    }

    fn wall_clock(&self) -> SystemTime {
        self.inner.wall_clock()
    }

    fn read(&self, path: &Path) -> io::Result<Vec<u8>> {
        self.inner.read(path)
    }
    fn open(&self, path: &Path) -> io::Result<Box<dyn io::Read + Send>> {
        self.inner.open(path)
    }
    fn create(&self, path: &Path, mode: u32) -> io::Result<Box<dyn io::Write + Send>> {
        self.inner.create(path, mode)
    }
    fn append(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        self.inner.append(path, data, mode)
    }
    fn lock(&self, path: &Path) -> io::Result<Option<Box<dyn std::any::Any + Send>>> {
        self.inner.lock(path)
    }
    fn metadata(&self, path: &Path) -> io::Result<Metadata> {
        self.inner.metadata(path)
    }
    fn symlink_metadata(&self, path: &Path) -> io::Result<Metadata> {
        self.inner.symlink_metadata(path)
    }
    fn read_link(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.read_link(path)
    }
    fn read_dir(&self, path: &Path) -> io::Result<Vec<String>> {
        self.inner.read_dir(path)
    }
    fn write(&self, path: &Path, data: &[u8], mode: u32) -> io::Result<()> {
        self.inner.write(path, data, mode)
    }
    fn overwrite(&self, path: &Path, data: &[u8]) -> io::Result<()> {
        self.inner.overwrite(path, data)
    }
    fn create_dir_all(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.inner.create_dir_all(path, mode)
    }
    fn remove_file(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_file(path)
    }
    fn remove_dir(&self, path: &Path) -> io::Result<()> {
        self.inner.remove_dir(path)
    }
    fn symlink(&self, target: &Path, path: &Path) -> io::Result<()> {
        self.inner.symlink(target, path)
    }
    fn own(&self, dir: &Path) {
        self.inner.own(dir);
    }
    fn set_mode(&self, path: &Path, mode: u32) -> io::Result<()> {
        self.inner.set_mode(path, mode)
    }
    fn set_owner(&self, path: &Path, uid: u32, gid: u32) -> io::Result<()> {
        self.inner.set_owner(path, uid, gid)
    }
    fn real_path(&self, path: &Path) -> io::Result<PathBuf> {
        self.inner.real_path(path)
    }
    fn run(&self, cmd: &Cmd) -> io::Result<CmdOutput> {
        self.inner.run(cmd)
    }
    fn run_interactive(&self, _cmd: &Cmd) -> io::Result<i32> {
        Err(io::Error::new(io::ErrorKind::Unsupported, "nobody is at a terminal"))
    }
    fn raw_terminal(&self) -> io::Result<RawTerminal> {
        Err(io::ErrorKind::Unsupported.into())
    }
    fn converse(&self, cmd: &Cmd) -> io::Result<Pipes> {
        self.inner.converse(cmd)
    }
    fn connect_unix(&self, path: &Path) -> io::Result<Box<dyn Conn>> {
        self.inner.connect_unix(path)
    }
    fn stdin_line(&self) -> io::Result<Option<String>> {
        Ok(None)
    }
    fn watch(&self, dirs: &[PathBuf]) -> io::Result<Box<dyn Watch>> {
        self.inner.watch(dirs)
    }
    fn listen_unix(&self, path: &Path, mode: u32) -> io::Result<Box<dyn Listener>> {
        self.inner.listen_unix(path, mode)
    }
    fn listen_tcp(&self, address: &str) -> io::Result<Box<dyn Listener>> {
        self.inner.listen_tcp(address)
    }
    fn notify(&self, _state: &str) -> io::Result<bool> {
        Ok(false)
    }
    fn statvfs(&self, path: &Path) -> io::Result<FsUsage> {
        self.inner.statvfs(path)
    }
    fn connect_tcp(&self, host: &str, port: u16, timeout: Duration) -> io::Result<Box<dyn Conn>> {
        self.inner.connect_tcp(host, port, timeout)
    }
    fn udp_ask(&self, address: &str, port: u16, payload: &[u8], wait: Duration) -> io::Result<Vec<(String, Vec<u8>)>> {
        self.inner.udp_ask(address, port, payload, wait)
    }
    fn dhcp_discover(
        &self,
        broadcast: std::net::Ipv4Addr,
        payload: &[u8],
        wait: Duration,
    ) -> io::Result<Vec<(String, Vec<u8>)>> {
        self.inner.dhcp_discover(broadcast, payload, wait)
    }
    fn resolve(&self, name: &str, timeout: Duration) -> io::Result<Vec<std::net::IpAddr>> {
        self.inner.resolve(name, timeout)
    }
    fn sleep(&self, duration: Duration) {
        self.inner.sleep(duration);
    }
    fn monotonic(&self) -> Duration {
        self.inner.monotonic()
    }
    fn random_bytes(&self, count: usize) -> io::Result<Vec<u8>> {
        self.inner.random_bytes(count)
    }
    fn now(&self) -> SystemTime {
        self.inner.now()
    }
    fn env(&self, name: &str) -> Option<String> {
        self.inner.env(name)
    }
    fn journal(&self, fields: &[(String, String)]) -> io::Result<()> {
        self.inner.journal(fields)
    }
}
