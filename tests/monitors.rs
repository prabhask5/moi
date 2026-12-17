//! Uptime Kuma inventory, desired monitors and the adoption planner (ARCHITECTURE.md § Monitors).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::config::{self, Config, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::monitors::inventory::{self, DockerHost};
use cestmoi::monitors::{
    self, Absence, Action, Answer, Binding, Desired, Held, Inventory, Kind, KumaMonitor, Plan, Wanted, Whose,
};
use cestmoi::proxy::To;
use cestmoi::routes::{Book, Entry, Who};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;

const KUMA_DB: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    overlay: PathBuf,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    // a server that has just booted: what is missing waits ten minutes before its monitor is paused (a
    // server up for longer pauses it at the first look: P of QA pass 3, whose test says so)
    fixture.write(std::path::Path::new("/proc/uptime"), b"120.00 100.00\n", 0o444).unwrap();
    Server { host: fixture.clone(), fixture, overlay }
}

impl Server {
    fn db(&self) -> Db {
        let state = StateDir::new("/var/lib/moi");
        state.ensure(self.host.as_ref()).unwrap();
        state.open_db(self.host.as_ref()).unwrap()
    }

    fn wanted(&self) -> Wanted {
        monitors::desired(self.host.as_ref(), &self.config(), &Docker::new(self.host.clone()), &self.db())
    }

    fn config(&self) -> Config {
        config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config
    }

    fn edit_config(&self, edit: impl FnOnce(String) -> String) {
        let path = Path::new("/etc/moi/moi.toml");
        let text = edit(self.host.read_to_string(path).unwrap());
        self.host.write(path, text.as_bytes(), 0o644).unwrap();
    }

    /// (exit code, stdout or the error) of an in-process `moi …`.
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }
}

// ------------------------------------------------------------------ inventory

#[test]
fn the_inventory_is_read_from_kumas_database_found_through_its_container() {
    let s = server("monitors-inventory");
    let docker = Docker::new(s.host.clone());
    assert_eq!(inventory::locate(s.host.as_ref(), &docker).as_deref(), Some(KUMA_DB));
    let found = inventory::read(s.host.as_ref(), KUMA_DB).unwrap();
    assert_eq!(found.monitors.len(), 21);
    let resources = &found.monitors[0];
    assert_eq!(
        (resources.id, resources.name.as_str(), resources.kind.as_str(), resources.active),
        (1, "Server Resources", "push", true)
    );
    assert_eq!((resources.interval, resources.push_token.as_deref()), (Some(360), Some("FAKEresourcesTok01")));
    assert_eq!(resources.notifications, ["Email"]);
    assert_eq!(resources.last_status.as_deref(), Some("up"));
    let devbox = found.monitors.iter().find(|m| m.name == "devbox").unwrap();
    assert!(!devbox.active, "paused");
    assert_eq!(
        found.monitors.iter().filter(|m| m.is_watchdog()).map(|m| m.name.as_str()).collect::<Vec<_>>(),
        ["healthchecks.io watchdog"]
    );
    assert_eq!(found.notifications, [(1, "Email".to_string())]);
    assert!(found.tags.iter().any(|(_, name)| name == "public"));
    // nobody made these with moi: whatever their description says, they are somebody else's
    assert_eq!(devbox.description.as_deref(), Some("paused: VM is rebuilt on demand"));
    assert!(found.monitors.iter().all(|m| m.owner_key().is_none() && m.whose() == Whose::Other));
    let adguard = found.monitors.iter().find(|m| m.name == "AdGuard DNS").unwrap();
    assert_eq!(
        (adguard.hostname.as_deref(), adguard.port, adguard.dns_server.as_deref()),
        (Some("example.com"), Some(53), None)
    );
    // this Kuma has no docker hosts table at all: that is "none", not an error
    assert_eq!(found.docker_hosts, Vec::<DockerHost>::new());
}

#[test]
fn reading_never_changes_the_database_or_leaves_files_next_to_it() {
    let s = server("monitors-read-only");
    let real = common::fixture_dir("atlas").join("root").join(KUMA_DB.trim_start_matches('/'));
    let before = std::fs::read(&real).unwrap();
    let listing = |dir: &Path| {
        let mut names: Vec<_> = std::fs::read_dir(dir).unwrap().map(|e| e.unwrap().file_name()).collect();
        names.sort();
        names
    };
    let files = listing(real.parent().unwrap());
    inventory::read(s.host.as_ref(), KUMA_DB).unwrap();
    assert_eq!(s.moi(&["monitors", "sync", "--dry-run"]).0, 0);
    assert!(std::fs::read(&real).unwrap() == before);
    assert_eq!(listing(real.parent().unwrap()), files, "no -wal, -shm or journal files");
    assert!(!s.overlay.join(KUMA_DB.trim_start_matches('/')).exists(), "and no copy in the overlay");
}

/// A database with whatever schema a test wants, in the overlay.
fn kuma_db(s: &Server, sql: &str) -> String {
    let dir = s.overlay.join("srv/kuma");
    std::fs::create_dir_all(&dir).unwrap();
    let conn = rusqlite::Connection::open(dir.join("kuma.db")).unwrap();
    conn.execute_batch(sql).unwrap();
    "/srv/kuma/kuma.db".to_string()
}

#[test]
fn columns_and_tables_another_kuma_version_lacks_are_simply_absent() {
    let s = server("monitors-schema");
    // no push_token, docker_*, parent or maxretries columns; no notification, tag or heartbeat tables
    let db = kuma_db(
        &s,
        "CREATE TABLE monitor (id INTEGER PRIMARY KEY, name TEXT, type TEXT, active BOOLEAN, interval INTEGER, url TEXT);
         INSERT INTO monitor VALUES (7, 'Site', 'http', 1, 60, 'https://example.com/'), (8, 'Paused', 'push', 0, 300, NULL);",
    );
    let found = inventory::read(s.host.as_ref(), &db).unwrap();
    assert_eq!(found.monitors.len(), 2);
    let site = &found.monitors[0];
    assert_eq!(
        (site.name.as_str(), site.url.as_deref(), site.push_token.as_deref(), site.parent, site.last_status.as_deref()),
        ("Site", Some("https://example.com/"), None, None, None)
    );
    assert!(!found.monitors[1].active);
    assert!(found.notifications.is_empty() && found.tags.is_empty() && found.docker_hosts.is_empty());

    // a 2.x-style database: docker hosts, tags, heartbeats
    let db = kuma_db(
        &s,
        "DROP TABLE monitor;
         CREATE TABLE monitor (id INTEGER PRIMARY KEY, name TEXT, type TEXT, active BOOLEAN, interval INTEGER, maxretries INTEGER, push_token TEXT, docker_container TEXT, docker_host INTEGER, url TEXT, parent INTEGER, conditions TEXT);
         CREATE TABLE docker_host (id INTEGER PRIMARY KEY, user_id INT, docker_daemon TEXT, docker_type TEXT, name TEXT);
         CREATE TABLE tag (id INTEGER PRIMARY KEY, name TEXT, color TEXT);
         CREATE TABLE monitor_tag (id INTEGER PRIMARY KEY, monitor_id INT, tag_id INT, value TEXT);
         CREATE TABLE heartbeat (id INTEGER PRIMARY KEY, monitor_id INT, status INT, msg TEXT, time DATETIME);
         INSERT INTO docker_host VALUES (1, 1, '/var/run/docker.sock', 'socket', 'local');
         INSERT INTO tag VALUES (1, 'moi', '#000');
         ALTER TABLE monitor ADD COLUMN description TEXT;
         ALTER TABLE monitor ADD COLUMN hostname TEXT;
         ALTER TABLE monitor ADD COLUMN port INTEGER;
         ALTER TABLE monitor ADD COLUMN dns_resolve_server TEXT;
         ALTER TABLE monitor ADD COLUMN dns_resolve_type TEXT;
         INSERT INTO monitor VALUES (3, 'Web', 'docker', 1, 60, 1, NULL, 'web', 1, NULL, 2, '[]', 'Managed by moi (container:web)', NULL, NULL, NULL, NULL);
         INSERT INTO monitor VALUES (4, 'DNS', 'dns', 1, 60, 0, NULL, NULL, NULL, NULL, NULL, '[]', NULL, 'google.com', 53, '192.168.7.10', 'A');
         INSERT INTO monitor_tag VALUES (1, 3, 1, '');
         INSERT INTO heartbeat VALUES (1, 3, 1, 'running', '2026-11-26 16:00:00'), (2, 3, 0, 'exited', '2026-11-26 16:59:00');",
    );
    let found = inventory::read(s.host.as_ref(), &db).unwrap();
    let web = &found.monitors[0];
    assert_eq!(
        (web.docker_container.as_deref(), web.docker_host, web.parent, web.retries),
        (Some("web"), Some(1), Some(2), Some(1))
    );
    assert_eq!(web.tags, ["moi"]);
    assert_eq!(web.whose(), Whose::Moi("container:web"), "the tag and the description make it moi's");
    let dns = &found.monitors[1];
    assert_eq!(
        (dns.hostname.as_deref(), dns.dns_server.as_deref(), dns.dns_type.as_deref(), dns.port),
        (Some("google.com"), Some("192.168.7.10"), Some("A"), Some(53))
    );
    assert_eq!(web.last_status.as_deref(), Some("down"), "the latest heartbeat");
    assert_eq!(found.docker_hosts, [DockerHost { id: 1, name: "local".into(), daemon: "/var/run/docker.sock".into() }]);
    // not a Kuma database
    let other = s.overlay.join("srv/other.db");
    rusqlite::Connection::open(&other).unwrap().execute_batch("CREATE TABLE t (x)").unwrap();
    assert!(inventory::read(s.host.as_ref(), "/srv/other.db").is_none());
    assert!(inventory::read(s.host.as_ref(), "/srv/missing.db").is_none());
}

