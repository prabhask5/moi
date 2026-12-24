//! `moi` without a command, and at login (ARCHITECTURE.md § The screen).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

use cestmoi::cli;
use cestmoi::config::{self, Paths};
use cestmoi::daemon::Daemon;
use cestmoi::daemon::zone::Zone;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::screen::{self, Disk, Event, Facts, Live, Problem, Service, State, Waiting, draw, login, turns};
use cestmoi::state::StateDir;
use cestmoi::ui::Style;

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    Server { host: fixture.clone(), fixture }
}

impl Server {
    fn daemon(&self) -> Daemon {
        let loaded = config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        Daemon::new(self.host.clone(), loaded).unwrap()
    }

    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }

    fn put(&self, path: &str, text: &str, mode: u32) {
        let path = Path::new(path);
        self.host.create_dir_all(path.parent().unwrap(), 0o755).unwrap();
        self.host.write(path, text.as_bytes(), mode).unwrap();
    }

    fn mode(&self, path: &str) -> u32 {
        self.host.metadata(Path::new(path)).unwrap().mode
    }
}

/// 2026-12-08 20:25 UTC.
const NOW: i64 = 1_796_761_500;

fn at(width: usize) -> Style {
    Style { width, ..Style::PLAIN }
}

fn service(name: &str, state: State, says: &str, at: Option<i64>) -> Service {
    Service { name: name.into(), state, says: says.into(), at }
}

/// A server with everything on it, and its vitals.
fn atlas() -> (Facts, Live) {
    let day = |from: u64| (0..24).map(|h| (h != 5).then_some(from + h)).collect();
    let facts = Facts {
        at: NOW - 60,
        stale_at: NOW + 900,
        pid: Some(812),
        server: "atlas".into(),
        address: Some("192.0.2.10".into()),
        limits: [("processor", 90), ("memory", 90), ("swap", 50), ("heat", 85)].map(|(n, l)| (n.into(), l)).into(),
        graphs: [("processor", 1), ("memory", 20), ("swap", 30), ("heat", 50)].map(|(n, v)| (n.into(), day(v))).into(),
        checks: 4,
        disks: vec![
            Disk { mount: "/".into(), used: Some(37), bytes: 231_170_000_000, limit: 85, note: "34C".into() },
            Disk {
                mount: "/mnt/storage".into(),
                used: Some(61),
                bytes: 4_000_000_000_000,
                limit: 85,
                note: "asleep".into(),
            },
        ],
        services: vec![
            service("containers", State::Good, "41 running", None),
            service("sites", State::Good, "10 answering", None),
            service("backup", State::Good, "", Some(NOW - 59_100)),
            service("drill", State::Good, "restored", Some(NOW - 200_000)),
            service("last boot", State::Good, "25 of 25 checks", None),
            service("devbox", State::Resting, "asleep", None),
            service("tunnel", State::Good, "ok", None),
            service("ups", State::Unknown, "not checked yet", None),
        ],
        lately: vec![
            Event { at: NOW - 2_700, what: "changed: /etc/hosts".into() },
            Event { at: NOW - 90_000, what: "healed: proxy network".into() },
        ],
        waiting: vec![
            Waiting { what: "36 updates".into(), command: String::new() },
            Waiting { what: "1 gap in".into(), command: "moi audit".into() },
        ],
        ..Facts::default()
    };
    let vitals =
        [("processor", 24), ("memory", 29), ("swap", 39), ("heat", 65)].map(|(n, v)| (n.to_string(), v)).into();
    let live =
        Live { now: NOW, system: "Ubuntu 26.04.1 LTS".into(), uptime: Some(3 * 86_400 + 5), vitals, running: true };
    (facts, live)
}

fn golden(name: &str, actual: &str) {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/screen");
    common::assert_golden(&dir.join(name), actual);
}

#[test]
fn the_screen_fits_the_terminal_it_is_drawn_on() {
    let (facts, live) = atlas();
    golden("well-76.txt", &draw::screen(&facts, &live, &Zone::utc(), at(200)));
    golden("well-40.txt", &draw::screen(&facts, &live, &Zone::utc(), at(40)));
    let mut trouble = facts.clone();
    trouble.server = "a-server-with-a-rather-long-name".into();
    trouble.problems = vec![Problem {
        what: "services: jellyfin (exited) public:media.example.com/ (HTTP 502 in 0.1s; retry failed: HTTP 502 in 0.2s; DNS now: 203.0.113.11)".repeat(3),
        since: Some(NOW - 2_700),
        command: "moi check services".into(),
    }];
    trouble.disks[0].mount = "/srv/a/very/long/mount/point/somewhere".into();
    for width in 1..=120 {
        for facts in [&facts, &trouble, &Facts::default()] {
            for unicode in [true, false] {
                let drawn = draw::screen(facts, &live, &Zone::utc(), Style { unicode, ..at(width) });
                for line in drawn.lines() {
                    assert!(line.chars().count() <= width.clamp(20, 76), "{width}: {line:?}");
                }
            }
        }
    }
}

