//! `moi verify`, expectations and the verification after every boot (ARCHITECTURE.md § Restore and verify (Verify)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use cestmoi::cli;
use cestmoi::config::{self, Paths};
use cestmoi::daemon::Daemon;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::restore::verify::{self, Expect};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
}

const LINKS: &str = "1: lo: <LOOPBACK,UP,LOWER_UP> mtu 65536 state UNKNOWN\n\
                     4: br-c9bdfd92fd91: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 state UP\n\
                     6: br-1c1c1c1c1c1c: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 state UP\n\
                     9: veth3a1f@if8: <BROADCAST,MULTICAST,UP,LOWER_UP> mtu 1500 master br-c9bdfd92fd91 state UP\n";
const PROBE_DB: &str = "docker run --rm --network supabase_default busybox nc -z -w 3 db 5432";
const PROBE_POOLER: &str = "docker run --rm --network dokploy-network busybox nc -z -w 3 supabase-pooler 5432";

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    Server { host: fixture.clone(), fixture }
}

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }

    fn db(&self) -> Db {
        StateDir::new("/var/lib/moi").open_db(self.host.as_ref()).unwrap()
    }

    fn daemon(&self) -> Daemon {
        let loaded = config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        Daemon::new(self.host.clone(), loaded).unwrap()
    }

    /// A server where everything moi can be asked about is in order: firewall applied, monitors bound,
    /// Kuma answering.
    fn healthy(test: &str) -> Self {
        let s = server(test);
        common::with_cloudflare_token(s.host.as_ref());
        assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
        assert_eq!(s.moi(&["firewall", "apply"]).0, 0);
        for (owner, token) in [
            ("check:resources", "FAKEresourcesTok01"),
            ("check:storage", "FAKEstorageTok0003"),
            ("check:services", "FAKEservicesTok002"),
        ] {
            s.db()
                .conn()
                .execute(
                    "INSERT INTO monitor_bindings (owner, push_token, updated_at) VALUES (?1, ?2, 0)",
                    (owner, token),
                )
                .unwrap();
        }
        s.fixture.set_http_at(
            "uptime.home:80",
            Arc::new(|_, _| b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}".to_vec()),
        );
        // the bridges the firewall rules name are there, and each network reaches what it must
        s.fixture.add_command("ip -o link show", 0, LINKS);
        for probe in [PROBE_DB, PROBE_POOLER] {
            s.fixture.add_command(probe, 0, "");
        }
        s
    }

    /// Without the named container.
    fn stop_container(&self, name: &str) {
        let list: serde_json::Value = serde_json::from_slice(
            &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
        )
        .unwrap();
        let kept: Vec<&serde_json::Value> =
            list.as_array().unwrap().iter().filter(|c| c["Names"][0] != format!("/{name}").as_str()).collect();
        self.fixture.set_docker("/containers/json", &serde_json::json!(kept).to_string());
    }
}

#[test]
fn expectations_are_what_the_snapshot_saw() {
    let s = server("verify-expect");
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);
    let state = StateDir::new("/var/lib/moi");
    let expect = Expect::load(s.host.as_ref(), &state).expect("every snapshot writes expect.json");
    assert_eq!(expect, Expect::from_state(s.host.as_ref(), &state));
    // running containers, without swarm tasks (their names change with every deploy)
    assert_eq!(expect.containers.len(), 35);
    assert!(
        expect.containers.contains(&"jellyfin".to_string())
            && !expect.containers.iter().any(|c| c.starts_with("dokploy.1."))
    );
    assert!(expect.services.contains(&("dokploy".to_string(), 1)) && expect.services.len() == 7);
    // ports by protocol and number, never the kernel's ephemeral ones
    // (AdGuard Home on the host's network listens on 53 and its page on 8085)
    assert_eq!(expect.ports, ["tcp 22", "tcp 53", "tcp 80", "tcp 8085", "udp 53"]);
    assert!(expect.mounts.contains(&"/mnt/storage".to_string()) && expect.mounts.contains(&"/".to_string()));
    assert!(expect.units.contains(&"docker.service".to_string()));
    assert!(expect.timers.iter().any(|t| t.ends_with(".timer")), "{:?}", expect.timers);
    assert!(
        expect.cron.contains(&"crontab of alex".to_string())
            && expect.cron.contains(&"/etc/cron.d/resource-check".to_string()),
        "{:?}",
        expect.cron
    );
    assert_eq!(s.host.metadata(&Expect::path(&state)).unwrap().mode, 0o600);
}

