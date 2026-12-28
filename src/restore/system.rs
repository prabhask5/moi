//! The phases that rebuild the operating system side: packages, users, files under `/etc` and in
//! home directories, units and cron jobs.

use std::collections::BTreeSet;
use std::path::Path;

use super::Run;
use crate::host::Cmd;
use crate::system::names::{self, Tool};
use crate::system::packages::PackageManager;
use crate::talk::Question;
use std::sync::Arc;

use crate::system::{Family, Service, parts};

/// `KEY="value"` from an os-release file.
fn os_field(text: &str, key: &str) -> String {
    text.lines()
        .find_map(|l| l.strip_prefix(&format!("{key}=")))
        .map(|v| v.trim_matches('"').to_string())
        .unwrap_or_default()
}

pub(super) fn preflight(run: &mut Run<'_>) {
    let old_os = run.snapshot_file("meta/os-release");
    let new_os = run.host.read_to_string(Path::new("/etc/os-release")).unwrap_or_default();
    let (old_name, new_name) = (os_field(&old_os, "PRETTY_NAME"), os_field(&new_os, "PRETTY_NAME"));
    let old_host = run.snapshot_file("meta/hostname").trim().to_string();
    let here = crate::host::short_hostname(run.host.as_ref());
    run.say(&format!(
        "  Source machine : {old_host}  captured {}",
        crate::state::history::local(run.host.as_ref(), &run.captured_at())
    ));
    run.say(&format!("  Source OS      : {old_name}"));
    run.say(&format!("  This machine   : {here} — {new_name}"));
    if old_name != new_name {
        run.warn("the operating system differs: package names and repositories may not match exactly; review the packages phase");
    }
    // architecture and memory: what will not fit should be known before anything is installed
    let arch = |cpu: &str| {
        cpu.lines().find_map(|l| l.strip_prefix("Architecture:")).map(|a| a.trim().to_string()).unwrap_or_default()
    };
    let old_arch = arch(&run.snapshot_file("meta/cpu"));
    let new_arch = run.look(&["uname", "-m"]).map(|o| o.stdout_str().trim().to_string()).unwrap_or_default();
    if !old_arch.is_empty() && !new_arch.is_empty() && old_arch != new_arch {
        run.warn(&format!(
            "the CPU architecture differs ({old_arch} → {new_arch}): container images must exist for {new_arch}"
        ));
    }
    let containers = serde_json::from_str::<serde_json::Value>(&run.snapshot_file("docker/containers.json"))
        .ok()
        .and_then(|v| v.as_array().map(Vec::len))
        .unwrap_or(0);
    let stacks = serde_json::from_str::<serde_json::Value>(&run.snapshot_file("docker/compose-projects.json"))
        .ok()
        .and_then(|v| v.as_array().map(Vec::len))
        .unwrap_or(0);
    let units = run.snapshot_lines("systemd/custom-units.txt").iter().filter(|u| !u.ends_with(".conf")).count();
    run.say(&format!("  Containers: {containers}  stacks: {stacks}  custom units: {units}"));
    for sentence in [run.system.untested(), run.system.advice()].into_iter().flatten() {
        run.info(&sentence);
    }
    // what the old server used and this machine cannot do is known before anything changes
    if let Some(old) = run.old.as_ref().map(|loaded| loaded.config.clone()) {
        let findings = parts::survey(run.host.as_ref(), &run.system, Some(&old));
        for finding in findings.iter().filter(|f| f.in_use && f.state == parts::State::NotHere) {
            run.warn(&format!(
                "{} will not work on this machine: {}",
                finding.title,
                finding.why.as_deref().unwrap_or_default()
            ));
        }
    }
    // the base tools: curl and restic, and on apt what its repositories' keys are checked with
    match run.system.installer(run.host.as_ref()) {
        Ok(manager) => {
            if let Some(refresh) = manager.refresh() {
                run.act_cmd(refresh);
            }
            let cells: Vec<names::Cell> =
                [Tool::Curl, Tool::Restic].iter().filter_map(|tool| names::cell(&run.system, *tool)).collect();
            let first: Vec<&str> = cells.iter().flat_map(|cell| cell.first.iter().copied()).collect();
            let mut base: Vec<&str> = cells.iter().flat_map(|cell| cell.packages.iter().copied()).collect();
            if manager.family() == Family::Debian {
                base.splice(1..1, ["ca-certificates", "gnupg"]);
            }
            if !first.is_empty() {
                run.install(&first);
            }
            if !base.is_empty() {
                run.install(&base);
            }
        }
        Err(why) => run.warn(&format!("nothing is installed on this machine: {why}")),
    }
}