// ------------------------------------------------------------------ what moi wants

#[test]
fn desired_monitors_follow_the_config() {
    let s = server("monitors-desired");
    s.edit_config(|t| t.replace("[boot]\n", "[boot]\nverify_monitor = \"Server Boot\"\n"));
    let wanted = s.wanted();
    assert!(wanted.unjudged.is_empty());
    let brief: Vec<(&str, &str, Kind, u64, u64)> = wanted
        .rows
        .iter()
        .take(10)
        .map(|d| (d.owner.as_str(), d.name.as_str(), d.kind, d.interval, d.retries))
        .collect();
    assert_eq!(
        brief,
        [
            ("check:resources", "Server Resources", Kind::Push, 360, 1),
            ("check:storage", "Server Storage", Kind::Push, 360, 1),
            ("check:services", "Server Internal Services", Kind::Push, 360, 1),
            ("check:backup", "Server Backup", Kind::Push, 90_000, 1),
            // on by itself where backups are configured
            ("backup:drill", "Server Backup Drill", Kind::Push, 691_200, 1),
            ("freshness:snapshot", "Server Snapshot", Kind::Push, 93_600, 1),
            ("boot:verify", "Server Boot", Kind::Push, 2_592_000, 1),
            ("adguard:dns", "AdGuard DNS", Kind::Dns, 60, 0),
            ("service:dokploy", "Docker: Dokploy", Kind::Push, 60, 1),
            ("service:dokploy-postgres", "Docker: Dokploy Postgres", Kind::Push, 60, 1),
        ]
    );
    // AdGuard is asked on the server's LAN address for a name out there
    let adguard = &wanted.rows[7];
    assert_eq!(
        (adguard.hostname.as_deref(), adguard.dns_server.as_deref()),
        (Some("google.com"), Some("192.168.7.10"))
    );
    // Dokploy's two services are push monitors, named after no task; its applications are not moi's
    assert_eq!((wanted.rows[8].owner.as_str(), wanted.rows[8].container.as_deref()), ("service:dokploy", None));
    assert!(!wanted.rows.iter().any(|d| d.owner.contains("stencil") || d.owner.contains("dokploy-beacon")));
    // one docker monitor per container that is meant to keep running; swarm tasks belong to their service
    let containers: Vec<&Desired> = wanted.rows.iter().filter(|d| d.owner.starts_with("container:")).collect();
    assert_eq!(containers.len(), 35);
    assert!(
        containers
            .iter()
            .all(|d| d.interval == 60 && d.owner == format!("container:{}", d.container.as_deref().unwrap()))
    );
    let name =
        |container: &str| containers.iter().find(|d| d.container.as_deref() == Some(container)).unwrap().name.as_str();
    assert_eq!(
        (name("uptime-kuma"), name("jellyfin"), name("supabase-db")),
        ("Docker: Uptime Kuma", "Docker: Jellyfin", "Docker: Supabase Database")
    );

    // switches
    s.edit_config(|t| {
        t.replace("containers = true", "containers = false")
            .replace("freshness = true", "freshness = false")
            .replace("[backup]\n", "[backup]\ndrill = \"off\"\n")
    });
    assert_eq!(
        s.wanted().rows.iter().map(|d| d.owner.as_str()).collect::<Vec<_>>(),
        ["check:resources", "check:storage", "check:services", "check:backup", "boot:verify", "adguard:dns"]
    );
    // a custom check reports where its owner says, and to nothing without a name
    s.edit_config(|t| format!("{t}\n[[checks.custom]]\nname = \"certs\"\nrun = \"/bin/true\"\ninterval = \"1h\"\nmonitor = \"Certificates\"\n\n[[checks.custom]]\nname = \"quiet\"\nrun = \"/bin/true\"\n"));
    let wanted = s.wanted();
    let certs = wanted.rows.iter().find(|d| d.owner == "check:certs").unwrap();
    assert_eq!((certs.name.as_str(), certs.interval), ("Certificates", 4320));
    assert!(!wanted.rows.iter().any(|d| d.owner == "check:quiet"));
    // without Uptime Kuma nothing is wanted at all
    s.edit_config(|t| t.replace("[monitors.kuma]\n", "[monitors.kuma]\nenabled = false\n"));
    assert_eq!(s.wanted().rows, []);
}

