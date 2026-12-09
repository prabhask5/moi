//! Routes: a name on the LAN for every container with a page, public names by `moi route`, and the
//! order in which a public name is made and taken away (ARCHITECTURE.md § Routes). Cloudflare's API is
//! `tests/fakes/cloudflare.rs`; Traefik is played from moi's own file, as in `tests/proxy.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fakes/cloudflare.rs"]
mod cloudflare;
mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cestmoi::cli;
use cestmoi::cloudflare::tunnel;
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host, HttpHandler};
use cestmoi::routes::{self, Book, lan};
use cloudflare::FakeCloudflare;
use serde_json::{Value, json};

const DYNAMIC: &str = "/etc/dokploy/traefik/dynamic";
const FILE: &str = "moi.yml";
const DOMAIN: &str = "example.org";
const EMAIL: &str = "owner@example.org";
const METRICS: &str = "127.0.0.1:20241";

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    api: FakeCloudflare,
    overlay: PathBuf,
    /// While set, the played Traefik keeps what it loaded last.
    frozen: Arc<AtomicBool>,
}

fn answer(status: u16, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status} X\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        .into_bytes()
}

fn asked_for(raw: &[u8]) -> (String, String) {
    let text = String::from_utf8_lossy(raw);
    let path = text.lines().next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
    let name = text.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap_or_default().trim().to_string();
    (name, path)
}

/// What Traefik serves for a name, read from the files it has loaded: 418 on the probe path of a
/// route of moi's, 200 on its other paths, 404 for a name it has no router for.
fn served(loaded: &str, name: &str, path: &str) -> u16 {
    if loaded.contains(&format!("Host(`{name}`) && Path(`{path}`)")) {
        418
    } else if loaded.contains(&format!("Host(`{name}`)")) {
        200
    } else {
        404
    }
}

fn played_traefik(overlay: PathBuf, frozen: Arc<AtomicBool>) -> HttpHandler {
    let loaded = Mutex::new(String::new());
    Arc::new(move |_, raw| {
        let (name, path) = asked_for(raw);
        let mut loaded = loaded.lock().unwrap();
        if !frozen.load(Ordering::SeqCst) {
            *loaded = std::fs::read_to_string(overlay.join(&DYNAMIC[1..]).join(FILE)).unwrap_or_default();
        }
        answer(served(&loaded, &name, &path), "")
    })
}

