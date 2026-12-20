//! Moving an Uptime Kuma of before 2.0 to 2.x, after a yes (ARCHITECTURE.md § Monitors, The move to
//! Uptime Kuma 2).
//!
//! Kuma 1.x tells of a monitor moi reports to once, when it goes down, and never again while it stays
//! down: its `/api/push/:token` handler alerts only on a change of status and never reads
//! `resendInterval`; Kuma 2's does. The move is Kuma's own migration, which rewrites its database and
//! cannot be turned back, so the copy moi keeps first is the only way back, and the question says so.
//! Only a Kuma started from a compose file whose `image:` line moi can set is moved; any other is
//! named, with why, and left to whoever runs it.

use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use super::install::{IMAGE, VERSION};
use super::kuma::Kuma;
use crate::config::{Config, Paths};
use crate::docker::Docker;
use crate::host::{Cmd, Host};
use crate::state::StateDir;
use crate::state::db::Db;
use crate::talk::{self, Change, Place, Question};

/// What a Kuma of before 2.0 does not do, in one sentence that goes after its version.
pub const ONCE: &str = "it tells you once when a monitor moi reports to goes down, and never again while it stays down";

/// The command that offers the move.
pub const OFFERS: &str = "`moi doctor --fix` at a terminal offers the move to Uptime Kuma 2";

/// The setting in `moi.db` that holds a no to the move, with the version it was said of.
const SAID_NO: &str = "kuma.move.no";

/// How long the migration may take before moi stops waiting (Kuma's own guide: minutes for a small
/// one, hours for a large one).
const LIMIT: Duration = Duration::from_secs(4 * 3600);

/// Between two looks at whether Kuma answers again.
const LOOK_EVERY: Duration = Duration::from_secs(5);

/// How the sentence about repeats ends for the Kuma in front of moi.
#[must_use]
pub fn alerts(version: &str) -> String {
    if before_2(version) {
        format!("Uptime Kuma {version}: {ONCE} (Uptime Kuma 2 tells again)")
    } else {
        format!(
            "Uptime Kuma {version}: it tells you again every {} minutes while a monitor of several things stays down, with what fails then",
            super::RESEND_EVERY / 60
        )
    }
}

/// Whether a version Kuma gave is one of before 2.0. A Kuma that gave none is not taken for one.
#[must_use]
pub fn before_2(version: &str) -> bool {
    version.split('.').next().and_then(|major| major.parse::<u32>().ok()).is_some_and(|major| major < 2)
}

/// The Kuma that would be moved.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Found {
    pub container: String,
    pub version: String,
    /// Its compose file, and the directory `docker compose` is run in.
    pub compose: PathBuf,
    pub dir: String,
    /// The `image:` value in that file now.
    pub image: String,
    /// The directory of this server Kuma keeps its data in.
    pub data: PathBuf,
}

