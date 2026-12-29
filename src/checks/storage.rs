//! `storage`: SMART health, disk errors in the kernel log, space, inodes, read-only filesystems,
//! writable mounts, warning counters measured against each disk's baseline, failed self-tests, and disks
//! in standby left asleep. The message is a contract (`tests/check-cases/storage/`). Also the self-test jobs and `moi check storage --ack`.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde::Serialize;
use serde_json::Value;

use super::{Check, Cx, Memory, Outcome, kernel_log_matches, with_timeout};
use crate::config::{AutoOr, Config, Disk, StorageCheck};
use crate::daemon::zone::Zone;
use crate::error::Error;
use crate::host::{self, Cmd, Host};
use crate::snapshot::mounts;
use crate::state::db::Db;

pub(crate) struct Storage;

/// How long a filesystem may take to answer before it counts as failed (a hung USB disk blocks forever).
const FS_TIMEOUT: Duration = Duration::from_secs(10);
const SMART_TIMEOUT: Duration = Duration::from_secs(30);

/// The exit status smartctl is told to end with when it finds a disk in standby, without reading it
/// (`-n standby,3`). Its status is otherwise a bit mask, and these two bits (the command line did not
/// parse, the device could not be opened) never come together: a command line that does not parse ends
/// smartctl before it opens anything.
const ASLEEP: i32 = 3;

/// ATA attributes whose raw value only grows on a healthy disk, and how a message names them. Each is
/// compared with the disk's baseline.
const COUNTERS: [(u64, &str); 10] = [
    (5, "reallocated sectors"),
    (10, "spin retries"),
    (184, "end-to-end errors"),
    (187, "reported uncorrectable errors"),
    (188, "command timeouts"),
    (196, "reallocation events"),
    (197, "pending sectors"),
    (198, "offline uncorrectable sectors"),
    (199, "CRC errors"),
    (201, "soft read errors"),
];

/// The names of the physical disks, from `/sys/block`.
pub(crate) fn physical(host: &dyn Host) -> Vec<String> {
    let mut names = host.read_dir(Path::new("/sys/block")).unwrap_or_default();
    names.retain(|name| !["loop", "ram", "zram", "dm-", "sr", "md", "fd", "nbd"].iter().any(|p| name.starts_with(p)));
    names
}

/// The physical disks, for `disks = "auto"`.
fn discover(host: &dyn Host) -> Vec<Disk> {
    physical(host)
        .into_iter()
        .map(|name| Disk {
            kind: if name.starts_with("nvme") { "nvme" } else { "auto" }.to_string(),
            device: format!("/dev/{name}"),
            temp_max: None,
        })
        .collect()
}

/// The disks the check looks at: the configured ones, or every physical disk.
pub(crate) fn disks(host: &dyn Host, settings: &StorageCheck) -> Vec<Disk> {
    match &settings.disks {
        AutoOr::List(disks) => disks.clone(),
        AutoOr::Auto => discover(host),
    }
}

/// `sda` for `/dev/sda`.
fn short_name(disk: &Disk) -> &str {
    disk.device.rsplit('/').next().unwrap_or(&disk.device)
}

/// The leading integer of a raw SMART value (`31 (Min/Max 20/45)` → 31), like awk's numeric `$10`.
fn leading_number(raw: &str) -> Option<u64> {
    let token = raw.split_whitespace().next()?;
    token.bytes().all(|b| b.is_ascii_digit()).then(|| token.parse().ok()).flatten()
}

/// What one `smartctl` run gave.
enum Read {
    TimedOut,
    /// smartctl could not open the device, or is not there to ask (`missing`). What it printed says
    /// whether the device has SMART at all.
    Unreadable {
        report: Value,
        missing: bool,
    },
    /// In standby: smartctl left it alone.
    Asleep,
    Report {
        status: i32,
        report: Value,
    },
}