/// The repositories, the packages the user chose and the holds, where the old server and this machine
/// have the same package manager.
fn from_the_list(run: &mut Run<'_>, manager: &dyn PackageManager) {
    let name = manager.family().manager();
    let repositories = manager.repositories();
    // the release: its code name where the system has one, its version otherwise
    let release = |text: &str| match os_field(text, "VERSION_CODENAME") {
        codename if codename.is_empty() => os_field(text, "VERSION_ID"),
        codename => codename,
    };
    let old = release(&run.snapshot_file("meta/os-release"));
    let new = release(&run.host.read_to_string(Path::new("/etc/os-release")).unwrap_or_default());
    let same = old == new;
    let question = Question::yes_no(
        format!("The old server's {name} sources (where packages come from)"),
        "Copy them anyway?",
        format!("this machine keeps its own {name} sources; the old ones stay in the bundle."),
    )
    .now(format!("the old server ran release {old}, this machine runs {new}: sources written for {old} may not fit {new}."))
    .yes(format!("moi copies the old {name} sources and third-party repositories here: packages may then come from the wrong release."))
    .undo(crate::restore::undo_text("packages"));
    if same || run.confirm(&question, false) {
        for path in repositories.replace {
            run.restore_path(path, false);
        }
        for path in repositories.add {
            run.restore_path(path, true);
        }
        if same {
            for path in repositories.same_release {
                run.restore_path(path, false);
            }
        }
    } else {
        let kept = repositories.replace.iter().chain(repositories.add).next().copied().unwrap_or_default();
        run.info(&format!(
            "kept this machine's {name} sources; the old third-party repositories are in the bundle under files{kept}"
        ));
    }
    if let Some(refresh) = manager.refresh() {
        let line = refresh.line();
        if !run.act_cmd(refresh) {
            run.warn(&format!("`{line}` reported errors (a third-party repository may need attention)"));
        }
    }
    let wanted: BTreeSet<String> = run
        .snapshot_lines(&format!("packages/{name}-manual.txt"))
        .into_iter()
        .filter(|p| !manager.of_the_machine(p))
        .collect();
    // what this machine's repositories do not have is listed, not fatal
    let available = manager.available(run.host.as_ref(), &wanted, run.dry());
    let (install, missing): (Vec<String>, Vec<String>) = match &available {
        Some(available) => wanted.iter().cloned().partition(|p| available.contains(p)),
        None => (wanted.iter().cloned().collect(), Vec::new()),
    };
    run.info(&format!("installing {} {name} packages", install.len()));
    // the way back takes out again what this machine did not have before
    let here: BTreeSet<String> = manager
        .installed(&crate::system::packages::Read { host: run.host.as_ref(), scratch: None })
        .unwrap_or_default()
        .into_iter()
        .map(|p| p.name)
        .collect();
    let new: Vec<String> = install.iter().filter(|p| !here.contains(*p)).cloned().collect();
    if !new.is_empty() {
        run.way_back(crate::undo::Action::Packages { remove: new });
    }
    let names: Vec<&str> = install.iter().map(String::as_str).collect();
    if !names.is_empty() && !run.install(&names) {
        run.warn("installing them together failed: trying one by one");
        let mut failed = false;
        for name in &names {
            if !run.install(&[name]) {
                run.warn(&format!("  could not install {name}"));
                failed = true;
            }
        }
        if let (true, Some(hint)) = (failed, manager.when_install_fails()) {
            run.info(hint);
        }
    }
    if !missing.is_empty() {
        run.warn(&format!("not available in this machine's repositories: {}", missing.join(" ")));
        if manager.family() == Family::Arch {
            run.info("pacman installs what its lists have: a package from the AUR, or from a repository whose list was never fetched, is yours to build or to fetch (`pacman -Syu`)");
        }
    }
    let holds = run.snapshot_lines(&format!("packages/{name}-hold.txt"));
    let holds: Vec<&str> = holds.iter().map(String::as_str).filter(|h| !manager.of_the_machine(h)).collect();
    if !holds.is_empty() {
        match manager.hold(&holds) {
            Some(hold) => {
                run.act_cmd(hold);
            }
            None => run.info(&format!(
                "held on the old server: {} ({name} holds a package through its configuration file, which the repositories' files brought back)",
                holds.join(" ")
            )),
        }
    }
}

