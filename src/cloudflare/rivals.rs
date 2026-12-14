//! Other programs on this server that keep DNS records at Cloudflare: a DDNS container
//! (favonia/cloudflare-ddns and the like), ddclient or inadyn on the host, a cron line that runs
//! `cloudflared tunnel route dns`. Before moi takes a record (the catch-all, `devbox.`, `ssh.`, a
//! route's name), it looks for them: two keepers of one name undo each other all night. The daemon
//! counts the records of moi's that something else changed, and says who probably did
//! (ARCHITECTURE.md § Cloudflare, "Another tool that keeps the same records").

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::docker::Docker;
use crate::host::{Cmd, Host};
use crate::state::db::Db;
use crate::talk::{Change, Place, Question};

/// The images of programs that keep DNS records up to date, by their repository.
const IMAGES: [&str; 7] = [
    "favonia/cloudflare-ddns",
    "oznu/cloudflare-ddns",
    "timothyjmiller/cloudflare-ddns",
    "qmcgaw/ddns-updater",
    "linuxserver/ddclient",
    "lscr.io/linuxserver/ddclient",
    "ghcr.io/qdm12/ddns-updater",
];

/// The host's own programs, by the file that says which names they keep.
const HOST_FILES: [(&str, &str); 3] =
    [("ddclient", "/etc/ddclient.conf"), ("ddclient", "/etc/ddclient/ddclient.conf"), ("inadyn", "/etc/inadyn.conf")];

/// Where a keeper runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kind {
    Container(String),
    /// A program of the host's, with the file of its settings.
    Program {
        name: String,
        file: String,
    },
    /// A line of a crontab.
    Cron {
        file: String,
        line: String,
    },
}

/// Something else that keeps DNS records.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Keeper {
    pub kind: Kind,
    /// The names it keeps, in small letters; empty where its settings do not say them in a way moi
    /// reads (it may keep any name of the zone).
    pub names: Vec<String>,
}

impl Keeper {
    /// What it is, in the owner's words: `the container cloudflare-ddns`.
    pub fn what(&self) -> String {
        match &self.kind {
            Kind::Container(name) => format!("the container {name}"),
            Kind::Program { name, file } => format!("{name} on this server ({file})"),
            Kind::Cron { file, .. } => format!("a cron job in {file} that runs `cloudflared tunnel route dns`"),
        }
    }

    /// Whether it keeps `name`, as far as its settings say; one whose settings say no names may.
    pub fn keeps(&self, name: &str) -> bool {
        let name = name.to_lowercase();
        self.names.is_empty() || self.names.contains(&name)
    }
}

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn list(text: &str) -> Vec<String> {
    text.split([',', ' ', '\n']).map(str::trim).filter(|n| !n.is_empty()).map(str::to_lowercase).collect()
}

/// Whether a container of this image keeps DNS records, and then the names its settings (`KEY=value`
/// lines) say it keeps: favonia's `DOMAINS`, `IP4_DOMAINS`, `IP6_DOMAINS` and `WILDCARD_DOMAINS`, a
/// plain `DOMAIN`, oznu's `SUBDOMAIN` + `ZONE`, ddns-updater's `CONFIG`. `None`: not such a program.
pub fn names_in(image: &str, env: &[&str]) -> Option<Vec<String>> {
    let repository = crate::apps::repository(image);
    let lower = image.to_lowercase();
    let known = IMAGES.iter().any(|i| repository == *i || repository.ends_with(i));
    if !known && !lower.contains("ddns") && !lower.contains("ddclient") {
        return None;
    }
    let get = |key: &str| env.iter().find_map(|e| e.strip_prefix(key)?.strip_prefix('=')).unwrap_or_default();
    let mut names: Vec<String> =
        ["DOMAINS", "IP4_DOMAINS", "IP6_DOMAINS", "DOMAIN"].iter().flat_map(|k| list(get(k))).collect();
    names.extend(list(get("WILDCARD_DOMAINS")).iter().map(|d| format!("*.{d}")));
    let (sub, zone) = (get("SUBDOMAIN"), get("ZONE"));
    if !zone.is_empty() {
        names.push(if sub.is_empty() { zone.to_lowercase() } else { format!("{sub}.{zone}").to_lowercase() });
    }
    if let Ok(config) = serde_json::from_str::<Value>(get("CONFIG")) {
        for one in config["settings"].as_array().into_iter().flatten() {
            let domain = text(&one["domain"]).to_lowercase();
            for host in text(&one["host"]).split(',').map(str::trim).filter(|h| !h.is_empty()) {
                names.push(if host == "@" { domain.clone() } else { format!("{host}.{domain}") });
            }
        }
    }
    names.sort();
    names.dedup();
    Some(names)
}