#[test]
fn colour_only_ever_adds_to_the_plain_screen() {
    let (facts, live) = atlas();
    let plain = draw::screen(&facts, &live, &Zone::utc(), at(76));
    let coloured = draw::screen(&facts, &live, &Zone::utc(), Style { color: true, ..at(76) });
    let mut stripped = String::new();
    let mut rest = coloured.as_str();
    while let Some((before, after)) = rest.split_once("\x1b[") {
        stripped.push_str(before);
        rest = after.split_once('m').unwrap().1;
    }
    stripped.push_str(rest);
    let trimmed = |text: &str| text.lines().map(|l| l.trim_end().to_string()).collect::<Vec<_>>();
    assert_eq!(trimmed(&stripped), trimmed(&plain));
    assert!(coloured.len() > plain.len());
}

#[test]
fn a_problem_comes_first_with_what_to_do_about_it() {
    let (mut facts, live) = atlas();
    facts.problems = vec![Problem {
        what: "services: jellyfin (exited)\x1b[2J".into(),
        since: Some(NOW - 2_700),
        command: "moi check services".into(),
    }];
    let drawn = draw::screen(&facts, &live, &Zone::utc(), at(76));
    golden("problem-76.txt", &drawn);
    assert!(!drawn.contains('\x1b'), "what a container is called cannot clear the screen");
    assert!(drawn.find("jellyfin").unwrap() < drawn.find("vitals").unwrap());
    facts.problems.push(facts.problems[0].clone());
    assert!(draw::screen(&facts, &live, &Zone::utc(), at(76)).contains("I need you for 2 things."));
}

#[test]
fn what_is_wrong_at_cloudflare_is_a_problem_that_reads_on_into_its_status() {
    let (mut facts, live) = atlas();
    facts.services.iter_mut().find(|s| s.name == "tunnel").unwrap().state = State::Bad;
    facts.services.iter_mut().find(|s| s.name == "tunnel").unwrap().says = "failing".into();
    facts.problems = vec![
        Problem {
            what: "ssh: SSH tunnel down: no edge connections".into(),
            since: Some(NOW - 600),
            command: "moi check ssh".into(),
        },
        Problem {
            what: "Cloudflare: record CNAME ssh.example.com: gone (and 1 more)".into(),
            since: Some(NOW - 7_200),
            command: "moi cloudflare status".into(),
        },
    ];
    golden("cloudflare-76.txt", &draw::screen(&facts, &live, &Zone::utc(), at(76)));
    golden("cloudflare-40.txt", &draw::screen(&facts, &live, &Zone::utc(), at(40)));
}

/// Every feature on: AdGuard Home, the names, Uptime Kuma with alerts, the firewall, devbox, Beszel,
/// the tunnel, the user's own checks, three disks and a full list of what waits.
fn everything() -> (Facts, Live) {
    let (mut facts, live) = atlas();
    facts.services = vec![
        service("containers", State::Good, "44 running", None),
        service("dns", State::Good, "AdGuard answers", None),
        service("sites", State::Good, "12 at home, 3 public", None),
        service("backup", State::Good, "", Some(NOW - 59_100)),
        service("drill", State::Good, "restored", Some(NOW - 200_000)),
        service("monitors", State::Good, "31 kept", None),
        service("alerts", State::Good, "email and phone", None),
        service("last boot", State::Good, "25 of 25 checks", None),
        service("firewall", State::Good, "firewalld: 4 opened", None),
        service("devbox", State::Resting, "asleep", None),
        service("metrics", State::Good, "hub, agent, relay", None),
        service("tunnel", State::Good, "ok", None),
        service("ups", State::Good, "ok", None),
        service("certs", State::Good, "ok", None),
    ];
    facts.disks.push(Disk {
        mount: "/mnt/media".into(),
        used: Some(72),
        bytes: 8_000_000_000_000,
        limit: 90,
        note: "31C".into(),
    });
    facts.lately = vec![
        Event { at: NOW - 2_700, what: "changed: /etc/hosts".into() },
        Event { at: NOW - 9_000, what: "named: photos.home".into() },
        Event { at: NOW - 40_000, what: "updated: Uptime Kuma 2.0.2".into() },
        Event { at: NOW - 90_000, what: "healed: proxy network".into() },
        Event { at: NOW - 120_000, what: "certificate renewed".into() },
    ];
    facts.waiting = vec![
        Waiting { what: "36 updates, with".into(), command: "sudo apt upgrade".into() },
        Waiting { what: "1 gap in".into(), command: "moi audit".into() },
        Waiting { what: "2 left over in".into(), command: "moi clean".into() },
    ];
    (facts, live)
}