impl Server {
    fn open(test: &str) -> Self {
        let overlay = common::scratch(test);
        let fixture = Arc::new(
            FixtureHost::open(&common::fixture_dir("cestmoi")).unwrap().with_overlay(&overlay).unwrap(),
        );
        let frozen = Arc::new(AtomicBool::new(false));
        for door in ["127.0.0.1:80", "127.0.0.1:443"] {
            fixture.set_http_at(door, played_traefik(overlay.clone(), frozen.clone()));
        }
        let api = FakeCloudflare::new();
        api.serve(&fixture);
        Self { host: fixture.clone(), fixture, api, overlay, frozen }
    }

    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
        }
    }

    fn write(&self, path: &str, text: &str, mode: u32) {
        self.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        self.host.write(Path::new(path), text.as_bytes(), mode).unwrap();
    }

    fn read(&self, path: &str) -> String {
        self.host.read_to_string(Path::new(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// A file of the fixture's Docker engine.
    fn fixture_docker(&self, file: &str) -> String {
        std::fs::read_to_string(common::fixture_dir("cestmoi").join("docker").join(file)).unwrap()
    }

    fn id_of(&self, container: &str) -> String {
        let all: Value = serde_json::from_str(&self.fixture_docker("containers/json.json")).unwrap();
        let wanted = format!("/{container}");
        let found = all.as_array().unwrap().iter().find(|c| c["Names"][0] == wanted.as_str()).unwrap();
        found["Id"].as_str().unwrap().to_string()
    }

    fn network(&self, name: &str) -> String {
        let all: Value = serde_json::from_str(&self.fixture_docker("networks.json")).unwrap();
        all.as_array().unwrap().iter().find(|n| n["Name"] == name).unwrap()["Id"].as_str().unwrap().to_string()
    }

    fn file(&self) -> String {
        self.host.read_to_string(&Path::new(DYNAMIC).join(FILE)).unwrap_or_default()
    }

    fn loaded(&self) -> cestmoi::config::Loaded {
        cestmoi::config::load(self.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
            .unwrap()
    }

    fn db(&self) -> cestmoi::state::db::Db {
        let state = cestmoi::state::StateDir::new(self.loaded().config.state.dir.clone());
        state.ensure(self.host.as_ref()).unwrap();
        state.open_db(self.host.as_ref()).unwrap()
    }

    fn book(&self) -> Book {
        Book::load(&self.db())
    }

    /// The daemon's look at the names.
    fn keep(&self) -> lan::Kept {
        let loaded = self.loaded();
        let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
        let db = self.db();
        let cx = routes::Cx { host: &self.host, loaded: &loaded, state: &state, db: &db };
        lan::keep(&cx, &Docker::new(self.host.clone()), false)
    }

    /// A token among the secrets, the domain, and everything a public name talks to on this machine.
    fn public(&self) {
        let secrets = self.read("/etc/moi/secrets.toml");
        self.write(
            "/etc/moi/secrets.toml",
            &format!("{secrets}cloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN),
            0o600,
        );
        let config = self.read("/etc/moi/moi.toml");
        self.write("/etc/moi/moi.toml", &format!("{config}\n[cloudflare]\ndomain = \"{DOMAIN}\"\n"), 0o644);
        self.write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
        for command in [
            "systemctl daemon-reload",
            "systemctl enable moi-tunnel.service",
            "systemctl restart moi-tunnel.service",
            "systemctl disable --now moi-tunnel.service",
            "systemctl is-active --quiet moi-tunnel.service",
        ] {
            self.fixture.add_command(command, 0, "");
        }
        cloudflare::serve_metrics(&self.fixture, METRICS, 4);
    }
}

fn golden(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected/routes").join(name)
}

// ------------------------------------------------------------------------------------------------ on the LAN

#[test]
fn every_container_with_a_page_gets_a_name_on_the_lan() {
    let s = Server::open("routes-lan-names");
    let kept = s.keep();
    assert_eq!((kept.problems.as_slice(), &kept.stopped), (&[][..], &None), "{kept:?}");
    // the short names of the table, and the gateway in front of Supabase under Supabase's name
    for name in ["adguard.home", "outline.home", "supabase.home", "seerr.home"] {
        assert!(kept.added.iter().any(|n| n == name), "{name}: {kept:?}");
        assert!(s.file().contains(&format!("Host(`{name}`)")), "{name}");
    }
    // what Dokploy or a label serves already is not moi's to take
    for name in ["uptime.home", "jellyfin.home"] {
        assert!(!s.file().contains(name), "{name}");
    }
    let (code, list) = s.moi(&["route", "list", "--all"]);
    assert_eq!(code, 0, "{list}");
    common::assert_golden(&golden("list-lan.txt"), &list);
    // the short list leaves out what has no page, and says why of the rest
    let (_, short) = s.moi(&["route", "list"]);
    assert!(!short.contains("no web page was found"), "{short}");
    assert!(short.contains("  uptime-kuma: uptime.home is answered already by Dokploy's application"), "{short}");
    // the second look changes nothing
    let before = s.file();
    let again = s.keep();
    assert_eq!((again.added.len(), again.removed.len(), again.names), (0, 0, kept.names), "{again:?}");
    assert_eq!(s.file(), before);
    // the screen: the names came, and the line counts them
    let book = s.book();
    assert_eq!(book.lately.iter().filter(|e| e.came).count(), kept.names);
    assert!(book.names.iter().all(|e| !e.public && e.problem.is_none()), "{:?}", book.names);
}

#[test]
fn two_containers_on_one_port_of_one_network_get_no_name() {
    let s = Server::open("routes-lan-shared");
    s.keep();
    // qbittorrent and sabnzbd live in gluetun's network, and each would be on 8080: neither can be
    // told from the other
    let file = s.file();
    assert!(!file.contains("qbittorrent.home") && !file.contains("sabnzbd.home"), "{file}");
    let (_, list) = s.moi(&["route", "list"]);
    for (one, other) in [("qbittorrent", "sabnzbd"), ("sabnzbd", "qbittorrent")] {
        let why = format!("  {one}: it shares the network of gluetun with {other}, and both say port 8080 is theirs: `moi route edit {one}.home --port <port>` says which is its own\n");
        assert!(list.contains(&why), "{list}");
    }
    // the owner says which port is one's: both are clear now
    let (code, out) = s.moi(&["route", "edit", "qbittorrent", "--port", "8081"]);
    assert_eq!(code, 0, "{out}");
    let file = s.file();
    assert!(file.contains("Host(`qbittorrent.home`)") && file.contains("Host(`sabnzbd.home`)"), "{file}");
    assert!(file.contains(r#""host":"qbittorrent.home","to":{"container":{"name":"gluetun","port":8081}}"#), "{file}");
}

#[test]
fn a_name_on_the_lan_is_switched_off_renamed_and_switched_on() {
    let s = Server::open("routes-lan-edit");
    s.keep();
    let (code, out) = s.moi(&["route", "edit", "bazarr.home", "--off"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("bazarr has no name on the LAN any more\n"), "{out}");
    assert!(!s.file().contains("bazarr.home"));
    assert!(s.moi(&["route", "list"]).1.contains("  bazarr: switched off (`moi route edit bazarr.home --on`)"));
    // the daemon's look leaves it off
    s.keep();
    assert!(!s.file().contains("bazarr.home"));
    let (code, out) = s.moi(&["route", "edit", "bazarr", "--on", "--name", "subtitles"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.file().contains("Host(`subtitles.home`)") && !s.file().contains("bazarr.home"), "{}", s.file());
    // a name on the LAN is not removed, and has no protection to change
    let (code, out) = s.moi(&["route", "remove", "subtitles.home"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("`moi route edit subtitles.home --off` switches it off"), "{out}");
    assert_eq!(s.moi(&["route", "edit", "subtitles.home", "--yes"]).0, 2);
}

#[test]
fn a_container_its_author_hid_gets_a_name_only_after_the_owners_word() {
    let s = Server::open("routes-lan-hidden");
    s.keep();
    assert!(!s.file().contains("supabase-rest"));
    let (code, out) = s.moi(&["route", "edit", "supabase-rest", "--on", "--port", "3000"]);
    // connected to the proxy's network (the played engine connects nothing, so the proxy says so)
    assert_eq!(code, 1, "{out}");
    let connected: Vec<String> =
        s.fixture.docker_requests().into_iter().filter(|r| r.starts_with("POST /networks/")).collect();
    assert_eq!(connected, ["POST /networks/homelab/connect"], "{out}");
    let id = "supabase-rest";
    let mut inspect: Value = serde_json::from_str(&s.fixture_docker(&format!("containers/{}/json.json", s.id_of(id)))).unwrap();
    inspect["NetworkSettings"]["Networks"]["homelab"] = json!({ "IPAddress": "172.19.0.99", "NetworkID": s.network("homelab") });
    for known_as in [s.id_of(id), id.to_string()] {
        s.fixture.set_docker(&format!("/containers/{known_as}/json"), &inspect.to_string());
    }
    let kept = s.keep();
    assert!(kept.problems.is_empty(), "{kept:?}");
    assert!(s.file().contains("Host(`supabase-rest.home`)"), "{}", s.file());
    assert_eq!(s.fixture.docker_requests().iter().filter(|r| r.starts_with("POST /networks/")).count(), 1);
}

#[test]
fn a_name_goes_ten_minutes_after_its_container_and_the_wait_starts_again_after_a_boot() {
    let s = Server::open("routes-lan-gone");
    s.keep();
    assert!(s.file().contains("Host(`bazarr.home`)"));
    let all: Value = serde_json::from_str(&s.fixture_docker("containers/json.json")).unwrap();
    let without: Vec<&Value> = all.as_array().unwrap().iter().filter(|c| c["Names"][0] != "/bazarr").collect();
    s.fixture.set_docker("/containers/json", &json!(without).to_string());
    let minutes = |n: u64| s.fixture.advance(std::time::Duration::from_secs(n * 60));
    let kept = s.keep();
    assert!(kept.removed.is_empty() && s.file().contains("Host(`bazarr.home`)"), "{kept:?}");
    minutes(5);
    assert!(s.keep().removed.is_empty());
    minutes(4);
    assert!(s.keep().removed.is_empty(), "nine minutes are not ten");
    // a boot: Docker has not been seen without it since, so the wait starts again
    s.write("/proc/sys/kernel/random/boot_id", "0f0f0f0f-FAKE-boot-after\n", 0o444);
    minutes(5);
    assert!(s.keep().removed.is_empty());
    minutes(5);
    assert!(s.keep().removed.is_empty(), "five minutes since the boot's first look");
    minutes(5);
    let kept = s.keep();
    assert_eq!(kept.removed, ["bazarr.home"], "{kept:?}");
    assert!(!s.file().contains("bazarr.home"));
    assert!(s.book().lately.iter().any(|e| e.name == "bazarr.home" && !e.came));
    // a look far apart counts for six minutes at most: one answer says little about the hour before
    let s = Server::open("routes-lan-gone-far");
    s.keep();
    s.fixture.set_docker("/containers/json", &json!(without).to_string());
    s.keep();
    s.fixture.advance(std::time::Duration::from_secs(3600));
    assert!(s.keep().removed.is_empty());
}

#[test]
fn the_ending_is_the_one_the_owner_chose() {
    let s = Server::open("routes-lan-ending");
    let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
    let said = routes::init_questions(s.host.as_ref(), &paths, Some(".lan"), Some("example.org"), false).unwrap();
    assert_eq!(said.len(), 2, "{said:?}");
    assert_eq!(s.loaded().config.routes.ending, "lan");
    assert_eq!(s.loaded().config.cloudflare.domain.as_deref(), Some("example.org"));
    let kept = s.keep();
    assert!(kept.added.iter().all(|n| n.ends_with(".lan")), "{kept:?}");
    assert!(s.file().contains("Host(`adguard.lan`)"));
    // asked once each at a terminal, the default written nowhere
    let s = Server::open("routes-lan-ending-asked");
    s.fixture.answer("");
    s.fixture.answer("");
    assert_eq!(routes::init_questions(s.host.as_ref(), &paths, None, None, true).unwrap(), Vec::<String>::new());
    assert_eq!(s.fixture.asked().len(), 2);
    assert!(!s.read("/etc/moi/moi.toml").contains("[routes]"));
    // and nothing at all with `--yes`
    assert_eq!(routes::init_questions(s.host.as_ref(), &paths, None, None, false).unwrap(), Vec::<String>::new());
    assert_eq!(s.fixture.asked().len(), 2);
    assert!(routes::init_questions(s.host.as_ref(), &paths, Some("my home"), None, false).is_err());
}

#[test]
fn a_file_of_dokploys_that_stops_every_reload_is_repaired_by_the_look() {
    let s = Server::open("routes-lan-repair");
    let file = format!("{DYNAMIC}/blog-x1y2z3.yml");
    s.write(&file, "http:\n  routers: {}\n  services: {}\n", 0o644);
    let kept = s.keep();
    assert_eq!(kept.repaired.len(), 1, "{kept:?}");
    assert!(kept.repaired[0].starts_with(&format!("{file} (http.routers, http.services are there and empty")), "{kept:?}");
    assert_eq!(s.read(&file), "");
    assert!(kept.problems.is_empty(), "{kept:?}");
    // what it replaced is kept
    let archive = Path::new("/var/lib/moi/archive/routes");
    let kept_in = s.host.read_dir(archive).unwrap();
    assert_eq!(kept_in.len(), 1, "{kept_in:?}");
    assert!(kept_in[0].ends_with("-traefik"), "{kept_in:?}");
}