#[test]
fn the_names_are_mois_and_the_removed_keys_are_errors() {
    let s = server("monitors-names");
    for (key, section) in [
        ("monitor = \"Mine\"", "[checks.resources]"),
        ("monitor = \"Mine\"", "[checks.storage]"),
        ("monitor = \"Mine\"", "[checks.services]"),
        ("orphan_after = \"7d\"", "[monitors]"),
        ("monitor = \"Mine\"", "[devbox]"),
        ("updates_monitor = \"Mine\"", "[devbox]"),
    ] {
        let fixture = common::minimal_rw("monitors-removed-keys");
        common::write_config(&fixture, &format!("{section}\n{key}\n"), None);
        let err =
            config::load(fixture.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap_err().to_string();
        assert!(err.contains("unknown key"), "{section} {key}: {err}");
    }
    let fixture = common::minimal_rw("monitors-removed-keys");
    common::write_config(&fixture, "[checks.backup]\nmonitor = \"Mine\"\n", None);
    let err = config::load(fixture.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap_err().to_string();
    assert!(err.contains("unknown"), "{err}");
    // the owner cannot give one of moi's names to a monitor of their own
    s.edit_config(|t| {
        format!("{t}\n[[checks.custom]]\nname = \"certs\"\nrun = \"/bin/true\"\nmonitor = \"Server Backup\"\n")
    });
    let err = config::load(s.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap_err().to_string();
    assert!(err.contains("\"Server Backup\" is the name of a monitor moi makes itself"), "{err}");

    assert_eq!(monitors::capital_case("uptime-kuma"), "Uptime Kuma");
    assert_eq!(monitors::capital_case("outline_redis.1"), "Outline Redis 1");
    assert_eq!(monitors::fixed_name("check:ssh"), Some("SSH Tunnel"));
    assert_eq!(monitors::fixed_name("devbox:dns"), Some("Devbox DNS Record"));
}

/// The inspect of a container of the fixture, to change and serve again.
fn inspect_of(name: &str) -> (String, serde_json::Value) {
    let list: serde_json::Value = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap(),
    )
    .unwrap();
    let id = list.as_array().unwrap().iter().find(|c| c["Names"][0] == format!("/{name}").as_str()).unwrap()["Id"]
        .as_str()
        .unwrap()
        .to_string();
    let inspect = serde_json::from_slice(
        &std::fs::read(common::fixture_dir("atlas").join(format!("docker/containers/{id}/json.json"))).unwrap(),
    )
    .unwrap();
    (id, inspect)
}

#[test]
fn a_container_monitor_is_named_after_the_known_app_or_the_part_and_keeps_known_words_in_capitals() {
    let s = server("monitors-names-of-apps");
    // atlas as the owner's server had it: AdGuard Home and the DDNS updater under longer names
    for (old, new) in [("adguard", "adguardhome"), ("ddns", "cloudflare-ddns")] {
        let (id, mut inspect) = inspect_of(old);
        inspect["Name"] = format!("/{new}").into();
        s.fixture.set_docker(&format!("/containers/{id}/json"), &inspect.to_string());
    }
    let wanted = s.wanted();
    let name = |container: &str| {
        wanted
            .rows
            .iter()
            .find(|d| d.owner == format!("container:{container}"))
            .unwrap_or_else(|| panic!("no monitor for {container}"))
            .name
            .clone()
    };
    let names: Vec<String> =
        ["adguardhome", "qbittorrent", "sabnzbd", "bookorbit", "supabase-db", "cloudflare-ddns"].map(name).to_vec();
    assert_eq!(
        names,
        [
            "Docker: AdGuard Home",
            "Docker: qBittorrent",
            "Docker: SABnzbd",
            "Docker: BookOrbit",
            "Docker: Supabase Database",
            "Docker: Cloudflare DDNS"
        ]
    );
    // Supabase's containers are named after Supabase's parts, where the image tells which
    assert_eq!(
        ["supabase-auth", "supabase-rest", "supabase-storage", "supabase-studio", "supabase-pooler", "supabase-envoy"]
            .map(name),
        [
            "Docker: Supabase Auth",
            "Docker: Supabase REST",
            "Docker: Supabase Storage",
            "Docker: Supabase Studio",
            "Docker: Supabase Pooler",
            "Docker: Supabase API Gateway"
        ]
    );
    // a second container of one app keeps its own name; known words stay in capitals
    assert_eq!(
        (name("dozzle"), name("host-logs"), name("bookorbit-db")),
        ("Docker: Dozzle".into(), "Docker: Host Logs".into(), "Docker: BookOrbit DB".into())
    );
    assert_eq!(monitors::capital_case("my-vpn-ui"), "My VPN UI");
}

#[test]
fn no_two_of_mois_monitors_have_names_that_read_alike_and_a_clash_is_called_after_the_container() {
    let s = server("monitors-names-unlike");
    // the DDNS updater under the name an owner gives it, and devbox's record kept by moi's push monitor
    let (id, mut inspect) = inspect_of("ddns");
    inspect["Name"] = "/cloudflare-ddns".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &inspect.to_string());
    s.host.create_dir_all(Path::new("/etc/devbox"), 0o755).unwrap();
    s.host.write(Path::new("/etc/devbox/devbox.toml"), b"[hosts]\ncode = \"code.example.com\"\n", 0o644).unwrap();
    s.db().set_setting("devbox.dns", r#"{"zone":"FAKEzone","host":"devbox.example.com","records":[]}"#);
    let wanted = s.wanted();
    let name =
        |owner: &str| wanted.rows.iter().find(|d| d.owner == owner).unwrap_or_else(|| panic!("{owner}")).name.clone();
    assert_eq!(name("devbox:dns"), "Devbox DNS Record");
    assert_eq!(name("container:cloudflare-ddns"), "Docker: Cloudflare DDNS");
    // capitals and spaces do not tell two names apart
    assert!(monitors::same_name("Docker: Cloudflare Ddns", "docker:cloudflareDDNS"));
    assert!(!monitors::same_name("Docker: Cloudflare DDNS", "Devbox DNS Record"));
    for (i, a) in wanted.rows.iter().enumerate() {
        for b in &wanted.rows[i + 1..] {
            assert!(!monitors::same_name(&a.name, &b.name), "{} ({}) and {} ({})", a.name, a.owner, b.name, b.owner);
        }
    }
    // a second container that would read alike is called after the container
    let (id, mut other) = inspect_of("watchtower");
    other["Name"] = "/cloudflare_ddns".into();
    other["Config"]["Image"] = inspect["Config"]["Image"].clone();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &other.to_string());
    let wanted = s.wanted();
    let names: Vec<&str> = wanted
        .rows
        .iter()
        .filter(|d| d.owner.starts_with("container:cloudflare") && d.owner.contains("ddns"))
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(names, ["Docker: Cloudflare DDNS", "Docker: Cloudflare DDNS container"]);
}

#[test]
fn a_public_names_monitor_is_called_after_its_first_part_and_the_next_part_on_a_clash() {
    let s = server("monitors-names-public");
    let entry = |name: &str| Entry {
        name: name.into(),
        public: true,
        container: "jellyfin".into(),
        to: To::Container { name: "jellyfin".into(), port: 8096 },
        app: "Jellyfin".into(),
        who: Who::Me,
        health: "/health".into(),
        open: Vec::new(),
        blocked: Vec::new(),
        only: Vec::new(),
        keyword: None,
        over: false,
        problem: None,
        task: false,
        home: None,
        key: false,
    };
    let db = s.db();
    Book {
        names: vec![
            entry("media-requests.example.com"),
            entry("media.example.com"),
            entry("media.example.org"),
            entry("media.example.net"),
        ],
        ..Book::default()
    }
    .save(&db);
    let wanted = s.wanted();
    let names: Vec<&str> =
        wanted.rows.iter().filter(|d| d.owner.starts_with("route:")).map(|d| d.name.as_str()).collect();
    assert_eq!(names, ["Media Requests", "Media", "Media Example", "media.example.net"]);
    assert_eq!(monitors::public_title("notes.example.com", &[]), "Notes");
}

/// M of QA pass 3: a public name behind the sign-in with no health path (`--health none`) had its
/// monitor deleted, history and all, "because the name is switched off". It keeps a monitor, which the
/// daemon's routes job reports to, and only the owner's removal of the name takes it away.
#[test]
fn a_public_name_without_a_health_path_keeps_a_monitor() {
    let s = server("monitors-no-health");
    Book {
        names: vec![Entry {
            name: "database.example.com".into(),
            public: true,
            container: "supabase-studio".into(),
            to: To::Container { name: "supabase-studio".into(), port: 3000 },
            app: "Supabase".into(),
            who: Who::Me,
            health: String::new(),
            open: Vec::new(),
            blocked: Vec::new(),
            only: Vec::new(),
            keyword: None,
            over: false,
            problem: None,
            task: false,
            home: None,
            key: false,
        }],
        ..Book::default()
    }
    .save(&s.db());
    let wanted = s.wanted();
    let row = wanted.rows.iter().find(|d| d.owner == "route:database.example.com").expect("a monitor is wanted");
    assert_eq!((row.name.as_str(), row.kind), ("Database", Kind::Push));
    // what `moi route add` says of it is this push monitor, never "no monitor" (4Q of QA pass 4)
    let entry = Book::load(&s.db()).names[0].clone();
    let says = cestmoi::routes::monitor_words(&entry, None);
    assert!(says.starts_with("a push monitor in Uptime Kuma"), "{says}");
    assert!(!says.contains("no monitor"), "{says}");

    // 4Q of QA pass 4: `route edit --who anyone` said "a monitor in Uptime Kuma on https://…" and left the
    // push monitor as it was. Open to everybody, it is asked as a visitor asks it: the same monitor, an
    // http one now, changed in place with its history
    let mut book = Book::load(&s.db());
    book.names[0].who = Who::Anyone;
    book.save(&s.db());
    let rows: Vec<Desired> = s.wanted().rows.into_iter().filter(|d| d.owner == "route:database.example.com").collect();
    assert_eq!(rows[0].kind, Kind::Http, "{rows:?}");
    let plan = Case::new(rows).plan(vec![mine(9, "Database", "push", "route:database.example.com")]);
    let step = plan.steps.iter().find(|s| s.kuma_id == Some(9)).expect("a step for it");
    assert_eq!((step.action, step.detail.as_str()), (Action::Update, "type push → http"));

    // once the owner removed it, its monitor goes, and the reason says it was the owner's removal
    let case = Case::new(Vec::new());
    let plan = case.plan(vec![mine(9, "Database", "push", "route:database.example.com")]);
    let step = plan.steps.iter().find(|s| s.kuma_id == Some(9)).expect("a step for it");
    assert_eq!(step.action, Action::Delete);
    assert!(step.why.starts_with("you removed the public name database.example.com"), "{}", step.why);
}

/// 4AL of QA pass 4: the owner stopped a container with a public name, and the name's monitor
/// alerted. Its monitor is paused with the container's, never deleted, and watches again when it runs.
#[test]
fn a_public_names_monitor_is_paused_while_its_container_is_stopped() {
    let s = server("monitors-public-stopped");
    Book {
        names: vec![Entry {
            name: "media.example.com".into(),
            public: true,
            container: "jellyfin".into(),
            to: To::Container { name: "jellyfin".into(), port: 8096 },
            app: "Jellyfin".into(),
            who: Who::Me,
            health: "/health".into(),
            open: Vec::new(),
            blocked: Vec::new(),
            only: Vec::new(),
            keyword: None,
            over: false,
            problem: None,
            task: false,
            home: None,
            key: false,
        }],
        ..Book::default()
    }
    .save(&s.db());
    assert!(s.wanted().rows.iter().any(|d| d.owner == "route:media.example.com"), "wanted while jellyfin runs");
    let (id, mut jellyfin) = inspect_of("jellyfin");
    jellyfin["State"]["Running"] = false.into();
    jellyfin["State"]["Status"] = "exited".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &jellyfin.to_string());
    let wanted = s.wanted();
    assert!(!wanted.rows.iter().any(|d| d.owner == "route:media.example.com"));
    assert!(wanted.stopped.contains("route:media.example.com"), "{:?}", wanted.stopped);
    // the plan pauses it: never a deletion, which would lose its history
    let mut case = Case::new(Vec::new());
    case.stopped.insert("route:media.example.com".to_string());
    let plan = case.plan(vec![mine(9, "Media", "http", "route:media.example.com")]);
    let step = plan.steps.iter().find(|s| s.kuma_id == Some(9)).expect("a step for it");
    assert_eq!(step.action, Action::Pause);
    assert!(step.why.starts_with("the container behind the public name media.example.com is stopped"), "{}", step.why);
}