/// Ask smartctl about a disk: health, attributes, identity and self-test log. Unless `wake`, a disk in
/// standby is not spun up.
fn read(host: &dyn Host, disk: &Disk, wake: bool) -> Read {
    let mut args = vec!["--json", "-H", "-A", "-i", "-l", "selftest"];
    if !wake {
        args.extend(["-n", "standby,3"]);
    }
    args.extend(["-d", disk.kind.as_str(), disk.device.as_str()]);
    match host.run(&Cmd::new("smartctl").args(args).timeout(SMART_TIMEOUT)) {
        Ok(out) if out.timed_out => Read::TimedOut,
        Ok(out) if !wake && out.status == ASLEEP => Read::Asleep,
        // no smartctl: exit 127 has the "unreadable" bit set
        Ok(out) if out.status == 127 => Read::Unreadable { report: Value::Null, missing: true },
        // smartctl's exit status is a bit mask
        Ok(out) if out.status & 2 != 0 => {
            Read::Unreadable { report: serde_json::from_slice(&out.stdout).unwrap_or(Value::Null), missing: false }
        }
        Ok(out) => {
            Read::Report { status: out.status, report: serde_json::from_slice(&out.stdout).unwrap_or(Value::Null) }
        }
        Err(_) => Read::Unreadable { report: Value::Null, missing: true },
    }
}

/// Whether the kernel shows a disk as one a hypervisor made up: virtio and Xen by their names, the
/// others by the vendor and model they give.
fn virtual_disk(host: &dyn Host, disk: &Disk) -> bool {
    let name = short_name(disk);
    let said = |file: &str| {
        host.read_to_string(&Path::new("/sys/block").join(name).join("device").join(file)).unwrap_or_default()
    };
    let (vendor, model) = (said("vendor"), said("model"));
    name.starts_with("vd")
        || name.starts_with("xvd")
        || ["QEMU", "VMware", "VMware,", "Msft", "VBOX", "Xen", "Google"].contains(&vendor.trim())
        || ["QEMU", "Virtual", "VBOX", "VMware", "PersistentDisk"].iter().any(|word| model.contains(word))
}

/// Whether a disk (`sda`) hangs on USB: behind a bridge that may or may not pass SMART through.
pub(crate) fn on_usb(host: &dyn Host, name: &str) -> bool {
    let block = Path::new("/sys/block").join(name);
    host.read_link(&block).is_ok_and(|target| target.to_string_lossy().contains("/usb"))
        || host.read_to_string(&block.join("removable")).is_ok_and(|r| r.trim() == "1")
}

/// Why a device has no SMART to read, from what smartctl printed and what the kernel shows; nothing
/// where it has, or where nothing says so. A device like that is not a problem: there is nothing to
/// watch.
fn without_smart(host: &dyn Host, disk: &Disk, report: &Value) -> Option<&'static str> {
    let said: Vec<&str> = report["smartctl"]["messages"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|message| message["string"].as_str())
        .collect();
    let says = |words: &str| said.iter().any(|line| line.contains(words));
    let (is_virtual, usb) = (virtual_disk(host, disk), on_usb(host, short_name(disk)));
    let read = ["smart_status", "ata_smart_attributes", "nvme_smart_health_information_log"]
        .iter()
        .any(|key| report[*key].is_object());
    if says("Unknown USB bridge") || (usb && says("scsi error unsupported")) {
        Some("USB bridge without pass-through")
    } else if report["smart_support"]["available"] == false || says("lacks SMART capability") {
        Some(if is_virtual { "virtual disk" } else { "the device has none" })
    } else if is_virtual && !read {
        Some("virtual disk")
    } else {
        None
    }
}

