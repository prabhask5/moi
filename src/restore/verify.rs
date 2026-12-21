//! `moi verify`: is everything that should run, running? What "should" means is the *expectations* —
//! what the last snapshot saw (and, after a rebuild, what the old server's last snapshot saw) — kept in
//! `expect.json` so that a reboot is judged against the machine as it was before it.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

/// A failed unit that is no reason to doubt the rebuild: Ubuntu's job that fetches news for the login
/// message, which moi's screen at login switches off (`screen::login::NEWS_TIMER`).
const HARMLESS: &str = "motd-news.service";

use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::checks::{self, Mode, Status};
use crate::config::Config;
use crate::docker::Docker;
use crate::error::Error;
use crate::host::{Cmd, Host};
use crate::state::StateDir;
use crate::state::db::Db;

/// What should be there.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expect {
    /// Containers that were running (swarm tasks are their service's business).
    pub containers: Vec<String>,
    /// Swarm services and how many replicas each wanted.
    pub services: Vec<(String, u64)>,
    /// `tcp 22`: listening ports below the ephemeral range.
    pub ports: Vec<String>,
    /// Mount points of real filesystems.
    pub mounts: Vec<String>,
    /// systemd services that were running.
    pub units: Vec<String>,
    /// Timers that were enabled.
    pub timers: Vec<String>,
    /// Users who had a crontab, and files in `/etc/cron.d`.
    pub cron: Vec<String>,
}

fn lines(host: &dyn Host, path: PathBuf) -> Vec<String> {
    host.read_to_string(&path)
        .unwrap_or_default()
        .lines()
        .map(str::to_string)
        .filter(|l| !l.trim().is_empty())
        .collect()
}

/// `tcp 0.0.0.0:22 …` → `tcp 22`, unless the port is in the range the kernel hands out by itself.
fn port(line: &str) -> Option<String> {
    let mut words = line.split_whitespace();
    let (proto, address) = (words.next()?, words.next()?);
    let port: u32 = address.rsplit(':').next()?.parse().ok()?;
    (port < 32768).then(|| format!("{proto} {port}"))
}

impl Expect {
    pub fn path(state: &StateDir) -> PathBuf {
        state.root().join("expect.json")
    }

    /// What a state directory's snapshot saw.
    pub fn from_state(host: &dyn Host, state: &StateDir) -> Self {
        let (snapshot, volatile) = (state.snapshot(), state.volatile());
        let services: Vec<(String, u64)> = lines(host, volatile.join("service-ls.tsv"))
            .iter()
            .filter_map(|l| {
                let mut cells = l.split('\t');
                Some((cells.next()?.to_string(), cells.next()?.parse().ok()?))
            })
            .collect();
        // a task container is `<service>.<slot>.<task id>`: it comes back under another name
        let task = |name: &str| services.iter().any(|(service, _)| name.starts_with(&format!("{service}.")));
        let containers = lines(host, volatile.join("docker-ps.tsv"))
            .iter()
            .filter_map(|l| {
                let mut cells = l.split('\t');
                let (name, state) = (cells.next()?, cells.next()?);
                (state == "running" && !task(name)).then(|| name.to_string())
            })
            .collect();
        let ports: BTreeSet<String> =
            lines(host, volatile.join("listening.txt")).iter().filter_map(|l| port(l)).collect();
        let real = |l: &String| {
            let mut words = l.split_whitespace();
            let (target, fstype) = (words.next()?, words.nth(1)?);
            (!["tmpfs", "overlay", "squashfs", "proc", "sysfs", "devtmpfs"].contains(&fstype))
                .then(|| target.to_string())
        };
        let mut cron: Vec<String> = host
            .read_dir(&snapshot.join("cron"))
            .unwrap_or_default()
            .iter()
            .filter_map(|f| {
                f.strip_prefix("user-")
                    .and_then(|u| u.strip_suffix(".crontab"))
                    .map(|user| format!("crontab of {user}"))
            })
            .collect();
        cron.extend(
            host.read_dir(&snapshot.join("files/etc/cron.d"))
                .unwrap_or_default()
                .into_iter()
                .map(|f| format!("/etc/cron.d/{f}")),
        );
        // Only what boot starts is held to running: a service that the bus or a socket starts on demand
        // (packagekit, ssh behind ssh.socket) stops again when idle and is not missing then.
        let started_at_boot: BTreeSet<String> = lines(host, snapshot.join("systemd/enabled-units.txt"))
            .iter()
            .filter_map(|l| l.split_whitespace().next().map(str::to_string))
            .collect();
        Self {
            containers,
            services,
            ports: ports.into_iter().collect(),
            mounts: lines(host, snapshot.join("storage/mounts.txt")).iter().filter_map(real).collect(),
            units: lines(host, volatile.join("running-services.txt"))
                .iter()
                .filter_map(|l| l.split_whitespace().next().map(str::to_string))
                .filter(|unit| started_at_boot.contains(unit))
                .collect(),
            timers: lines(host, snapshot.join("cron/enabled-timers.txt"))
                .iter()
                .filter_map(|l| l.split_whitespace().next().map(str::to_string))
                .collect(),
            cron,
        }
    }

