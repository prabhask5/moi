//! Installed software, read from the package managers' own state files (`crate::system::packages`).
//! Nothing is executed for apt, dnf, pacman, snap, flatpak, pipx, npm or cargo: commands like `pipx list`
//! or `dnf repoquery` write logs and caches, and a snapshot must leave no trace outside the state dir.
//! Only `rpm -qa` is run, and only where the RPM database is not an SQLite file (SUSE): there it writes
//! nothing.

use std::collections::BTreeSet;
use std::path::Path;

use super::collect::{expand_glob, lines};
use super::{Collector, Ctx, Output};
use crate::host::{FileKind, Host};
use crate::system::packages::Read;

pub(crate) struct Packages;

impl Collector for Packages {
    fn name(&self) -> &'static str {
        "packages"
    }

    fn collect(&self, cx: &Ctx) -> Result<Output, String> {
        let host = cx.host.as_ref();
        let mut out = Output::default();
        let names = |dir: &str| host.read_dir(Path::new(dir)).unwrap_or_default();

        // the package manager: what is installed, what the owner chose, what is held
        let system = crate::system::detect(host);
        let scratch = Path::new(&cx.config.state.dir).join("tmp");
        let read = Read { host, scratch: Some(&scratch) };
        if let Some(manager) = system.manager()
            && let Some(installed) = manager.installed(&read)
        {
            let family = manager.family();
            let name = family.manager();
            out.stable("packages/family", format!("{}\n", family.word()));
            let mut manual: Vec<&str> = installed.iter().filter(|p| p.chosen).map(|p| p.name.as_str()).collect();
            manual.dedup();
            out.stable(&format!("packages/{name}-manual.txt"), lines(manual));
            out.stable(&format!("packages/{name}-hold.txt"), lines(manager.held(host)));
            out.volatile(
                &format!("{name}-all.tsv"),
                lines(installed.iter().map(|p| format!("{}\t{}", p.name, p.version))),
            );
            // keys of the repositories that are not under /etc, which is captured whole
            let repositories = manager.repositories();
            for path in repositories.replace.iter().chain(repositories.add).filter(|p| !p.starts_with("/etc/")) {
                out.grab_all(super::walk_files(host, Path::new(path), &super::Walk::default()));
            }
        }

        // snap: one directory per snap under /snap (besides its own bookkeeping)
        let snaps: Vec<String> = names("/snap").into_iter().filter(|n| n != "bin" && n != "README").collect();
        out.stable("packages/snap.txt", lines(snaps));
        // flatpak: system-wide applications
        out.stable("packages/flatpak.txt", lines(names("/var/lib/flatpak/app")));
        // pipx: one venv per application
        let mut pipx = BTreeSet::new();
        for pattern in ["/root/.local/share/pipx/venvs", "/home/*/.local/share/pipx/venvs", "/opt/pipx/venvs"] {
            for dir in expand_glob(host, pattern) {
                pipx.extend(host.read_dir(&dir).unwrap_or_default());
            }
        }
        out.stable("packages/pipx.txt", lines(pipx));
        // npm -g: top-level directories of the global module dirs (scopes expanded)
        let mut npm = BTreeSet::new();
        for dir in ["/usr/lib/node_modules", "/usr/local/lib/node_modules"] {
            for name in names(dir) {
                if name.starts_with('@') {
                    npm.extend(names(&format!("{dir}/{name}")).into_iter().map(|n| format!("{name}/{n}")));
                } else if !name.starts_with('.') {
                    npm.insert(name);
                }
            }
        }
        out.stable("packages/npm-global.txt", lines(npm));
        // cargo install: the registry of installed crates
        let mut cargo = BTreeSet::new();
        for file in expand_glob(host, "/root/.cargo/.crates.toml")
            .into_iter()
            .chain(expand_glob(host, "/home/*/.cargo/.crates.toml"))
        {
            for line in host.read_to_string(&file).unwrap_or_default().lines() {
                if let Some((spec, _)) = line.split_once(" = ") {
                    let mut parts = spec.trim_matches('"').split(' ');
                    if let (Some(name), Some(version)) = (parts.next(), parts.next()) {
                        cargo.insert(format!("{name} {version}"));
                    }
                }
            }
        }
        out.stable("packages/cargo.txt", lines(cargo));

        let mut local = Vec::new();
        for dir in ["/usr/local/bin", "/usr/local/sbin"] {
            for name in names(dir) {
                let path = format!("{dir}/{name}");
                local.push(format!("{path}\t{}", describe(host, Path::new(&path))));
            }
        }
        out.stable("packages/usr-local-bin.tsv", lines(local));
        out.stable("packages/opt-listing.txt", lines(names("/opt")));
        Ok(out)
    }
}

/// What kind of file sits in `/usr/local/bin`: enough to tell a script from a binary from a link.
fn describe(host: &dyn Host, path: &Path) -> String {
    match host.symlink_metadata(path).map(|m| m.kind) {
        Ok(FileKind::Symlink) => {
            format!("symlink to {}", host.read_link(path).map(|t| t.display().to_string()).unwrap_or_default())
        }
        Ok(FileKind::Dir) => "directory".to_string(),
        Ok(FileKind::File) => {
            let data = host.read(path).unwrap_or_default();
            if data.starts_with(b"\x7fELF") {
                "ELF executable".to_string()
            } else if data.starts_with(b"#!") {
                let first = String::from_utf8_lossy(&data[..data.len().min(120)]).into_owned();
                format!("script ({})", first.lines().next().unwrap_or_default().trim_start_matches("#!").trim())
            } else if super::collect::is_text(&data) {
                "text".to_string()
            } else {
                "data".to_string()
            }
        }
        _ => "other".to_string(),
    }
}
