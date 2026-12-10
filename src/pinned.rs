//! A pinned program (ARCHITECTURE.md § Cloudflare (The program)): somebody else's release binary
//! that moi runs as a service, in one version that is written into moi's source together with its
//! checksum. It lives in moi's own directory, one directory per version, so a new version is
//! installed beside the old one and the old one is still there to go back to. The program's own
//! updates are off: a new version comes with a new moi. A release that comes as an archive
//! (Beszel's agent) is checked as the archive it is, and only the program is taken out of it.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::host::{Cmd, Host};
use crate::net::Client;

/// Where pinned programs live: readable by a service's own user, which the state directory is not.
pub const DIR: &str = "/usr/local/lib/moi";

#[derive(Debug, Clone, Copy)]
pub struct Pinned {
    pub name: &'static str,
    pub version: &'static str,
    /// Where the release file is: `{version}` and `{cpu}` are filled in.
    pub url: &'static str,
    /// For each CPU, as `uname -m` names it: what the release calls it, and the file's SHA-256.
    pub builds: &'static [(&'static str, &'static str, &'static str)],
    /// `Some`: the release file is a gzipped tar archive, and the program is the member of this
    /// name. The checksum is the archive's, and nothing else of the archive is kept.
    pub member: Option<&'static str>,
}

/// Writes through, and hashes what passes.
struct Hashing<W: Write>(W, Sha256);

impl<W: Write> Write for Hashing<W> {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        let n = self.0.write(data)?;
        self.1.update(&data[..n]);
        Ok(n)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.0.flush()
    }
}

/// Write the member `name` of a gzipped tar archive into `out`.
fn unpack(archive: &[u8], name: &str, out: &mut dyn Write) -> Result<(), String> {
    let mut tar = tar::Archive::new(flate2::read::GzDecoder::new(archive));
    for entry in tar.entries().map_err(|e| e.to_string())? {
        let mut entry = entry.map_err(|e| e.to_string())?;
        let is_it = entry
            .path()
            .is_ok_and(|path| path.as_ref() == Path::new(name) || path.as_ref() == Path::new(".").join(name));
        if is_it && entry.header().entry_type().is_file() {
            return std::io::copy(&mut entry, out).map(|_| ()).map_err(|e| e.to_string());
        }
    }
    Err("the archive has no such file".to_string())
}

impl Pinned {
    /// The directory of this version.
    pub fn dir(&self) -> PathBuf {
        Path::new(DIR).join(format!("{}-{}", self.name, self.version))
    }

    pub fn path(&self) -> PathBuf {
        self.dir().join(self.name)
    }

    /// Whether this version is in place: the file is there and may be run. One that is still being
    /// written, or failed its checksum, may not.
    pub fn installed(&self, host: &dyn Host) -> bool {
        host.metadata(&self.path()).is_ok_and(|md| md.mode & 0o111 != 0)
    }

    /// The other versions that are in moi's directory, the newest name last.
    pub fn others(&self, host: &dyn Host) -> Vec<PathBuf> {
        let prefix = format!("{}-", self.name);
        let mut found: Vec<PathBuf> = host
            .read_dir(Path::new(DIR))
            .unwrap_or_default()
            .into_iter()
            .filter(|n| n.starts_with(&prefix) && *n != format!("{prefix}{}", self.version))
            .map(|n| Path::new(DIR).join(n))
            .collect();
        found.sort();
        found
    }

    /// A version's directory and the program in it, gone.
    pub fn remove(&self, host: &dyn Host, dir: &Path) {
        let _ = host.remove_file(&dir.join(self.name));
        let _ = host.remove_dir(dir);
    }

    /// Download this version for the machine's CPU and put it in place, unless it is there. The file
    /// may be run only once its checksum is the one written here; any other file is taken away again.
    pub fn install(&self, host: &Arc<dyn Host>) -> Result<(), String> {
        if self.installed(host.as_ref()) {
            return Ok(());
        }
        let cpu = host
            .run(&Cmd::new("uname").arg("-m"))
            .ok()
            .filter(|o| o.status == 0)
            .map(|o| o.stdout_str().trim().to_string())
            .unwrap_or_default();
        let Some((_, build, sum)) = self.builds.iter().find(|(machine, ..)| *machine == cpu) else {
            return Err(format!(
                "moi has no {} for this CPU ({}): it knows {}",
                self.name,
                if cpu.is_empty() { "`uname -m` did not say" } else { cpu.as_str() },
                self.builds.iter().map(|b| b.0).collect::<Vec<_>>().join(", ")
            ));
        };
        let url = self.url.replace("{version}", self.version).replace("{cpu}", build);
        let path = self.path();
        let fail = |why: String| {
            let _ = host.remove_file(&path);
            format!("{} {} was not installed: {why}", self.name, self.version)
        };
        host.create_dir_all(&self.dir(), 0o755)
            .map_err(|e| fail(format!("cannot create {}: {e}", self.dir().display())))?;
        let wrong = |have: &str| {
            format!(
                "the file at {url} is not the one moi knows (sha256 {have}, expected {sum}); nothing of it was kept"
            )
        };
        let client = Client::new(Arc::clone(host)).with_timeout(Duration::from_secs(60));
        let fetch = |sink: &mut dyn Write| -> Result<(), String> {
            let status = client
                .download(&url, sink)
                .and_then(|status| sink.flush().map(|()| status))
                .map_err(|e| format!("{url} cannot be downloaded: {e}"))?;
            if (200..300).contains(&status) { Ok(()) } else { Err(format!("{url} answered HTTP {status}")) }
        };
        let hex = |hash: Sha256| -> String { hash.finalize().iter().map(|b| format!("{b:02x}")).collect() };
        let create = || host.create(&path, 0o600).map_err(|e| fail(format!("cannot write {}: {e}", path.display())));
        match self.member {
            None => {
                let mut sink = Hashing(create()?, Sha256::new());
                fetch(&mut sink).map_err(&fail)?;
                let have = hex(sink.1);
                if have != *sum {
                    return Err(fail(wrong(&have)));
                }
            }
            // an archive is a few megabytes: it is held in memory until its checksum is known, and
            // nothing of one that fails it reaches the disk
            Some(member) => {
                let mut sink = Hashing(Vec::new(), Sha256::new());
                fetch(&mut sink).map_err(&fail)?;
                let Hashing(archive, hash) = sink;
                let have = hex(hash);
                if have != *sum {
                    return Err(fail(wrong(&have)));
                }
                let mut file = create()?;
                unpack(&archive, member, &mut file)
                    .and_then(|()| file.flush().map_err(|e| e.to_string()))
                    .map_err(|why| fail(format!("{member} could not be taken out of the archive at {url}: {why}")))?;
            }
        }
        host.set_mode(&path, 0o755).map_err(|e| fail(format!("cannot make {} runnable: {e}", path.display())))?;
        // a program, not a library, whatever SELinux makes of the directory it is in
        crate::selinux::program(host.as_ref(), &path);
        Ok(())
    }
}