    /// What this machine is held to by the snapshot in `state`: all of it when the snapshot was taken
    /// on this system, and [`Expect::on_another_system`] while it is still the one a rebuild
    /// brought from another system (until the first snapshot here replaces it).
    #[must_use]
    pub fn for_here(host: &dyn Host, state: &StateDir) -> Self {
        let all = Self::from_state(host, state);
        let old = host.read_to_string(&state.snapshot().join("meta/os-release")).unwrap_or_default();
        let system = crate::system::detect(host);
        match system.crossing(&crate::system::release_of(&old)) {
            Some(_) => all.on_another_system(host, state, &system),
            None => all,
        }
    }

    /// The same, for a machine that runs another system than the one the snapshot was taken on
    /// (ARCHITECTURE.md § Rebuilding on another system). What the old system itself ran is
    /// not owed here: its services, its ports and its own mounts belong to its packages, which are
    /// listed and not installed. What is held to: the containers and swarm services, the ports that
    /// Docker and sshd listened on, the mounts that are not the system's own, the units and timers
    /// whose files the owner wrote (and Docker, moi, and cron and sshd under their names here), and
    /// the cron jobs.
    #[must_use]
    pub fn on_another_system(mut self, host: &dyn Host, state: &StateDir, system: &crate::system::System) -> Self {
        let (snapshot, volatile) = (state.snapshot(), state.volatile());
        let own = |unit: &str| host.exists(&snapshot.join("files/etc/systemd/system").join(unit));
        let here = |unit: &String| match crate::system::Service::of(unit) {
            Some(service) => system.unit(host, service).map(str::to_string),
            None => (own(unit) || ["docker.service", "moi.service"].contains(&unit.as_str())).then(|| unit.clone()),
        };
        self.units = self.units.iter().filter_map(here).collect();
        self.timers.retain(|timer| own(timer));
        let kept: BTreeSet<String> = lines(host, volatile.join("listening.txt"))
            .iter()
            .filter(|l| ["docker-proxy", "dockerd", "sshd"].iter().any(|process| l.contains(process)))
            .filter_map(|l| port(l))
            .collect();
        self.ports.retain(|port| kept.contains(port));
        self.mounts.retain(|mount| {
            mount != "/"
                && !["/boot", "/efi", "/snap", "/var/lib/snapd"].iter().any(|own| Path::new(mount).starts_with(own))
        });
        self
    }

    pub fn load(host: &dyn Host, state: &StateDir) -> Option<Self> {
        serde_json::from_slice(&host.read(&Self::path(state)).ok()?).ok()
    }

    pub fn save(&self, host: &dyn Host, state: &StateDir) -> std::io::Result<()> {
        host.write(
            &Self::path(state),
            format!("{}\n", serde_json::to_string_pretty(self).unwrap_or_default()).as_bytes(),
            0o600,
        )
    }
}

const PENDING: &str = "verify.pending_boot";

/// The boot a verification is still owed for, if any.
pub fn pending(db: &Db) -> Option<String> {
    db.conn().query_row("SELECT value FROM settings WHERE key = ?1", [PENDING], |r| r.get(0)).ok()
}

/// Note that this boot must be verified (expectations are frozen until it has been).
pub fn expect_verification(db: &Db, boot: &str) {
    let _ = db.conn().execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (PENDING, boot),
    );
}

pub fn verified(db: &Db) {
    let _ = db.conn().execute("DELETE FROM settings WHERE key = ?1", [PENDING]);
    settled(db);
}

/// When this boot's settling began: from the daemon's first start after the boot until the boot is
/// verified or [`SETTLE`] has passed (4AH of QA pass 4: checks run a minute after a boot pushed "down"
/// while everything was still starting).
const SETTLING: &str = "boot.settling";

/// How long a boot may take to bring back what ran before it, at most.
pub const SETTLE: i64 = 600;

/// The daemon's first start after a boot: settling begins.
pub fn start_settling(db: &Db, now: i64) {
    db.set_setting(SETTLING, &now.to_string());
    db.unset_setting(LOOK);
}

/// What the last look at a boot that still settles found: how much is back, and what is not yet.
const LOOK: &str = "verify.starting";

/// A look while the boot settles (6V of QA pass 6): what moi's screen and `moi status` say with
/// "starting after a reboot".
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Look {
    pub back: usize,
    pub total: usize,
    pub still: Vec<String>,
}

