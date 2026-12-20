//! The storage phase: which of this machine's disks holds what the old server had mounted where.
//! Nothing here can be guessed — device names differ, disks are new or were carried over — so it asks,
//! and it formats only for someone who types the device's name.

use std::path::Path;

use serde_json::Value;

use super::Run;
use crate::system::names::Tool;
use crate::talk::Question;

/// A filesystem of the old server: what `lsblk` knew about the device behind a mount.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct OldDevice {
    path: String,
    uuid: String,
    label: String,
    size: u64,
    model: String,
}

/// Every device of the old machine, flattened, each with its disk's model.
fn old_devices(lsblk: &str) -> Vec<OldDevice> {
    fn walk(node: &Value, model: &str, out: &mut Vec<OldDevice>) {
        let text = |key: &str| node[key].as_str().unwrap_or_default().to_string();
        let model = if text("model").is_empty() { model.to_string() } else { text("model") };
        out.push(OldDevice {
            path: text("path"),
            uuid: text("uuid"),
            label: text("label"),
            size: node["size"].as_u64().unwrap_or(0),
            model: model.clone(),
        });
        for child in node["children"].as_array().into_iter().flatten() {
            walk(child, &model, out);
        }
    }
    let mut out = Vec::new();
    let parsed: Value = serde_json::from_str(lsblk).unwrap_or(Value::Null);
    for disk in parsed["blockdevices"].as_array().into_iter().flatten() {
        walk(disk, "", &mut out);
    }
    out
}

/// The old device an fstab source (`UUID=…`, `LABEL=…`, `/dev/…`) named.
fn old_device<'a>(devices: &'a [OldDevice], source: &str) -> Option<&'a OldDevice> {
    match (source.strip_prefix("UUID="), source.strip_prefix("LABEL=")) {
        (Some(uuid), _) => devices.iter().find(|d| d.uuid == uuid),
        (_, Some(label)) => devices.iter().find(|d| d.label == label),
        _ => devices.iter().find(|d| d.path == source),
    }
}

impl Run<'_> {
    /// The device a filesystem with this UUID is on here, if it is here.
    fn device_by_uuid(&self, uuid: &str) -> Option<String> {
        if uuid.is_empty() {
            return None;
        }
        self.look(&["blkid", "-U", uuid])
            .filter(|o| o.status == 0)
            .map(|o| o.stdout_str().trim().to_string())
            .filter(|d| !d.is_empty())
    }

    fn blkid_value(&self, device: &str, tag: &str) -> String {
        self.look(&["blkid", "-o", "value", "-s", tag, device])
            .map(|o| o.stdout_str().trim().to_string())
            .unwrap_or_default()
    }

    /// Add a line to `/etc/fstab` (or say so).
    fn fstab_line(&mut self, line: &str) {
        if self.dry() {
            self.say(&format!("    [dry-run] append to /etc/fstab: {line}"));
            self.acted += 1;
        } else if let Err(e) = self.host.append(Path::new("/etc/fstab"), format!("{line}\n").as_bytes(), 0o644) {
            self.warn(&format!("could not add the line to /etc/fstab: {e}"));
        } else {
            self.acted += 1;
        }
    }
}

