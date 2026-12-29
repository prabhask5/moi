//! Audit (ARCHITECTURE.md § Audit) on the `atlas` fixture: no false positives for what is fine, true
//! positives for what is not.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::audit::{self, Audit, Level};
use cestmoi::cli;
use cestmoi::config::{self, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::snapshot;
use cestmoi::state::StateDir;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    state: StateDir,
    overlay: PathBuf,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    Server { host: fixture.clone(), fixture, state: StateDir::new("/var/lib/moi"), overlay }
}

impl Server {
    /// Rewrite the fixture's moi.toml for this test.
    fn config(&self, edit: impl FnOnce(String) -> String) {
        let path = Path::new("/etc/moi/moi.toml");
        let text = edit(self.host.read_to_string(path).unwrap());
        self.host.write(path, text.as_bytes(), 0o644).unwrap();
    }

    /// Snapshot, then audit.
    fn audit(&self) -> Audit {
        let loaded = config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        let config = Arc::new(loaded.config);
        self.state.ensure(self.host.as_ref()).unwrap();
        let db = self.state.open_db(self.host.as_ref()).unwrap();
        snapshot::capture(&self.host, &config, &self.state, &db, &loaded.masker).unwrap();
        audit::run(&self.host, &config, &self.state, &loaded.masker).unwrap()
    }

    fn change_container(&self, name: &str, change: impl FnOnce(&mut serde_json::Value)) {
        let mut c = Docker::new(self.host.clone()).container(name).unwrap();
        change(&mut c);
        self.fixture.set_docker(&format!("/containers/{}/json", c["Id"].as_str().unwrap()), &c.to_string());
    }

    /// Replace the canned output of a command the fixture knows.
    fn recan(&self, line: &str, edit: impl FnOnce(String) -> String) {
        let key = FixtureHost::command_key(line);
        let file = common::fixture_dir("atlas").join("commands").join(format!("{key}.out"));
        let text = std::fs::read_to_string(&file).unwrap_or_else(|e| panic!("{line}: {e}"));
        self.fixture.add_command(line, 0, &edit(text));
    }
}

fn texts(audit: &Audit, section: &str, level: Level) -> Vec<String> {
    audit.findings(level).into_iter().filter(|(id, _)| *id == section).map(|(_, t)| t.to_string()).collect()
}

fn has(audit: &Audit, section: &str, level: Level, needle: &str) -> bool {
    texts(audit, section, level).iter().any(|t| t.contains(needle))
}

const ENABLED: &str = "systemctl list-unit-files --state=enabled --no-legend --no-pager";

// ------------------------------------------------------------------ the fixture as it is

#[test]
fn golden_audit_of_the_atlas_fixture() {
    let s = server("audit-golden");
    let audit = s.audit();
    let expected = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/atlas/audit.md");
    common::assert_golden(&expected, &audit.markdown(1));
    assert_eq!(s.host.read_to_string(&s.state.audit()).unwrap(), audit.markdown(1));
    assert_eq!(s.host.metadata(&s.state.audit()).unwrap().mode, 0o600);
    // inside CONTEXT.md the same text sits one heading level lower
    assert!(audit.markdown(2).starts_with("## Coverage & reboot audit — atlas\n"));
    assert!(audit.markdown(2).contains("\n### Would it survive a reboot?\n"));
}

#[test]
fn nothing_that_is_fine_is_reported_as_a_gap() {
    let s = server("audit-no-false-positives");
    let audit = s.audit();
    // reboot: socket-activated ssh, the Incus loop mount, the firewall, docker
    assert_eq!(texts(&audit, "reboot", Level::Gap), Vec::<String>::new());
    assert!(has(
        &audit,
        "reboot",
        Level::Ok,
        "service **ssh.service** is disabled but started on demand by ssh.socket"
    ));
    assert!(has(
        &audit,
        "reboot",
        Level::Ok,
        "`/var/lib/incus/storage-pools/default` (a loop image) is mounted at boot by incus-startup.service"
    ));
    assert!(has(&audit, "reboot", Level::Ok, "docker.service is enabled"));
    // docker data: read-only views, log binds and host files are nobody's data to lose; fungible paths are declared
    let docker_gaps = texts(&audit, "docker", Level::Gap);
    assert_eq!(docker_gaps.len(), 1, "{docker_gaps:#?}");
    for fine in
        ["/var/log/server-backup.log", "/var/run/docker.sock", "/mnt/storage/media", "/var/lib/incus", "/run/udev"]
    {
        assert!(!docker_gaps.iter().any(|g| g.contains(fine)), "{fine}");
    }
    assert_eq!(
        texts(&audit, "docker", Level::Fungible),
        [
            "`/mnt/storage/media`: media library — temporary, re-downloadable",
            "`/var/lib/incus`: devbox VM — rebuilt from github.com/example/dotfiles",
        ],
        "each fungible path is shown once, however many containers mount it"
    );
    // every volume and bind mount of the Dokploy services is in the backup (volumes = \"auto\")
    assert!(!docker_gaps.iter().any(|g| g.contains("stencil-data") || g.contains("dokploy-docker-config")));
    // AdGuard listens on the host, but its container brings it back
    assert_eq!(
        texts(&audit, "listeners", Level::Ok),
        [
            "tcp *:53 — AdGuardHome: provided by container adguard (host network)",
            "tcp *:8085 — AdGuardHome: provided by container adguard (host network)",
            "udp 0.0.0.0:53 — AdGuardHome: provided by container adguard (host network)",
        ]
    );
    assert_eq!(texts(&audit, "listeners", Level::Info), Vec::<String>::new());
}

