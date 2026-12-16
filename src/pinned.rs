//! A pinned program (ARCHITECTURE.md § Cloudflare (The program)): somebody else's release binary
//! that moi runs as a service, in one version that is written into moi's source together with its
//! checksum. It lives in moi's own directory, one directory per version, so a new version is
//! installed beside the old one and the old one is still there to go back to. The program's own
//! updates are off: a new version comes with a new moi.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::host::{Cmd, Host};
use crate::net::Client;

/// Where pinned programs live: readable by a service's own user, which the state directory is not.
pub const DIR: &str = "/usr/local/lib/moi";
/// How often a download is tried while the trouble looks passing (an error on the way, a 5xx).
const DOWNLOAD_TRIES: u64 = 4;

#[derive(Debug, Clone, Copy)]
pub struct Pinned {
    pub name: &'static str,
    pub version: &'static str,
    /// Where the release file is: `{version}` and `{cpu}` are filled in.
    pub url: &'static str,
    /// For each CPU, as `uname -m` names it: what the release calls it, and the file's SHA-256.
    pub builds: &'static [(&'static str, &'static str, &'static str)],
    /// The release file is a `.tar.gz` and the program is this member of it; `None`: the file is the
    /// program. The checksum is the release file's either way.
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

impl Pinned {
    /// The directory of this version.
    pub fn dir(&self) -> PathBuf {
        Path::new(DIR).join(format!("{}-{}", self.name, self.version))
    }

    /// The release of this program a systemd unit starts: the version in the directory of its
    /// `ExecStart` program (`<name>-<version>`), whatever this moi would install. moi starts the service
    /// again whenever it changes the unit (and puts the unit back when that fails), so this is the
    /// release that runs, not the file that was downloaded last.
    pub fn started_by(&self, host: &dyn Host, unit: &str) -> Option<String> {
        let text = host.read_to_string(Path::new(unit)).ok()?;
        let program = text.lines().find_map(|l| l.strip_prefix("ExecStart="))?.split_whitespace().next()?;
        let dir = Path::new(program).parent()?.file_name()?.to_str()?;
        dir.strip_prefix(&format!("{}-", self.name)).map(str::to_string)
    }

    pub fn path(&self) -> PathBuf {
        self.dir().join(self.name)
    }

    /// Whether this version is in place: the file is there and may be run. One that is still being
    /// written, or failed its checksum, may not.
    pub fn installed(&self, host: &dyn Host) -> bool {
        host.metadata(&self.path()).is_ok_and(|md| md.mode & 0o111 != 0)
    }

    /// The environment variable that names a stand-in for this program: `MOI_PINNED_CLOUDFLARED`.
    pub fn stand_in_variable(&self) -> String {
        format!("MOI_PINNED_{}", self.name.to_uppercase().replace('-', "_"))
    }

    /// A stand-in for this program, where the variable holds `<url> <sha256>`: the end-to-end tests
    /// put one in the real program's place where the real one cannot do its work (cloudflared has no
    /// Cloudflare edge to reach from CI). It is downloaded and checked exactly as the real one is, and
    /// is the file itself, never an archive. Like `MOI_CF_API_URL`, only whoever sets root's
    /// environment can set it.
    fn stand_in(&self, host: &dyn Host) -> Result<Option<(String, String)>, String> {
        let variable = self.stand_in_variable();
        let Some(value) = host.env(&variable).filter(|v| !v.trim().is_empty()) else { return Ok(None) };
        let mut words = value.split_whitespace();
        match (words.next(), words.next(), words.next()) {
            (Some(url), Some(sum), None) if sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit()) => {
                Ok(Some((url.to_string(), sum.to_ascii_lowercase())))
            }
            _ => Err(format!("{variable} must be `<url> <sha256>`")),
        }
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