#[test]
fn a_monitor_moi_renames_is_changed_in_place_and_keeps_its_history() {
    let case = Case::new(vec![
        row("service:dokploy", "Docker: Dokploy", Kind::Push, 60),
        row("devbox:dns", "Devbox DNS Record", Kind::Push, 600),
    ]);
    let mut record = mine(3, "Cloudflare DDNS", "push", "devbox:dns");
    record.interval = Some(600);
    let plan = case.plan(vec![mine(2, "Dokploy", "push", "service:dokploy"), record]);
    assert_eq!(
        brief(&plan),
        [
            (Action::Update, "Dokploy", "name Dokploy → Docker: Dokploy"),
            (Action::Update, "Cloudflare DDNS", "name Cloudflare DDNS → Devbox DNS Record")
        ]
    );
    assert_eq!(plan.steps.iter().map(|s| s.kuma_id).collect::<Vec<_>>(), [Some(2), Some(3)], "the same monitors");
}

#[test]
fn a_push_monitor_that_gets_reports_moi_did_not_send_is_named_with_who_probably_sent_them() {
    let s = server("monitors-foreign-pushes");
    let copy = s.overlay.join(KUMA_DB.trim_start_matches('/'));
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(common::fixture_dir("atlas").join("root").join(KUMA_DB.trim_start_matches('/')), &copy).unwrap();
    let db = s.db();
    monitors::apply::bind(&db, "check:resources", 1, Some("FAKEresourcesTok01"), 0).unwrap();
    // moi began to write down its own reports before the fixture's heartbeats
    let since = 1_795_711_200; // 2026-11-26 16:40 UTC
    db.set_setting("monitors.sent", &serde_json::json!({ "check:resources": [since, ["older"]] }).to_string());
    monitors::look_for_foreign(&s.host, &db, KUMA_DB);
    let found = monitors::foreign(&db);
    assert_eq!(found.len(), 1, "{found:?}");
    assert!(
        found[0]
            .starts_with("the push monitor \"Server Resources\" gets reports moi did not send (\"up: CPU 4% | Mem 41%"),
        "{found:?}"
    );
    // what moi sent itself is no problem
    db.set_setting(
        "monitors.sent",
        &serde_json::json!({ "check:resources": [since, ["older", "CPU 4% | Mem 41% | Swap 2% | Temp 48C | Load 0.42"]] })
            .to_string(),
    );
    monitors::look_for_foreign(&s.host, &db, KUMA_DB);
    assert_eq!(monitors::foreign(&db), Vec::<String>::new());
}

#[test]
fn a_container_without_a_restart_policy_gets_no_monitor_and_two_of_one_name_differ() {
    let s = server("monitors-desired-restart");
    let (id, mut watchtower) = inspect_of("watchtower");
    watchtower["HostConfig"]["RestartPolicy"]["Name"] = "no".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &watchtower.to_string());
    let wanted = s.wanted();
    assert!(!wanted.rows.iter().any(|d| d.owner == "container:watchtower"));
    assert_eq!(wanted.rows.iter().filter(|d| d.owner.starts_with("container:")).count(), 34);

    // `host-logs` and `host_logs` read the same in capital case: the second is called after its container
    watchtower["HostConfig"]["RestartPolicy"]["Name"] = "always".into();
    watchtower["Name"] = "/host_logs".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &watchtower.to_string());
    let wanted = s.wanted();
    let names: Vec<&str> = wanted
        .rows
        .iter()
        .filter(|d| d.owner.replace('_', "-") == "container:host-logs")
        .map(|d| d.name.as_str())
        .collect();
    assert_eq!(names, ["Docker: Host Logs", "Docker: Host Logs container"]);
}

/// 4AK of QA pass 4: a swarm service is watched by a push monitor, which the services check feeds
/// from the service's tasks: a task replaced (a boot, an update) is no 404 and no down. A docker
/// monitor moi had for it becomes a push monitor in place, with its name and history.
#[test]
fn a_swarm_service_is_a_push_monitor_fed_by_its_tasks_and_changed_in_place() {
    let s = server("monitors-desired-service");
    let wanted = s.wanted();
    for owner in ["service:dokploy", "service:dokploy-postgres"] {
        let row = wanted.rows.iter().find(|d| d.owner == owner).unwrap();
        assert_eq!((row.kind, &row.container), (Kind::Push, &None), "{owner}");
    }
    // the task is replaced: nothing of the monitor follows its name
    let (id, mut task) = inspect_of("dokploy.1.95aca2b6ec54770bef3e7fc04");
    task["Name"] = "/dokploy.1.0123456789abcdef01234567".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &task.to_string());
    let again = s.wanted();
    assert_eq!(
        again.rows.iter().find(|d| d.owner == "service:dokploy"),
        wanted.rows.iter().find(|d| d.owner == "service:dokploy")
    );
    // the docker monitor moi made before is changed in place
    let case = Case::new(vec![row("service:dokploy", "Docker: Dokploy", Kind::Push, 60)]);
    let plan = case.plan(vec![mine(3, "Docker: Dokploy", "docker", "service:dokploy")]);
    assert_eq!(brief(&plan), [(Action::Update, "Docker: Dokploy", "type docker → push")]);
    let step = &plan.steps[0];
    assert_eq!(step.kuma_id, Some(3), "the same monitor");
    assert!(step.why.starts_with("a swarm service's task is renamed at every boot and update"), "{}", step.why);
    assert_eq!(step.after.as_deref(), Some("a push monitor, with its name and history"));
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
}

// ------------------------------------------------------------------ the planner

fn row(owner: &str, name: &str, kind: Kind, interval: u64) -> Desired {
    Desired {
        owner: owner.to_string(),
        name: name.to_string(),
        default: None,
        kind,
        interval,
        retries: 1,
        container: owner.strip_prefix("container:").map(str::to_string),
        url: None,
        hostname: None,
        dns_server: None,
        web: None,
    }
}

fn kuma(id: i64, name: &str, kind: &str) -> KumaMonitor {
    KumaMonitor {
        id,
        name: name.to_string(),
        kind: kind.to_string(),
        active: true,
        interval: Some(60),
        retries: Some(1),
        notifications: vec!["Email".to_string()],
        ..KumaMonitor::default()
    }
}

/// A monitor moi made for `owner`.
fn mine(id: i64, name: &str, kind: &str, owner: &str) -> KumaMonitor {
    KumaMonitor {
        tags: vec!["moi".to_string()],
        description: Some(format!("Managed by moi ({owner})")),
        docker_container: owner.strip_prefix("container:").map(str::to_string),
        // as moi makes one: a monitor that asks no address has Kuma's empty one (T of QA pass 3)
        url: (!matches!(kind, "http" | "keyword")).then(|| monitors::NO_ADDRESS.to_string()),
        ..kuma(id, name, kind)
    }
}

fn inventory_of(monitors: Vec<KumaMonitor>) -> Inventory {
    Inventory { monitors, notifications: vec![(1, "Email".to_string())], ..Inventory::default() }
}

fn bound(owner: &str, id: i64) -> Binding {
    Binding { owner: owner.to_string(), kuma_id: Some(id), push_token: None, paused_by_moi: false }
}

struct Case {
    config: Config,
    rows: Vec<Desired>,
    bindings: Vec<Binding>,
    absences: std::collections::BTreeMap<String, Absence>,
    unjudged: Vec<&'static str>,
    /// The containers that are on the server, stopped or not.
    there: std::collections::BTreeSet<String>,
    /// The public names whose container is stopped.
    stopped: std::collections::BTreeSet<String>,
}

impl Case {
    fn new(rows: Vec<Desired>) -> Self {
        // a directory of its own: tests run at once, and one's scratch must not remove another's
        static CASES: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let n = CASES.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let mut config = server(&format!("monitors-planner-{n}")).config();
        config.monitors.healthchecks.expect_watchdog = false;
        Self {
            config,
            rows,
            bindings: Vec::new(),
            absences: Default::default(),
            unjudged: Vec::new(),
            there: Default::default(),
            stopped: Default::default(),
        }
    }

    fn plan(&self, monitors: Vec<KumaMonitor>) -> Plan {
        let wanted = Wanted {
            rows: self.rows.clone(),
            unjudged: self.unjudged.clone(),
            there: self.there.clone(),
            stopped: self.stopped.clone(),
        };
        monitors::plan(&self.config, &wanted, &inventory_of(monitors), &self.bindings, &self.absences, &[])
    }
}

fn brief(plan: &Plan) -> Vec<(Action, &str, &str)> {
    plan.steps.iter().map(|s| (s.action, s.monitor.as_str(), s.detail.as_str())).collect()
}