/// The Kuma `config` names, as Docker shows it, when moi can move it; else why not, in words that go
/// after "moi does not move it: ".
pub fn find(host: &Arc<dyn Host>, config: &Config, version: &str) -> Result<Found, String> {
    let docker = Docker::new(Arc::clone(host));
    let name = config
        .monitors
        .kuma
        .container
        .clone()
        .or_else(|| super::install::existing(&docker).map(|(name, _)| name))
        .ok_or("moi.toml names no container for it, so moi cannot tell how it was started")?;
    let container = docker.container(&name).map_err(|e| format!("Docker does not show the container {name}: {e}"))?;
    let label = |key: &str| container["Config"]["Labels"][key].as_str().filter(|v| !v.is_empty()).map(str::to_string);
    let service = crate::docker::service_of(&container);
    if !service.is_empty() {
        return Err(format!("it runs as the swarm service {service}, which whatever deployed it moves on"));
    }
    let (Some(dir), Some(files)) =
        (label("com.docker.compose.project.working_dir"), label("com.docker.compose.project.config_files"))
    else {
        return Err(format!("the container {name} was not started from a compose file"));
    };
    let compose = PathBuf::from(files.split(',').next().unwrap_or_default());
    let text = host
        .read_to_string(&compose)
        .map_err(|e| format!("its compose file {} cannot be read: {e}", compose.display()))?;
    let images: Vec<&str> = text.lines().filter_map(image_of).filter(|image| image.contains("uptime-kuma")).collect();
    let [image] = images.as_slice() else {
        return Err(format!(
            "{} has {} `image:` lines of Uptime Kuma, and moi sets exactly one",
            compose.display(),
            images.len()
        ));
    };
    let data = container["Mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|mount| mount["Destination"].as_str().map(|d| d.trim_end_matches('/')) == Some("/app/data"))
        .and_then(|mount| mount["Source"].as_str())
        .map(PathBuf::from)
        .ok_or_else(|| format!("the container {name} keeps /app/data in no folder of this server"))?;
    Ok(Found { container: name, version: version.to_string(), compose, dir, image: (*image).to_string(), data })
}

/// The value of a compose file's `image:` line, without quotes.
fn image_of(line: &str) -> Option<&str> {
    let value = line.trim_start().strip_prefix("image:")?.trim();
    Some(value.trim_matches(['"', '\'']))
}

/// `text` with its one Uptime Kuma `image:` line set to the pinned 2.x release; the rest as it was.
fn with_image(text: &str, image: &str) -> String {
    let mut out: String = text
        .lines()
        .map(|line| {
            if image_of(line) == Some(image) {
                let indent = &line[..line.len() - line.trim_start().len()];
                format!("{indent}image: {IMAGE}:{VERSION}\n")
            } else {
                format!("{line}\n")
            }
        })
        .collect();
    if !text.ends_with('\n') {
        out.pop();
    }
    out
}

/// The question, whole: what is there, what a yes does, that it is one way, and the way back.
#[must_use]
pub fn question(found: &Found, backups: bool) -> Question {
    Question::yes_no(
        format!("Uptime Kuma {} in the container {}", found.version, found.container),
        format!("Move it to Uptime Kuma {VERSION}?"),
        format!(
            "Uptime Kuma stays at {}: {ONCE}. `moi doctor --fix` does not ask again; `moi init monitors` does",
            found.version
        ),
    )
    .now(format!(
        "{ONCE}. Uptime Kuma 2 tells again, every {} minutes for a monitor of several things. Its data is in {}, its compose file is {} (`image: {}`)",
        super::RESEND_EVERY / 60,
        found.data.display(),
        found.compose.display(),
        found.image
    ))
    .yes(format!(
        "{}; then moi stops Uptime Kuma, copies {} whole into its archive, keeps the compose file there too, sets `image: {IMAGE}:{VERSION}` in it and starts Uptime Kuma, which then moves its own database to the new form: minutes for a few monitors, hours for many with long histories, and it answers nobody meanwhile. moi waits, signs in and checks that every monitor and notification is there. The move is one way: Uptime Kuma 2's database cannot be opened by 1.x, so the copy in moi's archive is the only way back",
        if backups { "a full backup first" } else { "no backup first, because none is set up on this server (`moi init backup`)" },
        found.data.display()
    ))
    .undo(format!(
        "`moi undo` with the code moi prints when the move is done, one command: it stops Uptime Kuma, puts {} and the compose file back as the archive holds them and starts the old Uptime Kuma; what Uptime Kuma 2 recorded since then is kept beside the copy, not in the old one",
        found.data.display()
    ))
}

/// What the move needs of the run that makes it.
#[allow(missing_debug_implementations)]
pub struct Cx<'a> {
    pub host: &'a Arc<dyn Host>,
    pub config: &'a Arc<Config>,
    pub paths: &'a Paths,
    pub state: &'a StateDir,
    pub db: &'a Db,
    pub masker: &'a crate::redact::Masker,
}

/// How an offer ended.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Offered {
    /// Kuma is 2.x, or its version is not known: nothing to offer.
    Nothing,
    /// Named, with why moi does not move it.
    ByHand(String),
    /// Nobody was asked (no terminal, `--yes`, or a no said before): the line that names the command.
    NotAsked(String),
    /// A dry run: what a yes would do.
    WouldAsk,
    No,
    Moved,
    /// The move stopped; what was changed by then has its undo in the changes.
    Stopped(String),
}

/// Offer the move where Kuma is older than 2.0. `ask`: somebody may be asked (a terminal, and not
/// `--yes`); `again`: a no said before is asked about again (`moi init monitors`).
pub fn offer(cx: &Cx<'_>, version: &str, ask: bool, again: bool, dry_run: bool, out: &mut dyn Write) -> Offered {
    if !before_2(version) {
        return Offered::Nothing;
    }
    let found = match find(cx.host, cx.config, version) {
        Ok(found) => found,
        Err(why) => {
            let line = format!(
                "Uptime Kuma {version}: {ONCE}. moi does not move it to Uptime Kuma 2: {why}. Move it the way it was installed (set its image to {IMAGE}:{VERSION} after a copy of its data), and moi goes on with it as it is"
            );
            let _ = writeln!(out, "{line}");
            return Offered::ByHand(line);
        }
    };
    let asked = question(&found, cx.config.backup.enabled);
    if dry_run {
        let _ = writeln!(
            out,
            "[dry-run] `moi init monitors` would ask, and change nothing before a yes:\n{}\nMove it to Uptime Kuma {VERSION}? [y/N]",
            asked.body(80)
        );
        return Offered::WouldAsk;
    }
    let said_no = cx.db.setting(SAID_NO).as_deref() == Some(version);
    if !ask || !cx.host.at_terminal() || (said_no && !again) {
        let line = format!(
            "Uptime Kuma {version}: {ONCE}. `moi init monitors` at a terminal offers the move to Uptime Kuma {VERSION}"
        );
        let _ = writeln!(out, "{line}");
        return Offered::NotAsked(line);
    }
    match talk::ask_yes_no(cx.host.as_ref(), &asked, false) {
        Some(true) => {}
        Some(false) => {
            cx.db.set_setting(SAID_NO, version);
            return Offered::No;
        }
        None => return Offered::NotAsked(String::new()),
    }
    match make(cx, &found, out) {
        Ok(()) => Offered::Moved,
        Err(why) => {
            let _ = writeln!(out, "The move to Uptime Kuma {VERSION} stopped: {why}");
            Offered::Stopped(why)
        }
    }
}