pub(super) fn packages(run: &mut Run<'_>) {
    let old = Family::from_word(run.snapshot_file("packages/family").trim());
    match (old, run.system.installer(run.host.as_ref())) {
        (Some(old), Ok(manager)) if manager.family() == old && run.crossing.is_some() => run.warn(&format!(
            "the old server ran {} and this machine runs {}: package names and versions differ between them, so none is installed from the old list, and this machine keeps its own repositories. The list is in the bundle under snapshot/packages/{}-manual.txt",
            run.old_system.name,
            run.system.name,
            old.manager()
        )),
        (Some(old), Ok(manager)) if manager.family() == old => from_the_list(run, manager.as_ref()),
        (Some(old), Ok(manager)) => run.warn(&format!(
            "the old server used {} and this machine has {}: packages have other names there, so none is installed from the old list. It is in the bundle under snapshot/packages/{}-manual.txt",
            old.manager(),
            manager.family().manager(),
            old.manager()
        )),
        (Some(old), Err(why)) => run.warn(&format!(
            "the old server used {}; {why}: packages are listed in the bundle under snapshot/packages",
            old.manager()
        )),
        (None, _) => run.info("the old server's packages were not recorded"),
    }
    // snaps (never the runtime ones snapd brings itself)
    if run.have("snap") {
        for line in run.snapshot_lines("packages/snap.txt") {
            let mut cells = line.split('\t');
            let (name, channel, notes) =
                (cells.next().unwrap_or_default(), cells.next().unwrap_or_default(), cells.next().unwrap_or_default());
            if name.is_empty()
                || name.starts_with("core")
                || ["snapd", "bare", "gtk-common-themes"].contains(&name)
                || name.starts_with("gnome-")
            {
                continue;
            }
            let channel_arg = format!("--channel={channel}");
            let mut command = vec!["snap", "install", name];
            if !channel.is_empty() {
                command.push(&channel_arg);
            }
            if notes.contains("classic") {
                command.push("--classic");
            }
            if !run.act(&command) {
                run.warn(&format!("snap {name} failed"));
            }
        }
    }
    let pipx = run.snapshot_lines("packages/pipx.txt");
    if !pipx.is_empty() {
        if !run.have("pipx") {
            run.install_tool(Tool::Pipx, "packages");
        }
        for line in &pipx {
            if let Some(package) = line.split_whitespace().next() {
                run.act(&["pipx", "install", package]);
            }
        }
    }
    let npm: Vec<String> =
        run.snapshot_lines("packages/npm-global.txt").into_iter().filter(|p| p != "npm" && p != "corepack").collect();
    if !npm.is_empty() && (run.have("npm") || run.dry()) {
        let mut command = vec!["npm", "install", "-g"];
        command.extend(npm.iter().map(String::as_str));
        run.act(&command);
    }
    // binaries someone put into /usr/local/bin by hand cannot come from anywhere but their owner
    let manual: Vec<String> = run
        .snapshot_lines("packages/usr-local-bin.tsv")
        .iter()
        .filter_map(|l| {
            let (path, kind) = l.split_once('\t')?;
            (!kind.contains("script")
                && !kind.contains("text")
                && !kind.contains("symbolic")
                && !run.captured(path)
                && !path.ends_with("/moi"))
            .then(|| path.rsplit('/').next().unwrap_or(path).to_string())
        })
        .collect();
    if !manual.is_empty() {
        run.warn(&format!(
            "installed by hand on the old server and not captured — reinstall yourself: {}",
            manual.join(" ")
        ));
    }
}

/// name:x:id:… lines of this machine.
fn local(run: &Run<'_>, file: &str) -> Vec<Vec<String>> {
    run.host
        .read_to_string(Path::new(file))
        .unwrap_or_default()
        .lines()
        .map(|l| l.split(':').map(str::to_string).collect())
        .collect()
}

pub(super) fn users(run: &mut Run<'_>) {
    let old_groups: Vec<Vec<String>> =
        run.snapshot_lines("users/groups.group").iter().map(|l| l.split(':').map(str::to_string).collect()).collect();
    let old_users: Vec<Vec<String>> =
        run.snapshot_lines("users/users.passwd").iter().map(|l| l.split(':').map(str::to_string).collect()).collect();
    let field = |row: &[String], i: usize| row.get(i).cloned().unwrap_or_default();
    // groups of people (system groups come with their packages), with their old ids where free
    let mut groups = local(run, "/etc/group");
    for group in old_groups.iter().filter(|g| field(g, 2).parse::<u32>().is_ok_and(|gid| gid >= 1000)) {
        let (name, gid) = (field(group, 0), field(group, 2));
        if groups.iter().any(|g| field(g, 0) == name) {
            continue;
        }
        if groups.iter().any(|g| field(g, 2) == gid) {
            run.warn(&format!("gid {gid} is taken here: creating group {name} with a new one"));
            run.act(&["groupadd", &name]);
        } else {
            run.act(&["groupadd", "-g", &gid, &name]);
        }
        groups.push(vec![name, "x".into(), gid]);
    }
    let shadow = run.host.read_to_string(&run.files.join("etc/shadow")).unwrap_or_default();
    let mut users = local(run, "/etc/passwd");
    for user in &old_users {
        let (name, uid, gid, gecos, home, shell) =
            (field(user, 0), field(user, 2), field(user, 3), field(user, 4), field(user, 5), field(user, 6));
        if uid == "0" || name.is_empty() {
            continue;
        }
        // moi's own second name for the user's account: `moi ssh up` makes it again with the sign-in
        if crate::ssh::is_access_alias(&gecos) {
            run.info(&format!("{name}: moi's second name for the account whose home is {home}, for Cloudflare Access's sign-in: not restored, `moi ssh up` makes it again"));
            continue;
        }
        match users.iter().find(|u| field(u, 0) == name) {
            Some(existing) => {
                if field(existing, 2) != uid {
                    run.warn(&format!(
                        "user {name} exists here with uid {} (was {uid}): file ownership may need a chown",
                        field(existing, 2)
                    ));
                }
            }
            None => {
                if users.iter().any(|u| field(u, 2) == uid) {
                    run.warn(&format!("uid {uid} is taken here: skipping user {name}"));
                    continue;
                }
                if !groups.iter().any(|g| field(g, 2) == gid) {
                    run.act(&["groupadd", "-g", &gid, &name]);
                    groups.push(vec![name.clone(), "x".into(), gid.clone()]);
                }
                run.act(&["useradd", "-u", &uid, "-g", &gid, "-d", &home, "-m", "-s", &shell, "-c", &gecos, &name]);
                users.push(user.clone());
            }
        }
        // the password they had (a locked account stays locked)
        let hash = shadow
            .lines()
            .find_map(|l| l.strip_prefix(&format!("{name}:")))
            .and_then(|rest| rest.split(':').next())
            .unwrap_or_default();
        if !hash.is_empty() && !hash.starts_with('!') && hash != "*" {
            // on standard input: a hash on a command line is in the process list and in logs
            if !run.act_cmd(Cmd::new("chpasswd").arg("-e").stdin(format!("{name}:{hash}\n").into_bytes())) {
                run.warn(&format!("could not set the password of {name}"));
            }
        }
    }
    // memberships. A system group whose package comes later (docker, incus-admin) is created now: the
    // package adopts a group that exists
    let admin = run.system.admin_group();
    for group in &old_groups {
        let mut name = field(group, 0);
        let members = field(group, 3);
        // the group that may become root has another name here: its members go into this system's
        if crate::system::ADMIN_GROUPS.contains(&name.as_str())
            && name != admin
            && run.old_system.family != run.system.family
            && !members.is_empty()
        {
            run.info(&format!("members of {name} (may become root there) go into {admin}, its name here"));
            name = admin.to_string();
        }
        if !groups.iter().any(|g| field(g, 0) == name) {
            if !members.split(',').any(|m| users.iter().any(|u| field(u, 0) == m))
                || !run.act(&["groupadd", "-r", &name])
            {
                continue;
            }
            groups.push(vec![name.clone(), "x".into(), String::new()]);
        }
        let already: Vec<String> = local(run, "/etc/group")
            .iter()
            .find(|g| field(g, 0) == name)
            .map(|g| field(g, 3).split(',').map(str::to_string).collect())
            .unwrap_or_default();
        for member in field(group, 3).split(',').filter(|m| !m.is_empty()) {
            if users.iter().any(|u| field(u, 0) == member) && !already.iter().any(|a| a == member) {
                run.act(&["usermod", "-aG", &name, member]);
            }
        }
    }
}