impl Look {
    /// `25 of 26 back; still starting: sites: 3 not answering`.
    pub fn sentence(&self) -> String {
        if self.still.is_empty() {
            format!("{} of {} back", self.back, self.total)
        } else {
            format!("{} of {} back; still starting: {}", self.back, self.total, self.still.join("; "))
        }
    }
}

/// Keep what a verification found while the boot settles, for [`starting_look`].
pub fn looked(db: &Db, items: &[Item]) {
    let still: Vec<String> = items.iter().filter(|i| !i.ok).map(|i| i.what.clone()).collect();
    let look = Look { back: items.len() - still.len(), total: items.len(), still };
    db.set_setting(LOOK, &serde_json::to_string(&look).unwrap_or_default());
}

/// While the boot settles: since when, and the last look at it, where there was one.
pub fn starting_look(host: &dyn Host, db: &Db) -> Option<(i64, Option<Look>)> {
    let elapsed = settling(host, db)?;
    let look = db.setting(LOOK).and_then(|text| serde_json::from_str(&text).ok());
    Some((crate::host::unix_seconds(host.now()) - elapsed, look))
}

/// `starting after a reboot (2m 5s): 25 of 26 back; still starting: …`, while the boot settles.
pub fn starting_line(host: &dyn Host, db: &Db) -> Option<String> {
    let (since, look) = starting_look(host, db)?;
    let said = starting(crate::host::unix_seconds(host.now()) - since);
    Some(match look {
        Some(look) => format!("{said}: {}", look.sentence()),
        None => said,
    })
}

/// Seconds since the boot began settling, while it still does: a boot not yet verified, within
/// [`SETTLE`]. `None` once it is verified, or the time is up.
pub fn settling(host: &dyn Host, db: &Db) -> Option<i64> {
    pending(db)?;
    let since: i64 = db.setting(SETTLING)?.parse().ok()?;
    let elapsed = crate::host::unix_seconds(host.now()) - since;
    (0..SETTLE).contains(&elapsed).then_some(elapsed)
}

/// What a check, the screen and `moi status` say while the boot settles.
pub fn starting(elapsed: i64) -> String {
    format!("starting after a reboot ({})", crate::screen::draw::took(u64::try_from(elapsed).unwrap_or(0) * 1000))
}

/// The boot is verified: settling is over.
fn settled(db: &Db) {
    db.unset_setting(SETTLING);
    db.unset_setting(LOOK);
}

const RESULT: &str = "verify.result";

/// How the last verification went.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Verified {
    pub at: i64,
    pub total: usize,
    /// What was missing.
    pub failed: Vec<String>,
}

/// A verification with no boot to judge (the owner's `moi verify`, the daemon's look again). One
/// that fails does not replace the boot's record (4B of QA pass 4: `moi verify` a minute after a
/// boot made "not back since the last boot" with what was still starting): only what the record
/// lists and holds no longer is taken off it. One that passes is the verdict, and replaces the
/// record whole, with its time and its count (6B of QA pass 6: "25 of 26 checks" of a boot days ago
/// stood beside a `moi verify` that passed 26 of 26). Nothing recorded, nothing is made.
pub fn clear_what_holds_no_longer(host: &dyn Host, db: &Db, items: &[Item]) {
    let Some(mut boot) = last(db) else { return };
    if items.iter().all(|i| i.ok) {
        record(host, db, items);
        return;
    }
    let failing: Vec<&str> = items.iter().filter(|i| !i.ok).map(|i| i.what.as_str()).collect();
    let before = boot.failed.len();
    boot.failed.retain(|what| failing.contains(&what.as_str()));
    if boot.failed.len() == before {
        return;
    }
    let message = Path::new(crate::screen::login::MESSAGE);
    if boot.failed.is_empty() && host.read_to_string(message).is_ok_and(|text| text.contains("FAILED")) {
        let _ = host.remove_file(message);
    }
    // on the record as it stands now: the daemon's verification of a boot may have written a new one
    // since it was read above, and what that lists is taken off by the same rule
    db.change_setting(RESULT, |text| {
        let mut boot: Verified = serde_json::from_str(text?).ok()?;
        boot.failed.retain(|what| failing.contains(&what.as_str()));
        Some(serde_json::to_string(&boot).unwrap_or_default())
    });
}

/// Remember how a verification went, for moi's screen. The login message of an earlier one that failed
/// goes when this one did not.
pub fn record(host: &dyn Host, db: &Db, items: &[Item]) {
    let failed: Vec<String> = items.iter().filter(|i| !i.ok).map(|i| i.what.clone()).collect();
    let message = Path::new(crate::screen::login::MESSAGE);
    if failed.is_empty() && host.read_to_string(message).is_ok_and(|text| text.contains("FAILED")) {
        let _ = host.remove_file(message);
    }
    let result = Verified { at: crate::host::unix_seconds(host.now()), total: items.len(), failed };
    let _ = db.conn().execute(
        "INSERT INTO settings (key, value) VALUES (?1, ?2) ON CONFLICT(key) DO UPDATE SET value = excluded.value",
        (RESULT, serde_json::to_string(&result).unwrap_or_default()),
    );
}