/// Whether a disk's SMART can be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Support {
    Readable,
    /// The device has none, and how that is known: nothing is wrong, and there is nothing to check.
    None(&'static str),
    /// It should have and cannot be read, and why.
    Unreadable(&'static str),
}

/// Ask once whether a disk's SMART can be read (a disk in standby is left asleep, and counts as
/// readable). `moi init` proposes the SMART check only for the disks where it can.
pub(crate) fn support(host: &dyn Host, disk: &Disk) -> Support {
    match read(host, disk, false) {
        Read::TimedOut => Support::Unreadable("smartctl timed out"),
        Read::Asleep => Support::Readable,
        Read::Unreadable { report, missing } => match without_smart(host, disk, &report) {
            Some(why) => Support::None(why),
            None if missing => Support::Unreadable("smartctl is not installed"),
            None => Support::Unreadable("smartctl cannot read it"),
        },
        Read::Report { report, .. } => without_smart(host, disk, &report).map_or(Support::Readable, Support::None),
    }
}

/// The newest finished self-test in a disk's log.
#[derive(Debug, Clone, PartialEq, Eq)]
struct SelfTest {
    /// `short`, `long`, …
    kind: &'static str,
    failed: bool,
    /// The disk's power-on hours when it ran (ATA logs keep them modulo 65536).
    hours: u64,
}

/// What smartctl's JSON says about a disk.
struct Smart<'a>(&'a Value);

impl Smart<'_> {
    fn nvme(&self) -> bool {
        self.0["nvme_smart_health_information_log"].is_object() || self.0["nvme_self_test_log"].is_object()
    }

    /// Who the disk is, wherever it is plugged in: its serial number, else its WWN.
    fn identity(&self) -> Option<String> {
        let serial = self.0["serial_number"].as_str().map(str::trim).filter(|s| !s.is_empty());
        serial.map(str::to_string).or_else(|| {
            let wwn = &self.0["wwn"];
            let (naa, oui, id) = (wwn["naa"].as_u64()?, wwn["oui"].as_u64()?, wwn["id"].as_u64()?);
            Some(format!("wwn-0x{naa:x}{oui:06x}{id:09x}"))
        })
    }

    /// The warning counters it reports, in [`COUNTERS`] order.
    fn counters(&self) -> Vec<(u64, &'static str, u64)> {
        let table = self.0["ata_smart_attributes"]["table"].as_array().map(Vec::as_slice).unwrap_or_default();
        COUNTERS
            .iter()
            .filter_map(|(id, name)| {
                let attribute = table.iter().find(|a| a["id"].as_u64() == Some(*id))?;
                let raw = &attribute["raw"];
                let value = raw["string"].as_str().and_then(leading_number).or_else(|| raw["value"].as_u64())?;
                Some((*id, *name, value))
            })
            .collect()
    }

    fn power_on_hours(&self) -> Option<u64> {
        self.0["power_on_time"]["hours"]
            .as_u64()
            .or_else(|| self.0["nvme_smart_health_information_log"]["power_on_hours"].as_u64())
    }

    /// The newest self-test that ran to its end (aborted, interrupted and running ones are passed over),
    /// failed as smartctl counts failures.
    fn last_self_test(&self) -> Option<SelfTest> {
        fn entries(log: &Value) -> &[Value] {
            log["table"].as_array().map(Vec::as_slice).unwrap_or_default()
        }
        if self.nvme() {
            entries(&self.0["nvme_self_test_log"]).iter().find_map(|entry| {
                let result = entry["self_test_result"]["value"].as_u64()?;
                let kind = match entry["self_test_code"]["value"].as_u64()? {
                    1 => "short",
                    2 => "long",
                    _ => "vendor",
                };
                let failed = match result {
                    0 => false,
                    5..=7 => true,
                    _ => return None,
                };
                Some(SelfTest { kind, failed, hours: entry["power_on_hours"].as_u64()? })
            })
        } else {
            entries(&self.0["ata_smart_self_test_log"]["standard"]).iter().find_map(|entry| {
                let status = entry["status"]["value"].as_u64()?;
                let kind = match entry["type"]["value"].as_u64()? & 0x7f {
                    1 => "short",
                    2 => "long",
                    3 => "conveyance",
                    4 => "selective",
                    _ => "vendor",
                };
                let failed = match status >> 4 {
                    0 => false,
                    3..=8 => true,
                    _ => return None,
                };
                Some(SelfTest { kind, failed, hours: entry["lifetime_hours"].as_u64()? })
            })
        }
    }

    /// A self-test is running now.
    fn self_test_running(&self) -> bool {
        let running = |status: &Value| status["value"].as_u64().is_some_and(|v| v >> 4 == 0xf);
        self.0["nvme_self_test_log"]["current_self_test_operation"]["value"].as_u64().is_some_and(|op| op != 0)
            || running(&self.0["ata_smart_data"]["self_test"]["status"])
            || self.0["ata_smart_self_test_log"]["standard"]["table"]
                .as_array()
                .and_then(|t| t.first())
                .is_some_and(|newest| running(&newest["status"]))
    }

    /// When a self-test that ran at `hours` of power-on time happened, as seconds since the epoch.
    fn when(&self, hours: u64, now: i64) -> Option<i64> {
        let current = self.power_on_hours()?;
        // ATA keeps 16 bits of hours in its log
        let ago = if self.nvme() { current.checked_sub(hours)? } else { current.wrapping_sub(hours) & 0xffff };
        now.checked_sub(i64::try_from(ago.checked_mul(3600)?).ok()?)
    }
}