pub(super) fn home(run: &mut Run<'_>) {
    // each home once: accounts that share one are named together, and moi's own second name for an
    // account is none of them
    let mut homes: Vec<(String, Vec<String>)> = Vec::new();
    for line in run.snapshot_lines("users/users.passwd") {
        let cells: Vec<&str> = line.split(':').collect();
        let (Some(name), Some(home)) = (cells.first(), cells.get(5)) else { continue };
        if cells.get(4).is_some_and(|comment| crate::ssh::is_access_alias(comment)) {
            continue;
        }
        match homes.iter_mut().find(|(h, _)| h == home) {
            Some((_, names)) => names.push((*name).to_string()),
            None => homes.push(((*home).to_string(), vec![(*name).to_string()])),
        }
    }
    for (home, names) in homes {
        if run.captured(&home) {
            match names.as_slice() {
                [one] => run.info(&format!("{one}: {home}")),
                more => run.info(&format!("{}: {home}, which they share, put back once", more.join(" and "))),
            }
            run.restore_path(&home, false);
        }
    }
}

pub(super) fn dirs(run: &mut Run<'_>) {
    let trees = run.vol.join("trees");
    let databases = super::apps::database_dirs(run);
    let (users, groups) = (run.ids("/etc/passwd"), run.ids("/etc/group"));
    for file in run.host.read_dir(&trees).unwrap_or_default() {
        let rows: Vec<Vec<String>> = run
            .host
            .read_to_string(&trees.join(&file))
            .unwrap_or_default()
            .lines()
            .map(|l| l.split('\t').map(str::to_string).collect())
            .filter(|r: &Vec<String>| r.len() == 4)
            .collect();
        let Some(root) = rows.first().map(|r| r[3].clone()) else { continue };
        // the inside of a database's data directory is the database's to create
        let rows: Vec<Vec<String>> = rows
            .into_iter()
            .filter(|r| !databases.iter().any(|d| r[3] != *d && crate::backup::under(&r[3], d)))
            .collect();
        if !run.host.exists(Path::new(&root)) && run.dry() {
            run.step(
                format!("{root} is not on this machine"),
                format!("would create {} directories under {root} (it does not exist here yet)", rows.len()),
                None,
            );
            continue;
        }
        if !run.host.exists(Path::new(&root)) {
            run.warn(&format!("{root} does not exist here (mount it first): its directory tree is skipped"));
            continue;
        }
        let missing: Vec<&Vec<String>> = rows.iter().filter(|r| !run.host.exists(Path::new(&r[3]))).collect();
        if missing.is_empty() {
            run.ok(&format!("{root}: structure already complete"));
            continue;
        }
        let question = Question::yes_no(
            format!("{} directories of the old server's under {root}", missing.len()),
            "Make them?",
            "they are not made; the data phase makes what it puts back, with other owners where users differ.".to_string(),
        )
        .now(format!("the old server had them, with their owners and modes; they are not under {root} here."))
        .yes("moi makes them, empty, with the old owners and modes, so that the data and the apps find them as they were.")
        .undo(crate::restore::undo_text("dirs"));
        if !run.confirm(&question, true) {
            continue;
        }
        if run.dry() {
            run.step(
                format!("{} directories of the old server's are not under {root}", missing.len()),
                format!("would create {} directories under {root}", missing.len()),
                None,
            );
            continue;
        }
        let mut created = 0;
        for row in &missing {
            let path = Path::new(&row[3]);
            let mode = u32::from_str_radix(&row[0], 8).unwrap_or(0o755);
            if run.host.create_dir_all(path, mode).is_ok() {
                let _ = run.host.set_mode(path, mode);
                let _ = run.host.set_owner(
                    path,
                    users.get(&row[1]).copied().unwrap_or(0),
                    groups.get(&row[2]).copied().unwrap_or(0),
                );
                created += 1;
                run.way_back(crate::undo::Action::DirGone { path: row[3].clone() });
            }
        }
        run.ok(&format!("{root}: created {created} directories"));
    }
}