/// How the last verification went, if there was one.
pub fn last(db: &Db) -> Option<Verified> {
    let text: String = db.conn().query_row("SELECT value FROM settings WHERE key = ?1", [RESULT], |r| r.get(0)).ok()?;
    serde_json::from_str(&text).ok()
}

/// After a snapshot: what it saw becomes what is expected — unless a boot still has to be verified
/// against what was there before it (a container that did not come back up must not vanish from the
/// expectations just because a snapshot ran first).
pub fn refresh(host: &dyn Host, state: &StateDir, db: &Db) {
    if pending(db).is_none() {
        let _ = Expect::for_here(host, state).save(host, state);
    }
}

/// One line of the checklist.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    pub ok: bool,
    pub what: String,
    /// What to do about it, when it is not ok.
    pub hint: String,
    /// Not there, while the boot still settles: it may be starting, and is no failure yet (6V of QA
    /// pass 6). Said only then.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub starting: bool,
}

impl Item {
    /// Not there, and no longer something a boot may still be bringing back.
    #[must_use]
    pub fn failed(&self) -> bool {
        !self.ok && !self.starting
    }
}

fn good(what: impl Into<String>) -> Item {
    Item { ok: true, what: what.into(), hint: String::new(), starting: false }
}

fn bad(what: impl Into<String>, hint: impl Into<String>) -> Item {
    Item { ok: false, what: what.into(), hint: hint.into(), starting: false }
}

/// Group a list of missing things into one item, or say that none is missing. `<name>` in the hint
/// becomes the missing thing itself (what comes before ` (`), so that each hint is a command to type.
fn all_present(what: &str, total: usize, missing: Vec<String>, hint: &str) -> Vec<Item> {
    if missing.is_empty() {
        return vec![good(format!("{what}: all {total}"))];
    }
    missing
        .into_iter()
        .map(|m| {
            let name = m.split(" (").next().unwrap_or(&m).to_string();
            bad(format!("{what}: {m}"), hint.replace("<name>", &name))
        })
        .collect()
}

fn tool(host: &dyn Host, program: &str, args: &[&str]) -> Option<String> {
    host.run(&Cmd::new(program).args(args.iter().copied()).timeout(Duration::from_secs(30)))
        .ok()
        .map(|out| out.stdout_str().into_owned())
}

/// Which of these units systemd knows and no other unit starts: enabled only under another name, the
/// one the bus starts it by (NetworkManager-dispatcher), so it runs when called and stops when idle.
/// A unit that is not there, is masked, or that systemd says nothing about is not among them.
fn started_on_demand(host: &dyn Host, units: &[String]) -> BTreeSet<String> {
    if units.is_empty() {
        return BTreeSet::new();
    }
    let mut args = vec!["show", "-p", "Id", "-p", "LoadState", "-p", "WantedBy", "-p", "RequiredBy"];
    args.extend(units.iter().map(String::as_str));
    let shown = tool(host, "systemctl", &args).unwrap_or_default();
    shown
        .split("\n\n")
        .filter_map(|block| {
            let value = |key: &str| block.lines().find_map(|l| l.strip_prefix(key)).map(str::trim);
            let nothing_starts_it = value("WantedBy=") == Some("") && value("RequiredBy=") == Some("");
            (value("LoadState=") == Some("loaded") && nothing_starts_it).then(|| value("Id=").map(str::to_string))?
        })
        .filter(|id| units.contains(id))
        .collect()
}