/// The names in ddclient's or inadyn's settings: ddclient lists them at the end of a line, inadyn
/// after `hostname =`.
fn file_names(program: &str, content: &str) -> Vec<String> {
    let mut names = Vec::new();
    for line in content.lines().map(|l| l.split('#').next().unwrap_or_default().trim()) {
        if program == "inadyn" {
            if let Some(rest) = line.strip_prefix("hostname").map(str::trim_start).and_then(|r| r.strip_prefix('=')) {
                names.extend(list(&rest.replace(['{', '}', '"'], " ")));
            }
        } else if !line.is_empty() && !line.ends_with('\\') {
            // `protocol=cloudflare, zone=example.com home.example.com`: the last word, without `=`
            let last = line.rsplit([' ', ',']).next().unwrap_or_default();
            if !last.contains('=') && last.contains('.') {
                names.extend(list(last));
            }
        }
    }
    names
}

/// Everything on this server that keeps DNS records, besides moi.
pub fn keepers(host: &dyn Host, docker: &Docker) -> Vec<Keeper> {
    let mut found = Vec::new();
    for container in docker.containers_inspect().unwrap_or_default() {
        let env: Vec<&str> =
            container["Config"]["Env"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let Some(names) = names_in(text(&container["Config"]["Image"]), &env) else { continue };
        let name = text(&container["Name"]).trim_start_matches('/').to_string();
        found.push(Keeper { names, kind: Kind::Container(name) });
    }
    for (program, file) in HOST_FILES {
        if let Ok(content) = host.read_to_string(Path::new(file)) {
            found.push(Keeper {
                names: file_names(program, &content),
                kind: Kind::Program { name: program.to_string(), file: file.to_string() },
            });
        }
    }
    for file in ["/etc/crontab".to_string()].into_iter().chain(
        host.read_dir(Path::new("/etc/cron.d")).unwrap_or_default().into_iter().map(|n| format!("/etc/cron.d/{n}")),
    ) {
        let Ok(content) = host.read_to_string(Path::new(&file)) else { continue };
        for line in content.lines().filter(|l| l.contains("cloudflared") && l.contains("route dns")) {
            let name = line.split_whitespace().last().unwrap_or_default().to_lowercase();
            found.push(Keeper {
                names: vec![name],
                kind: Kind::Cron { file: file.clone(), line: line.trim().to_string() },
            });
        }
    }
    found
}

/// The question when something else keeps `name`: stop and remove it (its settings into the archive
/// first), or leave the name to it.
pub fn question(keeper: &Keeper, name: &str, archive: &Path) -> Question {
    let what = keeper.what();
    let names = if keeper.names.is_empty() {
        "records at Cloudflare (which ones, its settings do not say in a way moi reads)".to_string()
    } else {
        keeper.names.join(", ")
    };
    Question::yes_no(
        format!("{name}, kept also by {what}"),
        format!("Stop and remove {what}, or leave {name} to it?"),
        format!(
            "{name} is left to {what}: moi does not take it, and says so where it would have. Nothing of {what} changes"
        ),
    )
    .now(format!(
        "{what} keeps {names}, and moi is about to take {name}. The two would undo each other: each changes the record back, every few minutes, and the names lead now here, now there"
    ))
    .yes(format!(
        "moi copies its settings to {} first, then stops and removes {what}; from then on moi alone keeps {name}",
        archive.display()
    ))
    .undo(format!(
        "the copy in {} has every setting to make it again; then `moi route remove {name}` (or `moi init domain`) gives the name back to it",
        archive.display()
    ))
}

/// Stop and remove a keeper, its settings copied to `archive` first.
pub fn remove(host: &Arc<dyn Host>, docker: &Docker, keeper: &Keeper, archive: &Path) -> Result<PathBuf, String> {
    host.create_dir_all(archive, 0o700).map_err(|e| format!("cannot create {}: {e}", archive.display()))?;
    let write = |file: &Path, bytes: &[u8]| {
        host.write(file, bytes, 0o600).map_err(|e| format!("cannot write {}: {e}", file.display()))
    };
    let copy = match &keeper.kind {
        Kind::Container(name) => {
            let inspected = docker.container(name).map_err(|e| format!("{name} cannot be read: {e}"))?;
            let file = archive.join(format!("{name}.json"));
            write(&file, &serde_json::to_vec_pretty(&inspected).unwrap_or_default())?;
            let _ = docker.stop(name);
            docker.remove_container(name).map_err(|e| format!("{name} could not be removed: {e}"))?;
            file
        }
        Kind::Program { name, file: settings } => {
            let content = host.read(Path::new(settings)).map_err(|e| format!("cannot read {settings}: {e}"))?;
            let file = archive.join(format!("{name}.conf"));
            write(&file, &content)?;
            let done = host
                .run(&Cmd::new("systemctl").args(["disable", "--now", &format!("{name}.service")]))
                .map_err(|e| format!("cannot run systemctl: {e}"))?;
            if done.status != 0 {
                return Err(format!("{name} could not be stopped: {}", done.stderr_str().trim()));
            }
            // stopped for good, so a failure it had before is nothing to show any more
            let _ = host.run(&Cmd::new("systemctl").args(["reset-failed", &format!("{name}.service")]));
            file
        }
        Kind::Cron { file: crontab, line } => {
            let content = host.read_to_string(Path::new(crontab)).map_err(|e| format!("cannot read {crontab}: {e}"))?;
            let file = archive.join("crontab-line");
            write(&file, format!("{crontab}: {line}\n").as_bytes())?;
            let rest: Vec<&str> = content.lines().filter(|l| l.trim() != line).collect();
            host.overwrite(Path::new(crontab), format!("{}\n", rest.join("\n")).as_bytes())
                .map_err(|e| format!("cannot write {crontab}: {e}"))?;
            file
        }
    };
    crate::talk::changed(
        host.as_ref(),
        Change::new(Place::Server, keeper.what(), "you said moi alone keeps the name: the two would undo each other")
            .before(format!(
                "keeps DNS records: {}",
                if keeper.names.is_empty() { "not said".to_string() } else { keeper.names.join(", ") }
            ))
            .copy(copy.display().to_string())
            .undo(format!("the copy in {} has every setting to make it again", copy.display())),
    );
    Ok(copy)
}

/// Before moi takes `name`: anything else that keeps it is asked about (at a terminal). `Ok`: moi
/// may take it. `Err`: the reason it does not, in the owner's words.
pub fn settle(host: &Arc<dyn Host>, docker: &Docker, archive: &Path, name: &str, ask: bool) -> Result<(), String> {
    for keeper in keepers(host.as_ref(), docker).iter().filter(|k| k.keeps(name)) {
        let what = keeper.what();
        let kept = archive.join("dns").join(format!("{}", crate::routes::unix(host.as_ref())));
        let question = question(keeper, name, &kept);
        let answer = if ask { crate::talk::ask_yes_no(host.as_ref(), &question, false) } else { None };
        match answer {
            Some(true) => {
                remove(host, docker, keeper, &kept)?;
            }
            Some(false) => return Err(format!("{name} is left to {what}, as you said: moi does not take it")),
            None => {
                return Err(format!(
                    "{what} keeps {name} too, and the two would undo each other: moi does not take it until you said which keeps it (at a terminal, the same command asks)"
                ));
            }
        }
    }
    Ok(())
}

/// One record of moi's that something else changed, as the daemon found it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Overwrite {
    pub name: String,
    pub at: i64,
    /// What it was found to be.
    pub how: String,
    /// Who probably did it, where moi can tell.
    pub who: Option<String>,
}

