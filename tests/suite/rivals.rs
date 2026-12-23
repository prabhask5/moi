//! Other programs that keep DNS records at Cloudflare (ARCHITECTURE.md § Cloudflare, "Another tool
//! that keeps the same records"): found by their image and settings, or as ddclient, inadyn and a cron
//! line on the host; asked about before moi takes a name they keep; counted when they change a record
//! of moi's. The atlas fixture runs `ddns` (favonia/cloudflare-ddns) for `home.example.com`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::cloudflare::rivals::{self, Keeper, Kind};
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;

const ARCHIVE: &str = "/var/lib/moi/archive";

fn server(test: &str) -> (Arc<FixtureHost>, Arc<dyn Host>, Docker) {
    let fixture = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch(test)).unwrap(),
    );
    let host: Arc<dyn Host> = fixture.clone();
    let docker = Docker::new(host.clone());
    (fixture, host, docker)
}

fn db(host: &Arc<dyn Host>) -> Db {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    state.open_db(host.as_ref()).unwrap()
}

fn write(host: &Arc<dyn Host>, path: &str, text: &str) {
    host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
    host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
}

#[test]
fn a_ddns_program_is_known_by_its_image_and_its_settings_say_its_names() {
    let names = |image: &str, env: &[&str]| rivals::names_in(image, env);
    assert_eq!(
        names("favonia/cloudflare-ddns:1.15.1", &["DOMAINS=home.example.com, vpn.example.com", "TZ=UTC"]),
        Some(vec!["home.example.com".to_string(), "vpn.example.com".to_string()])
    );
    assert_eq!(
        names("favonia/cloudflare-ddns", &["WILDCARD_DOMAINS=example.com"]),
        Some(vec!["*.example.com".to_string()])
    );
    assert_eq!(
        names("oznu/cloudflare-ddns:latest", &["ZONE=example.com", "SUBDOMAIN=home"]),
        Some(vec!["home.example.com".to_string()])
    );
    let config = r#"CONFIG={"settings":[{"provider":"cloudflare","domain":"example.com","host":"@,home"}]}"#;
    assert_eq!(
        names("qmcgaw/ddns-updater", &[config]),
        Some(vec!["example.com".to_string(), "home.example.com".to_string()])
    );
    // an image of somebody's own with ddns in its name keeps records; which, its settings may not say
    assert_eq!(names("registry.example.com/alex/my-ddns:3", &[]), Some(vec![]));
    assert_eq!(names("jellyfin/jellyfin:10.10.7", &["DOMAINS=media.example.com"]), None);
}

#[test]
fn keepers_are_found_in_containers_and_on_the_host() {
    let (_fixture, host, docker) = server("rivals-found");
    write(&host, "/etc/ddclient.conf", "# the house\nprotocol=cloudflare, zone=example.com\nvpn.example.com\n");
    write(&host, "/etc/inadyn.conf", "provider cloudflare.com {\n  hostname = { \"lab.example.com\" }\n}\n");
    write(&host, "/etc/cron.d/tunnel-names", "*/5 * * * * root cloudflared tunnel route dns homelab git.example.com\n");
    let found = rivals::keepers(host.as_ref(), &docker);
    let container = Keeper { kind: Kind::Container("ddns".to_string()), names: vec!["home.example.com".to_string()] };
    assert!(found.contains(&container), "{found:#?}");
    let named = |what: &str| found.iter().find(|k| k.what() == what).unwrap_or_else(|| panic!("{what}: {found:#?}"));
    assert_eq!(named("ddclient on this server (/etc/ddclient.conf)").names, ["vpn.example.com"]);
    assert_eq!(named("inadyn on this server (/etc/inadyn.conf)").names, ["lab.example.com"]);
    let cron = named("a cron job in /etc/cron.d/tunnel-names that runs `cloudflared tunnel route dns`");
    assert_eq!(cron.names, ["git.example.com"]);
    // what each keeps, and nothing else
    assert!(container.keeps("HOME.example.com") && !container.keeps("notes.example.com"));
}

#[test]
fn a_name_nothing_else_keeps_is_moi_s_to_take_without_a_question() {
    let (fixture, host, docker) = server("rivals-free");
    rivals::settle(&host, &docker, Path::new(ARCHIVE), "notes.example.com", true).unwrap();
    assert_eq!(fixture.asked(), Vec::<String>::new());
}

#[test]
fn a_yes_copies_the_keepers_settings_to_the_archive_and_removes_it() {
    let (fixture, host, docker) = server("rivals-yes");
    fixture.answer("y");
    rivals::settle(&host, &docker, Path::new(ARCHIVE), "home.example.com", true).unwrap();
    let asked = fixture.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].contains("home.example.com, kept also by the container ddns"), "{}", asked[0]);
    assert!(asked[0].contains("Stop and remove the container ddns, or leave home.example.com to it?"), "{}", asked[0]);
    // the settings first, then the container
    let requests = fixture.docker_requests();
    let stop = requests.iter().position(|r| r.starts_with("POST /containers/ddns/stop")).expect("stopped");
    let gone = requests.iter().position(|r| r.starts_with("DELETE /containers/ddns")).expect("removed");
    assert!(stop < gone, "{requests:#?}");
    let changes = host.changes().take();
    let change = changes.iter().find(|c| c.what == "the container ddns").expect("recorded");
    let copy = change.copy.clone().expect("the copy is named");
    assert!(copy.starts_with("/var/lib/moi/archive/dns/") && copy.ends_with("/ddns.json"), "{copy}");
    let kept = host.read_to_string(Path::new(&copy)).unwrap();
    assert!(kept.contains("DOMAINS=home.example.com") && kept.contains("favonia/cloudflare-ddns"), "{kept}");
}

#[test]
fn a_no_leaves_the_name_to_the_keeper_and_nobody_there_takes_nothing() {
    let (fixture, host, docker) = server("rivals-no");
    fixture.answer("n");
    let left = rivals::settle(&host, &docker, Path::new(ARCHIVE), "home.example.com", true).unwrap_err();
    assert_eq!(left, "home.example.com is left to the container ddns, as you said: moi does not take it");
    // without a terminal nothing is asked, and nothing is taken
    let open = rivals::settle(&host, &docker, Path::new(ARCHIVE), "home.example.com", false).unwrap_err();
    assert!(
        open.starts_with("the container ddns keeps home.example.com too, and the two would undo each other"),
        "{open}"
    );
    assert!(fixture.docker_requests().iter().all(|r| r.starts_with("GET ")), "{:?}", fixture.docker_requests());
    assert!(host.changes().take().is_empty());
}

#[test]
fn a_record_changed_twice_within_an_hour_is_a_fight_and_says_who() {
    let (fixture, host, docker) = server("rivals-fight");
    let db = db(&host);
    let now = cestmoi::routes::unix(host.as_ref());
    let who = rivals::overwritten(host.as_ref(), &docker, &db, "home.example.com", "A 198.51.100.7");
    assert_eq!(who.as_deref(), Some("the container ddns"));
    assert_eq!(rivals::fights(&db, now), Vec::<String>::new(), "once is no fight");
    fixture.advance(std::time::Duration::from_secs(1200));
    rivals::overwritten(host.as_ref(), &docker, &db, "home.example.com", "A 198.51.100.7");
    let later = cestmoi::routes::unix(host.as_ref());
    assert_eq!(rivals::fights(&db, later), ["something else changes home.example.com: probably the container ddns"]);
    // an hour on, the first is past: no fight any more
    assert_eq!(rivals::fights(&db, later + 3600), Vec::<String>::new());
}