/// Compare the machine with the expectations and with what the configuration promises.
pub fn verify(
    host: &Arc<dyn Host>,
    config: &Arc<Config>,
    paths: &crate::config::Paths,
    state: &StateDir,
    db: &Db,
) -> Result<Vec<Item>, Error> {
    let h = host.as_ref();
    let expect = Expect::load(h, state).unwrap_or_else(|| Expect::for_here(h, state));
    let mut items = Vec::new();
    let docker = Docker::new(Arc::clone(host));

    // ---- containers and swarm services
    if !expect.containers.is_empty() || !expect.services.is_empty() {
        let running: BTreeSet<String> = docker
            .containers(false)
            .unwrap_or_default()
            .iter()
            .flat_map(|c| {
                c["Names"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(Value::as_str)
                    .map(|n| n.trim_start_matches('/').to_string())
                    .collect::<Vec<_>>()
            })
            .collect();
        let missing = expect.containers.iter().filter(|c| !running.contains(*c)).cloned().collect();
        items.extend(all_present(
            "containers running",
            expect.containers.len(),
            missing,
            "on this server: sudo docker logs <name> says why it stopped; sudo docker start <name> starts it again",
        ));
        let services = docker.services_status().unwrap_or_default();
        let short: Vec<String> = expect
            .services
            .iter()
            .filter_map(|(name, wanted)| {
                let now = services
                    .iter()
                    .find(|s| s["Spec"]["Name"] == name.as_str())
                    .map(|s| s["ServiceStatus"]["RunningTasks"].as_u64().unwrap_or(0));
                match now {
                    Some(running) if running >= *wanted => None,
                    Some(running) => Some(format!("{name} ({running}/{wanted})")),
                    None => Some(format!("{name} (gone)")),
                }
            })
            .collect();
        if !expect.services.is_empty() {
            items.extend(all_present(
                "swarm services at their replicas",
                expect.services.len(),
                short,
                "on this server: sudo docker service ps <name> --no-trunc says why its tasks do not run",
            ));
        }
    }
    // ---- stacks stopped before the boot that came back with it (NN of QA pass 3): moi does not bring
    // them up, but a restart policy of `always` does
    for dir in crate::boot::came_back(host, db) {
        items.push(bad(
            format!("{dir} came back with the reboot: it was stopped before"),
            format!("`moi boot remove {dir}` stops it and keeps it stopped across a reboot; `moi boot add {dir}` brings it back"),
        ));
    }
    // ---- listening ports
    if !expect.ports.is_empty() {
        // `ss` prints: protocol, state, queues, local address, peer, process
        let now: BTreeSet<String> = tool(h, "ss", &["-tulpnH"])
            .unwrap_or_default()
            .lines()
            .filter_map(|l| {
                let fields: Vec<&str> = l.split_whitespace().collect();
                port(&format!("{} {}", fields.first()?, fields.get(4)?))
            })
            .collect();
        let missing = expect.ports.iter().filter(|p| !now.contains(*p)).cloned().collect();
        items.extend(all_present(
            "listening ports",
            expect.ports.len(),
            missing,
            "nothing listens there: on this server, sudo ss -tulpn shows what listens; the container or unit that served it is down",
        ));
    }
    // ---- mounts
    let mounted = crate::snapshot::mounts(h);
    // an expect.json from an older moi may name mounts of a virtual machine that was awake then
    let expected: Vec<&String> = expect.mounts.iter().filter(|m| !crate::snapshot::of_a_running_instance(m)).collect();
    let missing =
        expected.iter().filter(|m| !mounted.iter().any(|now| now.target == ***m)).map(|m| (*m).clone()).collect();
    items.extend(all_present(
        "mounts",
        expected.len(),
        missing,
        "on this server: sudo mount <name>; if it says the device is not there, the disk is not attached or /etc/fstab names another",
    ));
    for mount in &config.checks.storage.writable {
        let probe = Path::new(mount).join(".moi-verify");
        let writable = h.write(&probe, b"", 0o600).is_ok();
        let _ = h.remove_file(&probe);
        items.push(if writable {
            good(format!("{mount} is writable"))
        } else {
            bad(
                format!("{mount} is not writable"),
                format!("on this server: findmnt {mount} says how it is mounted, sudo dmesg | tail why"),
            )
        });
    }
    // ---- systemd
    let running = tool(
        h,
        "systemctl",
        &["list-units", "--type=service", "--state=running", "--no-legend", "--no-pager", "--plain"],
    );
    if let Some(running) = &running {
        let now: BTreeSet<&str> = running.lines().filter_map(|l| l.split_whitespace().next()).collect();
        // a service whose unit has another name on this system (ssh and sshd, cron and crond) runs
        // when any of its names does
        let runs = |unit: &str| {
            now.contains(unit)
                || crate::system::Service::of(unit).is_some_and(|s| s.units().iter().any(|name| now.contains(name)))
        };
        let mut missing: Vec<String> = expect.units.iter().filter(|u| !runs(u.as_str())).cloned().collect();
        let on_demand = started_on_demand(h, &missing);
        missing.retain(|unit| !on_demand.contains(unit));
        items.extend(all_present(
            "services running",
            expect.units.len(),
            missing,
            "on this server: sudo systemctl status <name> says why; sudo journalctl -u <name> -b shows its log",
        ));
    }
    if let Some(timers) =
        tool(h, "systemctl", &["list-unit-files", "--type=timer", "--state=enabled", "--no-legend", "--no-pager"])
    {
        let now: BTreeSet<&str> = timers.lines().filter_map(|l| l.split_whitespace().next()).collect();
        let missing = expect.timers.iter().filter(|t| !now.contains(t.as_str())).cloned().collect();
        items.extend(all_present(
            "timers enabled",
            expect.timers.len(),
            missing,
            "on this server: sudo systemctl enable --now <name>",
        ));
    }
    if let Some(failed) = tool(h, "systemctl", &["list-units", "--failed", "--no-legend", "--no-pager", "--plain"]) {
        let all: Vec<&str> = failed.lines().filter_map(|l| l.split_whitespace().next()).collect();
        // Ubuntu's news for the login message: moi's screen at login replaces it, and its failure
        // (no network yet, its server away) harms nothing
        let (harmless, units): (Vec<&str>, Vec<&str>) = all.into_iter().partition(|u| *u == HARMLESS);
        let also = if harmless.is_empty() {
            String::new()
        } else {
            format!(
                " ({HARMLESS} failed: Ubuntu's news for the login message, which moi's screen at login replaces; harmless)"
            )
        };
        items.push(if units.is_empty() {
            good(format!("no failed units{also}"))
        } else {
            bad(
                format!("failed units: {}{also}", units.join(", ")),
                format!(
                    "on this server: {}",
                    units.iter().map(|unit| format!("sudo systemctl status {unit}")).collect::<Vec<_>>().join("; ")
                ),
            )
        });
    }
    // ---- cron
    let missing = expect
        .cron
        .iter()
        .filter(|entry| match entry.strip_prefix("crontab of ") {
            Some(user) => !crate::snapshot::cron::CRONTABS.iter().any(|dir| h.exists(&Path::new(dir).join(user))),
            None => !h.exists(Path::new(entry)),
        })
        .cloned()
        .collect();
    items.extend(all_present(
        "cron entries",
        expect.cron.len(),
        missing,
        "restore it from the state directory (snapshot/cron, snapshot/files/etc/cron.d)",
    ));
    // ---- the daemon and its schedules
    match crate::daemon::ask(h, &serde_json::json!({ "cmd": "status" })) {
        Some(status) => items
            .push(good(format!("the moi daemon is running ({} jobs)", status["jobs"].as_array().map_or(0, Vec::len)))),
        None => {
            items.push(bad("the moi daemon is not running", "`moi doctor --fix` starts it, then `moi verify` again"))
        }
    }
    // ---- firewall
    let charge = crate::firewall::ports::in_charge(h, Some(config));
    if charge.theirs() {
        // a firewall of the system's own: moi's rules are not applied next to it; what moi opened
        // in it must still be in force
        let standing = crate::firewall::ports::look(host, config, state);
        let closed: Vec<(String, String)> = crate::firewall::ports::ports(host, config, state, false)
            .map(|ports| {
                let gone = |opened: &&crate::firewall::ports::Opened| !ports.in_force(&opened.port).unwrap_or(true);
                standing.opened.iter().filter(gone).map(|opened| (opened.port.what(), again(opened))).collect()
            })
            .unwrap_or_default();
        items.push(match &standing.problem {
            Some(why) => bad(format!("firewall: {why}"), "moi firewall status"),
            None if !closed.is_empty() => bad(
                format!(
                    "firewall: {} no longer lets in what moi opened: {}",
                    charge.name(),
                    closed.iter().map(|(what, _)| what.as_str()).collect::<Vec<_>>().join(", ")
                ),
                {
                    let mut commands: Vec<&str> = closed.iter().map(|(_, command)| command.as_str()).collect();
                    commands.dedup();
                    format!("on this server: {}", commands.join("; "))
                },
            ),
            None => good(format!("firewall: {}", standing.phrase())),
        });
    } else if config.firewall.manage {
        for family in crate::firewall::Family::ALL {
            let now = crate::firewall::state(h, config, db, family)?;
            let name = family.name();
            items.push(match now {
                crate::firewall::State::InSync => {
                    good(format!("firewall ({name}): the managed chains are what moi applied"))
                }
                crate::firewall::State::Unavailable => {
                    good(format!("firewall ({name}): not available on this machine"))
                }
                other => {
                    bad(format!("firewall ({name}): {}", other.describe()), "moi firewall diff; moi firewall apply")
                }
            });
        }
    }
    let required = &config.checks.edge.firewall_required;
    if config.checks.edge.enabled && !required.is_empty() {
        let rules = tool(h, "iptables", &["-S", "DOCKER-USER"]).unwrap_or_default();
        let missing: Vec<String> = required.iter().filter(|text| !rules.contains(text.as_str())).cloned().collect();
        items.extend(all_present(
            "required firewall rules",
            required.len(),
            missing,
            "iptables -S DOCKER-USER; moi firewall apply",
        ));
    }
    // rules that name a Docker bridge that is gone: its network was recreated and the rule matches nothing
    if let (Some(rules), Some(links)) = (tool(h, "iptables-save", &[]), tool(h, "ip", &["-o", "link", "show"])) {
        let bridges: BTreeSet<&str> = rules
            .split(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
            .filter(|w| w.len() == 15 && w.starts_with("br-") && w[3..].chars().all(|c| c.is_ascii_hexdigit()))
            .collect();
        let present = |bridge: &str| {
            links.lines().any(|l| l.split(':').nth(1).is_some_and(|n| n.trim().split('@').next() == Some(bridge)))
        };
        let missing: Vec<String> = bridges.iter().filter(|b| !present(b)).map(|b| (*b).to_string()).collect();
        items.extend(all_present(
            "firewall rules name bridges that exist",
            bridges.len(),
            missing,
            "a Docker network was recreated: write the rule for its new bridge (docker network ls; moi firewall diff)",
        ));
    }
    // container networks that must reach a service, each from a throwaway container on it
    for reach in &config.boot.reach {
        let port = reach.port.to_string();
        let probe = Cmd::new("docker")
            .args(["run", "--rm", "--network", &reach.network, &reach.image, "nc", "-z", "-w", "3", &reach.host, &port])
            .timeout(Duration::from_secs(120));
        items.push(match h.run(&probe) {
            Ok(out) if out.status == 0 => good(format!("reach: {}", reach.name)),
            Ok(_) => bad(
                format!("reach: {} ({}:{} from {})", reach.name, reach.host, reach.port, reach.network),
                format!("docker network inspect {}; is {} up and on that network?", reach.network, reach.host),
            ),
            Err(e) => bad(format!("reach: {}: docker cannot run the probe: {e}", reach.name), "is Docker running?"),
        });
    }
    // ---- moi's own checks, and whether Kuma takes their results
    let all = checks::enabled(config);
    let mut pushes = (0, Vec::new());
    for check in &all {
        let mut result = checks::run(host, config, db, check, Mode::Dry)?;
        items.push(match result.status {
            Status::Up => good(format!("check {}: {}", result.name, result.message)),
            Status::Down => {
                bad(format!("check {}: {}", result.name, result.message), format!("moi check {}", result.name))
            }
        });
        if result.monitor.is_some() && config.monitors.kuma.enabled {
            result.pushed = Some(checks::push(host, config, db, &result));
            match result.pushed.as_deref() {
                Some("ok") => pushes.0 += 1,
                Some(why) => pushes.1.push(format!("{}: {why}", result.name)),
                None => {}
            }
        }
    }
    if pushes.0 + pushes.1.len() > 0 {
        items.push(if pushes.1.is_empty() {
            good(format!("Uptime Kuma accepted {} results", pushes.0))
        } else {
            bad(
                format!("Uptime Kuma did not take every result: {}", pushes.1.join("; ")),
                "moi monitors sync --dry-run; is Kuma up?",
            )
        });
    }
    if config.monitors.healthchecks.expect_watchdog {
        let watchdog = crate::monitors::local_inventory(h, config, &docker)
            .ok()
            .is_some_and(|inventory| inventory.monitors.iter().any(|m| m.is_watchdog() && m.active));
        items.push(if watchdog {
            good("the healthchecks.io watchdog monitor is active")
        } else {
            bad(
                "no active healthchecks.io watchdog monitor",
                "in Uptime Kuma: resume or recreate the monitor that pings hc-ping.com",
            )
        });
    }
    // ---- backups could run
    let backup = &config.backup;
    if backup.enabled {
        if let Some(mount) = &backup.require_mount {
            let there = mounted.iter().any(|m| m.target == *mount);
            items.push(if there {
                good(format!("backups: {mount} is mounted"))
            } else {
                bad(format!("backups: {mount} is not mounted"), "the next backup would refuse to run")
            });
        }
        if backup.offsite.enabled {
            let reachable = crate::backup::offsite::Restic::new(host, &backup.offsite).and_then(|restic| {
                restic.run(&["cat", "config"], Some(Duration::from_secs(120))).map_err(|e| Error::host("restic", e))
            });
            items.push(match reachable {
                Ok(out) if out.status == 0 => good("backups: the off-site repository answers"),
                Ok(out) => bad(
                    format!(
                        "backups: the off-site repository does not answer ({})",
                        out.stderr_str().lines().last().unwrap_or("no reason given").trim()
                    ),
                    "check the repository URL, password and keys in secrets.toml",
                ),
                Err(e) => bad(format!("backups: restic cannot run: {e}"), "install restic"),
            });
            if let Some(token) = crate::cloudflare::token::of(h, config, paths)
                && crate::cloudflare::r2::guarded(config, db)
            {
                let api = crate::cloudflare::Api::new(host, token.clone());
                let seen = crate::cloudflare::r2::account(&api, config, db).and_then(|account| {
                    crate::cloudflare::r2::look(host, &api, &token, &account, &backup.offsite.r2_guard)
                });
                items.push(match seen {
                    Ok(_) => good("backups: R2 usage can be read"),
                    Err(why) => bad(
                        format!("backups: {why}"),
                        "the next upload would be refused: `moi cloudflare status` says what the token lacks",
                    ),
                });
            } else if crate::cloudflare::r2::guarded(config, db) {
                items.push(bad(
                    "backups: the R2 guard has no Cloudflare API token to ask with",
                    "the next upload would be refused: `moi cloudflare r2` asks for the token",
                ));
            }
        }
    }
    items.extend(pieces(h));
    // until the start's limit, what is not there may still be starting: the screen, the checks and
    // this list say the same (6V of QA pass 6: `check services` said "starting after a reboot (47s)"
    // and this list, in the same run, "2 of 26 checks FAILED")
    if let Some(elapsed) = settling(h, db) {
        for item in items.iter_mut().filter(|item| !item.ok) {
            item.starting = true;
            item.hint = format!(
                "{}: it fails when it is not back {} after the start",
                starting(elapsed),
                crate::screen::draw::took(u64::try_from(SETTLE).unwrap_or(0) * 1000)
            );
        }
    }
    Ok(items)
}

/// moi's own pieces (the names, AdGuard Home's DNS, the tunnel, Beszel, devbox, …) as the daemon last
/// looked at them, from what it wrote for the screen: verify asks none of them again (ARCHITECTURE.md
/// § The whole (Verify and audit)). `/run` is empty after a boot, so what is there was looked at
/// since this one.
/// The screen's lines for what moi made; the containers, the backups and the last boot are verify's
/// own lines above, and asking the screen about them again would only repeat them.
const MADE: [&str; 8] = ["dns", "sites", "monitors", "alerts", "metrics", "devbox", "firewall", "tunnel"];

fn pieces(host: &dyn Host) -> Vec<Item> {
    // facts with no time are the daemon saying that it started: it has not looked at anything yet
    let Some(facts) = crate::screen::read(host).filter(|facts| facts.pid.is_some() && facts.at != 0) else {
        return vec![good(
            "moi's own pieces: not looked at yet since this boot (the daemon looks within minutes of starting; the verification after the reboot holds them)",
        )];
    };
    let mut failing: Vec<Item> = facts
        .services
        .iter()
        .filter(|service| MADE.contains(&service.name.as_str()) && service.state == crate::screen::State::Bad)
        .map(|service| bad(format!("{}: {}", service.name, service.says), "`moi` shows it with the command that helps"))
        .collect();
    // what is wrong at Cloudflare, with the certificate, the router's port or devbox; a check's own
    // problem is its line above, what this system lacks (`moi doctor`) is not the rebuild's, the
    // last boot's verification is this one's own, and who reports to a push monitor is nothing a boot
    // brings back or not (it held a boot at "starting after a reboot": the screen says it)
    failing.extend(
        facts
            .problems
            .iter()
            .filter(|problem| {
                !problem.command.starts_with("moi check")
                    && !problem.command.starts_with("moi doctor")
                    && problem.command != "moi verify"
                    && problem.command != crate::monitors::FOREIGN_SEEN_WITH
            })
            .map(|problem| bad(problem.what.clone(), problem.command.clone())),
    );
    if failing.is_empty() {
        vec![good(format!(
            "moi's own pieces: all {} as they should be",
            facts.services.iter().filter(|service| MADE.contains(&service.name.as_str())).count()
        ))]
    } else {
        failing
    }
}

/// The command that lets a port moi opened in again: the one that opened it (an `init` group,
/// `moi devbox up`), or `moi firewall open` for a port the owner opened through moi.
pub(crate) fn again(opened: &crate::firewall::ports::Opened) -> String {
    let port = &opened.port;
    match opened.owner.as_str() {
        "owner" => {
            let from = port.from.as_ref().map(|from| format!(" --from {from}")).unwrap_or_default();
            format!("moi firewall open {}{from}", port.short())
        }
        "devbox" => "moi devbox up".to_string(),
        group if crate::init::groups::askable().contains(&group) => format!("moi init {group}"),
        _ => "moi init".to_string(),
    }
}

/// The checklist as text.
pub fn render(items: &[Item]) -> String {
    let mut out = String::new();
    for item in items {
        if item.ok {
            out.push_str(&format!("✓ {}\n", item.what));
        } else if item.starting {
            out.push_str(&format!("? {}\n    → {}\n", item.what, item.hint));
        } else {
            out.push_str(&format!("✗ {}\n    → {}\n", item.what, item.hint));
        }
    }
    let failed = items.iter().filter(|i| i.failed()).count();
    let starting = items.iter().filter(|i| i.starting).count();
    out.push_str(&if failed == 0 && starting > 0 {
        format!(
            "{} of {} checks passed, {starting} still starting after a reboot\n",
            items.len() - starting,
            items.len()
        )
    } else if failed == 0 {
        format!("all {} checks passed\n", items.len())
    } else {
        format!("{failed} of {} checks FAILED\n", items.len())
    });
    out
}