#[test]
fn real_problems_are_found() {
    let s = server("audit-true-positives");
    let audit = s.audit();
    assert!(has(
        &audit,
        "docker",
        Level::Gap,
        "container **supabase-pooler** has 350 MB written inside the container itself"
    ));
    assert!(has(
        &audit,
        "config",
        Level::Ok,
        "`/etc/systemd/resolved.conf` differs from the version its package ships"
    ));
    assert!(has(&audit, "config", Level::Gap, "1 custom file(s) in /etc that no package owns"));
    assert!(audit.markdown(1).contains("```\n/etc/sysctl.d/99-homelab.conf\n```"));
    assert!(has(
        &audit,
        "monitoring",
        Level::Info,
        "`/opt/scripts/backup.sh.bak` is a stale copy holding a token no monitor has (…pTok)"
    ));
    assert!(has(
        &audit,
        "monitoring",
        Level::Info,
        "monitor **Server Backup** last received a malformed message (`[object Object]`)"
    ));
    assert!(has(&audit, "secrets", Level::Info, "`/opt/scripts/service-check.sh`: SONARR_KEY"));
    assert!(has(&audit, "state", Level::Gap, "`/var/lib/private-app`"));
    assert!(has(
        &audit,
        "docker",
        Level::Ok,
        "image **stencil-planner-x7k2:latest** has no registry digest: built on this server for its swarm service; deploy it again from the container dokploy, which deployed it and builds it again on a redeploy"
    ));
    assert!(
        has(&audit, "docker", Level::Ok, "`/opt/services/outline/pgdata`")
            && has(&audit, "docker", Level::Ok, "covered by the dump of outline-postgres")
    );
    // tokens are never printed in full
    assert!(!audit.markdown(1).contains("FAKEoldBackupTok") && !audit.markdown(1).contains("FAKEsonarr"));
    assert_eq!(audit.gaps(), 5);
}

#[test]
fn storage_placement_follows_the_disk_audit_script() {
    let s = server("audit-placement");
    let audit = s.audit();
    assert!(has(&audit, "placement", Level::Info, "Docker data root `/var/lib/docker` is on SSD"));
    // no command moves data to another disk, so nothing of this section is a gap: it is in the report
    assert_eq!(texts(&audit, "placement", Level::Gap), Vec::<String>::new());
    let reviews = texts(&audit, "placement", Level::Info);
    // HOT keyword (database) on the USB hard disk
    // … its data directory too: `/var/lib/postgresql/data` is a database before it is a `/data`
    for hot in [
        "**supabase-db** `/etc/postgresql-custom` ← `/mnt/storage/database/db-config`: database/config on HDD",
        "**supabase-db** `/var/lib/postgresql/data` ← `/mnt/storage/database/db-data`: database/config on HDD",
    ] {
        assert!(reviews.contains(&hot.to_string()), "{hot}: {reviews:#?}");
    }
    // BULK keywords on the NVMe: `/data$` matches a mount point named /data or ending in /data, and
    // the word alone is not enough: portainer's few kilobytes are no bulk data
    assert!(!reviews.iter().any(|r| r.contains("portainer")), "{reviews:#?}");
    // … and with 2 GB in it, it is
    s.fixture.add_command(
        "nice -n 19 ionice -c3 du -x -B1 -d 2 /opt",
        0,
        "2147483648\t/opt/yams/config/portainer\n2147483648\t/opt/yams/config\n2147483648\t/opt/yams\n",
    );
    let big = texts(&s.audit(), "placement", Level::Info);
    assert!(
        big.contains(&"**portainer** `/data` ← `/opt/yams/config/portainer`: 2.0 GB of bulk data on SSD".to_string()),
        "{big:#?}"
    );
    // where the container mounts it decides first, and a hot word before a bulk one: `/app/data` is
    // hot (it is in the hot list), `/config` too, and `/var/lib/postgresql/data` a database
    for app in ["uptime-kuma", "qbittorrent", "dokploy-postgres", "stencil-planner-x7k2"] {
        assert!(!reviews.iter().any(|r| r.starts_with(&format!("**{app}**"))), "{app}: {reviews:#?}");
    }
    // bulk on the big disk is where it belongs, `/var/lib/storage` ← `…/database/storage` included
    // (the mount point is bulk before the source's `database` is hot); single files are skipped
    let report = audit.markdown(1);
    assert!(report.contains("| jellyfin | HDD | bind | /data | /mnt/storage/media |  |"));
    assert!(report.contains("| supabase-storage | HDD | bind | /var/lib/storage | /mnt/storage/database/storage |  |"));
    assert!(
        !report.contains("envoy.yaml") && !report.contains("| host-logs |"),
        "single-file mounts are configuration"
    );
    // what another tool deploys (here a swarm service) is left to it: its placement is not moi's to judge
    assert!(!report.contains("| stencil-planner-x7k2 |"), "{report}");
}

/// The reboot section has no note of a tool's own: the boot settle brings every app up in order, whatever
/// deploys it. On atlas, where dokploy and its database are swarm services, nothing is said of either.
#[test]
fn the_reboot_section_names_no_tool() {
    let s = server("audit-reboot-no-tool");
    let audit = s.audit();
    let all: Vec<String> =
        [Level::Gap, Level::Ok, Level::Info].into_iter().flat_map(|level| texts(&audit, "reboot", level)).collect();
    assert!(all.iter().any(|t| t.contains("single-node swarm")), "{all:#?}");
    assert!(!all.iter().any(|t| t.to_lowercase().contains("dokploy")), "{all:#?}");
}

#[test]
fn custom_placement_keywords_replace_the_defaults() {
    let s = server("audit-placement-custom");
    s.config(|t| format!("{t}\n[audit.placement]\nhot = [\"/gluetun$\"]\nbulk = [\"media\"]\n"));
    let audit = s.audit();
    assert_eq!(texts(&audit, "placement", Level::Gap), Vec::<String>::new());
    let reviews = texts(&audit, "placement", Level::Info);
    assert!(reviews.iter().all(|r| !r.contains("portainer") && !r.contains("uptime-kuma")), "{reviews:#?}");
}

// ------------------------------------------------------------------ reboot survival

