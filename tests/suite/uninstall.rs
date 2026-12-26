//! `moi uninstall` beyond moi itself: one question for each thing moi made, Enter keeps, and nothing
//! moi did not make is touched (ARCHITECTURE.md § The whole (Uninstall)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::cloudflare;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::config::{self, Paths};
use cestmoi::host::{FixtureHost, Host};
use cestmoi::monitors::{self, alerts, inventory, page};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;
use common::fake_kuma::FakeKuma;

const USER: &str = "FAKE-kuma_username-value";
const PASSWORD: &str = "FAKE-kuma_password-value";
const KUMA_DB: &str = "/opt/services/monitoring/uptime-kuma/data/kuma.db";
const STATE_QUESTION: &str = "\nmoi's history and archive in /var/lib/moi\n";

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    kuma: FakeKuma,
}

fn server(test: &str) -> Server {
    let overlay = common::scratch(test);
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let kuma = FakeKuma::new("2.0.2", USER, PASSWORD);
    kuma.seed(&inventory::read(fixture.as_ref(), KUMA_DB).unwrap());
    kuma.serve(&fixture);
    fixture.add_command("systemctl daemon-reload", 0, "");
    fixture.add_command("systemctl disable --now moi.service", 0, "");
    Server { host: fixture.clone(), fixture, kuma }
}

impl Server {
    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), e.to_string()),
        }
    }

    fn db(&self) -> Db {
        StateDir::new("/var/lib/moi").open_db(self.host.as_ref()).unwrap()
    }

    /// moi's monitors, an email notification and the status page, as `moi init` leaves them.
    fn kuma_as_init_leaves_it(&self) {
        assert_eq!(self.moi(&["monitors", "sync"]).0, 0);
        let loaded = config::load(self.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
        let mut kuma = monitors::connect(&self.host, &loaded.config).unwrap();
        let db = self.db();
        let mail = alerts::Mail {
            host: "mail.example.com".into(),
            port: 465,
            user: "moi".into(),
            password: "FAKEmailpassword".into(),
            from: "alerts@example.com".into(),
            to: "alex@example.com".into(),
        };
        alerts::save(&mut kuma, &db, alerts::email("", &mail)).unwrap();
        let made = page::Page {
            title: "Atlas status".into(),
            description: String::new(),
            footer: String::new(),
            domain: None,
        };
        assert!(page::make(&mut kuma, &made, &[]).unwrap());
        db.set_setting(page::MADE, page::SLUG);
    }

    fn ours_in_kuma(&self) -> usize {
        let state = self.kuma.state();
        state
            .monitors
            .values()
            .filter(|m| m["description"].as_str().is_some_and(|d| d.starts_with("Managed by moi")))
            .count()
    }
}

#[test]
fn what_moi_made_in_kuma_goes_after_a_yes_and_nothing_else_does() {
    let s = server("uninstall-kuma");
    s.kuma_as_init_leaves_it();
    let ours = s.ours_in_kuma();
    let all = s.kuma.state().monitors.len();
    assert!(ours > 0 && all > ours, "moi's monitors stand beside the user's: {ours} of {all}");
    let notifications = s.kuma.state().notifications.len();
    let before = s.fixture.asked().len();

    // yes to the monitors and to the notification, no to the page, Enter to the history
    for answer in ["y", "y", "n", ""] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked()[before..].to_vec();
    assert!(asked[0].starts_with(&format!("\nmoi's {ours} monitors in Uptime Kuma\n")), "{asked:#?}");
    assert!(asked[0].contains("  If no:"), "every question says what no does: {asked:#?}");
    assert!(asked[1].starts_with("\nThe notification \"Email (moi)\" in Uptime Kuma\n"), "{asked:#?}");
    assert!(asked[1].contains("Uptime Kuma alerts you by email"), "{asked:#?}");
    assert!(asked[2].contains("/status/moi"), "{asked:#?}");
    assert!(asked[3].starts_with(STATE_QUESTION), "{asked:#?}");
    assert_eq!(s.ours_in_kuma(), 0, "{out}");
    assert_eq!(s.kuma.state().monitors.len(), all - ours, "the user's monitors stay: {out}");
    assert_eq!(s.kuma.state().notifications.len(), notifications - 1, "only moi's notification goes");
    assert!(s.kuma.state().pages.contains_key("moi"), "a no keeps the page");
    // each deletion is a change of its own, in the summary at the end (and kept for `moi log`)
    let deleted = out.lines().filter(|l| l.starts_with("    - the monitor ")).count();
    assert_eq!(deleted, ours, "{out}");
    assert!(out.contains("    - the notification \"Email (moi)\": alerts by email → gone;"), "{out}");
    assert!(out.contains("kept: the status page /status/moi\n"), "{out}");
    assert!(out.contains("Nothing moi did not make was touched.\n"), "{out}");
}

#[test]
fn without_a_terminal_what_moi_made_is_kept_and_said() {
    let s = server("uninstall-nobody");
    s.kuma_as_init_leaves_it();
    let before = s.kuma.state().monitors.len();
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("kept: everything moi made outside itself (names, Cloudflare, monitors, the apps it installed): nobody was at a terminal"), "{out}");
    assert_eq!(s.kuma.state().monitors.len(), before);
    assert!(s.kuma.state().pages.contains_key("moi"));
}