#[test]
fn only_the_tag_and_the_description_make_a_monitor_mois() {
    let named = kuma(1, "Jellyfin", "docker");
    assert_eq!(named.whose(), Whose::Other, "not its name");
    let mut tagged = kuma(2, "Jellyfin", "docker");
    tagged.tags = vec!["moi".to_string()];
    assert_eq!(tagged.whose(), Whose::Other, "not the tag alone");
    let mut described = kuma(3, "Jellyfin", "docker");
    described.description = Some("Managed by moi (container:jellyfin)".to_string());
    assert_eq!(described.whose(), Whose::Other, "not the description alone");
    let both = mine(4, "Anything", "docker", "container:jellyfin");
    assert_eq!(both.whose(), Whose::Moi("container:jellyfin"));
    let mut handed_over = both.clone();
    handed_over.tags.push("manual".to_string());
    assert_eq!(handed_over.whose(), Whose::Manual, "`manual` wins");
    let mut reworded = both;
    reworded.description = Some("Managed by moi (container:jellyfin) and by me".to_string());
    assert_eq!(reworded.whose(), Whose::Other);
}

#[test]
fn a_monitor_of_mois_is_put_right_in_place_and_one_that_is_right_is_not_mentioned() {
    let case = Case::new(vec![
        row("check:resources", "Server Resources", Kind::Push, 360),
        row("container:jellyfin", "Jellyfin", Kind::Docker, 60),
        row("container:sonarr", "Sonarr", Kind::Docker, 60),
    ]);
    let mut resources = mine(1, "atlas: resources", "push", "check:resources");
    resources.interval = Some(300);
    resources.notifications.clear();
    let mut jellyfin = mine(2, "Jellyfin", "docker", "container:jellyfin");
    jellyfin.retries = Some(3);
    let sonarr = mine(3, "Sonarr", "docker", "container:sonarr");
    let plan = case.plan(vec![resources, jellyfin, sonarr, kuma(9, "Notes", "http")]);
    assert_eq!(
        brief(&plan),
        [
            (
                Action::Update,
                "atlas: resources",
                "interval 300 → 360, name atlas: resources → Server Resources, notifications none → Email"
            ),
            (Action::Update, "Jellyfin", "retries 3 → 1"),
        ]
    );
    assert_eq!((plan.steps[0].kuma_id, plan.steps[0].owner.as_str()), (Some(1), "check:resources"));
    assert!(plan.questions.is_empty() && plan.notes.is_empty() && plan.warnings.is_empty());

    // an empty list of notifications means: as they are
    let mut case = case;
    case.config.monitors.kuma.notifications.clear();
    let mut resources = mine(1, "Server Resources", "push", "check:resources");
    resources.interval = Some(360);
    resources.notifications = vec!["Somebody".to_string()];
    let plan = case.plan(vec![
        resources,
        mine(2, "Jellyfin", "docker", "container:jellyfin"),
        mine(3, "Sonarr", "docker", "container:sonarr"),
    ]);
    assert_eq!(brief(&plan), []);
}

#[test]
fn a_type_is_changed_in_place_and_a_pause_of_the_owner_stays() {
    let mut case = Case::new(vec![
        row("devbox", "Devbox", Kind::Http, 60),
        row("container:jellyfin", "Jellyfin", Kind::Docker, 60),
    ]);
    let wrong = mine(1, "Devbox", "ping", "devbox");
    let mut paused = mine(2, "Jellyfin", "docker", "container:jellyfin");
    paused.active = false;
    // a monitor of moi's of another type is put right in place, keeping its name, history and alerts
    // (4AK of QA pass 4); one the owner paused stays paused
    let plan = case.plan(vec![wrong.clone(), paused.clone()]);
    assert_eq!(brief(&plan), [(Action::Update, "Devbox", "type ping → http")]);
    assert_eq!(plan.steps[0].kuma_id, Some(1), "the same monitor");
    assert!(plan.warnings.is_empty(), "{:?}", plan.warnings);
    // moi resumes what it paused itself, and only that
    case.bindings = vec![Binding { paused_by_moi: true, ..bound("container:jellyfin", 2) }];
    let plan = case.plan(vec![wrong, paused]);
    assert_eq!(
        brief(&plan),
        [
            (Action::Update, "Devbox", "type ping → http"),
            (Action::Resume, "Jellyfin", "the container jellyfin is back")
        ]
    );
}

#[test]
fn of_two_monitors_with_one_key_the_remembered_one_is_mois_else_the_lowest() {
    let mut case = Case::new(vec![row("container:jellyfin", "Jellyfin", Kind::Docker, 60)]);
    let mut original = mine(7, "Jellyfin", "docker", "container:jellyfin");
    original.interval = Some(120);
    // Kuma's "Clone": tags and description come along
    let mut clone = mine(12, "Jellyfin (copy)", "docker", "container:jellyfin");
    clone.interval = Some(30);
    let plan = case.plan(vec![original.clone(), clone.clone()]);
    assert_eq!(brief(&plan), [(Action::Update, "Jellyfin", "interval 120 → 60")]);
    assert_eq!(plan.steps[0].kuma_id, Some(7), "the lowest id");
    assert_eq!(plan.notes.len(), 1);
    assert!(
        plan.notes[0].starts_with("\"Jellyfin (copy)\" (id 12) carries the same owner key as \"Jellyfin\" (id 7)"),
        "{:?}",
        plan.notes
    );
    case.bindings = vec![bound("container:jellyfin", 12)];
    let plan = case.plan(vec![original, clone]);
    assert_eq!(plan.steps[0].kuma_id, Some(12), "the one moi remembers");
    assert_eq!(plan.steps.len(), 1, "the other is left alone");
    assert!(plan.notes[0].starts_with("\"Jellyfin\" (id 7) carries the same owner key"));
}

#[test]
fn a_monitor_somebody_made_is_only_ever_part_of_a_question() {
    let mut rows = vec![
        row("container:jellyfin", "Jellyfin", Kind::Docker, 60),
        row("container:sonarr", "Sonarr", Kind::Docker, 60),
        row("check:backup", "Server Backup", Kind::Push, 90_000),
        row("container:radarr", "Radarr", Kind::Docker, 60),
    ];
    rows.push(Desired {
        url: Some("https://code.example.com/__devbox/health".into()),
        ..row("devbox", "Devbox", Kind::Http, 60)
    });
    let case = Case::new(rows);
    // the same container under another name; the same name on another type; a push monitor's name; the same URL
    let mut media = kuma(1, "Media server", "docker");
    media.docker_container = Some("jellyfin".to_string());
    let sonarr = kuma(2, "Sonarr", "http");
    let backup = kuma(3, "Server Backup", "push");
    let mut health = kuma(4, "Code", "keyword");
    health.url = Some("https://code.example.com/__devbox/health".to_string());
    // a container that is not on this machine's Docker is another thing
    let mut elsewhere = kuma(5, "Radarr on the NAS", "docker");
    (elsewhere.docker_container, elsewhere.docker_host) = (Some("radarr".to_string()), Some(44));
    let others = vec![media, sonarr, backup, health, elsewhere];
    let mut plan = case.plan(others.clone());
    assert_eq!(brief(&plan), [(Action::Create, "Radarr", "container radarr on docker host local")]);
    let asked: Vec<(&str, &str, &str)> =
        plan.questions.iter().map(|q| (q.monitor.as_str(), q.owner.as_str(), q.why.as_str())).collect();
    assert_eq!(
        asked,
        [
            ("Media server", "container:jellyfin", "checks the container jellyfin, as moi's would"),
            ("Sonarr", "container:sonarr", "has the name moi's would have"),
            ("Server Backup", "check:backup", "has the name moi's would have"),
            ("Code", "devbox", "asks https://code.example.com/__devbox/health, as moi's would"),
        ]
    );
    // the question names the monitor, what it has in common with moi's, and what each answer does
    let first = plan.questions[0].question().render("[y/N]", 1000).trim_start().to_string();
    assert!(first.starts_with("The monitor \"Media server\" in Uptime Kuma\n"), "{first}");
    assert!(
        first.contains(
            "it is a docker monitor that moi did not make, and it checks the container jellyfin, as moi's would"
        ),
        "{first}"
    );
    assert!(first.contains("If no:    \"Media server\" stays as it is and gets the tag `manual`"), "{first}");
    assert!(first.contains("Undo:     `moi monitors managed 1` after a no: it takes the tag `manual` off"), "{first}");
    assert!(first.ends_with("Keep it, or replace it with moi's? [y/N] "), "{first}");
    let push = plan.questions[2].question().render("[y/N]", 1000);
    assert!(push.contains("is made beside it all the same, because only moi sends it reports"), "{push}");
    assert_eq!(plan.waiting().len(), 4);

    // nobody answers: nothing is made and nothing changed for these
    plan.answer(&mut |_| None);
    assert_eq!((plan.steps.len(), plan.questions.len()), (1, 4));

    // replace one, keep the others
    plan.answer(&mut |q| Some(if q.monitor == "Media server" { Answer::Replace } else { Answer::Keep }));
    assert!(plan.questions.is_empty());
    assert_eq!(
        brief(&plan)[1..],
        [
            (Action::Replace, "Media server", "moi's \"Jellyfin\" in its place; a copy of it goes to the archive"),
            (Action::Manual, "Sonarr", "kept as yours: tagged `manual`"),
            (Action::Manual, "Server Backup", "kept as yours: tagged `manual`"),
            // only moi can feed a push monitor: it is made beside the one that is kept
            (Action::Create, "Server Backup", "beside the one of that name you keep"),
            (Action::Manual, "Code", "kept as yours: tagged `manual`"),
        ]
    );
    assert_eq!(plan.steps[1].desired.as_ref().map(|d| d.owner.as_str()), Some("container:jellyfin"));

    // kept once, a monitor is never asked about again, and moi makes none for what it checks
    let kept: Vec<KumaMonitor> = others
        .into_iter()
        .map(|mut m| {
            m.tags.push("manual".to_string());
            m
        })
        .collect();
    let plan = case.plan(kept);
    assert!(plan.questions.is_empty());
    assert_eq!(
        brief(&plan),
        [
            (Action::Create, "Server Backup", "expects word from moi every 25 hours"),
            (Action::Create, "Radarr", "container radarr on docker host local"),
        ]
    );
}