#[test]
fn the_firewall_is_safe_when_a_unit_reapplies_it_and_a_gap_when_nothing_does() {
    let s = server("audit-firewall");
    s.config(|t| t.replace("[firewall]\nmanage = true", "[firewall]\nmanage = false"));
    let audit = s.audit();
    assert!(
        has(&audit, "reboot", Level::Ok, "10 custom iptables rules are re-applied at boot by host-firewall.service"),
        "{:#?}",
        texts(&audit, "reboot", Level::Ok)
    );

    // no enabled unit loads rules any more (serverstate's command holds an `iptables-restore` too,
    // so its unit counts as one that does): the rules only live in the kernel
    s.recan(ENABLED, |out| {
        out.lines()
            .filter(|l| !l.starts_with("host-firewall.service") && !l.starts_with("serverstate-watch.service"))
            .map(|l| format!("{l}\n"))
            .collect()
    });
    let audit = s.audit();
    assert!(
        has(&audit, "reboot", Level::Gap, "10 custom iptables rules are live but nothing saves or re-applies them"),
        "{:#?}",
        texts(&audit, "reboot", Level::Ok)
    );
    assert!(audit.markdown(1).contains("filter -A DOCKER-USER -j DROP"));

    // iptables-persistent with a complete rules file is fine; with a rule missing it says which
    let live = s.host.read_to_string(&s.state.volatile().join("iptables.raw")).unwrap();
    s.host.create_dir_all(Path::new("/etc/iptables"), 0o755).unwrap();
    s.host.write(Path::new("/etc/iptables/rules.v4"), live.as_bytes(), 0o644).unwrap();
    assert!(has(&s.audit(), "reboot", Level::Ok, "live iptables rules match /etc/iptables/rules.v4"));
    let partial = live.replace("-A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n", "");
    s.host.write(Path::new("/etc/iptables/rules.v4"), partial.as_bytes(), 0o644).unwrap();
    let audit = s.audit();
    assert!(has(&audit, "reboot", Level::Gap, "1 live iptables rule(s) are not in /etc/iptables/rules.v4"));
    assert!(audit.markdown(1).contains("```\nfilter -A INPUT -p tcp -m tcp --dport 22 -j ACCEPT\n```"));
}

#[test]
fn a_container_without_restart_policy_is_a_gap_unless_something_starts_its_stack_at_boot() {
    let s = server("audit-restart");
    s.change_container("radarr", |c| c["HostConfig"]["RestartPolicy"]["Name"] = serde_json::json!("no"));
    s.change_container("dozzle", |c| c["HostConfig"]["RestartPolicy"]["Name"] = serde_json::json!(""));
    // moi.toml lists both stack roots under boot.compose_up
    let audit = s.audit();
    assert!(has(
        &audit,
        "reboot",
        Level::Ok,
        "container **radarr** has no restart policy, but its stack `/opt/yams` is started at boot by moi (`boot.compose_up`)"
    ));
    assert!(has(
        &audit,
        "reboot",
        Level::Ok,
        "container **dozzle** has no restart policy, but its stack `/opt/services/dozzle` is started at boot by moi"
    ));

    // without moi's boot tasks, the user's units still do it: yams.service for /opt/yams, homelab-up.sh for /opt/services/*
    s.config(|t| t.replace("compose_up = [\"/opt/services/**\", \"/opt/yams\"]\n", ""));
    let audit = s.audit();
    assert!(
        has(&audit, "reboot", Level::Ok, "its stack `/opt/yams` is started at boot by yams.service"),
        "{:#?}",
        texts(&audit, "reboot", Level::Ok)
    );
    assert!(has(
        &audit,
        "reboot",
        Level::Ok,
        "its stack `/opt/services/dozzle` is started at boot by homelab-services.service"
    ));

    // and with neither, it is a gap
    s.recan(ENABLED, |out| out.lines().filter(|l| !l.starts_with("yams.service")).map(|l| format!("{l}\n")).collect());
    let audit = s.audit();
    assert_eq!(
        texts(&audit, "reboot", Level::Gap),
        [
            "container **radarr** is running with restart policy \"no\": it will not come back after a reboot — `moi boot add /opt/yams` has moi bring its stack up"
        ]
    );
}

#[test]
fn services_mounts_and_docker_that_would_not_come_back() {
    let s = server("audit-reboot-gaps");
    // chrony was started by hand and is disabled; nothing triggers it
    s.recan("systemctl list-unit-files --type=service --no-legend --no-pager", |out| {
        format!("{out}chrony.service                           disabled   enabled\n")
    });
    // the data disk was mounted by hand
    let fstab = s
        .host
        .read_to_string(Path::new("/etc/fstab"))
        .unwrap()
        .replace("LABEL=storage /mnt/storage ext4 defaults,nofail 0 2\n", "");
    s.host.write(Path::new("/etc/fstab"), fstab.as_bytes(), 0o644).unwrap();
    // docker and the Incus mount helper are not enabled
    s.recan(ENABLED, |out| {
        out.lines()
            .filter(|l| !l.starts_with("docker.service") && !l.starts_with("incus-startup"))
            .map(|l| format!("{l}\n"))
            .collect()
    });
    let audit = s.audit();
    let gaps = texts(&audit, "reboot", Level::Gap);
    assert!(
        gaps.contains(
            &"service **chrony.service** is running but disabled (started by hand?): it will not start on boot — `systemctl enable chrony.service` has it start"
                .to_string()
        ),
        "{gaps:#?}"
    );
    assert!(gaps.contains(&"**/mnt/storage** (/dev/sda1, ext4) is mounted but not in /etc/fstab: it will not be mounted after a reboot".to_string()));
    assert!(gaps.contains(
        &"docker.service is not enabled: no container starts after a reboot — `systemctl enable docker` has it start"
            .to_string()
    ));
    assert!(has(
        &audit,
        "reboot",
        Level::Info,
        "**/var/lib/incus/storage-pools/default** is a loop-device mount (btrfs)"
    ));
    // ssh is still fine
    assert!(!gaps.iter().any(|g| g.contains("ssh.service")));
}

// ------------------------------------------------------------------ coverage