#[test]
fn an_app_moi_installed_goes_and_its_data_only_for_its_typed_name() {
    let s = server("uninstall-app");
    let dir = "/opt/services/uptime-kuma";
    s.host.create_dir_all(Path::new(&format!("{dir}/data")), 0o755).unwrap();
    s.host
        .write(Path::new(&format!("{dir}/compose.yaml")), monitors::install::compose("moi", 3001).as_bytes(), 0o644)
        .unwrap();
    s.host.write(Path::new(&format!("{dir}/data/kuma.db")), b"history", 0o644).unwrap();
    // a project of the user's beside it, with a compose file moi did not write
    s.host.create_dir_all(Path::new("/opt/services/notes"), 0o755).unwrap();
    s.host.write(Path::new("/opt/services/notes/compose.yaml"), b"services: {}\n", 0o644).unwrap();
    s.fixture.add_command(&format!("docker compose --project-directory {dir} down --remove-orphans"), 0, "");
    assert_eq!(s.moi(&["snapshot", "--quiet"]).0, 0);

    // yes to the app, Enter to its data: the containers go, the data stays
    for answer in ["y", "", ""] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked()[1].contains("Type \"uptime-kuma\" to delete it"), "{:#?}", s.fixture.asked());
    assert!(out.contains("    - Uptime Kuma's containers: running → removed; its data is still in"), "{out}");
    assert!(out.contains(&format!("kept: {dir} (the data of Uptime Kuma)\n")), "{out}");
    assert!(s.host.exists(Path::new(&format!("{dir}/data/kuma.db"))));

    // its name typed: gone; the user's project was never asked about
    for answer in ["y", "uptime-kuma", ""] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("    - {dir}: Uptime Kuma's data → gone;")), "{out}");
    assert!(!s.host.exists(Path::new(dir)));
    assert!(s.host.exists(Path::new("/opt/services/notes/compose.yaml")));
    assert!(s.fixture.asked().iter().all(|q| !q.contains("notes")));
}

/// moi's tunnel made for the public names (`moi init` with a domain), with no name leading through it
/// any more and a wildcard record that was never made: one question, then the tunnel goes at
/// Cloudflare, and its connector on this server with its unit, its secret and its program.
#[test]
fn mois_tunnel_with_no_name_left_goes_with_its_connector_after_a_yes() {
    use cestmoi::cloudflare::pieces::{Pieces, Wildcard};
    use cestmoi::cloudflare::tunnel;
    let s = server("uninstall-tunnel");
    let api = cloudflare::FakeCloudflare::new();
    api.serve(&s.fixture);
    let id = api.add_tunnel("moi-atlas", "cloudflare", serde_json::json!([{ "service": "http_status:404" }]));
    let secrets = s.host.read_to_string(Path::new("/etc/moi/secrets.toml")).unwrap_or_default();
    s.host
        .write(
            Path::new("/etc/moi/secrets.toml"),
            format!("{secrets}cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN).as_bytes(),
            0o600,
        )
        .unwrap();
    StateDir::new("/var/lib/moi").ensure(s.host.as_ref()).unwrap();
    Pieces {
        account: cloudflare::ACCOUNT.to_string(),
        tunnel: Some(id),
        wildcards: vec![Wildcard {
            domain: "example.com".into(),
            zone: cloudflare::ZONE.into(),
            record: None,
            theirs: false,
            kept: None,
            said: None,
        }],
        ..Pieces::default()
    }
    .save(&s.db());
    s.host.write(Path::new(tunnel::UNIT), b"[Unit]\n", 0o644).unwrap();
    s.host.write(Path::new(tunnel::TOKEN_FILE), b"FAKEtunnelsecret\n", 0o600).unwrap();
    s.host.create_dir_all(&tunnel::PROGRAM.dir(), 0o755).unwrap();
    s.host.write(&tunnel::PROGRAM.path(), b"FAKE program", 0o755).unwrap();
    s.fixture.add_command("systemctl disable --now moi-tunnel.service", 0, "");

    let before = s.fixture.asked().len();
    for _ in 0..8 {
        s.fixture.answer("y");
    }
    let (code, out) = s.moi(&["uninstall"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked()[before..].to_vec();
    let question = "\nmoi's Cloudflare Tunnel moi-atlas\n";
    assert_eq!(asked.iter().filter(|q| q.starts_with(question)).count(), 1, "{asked:#?}");
    assert!(asked.iter().any(|q| q.contains("moi-tunnel.service runs on this server")), "{asked:#?}");
    assert!(api.tunnel("moi-atlas").is_none(), "the tunnel stays at Cloudflare: {out}");
    for gone in [tunnel::UNIT, tunnel::TOKEN_FILE] {
        assert!(!s.host.exists(Path::new(gone)), "{gone} stays: {out}");
    }
    assert!(!s.host.exists(&tunnel::PROGRAM.dir()), "{out}");
    // each removal is a change in the summary: the connector here, the tunnel at Cloudflare
    assert!(out.contains("    - service moi-tunnel.service"), "{out}");
    assert!(out.contains("    - tunnel moi-atlas: "), "{out}");
    assert!(Pieces::load(&s.db()) == Pieces::default(), "{out}");
}