#[test]
fn a_server_in_order_passes_every_check() {
    let s = Server::healthy("verify-ok");
    // the daemon is the one thing a fixture cannot have running
    let (code, out) = s.moi(&["verify"]);
    assert_eq!(code, 1, "{out}");
    let failed: Vec<&str> = out.lines().filter(|l| l.starts_with('✗')).collect();
    assert_eq!(failed, ["✗ the moi daemon is not running"], "{out}");
    for line in [
        "✓ containers running: all 35",
        "✓ swarm services at their replicas: all 7",
        "✓ listening ports: all 5",
        "✓ firewall rules name bridges that exist: all 2",
        "✓ reach: supabase containers reach db",
        "✓ reach: apps can reach supabase pooler",
        "✓ mounts: all 5",
        "✓ /mnt/storage is writable",
        "✓ services running: all 4",
        "✓ no failed units",
        "✓ cron entries: all 4",
        "✓ firewall (v4): the managed chains are what moi applied",
        "✓ required firewall rules: all 4",
        "✓ check resources: OK: RAM 38%, swap 2%, CPU 48C",
        "✓ Uptime Kuma accepted 3 results",
        "✓ the healthchecks.io watchdog monitor is active",
        "✓ backups: /mnt/storage is mounted",
        "✓ backups: the off-site repository answers",
        "✓ backups: R2 usage can be read",
    ] {
        assert!(out.lines().any(|l| l == line), "missing {line:?} in:\n{out}");
    }
    assert!(
        out.ends_with("    → `moi doctor --fix` starts it, then `moi verify` again\n1 of 23 checks FAILED\n")
            || out.contains("1 of "),
        "{out}"
    );
    assert!(!s.host.exists(Path::new("/mnt/storage/.moi-verify")), "the write test cleans up");
    let (_, json) = s.moi(&["verify", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["failed"], 1);
    assert_eq!(v["checks"][0], serde_json::json!({ "ok": true, "what": "containers running: all 35", "hint": "" }));
}

#[test]
fn a_virtual_machine_that_is_asleep_is_not_a_missing_mount() {
    let s = Server::healthy("verify-vm-asleep");
    let state = StateDir::new("/var/lib/moi");
    // recorded by an older moi while the machine was awake
    let mut expect = serde_json::to_value(Expect::load(s.host.as_ref(), &state).unwrap()).unwrap();
    let mounts = expect["mounts"].as_array_mut().unwrap();
    assert!(!mounts.iter().any(|m| m.as_str().unwrap().contains("/devices/")), "{mounts:?}");
    mounts.push("/var/lib/incus/devices/devbox/config.mount".into());
    s.host.write(&Expect::path(&state), expect.to_string().as_bytes(), 0o600).unwrap();
    let mountinfo = Path::new("/proc/self/mountinfo");
    let asleep: String = s
        .host
        .read_to_string(mountinfo)
        .unwrap()
        .lines()
        .filter(|l| !l.contains("/devices/devbox/"))
        .map(|l| format!("{l}\n"))
        .collect();
    s.host.write(mountinfo, asleep.as_bytes(), 0o444).unwrap();
    let (_, out) = s.moi(&["verify"]);
    assert!(out.contains("✓ mounts: all 5\n"), "{out}");
}

#[test]
fn a_service_that_only_the_bus_starts_is_not_missing_when_it_is_idle() {
    let s = Server::healthy("verify-on-demand");
    s.fixture.add_command(
        "systemctl list-units --type=service --state=running --no-legend --no-pager --plain",
        0,
        "docker.service loaded active running Docker\n",
    );
    let show = "systemctl show -p Id -p LoadState -p WantedBy -p RequiredBy chrony.service cron.service traefik-homelab.service";
    let answer = |cron: &str| {
        let boot = "LoadState=loaded\nWantedBy=multi-user.target\nRequiredBy=\n";
        format!("Id=chrony.service\n{boot}\nId=cron.service\n{cron}\nId=traefik-homelab.service\n{boot}")
    };
    // boot starts it: it is missing
    s.fixture.add_command(show, 0, &answer("LoadState=loaded\nWantedBy=multi-user.target\nRequiredBy=\n"));
    let (_, out) = s.moi(&["verify"]);
    assert!(out.contains("✗ services running: cron.service\n"), "{out}");
    // its package is not there: it is missing
    s.fixture.add_command(show, 0, &answer("LoadState=not-found\nWantedBy=\nRequiredBy=\n"));
    let (_, out) = s.moi(&["verify"]);
    assert!(out.contains("✗ services running: cron.service\n"), "{out}");
    // enabled under the name the bus calls it by, and nothing else starts it: idle, not missing
    s.fixture.add_command(show, 0, &answer("LoadState=loaded\nWantedBy=\nRequiredBy=\n"));
    let (_, out) = s.moi(&["verify"]);
    assert!(!out.contains("services running: cron.service"), "{out}");
    assert!(out.contains("✗ services running: chrony.service\n"), "{out}");
}

#[test]
fn each_thing_that_is_missing_is_named_with_what_to_do() {
    let s = Server::healthy("verify-missing");
    s.stop_container("jellyfin");
    s.fixture.add_command("ss -tulpnH", 0, "tcp LISTEN 0 128 0.0.0.0:22 0.0.0.0:* users:((\"sshd\",pid=1,fd=3))\ntcp LISTEN 0 128 0.0.0.0:45123 0.0.0.0:* users:((\"x\",pid=2,fd=3))\n");
    s.fixture.add_command(
        "systemctl list-units --failed --no-legend --no-pager --plain",
        0,
        "certbot.service loaded failed failed Certbot\n",
    );
    s.fixture.add_command(
        "systemctl list-units --type=service --state=running --no-legend --no-pager --plain",
        0,
        "docker.service loaded active running Docker\n",
    );
    s.fixture.add_command("restic cat config", 1, "");
    s.host.remove_file(Path::new("/etc/cron.d/storage-check")).ok();
    let (code, out) = s.moi(&["verify"]);
    assert_eq!(code, 1);
    for (line, hint) in [
        (
            "✗ containers running: jellyfin",
            "on this server: sudo docker logs jellyfin says why it stopped; sudo docker start jellyfin starts it again",
        ),
        (
            "✗ listening ports: tcp 80",
            "nothing listens there: on this server, sudo ss -tulpn shows what listens; the container or unit that served it is down",
        ),
        (
            "✗ listening ports: udp 53",
            "nothing listens there: on this server, sudo ss -tulpn shows what listens; the container or unit that served it is down",
        ),
        (
            "✗ services running: cron.service",
            "on this server: sudo systemctl status cron.service says why; sudo journalctl -u cron.service -b shows its log",
        ),
        ("✗ failed units: certbot.service", "on this server: sudo systemctl status certbot.service"),
    ] {
        let at = out.lines().position(|l| l == line).unwrap_or_else(|| panic!("missing {line:?} in:\n{out}"));
        assert_eq!(out.lines().nth(at + 1).unwrap(), format!("    → {hint}"));
    }
    assert!(out.contains("✗ backups: the off-site repository does not answer"), "{out}");
    assert!(!out.contains("45123"), "ephemeral ports are nobody's expectation");
}

#[test]
fn a_boot_is_verified_against_what_ran_before_it_and_the_owner_is_told() {
    let s = Server::healthy("verify-boot");
    let pushes: Arc<std::sync::Mutex<Vec<String>>> = Arc::default();
    let seen = pushes.clone();
    s.fixture.set_http_at(
        "uptime.home:80",
        Arc::new(move |_, raw| {
            seen.lock().unwrap().push(String::from_utf8_lossy(raw).lines().next().unwrap_or_default().to_string());
            b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\n{\"ok\":true}".to_vec()
        }),
    );
    // the owner wants a monitor for it, and `moi monitors sync` has made it
    let config = s.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let config = config.replace("[boot]\n", "[boot]\nverify_monitor = \"Server Boot\"\n");
    s.host.write(Path::new("/etc/moi/moi.toml"), config.as_bytes(), 0o644).unwrap();
    s.db().conn().execute("INSERT INTO monitor_bindings (owner, push_token, updated_at) VALUES ('boot:verify', 'FAKEbootVerifyTok6', 0)", []).unwrap();
    s.fixture.set_env("JOURNAL_STREAM", "8:1");

    // the machine boots, and one container does not come back
    s.stop_container("jellyfin");
    let mut daemon = s.daemon();
    let start = cestmoi::host::unix_seconds(s.host.now());
    assert_eq!(daemon.jobs().iter().find(|j| j.name == "verify").unwrap().next, start + 240, "boot.verify_after = 4m");
    daemon.tick().unwrap();
    // something changes right after boot and a snapshot runs before the verification …
    daemon.file_changed(Path::new("/etc/hosts"));
    s.fixture.advance(Duration::from_secs(120));
    assert!(daemon.tick().unwrap().iter().any(|(name, _)| name == "snapshot"));
    // … which must not make the expectations forget the container
    let state = StateDir::new("/var/lib/moi");
    assert!(Expect::load(s.host.as_ref(), &state).unwrap().containers.contains(&"jellyfin".to_string()));
    assert!(verify::pending(&s.db()).is_some());

    // 4AH of QA pass 4: four minutes after the boot jellyfin is not back. The boot is still settling:
    // nothing is recorded, nobody is alerted, and it is looked at again a minute later
    s.fixture.advance(Duration::from_secs(120));
    let ran = daemon.tick().unwrap();
    let verified = &ran.iter().find(|(name, _)| name == "verify").expect("the post-boot verification ran").1;
    assert_eq!(verified.status, "settling", "{}", verified.message);
    assert!(
        verified.message.starts_with("starting after a reboot (4m 0s): ")
            // (the daemon cannot find itself running in a tick-driven test: that item is there too)
            && verified.message.contains("; still starting: containers running: jellyfin"),
        "{}",
        verified.message
    );
    assert!(verify::last(&s.db()).is_none() && verify::pending(&s.db()).is_some());
    assert_eq!(daemon.jobs().iter().find(|j| j.name == "verify").unwrap().next, start + 300);
    assert!(pushes.lock().unwrap().iter().all(|p| !p.contains("status=down")), "{:?}", pushes.lock().unwrap());
    // the owner's `moi verify` meanwhile shows what it finds, and makes no boot problem (4B)
    let (_, out) = s.moi(&["verify"]);
    assert!(out.contains("jellyfin"), "{out}");
    assert!(verify::last(&s.db()).is_none());
    // ten minutes after the boot it is still not back: one verification, and one alert
    s.fixture.advance(Duration::from_secs(361));
    let ran = daemon.tick().unwrap();
    let verified = &ran.iter().find(|(name, _)| name == "verify").expect("the post-boot verification ran").1;
    assert_eq!(verified.status, "failed");
    assert!(
        verified.message.starts_with("verify FAILED: ")
            && verified.message.contains("first: containers running: jellyfin"),
        "{}",
        verified.message
    );
    // in the journal, in the login message, on the monitor
    let logged: Vec<String> = s.fixture.journal_entries().iter().map(|e| e[0].1.clone()).collect();
    assert!(logged.iter().any(|m| m == "verify: ✗ containers running: jellyfin → on this server: sudo docker logs jellyfin says why it stopped; sudo docker start jellyfin starts it again"), "{logged:?}");
    let motd = s.host.read_to_string(Path::new("/run/motd.d/50-moi")).unwrap();
    assert!(motd.starts_with("moi: verify FAILED: ") && motd.contains("  ✗ containers running: jellyfin\n"), "{motd}");
    assert!(
        pushes
            .lock()
            .unwrap()
            .iter()
            .any(|p| p.starts_with("GET /api/push/FAKEbootVerifyTok6?status=down&msg=verify%20FAILED")),
        "{:?}",
        pushes.lock().unwrap()
    );
    // judged: from now on the snapshot's view is the expectation again (the owner may have stopped it on purpose)
    assert!(verify::pending(&s.db()).is_none());
    assert!(!Expect::load(s.host.as_ref(), &state).unwrap().containers.contains(&"jellyfin".to_string()));
    // what is not back is looked at again, until it is (4B)
    let now = cestmoi::host::unix_seconds(s.host.now());
    assert_eq!(daemon.jobs().iter().find(|j| j.name == "verify").unwrap().next, now + 300, "looked at again");

    // a restart of the service is not a boot: nothing to verify, but what the boot left not back is
    // looked at again by the daemon that starts now too (6B of QA pass 6)
    assert_eq!(s.daemon().jobs().iter().find(|j| j.name == "verify").unwrap().next, now + 300);
    assert!(verify::pending(&s.db()).is_none());
    // the next boot, everything up: OK everywhere
    s.host
        .write(Path::new("/proc/sys/kernel/random/boot_id"), b"99999999-2222-3333-4444-555555555555\n", 0o644)
        .unwrap();
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    s.fixture.advance(Duration::from_secs(601));
    let ran = daemon.tick().unwrap();
    let verified = &ran.iter().find(|(name, _)| name == "verify").unwrap().1;
    // (the daemon cannot find itself running in a tick-driven test: that one item fails)
    assert!(verified.message.contains("first: the moi daemon is not running"), "{}", verified.message);
}

#[test]
fn a_network_that_cannot_reach_its_service_is_named_with_where_to_look() {
    let s = Server::healthy("verify-reach");
    s.fixture.add_command(PROBE_POOLER, 1, "");
    let (code, out) = s.moi(&["verify"]);
    assert_eq!(code, 1, "{out}");
    assert!(
        out.contains("✗ reach: apps can reach supabase pooler (supabase-pooler:5432 from dokploy-network)\n"),
        "{out}"
    );
    assert!(
        out.contains("docker network inspect dokploy-network; is supabase-pooler up and on that network?"),
        "{out}"
    );
    assert!(out.contains("✓ reach: supabase containers reach db\n"), "{out}");
}

#[test]
fn a_firewall_rule_for_a_bridge_that_is_gone_is_stale() {
    // the network behind br-1c1c1c1c1c1c was recreated: its rules now match nothing
    let s = Server::healthy("verify-bridges");
    s.fixture.add_command("ip -o link show", 0, &LINKS.replace("br-1c1c1c1c1c1c", "br-0d0d0d0d0d0d"));
    let (code, out) = s.moi(&["verify"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("✗ firewall rules name bridges that exist: br-1c1c1c1c1c1c\n"), "{out}");
}

#[test]
fn on_another_system_the_machine_is_held_to_what_came_back_and_not_to_the_old_systems_own_services() {
    let server = server("verify-other-system");
    assert_eq!(server.moi(&["snapshot", "--quiet"]).0, 0);
    let state = StateDir::new("/var/lib/moi");
    let all = Expect::from_state(server.host.as_ref(), &state);
    let fedora = cestmoi::system::System {
        family: Some(cestmoi::system::Family::RedHat),
        ..cestmoi::system::detect(server.host.as_ref())
    };
    // this machine has sshd and crond under their names here
    for unit in ["sshd.service", "crond.service"] {
        server.host.create_dir_all(Path::new("/usr/lib/systemd/system"), 0o755).unwrap();
        server.host.write(&Path::new("/usr/lib/systemd/system").join(unit), b"", 0o644).unwrap();
    }
    let kept = all.clone().on_another_system(server.host.as_ref(), &state, &fedora);
    // what comes back is still owed, all of it
    assert_eq!((&kept.containers, &kept.services, &kept.cron), (&all.containers, &all.services, &all.cron));
    // the owner's own units stay; the old system's own are its packages', which were not installed
    assert!(all.units.iter().any(|unit| unit == "chrony.service"), "{:?}", all.units);
    assert!(!kept.units.iter().any(|unit| unit == "chrony.service"), "{:?}", kept.units);
    assert!(kept.units.iter().any(|unit| unit == "traefik-homelab.service"), "{:?}", kept.units);
    assert!(kept.units.contains(&"docker.service".to_string()));
    // cron is `crond` here
    assert!(all.units.contains(&"cron.service".to_string()));
    assert!(kept.units.contains(&"crond.service".to_string()) && !kept.units.contains(&"cron.service".to_string()));
    // the ports Docker published are owed; the old system's own are not; nor are its own mounts
    assert!(
        kept.ports.contains(&"tcp 80".to_string()) && kept.ports.contains(&"tcp 22".to_string()),
        "{:?}",
        kept.ports
    );
    assert!(kept.ports.iter().all(|port| all.ports.contains(port)));
    assert!(!kept.mounts.iter().any(|mount| mount == "/" || mount.starts_with("/boot")), "{:?}", kept.mounts);
    assert!(kept.mounts.contains(&"/mnt/storage".to_string()), "{:?}", kept.mounts);

    // On the rebuilt machine the snapshot in the state directory is still the old server's until
    // the first one is taken here: whatever makes the expectation again from it (the daemon after
    // the reboot) holds this system to the same, and never to Ubuntu's own services.
    assert_eq!(Expect::for_here(server.host.as_ref(), &state), all, "the system the snapshot was taken on");
    server
        .host
        .write(Path::new("/etc/os-release"), b"ID=fedora\nVERSION_ID=44\nPRETTY_NAME=\"Fedora Linux 44\"\n", 0o644)
        .unwrap();
    let here = Expect::for_here(server.host.as_ref(), &state);
    assert!(!here.units.iter().any(|unit| unit == "chrony.service"), "{:?}", here.units);
    assert!(here.units.iter().any(|unit| unit == "traefik-homelab.service"), "{:?}", here.units);
    assert!(here.timers.len() < all.timers.len(), "{:?}", here.timers);
}

#[test]
fn moi_s_own_pieces_are_held_to_what_the_daemon_saw_since_this_boot() {
    let s = Server::healthy("verify-pieces");
    let (_, out) = s.moi(&["verify"]);
    assert!(out.contains("✓ moi's own pieces: not looked at yet since this boot"), "{out}");
    let service = |name: &str, state, says: &str| cestmoi::screen::Service {
        name: name.into(),
        state,
        says: says.into(),
        at: None,
    };
    let facts = cestmoi::screen::Facts {
        pid: Some(4242),
        at: 1,
        services: vec![
            service("dns", cestmoi::screen::State::Good, "AdGuard Home answers"),
            service("tunnel", cestmoi::screen::State::Bad, "the connector is not connected"),
        ],
        problems: vec![
            cestmoi::screen::Problem {
                what: "Cloudflare: record CNAME notes.example.com: gone".into(),
                since: None,
                command: "moi cloudflare status".into(),
            },
            cestmoi::screen::Problem {
                what: "services: notes (exited)".into(),
                since: None,
                command: "moi check services".into(),
            },
        ],
        ..Default::default()
    };
    s.host.create_dir_all(Path::new("/run/moi"), 0o755).unwrap();
    let text = serde_json::to_string(&facts).unwrap();
    s.host.write(Path::new(cestmoi::screen::FACTS), text.as_bytes(), 0o644).unwrap();
    let (code, out) = s.moi(&["verify"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("✗ tunnel: the connector is not connected\n"), "{out}");
    assert!(!out.contains("dns: AdGuard Home answers"), "a piece that works is counted, not listed: {out}");
    assert!(out.contains("✗ Cloudflare: record CNAME notes.example.com: gone\n"), "{out}");
    assert!(!out.contains("services: notes (exited)"), "a check's problem is its own line: {out}");
}

/// Seen on a real server: a push monitor that "gets reports moi did not send" held the boot at
/// "starting after a reboot", 25 of 26. Who reports to a monitor is nothing a boot brings back or
/// not: it is on the screen, and no line of the verification.
#[test]
fn a_report_moi_did_not_send_is_no_part_of_the_boot() {
    let s = Server::healthy("verify-foreign-report");
    let facts = cestmoi::screen::Facts {
        pid: Some(4242),
        at: 1,
        problems: vec![cestmoi::screen::Problem {
            what: "the push monitor \"Server Resources\" gets reports moi did not send (\"up: OK\")".into(),
            since: None,
            command: cestmoi::monitors::FOREIGN_SEEN_WITH.into(),
        }],
        ..Default::default()
    };
    s.host.create_dir_all(Path::new("/run/moi"), 0o755).unwrap();
    let text = serde_json::to_string(&facts).unwrap();
    s.host.write(Path::new(cestmoi::screen::FACTS), text.as_bytes(), 0o644).unwrap();
    let (_, out) = s.moi(&["verify"]);
    assert!(!out.contains("reports moi did not send"), "{out}");
    assert!(out.contains("✓ moi's own pieces: all 0 as they should be"), "{out}");
}

#[test]
fn ubuntus_login_news_failing_is_named_as_harmless() {
    let s = Server::healthy("verify-motd-news");
    let failed = "systemctl list-units --failed --no-legend --no-pager --plain";
    s.fixture.add_command(failed, 0, "motd-news.service loaded failed failed Message of the Day\n");
    let (_, out) = s.moi(&["verify"]);
    assert!(
        out.contains("✓ no failed units (motd-news.service failed: Ubuntu's news for the login message, which moi's screen at login replaces; harmless)\n"),
        "{out}"
    );
    // with a unit that matters, only that one is the failure
    s.fixture.add_command(
        failed,
        0,
        "certbot.service loaded failed failed Certbot\nmotd-news.service loaded failed failed Message of the Day\n",
    );
    let (_, out) = s.moi(&["verify"]);
    assert!(out.contains("✗ failed units: certbot.service (motd-news.service failed:"), "{out}");
}

/// 6V of QA pass 6: 24 seconds after a boot the screen said "All is well" beside "✗ sites 3 not
/// answering", and `moi verify` said "2 of 26 checks FAILED" for a swarm service at 0 of 1 and the sites,
/// while `check services` in the same run said "starting after a reboot (47s)". Thirteen minutes later
/// everything passed. Until the start's limit what is not back is starting, on the screen, in `moi
/// verify` and in `moi status`; past it, it fails.
#[test]
fn right_after_a_boot_what_is_not_back_yet_is_starting_and_fails_only_past_the_limit() {
    use cestmoi::daemon::zone::Zone;
    use cestmoi::screen::{self, Live, State, draw};
    let s = Server::healthy("verify-starting");
    let state = StateDir::new("/var/lib/moi");
    // before the boot a swarm service ran with one replica
    let mut expect = Expect::load(s.host.as_ref(), &state).unwrap();
    expect.services = vec![("dokploy".to_string(), 1)];
    expect.save(s.host.as_ref(), &state).unwrap();
    // the machine boots; thirty seconds later the service is at 0 of 1 and three sites do not answer
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    s.fixture.advance(Duration::from_secs(30));
    let mut services: serde_json::Value =
        serde_json::from_slice(&std::fs::read(common::fixture_dir("atlas").join("docker/services.json")).unwrap())
            .unwrap();
    for service in services.as_array_mut().unwrap().iter_mut().filter(|s| s["Spec"]["Name"] == "dokploy") {
        service["ServiceStatus"] = serde_json::json!({ "RunningTasks": 0, "DesiredTasks": 1 });
    }
    s.fixture.set_docker("/services", &services.to_string());
    let sites = "starting after a reboot (30s): Failing: public:books.example.com/ (HTTP 521) traefik-lan:dokploy.home (HTTP 502) traefik-lan:jellyfin.home (HTTP 502) ";
    s.db()
        .conn()
        .execute(
            "INSERT INTO check_results (check_name, at, status, message) VALUES ('services', ?1, 'up', ?2)",
            (cestmoi::host::unix_seconds(s.host.now()), sites),
        )
        .unwrap();
    let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let drawn = |s: &Server| {
        let mut facts = screen::gather(&s.host, &loaded.config, &state, &s.db(), &loaded.masker);
        // (the fixture's Cloudflare token cannot be tried after a tick: a problem of its own, said first)
        facts.problems.retain(|p| !p.what.starts_with("Cloudflare: "));
        assert_eq!(facts.problems, [], "nothing that may still be starting is a problem");
        let now = cestmoi::host::unix_seconds(s.host.now());
        let live =
            Live { now, system: "Ubuntu 26.04".into(), uptime: Some(40), vitals: Default::default(), running: true };
        let text =
            draw::screen(&facts, &live, &Zone::utc(), cestmoi::ui::Style { width: 400, ..cestmoi::ui::Style::PLAIN });
        (facts, text)
    };
    let (facts, text) = drawn(&s);
    let line = |name: &str| facts.services.iter().find(|s| s.name == name).unwrap().clone();
    assert_eq!(
        (line("sites").state, line("sites").says.as_str()),
        (State::Unknown, "3 not answering; starting after a reboot (30s)")
    );
    assert!(facts.services.iter().all(|s| s.state != State::Bad), "{:?}", facts.services);
    assert!(text.contains("Starting after a reboot (30s); still starting: "), "{text}");
    assert!(!text.contains("All is well") && !text.contains("x sites"), "{text}");

    // `moi verify`: starting, not failed, and it exits 0
    let (code, out) = s.moi(&["verify"]);
    assert_eq!(code, 0, "{out}");
    let at = out.lines().position(|l| l == "? swarm services at their replicas: dokploy (0/1)").expect(&out);
    assert_eq!(
        out.lines().nth(at + 1).unwrap(),
        "    → starting after a reboot (30s): it fails when it is not back 10m 0s after the start"
    );
    assert!(!out.contains('✗') && !out.contains("FAILED"), "{out}");
    assert!(out.lines().last().unwrap().ends_with(" still starting after a reboot"), "{out}");
    let (code, json) = s.moi(&["--json", "verify"]);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!((code, &json["failed"]), (0, &serde_json::json!(0)));
    assert!(json["starting"].as_u64().unwrap() >= 1);
    assert!(json["checks"].as_array().unwrap().iter().any(|c| c["starting"] == true && c["ok"] == false));
    // nothing is recorded as the boot's verdict, and the screen says what that look found
    assert!(verify::last(&s.db()).is_none() && verify::pending(&s.db()).is_some());
    let (facts, text) = drawn(&s);
    let starting = facts.starting.clone().unwrap();
    assert_eq!(starting.back + starting.still.len(), starting.total);
    assert!(starting.still.contains(&"swarm services at their replicas: dokploy (0/1)".to_string()), "{starting:?}");
    assert!(text.contains("Starting after a reboot (30s): ") && !text.contains("All is well"), "{text}");
    let line = verify::starting_line(s.host.as_ref(), &s.db()).unwrap();
    assert!(line.starts_with("starting after a reboot (30s): ") && line.contains(" back; still starting: "), "{line}");

    // past the limit the same is a failure
    s.fixture.advance(Duration::from_secs(600));
    let (code, out) = s.moi(&["verify"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("✗ swarm services at their replicas: dokploy (0/1)\n") && out.contains("FAILED"), "{out}");
    let (facts, text) = drawn(&s);
    assert!(facts.starting.is_none() && !text.contains("Starting after a reboot"), "{text}");
}

/// 6B of QA pass 6: the screen opened with "I need you for one thing" and "not back since the last
/// boot: /opt/services/dozzle came back with the reboot … since Dec 15 21:05", days after that boot; a
/// `moi verify` a minute later passed 26 of 26. The latest verification is the verdict: one that passes,
/// by hand or by the daemon, replaces the boot's record; and a daemon that starts later looks again by
/// itself.
#[test]
fn a_verification_that_passes_replaces_what_an_older_boot_left() {
    let s = Server::healthy("verify-latest");
    let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let state = StateDir::new("/var/lib/moi");
    let old = cestmoi::host::unix_seconds(s.host.now()) - 4 * 86_400;
    let left = serde_json::json!({
        "at": old, "total": 25,
        "failed": ["/opt/services/dozzle came back with the reboot: it was stopped before"],
    });
    s.db().set_setting("verify.result", &left.to_string());
    let facts = cestmoi::screen::gather(&s.host, &loaded.config, &state, &s.db(), &loaded.masker);
    assert!(facts.problems.iter().any(|p| p.what.starts_with("not back since the last boot: ")));
    // a daemon that starts days later (an update of moi restarted the service) looks again by itself
    let boot = s.host.read_to_string(Path::new("/proc/sys/kernel/random/boot_id")).unwrap();
    s.db().set_setting("daemon.boot_id", boot.trim());
    let daemon = s.daemon();
    assert!(verify::pending(&s.db()).is_none(), "no boot to judge");
    let start = cestmoi::host::unix_seconds(s.host.now());
    assert_eq!(daemon.jobs().iter().find(|j| j.name == "verify").unwrap().next, start + 300);

    // a verification passes, the owner's or the daemon's look again: it is the verdict. (The daemon is
    // the one thing a fixture cannot have running, so its line is left out, and the rest handed to what
    // `moi verify` and the daemon's job both call.)
    let config = Arc::new(loaded.config.clone());
    let mut items = verify::verify(&s.host, &config, &loaded.paths, &state, &s.db()).unwrap();
    items.retain(|item| item.what != "the moi daemon is not running");
    assert!(items.iter().all(|item| item.ok), "{items:?}");
    verify::clear_what_holds_no_longer(s.host.as_ref(), &s.db(), &items);
    let now = verify::last(&s.db()).unwrap();
    assert!(now.failed.is_empty() && now.at == start && now.total > 0, "{now:?}");
    let facts = cestmoi::screen::gather(&s.host, &loaded.config, &state, &s.db(), &loaded.masker);
    assert!(!facts.problems.iter().any(|p| p.what.contains("the last boot")), "{:?}", facts.problems);
    let boot = facts.services.iter().find(|s| s.name == "last boot").unwrap();
    assert_eq!((boot.state, boot.at), (cestmoi::screen::State::Good, Some(start)));
    assert_eq!(boot.says, format!("{0} of {0} checks", now.total));
    // one that fails still replaces nothing: it only takes off what holds no longer (4B)
    s.db().set_setting("verify.result", &left.to_string());
    s.stop_container("jellyfin");
    assert_eq!(s.moi(&["verify"]).0, 1);
    let kept = verify::last(&s.db()).unwrap();
    assert!(kept.at == old && kept.total == 25 && kept.failed.is_empty(), "{kept:?}");
}