/// Lines of the kernel log that mean a disk or its USB link is in trouble.
fn disk_error(line: &str) -> bool {
    ([
        "i/o error",
        "ext4-fs error",
        "buffer i/o",
        "blk_update_request",
        "critical medium error",
        "uas_eh",
        "reset superspeed",
        "device offline",
    ]
    .iter()
    .any(|p| line.contains(p))
        || line.find("xfs ").is_some_and(|i| line[i..].contains("error")))
        && !only_not_disks(line)
}

/// Devices that hold nothing the check watches: optical drives (`sr0`), loop devices (snaps and
/// mounted images), RAM disks and swap in RAM, floppies. An optical drive logs I/O errors when it is
/// probed with nothing in it, and a VM has one (its configuration drive), which made the check say
/// a disk was in trouble on a machine whose disks were fine.
const NOT_DISKS: [&str; 5] = ["sr", "loop", "zram", "ram", "fd"];

/// Whether a kernel line names a device, and every device it names is one of [`NOT_DISKS`]. A line
/// that names no device (a USB link's reset) or names a disk still counts.
fn only_not_disks(line: &str) -> bool {
    let numbered = |word: &str, prefix: &str| {
        word.strip_prefix(prefix).is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))
    };
    let disk = |word: &str| {
        ["sd", "vd", "hd", "xvd"].iter().any(|p| {
            word.strip_prefix(p).is_some_and(|rest| rest.bytes().next().is_some_and(|b| b.is_ascii_lowercase()))
        }) || word.strip_prefix("nvme").is_some_and(|n| n.bytes().next().is_some_and(|b| b.is_ascii_digit()))
            || numbered(word, "mmcblk")
    };
    let mut named = false;
    for word in line.split(|c: char| !c.is_ascii_alphanumeric()) {
        if disk(word) {
            return false;
        }
        named |= NOT_DISKS.iter().any(|p| numbered(word, p));
    }
    named
}

// ------------------------------------------------------------------ baselines

/// Where a disk's baseline lives in the check's memory: `baseline.<identity>.<attribute>` =
/// `<value> <since>` and `baseline.<identity>.self-test` = the hours of the failed test acknowledged.
fn baseline_key(identity: &str, what: &str) -> String {
    format!("baseline.{identity}.{what}")
}

/// When a disk was last read (not left asleep): `read.<device>` = seconds since the epoch.
fn read_key(disk: &Disk) -> String {
    format!("read.{}", disk.device)
}

/// A disk's identity, or its device path when it has neither serial number nor WWN.
fn identity_of(smart: &Smart<'_>, disk: &Disk) -> String {
    smart.identity().unwrap_or_else(|| disk.device.clone())
}

fn baseline(memory: &Memory, identity: &str, id: u64) -> Option<(u64, i64)> {
    let text = memory.values.get(&baseline_key(identity, &id.to_string()))?;
    let (value, since) = text.split_once(' ')?;
    Some((value.parse().ok()?, since.parse().ok()?))
}

