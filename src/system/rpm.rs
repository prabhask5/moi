//! The RPM database, for dnf and zypper: every installed package, its files and its configuration
//! files' checksums.
//!
//! An SQLite database (Fedora, RHEL and theirs) is read as a file: even a question asked with `rpm`
//! touches the database's `-shm` file, and a snapshot leaves no trace. Each row is a package header in
//! RPM's own layout, read here. Any other database (`ndb` on SUSE) is asked with `rpm -qa`, which
//! writes nothing there; the test that runs in containers of every tested system holds both to it.

use std::path::Path;

use super::packages::{Algo, Aliases, Conffile, Owned, Read, query, with_sqlite};
use crate::host::Cmd;

/// Where the database is, newest place first.
const DIRS: [&str; 2] = ["/usr/lib/sysimage/rpm", "/var/lib/rpm"];

/// `%config` in a package's file flags.
const CONFIG: u32 = 1;
/// `%ghost`: the package owns the name, and ships no content for it.
const GHOST: u32 = 1 << 6;

// header tags (rpmtag.h)
const NAME: u32 = 1000;
const VERSION: u32 = 1001;
const RELEASE: u32 = 1002;
const EPOCH: u32 = 1003;
const FILEDIGESTS: u32 = 1035;
const FILEFLAGS: u32 = 1037;
const DIRINDEXES: u32 = 1116;
const BASENAMES: u32 = 1117;
const DIRNAMES: u32 = 1118;
const INSTALLTID: u32 = 1128;
const FILEDIGESTALGO: u32 = 5011;

/// An installed package: its name, `[epoch:]version-release`, and the transaction that installed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct Rpm {
    pub name: String,
    pub version: String,
    /// RPM's id of the transaction that installed it (0 when unknown).
    pub transaction: u32,
}

/// The packages installed with the system: in RPM's first transaction, the one the installer (or the
/// image's build) ran. A package upgraded since has a later one, and is told apart by the manager's
/// own record instead.
pub(super) fn with_the_system(all: &[Rpm]) -> std::collections::BTreeSet<String> {
    let Some(first) = all.iter().map(|p| p.transaction).filter(|t| *t != 0).min() else { return Default::default() };
    all.iter().filter(|p| p.transaction == first).map(|p| p.name.clone()).collect()
}

/// A file of a package.
#[derive(Debug, Clone, Copy)]
struct File<'a> {
    path: &'a str,
    flags: u32,
    digest: &'a str,
    /// RPM's number for the checksum's algorithm: 1 (or none) MD5, 8 SHA-256, 10 SHA-512.
    algo: u32,
}

/// One package header as the database stores it: a count of index entries and the size of the data,
/// the entries (tag, type, offset, count; all big-endian), then the data.
struct Header<'a> {
    entries: &'a [u8],
    data: &'a [u8],
}

fn be32(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

impl<'a> Header<'a> {
    fn parse(blob: &'a [u8]) -> Option<Self> {
        let entries = usize::try_from(be32(blob, 0)?).ok()?.checked_mul(16)?;
        let data = usize::try_from(be32(blob, 4)?).ok()?;
        let end = entries.checked_add(8)?;
        Some(Self { entries: blob.get(8..end)?, data: blob.get(end..end.checked_add(data)?)? })
    }

    /// Where a tag's values start in the data, and how many there are.
    fn find(&self, tag: u32) -> Option<(usize, usize)> {
        self.entries
            .as_chunks::<16>()
            .0
            .iter()
            .find(|entry| be32(&entry[..], 0) == Some(tag))
            .and_then(|entry| Some((usize::try_from(be32(entry, 8)?).ok()?, usize::try_from(be32(entry, 12)?).ok()?)))
    }

    /// The strings of a tag (one, or an array: they are stored the same, each ending in a zero byte).
    fn strings(&self, tag: u32) -> Vec<&'a str> {
        let Some((offset, count)) = self.find(tag) else { return Vec::new() };
        let mut rest = self.data.get(offset..).unwrap_or_default();
        let mut out = Vec::with_capacity(count.min(rest.len()));
        for _ in 0..count {
            let Some(end) = rest.iter().position(|b| *b == 0) else { break };
            out.push(std::str::from_utf8(&rest[..end]).unwrap_or_default());
            rest = &rest[end + 1..];
        }
        out
    }

    fn numbers(&self, tag: u32) -> Vec<u32> {
        let Some((offset, count)) = self.find(tag) else { return Vec::new() };
        (0..count).map_while(|i| be32(self.data, offset + i * 4)).collect()
    }

    fn string(&self, tag: u32) -> &'a str {
        self.strings(tag).first().copied().unwrap_or_default()
    }

    fn package(&self) -> Rpm {
        let epoch = self.numbers(EPOCH).first().map(|e| format!("{e}:")).unwrap_or_default();
        Rpm {
            name: self.string(NAME).to_string(),
            version: format!("{epoch}{}-{}", self.string(VERSION), self.string(RELEASE)),
            transaction: self.numbers(INSTALLTID).first().copied().unwrap_or(0),
        }
    }

    fn files(&self, each: &mut dyn FnMut(File<'_>)) {
        let (dirs, bases) = (self.strings(DIRNAMES), self.strings(BASENAMES));
        let (indexes, flags, digests) = (self.numbers(DIRINDEXES), self.numbers(FILEFLAGS), self.strings(FILEDIGESTS));
        let algo = self.numbers(FILEDIGESTALGO).first().copied().unwrap_or(1);
        for (i, base) in bases.iter().enumerate() {
            let dir = indexes.get(i).and_then(|d| dirs.get(*d as usize)).copied().unwrap_or_default();
            each(File {
                path: &format!("{dir}{base}"),
                flags: flags.get(i).copied().unwrap_or(0),
                digest: digests.get(i).copied().unwrap_or_default(),
                algo,
            });
        }
    }
}