#[test]
fn with_everything_on_the_screen_stays_one_screen_and_folds_only_what_is_fine() {
    let (facts, live) = everything();
    let wide = draw::screen(&facts, &live, &Zone::utc(), at(76));
    golden("everything-76.txt", &wide);
    golden("everything-40.txt", &draw::screen(&facts, &live, &Zone::utc(), at(40)));
    assert!(wide.lines().count() <= 35, "{} lines:\n{wide}", wide.lines().count());
    // what waits takes two lines with its command: the fewest lines are folded that make it fit, one row
    assert!(wide.contains("● 3 more are fine"), "only as many as it takes are folded:\n{wide}");
    let (mut short, _) = everything();
    short.waiting.truncate(1);
    let fits = draw::screen(&short, &live, &Zone::utc(), at(76));
    assert!(!fits.contains("more are fine"), "what fits is not folded:\n{fits}");
    // four more checks of the user's: past 35 lines, healthy lesser lines become one
    let (mut more, _) = everything();
    for name in ["nas", "printer", "solar", "router"] {
        more.services.push(service(name, State::Good, "ok", None));
    }
    let wide = draw::screen(&more, &live, &Zone::utc(), at(76));
    assert!(wide.lines().count() <= 35, "{} lines:\n{wide}", wide.lines().count());
    assert!(wide.contains("more are fine"), "{wide}");
    for always in ["dns", "containers", "sites", "tunnel", "backup"] {
        assert!(wide.lines().any(|l| l.split_whitespace().any(|w| w == always)), "{always} is folded away:\n{wide}");
    }

    // several problems: each failing line is shown, whatever its weight
    let (mut facts, live) = everything();
    for (name, says) in
        [("metrics", "the agent does not answer"), ("alerts", "email refused"), ("dns", "AdGuard does not answer")]
    {
        let line = facts.services.iter_mut().find(|s| s.name == name).unwrap();
        line.state = State::Bad;
        line.says = says.into();
    }
    facts.problems = vec![
        Problem {
            what: "dns: AdGuard Home does not answer on 192.0.2.10:53".into(),
            since: Some(NOW - 600),
            command: "moi init adguard".into(),
        },
        Problem {
            what: "metrics: the agent on atlas does not answer the hub".into(),
            since: Some(NOW - 1_800),
            command: "moi init beszel".into(),
        },
        Problem {
            what: "alerts: the mail server refused the login".into(),
            since: Some(NOW - 7_200),
            command: "moi monitors test".into(),
        },
    ];
    let wide = draw::screen(&facts, &live, &Zone::utc(), at(76));
    golden("everything-problems-76.txt", &wide);
    golden("everything-problems-40.txt", &draw::screen(&facts, &live, &Zone::utc(), at(40)));
    for failing in ["✗ metrics", "✗ alerts", "✗ dns"] {
        assert!(wide.contains(failing), "{failing}:\n{wide}");
    }
}

#[test]
fn old_facts_never_look_current() {
    let (facts, live) = atlas();
    let say = |facts: &Facts, live: &Live| draw::screen(facts, live, &Zone::utc(), at(76));
    assert!(say(&facts, &live).contains("All is well. I've been up 3 days."));
    let stopped = say(&facts, &Live { running: false, ..live.clone() });
    assert!(
        stopped.contains("I stopped looking at 20:24.")
            && stopped
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .contains("moi's service is stopped: nothing reports to Uptime Kuma")
            && stopped.contains("moi doctor --fix"),
        "{stopped}"
    );
    let stuck = say(&facts, &Live { now: NOW + 3600, ..live.clone() });
    assert!(stuck.contains("I haven't looked since 20:24.") && !stuck.contains("All is well"), "{stuck}");
    let starting = say(&Facts { unchecked: 2, ..facts.clone() }, &live);
    assert!(starting.contains("I'm still looking around.") && !starting.contains("All is well"), "{starting}");
    let nothing = say(&Facts { server: "atlas".into(), ..Facts::default() }, &live);
    assert!(nothing.contains("I have nothing to tell yet.") && !nothing.contains("All is well"), "{nothing}");
}