/// The local date of a moment.
fn date(zone: &Zone, at: i64) -> String {
    let (y, m, d) = host::civil_from_days(zone.to_local(at).div_euclid(86_400));
    format!("{y:04}-{m:02}-{d:02}")
}

/// What changed on a disk since its baseline, as message fragments. A counter seen for the first time
/// becomes part of the baseline (stored only by a recorded run).
fn changes(memory: &mut Memory, name: &str, identity: &str, smart: &Smart<'_>, now: i64, zone: &Zone) -> String {
    let mut bad = String::new();
    for (id, label, value) in smart.counters() {
        match baseline(memory, identity, id) {
            None => {
                memory.values.insert(baseline_key(identity, &id.to_string()), format!("{value} {now}"));
            }
            Some((base, since)) if value > base => {
                let cause = if id == 199 { ": cable or USB bridge" } else { "" };
                bad.push_str(&format!("{name} ({label} {base} → {value} since {}{cause}) ", date(zone, since)));
            }
            Some(_) => {}
        }
    }
    if let Some(test) = smart.last_self_test().filter(|t| t.failed) {
        let acknowledged = memory.values.get(&baseline_key(identity, "self-test")) == Some(&test.hours.to_string());
        if !acknowledged {
            let on = smart.when(test.hours, now).map(|at| format!(" {}", date(zone, at))).unwrap_or_default();
            bad.push_str(&format!("{name} ({} self-test failed{on}) ", test.kind));
        }
    }
    bad
}

// ------------------------------------------------------------------ acknowledging

/// One counter that moved past its baseline and was acknowledged.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Change {
    pub counter: String,
    pub from: u64,
    pub to: u64,
}

/// What `moi check storage --ack` did for one disk.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Acknowledged {
    pub device: String,
    /// The serial number (or WWN) the baseline belongs to; `None` when the disk could not be read.
    pub serial: Option<String>,
    /// Counters that were above the old baseline.
    pub changes: Vec<Change>,
    /// The failed self-test that is no longer reported (`long self-test failed 2026-12-05`).
    pub self_test: Option<String>,
    /// Why nothing was acknowledged for this disk.
    pub skipped: Option<String>,
}

/// Make the current values of the disks' warning counters their new baseline, and their newest failed
/// self-test acknowledged: every disk, or the one `target` names (device path, `sda`, or serial number).
/// A disk in standby is woken: the user asked for its values.
pub fn acknowledge(
    host: &dyn Host,
    config: &Config,
    db: &Db,
    target: Option<&str>,
) -> Result<Vec<Acknowledged>, Error> {
    let settings = &config.checks.storage;
    let all = disks(host, settings);
    let named = |disk: &Disk| target.is_none_or(|t| t == disk.device || t == short_name(disk));
    // a target that is not a device is a serial number: every disk is read to find it
    let by_device = all.iter().any(named);
    let mut memory = Memory::load(db, "storage")?;
    let (now, zone) = (host::unix_seconds(host.now()), crate::daemon::zone::load(host));
    let mut done = Vec::new();
    for disk in all.iter().filter(|d| !by_device || named(d)) {
        let skipped = |why: &str| Acknowledged {
            device: disk.device.clone(),
            serial: None,
            changes: Vec::new(),
            self_test: None,
            skipped: Some(why.to_string()),
        };
        if !host.exists(Path::new(&disk.device)) {
            done.push(skipped("disk missing"));
            continue;
        }
        let report = match read(host, disk, true) {
            Read::Report { report, .. } => report,
            Read::TimedOut => {
                done.push(skipped("SMART timed out"));
                continue;
            }
            Read::Unreadable { report, .. } => {
                done.push(skipped(match without_smart(host, disk, &report) {
                    Some(_) => "no SMART",
                    None => "SMART unreadable",
                }));
                continue;
            }
            Read::Asleep => {
                done.push(skipped("SMART unreadable"));
                continue;
            }
        };
        let smart = Smart(&report);
        let identity = identity_of(&smart, disk);
        if !by_device && target != Some(identity.as_str()) {
            continue;
        }
        let mut changes = Vec::new();
        for (id, label, value) in smart.counters() {
            if let Some((base, _)) = baseline(&memory, &identity, id).filter(|(base, _)| value > *base) {
                changes.push(Change { counter: label.to_string(), from: base, to: value });
            }
            memory.values.insert(baseline_key(&identity, &id.to_string()), format!("{value} {now}"));
        }
        let mut self_test = None;
        if let Some(test) = smart.last_self_test().filter(|t| t.failed) {
            let key = baseline_key(&identity, "self-test");
            if memory.values.get(&key) != Some(&test.hours.to_string()) {
                let on = smart.when(test.hours, now).map(|at| format!(" {}", date(&zone, at))).unwrap_or_default();
                self_test = Some(format!("{} self-test failed{on}", test.kind));
            }
            memory.values.insert(key, test.hours.to_string());
        }
        done.push(Acknowledged {
            device: disk.device.clone(),
            serial: Some(identity),
            changes,
            self_test,
            skipped: None,
        });
    }
    if let Some(target) = target
        && done.is_empty()
    {
        let known: Vec<String> = all.iter().map(|d| short_name(d).to_string()).collect();
        return Err(Error::Usage(format!(
            "no disk {target}: name a device ({}) or a serial number",
            if known.is_empty() { "none found".to_string() } else { known.join(", ") }
        )));
    }
    memory.save(db, "storage", now)?;
    Ok(done)
}