pub(super) fn storage(run: &mut Run<'_>) {
    let devices = old_devices(&run.snapshot_file("storage/lsblk.json"));
    run.say("  OLD machine disks:");
    for device in devices.iter().filter(|d| !d.path.is_empty()) {
        let gb = device.size / 1_000_000_000;
        run.say(&format!(
            "    {:<18} {gb:>6} GB  {}  {}  {}",
            device.path,
            device.model,
            if device.label.is_empty() { "-" } else { &device.label },
            device.uuid
        ));
    }
    run.say("  THIS machine:");
    let here = run
        .look(&["lsblk", "-o", "NAME,SIZE,TYPE,FSTYPE,LABEL,MODEL,MOUNTPOINT", "-e7"])
        .map(|o| o.stdout_str().into_owned())
        .unwrap_or_default();
    for line in here.lines() {
        run.say(&format!("    {line}"));
    }
    // arrays and pools that were carried over are put together, not created
    let arrays = Question::yes_no(
        "The old server's RAID arrays (mdadm)",
        "Assemble them now?",
        "nothing is done with the disks; `moi restore --only storage` asks again.",
    )
    .now("the old server kept data on mdadm RAID arrays; their disks are in the list above only if they were moved into this machine.")
    .yes("moi runs `mdadm --assemble --scan`: arrays whose disks are here come together as they were, and nothing on them is erased.")
    .undo(crate::restore::undo_text("storage"));
    if !run.snapshot_file("storage/mdadm-scan.txt").trim().is_empty() && run.confirm(&arrays, false) {
        if !run.have("mdadm") {
            run.install_tool(Tool::Mdadm, "storage");
        }
        if run.act(&["mdadm", "--assemble", "--scan"]) {
            run.way_back(crate::undo::Action::Storage { kind: crate::undo::StorageKind::Raid, name: String::new() });
        }
    }
    let pools = run.snapshot_lines("storage/zpool-list.txt");
    let import = Question::yes_no(
        format!("The old server's ZFS pools ({})", pools.iter().filter_map(|l| l.split_whitespace().next()).collect::<Vec<_>>().join(", ")),
        "Import them now?",
        "nothing is done with the disks; `moi restore --only storage` asks again.",
    )
    .now("the old server kept data in these ZFS pools; their disks are here only if they were moved into this machine.")
    .yes("moi runs `zpool import -f` for each: a pool whose disks are here is used as it was, and nothing on it is erased.")
    .undo(crate::restore::undo_text("storage"));
    if !pools.is_empty() && run.confirm(&import, false) {
        if !run.have("zpool") {
            run.install_tool(Tool::Zfs, "storage");
        }
        for pool in pools.iter().filter_map(|l| l.split_whitespace().next()) {
            if run.act(&["zpool", "import", "-f", pool]) {
                run.way_back(crate::undo::Action::Storage {
                    kind: crate::undo::StorageKind::Zfs,
                    name: pool.to_string(),
                });
            } else {
                run.warn(&format!("could not import the pool {pool}"));
            }
        }
    }
    if !run.snapshot_file("storage/lvm.txt").trim().is_empty()
        && run.have("vgchange")
        && run.confirm(
            &Question::yes_no("The old server's LVM volume groups", "Activate them now?", "they stay inactive, and the filesystems on them cannot be mounted.")
                .now("the old server kept filesystems on LVM volumes; those whose disks are here are found but not active.")
                .yes("moi runs `vgchange -ay`: their volumes appear under /dev, ready to be mounted below. Nothing is erased.")
                .undo(crate::restore::undo_text("storage")),
            true,
        )
        && run.act(&["vgchange", "-ay"])
    {
        run.way_back(crate::undo::Action::Storage { kind: crate::undo::StorageKind::Lvm, name: String::new() });
    }

    // the fstab as it is stays next to the new one
    let mut fstab_kept = None;
    if !run.dry()
        && let Ok(current) = run.host.read(Path::new("/etc/fstab"))
    {
        let kept = format!("/etc/fstab.pre-moi.{}", crate::host::unix_seconds(run.host.now()));
        if run.host.write(Path::new(&kept), &current, 0o644).is_ok() {
            run.wrote(Path::new("/etc/fstab"), Some(Path::new(&kept)));
            fstab_kept = Some(kept);
        }
    }
    let old_fstab = run.host.read_to_string(&run.files.join("etc/fstab")).unwrap_or_default();
    let now_fstab = run.host.read_to_string(Path::new("/etc/fstab")).unwrap_or_default();
    let present = |target: &str| {
        now_fstab
            .lines()
            .filter(|l| !l.trim_start().starts_with('#'))
            .any(|l| l.split_whitespace().nth(1) == Some(target))
    };
    for line in old_fstab.lines().filter(|l| !l.trim().is_empty() && !l.trim_start().starts_with('#')) {
        let fields: Vec<&str> = line.split_whitespace().collect();
        let [source, target, fstype, options, rest @ ..] = fields.as_slice() else { continue };
        let (dump, pass) = (rest.first().copied().unwrap_or("0"), rest.get(1).copied().unwrap_or("0"));
        // the system's own filesystems are the installer's business
        if ["/", "/boot", "/boot/efi", "none", "swap"].contains(target) || *fstype == "swap" {
            continue;
        }
        if present(target) {
            run.info(&format!("{target} is already in fstab here: skipped"));
            continue;
        }
        let old = old_device(&devices, source).cloned().unwrap_or_default();
        run.say("");
        run.say(&format!("  ── {target}   (old: {source}  {fstype}  {options})"));
        if !old.path.is_empty() {
            run.say(&format!("     old device: {}  {} GB  {}", old.path, old.size / 1_000_000_000, old.model));
        }
        // network and pooled filesystems name no device of this machine
        if fstype.starts_with("nfs")
            || fstype.starts_with("smb")
            || fstype.starts_with("fuse.")
            || ["cifs", "9p", "sshfs", "zfs"].contains(fstype)
        {
            let question = Question::yes_no(
                format!("The mount {target} ({fstype}, from {source})"),
                "Add it to /etc/fstab as it was?",
                format!("{target} is not mounted here; the old line is in the bundle's etc/fstab."),
            )
            .now("it is a network or pooled filesystem: it names no disk of this machine, so its line can stay as it was.".to_string())
            .yes(format!("moi makes the directory {target} and adds the old line to /etc/fstab: it is mounted at every boot."))
            .undo(crate::restore::undo_text("storage"));
            if run.confirm(&question, true) {
                run.act(&["mkdir", "-p", target]);
                run.fstab_line(&format!("{source} {target} {fstype} {options} {dump} {pass}"));
            }
            continue;
        }
        // the very same filesystem is here: the disk was carried over
        if let Some(device) = run.device_by_uuid(&old.uuid) {
            run.say(&format!("     ✓ the SAME filesystem is present here ({device}) — the disk was moved over"));
            let question = Question::yes_no(
                format!("{device}, the old server's {target}"),
                "Mount it where it was?",
                format!("{target} is not mounted; {device} stays as it is."),
            )
            .now(format!("the very filesystem the old server mounted at {target} is here, on {device}: its disk was moved over."))
            .yes(format!("moi adds it to /etc/fstab by its UUID: it is mounted at {target} at every boot. Nothing on it is erased."))
            .undo(crate::restore::undo_text("storage"));
            if run.confirm(&question, true) {
                run.act(&["mkdir", "-p", target]);
                // by UUID whatever the old line said: device names are not stable across machines
                let by = if source.starts_with("UUID=") || source.starts_with("LABEL=") {
                    (*source).to_string()
                } else {
                    format!("UUID={}", old.uuid)
                };
                run.fstab_line(&format!("{by} {target} {fstype} {options} {dump} {pass}"));
                continue;
            }
        }
        if run.dry() {
            run.say(&format!("    [dry-run] would ask which device holds {target} here (formatting only after FORMAT and the device\'s name are typed)"));
            continue;
        }
        let answer = loop {
            let question = Question::text(
                format!("Which disk holds {target} on this machine?"),
                "Device (or l to list the disks):",
                format!("{target} is skipped: it is not mounted, and the old line stays in the bundle's etc/fstab."),
            )
            .now(format!("the old server mounted {source} ({fstype}) at {target}; that filesystem is not on this machine."))
            .yes(format!(
                "a device such as /dev/sdb1, UUID=… or LABEL=…: moi mounts it at {target} at every boot. A disk with a filesystem is used as it is; an empty one is formatted only after you type FORMAT and its name."
            ));
            let answer = run.prompt(&question);
            if answer != "l" {
                break answer;
            }
            for line in here.lines() {
                run.say(&format!("    {line}"));
            }
        };
        if answer.is_empty() {
            run.info(&format!("skipped {target}"));
            continue;
        }
        let device = match (answer.strip_prefix("UUID="), answer.strip_prefix("LABEL=")) {
            (Some(uuid), _) => run.device_by_uuid(uuid).unwrap_or_default(),
            (_, Some(label)) => {
                run.look(&["blkid", "-L", label]).map(|o| o.stdout_str().trim().to_string()).unwrap_or_default()
            }
            _ => answer.clone(),
        };
        if device.is_empty() || !run.host.exists(Path::new(&device)) {
            run.warn(&format!("{answer} is not a block device here: skipped {target}"));
            continue;
        }
        let mut fstype = (*fstype).to_string();
        let current = run.blkid_value(&device, "TYPE");
        if current.is_empty() {
            // an empty device: formatting erases it, so it takes the device's name typed out — `--yes`
            // answers no question here
            let label = if old.label.is_empty() { String::new() } else { format!(" (label {})", old.label) };
            let question = Question::text(
                format!("Format {device} for {target}"),
                format!("Type \"FORMAT {device}\" to format it:"),
                format!("{device} is left as it is and {target} is skipped."),
            )
            .now(format!("{device} has no filesystem."))
            .yes(format!("moi makes an empty {fstype} filesystem on it{label}: whatever is on {device} now is erased, then it is mounted at {target}."))
            .undo("none: what formatting erases cannot be brought back.");
            if !crate::typed::asked(&question, &format!("FORMAT {device}"), |question| Some(run.prompt(question))) {
                run.info(&format!("skipped {target}"));
                continue;
            }
            let mut command = vec!["mkfs", "-t", fstype.as_str()];
            if !old.label.is_empty() {
                command.extend([if fstype == "vfat" { "-n" } else { "-L" }, old.label.as_str()]);
            }
            command.push(device.as_str());
            if !run.act(&command) {
                run.warn(&format!("mkfs failed on {device}: skipped {target}"));
                continue;
            }
        } else if current != fstype {
            run.warn(&format!("{device} already has {current} (the old one was {fstype})"));
            let question = Question::yes_no(
                format!("{device}, which has {current} and not {fstype}"),
                "Use it as it is?",
                format!("{target} is skipped; {device} is left as it is."),
            )
            .now(format!("the old server's {target} was {fstype}; {device} already has a {current} filesystem."))
            .yes(format!("moi mounts {device} at {target} as it is, without formatting: what is on it stays."))
            .undo(crate::restore::undo_text("storage"));
            if !run.confirm(&question, false) {
                continue;
            }
            fstype = current;
        }
        let uuid = run.blkid_value(&device, "UUID");
        if uuid.is_empty() {
            run.warn(&format!("{device} has no UUID: skipped {target}"));
            continue;
        }
        // a data disk that is missing must not keep the machine from booting
        let options = if options.split(',').any(|o| o == "nofail") {
            (*options).to_string()
        } else {
            format!("{options},nofail")
        };
        run.act(&["mkdir", "-p", target]);
        run.fstab_line(&format!("UUID={uuid} {target} {fstype} {options} {dump} {pass}"));
    }
    run.act(&["systemctl", "daemon-reload"]);
    if !run.act(&["mount", "-a"]) {
        let before = fstab_kept
            .map_or_else(|| "there was none before".to_string(), |kept| format!("the fstab as it was is {kept}"));
        run.warn(&format!("`mount -a` failed for some lines of /etc/fstab: `findmnt --verify` names them; {before}"));
    }
}