/// At a login a minute after a boot the service runs and is taking its first look: that is no "✗
/// moi's service is not doing its work". The daemon says that it started before it has anything to
/// tell, and until the limit a boot has, the screen says that it starts: no ✗, no command. Past the
/// limit with still nothing, or with the service gone, the ✗ is there.
#[test]
fn right_after_a_boot_a_service_that_runs_and_has_nothing_to_tell_yet_is_starting_not_broken() {
    let s = server("screen-first-look");
    let flat = |text: &str| text.split_whitespace().collect::<Vec<_>>().join(" ");
    let broken = "moi's service is not doing its work";
    // nothing wrote anything, and nothing runs: as it was
    let (_, nobody) = s.moi(&[]);
    assert!(flat(&nobody).contains(broken) && nobody.contains("systemctl status moi"), "{nobody}");
    // the daemon started 45 seconds ago, on a machine that is up for a minute
    s.fixture.write(Path::new("/proc/uptime"), b"62.10 100.00\n", 0o444).unwrap();
    let now = cestmoi::host::unix_seconds(s.host.now());
    screen::started(&s.host, now - 45).unwrap();
    assert_eq!(s.mode(screen::FACTS), 0o644, "no root needed to look");
    let (code, first) = s.moi(&[]);
    assert_eq!(code, 0);
    assert!(first.contains("Starting after a reboot (45s): moi is taking its first look."), "{first}");
    assert!(!flat(&first).contains(broken) && !first.contains("✗") && !first.contains("systemctl"), "{first}");
    assert!(!first.contains("All is well") && first.contains("memory"), "{first}");
    // ten minutes later, with still nothing: that is broken
    s.fixture.set_now(std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(now + 555).unwrap()));
    let (_, late) = s.moi(&[]);
    assert!(flat(&late).contains(broken) && late.contains("systemctl status moi"), "{late}");
    assert!(!late.contains("Starting after a reboot"), "{late}");
    // within the limit, and the service is gone: broken too
    s.fixture.set_now(std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(now).unwrap()));
    let facts = Facts { pid: Some(4242), ..screen::read(s.host.as_ref()).unwrap() };
    s.host.write(Path::new(screen::FACTS), serde_json::to_string(&facts).unwrap().as_bytes(), 0o644).unwrap();
    s.put("/proc/1/comm", "systemd\n", 0o444);
    let (_, gone) = s.moi(&[]);
    assert!(flat(&gone).contains(broken) && !gone.contains("Starting after a reboot"), "{gone}");
    // a service that started on a machine long up did not start after a reboot
    let (facts, live) = atlas();
    let started = Facts { at: 0, started: live.now - 45, problems: Vec::new(), ..facts };
    let said = draw::screen(&started, &live, &Zone::utc(), at(76));
    assert!(said.contains("Starting (45s): moi is taking its first look.") && !said.contains("✗"), "{said}");
}

/// The daemon starts again (an update, a restart by hand) and what it wrote before is still there,
/// under the old process: until its first job ends, the screen does not say that the service stopped.
#[test]
fn a_daemon_that_starts_again_is_not_a_service_that_stopped() {
    let s = server("screen-restart");
    let (facts, _) = atlas();
    s.host.create_dir_all(Path::new("/run/moi"), 0o755).unwrap();
    let now = cestmoi::host::unix_seconds(s.host.now());
    let before = Facts { pid: Some(4242), at: now - 60, stale_at: now + 900, ..facts };
    s.host.write(Path::new(screen::FACTS), serde_json::to_string(&before).unwrap().as_bytes(), 0o644).unwrap();
    s.put("/proc/1/comm", "systemd\n", 0o444);
    let (_, stopped) = s.moi(&[]);
    assert!(stopped.contains("I stopped looking"), "{stopped}");
    screen::started(&s.host, now).unwrap();
    let (_, again) = s.moi(&[]);
    assert!(!again.contains("I stopped looking") && !again.contains("moi's service is"), "{again}");
    assert_eq!(screen::read(s.host.as_ref()).unwrap().at, now - 60, "what the last look found stays");
}