// ------------------------------------------------------------------ self-tests

/// The daemon's self-test job: start a `short` or `long` SMART self-test on each disk, one after the
/// other, except where one is running already. smartctl returns at once; the disk tests on its own and
/// the next `storage` run reads the result from its log. Returns the job's status and message.
pub fn self_test(host: &dyn Host, config: &Config, kind: &str) -> (String, String) {
    let (mut started, mut running, mut failed) = (Vec::new(), Vec::new(), Vec::new());
    for disk in disks(host, &config.checks.storage) {
        let name = short_name(&disk).to_string();
        if !host.exists(Path::new(&disk.device)) {
            failed.push(format!("{name} (disk missing)"));
            continue;
        }
        let probe = Cmd::new("smartctl")
            .args(["--json", "-c", "-l", "selftest", "-d", disk.kind.as_str(), disk.device.as_str()])
            .timeout(SMART_TIMEOUT);
        let answer = host.run(&probe).ok().filter(|out| !out.timed_out);
        let opened = answer.as_ref().is_some_and(|out| out.status & 2 == 0);
        let report: Value =
            answer.map(|out| serde_json::from_slice(&out.stdout).unwrap_or(Value::Null)).unwrap_or_default();
        // a device without SMART has no self-test to start
        if without_smart(host, &disk, &report).is_some() {
            continue;
        }
        if opened && Smart(&report).self_test_running() {
            running.push(name);
            continue;
        }
        let start = Cmd::new("smartctl")
            .args(["-t", kind, "-d", disk.kind.as_str(), disk.device.as_str()])
            .timeout(SMART_TIMEOUT);
        match host.run(&start) {
            Ok(out) if out.timed_out => failed.push(format!("{name} (smartctl timed out)")),
            Ok(out) if out.status & (1 | 2 | 4) == 0 => started.push(name),
            Ok(out) => failed.push(format!("{name} (smartctl exit {})", out.status)),
            Err(e) => failed.push(format!("{name} ({e})")),
        }
    }
    let mut said = Vec::new();
    if !started.is_empty() {
        said.push(format!("{kind} self-test started on {}", started.join(", ")));
    }
    if !running.is_empty() {
        said.push(format!("a self-test is running already on {}", running.join(", ")));
    }
    if !failed.is_empty() {
        said.push(format!("not started on {}", failed.join(", ")));
    }
    let message = if said.is_empty() { "no disks".to_string() } else { said.join("; ") };
    (if failed.is_empty() { "ok" } else { "failed" }.to_string(), message)
}