#[test]
fn a_manual_monitor_for_something_that_is_gone_blocks_nothing_and_is_never_touched() {
    let case = Case::new(vec![row("container:jellyfin", "Jellyfin", Kind::Docker, 60)]);
    let mut old = mine(5, "Portainer", "docker", "container:portainer");
    old.tags.push("manual".to_string());
    let plan = case.plan(vec![old]);
    assert_eq!(brief(&plan), [(Action::Create, "Jellyfin", "container jellyfin on docker host local")]);
}

/// M of QA pass 3: a monitor is deleted, history and all, only where the owner removed what it watched
/// (here: a container gone for seven days); what the configuration switches off and a container that is
/// stopped are paused, and wait for the owner's yes at a terminal.
#[test]
fn what_the_configuration_turns_off_is_paused_and_only_what_the_owner_removed_is_deleted() {
    let mut case = Case::new(vec![row("check:resources", "Server Resources", Kind::Push, 360)]);
    let monitors = || {
        vec![
            mine(1, "Server Resources", "push", "check:resources"),
            mine(2, "Server Storage", "push", "check:storage"),
            mine(3, "Devbox", "http", "devbox"),
            mine(4, "Portainer", "docker", "container:portainer"),
            mine(5, "AdGuard DNS", "dns", "adguard:dns"),
            mine(6, "Dozzle", "docker", "container:dozzle"),
        ]
    };
    let mut all = monitors();
    all[0].interval = Some(360);
    let plan = case.plan(all.clone());
    assert_eq!(
        brief(&plan),
        [
            (Action::Pause, "Server Storage", "the check storage is switched off"),
            (Action::Pause, "Devbox", "the devbox is switched off"),
        ],
        "a container that was just seen missing is left as it is"
    );
    assert!(plan.gone.iter().all(|g| matches!(g.why, Held::Off(_))), "{:?}", plan.gone);
    // ten minutes seen missing since the boot: paused; seven days gone from the server: deleted, as the
    // owner removed it; seven days stopped (the container is there): paused, never deleted by itself
    case.absences
        .insert("container:portainer".to_string(), Absence { total: 600, this_boot: 600, seen: true, settled: false });
    case.absences
        .insert("adguard:dns".to_string(), Absence { total: 7 * 86_400, this_boot: 600, seen: true, settled: false });
    case.absences.insert(
        "container:dozzle".to_string(),
        Absence { total: 30 * 86_400, this_boot: 600, seen: true, settled: false },
    );
    case.there.insert("container:dozzle".to_string());
    let plan = case.plan(all.clone());
    assert_eq!(
        brief(&plan),
        [
            (Action::Delete, "AdGuard DNS", "you removed AdGuard Home"),
            (Action::Pause, "Server Storage", "the check storage is switched off"),
            (Action::Pause, "Dozzle", "the container dozzle is stopped and not set to start again"),
            (Action::Pause, "Portainer", "the container portainer is gone"),
            (Action::Pause, "Devbox", "the devbox is switched off"),
        ]
    );
    let deleted = plan.steps.iter().find(|s| s.action == Action::Delete).unwrap();
    assert!(
        deleted.why.starts_with("you removed AdGuard Home: it has not been on this server for 7 days"),
        "{}",
        deleted.why
    );
    // paused already: nothing more to do until the seven days are over, and the stopped one waits for a yes
    for m in &mut all[1..] {
        m.active = false;
    }
    assert_eq!(brief(&case.plan(all.clone())), [(Action::Delete, "AdGuard DNS", "you removed AdGuard Home")]);
    // whatever was written down before: nothing is deleted before ten minutes of this boot
    case.absences
        .insert("adguard:dns".to_string(), Absence { total: 30 * 86_400, this_boot: 300, seen: true, settled: false });
    assert_eq!(brief(&case.plan(all.clone())), []);
    // with `containers = false` the container monitors are switched off, not gone
    case.config.monitors.kuma.containers = false;
    all[3].active = true;
    assert!(brief(&case.plan(all)).contains(&(
        Action::Pause,
        "Portainer",
        "container monitors are switched off (monitors.kuma.containers)"
    )));
}

#[test]
fn what_could_not_be_judged_is_left_exactly_as_it_is() {
    let mut case = Case::new(vec![row("check:resources", "Server Resources", Kind::Push, 360)]);
    case.unjudged = vec!["container:", "service:", "adguard:dns"];
    // even with every timer run out
    for owner in ["container:jellyfin", "service:dokploy", "adguard:dns"] {
        case.absences
            .insert(owner.to_string(), Absence { total: 30 * 86_400, this_boot: 86_400, seen: true, settled: false });
    }
    let mut resources = mine(1, "Server Resources", "push", "check:resources");
    resources.interval = Some(360);
    let plan = case.plan(vec![
        resources,
        mine(2, "Jellyfin", "docker", "container:jellyfin"),
        mine(3, "Docker: Dokploy", "docker", "service:dokploy"),
        mine(4, "AdGuard DNS", "dns", "adguard:dns"),
    ]);
    assert_eq!(brief(&plan), []);
}

#[test]
fn a_devbox_toml_that_cannot_be_read_is_no_reason_to_delete_the_devbox_monitor() {
    let s = server("monitors-devbox-unread");
    let config = Path::new("/etc/devbox/devbox.toml");
    let devbox_rows = |wanted: &Wanted| -> Vec<String> {
        wanted.rows.iter().filter(|d| d.owner.starts_with("devbox")).map(|d| d.owner.clone()).collect()
    };
    s.host.create_dir_all(Path::new("/etc/devbox"), 0o755).unwrap();

    // readable: the health monitor is wanted
    s.host.write(config, b"[hosts]\ncode = \"code.example.com\"\n", 0o644).unwrap();
    let wanted = s.wanted();
    assert_eq!(devbox_rows(&wanted), ["devbox", "devbox:updates"]);
    assert!(wanted.judged("devbox"));

    // not understood: left exactly as it is, and the other rows of devbox's are still judged
    s.host.write(config, b"[hosts\ncode = ", 0o644).unwrap();
    let wanted = s.wanted();
    assert_eq!(devbox_rows(&wanted), ["devbox:updates"]);
    assert!(!wanted.judged("devbox"));
    assert!(wanted.judged("devbox:updates") && wanted.judged("devbox:dns"));

    // not readable at all (here: a directory in its place): the same
    s.host.remove_file(config).unwrap();
    s.host.create_dir_all(config, 0o755).unwrap();
    assert!(!s.wanted().judged("devbox"));

    // gone, as after `moi devbox down`: nothing of devbox's is wanted, and its monitors are judged
    s.host.remove_dir(config).unwrap();
    let wanted = s.wanted();
    assert!(devbox_rows(&wanted).is_empty());
    assert!(wanted.judged("devbox"));
}

#[test]
fn the_plan_leaves_the_devbox_monitor_alone_while_its_file_cannot_be_read_and_pauses_it_once_it_is_gone() {
    let mut case = Case::new(vec![row("check:resources", "Server Resources", Kind::Push, 360)]);
    let mut resources = mine(1, "Server Resources", "push", "check:resources");
    resources.interval = Some(360);
    let monitors =
        vec![resources, mine(2, "Devbox", "http", "devbox"), mine(3, "Devbox DNS Record", "push", "devbox:dns")];
    case.unjudged = vec!["devbox", "devbox:dns"];
    assert_eq!(brief(&case.plan(monitors.clone())), []);
    case.unjudged = vec![];
    assert_eq!(
        brief(&case.plan(monitors)),
        [
            (Action::Pause, "Devbox", "the devbox is switched off"),
            (Action::Pause, "Devbox DNS Record", "the devbox's DNS record is switched off")
        ]
    );
}