#[test]
fn the_daemon_keeps_the_screen_current_and_anyone_can_look() {
    let s = server("screen-daemon");
    // without a daemon: what the machine says by itself, and that nobody looks after it
    let (code, out) = s.moi(&[]);
    assert_eq!(code, 0);
    assert!(out.contains("I have nothing to tell yet.") && out.contains("memory"), "{out}");

    s.fixture.set_http(Arc::new(|_, _| b"HTTP/1.1 200 OK\r\nContent-Length: 2\r\n\r\nok".to_vec()));
    let mut daemon = s.daemon();
    daemon.tick().unwrap();
    assert_eq!(s.mode(screen::FACTS), 0o644, "no root needed to look");
    let facts = screen::read(s.host.as_ref()).unwrap();
    assert_eq!(facts.server, "atlas");
    assert_eq!(facts.graphs["memory"].last().unwrap(), &Some(38));
    assert_eq!(facts.graphs["memory"].iter().flatten().count(), 1, "hours nobody looked in are gaps");
    assert_eq!(facts.disks.iter().map(|d| d.mount.as_str()).collect::<Vec<_>>(), ["/", "/mnt/storage"]);
    assert!(facts.services.iter().any(|s| s.name == "containers" && s.says.ends_with(" running")), "{facts:?}");

    // a container stops: on the screen after the next round, with since when
    let db = StateDir::new("/var/lib/moi").open_db(s.host.as_ref()).unwrap();
    let before = facts.at;
    db.conn()
        .execute("INSERT INTO check_results (check_name, at, status, message) VALUES ('resources', ?1, 'down', 'Problem: swap read back at 21 MB/s for 5+ min (memory pressure) | RAM 38%, swap 90%')", [before + 10])
        .unwrap();
    db.conn().execute("INSERT INTO backup_runs (at, status, duration_s) VALUES (?1, 'ok', 360)", [before]).unwrap();
    let state = StateDir::new("/var/lib/moi");
    let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    s.fixture.advance(Duration::from_secs(60));
    let facts = screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
    let problem = facts.problems.iter().find(|p| p.what.starts_with("resources: ")).unwrap();
    assert_eq!(
        (problem.what.as_str(), problem.since),
        ("resources: swap read back at 21 MB/s for 5+ min (memory pressure)", Some(before + 10))
    );
    assert_eq!(facts.limits["swap"], 80, "a swap that is read back is shown as the alarm it is");
    // where the kernel swaps early, the problem names the setting, and `moi doctor` the command
    s.host.create_dir_all(Path::new("/proc/sys/vm"), 0o755).unwrap();
    s.host.write(Path::new("/proc/sys/vm/swappiness"), b"60\n", 0o644).unwrap();
    let facts = screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
    let problem = facts.problems.iter().find(|p| p.what.starts_with("resources: ")).unwrap();
    assert!(
        problem.what.ends_with("(memory pressure); vm.swappiness is 60, and 10 keeps programs out of swap"),
        "{problem:?}"
    );
    screen::write(&s.host, &loaded.config, Path::new("/etc/moi/moi.toml"), &state, &loaded.masker, false).unwrap();
    let (_, doctor) = s.moi(&["doctor"]);
    let doctor = doctor.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        doctor.contains("from 60 to 10") && doctor.contains("echo 'vm.swappiness = 10' | sudo tee /etc/sysctl.d/99-swappiness.conf && sudo sysctl -p /etc/sysctl.d/99-swappiness.conf"),
        "{doctor}"
    );
    // set already: only less in memory helps, and nothing is told to be set
    s.host.write(Path::new("/proc/sys/vm/swappiness"), b"10\n", 0o644).unwrap();
    let (_, doctor) = s.moi(&["doctor"]);
    assert!(doctor.contains("Run less at once, or add memory") && !doctor.contains("sysctl"), "{doctor}");
    assert!(facts.lately.iter().any(|e| e.what == "backup finished in 6m 00s"), "{:?}", facts.lately);
    // a job that failed: the command shown runs it again, and so says why
    db.conn()
        .execute("INSERT INTO schedule_runs (job, last_run, last_status) VALUES ('snapshot', ?1, 'failed')", [before])
        .unwrap();
    let facts = screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
    let failed = facts.problems.iter().find(|p| p.what == "the last snapshot failed").unwrap();
    assert_eq!((failed.command.as_str(), failed.since), ("moi snapshot", Some(before)));

    // the next recorded run is fine again: the problem is gone, and that it was there is not forgotten
    s.fixture.advance(Duration::from_secs(240));
    daemon.tick().unwrap();
    let facts = screen::read(s.host.as_ref()).unwrap();
    assert!(!facts.problems.iter().any(|p| p.command == "moi check resources"), "{:?}", facts.problems);
    assert!(facts.lately.iter().any(|e| e.what == "resources: fine again"), "{:?}", facts.lately);

    let (code, json) = s.moi(&["--json"]);
    assert_eq!(code, 0);
    let json: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["facts"]["server"], "atlas");
    assert_eq!(json["live"]["vitals"]["memory"], 38);
}

#[test]
fn a_site_that_fails_is_not_a_container_that_fails() {
    let s = server("screen-sites");
    s.daemon().tick().unwrap();
    let state = StateDir::new("/var/lib/moi");
    let db = state.open_db(s.host.as_ref()).unwrap();
    // the boot is judged: while it settles, a site that does not answer is starting
    cestmoi::restore::verify::verified(&db);
    let loaded = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let states = |message: &str| {
        db.conn()
            .execute(
                "INSERT INTO check_results (check_name, at, status, message) VALUES ('services', 1, 'down', ?1)",
                [message],
            )
            .unwrap();
        let facts = screen::gather(&s.host, &loaded.config, &state, &db, &loaded.masker);
        ["containers", "sites", "firewall"].map(|name| facts.services.iter().find(|s| s.name == name).unwrap().state)
    };
    use State::{Bad, Good};
    let site =
        "public:books.example.com/ (HTTP 521 in 0.4s (Cloudflare couldn't reach the origin); DNS now: 203.0.113.12) ";
    assert_eq!(states(&format!("Failing: {site}; 1 host paused")), [Good, Bad, Good]);
    assert_eq!(states("Failing: sonarr (exited) sonarr (no IP) "), [Bad, Good, Good]);
    assert_eq!(states("Failing: firewall (missing: -A DOCKER-USER -j DROP) "), [Good, Good, Bad]);
    assert_eq!(states(&format!("Failing: sonarr (exited) {site}")), [Bad, Bad, Good]);
}