/// `/etc` paths other phases put back (or that must never be copied between machines).
const ELSEWHERE: [&str; 34] = [
    "/etc/os-release",
    "/etc/localtime",
    "/etc/timezone",
    "/etc/fstab",
    "/etc/passwd",
    "/etc/group",
    "/etc/shadow",
    "/etc/gshadow",
    "/etc/hostname",
    "/etc/machine-id",
    "/etc/netplan",
    "/etc/NetworkManager/system-connections",
    "/etc/systemd/network",
    "/etc/sysconfig/network-scripts",
    "/etc/sysconfig/network",
    "/etc/network/interfaces",
    "/etc/network/interfaces.d",
    "/etc/apt",
    "/etc/yum.repos.d",
    "/etc/pki/rpm-gpg",
    "/etc/zypp/repos.d",
    "/etc/zypp/locks",
    "/etc/pacman.conf",
    "/etc/pacman.d/mirrorlist",
    "/etc/pacman.d/gnupg",
    "/etc/cron.d",
    "/etc/crontab",
    "/etc/anacrontab",
    "/etc/systemd/system",
    "/etc/moi",
    // the login screen: the moi phase sets it up for this machine and records what it turns off here
    "/etc/profile.d/moi.sh",
    "/etc/docker",
    "/etc/resolv.conf",
    "/etc/mtab",
];

/// `/etc` paths that are a system's own machinery whether or not a package owns each file in them:
/// what its installer and its tools wrote for its boot loader, its sign-in, its libraries, its
/// certificates and its package manager. Between two families they mean different things (a link in
/// `/etc/alternatives` leads to a program that is somewhere else here), so they are never copied from
/// one family to another.
const OF_THE_SYSTEM: [&str; 30] = [
    "/etc/alternatives",
    "/etc/default/grub",
    "/etc/default/grub.d",
    "/etc/grub.d",
    "/etc/grub2.cfg",
    "/etc/kernel",
    "/etc/initramfs-tools",
    "/etc/dracut.conf.d",
    "/etc/mkinitcpio.conf",
    "/etc/mkinitcpio.d",
    "/etc/pam.d",
    "/etc/nsswitch.conf",
    "/etc/authselect",
    "/etc/selinux",
    "/etc/apparmor",
    "/etc/apparmor.d",
    "/etc/ld.so.conf",
    "/etc/ld.so.conf.d",
    "/etc/ssl",
    "/etc/pki",
    "/etc/ca-certificates",
    "/etc/ca-certificates.conf",
    "/etc/dpkg",
    "/etc/dnf",
    "/etc/rpm",
    "/etc/zypp",
    "/etc/pacman.d",
    "/etc/init.d",
    "/etc/update-motd.d",
    "/etc/cloud",
];

/// Why a file of /etc stays as this system has it whoever owns it, by its name alone: what package
/// updates leave beside a configuration file, the alternatives, what says which release this is, and,
/// on a system of another family, its own machinery.
fn stays(path: &str, other_family: bool) -> Option<&'static str> {
    const LEFT_BY_UPDATES: [&str; 8] =
        [".dpkg-old", ".dpkg-dist", ".dpkg-new", ".ucf-old", ".ucf-dist", ".rpmnew", ".rpmsave", ".pacnew"];
    const RELEASE: [&str; 6] =
        ["/etc/debian_version", "/etc/os-release", "/etc/lsb-release", "/etc/issue", "/etc/issue.net", "/etc/.updated"];
    if LEFT_BY_UPDATES.iter().any(|end| path.ends_with(end)) {
        Some("copies package updates left beside a configuration file")
    } else if path == "/etc/alternatives" || path.starts_with("/etc/alternatives/") {
        Some("the system's alternatives, which its packages set")
    } else if RELEASE.contains(&path) {
        Some("what says which release this is")
    } else if other_family && OF_THE_SYSTEM.iter().any(|own| Path::new(path).starts_with(own)) {
        Some("the machinery of this system, of another family than the old server's")
    } else {
        None
    }
}