#[test]
fn a_record_of_devboxs_dns_that_does_not_read_is_no_reason_to_delete_its_monitor() {
    let s = server("monitors-devbox-dns-unread");
    s.host.create_dir_all(Path::new("/etc/devbox"), 0o755).unwrap();
    s.host.write(Path::new("/etc/devbox/devbox.toml"), b"[hosts]\ncode = \"code.example.com\"\n", 0o644).unwrap();
    let db = s.db();
    assert!(s.wanted().judged("devbox:dns"), "nothing written down: nothing to keep");
    db.set_setting("devbox.dns", "{not json");
    let wanted = s.wanted();
    assert!(!wanted.rows.iter().any(|d| d.owner == "devbox:dns"));
    assert!(!wanted.judged("devbox:dns"));
}

#[test]
fn a_missing_watchdog_or_notification_is_a_warning() {
    let mut case = Case::new(Vec::new());
    case.config.monitors.healthchecks.expect_watchdog = true;
    case.config.monitors.kuma.notifications = vec!["Email".to_string(), "Pager".to_string()];
    let mut watchdog = kuma(1, "watchdog", "http");
    watchdog.url = Some("https://hc-ping.com/FAKEkey".to_string());
    watchdog.active = false;
    let plan = case.plan(vec![watchdog.clone()]);
    assert_eq!(plan.warnings.len(), 2, "{:?}", plan.warnings);
    assert!(plan.warnings[0].starts_with("no active healthchecks.io watchdog monitor"));
    assert!(plan.warnings[1].starts_with("notification \"Pager\" does not exist in Uptime Kuma"));
    assert!(plan.steps.is_empty(), "the watchdog is listed and never changed");
    watchdog.active = true;
    assert_eq!(case.plan(vec![watchdog]).warnings.len(), 1);
}

// ------------------------------------------------------------------ what is gone

/// Give Kuma's database of the fixture a monitor of moi's for each of these containers.
fn kuma_with(s: &Server, containers: &[&str]) {
    let real = common::fixture_dir("atlas").join("root").join(KUMA_DB.trim_start_matches('/'));
    let copy = s.overlay.join(KUMA_DB.trim_start_matches('/'));
    std::fs::create_dir_all(copy.parent().unwrap()).unwrap();
    std::fs::copy(real, &copy).unwrap();
    let conn = rusqlite::Connection::open(&copy).unwrap();
    conn.execute("INSERT INTO tag (id, name, color) VALUES (50, 'moi', '#4B5563')", []).unwrap();
    for (i, container) in containers.iter().enumerate() {
        let id = 200 + i64::try_from(i).unwrap();
        conn.execute(
            "INSERT INTO monitor (id, name, type, active, interval, maxretries, docker_container, description) VALUES (?1, ?2, 'docker', 1, 60, 1, ?3, ?4)",
            (id, monitors::capital_case(container), container, format!("Managed by moi (container:{container})")),
        )
        .unwrap();
        conn.execute("INSERT INTO monitor_tag (monitor_id, tag_id, value) VALUES (?1, 50, '')", [id]).unwrap();
    }
}

/// One look of the daemon's kind at the machine, and what it would do to moi's container monitors.
fn look(s: &Server) -> Vec<(Action, String)> {
    let (config, docker, db) = (s.config(), Docker::new(s.host.clone()), s.db());
    // read where it is: with Docker down the database cannot be found through its container
    let inventory = inventory::read(s.host.as_ref(), KUMA_DB).unwrap();
    let look = monitors::look(s.host.as_ref(), &config, &docker, &db, &inventory, true).unwrap();
    monitors::plan_for(&config, &db, &look, &inventory)
        .unwrap()
        .steps
        .into_iter()
        .filter(|step| matches!(step.action, Action::Pause | Action::Delete))
        .map(|step| (step.action, step.monitor))
        .collect()
}

const MINUTES: u64 = 60;
const DAYS: u64 = 86_400;

fn boot(s: &Server, id: &str) {
    s.host.write(Path::new("/proc/sys/kernel/random/boot_id"), id.as_bytes(), 0o444).unwrap();
}

#[test]
fn docker_not_answering_is_not_every_container_gone() {
    let s = server("monitors-gone-docker-down");
    kuma_with(&s, &["jellyfin", "sonarr", "portainer"]);
    assert_eq!(look(&s), []);
    // Docker answers with an error, for a week
    s.fixture.set_docker("/containers/json", "{\"message\": \"cannot connect to the Docker daemon\"");
    assert!(Docker::new(s.host.clone()).containers_inspect().is_err());
    assert_eq!(s.wanted().unjudged, ["container:", "service:", "adguard:dns"]);
    for _ in 0..(8 * DAYS / (5 * MINUTES)) {
        s.fixture.advance(std::time::Duration::from_secs(5 * MINUTES));
        assert_eq!(look(&s), [], "an error is not \"no containers\"");
    }
    let written: i64 = s.db().conn().query_row("SELECT COUNT(*) FROM monitor_absences", [], |r| r.get(0)).unwrap();
    assert_eq!(written, 0, "and nothing was counted meanwhile");
}

#[test]
fn an_empty_docker_after_a_boot_pauses_after_ten_minutes_and_deletes_nothing() {
    let s = server("monitors-gone-empty");
    kuma_with(&s, &["jellyfin", "sonarr", "portainer"]);
    // the data of Docker is not mounted yet: it answers, with no containers at all
    s.fixture.set_docker("/containers/json", "[]");
    let step = std::time::Duration::from_secs(5 * MINUTES);
    assert_eq!(look(&s), [], "seen missing for the first time");
    s.fixture.advance(step);
    assert_eq!(look(&s), [], "five minutes");
    s.fixture.advance(step);
    let paused = look(&s);
    assert_eq!(paused.len(), 3, "ten minutes: paused, which loses nothing: {paused:?}");
    assert!(paused.iter().all(|(action, _)| *action == Action::Pause));
    // the mount comes: everything is back, and what was written down is forgotten
    let list = std::fs::read_to_string(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap();
    s.fixture.set_docker("/containers/json", &list);
    assert_eq!(look(&s), []);
    let written: i64 = s.db().conn().query_row("SELECT COUNT(*) FROM monitor_absences", [], |r| r.get(0)).unwrap();
    assert_eq!(written, 0);
}

#[test]
fn a_container_that_is_gone_is_paused_after_ten_minutes_and_deleted_after_seven_days_of_looking() {
    let s = server("monitors-gone");
    kuma_with(&s, &["jellyfin", "nextcloud"]);
    let step = std::time::Duration::from_secs(5 * MINUTES);
    assert_eq!(look(&s), []);
    s.fixture.advance(step);
    assert_eq!(look(&s), []);
    s.fixture.advance(step);
    assert_eq!(look(&s), [(Action::Pause, "Nextcloud".to_string())], "jellyfin runs; nextcloud does not exist");
    // a stopped container exists: its monitor says so, and moi does nothing
    let (id, mut jellyfin) = inspect_of("jellyfin");
    jellyfin["State"]["Running"] = false.into();
    jellyfin["State"]["Status"] = "exited".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &jellyfin.to_string());
    for _ in 0..(7 * DAYS / (5 * MINUTES) - 3) {
        s.fixture.advance(step);
        assert_eq!(look(&s), [(Action::Pause, "Nextcloud".to_string())]);
    }
    s.fixture.advance(step);
    assert_eq!(look(&s), [(Action::Delete, "Nextcloud".to_string())], "seven days");
}

/// P of QA pass 3: a container the owner removed, or stopped for good (restart policy `no`), had its
/// monitor go down and alert for ten minutes before moi paused it. On a machine up for longer than ten
/// minutes, Docker's list is whole, so the first look that finds it missing pauses its monitor, and
/// `moi monitors sync` then asks whether to delete it now.
#[test]
fn a_container_removed_or_stopped_for_good_is_paused_at_the_first_look() {
    let s = server("monitors-gone-at-once");
    s.host.write(std::path::Path::new("/proc/uptime"), b"86400.12 170000.50\n", 0o444).unwrap();
    kuma_with(&s, &["jellyfin", "nextcloud"]);
    assert_eq!(look(&s), [(Action::Pause, "Nextcloud".to_string())], "nextcloud does not exist");
    // the owner stops jellyfin and sets it not to restart
    let (id, mut jellyfin) = inspect_of("jellyfin");
    jellyfin["State"]["Running"] = false.into();
    jellyfin["State"]["Status"] = "exited".into();
    jellyfin["HostConfig"]["RestartPolicy"]["Name"] = "no".into();
    s.fixture.set_docker(&format!("/containers/{id}/json"), &jellyfin.to_string());
    let mut paused = look(&s);
    paused.sort_by(|a, b| a.1.cmp(&b.1));
    assert_eq!(paused, [(Action::Pause, "Jellyfin".to_string()), (Action::Pause, "Nextcloud".to_string())]);
}