#[test]
fn what_waits_for_the_owner_is_a_list_with_commands() {
    let s = server("screen-waiting");
    s.put("/run/reboot-required", "", 0o644);
    s.put("/var/lib/update-notifier/updates-available", "\n36 updates can be applied immediately.\n", 0o644);
    s.put("/var/lib/moi/state/audit.md", "- ✗ one\n- review two\n- ✗ three\n", 0o600);
    s.daemon().tick().unwrap();
    let facts = screen::read(s.host.as_ref()).unwrap();
    let waiting: Vec<(&str, &str)> = facts.waiting.iter().map(|w| (w.what.as_str(), w.command.as_str())).collect();
    // no Uptime Kuma is set up here, so nobody is told: that waits too, with the command that asks
    let nobody = ("nobody is told when something breaks: say who with", "moi init monitors");
    let upgrade = "sudo apt upgrade";
    // the recovery card's secrets wait until the user says they are kept off this server
    let card = ("the recovery card's secrets to keep elsewhere, see", "moi recovery-card");
    assert_eq!(
        waiting,
        [("a restart, with", "sudo reboot"), ("36 updates, with", upgrade), ("2 gaps in", "moi audit"), nobody, card]
    );
    let (_, out) = s.moi(&[]);
    let said = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains(&format!(
            "waiting for you: a restart, with sudo reboot; 36 updates, with {upgrade}; 2 gaps in moi audit; nobody is told when something breaks: say who with moi init monitors; the recovery card's secrets to keep elsewhere, see moi recovery-card"
        )),
        "{out}"
    );
}

/// One gap whose line names the one command that closes it: the line that waits names that command.
#[test]
fn one_gap_waits_with_the_command_that_closes_it() {
    let s = server("screen-waiting-one-gap");
    let gap = "- ✗ container **pooler** has 3 MiB written inside the container itself (not in a volume): lost when it is recreated. `moi keep pooler` says its image makes it again and nothing of it is to keep\n";
    s.put("/var/lib/moi/state/audit.md", gap, 0o600);
    s.daemon().tick().unwrap();
    let facts = screen::read(s.host.as_ref()).unwrap();
    let waiting: Vec<(&str, &str)> = facts.waiting.iter().map(|w| (w.what.as_str(), w.command.as_str())).collect();
    assert!(waiting.contains(&("1 gap in moi audit, closed by", "moi keep pooler")), "{waiting:?}");
}

#[test]
fn one_screen_is_written_and_one_waits_however_many_jobs_end() {
    let turns = turns::Turns::default();
    let (began, begun) = mpsc::channel();
    let (go, gate) = mpsc::channel::<()>();
    let gate = Arc::new(Mutex::new(gate));
    let take = |n: u32| {
        let (began, gate) = (began.clone(), Arc::clone(&gate));
        turns.take("moi-screen-test", n, move |n| {
            began.send(n).unwrap();
            gate.lock().unwrap().recv().unwrap();
            assert_ne!(n, 1, "a write that crashes is not the last one");
        });
    };
    let wait = Duration::from_secs(10);
    take(1);
    assert_eq!(begun.recv_timeout(wait), Ok(1));
    (2..=50).for_each(&take);
    assert!(begun.try_recv().is_err(), "the first one hangs, and nothing starts beside it");
    go.send(()).unwrap();
    assert_eq!(begun.recv_timeout(wait), Ok(50), "the latest is the one that waited");
    go.send(()).unwrap();
    assert!(begun.recv_timeout(Duration::from_millis(100)).is_err(), "the ones between are not made up for");
    take(51);
    assert_eq!(begun.recv_timeout(wait), Ok(51));
    go.send(()).unwrap();
}

#[test]
fn a_disk_that_hangs_is_asked_once_until_it_answers() {
    let disk = Arc::new(());
    let (answer, hangs) = mpsc::channel::<()>();
    let short = Duration::from_millis(20);
    assert_eq!(turns::ask(&disk, "/mnt", short, move |()| hangs.recv().is_ok()), None);
    for _ in 0..20 {
        assert_eq!(turns::ask(&disk, "/mnt", short, |()| panic!("asked again")), None::<()>);
    }
    let long = Duration::from_secs(10);
    assert_eq!(turns::ask(&disk, "/", long, |()| 1), Some(1), "the others are still asked");
    answer.send(()).unwrap();
    let again = (0..500).find_map(|_| {
        std::thread::sleep(Duration::from_millis(10));
        turns::ask(&disk, "/mnt", long, |()| 2)
    });
    assert_eq!(again, Some(2));
}

#[test]
fn a_daemon_that_is_gone_is_noticed_where_processes_can_be_seen() {
    let s = server("screen-gone");
    let facts = Facts { pid: Some(4242), ..atlas().0 };
    assert!(screen::live(s.host.as_ref(), Some(&facts)).running, "hidden processes say nothing");
    s.put("/proc/1/comm", "systemd\n", 0o444);
    assert!(!screen::live(s.host.as_ref(), Some(&facts)).running);
    s.put("/proc/4242/comm", "moi\n", 0o444);
    assert!(screen::live(s.host.as_ref(), Some(&facts)).running);
}

#[test]
fn a_server_without_moi_is_told_how_to_begin_and_other_commands_still_need_theirs() {
    let host = common::minimal();
    let cli = cli::parse(&["--config", "/nowhere/moi.toml"]).unwrap();
    let e = cli::execute(&cli, Arc::new(host), &mut Vec::new()).unwrap_err();
    assert!(e.exit_code() == 2 && e.to_string().contains("moi init"), "{e}");
    for incomplete in ["devbox", "monitors", "secret"] {
        assert!(cli::parse(&[incomplete]).is_err(), "{incomplete}");
    }
}