/// A Compose directory nothing runs from is in the backup as a stack of the user's. One an app left
/// when moi's own replaced it is not: it is outside the backup, found below the directory of the
/// stacks that are in it, and reaches a backup only when the cleanup asks for it.
#[test]
fn what_a_replaced_app_left_is_not_backed_up_as_a_stack_of_the_users() {
    let line =
        "`/opt/services/old-wiki` is not in the backup: `moi data keep /opt/services/old-wiki` keeps it in the backup";
    let s = server("audit-replaced");
    // the stacks are in the backup one by one, not through the directory above them
    s.config(|t| t.replace("paths = [\"/opt/services\", ", "paths = ["));
    s.host.create_dir_all(Path::new("/opt/services/old-wiki/data"), 0o755).unwrap();
    s.host.write(Path::new("/opt/services/old-wiki/data/wiki.db"), &vec![0; 100 * 1024], 0o644).unwrap();
    assert!(!texts(&s.audit(), "state", Level::Gap).iter().any(|gap| gap.contains(line)));
    let db = s.state.open_db(s.host.as_ref()).unwrap();
    cestmoi::clean::replaced::record(
        &db,
        "wiki",
        cestmoi::clean::replaced::Replaced {
            app: "a wiki".into(),
            at: 0,
            paths: vec!["/opt/services/old-wiki".into()],
            volumes: Vec::new(),
        },
    );
    let audit = s.audit();
    let gaps: Vec<String> = audit.findings(Level::Gap).into_iter().map(|(id, t)| format!("{id}: {t}")).collect();
    assert!(gaps.iter().any(|gap| gap.contains(line)), "{gaps:#?}");
}

#[test]
fn without_a_backup_everything_that_holds_data_is_a_gap_except_what_is_fungible() {
    let s = server("audit-no-backup");
    s.config(|t| {
        let start = t.find("[backup]").unwrap();
        let end = t.find("# ------------------------------------------------------------------ restore").unwrap();
        format!("{}{}", &t[..start], &t[end..])
    });
    let audit = s.audit();
    let gaps = texts(&audit, "docker", Level::Gap);
    for expected in [
        "volume stencil-data → swarm service stencil-planner-x7k2: `/var/lib/docker/volumes/stencil-data/_data` is not in a backup, for none is set up: `moi init backup` sets one up",
        "volume dokploy-docker-config → swarm service dokploy: `/var/lib/docker/volumes/dokploy-docker-config/_data` is not in a backup, for none is set up: `moi init backup` sets one up",
        "compose stack dir (yams): `/opt/yams` is not in a backup, for none is set up: `moi init backup` sets one up",
        "bind mount → outline:/var/lib/outline/data: `/mnt/storage/outline/data` is not in a backup, for none is set up: `moi init backup` sets one up",
        "bind mount → outline-postgres:/var/lib/postgresql: database files of outline-postgres, which `backup.databases` does not dump: `/opt/services/outline/pgdata` is not in a backup, for none is set up: `moi init backup` sets one up",
    ] {
        assert!(gaps.contains(&expected.to_string()), "{expected}\nnot in {gaps:#?}");
    }
    // fungible stays fungible, read-only views stay quiet
    assert!(!gaps.iter().any(|g| g.contains("/mnt/storage/media") || g.contains("/var/log/")));
    assert_eq!(texts(&audit, "docker", Level::Fungible).len(), 2);
    assert!(has(&audit, "large", Level::Info, "backups are not configured"));
    assert!(audit.markdown(1).contains("| 3.0 GB | /var/lib/docker/volumes | ✗ docker volumes not in the backup: dokploy-docker-config, dokploy-postgres-database, shelfmark-redis-m3n4-data, stencil-data |"));
}

#[test]
fn explicit_volume_and_database_lists_leave_the_rest_uncovered() {
    let s = server("audit-explicit-lists");
    s.config(|t| {
        t.replace("databases = \"auto\"", "databases = [\"outline-postgres\"]")
            .replace("volumes = \"auto\"", "volumes = [\"stencil-data\"]")
    });
    let audit = s.audit();
    // each directory is named once, by the first section that finds it
    let gaps: Vec<String> = audit.findings(Level::Gap).into_iter().map(|(_, text)| text.to_string()).collect();
    assert!(
        gaps.iter().any(|g| g.contains("dokploy-docker-config")
            && g.contains("is not in the backup: `moi data keep /var/lib/docker/volumes/dokploy-docker-config/_data`")),
        "{gaps:#?}"
    );
    assert!(!gaps.iter().any(|g| g.contains("stencil-data")));
    assert!(gaps.iter().any(|g| g.contains("database files of bookorbit-db, which `backup.databases` does not dump: `/opt/yams/config/bookorbit-db` is not in the backup: `moi data keep")));
    assert!(has(&audit, "docker", Level::Ok, "covered by the dump of outline-postgres"));
}

#[test]
fn a_modified_package_config_is_a_gap_only_when_nothing_restores_it() {
    let s = server("audit-conffiles");
    s.config(|t| {
        t.replace(
            "etc_paths = [\"/etc/dokploy\", \"/etc/systemd/resolved.conf\"]",
            "etc_paths = []\nrestore_modified_conffiles = false",
        )
    });
    let audit = s.audit();
    assert!(has(
        &audit,
        "config",
        Level::Gap,
        "`/etc/systemd/resolved.conf` differs from the version its package ships and nothing restores it"
    ));
    // unmodified conffiles (sshd_config, chrony.conf) and obsolete entries are never listed
    assert!(!audit.markdown(1).contains("chrony.conf") && !audit.markdown(1).contains("/etc/ssh/moduli"));

    s.config(|t| t.replace("restore_modified_conffiles = false", "restore_modified_conffiles = true"));
    assert!(has(
        &s.audit(),
        "config",
        Level::Ok,
        "the restore puts it back (`restore_modified_conffiles`, showing the diff)"
    ));
}

// ------------------------------------------------------------------ how it runs

