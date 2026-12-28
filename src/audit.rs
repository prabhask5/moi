//! Audit: what would be lost or forgotten — on a reboot, in a rebuild, by the backup.
//!
//! Spec: ARCHITECTURE.md § Audit. Read-only. Works from the last snapshot plus a few live facts a
//! snapshot does not hold (directory sizes, bytes written inside containers, image digests, package
//! ownership). Findings are data ([`Audit`]); `audit.md`, the context file's attention list and
//! `--json` are renderings of it.

pub(crate) mod config;
mod coverage;
pub mod etc;
pub mod large;
mod misc;
mod placement;
mod reboot;
pub(crate) use reboot::loads_rules;

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use serde::Serialize;

use crate::backup::Identity;
use crate::config::Config;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::redact::Masker;
use crate::snapshot::View;
use crate::state::StateDir;
use crate::system::packages::{Aliases, Owned, Read};

/// What a finding means for the user.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Level {
    /// Something would be lost or not come back, and one command, named on its line, closes it. The
    /// only level `moi audit` prints and the screen counts: whatever nobody can act on is `Ok` or
    /// `Info`, in the report file alone.
    Gap,
    /// Checked and fine — shown so the user sees why.
    Ok,
    /// Declared fungible: never backed up, never a gap.
    Fungible,
    /// A fact worth knowing.
    Info,
}