/// The database directory, and whether it is an SQLite one.
fn database(cx: &Read<'_>) -> Option<(&'static str, bool)> {
    DIRS.iter().find_map(|dir| {
        let has = |name: &str| cx.host.exists(&Path::new(dir).join(name));
        if has("rpmdb.sqlite") {
            Some((*dir, true))
        } else {
            (has("Packages.db") || has("Packages")).then_some((*dir, false))
        }
    })
}

/// Every header of an SQLite database, given to `each`.
fn headers(cx: &Read<'_>, dir: &str, each: &mut dyn FnMut(&Header<'_>)) -> Option<()> {
    with_sqlite(cx, &Path::new(dir).join("rpmdb.sqlite"), |conn| {
        let mut statement = conn.prepare("SELECT blob FROM Packages").ok()?;
        let mut rows = statement.query([]).ok()?;
        while let Some(row) = rows.next().ok()? {
            let blob = row.get_ref(0).ok()?.as_blob().ok()?;
            if let Some(header) = Header::parse(blob) {
                each(&header);
            }
        }
        Some(())
    })
}

/// Every installed package. The keys RPM keeps as packages named `gpg-pubkey` are not packages.
pub(super) fn packages(cx: &Read<'_>) -> Option<Vec<Rpm>> {
    let (dir, sqlite) = database(cx)?;
    let mut out = Vec::new();
    if sqlite {
        headers(cx, dir, &mut |header| out.push(header.package()))?;
    } else {
        let format = "%{NAME}\\t%|EPOCH?{%{EPOCH}:}|%{VERSION}-%{RELEASE}\\t%{INSTALLTID}\\n";
        for line in query(cx.host, Cmd::new("rpm").args(["-qa", "--qf", format]))?.lines() {
            let cells: Vec<&str> = line.split('\t').collect();
            if let [name, version, rest @ ..] = cells.as_slice() {
                let transaction = rest.first().and_then(|t| t.trim().parse().ok()).unwrap_or(0);
                out.push(Rpm { name: (*name).to_string(), version: (*version).to_string(), transaction });
            }
        }
    }
    out.retain(|package| package.name != "gpg-pubkey" && !package.name.is_empty());
    out.sort_by(|a, b| (&a.name, &a.version).cmp(&(&b.name, &b.version)));
    Some(out)
}

/// What the packages own. No file's content is read here (`rpm -Va` would read every file).
pub(super) fn owned(cx: &Read<'_>, aliases: Aliases, want: &dyn Fn(&str) -> bool) -> Option<Owned> {
    let (dir, sqlite) = database(cx)?;
    let mut owned = Owned::new(aliases);
    let mut see = |file: File<'_>| {
        owned.add(file.path, want);
        let algo = match file.algo {
            0 | 1 => Algo::Md5,
            8 => Algo::Sha256,
            10 => Algo::Sha512,
            _ => return,
        };
        if file.flags & CONFIG != 0 && file.flags & GHOST == 0 && !file.digest.is_empty() {
            owned.conffiles.push(Conffile { path: file.path.to_string(), digest: file.digest.to_string(), algo });
        }
    };
    if sqlite {
        headers(cx, dir, &mut |header| header.files(&mut see))?;
    } else {
        let format = "[%{FILENAMES}\\t%{FILEFLAGS}\\t%{FILEDIGESTS}\\t%{=FILEDIGESTALGO}\\n]";
        for line in query(cx.host, Cmd::new("rpm").args(["-qa", "--qf", format]))?.lines() {
            let cells: Vec<&str> = line.split('\t').collect();
            if let [path, flags, digest, algo] = cells.as_slice() {
                see(File { path, flags: flags.parse().unwrap_or(0), digest, algo: algo.parse().unwrap_or(1) });
            }
        }
    }
    Some(owned)
}