#[test]
fn sizing_only_ever_runs_at_idle_priority_and_the_audit_changes_nothing() {
    let s = server("audit-read-only");
    s.audit();
    let commands = s.fixture.commands_run();
    let sizing: Vec<&String> = commands.iter().filter(|c| c.contains(" du ")).collect();
    assert_eq!(sizing.len(), 5, "{sizing:#?}");
    assert!(sizing.iter().all(|c| c.starts_with("nice -n 19 ionice -c3 du -x -B1 -d 2 /")), "{sizing:#?}");
    assert!(!commands.iter().any(|c| c.starts_with("du ")), "du must never run at normal priority");
    assert!(s.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
    // written: the state dir, and the two things the configuration asks for — the context copy and the
    // Claude Code pointers. Nothing else.
    let mut written = Vec::new();
    let mut stack = vec![s.overlay.clone()];
    while let Some(dir) = stack.pop() {
        for entry in std::fs::read_dir(&dir).unwrap() {
            let path = entry.unwrap().path();
            let rel = path.strip_prefix(&s.overlay).unwrap().to_string_lossy().into_owned();
            if rel == "var/lib/moi" {
                continue;
            }
            if path.is_dir() { stack.push(path) } else { written.push(rel) }
        }
    }
    written.sort();
    assert_eq!(written, ["home/alex/.claude/CLAUDE.md", "home/alex/SERVER_CONTEXT.md", "root/.claude/CLAUDE.md"]);
}

#[test]
fn without_nice_and_ionice_sizes_are_skipped_not_measured_at_full_priority() {
    let overlay = common::scratch("audit-no-nice");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("minimal")).unwrap().with_overlay(&overlay).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    let state = StateDir::new("/var/lib/moi");
    let loaded = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let config = Arc::new(loaded.config);
    state.ensure(host.as_ref()).unwrap();
    // no snapshot yet: the audit says what to do
    assert_eq!(
        audit::run(&host, &config, &state, &loaded.masker).unwrap_err().to_string(),
        "moi has not recorded this server's setup yet, and the audit works from that record: `moi snapshot` records it"
    );
    host.create_dir_all(&state.snapshot(), 0o700).unwrap();
    host.create_dir_all(Path::new("/opt"), 0o755).unwrap();
    let audit = audit::run(&host, &config, &state, &loaded.masker).unwrap();
    assert!(has(&audit, "large", Level::Info, "directory sizes were not measured"), "{:#?}", audit.sections[1]);
    assert!(!fixture.commands_run().iter().any(|c| c.starts_with("du")));
    // an empty server has no gaps
    assert_eq!(audit.gaps(), 0, "{}", audit.markdown(1));
}

#[test]
fn a_known_secret_is_in_neither_the_file_nor_the_result() {
    let s = server("audit-masked");
    assert!(s.audit().markdown(1).contains("supabase-pooler"), "the name this test makes a secret of");
    let path = Path::new("/etc/moi/secrets.toml");
    let secrets = s.host.read_to_string(path).unwrap();
    let secrets = secrets.replacen("[secrets]\n", "[secrets]\nqa = \"supabase-pooler\"\n", 1);
    s.host.write(path, secrets.as_bytes(), 0o600).unwrap();
    let audit = s.audit();
    let file = s.host.read_to_string(&s.state.audit()).unwrap();
    for text in [file, serde_json::to_string(&audit).unwrap()] {
        assert!(text.contains("***") && !text.contains("supabase-pooler"), "{text}");
    }
}

#[test]
fn moi_audit_prints_gaps_exits_1_and_takes_a_snapshot_if_there_is_none() {
    let s = server("audit-cli");
    let mut out = Vec::new();
    let err = cli::execute(&cli::parse(&["audit"]).unwrap(), s.host.clone(), &mut out).unwrap_err();
    assert_eq!(err.exit_code(), 1);
    let text = String::from_utf8(out).unwrap();
    assert!(
        text.contains("Docker data a rebuild could lose\n")
            && text.contains("\n  ✗ container **supabase-pooler** has 350 MB written"),
        "{text}"
    );
    assert!(!text.contains("\n  review "), "{text}");
    // a finding's list is shown under it, not only in the report
    assert!(text.contains("whether the backup keeps them\n      /etc/sysctl.d/99-homelab.conf\n"), "{text}");
    assert!(
        text.ends_with(
            "5 gaps, each with the command that closes it — everything looked at is in the full report: /var/lib/moi/state/audit.md\n"
        ),
        "{text}"
    );
    assert!(s.host.exists(&s.state.snapshot().join("meta/hostname")), "the audit took the missing snapshot itself");

    // --quiet keeps the gaps only
    let mut out = Vec::new();
    cli::execute(&cli::parse(&["audit", "--quiet"]).unwrap(), s.host.clone(), &mut out).unwrap_err();
    let quiet = String::from_utf8(out).unwrap();
    assert!(quiet.contains("  ✗ "), "{quiet}");

    let mut out = Vec::new();
    cli::execute(&cli::parse(&["audit", "--json"]).unwrap(), s.host.clone(), &mut out).unwrap_err();
    let v: serde_json::Value = serde_json::from_slice(&out).unwrap();
    assert_eq!(
        (v["ok"].as_bool(), v["gaps"].as_u64(), v["file"].as_str()),
        (Some(true), Some(5), Some("/var/lib/moi/state/audit.md"))
    );
    let ids: Vec<&str> = v["audit"]["sections"].as_array().unwrap().iter().map(|x| x["id"].as_str().unwrap()).collect();
    assert_eq!(
        ids,
        [
            "reboot",
            "large",
            "docker",
            "config",
            "state",
            "placement",
            "secrets",
            "listeners",
            "monitoring",
            "leftovers"
        ]
    );
    assert_eq!(
        v["audit"]["sections"][0]["blocks"][0],
        serde_json::json!({ "kind": "finding", "level": "ok", "text": "service **ssh.service** is disabled but started on demand by ssh.socket" })
    );
}