const OVERWRITTEN: &str = "dns.overwritten";

pub fn overwrites(db: &Db) -> Vec<Overwrite> {
    db.setting(OVERWRITTEN).and_then(|text| serde_json::from_str(&text).ok()).unwrap_or_default()
}

/// Who probably changed `name`: the one keeper that keeps it, by its settings.
pub fn who(host: &dyn Host, docker: &Docker, name: &str) -> Option<String> {
    let keepers = keepers(host, docker);
    let named: Vec<&Keeper> = keepers.iter().filter(|k| k.names.iter().any(|n| *n == name.to_lowercase())).collect();
    match named.as_slice() {
        [one] => Some(one.what()),
        [] => keepers.first().filter(|_| keepers.len() == 1).map(Keeper::what),
        _ => None,
    }
}

/// Write down that the daemon found `name` changed by someone else and put it back; a day of them is
/// kept. Returns who probably did it.
pub fn overwritten(host: &dyn Host, docker: &Docker, db: &Db, name: &str, how: &str) -> Option<String> {
    let now = crate::routes::unix(host);
    let who = who(host, docker, name);
    let mut all: Vec<Overwrite> = overwrites(db).into_iter().filter(|o| now - o.at < 86_400).collect();
    all.push(Overwrite { name: name.to_string(), at: now, how: how.to_string(), who: who.clone() });
    db.set_setting(OVERWRITTEN, &serde_json::to_string(&all).unwrap_or_default());
    who
}

/// The records something else changed twice or more within the last hour: one line each, for
/// `moi status` and the screen.
pub fn fights(db: &Db, now: i64) -> Vec<String> {
    let recent: Vec<Overwrite> = overwrites(db).into_iter().filter(|o| now - o.at < 3600).collect();
    let mut names: Vec<&str> = recent.iter().map(|o| o.name.as_str()).collect();
    names.sort_unstable();
    names.dedup();
    names
        .into_iter()
        .filter(|name| recent.iter().filter(|o| o.name == *name).count() >= 2)
        .map(|name| {
            let who = recent.iter().rev().find(|o| o.name == name).and_then(|o| o.who.clone());
            match who {
                Some(who) => format!("something else changes {name}: probably {who}"),
                None => format!("something else changes {name}, and moi cannot tell what"),
            }
        })
        .collect()
}