    /// The release file at `path` is an archive whose checksum was right: put the program in its place.
    fn unpack(&self, host: &dyn Host, path: &Path, member: &str) -> Result<(), String> {
        let archive = path.with_extension("tar.gz");
        let moved = host.read(path).and_then(|bytes| host.write(&archive, &bytes, 0o600));
        moved.map_err(|e| format!("cannot keep the release file: {e}"))?;
        let unpacked = (|| -> std::io::Result<bool> {
            let mut files = tar::Archive::new(flate2::read::GzDecoder::new(host.open(&archive)?));
            for file in files.entries()? {
                let mut file = file?;
                if file.path()?.as_os_str() == member {
                    let mut out = host.create(path, 0o600)?;
                    std::io::copy(&mut file, &mut out)?;
                    out.flush()?;
                    return Ok(true);
                }
            }
            Ok(false)
        })();
        let _ = host.remove_file(&archive);
        match unpacked {
            Ok(true) => Ok(()),
            Ok(false) => Err(format!("the release file holds no `{member}`")),
            Err(e) => Err(format!("the release file cannot be unpacked: {e}")),
        }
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
        let stand_in = self.stand_in(host.as_ref())?;
        let (url, sum, member) = match &stand_in {
            Some((url, sum)) => (url.clone(), sum.as_str(), None),
            None => {
                let Some((_, build, sum)) = self.builds.iter().find(|(machine, ..)| *machine == cpu) else {
                    return Err(format!(
                        "moi has no {} for this CPU ({}): it knows {}",
                        self.name,
                        if cpu.is_empty() { "`uname -m` did not say" } else { cpu.as_str() },
                        self.builds.iter().map(|b| b.0).collect::<Vec<_>>().join(", ")
                    ));
                };
                (self.url.replace("{version}", self.version).replace("{cpu}", build), *sum, self.member)
            }
        };
        let path = self.path();
        let fail = |why: String| {
            let _ = host.remove_file(&path);
            format!("{} {} was not installed: {why}", self.name, self.version)
        };
        host.create_dir_all(&self.dir(), 0o755)
            .map_err(|e| fail(format!("cannot create {}: {e}", self.dir().display())))?;
        // A moment of trouble on the way (a name that does not resolve, a connection reset, a busy
        // server) is tried again, from an empty file; a final answer (4xx, another file) is not.
        let mut tries = 0;
        let sink = loop {
            tries += 1;
            let file =
                host.create(&path, 0o600).map_err(|e| fail(format!("cannot write {}: {e}", path.display())))?;
            let mut sink = Hashing(file, Sha256::new());
            let got = Client::new(Arc::clone(host))
                .with_timeout(Duration::from_secs(60))
                .download(&url, &mut sink)
                .and_then(|status| sink.flush().map(|()| status));
            let passing = match &got {
                Ok(status) => (500..600).contains(status),
                Err(_) => true,
            };
            if passing && tries < DOWNLOAD_TRIES {
                host.sleep(Duration::from_secs(2 * tries));
                continue;
            }
            match got {
                Err(e) => return Err(fail(format!("{url} cannot be downloaded: {e}"))),
                Ok(status) if !(200..300).contains(&status) => {
                    return Err(fail(format!("{url} answered HTTP {status}")));
                }
                Ok(_) => break sink,
            }
        };
        let have: String = sink.1.finalize().iter().map(|b| format!("{b:02x}")).collect();
        if have != *sum {
            return Err(fail(format!(
                "the file at {url} is not the one moi knows (sha256 {have}, expected {sum}); nothing of it was kept"
            )));
        }
        if let Some(member) = member {
            self.unpack(host.as_ref(), &path, member).map_err(&fail)?;
        }
        host.set_mode(&path, 0o755).map_err(|e| fail(format!("cannot make {} runnable: {e}", path.display())))?;
        // a program, not a library, whatever SELinux makes of the directory it is in
        crate::selinux::program(host.as_ref(), &path);
        Ok(())
    }
}