#[test]
fn moi_s_own_monitors_are_not_said_to_have_no_pusher() {
    let s = server("audit-own-monitors");
    // Kuma has a push monitor moi made: no file on the server pushes to it, moi's daemon does
    let db = "opt/services/monitoring/uptime-kuma/data/kuma.db";
    let copy = s.overlay.join(db);
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(common::fixture_dir("atlas").join("root").join(db), &copy).unwrap();
    let conn = rusqlite::Connection::open(&copy).unwrap();
    conn.execute_batch(
        "INSERT INTO tag (id, name, color) VALUES (50, 'moi', '#4B5563');
         INSERT INTO monitor (id, name, type, active, interval, push_token, description)
           VALUES (200, 'Server Snapshot', 'push', 1, 93600, 'FAKEmoisSnapshotTok1', 'Managed by moi (freshness:snapshot)');
         INSERT INTO monitor_tag (monitor_id, tag_id, value) VALUES (200, 50, '');
         INSERT INTO monitor (id, name, type, active, interval, push_token, description)
           VALUES (201, 'Looks like moi''s', 'push', 1, 60, 'FAKEnotMoisToken002', 'Managed by moi (check:storage)');",
    )
    .unwrap();
    drop(conn);
    // the script that pushed to somebody's "Server Resources" is gone as well
    s.host.write(Path::new("/opt/scripts/resource-check.sh"), b"#!/bin/sh\n", 0o755).unwrap();
    let reviews = texts(&s.audit(), "monitoring", Level::Info);
    assert!(!reviews.iter().any(|r| r.contains("**Server Snapshot**")), "{reviews:#?}");
    // fed by nothing at all, it is said: of a monitor somebody made, and of one that only carries the description
    for name in ["Server Resources", "Looks like moi's"] {
        assert!(
            reviews.iter().any(|r| r.contains(&format!("push monitor **{name}**")) && r.contains("nothing captured")),
            "{name}: {reviews:#?}"
        );
    }
}

#[test]
fn an_app_moi_installed_is_backed_up_as_its_compose_stack_even_outside_backup_paths() {
    let s = server("audit-pieces");
    let file = Path::new(cestmoi::house::DIR).join("compose.yaml");
    s.host.create_dir_all(file.parent().unwrap(), 0o755).unwrap();
    s.host.write(&file, cestmoi::adguard::compose().as_bytes(), 0o644).unwrap();
    s.config(|text| text.replace("paths = [\"/opt/services\", ", "paths = ["));
    let a = s.audit();
    assert!(
        has(&a, "pieces", Level::Ok, "AdGuard Home: `/opt/services/adguard` is in the backup (compose stack adguard)"),
        "{:#?}",
        texts(&a, "pieces", Level::Gap)
    );
}

/// `moi audit` as the user runs it, with what they answer.
fn audit_at_terminal(s: &Server, answers: &[&str], args: &[&str]) -> String {
    for answer in answers {
        s.fixture.answer(answer);
    }
    let mut out = Vec::new();
    let _ = cli::execute(&cli::parse(args).unwrap(), s.host.clone(), &mut out);
    String::from_utf8(out).unwrap()
}

#[test]
fn custom_files_in_etc_are_offered_by_group_and_forget_takes_them_out_again() {
    let s = server("audit-etc-offer");
    // a file of the user's that nothing reads that moi can see (the fixture's scripts read /etc/docker)
    s.host.create_dir_all(Path::new("/etc/homelab"), 0o755).unwrap();
    s.host.write(Path::new("/etc/homelab/tuning.conf"), b"fans = quiet\n", 0o644).unwrap();
    // moi's own files: made again by moi, never offered as the user's
    for file in ["/etc/profile.d/moi.sh", "/etc/ssh/moi-access-ca.pub", "/etc/ssh/sshd_config.d/00-moi-access.conf"] {
        s.host.create_dir_all(Path::new(file).parent().unwrap(), 0o755).unwrap();
        s.host.write(Path::new(file), b"# Written by moi\n", 0o644).unwrap();
    }
    // yes to /etc/homelab, no to /etc/sysctl.d
    let out = audit_at_terminal(&s, &["y", "n"], &["audit"]);
    let asked = s.fixture.asked();
    assert_eq!(asked.len(), 2, "{asked:#?}");
    // whether they are in the backup is said as the backup has it, never guessed
    let first = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(first.contains("They are not in the backup, and a restore would not put them back."), "{first}");
    assert!(!asked.iter().any(|q| q.contains("moi.sh") || q.contains("moi-access")), "{asked:#?}");
    assert!(
        asked[0].contains("Custom files in /etc/homelab") && asked[0].contains("/etc/homelab/tuning.conf"),
        "{}",
        asked[0]
    );
    assert!(asked[1].contains("Custom files in /etc/sysctl.d"), "{}", asked[1]);
    assert!(out.contains("1 file(s) in /etc are kept in the backup from the next one on"), "{out}");
    let toml = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(toml.contains("\"/etc/homelab/tuning.conf\""), "{toml}");
    assert!(!toml.contains("99-homelab"), "{toml}");
    // the change is said with its undo, and kept for `moi log`
    let said = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains("restore.etc_paths in /etc/moi/moi.toml") && said.contains("`moi audit --forget /etc/homelab`"),
        "{out}"
    );
    let file = s.host.read_to_string(&s.state.audit()).unwrap();
    assert!(
        file.contains(
            "moi's own, made again on a new server by the part of moi that needs them: `/etc/profile.d/moi.sh`"
        ),
        "{file}"
    );
    // asked again: neither the kept group nor the one said no to
    let _ = audit_at_terminal(&s, &["n", "n"], &["audit"]);
    let etc = s.fixture.asked().iter().filter(|q| q.contains("Custom files in")).count();
    assert_eq!(etc, 2, "nothing more was asked about /etc");
    // the undo
    let out = audit_at_terminal(&s, &[], &["audit", "--forget", "/etc/homelab"]);
    assert!(out.contains("out of the backup from the next one on: /etc/homelab/tuning.conf"), "{out}");
    let toml = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(!toml.contains("/etc/homelab/tuning.conf"), "{toml}");
    // the no is a change of its own, and --forget takes it back: the question comes again
    let log = audit_at_terminal(&s, &[], &["log", "sysctl.d"]);
    assert!(log.contains("your no in `moi audit`"), "{log}");
    let out = audit_at_terminal(&s, &[], &["audit", "--forget", "/etc/sysctl.d"]);
    assert!(out.contains("`moi audit` at a terminal asks about these again: /etc/sysctl.d/"), "{out}");
    let before = s.fixture.asked().len();
    let _ = audit_at_terminal(&s, &["n", "n", "n", "n"], &["audit"]);
    assert!(
        s.fixture.asked()[before..].iter().any(|q| q.contains("Custom files in /etc/sysctl.d")),
        "{:#?}",
        s.fixture.asked()
    );
}