impl Level {
    fn mark(self) -> &'static str {
        match self {
            Level::Gap => "✗ ",
            Level::Ok => "✓ ",
            Level::Fungible => "can be had again: ",
            Level::Info => "",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Block {
    Finding { level: Level, text: String },
    Text { text: String },
    Code { text: String },
    Table { headers: Vec<String>, rows: Vec<Vec<String>> },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Section {
    /// Stable identifier: `reboot`, `large`, `docker`, `config`, `state`, `placement`, `secrets`,
    /// `listeners`, `monitoring`, `system`, `leftovers`.
    pub id: &'static str,
    pub title: &'static str,
    pub blocks: Vec<Block>,
}

impl Section {
    fn new(id: &'static str, title: &'static str) -> Self {
        Self { id, title, blocks: Vec::new() }
    }

    fn finding(&mut self, level: Level, text: impl Into<String>) {
        self.blocks.push(Block::Finding { level, text: text.into() });
    }

    fn gap(&mut self, text: impl Into<String>) {
        self.finding(Level::Gap, text);
    }

    fn ok(&mut self, text: impl Into<String>) {
        self.finding(Level::Ok, text);
    }

    fn info(&mut self, text: impl Into<String>) {
        self.finding(Level::Info, text);
    }

    fn text(&mut self, text: impl Into<String>) {
        self.blocks.push(Block::Text { text: text.into() });
    }

    /// A code block, cut after `cap` lines.
    fn code(&mut self, lines: &[String], cap: usize) {
        let mut text = lines.iter().take(cap).cloned().collect::<Vec<_>>().join("\n");
        if lines.len() > cap {
            text.push_str(&format!("\n… {} more", lines.len() - cap));
        }
        self.blocks.push(Block::Code { text });
    }

    fn table(&mut self, headers: &[&str], rows: Vec<Vec<String>>) {
        if !rows.is_empty() {
            self.blocks.push(Block::Table { headers: headers.iter().map(ToString::to_string).collect(), rows });
        }
    }

    /// A line for sections that found nothing.
    fn or_nothing(mut self, text: &str) -> Self {
        if self.blocks.is_empty() {
            self.ok(text);
        }
        self
    }
}

/// The result of an audit.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Audit {
    pub hostname: String,
    /// RFC 3339.
    pub generated: String,
    /// The same, as a person here reads it: local, with the zone's name.
    #[serde(skip)]
    pub generated_local: String,
    pub sections: Vec<Section>,
    /// The custom files in `/etc` a restore would not put back, for the question at a terminal.
    #[serde(skip)]
    pub etc: Vec<String>,
    /// Those of them the backup archives already (what `moi backup` reads: [`Identity`]): the question
    /// is then only whether a restore puts them back.
    #[serde(skip)]
    pub etc_in_backup: Vec<String>,
}

impl Audit {
    /// Every finding of a level, with the section it belongs to.
    pub fn findings(&self, level: Level) -> Vec<(&'static str, &str)> {
        let mut out = Vec::new();
        for section in &self.sections {
            for block in &section.blocks {
                if let Block::Finding { level: l, text } = block
                    && *l == level
                {
                    out.push((section.id, text.as_str()));
                }
            }
        }
        out
    }

    /// Number of gaps (✗).
    pub fn gaps(&self) -> usize {
        self.findings(Level::Gap).len()
    }

    /// With each directory outside the backup named once: where two sections name one, the first
    /// stays, and where one is named with a directory inside it, the one answer about the outer closes
    /// both, so only that line stays.
    fn once(mut self) -> Self {
        let dirs: Vec<String> = self
            .findings(Level::Gap)
            .into_iter()
            .filter_map(|(_, text)| coverage::outside_of(text).map(|(dir, _)| dir))
            .collect();
        let mut seen = BTreeSet::new();
        for section in &mut self.sections {
            section.blocks.retain(|block| match block {
                Block::Finding { level: Level::Gap, text } => coverage::outside_of(text).is_none_or(|(dir, _)| {
                    !dirs.iter().any(|outer| *outer != dir && crate::backup::under(&dir, outer)) && seen.insert(dir)
                }),
                _ => true,
            });
        }
        self
    }

    /// With every known secret replaced, whatever the sections put in.
    fn masked(mut self, masker: &Masker) -> Self {
        for block in self.sections.iter_mut().flat_map(|section| &mut section.blocks) {
            match block {
                Block::Finding { text, .. } | Block::Text { text } | Block::Code { text } => *text = masker.mask(text),
                Block::Table { rows, .. } => {
                    for cell in rows.iter_mut().flatten() {
                        *cell = masker.mask(cell);
                    }
                }
            }
        }
        self
    }

    /// `audit.md`. `heading` is the level of the title (1 standalone, 2 inside the context file).
    pub fn markdown(&self, heading: usize) -> String {
        let h = "#".repeat(heading);
        let mut out = format!(
            "{h} Coverage & reboot audit — {}\n_Generated {}. Read-only findings: ✗ = a gap, with the command that closes it; ✓ = checked and fine; can be had again = data declared so, never backed up; a line without a mark is worth knowing and nothing to do. \
             `moi audit` prints the gaps only, and at a terminal asks about the directories outside the backup and the custom files in /etc it can keep._\n",
            self.hostname, self.generated_local
        );
        for section in &self.sections {
            out.push_str(&format!("\n{h}# {}\n", section.title));
            for block in &section.blocks {
                match block {
                    Block::Finding { level, text } => out.push_str(&format!("- {}{text}\n", level.mark())),
                    Block::Text { text } => out.push_str(&format!("{text}\n")),
                    Block::Code { text } => out.push_str(&format!("```\n{text}\n```\n")),
                    Block::Table { headers, rows } => {
                        out.push_str(&format!("| {} |\n|{}\n", headers.join(" | "), "---|".repeat(headers.len())));
                        for row in rows {
                            out.push_str(&format!("| {} |\n", row.join(" | ")));
                        }
                    }
                }
            }
        }
        out
    }
}

/// Live facts an audit needs beyond the snapshot.
#[derive(Debug, Default)]
pub(crate) struct Live {
    /// Directory → bytes, from `du` at idle IO priority.
    pub sizes: BTreeMap<String, u64>,
    /// Why sizes are missing, if they are.
    pub sizing_note: Option<String>,
    /// Container → bytes written inside it (not in a volume).
    pub size_rw: BTreeMap<String, u64>,
    /// Image tags that have no registry digest (built on this machine).
    pub local_images: Vec<String>,
    /// What packages own below `/etc`, `/var/lib`, `/opt` and `/srv`, and every configuration file
    /// with the checksum its package shipped. `None` where ownership is not known.
    pub owned: Option<Owned>,
    /// When the OS was installed, as far as files can tell.
    pub installed: Option<SystemTime>,
    /// Files a container writes again when it starts, seen after two boots or more, with that
    /// container (`crate::remade`).
    pub remade: BTreeMap<String, String>,
    /// Captured files that change by themselves, as the snapshots saw (`snapshot::by_itself`).
    pub by_itself: Vec<String>,
    /// Container → where most of what it wrote inside itself is (`docker diff`), for those that wrote
    /// much.
    pub written: BTreeMap<String, Vec<String>>,
    /// The containers whose own writes the user said their image makes again (`moi keep <container>`).
    pub rebuilt: BTreeSet<String>,
}

/// The containers whose writes inside themselves the user said are made again by their image.
const REBUILT: &str = "audit.rebuilt";

/// Those containers, as `moi keep <container>` recorded them.
pub fn rebuilt(db: &crate::state::db::Db) -> BTreeSet<String> {
    db.setting(REBUILT).and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}

/// `moi keep <container>` for a container that is not left over: what it wrote inside itself is
/// made again by its image, and nothing of it is to keep. A change with its undo; the audit says ✓
/// from then on. False when it was said before.
pub fn keep_rebuilt(host: &dyn Host, db: &crate::state::db::Db, name: &str) -> bool {
    let before = db.setting(REBUILT);
    let mut all = rebuilt(db);
    if !all.insert(name.to_string()) {
        return false;
    }
    db.set_setting(REBUILT, &serde_json::to_string(&all).unwrap_or_default());
    crate::talk::changed(
        host,
        crate::talk::Change::new(
            crate::talk::Place::Server,
            format!("what the container {name} wrote inside itself"),
            format!("you ran `moi keep {name}`"),
        )
        .before("a gap in `moi audit`: lost when the container is recreated")
        .after("made again by its image, nothing of it to keep: no gap")
        .undo(crate::undo::command(crate::undo::Action::Setting {
            key: REBUILT.to_string(),
            value: before,
            means: format!("counts what the container {name} wrote inside itself as a gap again"),
        })),
    );
    true
}

/// Where most of what a container wrote is: the two leading parts of the paths `docker diff` names,
/// the three with the most entries first.
fn mostly_under(changes: &[serde_json::Value]) -> Vec<String> {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for change in changes.iter().filter(|c| c["Kind"] != 2) {
        let path = change["Path"].as_str().unwrap_or_default();
        let top: Vec<&str> = path.split('/').filter(|p| !p.is_empty()).take(2).collect();
        if !top.is_empty() {
            *counts.entry(format!("/{}", top.join("/"))).or_default() += 1;
        }
    }
    // a directory and what is in it are both listed: the deeper one says more
    let all: Vec<String> = counts.keys().cloned().collect();
    counts.retain(|path, _| !all.iter().any(|other| other != path && other.starts_with(&format!("{path}/"))));
    let mut by_count: Vec<(String, usize)> = counts.into_iter().collect();
    by_count.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    by_count.into_iter().take(3).map(|(path, _)| path).collect()
}

/// Human-readable size: `1.5 GB`.
pub fn human(bytes: u64) -> String {
    const UNITS: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit < UNITS.len() - 1 {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 || value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Roots whose directories are sized.
fn sizing_roots(view: &View<'_>) -> Vec<String> {
    let mut roots: Vec<String> =
        ["/opt", "/srv", "/var/lib", "/root", "/home"].iter().map(ToString::to_string).collect();
    roots.extend(view.lines("storage/data-roots.txt"));
    let mut seen = BTreeSet::new();
    roots.retain(|r| {
        seen.insert(r.clone()) && view.host().metadata(Path::new(r)).is_ok_and(|m| m.kind == host::FileKind::Dir)
    });
    roots
}

fn gather(host: &Arc<dyn Host>, view: &View<'_>, state: &StateDir) -> Live {
    let mut live = Live::default();
    // Sizes: only ever at the lowest CPU and IO priority. Without `nice`/`ionice` there is no sizing.
    for root in sizing_roots(view) {
        let cmd = Cmd::new("nice")
            .args(["-n", "19", "ionice", "-c3", "du", "-x", "-B1", "-d", "2", root.as_str()])
            .timeout(Duration::from_secs(900));
        match host.run(&cmd) {
            // du exits non-zero when it could not read something; what it printed is still right
            Ok(out) => {
                for line in out.stdout_str().lines() {
                    if let Some((size, path)) = line.split_once('\t')
                        && let Ok(size) = size.parse()
                    {
                        live.sizes.insert(path.to_string(), size);
                    }
                }
            }
            Err(e) => {
                live.sizing_note = Some(format!("directory sizes were not measured ({e})"));
                break;
            }
        }
    }
    let docker = Docker::new(Arc::clone(host));
    if let Ok(containers) = docker.containers_with_sizes() {
        for c in containers {
            let name = c["Names"][0].as_str().unwrap_or_default().trim_start_matches('/').to_string();
            // task containers are the service's: `name.1.<task id>`
            let name = match Some(crate::docker::service_of(&c)).filter(|s| !s.is_empty()) {
                Some(service) => service.to_string(),
                None => name,
            };
            let bytes = c["SizeRw"].as_u64().unwrap_or(0);
            // what it wrote, named: only for those that wrote much (one more request each)
            if bytes > 100 * 1024 * 1024
                && let Some(id) = c["Id"].as_str()
                && let Ok(changes) = docker.changes(id)
            {
                live.written.insert(name.clone(), mostly_under(&changes));
            }
            live.size_rw.insert(name, bytes);
        }
    }
    if let Ok(images) = docker.images() {
        for image in images {
            if image["RepoDigests"].as_array().is_none_or(Vec::is_empty) {
                live.local_images.extend(
                    image["RepoTags"].as_array().into_iter().flatten().filter_map(|t| t.as_str()).map(str::to_string),
                );
            }
        }
        live.local_images.sort();
    }
    let scratch = state.root().join("tmp");
    let read = Read { host: host.as_ref(), scratch: Some(&scratch) };
    let audited = |path: &str| ["/etc", "/var/lib", "/opt", "/srv"].iter().any(|root| crate::backup::under(path, root));
    live.owned = crate::system::detect(host.as_ref())
        .manager()
        .and_then(|manager| manager.owned(&read, Aliases::read(host.as_ref()), &audited))
        .filter(|owned| !owned.is_empty());
    live.installed = config::installed_at(host.as_ref());
    live.remade = state.open_db(host.as_ref()).map(|db| crate::remade::known(&db)).unwrap_or_default();
    live.by_itself = state.open_db(host.as_ref()).map(|db| crate::snapshot::by_itself(&db)).unwrap_or_default();
    live.rebuilt = state.open_db(host.as_ref()).map(|db| rebuilt(&db)).unwrap_or_default();
    live
}

/// What `moi clean` would offer (ARCHITECTURE.md § Cleanup): the same look, changed by nothing here.
fn leftovers(host: &Arc<dyn Host>, config: &Config, state: &StateDir) -> Option<Section> {
    let db = state.open_db(host.as_ref()).ok();
    let found = crate::clean::survey(host, config, state, db.as_ref());
    if let Some(db) = &db {
        crate::clean::keep_standing(host.as_ref(), db, &found);
    }
    if found.items.is_empty() {
        return None;
    }
    let mut section = Section::new("leftovers", "What the cleanup removes");
    let asked = found.items.iter().filter(|i| i.goes == crate::clean::Goes::Asked).count();
    let rest = found.items.len() - asked;
    if rest > 0 {
        section.ok(format!(
            "{rest} left over that {} nobody's: the daily cleanup removes {}, what is not data into moi's archive first and what is data once a backup holds it",
            if rest == 1 { "is" } else { "are" },
            if rest == 1 { "it" } else { "them" },
        ));
    }
    if asked > 0 {
        // the screen has this as a line of its own, with the same command: no gap here, or it counts twice
        section.info(format!(
            "{asked} left over that {} nobody's and still {}: `moi doctor` at a terminal asks once whether each stays",
            if asked == 1 { "is" } else { "are" },
            if asked == 1 { "works" } else { "work" },
        ));
    }
    let lines: Vec<String> = match &db {
        Some(db) => found.list(host.as_ref(), config, state, db).lines().skip(1).map(str::to_string).collect(),
        None => Vec::new(),
    };
    section.code(&lines, 200);
    Some(section)
}

/// Audit the server from its last snapshot and write `state/audit.md`. `masker` knows the configured
/// secrets, so none of them is in the file or in what is returned.
///
/// # Errors
/// There is no snapshot yet, or the file cannot be written.
pub fn run(host: &Arc<dyn Host>, config: &Config, state: &StateDir, masker: &Masker) -> Result<Audit, Error> {
    let audit = look(host, config, state, masker)?;
    keep(host.as_ref(), state, &audit)?;
    Ok(audit)
}

/// Write `state/audit.md`.
///
/// # Errors
/// It cannot be written.
pub fn keep(host: &dyn Host, state: &StateDir, audit: &Audit) -> Result<(), Error> {
    let path = state.audit();
    host.write(&path, audit.markdown(1).as_bytes(), 0o600)
        .map_err(|e| Error::host(format!("cannot write {}", path.display()), e))
}

/// The audit itself, written nowhere.
///
/// # Errors
/// There is no snapshot yet.
pub fn look(host: &Arc<dyn Host>, config: &Config, state: &StateDir, masker: &Masker) -> Result<Audit, Error> {
    let view = View::new(host.as_ref(), state);
    if !view.exists() {
        return Err(Error::Usage("moi has not recorded this server's setup yet, and the audit works from that record: `moi snapshot` records it".into()));
    }
    let live = gather(host, &view, state);
    let identity = Identity::compute(config, &view);
    // the record of devbox's SSH host, when moi keeps it
    let db = state.open_db(host.as_ref()).ok();
    let kept_dns = db.as_ref().and_then(crate::devbox::dns::kept);
    // who is told when something breaks, as the last look at Uptime Kuma stored it
    let told = db.as_ref().map(|db| crate::monitors::who_is_told(config, db));
    let mut etc = Vec::new();
    let configuration = config::section(&view, config, &live, &mut etc);
    let etc_in_backup = etc
        .iter()
        .filter(|file| identity.enabled && identity.paths.iter().any(|(path, _)| crate::backup::under(file, path)))
        .cloned()
        .collect();
    let audit = Audit {
        etc,
        etc_in_backup,
        hostname: view.hostname(),
        generated: host::format_rfc3339(host.now()),
        generated_local: crate::state::history::local(host.as_ref(), &host::format_rfc3339(host.now())),
        sections: vec![
            reboot::section(&view, config),
            coverage::large(&view, &identity, &live),
            coverage::docker(&view, &identity, &live),
            configuration,
            coverage::app_state(&view, &identity, &live),
            placement::section(&view, config, &live),
            misc::secrets(&view),
            misc::listeners(&view),
            misc::monitoring(&view, config, told.as_ref()),
        ]
        .into_iter()
        .chain(misc::system(host.as_ref(), config))
        .chain(misc::devbox(&view, &identity, kept_dns.as_ref()))
        .chain(misc::ssh_access(&view))
        .chain(misc::pieces(host.as_ref(), config, &identity, db.as_ref()))
        .chain(leftovers(host, config, state))
        .collect(),
    }
    .once()
    .masked(masker);
    Ok(audit)
}