impl Check for Storage {
    fn name(&self) -> String {
        "storage".to_string()
    }

    fn timeout(&self, config: &Config) -> Duration {
        config.checks.storage.common.timeout.as_duration()
    }

    fn interval(&self, config: &Config) -> Duration {
        config.checks.storage.common.interval.as_duration()
    }

    fn monitor(&self, config: &Config) -> Option<String> {
        crate::monitors::check_monitor(config, "storage")
    }

    fn run(&self, cx: &Cx, memory: &mut Memory) -> Outcome {
        let settings = &cx.config.checks.storage;
        let host = cx.host.as_ref();
        let (mut bad, mut info) = (String::new(), String::new());

        // 1. SMART health of each disk
        let (now, zone) = (host::unix_seconds(host.now()), std::cell::OnceCell::new());
        for disk in &disks(host, settings) {
            let name = short_name(disk);
            if !host.exists(Path::new(&disk.device)) {
                bad.push_str(&format!("{name} (disk missing) "));
                continue;
            }
            // a disk in standby is left asleep, unless it has not been read for too long
            let last_read = memory.values.get(&read_key(disk)).and_then(|at| at.parse::<i64>().ok());
            let max_asleep = i64::try_from(settings.smart_max_asleep.as_secs()).unwrap_or(i64::MAX);
            let wake = last_read.is_some_and(|at| now.saturating_sub(at) >= max_asleep);
            let (status, report) = match read(host, disk, wake) {
                Read::TimedOut => {
                    bad.push_str(&format!("{name} (SMART timed out) "));
                    continue;
                }
                // a device without SMART is said to be one; one that has it and cannot be read is a problem
                Read::Unreadable { report, .. } => {
                    match without_smart(host, disk, &report) {
                        Some(why) => info.push_str(&format!("{name} no SMART ({why}), ")),
                        None => bad.push_str(&format!("{name} (SMART unreadable) ")),
                    }
                    continue;
                }
                Read::Asleep => {
                    info.push_str(&format!("{name} asleep, "));
                    // asleep from now on, as far as anyone knows
                    memory.values.entry(read_key(disk)).or_insert_with(|| now.to_string());
                    continue;
                }
                Read::Report { status, report } => (status, report),
            };
            if let Some(why) = without_smart(host, disk, &report) {
                info.push_str(&format!("{name} no SMART ({why}), "));
                continue;
            }
            memory.values.insert(read_key(disk), now.to_string());
            if status & 8 != 0 {
                bad.push_str(&format!("{name} (SMART says FAILING) "));
            }
            if status & 16 != 0 {
                bad.push_str(&format!("{name} (SMART attribute past failure threshold) "));
            }
            let nvme = &report["nvme_smart_health_information_log"];
            let temp = if disk.kind == "nvme" || nvme.is_object() {
                if let Some(warning) = nvme["critical_warning"].as_u64().filter(|w| *w != 0) {
                    bad.push_str(&format!("{name} (critical warning 0x{warning:02x}) "));
                }
                if let Some(used) = nvme["percentage_used"].as_u64() {
                    info.push_str(&format!("{name} {used}% worn, "));
                    if used >= u64::from(settings.nvme_wear_limit) {
                        bad.push_str(&format!("{name} ({used}% of rated life used) "));
                    }
                }
                if let Some(errors) = nvme["media_errors"].as_u64().filter(|e| *e > 0) {
                    bad.push_str(&format!("{name} ({errors} media errors) "));
                }
                nvme["temperature"].as_u64().or_else(|| report["temperature"]["current"].as_u64())
            } else {
                // 5 reallocated, 197 pending, 198 offline-uncorrectable sectors; 194/190 temperature
                let table: Vec<&Value> =
                    report["ata_smart_attributes"]["table"].as_array().into_iter().flatten().collect();
                let raw = |attribute: &Value| leading_number(attribute["raw"]["string"].as_str().unwrap_or_default());
                let sectors: u64 = table
                    .iter()
                    .filter(|a| [5, 197, 198].contains(&a["id"].as_u64().unwrap_or(0)))
                    .filter_map(|a| raw(a))
                    .sum();
                if sectors > settings.allowed_bad_sectors {
                    bad.push_str(&format!("{name} ({sectors} bad/pending sectors) "));
                }
                table.iter().find(|a| [194, 190].contains(&a["id"].as_u64().unwrap_or(0))).and_then(|a| raw(a))
            };
            if let Some(temp) = temp {
                info.push_str(&format!("{name} {temp}C, "));
                let limit = disk.temp_max.unwrap_or(if disk.kind == "nvme" { 70 } else { 55 });
                if temp >= u64::from(limit) {
                    bad.push_str(&format!("{name} ({temp}C, too hot) "));
                }
            }
            // what moved since the disk's baseline, and a failed self-test (deviation 6)
            let smart = Smart(&report);
            let identity = identity_of(&smart, disk);
            let zone = zone.get_or_init(|| crate::daemon::zone::load(host));
            bad.push_str(&changes(memory, name, &identity, &smart, now, zone));
        }

        // 2. Disk and USB errors in the kernel log since the last run
        let errors = kernel_log_matches(host, settings.kernel_error_window.as_duration(), disk_error);
        if errors > 0 {
            let minutes = settings.kernel_error_window.as_secs() / 60;
            bad.push_str(&format!(
                "kernel log ({errors} disk/USB errors in last {minutes} min, see: journalctl -k --since -10min) "
            ));
        }

        // 3. Space, inodes, read-only
        let mounted = mounts(host);
        for mount in &settings.mounts {
            let (probe_host, path) = (Arc::clone(&cx.host), PathBuf::from(mount));
            let usage = with_timeout(FS_TIMEOUT, move || probe_host.statvfs(&path)).and_then(Result::ok);
            // df's percentages: used / (used + available to users), rounded up
            let percent = |used: u64, total: u64| (total > 0).then(|| (used * 100).div_ceil(total));
            let Some((usage, used_percent)) = usage.and_then(|u| {
                let used = u.blocks.saturating_sub(u.blocks_free);
                Some((u, percent(used, used + u.blocks_available)?))
            }) else {
                bad.push_str(&format!("{mount} (df failed) "));
                continue;
            };
            info.push_str(&format!("{mount} {used_percent}% used, "));
            if used_percent >= u64::from(settings.disk_limit) {
                bad.push_str(&format!("{mount} ({used_percent}% full) "));
            }
            if let Some(inodes) = percent(usage.inodes.saturating_sub(usage.inodes_free), usage.inodes)
                .filter(|p| *p >= u64::from(settings.inode_limit))
            {
                bad.push_str(&format!("{mount} ({inodes}% of inodes used) "));
            }
            // the filesystem the path is on: the longest mount point containing it
            let on = mounted.iter().filter(|m| crate::backup::under(mount, &m.target)).max_by_key(|m| m.target.len());
            if on.is_some_and(|m| m.options.split(',').chain(m.super_options.split(',')).any(|o| o == "ro")) {
                bad.push_str(&format!("{mount} (read-only) "));
            }
        }

        // 4. Mounts that must be there and writable (last: a hung USB disk can block)
        for mount in &settings.writable {
            if !mounted.iter().any(|m| m.target == *mount) {
                bad.push_str(&format!("{mount} (not mounted) "));
                continue;
            }
            let (probe_host, probe) = (Arc::clone(&cx.host), Path::new(mount).join(".storage-check"));
            let wrote = with_timeout(FS_TIMEOUT, move || {
                let result = probe_host.write(&probe, b"", 0o644);
                if result.is_ok() {
                    let _ = probe_host.remove_file(&probe);
                }
                result.is_ok()
            });
            if wrote != Some(true) {
                bad.push_str(&format!("{mount} (not writable) "));
            }
        }

        if bad.is_empty() {
            Outcome::up(format!("OK: {}", info.strip_suffix(", ").unwrap_or(&info)))
        } else {
            Outcome::down(format!("Problem: {bad}"))
        }
    }
}