pub(super) fn config(run: &mut Run<'_>) {
    // Everything under /etc the snapshot kept is there because it is the server's own: files the user
    // wrote, package configuration they changed, what units and scripts read. All of it comes back,
    // except what has a phase of its own.
    let etc = run.files.join("etc");
    let mut names = run.host.read_dir(&etc).unwrap_or_default();
    names.sort();
    let paths: Vec<String> = names.into_iter().map(|n| format!("/etc/{n}")).collect();
    let mut restored = 0;
    // of /etc, what is the user's comes back: files no package owns, and package configuration files
    // the user changed. A package's file as the package has it stays as this system's package has it,
    // and on another system than the old server's every file a package owns stays
    let read = crate::system::packages::Read { host: run.host.as_ref(), scratch: None };
    let aliases = crate::system::packages::Aliases::read(run.host.as_ref());
    let owned = run.system.manager().and_then(|m| m.owned(&read, aliases, &|path| path.starts_with("/etc/")));
    if owned.is_none() {
        run.info("the packages of this system cannot be read: every file of /etc the snapshot kept is put back, the packages' own among them");
    }
    let host = Arc::clone(run.host);
    let files = run.files.clone();
    let crossing = run.crossing.is_some();
    let kept: std::cell::RefCell<std::collections::BTreeMap<&'static str, Vec<String>>> =
        std::cell::RefCell::new(std::collections::BTreeMap::new());
    let other_family = run.crossing == Some(crate::system::Crossing::Family);
    let theirs = |target: &Path| {
        let path = target.to_string_lossy();
        let why = stays(&path, other_family).or_else(|| {
            let owned = owned.as_ref()?;
            if let Some(conffile) = owned.conffiles.iter().find(|c| c.path == path) {
                let data = host.read(&files.join(path.trim_start_matches('/'))).unwrap_or_default();
                return match (crossing, conffile.differs(&data)) {
                    (true, _) => Some("package files, which on another system are its packages' own"),
                    (false, true) => None,
                    (false, false) => Some("package configuration nobody changed"),
                };
            }
            owned.owns(host.as_ref(), &path).then_some(if crossing {
                "package files, which on another system are its packages' own"
            } else {
                "package files nobody changes"
            })
        });
        match why {
            Some(why) => {
                kept.borrow_mut().entry(why).or_default().push(path.into_owned());
                false
            }
            None => true,
        }
    };
    for path in paths {
        if ELSEWHERE.contains(&path.as_str()) {
            continue;
        }
        // a directory that is only partly someone else's: take what is not
        if ELSEWHERE.iter().any(|e| e.starts_with(&format!("{path}/"))) {
            for child in run.host.read_dir(&run.files.join(path.trim_start_matches('/'))).unwrap_or_default() {
                let child = format!("{path}/{child}");
                if !ELSEWHERE.contains(&child.as_str()) {
                    restored += run.restore_path_where(&child, false, &theirs);
                }
            }
            continue;
        }
        restored += run.restore_path_where(&path, false, &theirs);
    }
    for (why, paths) in kept.into_inner() {
        run.info(&format!(
            "{} of /etc {} as {} has {}: {why} (the old server's {} in the bundle under snapshot/files): {}{}",
            if paths.len() == 1 { "1 file".to_string() } else { format!("{} files", paths.len()) },
            if paths.len() == 1 { "stays" } else { "stay" },
            run.system.name,
            if paths.len() == 1 { "it" } else { "them" },
            if paths.len() == 1 { "is" } else { "are" },
            paths.iter().take(8).cloned().collect::<Vec<_>>().join(" "),
            if paths.len() > 8 { " …" } else { "" }
        ));
    }
    run.info(&format!(
        "{restored} files under /etc{}",
        if run.dry() { " would be put back" } else { " put back (what they replaced is next to them as *.pre-moi)" }
    ));

    let old_host = run.snapshot_file("meta/hostname").trim().split('.').next().unwrap_or_default().to_string();
    if !old_host.is_empty()
        && old_host != crate::host::short_hostname(run.host.as_ref())
        && run.confirm(
            &Question::yes_no(
                format!("This machine's name: {old_host}, as the old server's"),
                "Give it the old server's name?",
                format!("it keeps the name {}; configuration files and monitors that name {old_host} no longer match it.", crate::host::short_hostname(run.host.as_ref())),
            )
            .now(format!("this machine is called {}.", crate::host::short_hostname(run.host.as_ref())))
            .yes(format!("moi runs `hostnamectl set-hostname {old_host}`: names in configuration files, monitors and backups keep matching."))
            .undo(crate::restore::undo_text("config"))
            ,
            true,
        )
    {
        let now = crate::host::short_hostname(run.host.as_ref());
        run.act(&["hostnamectl", "set-hostname", &old_host]);
        run.way_back(crate::undo::Action::Hostname { name: now });
    }
    let zone = run.snapshot_file("meta/timezone").trim().to_string();
    let zone_now = crate::host::timezone(run.host.as_ref()).unwrap_or_default();
    if !zone.is_empty() && zone != zone_now {
        run.act(&["timedatectl", "set-timezone", &zone]);
        if !zone_now.is_empty() {
            run.way_back(crate::undo::Action::Timezone { name: zone_now });
        }
    }
    run.act(&["sysctl", "--system"]);
    if !run.dry() && run.have("visudo") && run.look(&["visudo", "-c"]).is_some_and(|o| o.status != 0) {
        run.warn("the sudoers files do not validate — fix /etc/sudoers.d (the previous files are *.pre-moi) before logging out");
    }
    // sshd: only a configuration that parses is loaded, and only when asked
    if run.have("sshd") && !run.dry() {
        if run.look(&["sshd", "-t"]).is_some_and(|o| o.status == 0) {
            // the unit is `ssh` on Debian and Ubuntu and `sshd` everywhere else
            let unit = run.system.unit_or_usual(run.host.as_ref(), Service::Ssh);
            let question = Question::yes_no(
                "SSH with the old server's settings",
                "Reload SSH with them now?",
                "SSH keeps its settings until the next reboot, and then takes the old server's.",
            )
            .now("the old server's SSH settings are back in /etc/ssh, and they check out (`sshd -t`); SSH still runs with this machine's.")
            .yes(format!("moi reloads {unit}: new SSH logins take the old server's settings. If they allow keys only, your key must be in ~/.ssh/authorized_keys (the home phase put it back); this session stays open."))
            .undo(crate::restore::undo_text("config"));
            if run.confirm(&question, true) {
                run.act(&["systemctl", "reload", unit]);
                run.way_back(crate::undo::Action::Reload { unit: unit.to_string() });
            }
        } else {
            run.warn("the restored sshd configuration does not pass `sshd -t`: not reloaded. The previous files are *.pre-moi");
        }
    } else if run.dry() {
        let unit = run.system.unit_or_usual(run.host.as_ref(), Service::Ssh);
        run.say(&format!(
            "    [dry-run] sshd -t, then (after asking) systemctl reload {}",
            unit.trim_end_matches(".service")
        ));
    }
    // the network is shown, never applied: interface names differ between machines
    let kept = "/var/lib/moi/restore/network-old";
    let mut found: Vec<(&str, &str)> = Vec::new();
    for (path, what, then) in NETWORK {
        if !run.captured(path) {
            continue;
        }
        found.push((what, then));
        if run.dry() {
            continue;
        }
        let source = run.files.join(path.trim_start_matches('/'));
        let target = Path::new(kept).join(path.trim_start_matches("/etc/"));
        let files: Vec<(std::path::PathBuf, std::path::PathBuf)> =
            if run.host.metadata(&source).is_ok_and(|m| m.kind == crate::host::FileKind::Dir) {
                let names = run.host.read_dir(&source).unwrap_or_default();
                names.into_iter().map(|name| (source.join(&name), target.join(&name))).collect()
            } else {
                vec![(source, target)]
            };
        for (from, to) in files {
            if let (Ok(content), Some(dir)) = (run.host.read(&from), to.parent()) {
                let _ = run.host.create_dir_all(dir, 0o700);
                let _ = run.host.write(&to, &content, 0o600);
            }
        }
    }
    if !found.is_empty() {
        let old: Vec<String> = run
            .snapshot_lines("network/links.txt")
            .iter()
            .filter_map(|l| l.split_whitespace().next().map(str::to_string))
            .collect();
        run.warn("the network configuration is NOT applied (interface names differ between machines)");
        run.info(&format!("old interfaces: {}", old.join(" ")));
        for (what, then) in found {
            run.info(&format!("the old {what} files are in {kept}: adapt them (static address, …), then {then}"));
        }
    }
}