#[test]
fn the_address_is_the_one_the_default_route_leaves_by() {
    let s = server("screen-address");
    s.put(
        "/proc/net/route",
        "Iface\tDestination\tGateway\tFlags\tRefCnt\tUse\tMetric\tMask\tMTU\tWindow\tIRTT\neno1\t00000000\t010200C0\t0003\t0\t0\t100\t00000000\t0\t0\t0\ndocker0\t000011AC\t00000000\t0001\t0\t0\t0\t0000FFFF\t0\t0\t0\neno1\t000200C0\t00000000\t0001\t0\t0\t100\t00FFFFFF\t0\t0\t0\n",
        0o444,
    );
    s.put(
        "/proc/net/fib_trie",
        "Main:\n  +-- 0.0.0.0/0 3 0 5\n     |-- 172.17.0.1\n        /32 host LOCAL\n     |-- 192.0.2.0\n        /24 link UNICAST\n     |-- 192.0.2.10\n        /32 host LOCAL\n     |-- 192.0.2.255\n        /32 link BROADCAST\n",
        0o444,
    );
    s.daemon().tick().unwrap();
    assert_eq!(screen::read(s.host.as_ref()).unwrap().address.as_deref(), Some("192.0.2.10"));
}

// ------------------------------------------------------------------------------------------------ login

const HEADER: &str = "/etc/update-motd.d/00-header";
const SYSINFO: &str = "/etc/update-motd.d/50-landscape-sysinfo";
const RESTART: &str = "/etc/update-motd.d/98-reboot-required";
const ZPROFILE: &str = "/etc/zsh/zprofile";

fn ubuntu(test: &str) -> Server {
    let s = server(test);
    s.put("/usr/local/bin/moi", "#!moi\n", 0o755);
    s.fixture.add_command("systemctl daemon-reload", 0, "");
    s.fixture.add_command("systemctl enable --now moi.service", 0, "");
    s.fixture.add_command("systemctl disable --now moi.service", 0, "");
    s.put(HEADER, "#!/bin/sh\n", 0o755);
    s.put(RESTART, "#!/bin/sh\n", 0o755);
    s.put("/usr/share/landscape/landscape-sysinfo.wrapper", "#!/bin/sh\n", 0o755);
    s.host.symlink(Path::new("/usr/share/landscape/landscape-sysinfo.wrapper"), Path::new(SYSINFO)).unwrap();
    s.put(ZPROFILE, "# /etc/zsh/zprofile: like /etc/profile, for zsh\n", 0o644);
    s
}

#[test]
fn the_login_is_changed_only_after_a_yes() {
    let s = ubuntu("screen-login-no");
    for args in [&["init"][..], &["init", "--yes"]] {
        assert_eq!(s.moi(args).0, 0);
        assert!(!login::installed(s.host.as_ref()) && s.mode(HEADER) == 0o755, "{args:?}: nobody answered");
    }
    // Enter for the questions before it (no group to change; no Cloudflare token in the passwords and
    // keys step; how the user hears of each of the three heal rules' repairs; no public domain, which
    // nobody answered yet; `--yes` took the shared network and said no to Beszel, which is not asked
    // again), no to Homepage, which `--yes` left open, then no
    for _ in 0..6 {
        s.fixture.answer("");
    }
    s.fixture.answer("n");
    s.fixture.answer("n");
    assert_eq!(s.moi(&["init"]).0, 0);
    assert!(!login::installed(s.host.as_ref()));
    let asked = s.fixture.asked();
    // the question as it reads, without the line breaks of its wrapping
    let question = asked.last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    for named in ["00-header", "50-landscape-sysinfo", ZPROFILE, "moi uninstall"] {
        assert!(question.contains(named), "{named} is not in: {question}");
    }
    assert!(!question.contains("98-reboot-required"), "{question}");
}