/// A directory outside the backup is asked about with one question, whatever its size: kept in the
/// backup, data that can be had again, or removed now with a copy in moi's archive. Enter leaves it,
/// and each answer has its way back.
#[test]
fn a_directory_outside_the_backup_is_asked_about_once_and_each_answer_has_its_way_back() {
    let s = server("audit-large-offer");
    // a few kilobytes of somebody's: a directory is asked about whatever its size
    s.host.create_dir_all(Path::new("/opt/serverstate"), 0o755).unwrap();
    s.host.write(Path::new("/opt/serverstate/state.json"), b"{\"runs\": 12}\n", 0o644).unwrap();
    // no to the custom file in /etc; then the three directories outside the backup: the first is
    // kept, the second is data that can be had again, the third goes
    let out = audit_at_terminal(&s, &["n", "2", "3", "4"], &["audit"]);
    let asked: Vec<String> =
        s.fixture.asked().iter().map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    let about: Vec<&String> = asked.iter().filter(|q| q.contains("is not in the backup")).collect();
    assert_eq!(about.len(), 3, "one question each: {asked:#?}");
    assert!(
        about[0].contains("Now: /home/alex/projects holds 1.2 GB and is not in the backup")
            && about[0].contains("1. Leave it it stays as it is, a gap, and `moi audit` asks again (Enter) 2. Keep it in the backup added to `backup.paths`")
            && about[0].contains("3. It can be had again media, downloads, a cache: added to `data.fungible`, out of the backup and no gap 4. Remove it now everything in it goes into moi's archive, then it is deleted")
            && about[0].ends_with("Number or name [1]"),
        "{}",
        about[0]
    );
    assert!(about[1].contains("/var/lib/private-app ") && about[2].contains("/opt/serverstate "), "{about:#?}");
    assert!(out.contains("3 director(ies) settled: they are no gap any more."), "{out}");
    let load = || {
        cestmoi::config::load(s.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
            .unwrap()
            .config
    };
    assert!(load().backup.paths.iter().any(|p| p == "/home/alex/projects"));
    assert!(load().data.fungible.iter().any(|p| p == "/var/lib/private-app"));
    assert!(!s.host.exists(Path::new("/opt/serverstate")), "the third is gone");
    // the report is right at once, with none of the three
    let file = s.host.read_to_string(&s.state.audit()).unwrap();
    assert!(!file.contains("is not in the backup: `moi data keep"), "{file}");
    // the ways back: the removal's undo unpacks the archive, and `moi data forget` takes a path out
    let undo = audit_at_terminal(&s, &[], &["undo"]);
    let code = undo
        .lines()
        .find(|l| l.contains("/opt/serverstate"))
        .and_then(|l| l.split_whitespace().next())
        .unwrap_or_else(|| panic!("the removal has an undo: {undo}"))
        .to_string();
    let archive = "/var/lib/moi/archive/clean/2026-11-26T170000Z.tar.gz";
    assert!(undo.contains(archive) && s.host.metadata(Path::new(archive)).unwrap().size > 0, "{undo}");
    s.fixture.add_command("tar -xzf...", 0, "");
    let mut said = Vec::new();
    cli::execute(&cli::parse(&["undo", &code, "--yes"]).unwrap(), s.host.clone(), &mut said)
        .unwrap_or_else(|e| panic!("{undo}\n{e}"));
    assert!(
        s.fixture.commands_run().contains(&format!("tar -xzf {archive} -C /")),
        "the undo unpacks the archive where it was: {:#?}",
        s.fixture.commands_run()
    );
    let out = audit_at_terminal(&s, &[], &["data", "forget", "/var/lib/private-app"]);
    assert!(out.contains("/var/lib/private-app is out of"), "{out}");
    assert!(!load().data.fungible.iter().any(|p| p == "/var/lib/private-app"));
    // Enter leaves a directory as it is: nothing is written, and it is asked about again
    let before = s.fixture.asked().len();
    let _ = audit_at_terminal(&s, &["n", "", ""], &["audit"]);
    assert!(s.fixture.asked().len() > before + 1);
    assert!(!load().backup.paths.iter().any(|p| p == "/var/lib/private-app"));
}

/// The audit of a server like the one this was seen on: it prints only what one command closes, with
/// that command on the line; what nobody can act on (databases a dump covers, services a deployer
/// deploys again, a `/data` of a few kilobytes on the SSD) is ✓ in the report alone; the screen
/// counts exactly the printed lines, and a gap that was answered does not come back.
#[test]
fn every_line_the_audit_prints_names_the_command_that_closes_it_and_the_screen_counts_only_those() {
    let s = server("audit-only-what-can-be-closed");
    s.host.create_dir_all(Path::new("/opt/serverstate"), 0o755).unwrap();
    s.host.write(Path::new("/opt/serverstate/state.json"), b"{\"runs\": 12}\n", 0o644).unwrap();
    let mut out = Vec::new();
    let _ = cli::execute(&cli::parse(&["audit"]).unwrap(), s.host.clone(), &mut out);
    let text = String::from_utf8(out).unwrap();
    let printed: Vec<&str> = text.lines().filter(|l| l.starts_with("  ") && !l.starts_with("      ")).collect();
    assert_eq!(printed.len(), 6, "{text}");
    for line in &printed {
        assert!(line.starts_with("  ✗ ") && line.contains("`moi "), "a line without its command: {line}");
    }
    for nothing_to_do in ["covered by the dump", "swarm services", "bulk data", "no registry digest", "review"] {
        assert!(!text.contains(nothing_to_do), "{nothing_to_do}: {text}");
    }
    // what was written inside a container is named, with the command that says its image makes it again
    assert!(
        text.contains("container **supabase-pooler** has 350 MB written inside the container itself (not in a volume), mostly under `/app/tmp`, `/var/log`")
            && text.contains("`moi keep supabase-pooler`")
            && text.contains("a volume mounted at `/app/tmp` would hold it"),
        "{text}"
    );
    // a directory of a few kilobytes outside the backup, with both commands
    assert!(
        text.contains("`/opt/serverstate` is not in the backup: `moi data keep /opt/serverstate` keeps it in the backup, `moi data fungible /opt/serverstate` says it is data that can be had again"),
        "{text}"
    );
    // what is fine is in the report, as fine
    let report = s.host.read_to_string(&s.state.audit()).unwrap();
    for fine in [
        "- ✓ `/opt/services/outline/pgdata` — bind mount → outline-postgres:/var/lib/postgresql: raw database files, covered by the dump of outline-postgres",
        "- ✓ 7 swarm services: dokploy deploys them again on a rebuild, from its own data and its databases' dumps",
    ] {
        assert!(report.contains(fine), "{fine}\n{report}");
    }
    assert!(!report.contains("portainer** `/data`"), "a few kilobytes are no bulk data: {report}");
    // the screen counts what was printed, no more
    let waits = |s: &Server| {
        let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        cestmoi::daemon::Daemon::new(s.host.clone(), loaded).unwrap().tick().unwrap();
        let facts = cestmoi::screen::read(s.host.as_ref()).unwrap();
        facts.waiting.iter().find(|w| w.command == "moi audit").map(|w| w.what.clone())
    };
    assert_eq!(waits(&s).as_deref(), Some("6 gaps in"));
    // each closed by the command its line names
    for command in [
        &["keep", "supabase-pooler"][..],
        &["data", "keep", "/home/alex/projects"],
        &["data", "fungible", "/var/lib/private-app", "--why", "a cache"],
        &["data", "keep", "/opt/serverstate"],
    ] {
        let mut out = Vec::new();
        cli::execute(&cli::parse(command).unwrap(), s.host.clone(), &mut out)
            .unwrap_or_else(|e| panic!("{command:?}: {e}"));
    }
    assert_eq!(waits(&s).as_deref(), Some("2 gaps in"), "the count follows at once");
    // and none of them comes back with the next audit
    let mut out = Vec::new();
    let _ = cli::execute(&cli::parse(&["audit"]).unwrap(), s.host.clone(), &mut out);
    let text = String::from_utf8(out).unwrap();
    for closed in ["supabase-pooler", "/home/alex/projects", "/var/lib/private-app", "/opt/serverstate"] {
        assert!(!text.contains(closed), "{closed} is back: {text}");
    }
    assert!(text.contains("2 gaps, each with the command that closes it"), "{text}");
    let report = s.host.read_to_string(&s.state.audit()).unwrap();
    assert!(
        report.contains("- ✓ container **supabase-pooler** has 350 MB written inside the container itself: its image makes it again, as you said (`moi keep supabase-pooler`)"),
        "{report}"
    );
}

/// containerd is Docker's, and a drop-in that names it is not what brings it.
#[test]
fn a_drop_in_is_never_named_as_what_brings_a_program() {
    let s = server("audit-listener-drop-in");
    s.host.create_dir_all(Path::new("/etc/systemd/system/docker.service.d"), 0o755).unwrap();
    let drop_in = Path::new("/etc/systemd/system/docker.service.d/10-order.conf");
    s.host.write(drop_in, b"[Unit]\nAfter=containerd.service widgetd.service\n", 0o644).unwrap();
    s.recan("ss -tulpnH", |out| {
        format!(
            "{out}tcp   LISTEN 0 4096 127.0.0.1:41873 0.0.0.0:* users:((\"containerd\",pid=901,fd=9))\ntcp   LISTEN 0 4096 127.0.0.1:41874 0.0.0.0:* users:((\"widgetd\",pid=902,fd=9))\n"
        )
    });
    let audit = s.audit();
    let all: Vec<String> =
        [Level::Ok, Level::Info].into_iter().flat_map(|level| texts(&audit, "listeners", level)).collect();
    assert!(!all.iter().any(|t| t.contains("containerd") || t.contains("10-order.conf")), "{all:#?}");
    assert!(all.iter().any(|t| t.contains("127.0.0.1:41874 — widgetd: make sure a package")), "{all:#?}");
}

/// The dnsmasq incus starts for one of its bridges is incus's, made again with the network: known, never
/// one to review. Another dnsmasq still is.
#[test]
fn incus_s_own_dnsmasq_is_known_and_another_is_reviewed() {
    let s = server("audit-incus-dnsmasq");
    s.recan("ss -tulpnH", |out| {
        format!(
            "{out}udp   UNCONN 0 0 0.0.0.0%incusbr0:67 0.0.0.0:* users:((\"dnsmasq\",pid=4101,fd=4))\ntcp   LISTEN 0 32 10.40.0.1%incusbr0:53 0.0.0.0:* users:((\"dnsmasq\",pid=4101,fd=8))\nudp   UNCONN 0 0 192.168.1.20%eth0:5353 0.0.0.0:* users:((\"dnsmasq\",pid=4202,fd=3))\n"
        )
    });
    let audit = s.audit();
    let ok = texts(&audit, "listeners", Level::Ok);
    for address in ["0.0.0.0%incusbr0:67", "10.40.0.1%incusbr0:53"] {
        assert!(
            ok.iter().any(|t| t.contains(address) && t.contains("incus's, for the network incusbr0")),
            "{address}: {ok:#?}"
        );
    }
    let review = texts(&audit, "listeners", Level::Info);
    assert_eq!(review.len(), 1, "{review:#?}");
    assert!(review[0].contains("192.168.1.20%eth0:5353 — dnsmasq"), "{review:#?}");
}

/// A virtual disk is sized by the blocks it has, not by how large it could grow.
#[test]
fn a_file_with_holes_is_as_large_as_what_it_takes_on_the_disk() {
    let root = common::scratch("size-on-disk");
    std::fs::create_dir_all(root.join("root/srv/machines")).unwrap();
    let disk = std::fs::File::create(root.join("root/srv/machines/disk.img")).unwrap();
    disk.set_len(1 << 30).unwrap();
    std::fs::write(root.join("root/srv/machines/notes"), "12345").unwrap();
    let host = FixtureHost::open(&root).unwrap();
    let dir = Path::new("/srv/machines");
    assert!(cestmoi::backup::run::size_on_disk(&host, dir) < 1 << 20);
    assert_eq!(cestmoi::backup::run::tree_size(&host, dir), (1 << 30) + 5);
}