#[test]
fn a_server_that_was_off_for_two_weeks_deletes_nothing_when_it_comes_back() {
    let s = server("monitors-gone-off");
    kuma_with(&s, &["nextcloud"]);
    let step = std::time::Duration::from_secs(5 * MINUTES);
    // seen missing for six days
    for _ in 0..(6 * DAYS / (5 * MINUTES)) {
        look(&s);
        s.fixture.advance(step);
    }
    assert_eq!(look(&s), [(Action::Pause, "Nextcloud".to_string())]);
    // off for two weeks, then a new boot
    s.fixture.advance(std::time::Duration::from_secs(14 * DAYS));
    boot(&s, "0b0b0b0b-1111-2222-3333-444444444444");
    assert_eq!(look(&s), [], "the ten minutes start again with the boot");
    s.fixture.advance(step);
    assert_eq!(look(&s), []);
    s.fixture.advance(step);
    assert_eq!(look(&s), [(Action::Pause, "Nextcloud".to_string())], "twenty days on the clock, six of them seen");
    // the seventh day has to be seen as well
    for _ in 0..(DAYS / (5 * MINUTES) - 3) {
        s.fixture.advance(step);
        assert_eq!(look(&s), [(Action::Pause, "Nextcloud".to_string())]);
    }
    s.fixture.advance(step);
    assert_eq!(look(&s), [(Action::Delete, "Nextcloud".to_string())]);
}

#[test]
fn a_clock_that_jumps_adds_one_look_at_most() {
    let s = server("monitors-gone-clock");
    kuma_with(&s, &["nextcloud"]);
    assert_eq!(look(&s), []);
    // forward by a month: one look's worth is counted, which is not yet ten minutes
    s.fixture.advance(std::time::Duration::from_secs(30 * DAYS));
    assert_eq!(look(&s), []);
    let total = |s: &Server| -> i64 {
        s.db()
            .conn()
            .query_row("SELECT total FROM monitor_absences WHERE owner = 'container:nextcloud'", [], |r| r.get(0))
            .unwrap()
    };
    assert_eq!(total(&s), 360);
    // back by a year: nothing is counted, and nothing is lost
    let now = s.host.now();
    s.fixture.set_now(now - std::time::Duration::from_secs(365 * DAYS));
    assert_eq!(look(&s), []);
    assert_eq!(total(&s), 360);
    s.fixture.advance(std::time::Duration::from_secs(5 * MINUTES));
    assert_eq!(look(&s), [(Action::Pause, "Nextcloud".to_string())]);
    assert_eq!(total(&s), 660);
    // a dry run reads what is written down and writes nothing
    s.fixture.advance(std::time::Duration::from_secs(5 * MINUTES));
    assert_eq!(s.moi(&["monitors", "sync", "--dry-run"]).0, 0);
    assert_eq!(total(&s), 660);
}

// ------------------------------------------------------------------ the commands

#[test]
fn dry_run_prints_the_plan_for_atlas_without_credentials_or_network() {
    let s = server("monitors-dry-run");
    // moi has no Kuma login at all: the plan must not need one
    s.edit_config(|t| {
        t.replace("username = \"secret:kuma_username\"\n", "").replace("password = \"secret:kuma_password\"\n", "")
    });
    assert!(s.config().monitors.kuma.username.is_none() && s.config().monitors.kuma.password.is_none());
    let (code, out) = s.moi(&["monitors", "sync", "--dry-run"]);
    assert_eq!(code, 0, "{out}");
    common::assert_golden(
        &common::fixture_dir("atlas").parent().unwrap().parent().unwrap().join("expected/atlas/monitors-plan.txt"),
        &out,
    );
    assert!(!out.contains("FAKEresourcesTok01"), "no push token is printed");
    assert!(!out.contains("FAKEpingkey"), "the healthchecks.io key is never printed");
    assert!(s.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")), "nothing was changed in Docker");
    // nothing was remembered: a dry run is a dry run
    assert_eq!(monitors::bindings(&s.db()).unwrap(), []);

    let (_, json) = s.moi(&["monitors", "sync", "--dry-run", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!((v["ok"].as_bool(), v["dry_run"].as_bool(), v["changes"].as_u64()), (Some(true), Some(true), Some(39)));
    assert_eq!(
        v["plan"][0],
        serde_json::json!({ "action": "create", "monitor": "Server Backup Drill", "kind": "push", "detail": "expects word from moi every 8 days", "owner": "backup:drill", "kuma_id": null, "why": "the weekly backup drill (a test restore) reports here" })
    );
    // the monitors somebody made are in no step: each is a question, or not mentioned at all
    let theirs: Vec<i64> = (1..=21).collect();
    assert!(
        v["plan"]
            .as_array()
            .unwrap()
            .iter()
            .all(|step| step["kuma_id"].as_i64().is_none_or(|id| !theirs.contains(&id)))
    );
    assert_eq!(
        v["questions"][0],
        serde_json::json!({ "monitor": "Server Resources", "kuma_id": 1, "kind": "push", "owner": "check:resources", "why": "has the name moi's would have" })
    );
    assert_eq!(v["questions"].as_array().unwrap().len(), 5);
    assert!(!json.contains("FAKEresourcesTok01"));
}

#[test]
fn list_shows_every_monitor_with_its_state_and_whose_it_is() {
    let s = server("monitors-list");
    kuma_with(&s, &["jellyfin"]);
    let conn = rusqlite::Connection::open(s.overlay.join(KUMA_DB.trim_start_matches('/'))).unwrap();
    conn.execute_batch(
        "INSERT INTO tag (id, name, color) VALUES (51, 'manual', '#9CA3AF');
         INSERT INTO monitor_tag (monitor_id, tag_id, value) VALUES (8, 51, '');
         INSERT INTO tag (id, name, color) VALUES (52, 'dokploy-bridge', '#2563EB');
         INSERT INTO monitor_tag (monitor_id, tag_id, value) SELECT id, 52, '' FROM monitor WHERE name = 'Notes';",
    )
    .unwrap();
    drop(conn);
    let (code, out) = s.moi(&["monitors", "list"]);
    assert_eq!(code, 0, "{out}");
    let lines: Vec<&str> = out.lines().take_while(|l| !l.is_empty()).collect();
    assert_eq!(lines.len(), 23);
    assert_eq!(lines[0], "MONITOR                   TYPE     STATUS   WHOSE");
    assert_eq!(
        lines[1],
        "Server Resources          push     up       somebody else's, where moi wants one: `moi monitors sync` asks"
    );
    assert!(
        lines.contains(&"Notes                     http     up       dokploy-bridge's (its tag `dokploy-bridge`)"),
        "{out}"
    );
    // the containers that get no monitor are said with why; on atlas they are all Dokploy's apps, of
    // which nothing is said (L and S of QA pass 3)
    assert!(!out.contains("compass-ui"), "{out}");
    assert!(lines.contains(&"Media                     http     up       yours (tag `manual`)"), "{out}");
    assert!(lines.contains(&"devbox                    ping     paused   somebody else's"), "{out}");
    assert!(lines.contains(&"healthchecks.io watchdog  http     up       somebody else's (watchdog)"), "{out}");
    assert!(lines.contains(&"Jellyfin                  docker   no data  moi's, for the container jellyfin"), "{out}");
    let (_, json) = s.moi(&["monitors", "list", "--json"]);
    let v: serde_json::Value = serde_json::from_str(&json).unwrap();
    assert_eq!(v["db"], KUMA_DB);
    assert_eq!(
        v["monitors"][0],
        serde_json::json!({ "id": 1, "name": "Server Resources", "type": "push", "status": "up", "whose": "other", "owner": null, "asks": true, "watchdog": false, "tag": null, "default_name": null })
    );
    assert_eq!(v["monitors"][21]["whose"], "moi");
    assert_eq!(v["monitors"][21]["owner"], "container:jellyfin");
    assert_eq!(v["containers_left_out"], serde_json::json!([]));
}

#[test]
fn errors_say_what_to_do() {
    // no [monitors.kuma]
    let overlay = common::scratch("monitors-unconfigured");
    let host: Arc<dyn Host> =
        Arc::new(FixtureHost::open(&common::fixture_dir("minimal")).unwrap().with_overlay(&overlay).unwrap());
    let run = |host: &Arc<dyn Host>, args: &[&str]| {
        cli::execute(&cli::parse(args).unwrap(), host.clone(), &mut Vec::new()).unwrap_err()
    };
    let err = run(&host, &["monitors", "sync", "--dry-run"]);
    assert_eq!(
        (err.exit_code(), err.to_string().as_str()),
        (
            2,
            "monitors are not configured: `moi init monitors` on this server sets up Uptime Kuma (it uses the one that runs, or installs one)"
        )
    );
    // configured, but no Kuma container on this machine
    let fixture = FixtureHost::open(&common::fixture_dir("minimal"))
        .unwrap()
        .with_overlay(&common::scratch("monitors-no-kuma"))
        .unwrap();
    common::write_config(&fixture, "[monitors.kuma]\nurl = \"http://kuma.example\"\n", None);
    let host: Arc<dyn Host> = Arc::new(fixture);
    let err = run(&host, &["monitors", "list"]);
    assert!(
        err.to_string().starts_with("cannot find Uptime Kuma's database: no container of an uptime-kuma image"),
        "{err}"
    );
}