/// Where systems keep their network configuration: the path, what it is called, and how its owner
/// puts a changed file in force. None of it is ever copied back; all of it is kept for reading.
const NETWORK: [(&str, &str, &str); 7] = [
    ("/etc/netplan", "netplan", "`netplan try`"),
    (
        "/etc/NetworkManager/system-connections",
        "NetworkManager",
        "`nmcli connection reload` (passwords in them were masked in the snapshot)",
    ),
    ("/etc/systemd/network", "systemd-networkd", "`networkctl reload`"),
    ("/etc/sysconfig/network-scripts", "ifcfg", "`nmcli connection reload`"),
    ("/etc/sysconfig/network", "ifcfg (wicked)", "`wicked ifreload all`"),
    ("/etc/network/interfaces", "ifupdown", "`ifreload -a` or a reboot"),
    ("/etc/network/interfaces.d", "ifupdown", "`ifreload -a` or a reboot"),
];

pub(super) fn scripts(run: &mut Run<'_>) {
    let mut paths: Vec<String> = run.old.as_ref().map(|l| l.config.capture.script_dirs.clone()).unwrap_or_default();
    paths.extend(run.snapshot_lines("scripts/referenced.txt"));
    paths.extend(run.old.as_ref().map(|l| l.config.capture.extra.clone()).unwrap_or_default());
    // a script inside a directory that comes back whole is not named again
    let mut done: Vec<String> = Vec::new();
    for path in paths {
        if done.iter().any(|d| crate::backup::under(&path, d)) {
            continue;
        }
        run.restore_path(&path, false);
        done.push(path);
    }
}