fn ran(host: &dyn Host, cmd: &Cmd, what: &str) -> Result<(), String> {
    match host.run(cmd) {
        Ok(result) if result.success() => Ok(()),
        Ok(result) => Err(format!("{what}: {}", result.stderr_str().trim())),
        Err(e) => Err(format!("{what}: {e}")),
    }
}

/// The names of what Kuma holds: its monitors and its notifications.
fn held(kuma: &mut Kuma) -> Result<(Vec<String>, Vec<String>), String> {
    let inventory = kuma.inventory()?;
    let mut monitors: Vec<String> = inventory.monitors.into_iter().map(|m| m.name).collect();
    let mut notifications: Vec<String> = inventory.notifications.into_iter().map(|(_, name)| name).collect();
    monitors.sort();
    notifications.sort();
    Ok((monitors, notifications))
}

/// The move, after the yes. Up to the copy nothing is changed; from the new image on, the change is
/// kept with the one command that puts everything back.
fn make(cx: &Cx<'_>, found: &Found, out: &mut dyn Write) -> Result<(), String> {
    let host = cx.host.as_ref();
    let before = held(&mut super::connect(cx.host, cx.config).map_err(|e| e.to_string())?)?;

    // 1. a full backup, where there are backups
    if cx.config.backup.enabled {
        let task = crate::ui::current().task("backing up before the move").explain("a full backup, as every night's");
        let report = crate::backup::run::run(cx.host, cx.config, cx.paths, cx.state, cx.db, cx.masker, &mut |_| {});
        let failed = match &report {
            Ok(report) if report.ok => None,
            Ok(report) => Some(report.error.clone().unwrap_or_else(|| "it did not finish".to_string())),
            Err(e) => Some(e.to_string()),
        };
        task.end(failed.is_none(), failed.as_deref().unwrap_or_default());
        if let Some(why) = failed {
            return Err(format!("the backup before it failed ({why}); nothing of Uptime Kuma was changed"));
        }
    }

    // 2. Kuma stopped, so that the copy holds a database nobody writes to
    let compose = |what: &[&str]| {
        Cmd::new("docker").args(["compose", "--project-directory", found.dir.as_str()]).args(what.iter().copied())
    };
    ran(host, &compose(&["stop"]).timeout(Duration::from_secs(120)), "Uptime Kuma could not be stopped")?;
    let started_again = |why: String| {
        let _ = host.run(&compose(&["up", "-d"]).timeout(Duration::from_secs(600)));
        format!("{why}; Uptime Kuma {} was started again, unchanged", found.version)
    };

    // 3. its data, whole, in the archive
    let archive = crate::undo::archive(host, cx.paths);
    let stamp = crate::host::format_rfc3339(host.now()).replace(':', "");
    let kept = archive.join("kuma").join(&stamp);
    let packed = kept.join("data.tar.gz");
    host.create_dir_all(&kept, 0o700).map_err(|e| started_again(format!("cannot make {}: {e}", kept.display())))?;
    let relative = found.data.strip_prefix("/").unwrap_or(&found.data).display().to_string();
    let task = crate::ui::current()
        .task("copying Uptime Kuma's data into moi's archive")
        .explain("the only way back from the move, so it is made before anything changes");
    let pack = Cmd::new("tar")
        .args(["-czf", packed.display().to_string().as_str(), "-C", "/", relative.as_str()])
        .timeout(Duration::from_secs(3600));
    let copied = ran(host, &pack, "the copy of its data could not be made");
    task.end(copied.is_ok(), copied.as_ref().err().map_or("", String::as_str));
    if let Err(why) = copied {
        let _ = host.remove_file(&packed);
        return Err(started_again(why));
    }

    // 4. the compose file kept, and the new image in it
    let text = host.read_to_string(&found.compose).map_err(|e| started_again(e.to_string()))?;
    let file = crate::undo::copied(host, &archive, &found.compose);
    let mode = host.metadata(&found.compose).map_or(0o644, |m| m.mode & 0o7777);
    host.write(&found.compose, with_image(&text, &found.image).as_bytes(), mode)
        .map_err(|e| started_again(format!("cannot write {}: {e}", found.compose.display())))?;
    let aside = kept.join("data-of-kuma-2");
    let undo = crate::undo::command(crate::undo::Action::all(vec![
        crate::undo::Action::ComposeStopped { dir: found.dir.clone() },
        crate::undo::Action::Moved { now: found.data.display().to_string(), was: aside.display().to_string() },
        crate::undo::Action::Unpack { archive: packed.display().to_string() },
        file,
        crate::undo::Action::Compose { dir: found.dir.clone() },
    ]));
    talk::changed(
        host,
        Change::new(
            Place::Kuma,
            format!("Uptime Kuma in the container {}", found.container),
            "you said yes to the move: Uptime Kuma 2 tells again of a monitor that stays down",
        )
        .before(format!("{} (`image: {}` in {})", found.version, found.image, found.compose.display()))
        .after(format!("`image: {IMAGE}:{VERSION}`, and its database moved to the new form by Uptime Kuma itself"))
        .copy(packed.display().to_string())
        .undo(undo.clone()),
    );

    // 5. started, and waited for: Kuma answers nobody while it moves its database
    let pull =
        ran(host, &compose(&["up", "-d"]).timeout(Duration::from_secs(1800)), "Uptime Kuma 2 could not be started");
    if let Err(why) = pull {
        return Err(format!("{why}. {undo}"));
    }
    let size = host.metadata(&found.data.join("kuma.db")).map_or(0, |m| m.size);
    let task = crate::ui::current()
        .task("waiting for Uptime Kuma 2 to move its database")
        .explain("Uptime Kuma rewrites its whole history once and answers nobody until it is done; it cannot be hurried and must not be stopped")
        // Kuma's guide: about 7 minutes for 20 monitors with 90 days of history; here by the
        // database's size, a minute for each 20 MB and never under two
        .expect(Duration::from_secs((size / (20 << 20)).max(2) * 60));
    let mut waited = Duration::ZERO;
    let mut kuma = loop {
        match super::connect(cx.host, cx.config) {
            Ok(kuma) => break kuma,
            Err(_) if waited < LIMIT => {
                host.sleep(LOOK_EVERY);
                waited += LOOK_EVERY;
            }
            Err(e) => {
                let why = format!("Uptime Kuma 2 does not answer after {} hours ({e})", LIMIT.as_secs() / 3600);
                task.end(false, &why);
                return Err(format!(
                    "{why}. If `docker logs {}` shows it still at work, leave it: `moi monitors list` works once it is done. To go back: {undo}",
                    found.container
                ));
            }
        }
    };
    task.end(true, "");

    // 6. everything is there
    let after = held(&mut kuma)?;
    let missing = |had: &[String], has: &[String]| -> Vec<String> {
        had.iter().filter(|name| !has.contains(name)).cloned().collect()
    };
    let (monitors, notifications) = (missing(&before.0, &after.0), missing(&before.1, &after.1));
    if !monitors.is_empty() || !notifications.is_empty() {
        let mut gone = Vec::new();
        if !monitors.is_empty() {
            gone.push(format!("the monitors {}", monitors.join(", ")));
        }
        if !notifications.is_empty() {
            gone.push(format!("the notifications {}", notifications.join(", ")));
        }
        return Err(format!(
            "Uptime Kuma {} runs, and {} are not in it any more. To go back: {undo}",
            kuma.version,
            gone.join(" and ")
        ));
    }
    cx.db.unset_setting(SAID_NO);
    let _ = writeln!(
        out,
        "Uptime Kuma {} runs with all {} monitors and {} notifications. {}. The copy of the old one is {}",
        kuma.version,
        after.0.len(),
        after.1.len(),
        alerts(&kuma.version),
        packed.display()
    );
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_image_line_is_set_and_nothing_else() {
        let text = "services:\n  kuma:\n    image: \"louislam/uptime-kuma:1\" \n    restart: always\n";
        let image = text.lines().find_map(image_of).unwrap_or_default();
        assert_eq!(image, "louislam/uptime-kuma:1");
        assert_eq!(
            with_image(text, image),
            format!("services:\n  kuma:\n    image: {IMAGE}:{VERSION}\n    restart: always\n")
        );
        assert!(before_2("1.23.17") && !before_2("2.5.13") && !before_2(""));
    }
}