#[test]
fn a_yes_puts_moi_in_place_of_the_systems_text_and_uninstall_puts_that_back() {
    let s = ubuntu("screen-login-yes");
    let zprofile = s.host.read_to_string(Path::new(ZPROFILE)).unwrap();
    s.put(login::MESSAGE, "moi: verify FAILED: 1 of 25 checks\n", 0o644);
    // Enter: no group to change, no Cloudflare token (the credentials step), how the user hears of
    // each of the three heal rules' repairs, the shared network as proposed, no public domain; no to
    // AdGuard Home's names; no to Homepage; Enter to no Beszel and to the screen at login
    for answer in ["", "", "", "", "", "", "", "n", "n", "", ""] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("- /etc/profile.d/moi.sh: the system's own text at login → moi's screen at every login"),
        "{:#?}\n{out}",
        s.fixture.asked()
    );
    assert_eq!((s.mode(HEADER), s.mode(RESTART)), (0o644, 0o755), "a needed restart is still said");
    assert!(s.host.symlink_metadata(Path::new(SYSINFO)).is_err());
    assert_eq!(s.mode("/usr/share/landscape/landscape-sysinfo.wrapper"), 0o755, "the package's file is left alone");
    assert!(!s.host.exists(Path::new(login::MESSAGE)));

    // again, after an update brought one back: the same, without a question, and once only
    s.host.set_mode(Path::new(HEADER), 0o755).unwrap();
    let asked = s.fixture.asked().len();
    assert_eq!(s.moi(&["init"]).0, 0);
    assert_eq!((s.mode(HEADER), s.fixture.asked().len()), (0o644, asked));
    let script = s.host.read_to_string(Path::new(login::SCRIPT)).unwrap();
    assert_eq!(script.matches("# off /etc/update-motd.d/00-header 755\n").count(), 1, "{script}");
    assert_eq!(s.host.read_to_string(Path::new(ZPROFILE)).unwrap().matches("moi:begin").count(), 1);
    // the group named: the question is whether it stays, and its Now says it is there; Enter keeps it
    s.fixture.answer("");
    assert_eq!(s.moi(&["init", "login"]).0, 0);
    let question = s.fixture.asked().last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(question.contains("Now: whoever logs in to this server first sees moi's screen"), "{question}");
    assert!(
        question.contains("Keep it at login?") && !question.contains("the text the system shows by itself"),
        "{question}"
    );
    assert!(login::installed(s.host.as_ref()));

    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    let said = out.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains("- moi's screen at login: shown when you log in, in place of the system's own text → the system's own text at login is back, as it was before moi;"),
        "{out}"
    );
    assert_eq!(s.mode(HEADER), 0o755);
    assert_eq!(
        s.host.read_link(Path::new(SYSINFO)).unwrap(),
        Path::new("/usr/share/landscape/landscape-sysinfo.wrapper")
    );
    assert_eq!(s.host.read_to_string(Path::new(ZPROFILE)).unwrap(), zprofile);
    assert!(!login::installed(s.host.as_ref()));
}

#[test]
fn the_login_script_greets_people_only_and_once() {
    let s = ubuntu("screen-login-script");
    let dir = common::scratch("screen-login-shell");
    let moi = dir.join("moi");
    std::fs::write(&moi, "#!/bin/sh\necho hello >> \"$HOME/greeted\"\n").unwrap();
    std::fs::set_permissions(&moi, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    login::install(s.host.as_ref(), moi.to_str().unwrap()).unwrap();
    let script = dir.join("moi.sh");
    std::fs::write(&script, s.host.read_to_string(Path::new(login::SCRIPT)).unwrap()).unwrap();
    // `ssh host command`, scp and rsync: no terminal, not interactive, and not a word
    let out = std::process::Command::new("sh")
        .args(["-eu", "-c", ". \"$1\"; echo done", "sh"])
        .arg(&script)
        .env_clear()
        .env("HOME", &dir)
        .env("PATH", "/usr/bin:/bin")
        .output()
        .unwrap();
    assert_eq!((String::from_utf8_lossy(&out.stdout).as_ref(), out.stderr.len()), ("done\n", 0));
    assert!(!dir.join("greeted").exists());
}

#[test]
fn moi_s_screen_at_login_switches_ubuntus_login_news_off_and_uninstall_switches_it_on_again() {
    let s = ubuntu("screen-login-news");
    s.fixture.add_command("systemctl is-enabled motd-news.timer", 0, "enabled\n");
    s.fixture.add_command("systemctl disable --now motd-news.timer", 0, "");
    s.fixture.add_command("systemctl enable --now motd-news.timer", 0, "");
    // the question says so before the yes
    let asked = login::question(s.host.as_ref()).render("[Y/n]", 400).split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(asked.contains("motd-news.timer, which fetches Ubuntu's news for that text, is switched off"), "{asked}");
    s.host.changes().take();
    login::install(s.host.as_ref(), "/usr/local/bin/moi").unwrap();
    assert!(s.fixture.commands_run().iter().any(|c| c == "systemctl disable --now motd-news.timer"));
    // the record is written before, and the change is kept with its undo
    assert!(s.host.read_to_string(Path::new(login::SCRIPT)).unwrap().contains("# timer motd-news.timer enabled\n"));
    let changes = s.host.changes().take();
    let news = changes.iter().find(|c| c.what == "timer motd-news.timer").expect("the timer's change");
    assert!(news.undo.as_deref().is_some_and(|u| u.contains("moi uninstall")), "{news:?}");
    // its service's last failure is forgotten with it: nothing counts it as a failed unit any more
    assert!(
        s.fixture.commands_run().iter().any(|c| c == "systemctl reset-failed motd-news.timer motd-news.service"),
        "{:?}",
        s.fixture.commands_run()
    );
    // uninstall puts it back
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.commands_run().iter().any(|c| c == "systemctl enable --now motd-news.timer"), "{out}");
    assert!(!login::installed(s.host.as_ref()));
}