pub(super) fn systemd(run: &mut Run<'_>) {
    // the unit moi installs has its own phase
    let mut custom: Vec<String> = Vec::new();
    for file in run.snapshot_lines("systemd/custom-units.txt") {
        if file.ends_with("/moi.service") {
            continue;
        }
        run.restore_path(&file, false);
        if !file.ends_with(".conf") {
            custom.push(file.rsplit('/').next().unwrap_or(&file).to_string());
        }
    }
    run.act(&["systemctl", "daemon-reload"]);
    let enabled = run.snapshot_lines("systemd/enabled-units.txt");
    for unit in &enabled {
        if unit.contains("@.")
            || unit.starts_with("snap")
            || unit.starts_with("cloud-")
            || unit.starts_with("getty")
            || unit == "moi.service"
        {
            continue;
        }
        // a service whose unit has another name here (ssh and sshd, cron and crond) is enabled under it
        let here = Service::of(unit).map(|service| run.system.unit_or_usual(run.host.as_ref(), service));
        let unit = &here.map_or_else(|| unit.clone(), str::to_string);
        // only units that exist here (their package may not be installed) and are not enabled yet
        if !run.dry() {
            let known = run
                .look(&["systemctl", "list-unit-files", unit, "--no-legend"])
                .is_some_and(|o| !o.stdout_str().trim().is_empty());
            let on = run.look(&["systemctl", "is-enabled", "--quiet", unit]).is_some_and(|o| o.status == 0);
            if !known || on {
                continue;
            }
        }
        if run.act(&["systemctl", "enable", unit]) {
            run.way_back(crate::undo::Action::Unit { unit: unit.clone(), active: None, enabled: Some(false) });
        } else {
            run.warn(&format!("could not enable {unit}"));
        }
    }
    // Beszel's agent is started by the metrics phase, once its token for the hub is back: it is never
    // in a snapshot, and without it the unit cannot start
    let start: Vec<&String> =
        custom.iter().filter(|u| enabled.contains(u) && u.as_str() != crate::beszel::agent::SERVICE).collect();
    if !start.is_empty() {
        run.say(&format!("  custom units: {}", custom.join(" ")));
        let question = Question::yes_no(
            "The old server's own services and timers",
            "Start them now?",
            "they start at the next boot.",
        )
        .now(format!(
            "{} are back and enabled, and not running yet.",
            start.iter().map(|u| u.as_str()).collect::<Vec<_>>().join(", ")
        ))
        .yes("moi starts them now, as they ran on the old server.")
        .undo(crate::restore::undo_text("systemd"));
        if run.confirm(&question, true) {
            for unit in start {
                if run.act(&["systemctl", "restart", unit]) {
                    run.way_back(crate::undo::Action::Unit {
                        unit: unit.clone(),
                        active: Some(false),
                        enabled: Some(false),
                    });
                } else {
                    run.warn(&format!("{unit} failed to start"));
                }
            }
        }
    }
}

pub(super) fn cron(run: &mut Run<'_>) {
    // two machines backing up into one repository is how repositories get damaged: say so first
    let mut jobs = String::new();
    for name in run.host.read_dir(&run.snap.join("cron")).unwrap_or_default().iter().filter(|n| n.ends_with(".crontab"))
    {
        jobs.push_str(&run.snapshot_file(&format!("cron/{name}")));
    }
    for file in ["etc/crontab"].iter().map(|f| run.files.join(f)).chain(
        run.host
            .read_dir(&run.files.join("etc/cron.d"))
            .unwrap_or_default()
            .into_iter()
            .map(|n| run.files.join("etc/cron.d").join(n)),
    ) {
        jobs.push_str(&run.host.read_to_string(&file).unwrap_or_default());
    }
    let backups: Vec<&str> = jobs
        .lines()
        .filter(|l| !l.trim_start().starts_with('#'))
        .filter(|l| ["backup", "restic", "rclone", "borg", "kopia"].iter().any(|w| l.to_lowercase().contains(w)))
        .collect();
    if !backups.is_empty() {
        run.warn("these backup jobs will start running on THIS machine:");
        for job in &backups {
            run.say(&format!("      {job}"));
        }
        run.info("if the OLD server still runs its backup into the same repository, switch one of them off first");
        let question = Question::yes_no(
            "The old server's scheduled jobs (cron), with backup jobs among them",
            "Put them back?",
            "no scheduled job comes back now; `moi restore --only cron` asks again.",
        )
        .now("the jobs above back up somewhere: if the old server still runs, both machines would write into the same backups, which damages them.")
        .yes("moi puts every crontab and /etc/cron.* back: the jobs above run on this machine from now on. Switch off the old server's first.")
        .undo(crate::restore::undo_text("cron"));
        if !run.confirm(&question, true) {
            return;
        }
    }
    // a system that came without cron (Arch, a minimal Fedora) gets it, or the jobs would never run;
    // and cron runs from now on, not from the next boot, where its package came enabled and stopped
    if !jobs.trim().is_empty() && (run.have("crontab") || run.install_tool(Tool::Cron, "cron")) {
        let unit = run.system.unit_or_usual(run.host.as_ref(), Service::Cron);
        run.act(&["systemctl", "enable", "--now", unit]);
    }
    let users = run.ids("/etc/passwd");
    for name in run.host.read_dir(&run.snap.join("cron")).unwrap_or_default() {
        let Some(user) = name.strip_prefix("user-").and_then(|n| n.strip_suffix(".crontab")) else { continue };
        if !users.contains_key(user) && !run.dry() {
            run.warn(&format!("user {user} does not exist here: their crontab is skipped"));
            continue;
        }
        let file = run.snap.join("cron").join(&name);
        let file = file.to_string_lossy().into_owned();
        let had = crate::snapshot::cron::crontab_of(run.host.as_ref(), user);
        // `crontab` validates the file as it installs it
        let shown = Cmd::new("crontab").args(["-u", user, file.as_str()]);
        if run.act_cmd(shown) {
            run.info(&format!("crontab of {user}"));
            run.way_back(crate::undo::Action::Crontab { user: user.to_string(), text: had });
        } else {
            run.warn(&format!("could not install the crontab of {user}"));
        }
    }
    for path in [
        "/etc/crontab",
        "/etc/anacrontab",
        "/etc/cron.d",
        "/etc/cron.hourly",
        "/etc/cron.daily",
        "/etc/cron.weekly",
        "/etc/cron.monthly",
    ] {
        run.restore_path(path, false);
    }
}
