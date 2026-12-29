//! Routes: a name on the LAN for every container with a page, public names by `moi route`, and the
//! order in which a public name is made and taken away (ARCHITECTURE.md § Routes). Cloudflare's API is
//! `tests/fakes/cloudflare.rs`; Traefik is played from moi's own file, as in `tests/suite/proxy.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::cloudflare;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cestmoi::cli;
use cestmoi::cloudflare::pieces::Pieces;
use cestmoi::cloudflare::tunnel;
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host, HttpHandler};
use cestmoi::init::groups;
use cestmoi::routes::{self, Book, lan};
use cloudflare::FakeCloudflare;
use serde_json::{Value, json};

const DYNAMIC: &str = "/etc/dokploy/traefik/dynamic";
const FILE: &str = "moi.yml";
const DOMAIN: &str = "example.com";
pub(crate) const EMAIL: &str = "owner@example.com";
const METRICS: &str = "127.0.0.1:20241";

pub(crate) struct Server {
    pub(crate) fixture: Arc<FixtureHost>,
    pub(crate) host: Arc<dyn Host>,
    pub(crate) api: FakeCloudflare,
    pub(crate) overlay: PathBuf,
    /// While set, the played Traefik keeps what it loaded last.
    frozen: Arc<AtomicBool>,
}

fn answer(status: u16, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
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
    pub(crate) fn open(test: &str) -> Self {
        let overlay = common::scratch(test);
        let fixture =
            Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
        let frozen = Arc::new(AtomicBool::new(false));
        for door in ["127.0.0.1:80", "127.0.0.1:443"] {
            fixture.set_http_at(door, played_traefik(overlay.clone(), frozen.clone()));
        }
        let api = FakeCloudflare::new();
        api.serve(&fixture);
        Self { host: fixture.clone(), fixture, api, overlay, frozen }
    }

    pub(crate) fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) if e.exit_code() == 1 => (1, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
        }
    }

    pub(crate) fn write(&self, path: &str, text: &str, mode: u32) {
        self.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        self.host.write(Path::new(path), text.as_bytes(), mode).unwrap();
    }

    /// A file of the fixture server that is no longer there.
    fn gone(&self, path: &str) {
        self.write(path, "", 0o644);
        self.host.remove_file(Path::new(path)).unwrap();
    }

    pub(crate) fn read(&self, path: &str) -> String {
        self.host.read_to_string(Path::new(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    /// A file of the fixture's Docker engine.
    fn fixture_docker(&self, file: &str) -> String {
        std::fs::read_to_string(common::fixture_dir("atlas").join("docker").join(file)).unwrap()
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

    pub(crate) fn file(&self) -> String {
        self.host.read_to_string(&Path::new(DYNAMIC).join(FILE)).unwrap_or_default()
    }

    pub(crate) fn loaded(&self) -> cestmoi::config::Loaded {
        cestmoi::config::load(self.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
            .unwrap()
    }

    pub(crate) fn db(&self) -> cestmoi::state::db::Db {
        let state = cestmoi::state::StateDir::new(self.loaded().config.state.dir.clone());
        state.ensure(self.host.as_ref()).unwrap();
        state.open_db(self.host.as_ref()).unwrap()
    }

    pub(crate) fn book(&self) -> Book {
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
    pub(crate) fn public(&self) {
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
    // what another tool's route or a label serves already is not moi's to take
    for name in ["uptime.home", "jellyfin.home"] {
        assert!(!s.file().contains(name), "{name}");
    }
    // the names were made by the look above, not by the list: their changes are not the list's
    s.host.changes().take();
    let (code, list) = s.moi(&["route", "list", "--all"]);
    assert_eq!(code, 0, "{list}");
    common::assert_golden(&golden("list-lan.txt"), &list);
    // the short list leaves out what has no page, and says why of the rest
    let (_, short) = s.moi(&["route", "list"]);
    assert!(!short.contains("no web page was found"), "{short}");
    assert!(
        short.contains("  uptime-kuma: uptime.home is answered already by a route moi did not make (/etc/dokploy/traefik/dynamic/uptime-kuma.yml)"),
        "{short}"
    );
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
        let why = format!(
            "  {one}: it shares the network of gluetun with {other}, and both say port 8080 is theirs: if it is its own, on this server: moi route edit {one}.home --port 8080 (else the port its own settings give its page)\n"
        );
        assert!(list.contains(&why), "{list}");
    }
    // the user says which port is one's: both are clear now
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
    assert!(out.contains("bazarr is to have no name at home: its route goes from the reverse proxy now (`moi route edit bazarr.home --on` gives it back)\n"), "{out}");
    assert!(!s.file().contains("bazarr.home"));
    assert!(s.moi(&["route", "list"]).1.contains("  bazarr: switched off (`moi route edit bazarr.home --on`)"));
    // the daemon's look leaves it off
    s.keep();
    assert!(!s.file().contains("bazarr.home"));
    // what was changed is kept, and the same again changes nothing
    let log = s.moi(&["log", "bazarr"]).1;
    assert!(log.contains("bazarr.home"), "{log}");
    let (code, out) = s.moi(&["route", "edit", "bazarr.home", "--off"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("bazarr.home is already as you said: nothing to change"), "{out}");
    assert_eq!(s.moi(&["log", "bazarr"]).1, log);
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
    // the shared network `moi init` chose is the one it joins, as one of the containers the user named
    let config = s.read("/etc/moi/moi.toml");
    s.write("/etc/moi/moi.toml", &format!("{config}\n[network]\nshared = \"homelab\"\n"), 0o644);
    let (code, out) = s.moi(&["route", "edit", "supabase-rest", "--on", "--port", "3000"]);
    // connected to the proxy's network (the played engine connects nothing, so the proxy says so)
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("supabase-rest stays on homelab: the daemon connects it again whenever it is made anew (written as [network] connect)\n"), "{out}");
    assert_eq!(s.loaded().config.network.connect, ["supabase-rest"]);
    let connected: Vec<String> =
        s.fixture.docker_requests().into_iter().filter(|r| r.starts_with("POST /networks/")).collect();
    assert_eq!(connected, ["POST /networks/homelab/connect"], "{out}");
    let id = "supabase-rest";
    let mut inspect: Value =
        serde_json::from_str(&s.fixture_docker(&format!("containers/{}/json.json", s.id_of(id)))).unwrap();
    inspect["NetworkSettings"]["Networks"]["homelab"] =
        json!({ "IPAddress": "172.19.0.99", "NetworkID": s.network("homelab") });
    for known_as in [s.id_of(id), id.to_string()] {
        s.fixture.set_docker(&format!("/containers/{known_as}/json"), &inspect.to_string());
    }
    // the daemon asks the name's app before it calls the name working
    s.fixture.set_http_at("172.19.0.99:3000", Arc::new(|_, _| answer(200, "{}")));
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

impl Server {
    /// The group of `moi init` that asks for the ending and the public domain, by itself: what it
    /// said, what it left open, and how it ended.
    fn domain_group(
        &self,
        flags: &groups::Flags,
        first: bool,
        change: bool,
    ) -> (Result<(), String>, String, Vec<String>) {
        let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
        let found = cestmoi::init::Found::default();
        let mut out = Vec::new();
        let mut session = groups::Session {
            host: &self.host,
            paths: &paths,
            flags,
            found: &found,
            change,
            first,
            out: &mut out,
            open: Vec::new(),
            cleanup: None,
            linked: false,
        };
        let group = groups::GROUPS.iter().find(|g| g.key == "domain").unwrap();
        let ended = (group.ask.unwrap())(&mut session).map_err(|e| e.to_string());
        let open = session.open.clone();
        (ended, String::from_utf8(out).unwrap(), open)
    }

    fn domain_standing(&self, flags: &groups::Flags) -> groups::Standing {
        let paths = cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None);
        let found = cestmoi::init::Found::default();
        let mut out = Vec::new();
        let session = groups::Session {
            host: &self.host,
            paths: &paths,
            flags,
            found: &found,
            change: false,
            first: false,
            out: &mut out,
            open: Vec::new(),
            cleanup: None,
            linked: false,
        };
        (groups::GROUPS.iter().find(|g| g.key == "domain").unwrap().look.unwrap())(&session)
    }
}

fn flags(ending: Option<&str>, domain: Option<&str>, yes: bool) -> groups::Flags {
    groups::Flags {
        yes,
        ending: ending.map(str::to_string),
        domain: domain.map(str::to_string),
        ..groups::Flags::default()
    }
}

#[test]
fn the_ending_is_the_one_the_owner_chose() {
    let s = Server::open("routes-lan-ending");
    // what the flags say and the file does not is the group's to do, also in a later run
    let told = flags(Some(".lan"), Some("example.org"), true);
    assert_eq!(s.domain_standing(&told).missing.len(), 2);
    let (ended, said, open) = s.domain_group(&told, false, false);
    assert_eq!(ended, Ok(()), "{said}");
    // both are changes of the server's, recorded with how to undo them; what did not change is said
    let changes: Vec<String> = s.host.changes().take().iter().map(cestmoi::talk::Change::line).collect();
    assert!(
        changes.iter().any(|c| c.starts_with(
            "the ending of names at home (routes.ending in /etc/moi/moi.toml): .home → .lan: like photos.lan;"
        )),
        "{changes:#?}"
    );
    assert!(
        changes.iter().any(|c| c.starts_with(
            "the public domain (cloudflare.domain in /etc/moi/moi.toml): none → example.org: public names are made in it;"
        )),
        "{changes:#?}"
    );
    assert!(
        said.split_whitespace()
            .collect::<Vec<_>>()
            .join(" ")
            .contains("Nothing of yours is public because of this: no app has a public name in example.org yet"),
        "{said}"
    );
    assert_eq!(s.loaded().config.routes.ending, "lan");
    assert_eq!(s.loaded().config.cloudflare.domain.as_deref(), Some("example.org"));
    // there is no token, and `--yes` asks for none: the wildcard record is left open, and said
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(
        open[0].starts_with(
            "the catch-all record *.example.org is not made yet (the record *.example.org is made with a Cloudflare API token, and moi has none yet)"
        ),
        "{open:?}"
    );
    assert!(s.fixture.asked().is_empty() && s.api.changes().is_empty());
    let kept = s.keep();
    assert!(kept.added.iter().all(|n| n.ends_with(".lan")), "{kept:?}");
    assert!(s.file().contains("Host(`adguard.lan`)"), "{kept:?}\n{}", s.moi(&["route", "list", "--all"]).1);
    // asked once each at a terminal the first time, the default written nowhere
    let s = Server::open("routes-lan-ending-asked");
    s.fixture.answer("");
    s.fixture.answer("");
    let (ended, said, open) = s.domain_group(&flags(None, None, false), true, false);
    assert_eq!((ended, said.as_str(), open.len()), (Ok(()), "", 0));
    assert_eq!(s.fixture.asked().len(), 2);
    let config = s.read("/etc/moi/moi.toml");
    assert!(!config.contains("[routes]") && !config.contains("[cloudflare]"), "{config}");
    // nothing in a later run, and nothing at all with `--yes`
    s.fixture.answer("never read");
    assert_eq!(s.domain_group(&flags(None, None, false), false, false).0, Ok(()));
    assert_eq!(s.domain_group(&flags(None, None, true), true, false).0, Ok(()));
    assert_eq!(s.fixture.asked().len(), 2);
    assert!(s.domain_group(&flags(Some("my home"), None, true), false, false).0.is_err());
    assert!(s.domain_group(&flags(None, Some("nodots"), true), false, false).0.is_err());
}

const WILDCARD: &str = "*.example.com";

#[test]
fn init_makes_the_wildcard_record_and_a_name_with_its_own_record_is_unaffected() {
    let s = Server::open("routes-wildcard");
    s.public();
    // names with records of their own, for other things: SSH to a VM, a Worker
    let own = [
        json!({ "type": "A", "name": "devbox.example.com", "content": "203.0.113.7", "proxied": false, "ttl": 1 }),
        json!({ "type": "AAAA", "name": "worker.example.com", "content": "100::", "proxied": true, "ttl": 1 }),
    ];
    for record in &own {
        s.api.add(record.clone());
    }
    let before: Vec<Value> = own.iter().flat_map(|r| s.api.records_of(r["name"].as_str().unwrap())).collect();
    assert_eq!(
        s.domain_standing(&flags(None, None, true)).missing,
        [format!("the catch-all record {WILDCARD} does not lead to this server")]
    );
    s.host.changes().take();
    let (ended, said, open) = s.domain_group(&flags(None, None, true), false, false);
    assert_eq!((ended, open.len()), (Ok(()), 0), "{said}");
    // every change is recorded as it is made, the tunnel first and the record last
    let changes = s.host.changes().take();
    let at_cloudflare: Vec<String> = changes
        .iter()
        .filter(|c| c.place == cestmoi::talk::Place::Cloudflare)
        .map(|c| format!("{}: {}", c.what, c.transition()))
        .collect();
    assert_eq!(at_cloudflare.len(), 5, "{at_cloudflare:#?}");
    assert!(
        at_cloudflare[0].starts_with("tunnel moi-atlas: none: this server had no tunnel of moi's → made"),
        "{at_cloudflare:#?}"
    );
    assert!(at_cloudflare.contains(&"rule for example.com in the tunnel moi-atlas (where the tunnel sends a visitor of that name): none → example.com → https://127.0.0.1:443".to_string()), "{at_cloudflare:#?}");
    assert!(at_cloudflare.contains(&"rule for *.example.com in the tunnel moi-atlas (where the tunnel sends a visitor of that name): none → *.example.com → https://127.0.0.1:443".to_string()), "{at_cloudflare:#?}");
    assert_eq!(
        at_cloudflare.last().unwrap(),
        "DNS record *.example.com: none: the zone had none → CNAME → the tunnel moi-atlas (proxied through Cloudflare)"
    );
    assert!(
        changes.iter().filter(|c| c.place == cestmoi::talk::Place::Cloudflare).all(|c| c.why.contains("*.example.com")),
        "{changes:#?}"
    );
    assert!(
        changes
            .iter()
            .any(|c| c.place == cestmoi::talk::Place::Server && c.what.starts_with("service moi-tunnel.service")),
        "{changes:#?}"
    );
    // a proxied CNAME to moi's tunnel, marked as moi's and on record
    let tunnel = s.api.tunnel("moi-atlas").unwrap();
    let record = &s.api.records_of(WILDCARD)[0];
    assert_eq!(
        (&record["type"], &record["content"], &record["proxied"], &record["comment"]),
        (
            &json!("CNAME"),
            &json!(format!("{}.cfargotunnel.com", tunnel.id)),
            &json!(true),
            &json!("moi: to the tunnel moi-atlas")
        )
    );
    let pieces = Pieces::load(&s.db());
    assert_eq!(pieces.wildcards.len(), 1);
    assert_eq!(
        (pieces.wildcards[0].domain.as_str(), pieces.wildcards[0].record.as_deref(), pieces.wildcards[0].theirs),
        (DOMAIN, record["id"].as_str(), false)
    );
    // the rule comes before the record: a name leads somewhere the moment it resolves
    let changes = s.api.changes();
    assert!(position_of(&changes, "/configurations") < position_of(&changes, "/dns_records"), "{changes:?}");
    // the names with a record of their own: the same records, to the same places, and no other
    let after: Vec<Value> = own.iter().flat_map(|r| s.api.records_of(r["name"].as_str().unwrap())).collect();
    assert_eq!(after, before);
    assert_eq!(s.api.state().records.len(), 3);
    assert_eq!(
        s.domain_standing(&flags(None, None, true)),
        groups::Standing {
            set: vec![
                "names at home end in .home".into(),
                "public names are made in example.com, one for each app you choose".into(),
                format!("the catch-all record {WILDCARD} leads to this server")
            ],
            missing: vec![],
        }
    );
    // again: nothing to do, nothing changed
    let changed = s.api.changes().len();
    let (ended, said, _) = s.domain_group(&flags(None, None, true), false, true);
    assert_eq!((ended, said.as_str()), (Ok(()), ""));
    assert_eq!(s.api.changes().len(), changed);
    // `moi cloudflare status` shows it with the rest
    let (code, status) = s.moi(&["cloudflare", "status"]);
    assert!(code == 0 && status.contains("CNAME *.example.com"), "{status}");

    // a public name comes and goes: the wildcard record keeps the tunnel and the domain's rules
    assert_eq!(s.add().0, 0);
    // … taken away by what `add` was given, the container: it has this one public name
    let (code, out) = s.moi(&["route", "remove", "seerr"]);
    assert_eq!(code, 0, "{out}");
    assert!(!out.contains("delete the tunnel") && !out.contains("rules for example.com"), "{out}");
    let (code, out) = s.moi(&["route", "remove", "seerr"]);
    assert_eq!(code, 2, "{out}");
    assert_eq!(
        out,
        "seerr is not a public name of moi's, and the container seerr has none (`moi route list` shows them)"
    );
    assert!(!s.api.tunnel("moi-atlas").unwrap().deleted);
    assert!(s.api.rules("moi-atlas").iter().any(|r| r["hostname"] == WILDCARD));
    assert_eq!(s.api.records_of(WILDCARD).len(), 1);

    // the domain goes: the record, the rules and the tunnel with it, and the other records stay
    s.host.changes().take();
    let (ended, said, _) = s.domain_group(&flags(None, Some("none"), true), false, false);
    assert_eq!(ended, Ok(()), "{said}");
    let gone = s.host.changes().take();
    assert!(gone.iter().any(|c| c.what == "tunnel moi-atlas" && c.after.is_none()), "{said}\n{gone:#?}");
    assert!(
        gone.iter().any(|c| c.what == "DNS record *.example.com" && c.before.is_some() && c.after.is_none()),
        "{gone:#?}"
    );
    assert!(s.api.records_of(WILDCARD).is_empty() && s.api.tunnel("moi-atlas").is_none_or(|t| t.deleted));
    let after: Vec<Value> = own.iter().flat_map(|r| s.api.records_of(r["name"].as_str().unwrap())).collect();
    assert_eq!(after, before);
    assert_eq!(s.loaded().config.cloudflare.domain, None);
    assert_eq!(Pieces::load(&s.db()), Pieces::default());
}

fn position_of(changes: &[String], what: &str) -> usize {
    changes
        .iter()
        .position(|c| c.contains(what) && !c.ends_with(" {}"))
        .unwrap_or_else(|| panic!("no {what} in {changes:?}"))
}

#[test]
fn a_wildcard_record_moi_did_not_make_is_replaced_only_after_a_yes_at_a_terminal() {
    let s = Server::open("routes-wildcard-theirs");
    s.public();
    let theirs = s.api.add(
        json!({ "type": "CNAME", "name": WILDCARD, "content": "elsewhere.example.net", "proxied": true, "ttl": 1 }),
    );
    // `--yes` keeps it and says so: nothing is made for a record that does not lead here
    let (ended, said, open) = s.domain_group(&flags(None, None, true), false, false);
    assert_eq!(ended, Ok(()), "{said}");
    assert_eq!(
        said.split_whitespace().collect::<Vec<_>>().join(" ") + "\n",
        "Kept as it is: the catch-all record *.example.com at Cloudflare is not moi's (CNAME *.example.com → elsewhere.example.net (proxied through Cloudflare)). Every name in example.com without a record of its own goes where that record says, not to this server.\n"
    );
    assert_eq!(open.len(), 1, "{open:?}");
    assert!(s.api.changes().is_empty(), "{:?}", s.api.changes());
    assert_eq!(s.api.records_of(WILDCARD)[0]["content"], "elsewhere.example.net");
    assert!(s.fixture.asked().is_empty());
    // kept knowingly: it is not asked about in every later run
    let standing = s.domain_standing(&flags(None, None, false));
    assert!(
        standing.missing.is_empty()
            && standing.set.contains(&format!("the catch-all record {WILDCARD} is not moi's, and stays as it is")),
        "{standing:?}"
    );
    // at a terminal, with the group named: a no keeps it
    for answer in ["", "", "n"] {
        s.fixture.answer(answer);
    }
    let (ended, said, open) = s.domain_group(&flags(None, None, false), false, true);
    assert_eq!((ended, open.len()), (Ok(()), 0), "{said}");
    let asked = &s.fixture.asked()[2];
    for part in [
        "The catch-all record *.example.com (the DNS record for every name in\n",
        "  Now:      every name in example.com that has no record of its own (here:\n            books, compass, database, media, notes, shelfmark, stencil, tv)\n            goes by CNAME *.example.com → elsewhere.example.net (proxied\n",
        "  If yes:   the same names go to dokploy-traefik through this server's\n",
        "  If no:    nothing changes",
        "/record-0.json\n",
        "\nChange it? [y/N] ",
    ] {
        assert!(asked.contains(part), "{part}: {asked}");
    }
    assert_eq!(s.api.records_of(WILDCARD)[0]["content"], "elsewhere.example.net");
    // the no is kept: a second run, at a terminal, asks nothing and says so in one line, which names
    // how to be asked again
    let asked = s.fixture.asked().len();
    for answer in ["", ""] {
        s.fixture.answer(answer);
    }
    let (ended, said, open) = s.domain_group(&flags(None, None, false), false, true);
    assert_eq!((ended, open.len()), (Ok(()), 0), "{said}");
    assert!(
        !s.fixture.asked()[asked..].iter().any(|q| q.contains("The catch-all record")),
        "{:#?}",
        &s.fixture.asked()[asked..]
    );
    let standing = s.domain_standing(&flags(None, None, false));
    assert!(
        standing.missing.is_empty()
            && standing.set.contains(&format!(
                "{WILDCARD} is yours, as you said on Nov 26; moi leaves it. `moi init domain --ask-catch-all` asks again"
            )),
        "{standing:?}"
    );
    // and so does the command itself, run as the user runs it
    let asked = s.fixture.asked().len();
    let (code, out) = s.moi(&["init", "domain"]);
    assert_eq!(code, 0, "{out}");
    assert!(!s.fixture.asked()[asked..].iter().any(|q| q.contains("The catch-all record")), "{out}");
    // said once, in one line
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let line = format!(
        "{WILDCARD} is yours, as you said on Nov 26; moi leaves it. `moi init domain --ask-catch-all` asks again"
    );
    assert_eq!(flat.matches(&line).count(), 1, "{out}");
    assert!(!flat.contains("is not moi's, and stays as it is"), "{out}");
    // a yes, asked for again: a copy first, then the same record leads to moi's tunnel, so no name
    // stops resolving
    for answer in ["", "", "y"] {
        s.fixture.answer(answer);
    }
    let again = groups::Flags { ask_catch_all: true, ..flags(None, None, false) };
    let (ended, said, _) = s.domain_group(&again, false, true);
    assert_eq!(ended, Ok(()), "{said}");
    let tunnel = s.api.tunnel("moi-atlas").unwrap();
    let records = s.api.records_of(WILDCARD);
    assert_eq!(records.len(), 1);
    assert_eq!(
        (records[0]["id"].as_str(), &records[0]["content"], &records[0]["comment"]),
        (
            Some(theirs.as_str()),
            &json!(format!("{}.cfargotunnel.com", tunnel.id)),
            &json!("moi: to the tunnel moi-atlas")
        )
    );
    assert!(s.api.changes().iter().all(|c| !c.starts_with("DELETE ")), "{:?}", s.api.changes());
    let kept = s.host.read_dir(Path::new("/var/lib/moi/archive/routes")).unwrap();
    let dir = kept.iter().find(|d| d.ends_with("-wildcard")).unwrap_or_else(|| panic!("{kept:?}"));
    let copy: Value =
        serde_json::from_str(&s.read(&format!("/var/lib/moi/archive/routes/{dir}/record-0.json"))).unwrap();
    assert_eq!(copy["content"], "elsewhere.example.net");
    // the change says what it was, and where the copy is
    let changed = s.host.changes().take();
    let record = changed.iter().find(|c| c.what == format!("DNS record {WILDCARD}")).unwrap();
    assert_eq!(
        record.before.as_deref(),
        Some("CNAME *.example.com → elsewhere.example.net (proxied through Cloudflare)")
    );
    // undone as the question said: without the domain, the record before moi's is back
    let (ended, said, _) = s.domain_group(&flags(None, Some("none"), true), false, false);
    assert_eq!(ended, Ok(()), "{said}");
    let records = s.api.records_of(WILDCARD);
    assert_eq!((records.len(), &records[0]["content"]), (1, &json!("elsewhere.example.net")), "{records:?}");
}

#[test]
fn a_file_of_dokploys_that_stops_every_reload_is_repaired_by_the_look() {
    let s = Server::open("routes-lan-repair");
    let file = format!("{DYNAMIC}/blog-x1y2z3.yml");
    s.write(&file, "http:\n  routers: {}\n  services: {}\n", 0o644);
    let kept = s.keep();
    assert_eq!(kept.repaired.len(), 1, "{kept:?}");
    assert!(
        kept.repaired[0].starts_with(&format!("{file} (http.routers, http.services are there and empty")),
        "{kept:?}"
    );
    assert_eq!(s.read(&file), "");
    assert!(kept.problems.is_empty(), "{kept:?}");
    // what it replaced is kept
    let archive = Path::new("/var/lib/moi/archive/routes");
    let kept_in = s.host.read_dir(archive).unwrap();
    assert_eq!(kept_in.len(), 1, "{kept_in:?}");
    assert!(kept_in[0].ends_with("-traefik"), "{kept_in:?}");
}

// ------------------------------------------------------------------------------------------------ public names

pub(crate) const NAME: &str = "media-requests.example.com";

/// Whether a name answers a visitor from outside without Access in front: Cloudflare has a record
/// for it, a tunnel has a rule that takes it, Traefik serves it, and no application with an Allow
/// policy stands on it.
fn open_to_all(state: &cloudflare::State, traefik: &str, name: &str) -> bool {
    let record = state.records.iter().any(|r| r["name"] == name);
    let parent = name.split_once('.').map_or("", |(_, parent)| parent);
    let takes = |rule: &Value| {
        let hostname = rule["hostname"].as_str().unwrap_or_default();
        hostname == name || hostname == format!("*.{parent}")
    };
    let rule = state
        .tunnels
        .iter()
        .filter(|t| !t.deleted)
        .any(|t| t.config["ingress"].as_array().is_some_and(|rules| rules.iter().any(takes)));
    let allows = |policy: &Value| {
        let id = policy["id"].as_str().unwrap_or_default();
        policy["decision"] == "allow" || state.policies.iter().any(|p| p["id"] == id && p["decision"] == "allow")
    };
    let behind_access = state
        .apps
        .iter()
        .any(|a| a["domain"] == name && a["policies"].as_array().is_some_and(|p| p.iter().any(allows)));
    record && rule && traefik.contains(&format!("Host(`{name}`)")) && !behind_access
}

/// What a watch saw at each change at Cloudflare.
#[derive(Default)]
struct Seen {
    /// The requests after which the name was open to all.
    open: Vec<String>,
    /// Each change, and whether Traefik served the name when it was made.
    changes: Vec<(String, bool)>,
}

impl Server {
    /// From now on every change at Cloudflare is followed by a look at whether [`NAME`] is open to
    /// all, and at whether the proxy serves it.
    fn watch(&self) -> Arc<Mutex<Seen>> {
        self.watch_name(NAME)
    }

    fn watch_name(&self, name: &'static str) -> Arc<Mutex<Seen>> {
        let seen = Arc::new(Mutex::new(Seen::default()));
        let (into, file) = (seen.clone(), self.overlay.join(&DYNAMIC[1..]).join(FILE));
        self.api.state().watch = Some(cloudflare::Watch(Arc::new(move |state, request| {
            if request.ends_with(" {}") || request.ends_with("/graphql") {
                return;
            }
            let traefik = std::fs::read_to_string(&file).unwrap_or_default();
            let mut seen = into.lock().unwrap();
            if open_to_all(state, &traefik, name) {
                seen.open.push(request.to_string());
            }
            // without the account's and the zone's id, and the ids of what was made
            let short: Vec<&str> = request.split('/').filter(|part| !part.starts_with("FAKE")).collect();
            seen.changes.push((short.join("/").replace("/client/v4", ""), traefik.contains(name)));
        })));
        seen
    }

    fn open_now(&self) -> bool {
        open_to_all(&self.api.state(), &self.file(), NAME)
    }

    /// Whether a visitor reaches the app under the name: a record, a rule and the route.
    fn served(&self) -> bool {
        let state = self.api.state();
        let rule = state.tunnels.iter().filter(|t| !t.deleted).any(|t| {
            t.config["ingress"]
                .as_array()
                .is_some_and(|r| r.iter().any(|r| r["hostname"] == "*.example.com" || r["hostname"] == NAME))
        });
        state.records.iter().any(|r| r["name"] == NAME) && rule && self.file().contains(&format!("Host(`{NAME}`)"))
    }

    pub(crate) fn add(&self) -> (u8, String) {
        self.moi(&["route", "add", "seerr", "--name", "media-requests", "--email", EMAIL, "--yes"])
    }

    /// What somebody else set up for [`NAME`]: a tunnel with a rule to the app, the record to it, and
    /// an Access application for a whole family.
    fn somebody_elses(&self) -> (String, String, String) {
        let tunnel = self.api.add_tunnel(
            "homelab",
            "cloudflare",
            json!([{ "hostname": NAME, "service": "http://seerr:5055" }, { "service": "http_status:404" }]),
        );
        let record = self.api.add(
            json!({ "type": "CNAME", "name": NAME, "content": format!("{tunnel}.cfargotunnel.com"), "proxied": true, "ttl": 1 }),
        );
        let app = self.api.add_app(json!({
            "name": "Requests", "domain": NAME, "type": "self_hosted",
            "policies": [{ "decision": "allow", "name": "family", "include": [{ "email_domain": { "domain": "example.com" } }] }],
        }));
        (tunnel, record, app)
    }

    /// `route add` by the user at a terminal, every value said by a flag: what is left to ask is
    /// whether what is there is replaced, and whether to go.
    fn add_at_a_terminal(&self, answers: &[&str]) -> (u8, String) {
        for answer in answers {
            self.fixture.answer(answer);
        }
        self.moi(&[
            "route",
            "add",
            "seerr",
            "--name",
            "media-requests",
            "--email",
            EMAIL,
            "--port",
            "5055",
            "--who",
            "me",
            "--health",
            "/api/v1/status",
            "--public",
            "none",
            "--block",
            "none",
            "--only",
            "none",
            "--keyword",
            "none",
        ])
    }
}

fn position(changes: &[(String, bool)], what: &str) -> usize {
    changes.iter().position(|(c, _)| c.starts_with(what)).unwrap_or_else(|| panic!("no {what} among {changes:#?}"))
}

#[test]
fn a_public_name_is_never_open_without_access_while_it_is_made_and_taken_away() {
    let s = Server::open("routes-public-order");
    s.public();
    let seen = s.watch();
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    assert!(s.served() && !s.open_now(), "{out}");
    {
        let seen = seen.lock().unwrap();
        assert_eq!(seen.open, Vec::<String>::new(), "open to all after these changes");
        // the sign-in before the rules and the record, and the route in the proxy after all of them
        let c = &seen.changes;
        let (app, rules, record) = (
            position(c, "POST /accounts/access/apps"),
            position(c, "PUT /accounts/cfd_tunnel/configurations"),
            position(c, "POST /zones/dns_records"),
        );
        assert!(app < rules && rules < record, "{c:#?}");
        assert!(c.iter().all(|(_, in_proxy)| !in_proxy), "the route in the proxy is the last step: {c:#?}");
    }
    assert!(
        out.contains(
            "media-requests.example.com is made. `moi route test media-requests.example.com` follows it from the internet to the container and says where it stops, if it does.\n"
        ),
        "{out}"
    );
    // and every change is in the summary at the end, by where it happened
    for part in [
        "\nWhat changed in this run (",
        "  Cloudflare\n",
        "  The reverse proxy\n",
        "    - route media-requests.example.com in the reverse proxy",
        "Every change is kept: `moi log` shows them again, with what made each.\n",
    ] {
        assert!(out.contains(part), "{part}: {out}");
    }
    let book = s.book();
    let entry = book.entry(NAME).unwrap();
    assert_eq!((entry.public, entry.who, entry.open.as_slice()), (true, routes::Who::Me, &[][..]));
    assert!(book.lately.iter().any(|e| e.name == NAME && e.came));
    // only HTTPS, and never a redirect from HTTP
    let file = s.file();
    assert!(file.contains(r#""scheme":"https""#) && !file.contains("redirect"), "{file}");
    // a second time: said, and nothing done
    let before = s.api.changes().len();
    let (code, again) = s.add();
    let said = "media-requests.example.com is a public name of moi's already, and nothing was changed: `moi route edit media-requests.example.com` changes it";
    assert_eq!((code, again.as_str()), (2, said));
    assert_eq!(s.api.changes().len(), before, "{:#?}", s.api.changes());

    // away at once, the route in the proxy first
    seen.lock().unwrap().changes.clear();
    let (code, out) = s.moi(&["route", "remove", NAME]);
    assert_eq!(code, 0, "{out}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.open, Vec::<String>::new());
    assert!(seen.changes.iter().all(|(_, in_proxy)| !in_proxy), "{:#?}", seen.changes);
    let c = &seen.changes;
    assert!(position(c, "DELETE /zones/dns_records") < position(c, "DELETE /accounts/access/apps"), "{c:#?}");
    let left = s.api.everything();
    assert_eq!(
        (&left["records"], &left["apps"], &left["policies"], &left["tunnels"]),
        (&json!([]), &json!([]), &json!([]), &json!([])),
        "moi made them all, and its last name is gone"
    );
    assert!(!s.file().contains(NAME));
    assert!(s.book().entry(NAME).is_none() && s.book().lately.iter().any(|e| e.name == NAME && !e.came));
}

#[test]
fn somebody_elses_application_goes_only_after_moi_s_stands() {
    let s = Server::open("routes-public-replace");
    s.public();
    s.api.state().two_on_a_domain = true;
    let (tunnel, record, app) = s.somebody_elses();
    let seen = s.watch();
    // `--yes` never answers whether another's is replaced
    let (code, out) = s.add();
    assert_eq!(code, 2, "{out}");
    assert!(
        out.ends_with(
            "Nothing was changed: `moi route add` at a terminal on this server asks whether moi's replaces it"
        ),
        "{out}"
    );
    assert_eq!(s.api.changes(), Vec::<String>::new(), "{out}");
    // and a no changes nothing
    let (code, out) = s.add_at_a_terminal(&["n"]);
    assert_eq!(
        (code, out.as_str()),
        (0, "Nothing was changed: what is there stays as it is, and no public name was made.\n")
    );
    assert_eq!(s.api.changes(), Vec::<String>::new(), "{out}");

    let (code, out) = s.add_at_a_terminal(&["y", "y"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.fixture.asked().len(), 3, "{:#?}", s.fixture.asked());
    let asked = &s.fixture.asked()[0];
    assert!(
        asked.contains("media-requests.example.com at Cloudflare\n")
            && asked.ends_with("Replace them with moi's? [y/N] "),
        "{asked}"
    );
    assert!(asked.contains("  Undo:     `moi route remove media-requests.example.com` takes moi's away"), "{asked}");
    assert!(s.fixture.asked()[2].ends_with("Make it? [y/N] "), "{:#?}", s.fixture.asked());
    assert!(s.served() && !s.open_now(), "{out}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.open, Vec::<String>::new());
    let c = &seen.changes;
    let (mine, old) = (position(c, "POST /accounts/access/apps"), position(c, "DELETE /accounts/access/apps"));
    assert!(mine < old, "moi's application is made before the other is deleted: {c:#?}");
    assert!(c.iter().all(|(_, in_proxy)| !in_proxy), "{c:#?}");
    // the record is the same one, pointed at moi's tunnel; the other tunnel has lost its rule and nothing else
    let now = s.api.records_of(NAME);
    assert_eq!((now.len(), now[0]["id"].as_str()), (1, Some(record.as_str())), "{now:?}");
    assert!(!now[0]["content"].as_str().unwrap().starts_with(&tunnel), "{now:?}");
    assert_eq!(s.api.rules("homelab"), [json!({ "service": "http_status:404" })]);
    assert!(s.api.app("Requests").is_none());
    // a copy of each is kept
    let archive = s.host.read_dir(Path::new("/var/lib/moi/archive/routes")).unwrap();
    let kept = s.host.read_dir(&Path::new("/var/lib/moi/archive/routes").join(&archive[0])).unwrap();
    assert_eq!(
        kept,
        [
            format!("access-application-{app}.json"),
            format!("dns-record-{record}.json"),
            format!("tunnel-rule-{tunnel}.json")
        ]
    );
}

#[test]
fn where_cloudflare_takes_one_application_for_a_name_the_name_goes_off_the_air_instead() {
    let s = Server::open("routes-public-replace-one");
    s.public();
    s.somebody_elses();
    let seen = s.watch();
    let (code, out) = s.add_at_a_terminal(&["y", "y"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("the name answers nobody for a moment, until moi's stands"), "{out}");
    assert!(s.served() && !s.open_now(), "{out}");
    let seen = seen.lock().unwrap();
    assert_eq!(seen.open, Vec::<String>::new());
    // the other tunnel's rule goes before the other application
    let c = &seen.changes;
    let rule = position(c, "PUT /accounts/cfd_tunnel/configurations");
    assert!(rule < position(c, "DELETE /accounts/access/apps"), "{c:#?}");
    assert_eq!(s.api.rules("homelab"), [json!({ "service": "http_status:404" })]);
}

#[test]
fn a_step_that_fails_undoes_the_earlier_ones_in_reverse() {
    // every change a `route add` makes at Cloudflare, from a run that works
    let s = Server::open("routes-public-undo-all");
    s.public();
    assert_eq!(s.add().0, 0);
    let changes = s.api.changes();
    assert!(changes.len() >= 7, "{changes:#?}");
    for (at, change) in changes.iter().enumerate() {
        let s = Server::open(&format!("routes-public-undo-{at}"));
        s.public();
        let seen = s.watch();
        {
            let mut state = s.api.state();
            state.fail = Some(change.clone());
            state.fail_after = changes[..at].iter().filter(|c| *c == change).count();
        }
        let (code, out) = s.add();
        assert_eq!(code, 2, "{change}: {out}");
        assert!(out.contains("What this run had made was undone:") && !out.contains("NOT undone"), "{change}: {out}");
        assert_eq!(seen.lock().unwrap().open, Vec::<String>::new(), "{change}");
        let left = s.api.everything();
        assert_eq!(
            (&left["records"], &left["apps"], &left["policies"], &left["tunnels"]),
            (&json!([]), &json!([]), &json!([]), &json!([])),
            "{change}: {out}"
        );
        assert!(!s.file().contains(NAME) && s.book().entry(NAME).is_none(), "{change}");
    }
    // and the last step: a proxy that does not take the route
    let s = Server::open("routes-public-undo-proxy");
    s.public();
    s.keep();
    let seen = s.watch();
    s.frozen.store(true, Ordering::SeqCst);
    let (code, out) = s.add();
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("the reverse proxy does not answer for media-requests.example.com"), "{out}");
    assert!(out.contains("  the route in the proxy taken away\n") && !out.contains("NOT undone"), "{out}");
    assert_eq!(seen.lock().unwrap().open, Vec::<String>::new());
    assert!(s.api.records_of(NAME).is_empty() && s.api.state().apps.is_empty(), "{out}");
    assert!(!s.file().contains(NAME) && s.book().entry(NAME).is_none());
    // somebody else's, replaced and then a failure: theirs is back as it was, the sign-in before the rule
    let s = Server::open("routes-public-undo-replaced");
    s.public();
    s.api.state().two_on_a_domain = true;
    let (tunnel, record, _) = s.somebody_elses();
    let seen = s.watch();
    s.api.state().fail = Some(format!("PATCH /client/v4/zones/{}/dns_records/{record}", cloudflare::ZONE));
    let (code, out) = s.add_at_a_terminal(&["y", "y"]);
    assert_eq!(code, 2, "{out}");
    assert_eq!(seen.lock().unwrap().open, Vec::<String>::new());
    assert!(s.api.app("Requests").is_some(), "{out}");
    assert_eq!(s.api.rules("homelab").len(), 2, "{out}");
    assert!(s.api.records_of(NAME)[0]["content"].as_str().unwrap().starts_with(&tunnel));
    assert!(s.api.tunnel("moi-atlas").is_none(), "{out}");
}

/// A removal that stops in the middle, whatever stopped it: the daemon never leads the name to the app
/// again nor makes its record or sign-in anew, says what was left, and the same command takes the rest.
#[test]
fn a_removal_that_stops_halfway_never_brings_the_name_back() {
    let s = Server::open("routes-halfway");
    s.public();
    assert_eq!(s.add().0, 0);
    let made = s.api.changes().len();
    assert_eq!(s.moi(&["route", "remove", NAME]).0, 0);
    let changes = s.api.changes()[made..].to_vec();
    assert!(changes.len() >= 3, "{changes:#?}");
    for at in 0..changes.len() {
        let s = Server::open(&format!("routes-halfway-{at}"));
        s.public();
        assert_eq!(s.add().0, 0);
        let seen = s.watch();
        s.api.state().fail_from = Some(at);
        let (code, out) = s.moi(&["route", "remove", NAME]);
        assert_eq!(code, 2, "{at}: {out}");
        s.api.state().fail_from = None;
        let count = s.api.changes().len();
        s.keep();
        let db = s.db();
        let records = cestmoi::cloudflare::keep_records(&s.host, &s.loaded(), &db);
        let looked = cestmoi::cloudflare::keep(&s.host, &s.loaded(), &db, true);
        assert!(!s.file().contains(NAME) && !s.open_now(), "{at}: the name is served again");
        assert_eq!(seen.lock().unwrap().open, Vec::<String>::new(), "{at}");
        if !cestmoi::cloudflare::half_made(&db).is_empty() {
            let said = format!("the public name {NAME} was left halfway");
            assert!(records.problem.is_some_and(|p| p.starts_with(&said)), "{at}");
            assert!(looked.problems.iter().any(|p| p.starts_with(&said)), "{at}: {looked:?}");
            let of_it: Vec<String> =
                s.api.changes()[count..].iter().filter(|c| !c.contains("cfd_tunnel")).cloned().collect();
            assert_eq!(of_it, Vec::<String>::new(), "{at}: a piece of it was made again");
            assert_eq!(s.moi(&["route", "remove", NAME]).0, 0, "{at}");
        }
        assert!(s.api.records_of(NAME).is_empty() && s.api.state().apps.is_empty(), "{at}");
        assert!(cestmoi::cloudflare::half_made(&s.db()).is_empty(), "{at}");
    }
}

/// Cloudflare made a piece and the answer was lost, or moi was killed before it noted it: what takes the
/// name away finds the piece by its mark.
#[test]
fn a_piece_moi_never_noted_goes_with_the_name() {
    for piece in ["dns_records", "access/apps"] {
        let of_it = |request: &str| request.starts_with("POST ") && request.ends_with(piece);
        let s = Server::open(&format!("routes-unnoted-{}", piece.replace('/', "-")));
        s.public();
        assert_eq!(s.add().0, 0);
        let made = s.api.changes().into_iter().find(|c| of_it(c)).unwrap();
        // killed right after it was made
        let db = s.db();
        let mut pieces = cestmoi::cloudflare::pieces::Pieces::load(&db);
        let route = pieces.route_mut(NAME);
        if piece == "dns_records" {
            route.record = None;
        } else {
            route.app = None;
            route.open.clear();
        }
        pieces.save(&db);
        let (code, out) = s.moi(&["route", "remove", NAME]);
        assert_eq!(code, 0, "{out}");
        assert!(s.api.records_of(NAME).is_empty() && s.api.state().apps.is_empty(), "{piece}: {out}");
        // the answer lost while the name is made: the step fails, and its piece is taken back
        s.api.state().lose = Some(made);
        let (code, out) = s.add();
        assert_eq!(code, 2, "{out}");
        assert!(!out.contains("NOT undone"), "{out}");
        assert!(s.api.records_of(NAME).is_empty() && s.api.state().apps.is_empty(), "{piece}: {out}");
    }
}

/// A route of moi's for a public name moi has no record of (its database is an older one): it is said, and
/// the command it names takes it away.
#[test]
fn a_public_route_without_a_record_is_said_and_taken_away() {
    let s = Server::open("routes-unrecorded");
    s.public();
    assert_eq!(s.add().0, 0);
    let db = s.db();
    let mut book = s.book();
    book.take(NAME);
    book.save(&db);
    let mut pieces = cestmoi::cloudflare::pieces::Pieces::load(&db);
    pieces.routes.clear();
    pieces.save(&db);
    let kept = s.keep();
    let said = format!(
        "{NAME} leads to an app by a route of moi's that moi has no record of: `moi route remove {NAME}` takes it away"
    );
    assert!(kept.problems.contains(&said), "{kept:?}");
    let (code, out) = s.moi(&["route", "remove", NAME]);
    assert_eq!(code, 0, "{out}");
    assert!(!s.file().contains(NAME));
    assert!(s.keep().problems.is_empty());
}

/// The daemon's job that puts names right waits for a command that is changing them, and leaves them be
/// when it takes too long: in the middle of a removal the route is gone and its record still there.
#[test]
fn the_daemon_puts_no_name_right_while_a_command_changes_them() {
    let s = Server::open("routes-turns");
    s.keep();
    s.write(cestmoi::docker::DEFAULT_SOCKET, "", 0o660);
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), s.loaded()).unwrap();
    s.gone(&format!("{DYNAMIC}/{FILE}"));
    let mut routes = || {
        assert!(daemon.trigger("routes"));
        daemon.tick().unwrap().into_iter().find(|(name, _)| name == "routes").unwrap().1
    };
    let held = s.host.lock(Path::new(cestmoi::mcp::lock::LOCK)).unwrap().unwrap();
    s.host.write(Path::new(cestmoi::mcp::lock::WHO), b"moi route remove, at the terminal", 0o600).unwrap();
    let ran = routes();
    assert!(ran.message.contains("not this time: another change is running (`moi route remove"), "{ran:?}");
    assert!(!s.host.exists(Path::new(&format!("{DYNAMIC}/{FILE}"))));
    drop(held);
    let ran = routes();
    assert!(!ran.message.contains("not this time"), "{ran:?}");
    assert!(s.file().contains("outline.home"));
}

/// What moi says when a name is answered by the route of a tool that deploys apps (here a route to a
/// Swarm service that dokploy deploys: it runs in the Swarm, mounting the Docker socket).
const LEFT_TO_THE_TOOL: &str = "maps.example.com is answered by a route of dokploy, which runs in the Swarm with the Docker socket (/etc/dokploy/traefik/dynamic/compass-ui-a5b6.yml), and moi takes nothing off another tool: nothing was changed. Take the domain off the app in that tool, or give this app another name with `moi route add --name`";

/// The tool's route for its app compass-ui-a5b6 (a Swarm service), as such a tool writes it.
pub(crate) fn tool_route(s: &FixtureHost) {
    s.write(
        Path::new("/etc/dokploy/traefik/dynamic/compass-ui-a5b6.yml"),
        "http:\n  routers:\n    compass-ui-a5b6-router-websecure-7:\n      rule: Host(`maps.example.com`)\n      service: compass-ui-a5b6-service-7\n      entryPoints:\n        - websecure\n  services:\n    compass-ui-a5b6-service-7:\n      loadBalancer:\n        servers:\n          - url: http://compass-ui-a5b6:8080\n        passHostHeader: true\n".as_bytes(),
        0o644,
    )
    .unwrap();
}

/// moi takes no domain off another tool's apps. On a name another tool's route answers, `moi route
/// add` says which route and which tool, and at a terminal shows the steps to take in that tool; it
/// makes nothing until the name is free, and goes on once it is.
#[test]
fn a_name_another_tools_route_answers_is_left_to_it_with_the_steps_and_taken_once_it_is_free() {
    let add = ["route", "add", "compass-ui-a5b6", "--name", "maps", "--port", "8080", "--email", EMAIL, "--yes"];
    // without a terminal: refused, and nothing made
    let s = Server::open("routes-public-tool-refused");
    s.public();
    tool_route(&s.fixture);
    let (code, out) = s.moi(&add);
    assert_eq!((code, out.as_str()), (2, LEFT_TO_THE_TOOL));
    assert!(!s.file().contains("maps.example.com"));
    assert_eq!(s.api.changes(), Vec::<String>::new());
    // at a terminal: the steps, and `later` makes nothing
    let s = Server::open("routes-public-tool-later");
    s.public();
    tool_route(&s.fixture);
    s.fixture.answer("later");
    let (code, out) = s.moi(&add);
    assert_eq!((code, out.as_str()), (2, LEFT_TO_THE_TOOL));
    let asked: Vec<String> =
        s.fixture.asked().iter().map(|q| q.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    assert_eq!(asked.len(), 1, "{asked:?}");
    assert!(asked[0].contains("maps.example.com, answered by another tool"), "{asked:?}");
    assert!(asked[0].contains("Take maps.example.com off it"), "{asked:?}");
    assert!(asked[0].ends_with("Enter when it is done, or type later:"), "{asked:?}");
    assert!(!asked[0].to_lowercase().contains("dokploy's"), "no tool is named from moi's code: {asked:?}");
    assert!(!s.file().contains("maps.example.com"));
    assert_eq!(s.api.changes(), Vec::<String>::new());
    // Enter once the user took the domain off in the tool: the name is free, and moi goes on
    let s = Server::open("routes-public-tool-freed");
    s.public();
    tool_route(&s.fixture);
    let host = Arc::clone(&s.host);
    s.fixture.answer_then("", move || {
        host.remove_file(Path::new("/etc/dokploy/traefik/dynamic/compass-ui-a5b6.yml")).unwrap();
    });
    let (code, out) = s.moi(&add);
    assert_eq!(code, 0, "{out}");
    assert!(s.file().contains("maps.example.com"), "moi's route answers it now");
}

#[test]
fn a_name_that_is_taken_is_refused_or_asked_about() {
    let s = Server::open("routes-public-taken");
    s.public();
    // a name another tool's route answers is that tool's
    tool_route(&s.fixture);
    let (code, out) =
        s.moi(&["route", "add", "compass-ui-a5b6", "--name", "maps", "--port", "8080", "--email", EMAIL, "--yes"]);
    assert_eq!((code, out.as_str()), (2, LEFT_TO_THE_TOOL));
    // a name with a record for something else: said what it is, and refused
    s.api.add(json!({ "type": "A", "name": NAME, "content": "203.0.113.7", "proxied": false, "ttl": 300 }));
    let (code, out) = s.add_at_a_terminal(&[]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("the DNS record A media-requests.example.com → 203.0.113.7"), "{out}");
    assert_eq!(s.api.changes(), Vec::<String>::new());
    assert_eq!(s.fixture.asked(), Vec::<String>::new(), "a record for something else is not asked about");
    // a name a label serves in the proxy: asked, and `--yes` is no answer
    let media = ["route", "add", "jellyfin", "--name", "media", "--who", "anyone", "--video", "public"];
    let (code, out) = s.moi(&[&media[..], &["--yes"]].concat());
    assert_eq!(code, 2, "{out}");
    assert!(
        out.starts_with("media.example.com is answered in the reverse proxy by a route moi did not make (media.example.com → container jellyfin (label of jellyfin)), and nothing was changed:"),
        "{out}"
    );
    assert!(!s.file().contains("media.example.com"));
    let values = ["--port", "8096", "--health", "/health", "--block", "none", "--only", "none"];
    s.fixture.answer("n");
    let (code, out) = s.moi(&[&media[..], &values[..]].concat());
    assert_eq!((code, s.file().contains("media.example.com")), (0, false), "{out}");
    s.fixture.answer("y");
    s.fixture.answer("y");
    let (code, out) = s.moi(&[&media[..], &values[..]].concat());
    assert_eq!(code, 0, "{out}");
    // the label stays as it is, and moi's router comes before it
    assert!(s.file().contains("Host(`media.example.com`)") && s.file().contains("priority: '50000'"), "{}", s.file());
}

#[test]
fn an_app_that_serves_video_gets_a_public_name_only_after_cloudflares_terms_were_said() {
    let s = Server::open("routes-public-video");
    s.public();
    s.gone("/etc/dokploy/traefik/dynamic/bookorbit.yml");
    let said = "BookOrbit serves video or other large files. Cloudflare's terms let plans below Enterprise serve those through its network only from its own paid services for them (Stream, Images, R2), and an account that streams through a tunnel can be limited or closed.\n";
    // nobody to ask: home only
    let (code, out) = s.moi(&["route", "add", "bookorbit", "--name", "books", "--who", "anyone", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(
        out,
        format!(
            "{said}BookOrbit stays at home only: no public name was made (`--video public` makes one all the same)\n"
        )
    );
    assert_eq!(s.api.changes(), Vec::<String>::new());
    // asked once, with home only as the other answer
    let values = ["--port", "3000", "--health", "/api/v1/health", "--block", "none", "--only", "none"];
    let add = ["route", "add", "bookorbit", "--name", "books", "--who", "anyone"];
    s.fixture.answer("home");
    let (code, out) = s.moi(&[&add[..], &values[..]].concat());
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    assert!(asked[0].contains("A public name for BookOrbit, which serves video\n"), "{asked:#?}");
    assert!(
        asked[0].contains("Cloudflare's terms")
            && asked[0].contains("  1. Home only                   BookOrbit is reached only at home: no public name is made, and nothing changes (Enter)\n  2. Public name all the same    BookOrbit gets a public name through Cloudflare, at your own risk\n"),
        "{asked:#?}"
    );
    assert_eq!(s.api.changes(), Vec::<String>::new());
    let (code, out) = s.moi(&[&add[..], &["--video", "public", "--yes"]].concat());
    assert_eq!(code, 0, "{out}");
    assert!(s.file().contains("Host(`books.example.com`)"), "{out}");
}

/// The status page's public name (ARCHITECTURE.md § Alerts): the route `moi init` makes, and the
/// command it names when that failed.
#[test]
fn the_status_pages_name_lets_the_page_through_and_nothing_else_of_kuma() {
    let s = Server::open("routes-public-status");
    s.public();
    s.gone("/etc/dokploy/traefik/dynamic/uptime-kuma.yml");
    let only = cestmoi::monitors::page::paths().join(" ");
    assert!(
        only.starts_with("/ /assets ") && only.ends_with(" /api/status-page/moi /api/status-page/heartbeat/moi"),
        "{only}"
    );
    let add = ["route", "add", "uptime-kuma", "--name", "status", "--who", "anyone", "--health", "/api/entry-page"];
    let (code, out) = s.moi(&[&add[..], &["--only", &only, "--yes"]].concat());
    assert_eq!(code, 0, "{out}");
    let file = s.file();
    // the first page is the empty alternative: `/` and nothing below it but what is named
    let rule = "Host(`status.example.com`) && PathRegexp(`^/+(|assets|icon\\.svg|favicon\\.ico|apple-touch-icon\\.png|icon-192x192\\.png|icon-512x512\\.png|api/entry-page|api/status-page/moi|api/status-page/heartbeat/moi)(/|$)`)";
    assert!(file.contains(rule), "{file}");
    let entry = s.book().entry("status.example.com").cloned().unwrap();
    assert_eq!((entry.who, entry.only.join(" ")), (routes::Who::Anyone, only));
    // a list of paths that are refused cannot name the first page: that would refuse everything
    let (code, out) = s.moi(&["route", "edit", "status.example.com", "--only", "none", "--block", "/", "--yes"]);
    assert_ne!(code, 0, "{out}");
}

#[test]
fn a_public_name_is_edited_and_renamed() {
    let s = Server::open("routes-public-edit");
    s.public();
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    // open to anyone from now on: the applications go, after the rest stands
    let (code, out) = s.moi(&["route", "edit", NAME, "--who", "anyone", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.api.state().apps.len(), 0, "{out}");
    assert_eq!(s.book().entry(NAME).unwrap().who, routes::Who::Anyone);
    // back behind the sign-in, with a path left open and one blocked
    let (code, out) = s.moi(&[
        "route",
        "edit",
        NAME,
        "--who",
        "me",
        "--public",
        "/api/v1/auth/",
        "--block",
        "/api/v1/settings/",
        "--yes",
    ]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("open to everybody, with no sign-in in front and no line in Cloudflare Access's log"),
        "{out}"
    );
    let names: Vec<String> = s.api.state().apps.iter().map(|a| a["name"].as_str().unwrap().to_string()).collect();
    assert_eq!(names, ["media-requests.example.com (moi)", "Seerr Healthcheck (moi)", "Seerr API (moi)"]);
    let (_, list) = s.moi(&["route", "list"]);
    assert!(list.contains("  https://media-requests.example.com/api/v1/auth/\n"), "{list}");
    assert!(s.file().contains("/api/v1/settings/"), "{}", s.file());
    // a new name is a new route: made first, then the old one goes
    let seen = s.watch();
    let (code, out) = s.moi(&["route", "edit", NAME, "--name", "requests", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(seen.lock().unwrap().open, Vec::<String>::new());
    assert!(s.api.records_of(NAME).is_empty() && s.api.records_of("requests.example.com").len() == 1, "{out}");
    assert!(s.book().entry(NAME).is_none() && s.book().entry("requests.example.com").is_some());
    assert!(!s.file().contains(NAME) && s.file().contains("Host(`requests.example.com`)"));
    // a public name is not switched off
    assert_eq!(s.moi(&["route", "edit", "requests.example.com", "--off"]).0, 2);
}

/// The public names a homelab has today, made one by one on the fixture server (invented names in an
/// invented domain): `route add` for each, then what `route list` shows and what stands at Cloudflare.
#[test]
fn todays_public_names_are_made_again_by_route_add() {
    let s = Server::open("routes-public-repro");
    s.public();
    s.api.state().two_on_a_domain = true;
    // the user took these domains off their Dokploy applications first: a name Dokploy serves is refused
    for app in ["bookorbit", "database"] {
        s.gone(&format!("{DYNAMIC}/{app}.yml"));
    }
    s.keep();
    let seven = "/auth/v1/,/rest/v1/,/graphql/v1/,/realtime/v1/,/storage/v1/,/functions/v1/,/analytics/v1/";
    let only = "/status/,/assets/,/api/status-page/,/upload/,/icon.svg";
    // (container, the flags, what the user answers at the terminal)
    #[rustfmt::skip]
    let apps: [(&str, &[&str], &[&str]); 9] = [
        // served by a label today: moi's route answers in its place after a yes
        ("jellyfin", &["--name", "media", "--who", "anyone", "--port", "8096", "--health", "/health", "--video", "public"], &["y", "y"]),
        ("seerr", &["--name", "media-requests", "--who", "anyone", "--port", "5055", "--health", "/api/v1/status"], &["y"]),
        ("outline", &["--name", "notes", "--who", "anyone", "--port", "3000", "--health", "/_health"], &["y", "y"]),
        ("bookorbit", &["--name", "books", "--who", "anyone", "--port", "3000", "--health", "/api/v1/health", "--video", "public"], &["y"]),
        ("uptime-kuma", &["--name", "status", "--who", "anyone", "--port", "3001", "--health", "/api/status-page/heartbeat/main", "--only", only], &["y"]),
        ("supabase-envoy", &["--name", "database", "--who", "me", "--email", EMAIL, "--port", "8000", "--health", "/storage/v1/status", "--public", seven, "--block", "/pg/"], &["y"]),
        ("dokploy", &["--name", "deploy", "--who", "me", "--port", "3000", "--health", "/api/trpc/settings.health", "--public", "none"], &["y"]),
        ("dozzle", &["--name", "logs", "--who", "me", "--port", "8080", "--health", "/healthcheck", "--public", "none"], &["y"]),
        ("glances", &["--name", "metrics", "--who", "me", "--port", "61208", "--health", "/api/4/status", "--public", "none"], &["y"]),
    ];
    // a name behind the sign-in is watched through all of it
    let seen = s.watch_name("database.example.com");
    for (container, flags, answers) in apps {
        let mut args = vec!["route", "add", container];
        args.extend(flags);
        for flag in ["--block", "--only"] {
            if !args.contains(&flag) {
                args.extend([flag, "none"]);
            }
        }
        for answer in answers {
            s.fixture.answer(answer);
        }
        let asked_before = s.fixture.asked().len();
        let (code, out) = s.moi(&args);
        assert_eq!(code, 0, "{container}: {out}\n{:#?}", s.fixture.asked());
        assert_eq!(s.fixture.asked().len() - asked_before, answers.len(), "{container}: {:#?}", s.fixture.asked());
        assert!(out.contains(" is made. `moi route test ") && out.contains("    - route "), "{container}: {out}");
        let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
        assert!(flat.contains(", over HTTPS only"), "{container}: {out}");
    }
    // DevRex and the editor run on the server itself, behind devbox's gateway: what `moi devbox up` adds
    let loaded = s.loaded();
    let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
    let db = s.db();
    let cx = routes::Cx { host: &s.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(s.host.clone());
    for (name, app, health, open) in [
        ("dev.example.com", "DevRex", "/api/v1/health", cestmoi::devbox::OPEN),
        ("code.example.com", "devbox", "/__devbox/health", "none"),
    ] {
        let asked = routes::public::Asked {
            name: Some(name.to_string()),
            on_host: Some((8080, app.to_string())),
            who: Some(routes::Who::Me),
            health: Some(health.to_string()),
            open: Some(open.to_string()),
            yes: true,
            ..routes::public::Asked::default()
        };
        let plan = match routes::public::plan(&cx, &docker, &asked).unwrap() {
            routes::public::Planned::Go(plan) => plan,
            routes::public::Planned::Stop(why, _) => panic!("{name}: {why}"),
        };
        routes::public::apply(&cx, &routes::open(&cx, &docker, false).unwrap(), &plan).unwrap();
    }
    assert_eq!(seen.lock().unwrap().open, Vec::<String>::new());
    // what `moi devbox up` changed is its own run's to show
    assert!(!s.host.changes().take().is_empty());

    let (code, list) = s.moi(&["route", "list"]);
    assert_eq!(code, 0, "{list}");
    common::assert_golden(&golden("list-public.txt"), &list);
    let (_, json) = s.moi(&["--json", "route", "list"]);
    common::assert_golden(&golden("list-public.json"), &json);
    let made = serde_json::to_string_pretty(&s.api.everything()).unwrap();
    common::assert_golden(&golden("cloudflare.json"), &format!("{made}\n"));
    common::assert_golden(&golden("traefik.yml"), &s.file());
    // every name is tested by a monitor from outside, as a visitor asks it
    let wanted = cestmoi::monitors::desired(s.host.as_ref(), &loaded.config, &docker, &db);
    let rows: Vec<String> = wanted
        .rows
        .iter()
        .filter(|d| d.owner.starts_with("route:"))
        .map(|d| {
            let url = d.url.clone().unwrap_or_default();
            format!("{} {:?} {url} every {} s, {} retries, {:?}", d.name, d.kind, d.interval, d.retries, d.web)
        })
        .collect();
    common::assert_golden(&golden("monitors.txt"), &format!("{}\n", rows.join("\n")));
}

/// Cloudflare's edge for a name: the sign-in in front of everything but the open paths, when there is
/// an application.
fn played_edge(behind_access: bool, open: &'static str) -> HttpHandler {
    Arc::new(move |_, raw| {
        let (_, path) = asked_for(raw);
        // what gets through answers as the app does: Outline's health path says "OK", the keyword its
        // monitor looks for (`moi route test` checks it)
        let (status, more, body) = if behind_access && path != open {
            (302, "Location: https://FAKEteam.cloudflareaccess.com/cdn-cgi/access/login/x\r\n", "")
        } else {
            (200, "", "OK")
        };
        format!(
            "HTTP/1.1 {status} X\r\nCF-RAY: FAKEray-AMS\r\n{more}Content-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    })
}

#[test]
fn route_test_follows_a_name_from_outside_to_its_container_and_says_where_it_stops() {
    let s = Server::open("routes-test");
    s.public();
    s.keep();
    // a name whose record does not resolve yet stops at DNS
    assert_eq!(s.add().0, 0);
    let (code, out) = s.moi(&["route", "test", "media-requests"]);
    assert_eq!(code, 1, "{out}");
    common::assert_golden(&golden("test-stops-at-dns.txt"), &out);
    // one that is whole
    for answer in ["y", "y"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&[
        "route", "add", "outline", "--name", "notes", "--who", "me", "--port", "3000", "--health", "/_health",
        "--public", "none", "--block", "none", "--only", "none",
    ]);
    assert_eq!(code, 0, "{out}");
    s.fixture.set_http_at("notes.example.com:443", played_edge(true, "/_health"));
    let (code, out) = s.moi(&["route", "test", "notes.example.com"]);
    assert_eq!(code, 0, "{out}");
    common::assert_golden(&golden("test-whole.txt"), &out);
    let (code, json) = s.moi(&["--json", "route", "test", "notes.example.com"]);
    assert_eq!(code, 0, "{json}");
    common::assert_golden(&golden("test-whole.json"), &json);
    // the application is gone at Cloudflare: the name answers without a sign-in, and that is where it stops
    s.fixture.set_http_at("notes.example.com:443", played_edge(false, ""));
    let (code, out) = s.moi(&["route", "test", "notes.example.com"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("  ✗ Access     notes.example.com answers without a sign-in (HTTP 200)"), "{out}");
    assert!(out.ends_with("notes.example.com stops at: Access\n"), "{out}");
    // Cloudflare has no connection to the tunnel: moi looks whether its connector runs, and says what to do
    let no_tunnel: HttpHandler = Arc::new(|_, _| {
        b"HTTP/1.1 530 X\r\nCF-RAY: FAKEray-AMS\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
    });
    s.fixture.set_http_at("notes.example.com:443", no_tunnel);
    s.fixture.add_command("systemctl is-active --quiet moi-tunnel.service", 3, "");
    let (code, out) = s.moi(&["route", "test", "notes.example.com"]);
    assert_eq!(code, 1, "{out}");
    assert!(out.contains("moi-tunnel.service does not run. `moi ssh up` starts it again"), "{out}");
    // a name on the LAN has two stages
    let (code, out) = s.moi(&["route", "test", "bazarr.home"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("proxy") && out.contains("container") && !out.contains("DNS"), "{out}");
    assert_eq!(s.moi(&["route", "test", "nothing.home"]).0, 2);
    // a name another tool made is followed too: its address, what answers there, and its container
    s.fixture.set_http_at("compass.example.com:443", Arc::new(|_, _| answer(200, "a page")));
    let (_, out) = s.moi(&["route", "test", "compass.example.com"]);
    assert!(out.contains("  ✓ DNS        compass.example.com is "), "{out}");
    assert!(out.contains("  ✓ answer     it answers HTTP 200"), "{out}");
}

#[test]
fn the_screen_counts_moi_s_names_and_names_the_one_that_does_not_work() {
    let s = Server::open("routes-screen");
    s.public();
    s.keep();
    s.fixture.advance(std::time::Duration::from_secs(60));
    assert_eq!(s.add().0, 0);
    let loaded = s.loaded();
    let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
    let facts = |s: &Server| cestmoi::screen::gather(&s.host, &loaded.config, &state, &s.db(), &loaded.masker);
    let before = facts(&s);
    let sites = before.services.iter().find(|line| line.name == "sites").unwrap();
    assert_eq!(sites.says, "13 at home, 1 public", "{sites:?}");
    let lately: Vec<&str> = before.lately.iter().map(|e| e.what.as_str()).collect();
    assert_eq!(lately[..2], ["media-requests.example.com answers now", "13 names answer now"], "{lately:?}");
    assert!(!before.problems.iter().any(|p| p.command.starts_with("moi route")), "{:?}", before.problems);
    // Traefik stops taking moi's file: the look says so, and the screen reads what the look left
    s.frozen.store(true, Ordering::SeqCst);
    s.moi(&["route", "edit", "bazarr", "--name", "subtitles"]);
    let after = facts(&s);
    let problem = after.problems.iter().find(|p| p.command == "moi route test subtitles.home");
    assert!(problem.is_some_and(|p| p.what.starts_with("subtitles.home: ")), "{:?}", after.problems);
    // bazarr.home stays until subtitles.home works: the old name and the new one that does not work yet
    let sites = after.services.iter().find(|line| line.name == "sites").unwrap();
    assert_eq!(sites.says, "14 at home, 1 public, 1 not working", "{sites:?}");
}

#[test]
fn nginx_proxy_manager_s_login_is_asked_once_tried_and_stored_as_a_secret() {
    const NPM: &str = "aaaa1111bbbb2222cccc3333dddd4444eeee5555ffff6666aaaa7777bbbb8888";
    let s = Server::open("routes-npm-login");
    // a server whose only proxy is Nginx Proxy Manager, its page on port 8181
    let list = json!([{ "Id": NPM, "Names": ["/npm"], "Image": "jc21/nginx-proxy-manager:2.17.1", "State": "running", "Labels": {} }]);
    s.fixture.set_docker("/containers/json", &list.to_string());
    let port = |host: &str| json!([{ "HostIp": "0.0.0.0", "HostPort": host }]);
    let inspect = json!({
        "Id": NPM, "Name": "/npm", "State": { "Running": true, "StartedAt": "2026-11-01T00:00:00Z" },
        "Config": { "Image": "jc21/nginx-proxy-manager:2.17.1", "Labels": {} },
        "HostConfig": { "NetworkMode": "homelab" },
        "NetworkSettings": {
            "Ports": { "80/tcp": port("80"), "81/tcp": port("8181"), "443/tcp": port("443") },
            "Networks": { "homelab": { "Gateway": "172.19.0.1", "IPAddress": "172.19.0.77" } }
        }
    });
    s.fixture.set_docker(&format!("/containers/{NPM}/json"), &inspect.to_string());
    let logins = Arc::new(Mutex::new(Vec::new()));
    let tried = logins.clone();
    s.fixture.set_http_at(
        "127.0.0.1:8181",
        Arc::new(move |_, raw| {
            let text = String::from_utf8_lossy(raw).into_owned();
            let json = |status: u16, body: &str| {
                format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
            };
            if text.starts_with("POST /api/tokens") {
                let body: Value = serde_json::from_str(text.split_once("\r\n\r\n").unwrap().1).unwrap();
                tried.lock().unwrap().push(body["identity"].as_str().unwrap().to_string());
                return if body["secret"] == "FAKE-npm-password" {
                    json(200, r#"{"token":"FAKE-token","expires":"2030-01-01T00:00:00.000Z"}"#)
                } else {
                    json(400, r#"{"error":{"code":400,"message":"Invalid email or password"}}"#)
                };
            }
            json(200, "[]")
        }),
    );
    // nobody to ask: said, and where it is asked
    let (code, out) = s.moi(&["route", "list"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains(
            "Nginx Proxy Manager runs here, and moi has no login for it. Nothing was changed: `moi route list` at a terminal on this server asks for a login and shows how to make one"
        ),
        "{out}"
    );
    // at a terminal: the user, then the password until it works
    for answer in ["moi@example.com", "FAKE-wrong", "FAKE-npm-password"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&["route", "list"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.fixture.asked_secret().len(), 2, "{:#?}", s.fixture.asked());
    assert!(s.fixture.asked()[0].contains("Click Users at the top, then Add User."), "{:#?}", s.fixture.asked());
    assert!(s.read("/etc/moi/secrets.toml").contains("nginx_proxy_manager_password = \"FAKE-npm-password\""));
    let config = s.read("/etc/moi/moi.toml");
    assert!(
        config.contains("npm_user = \"moi@example.com\"\nnpm_password = \"secret:nginx_proxy_manager_password\"\n"),
        "{config}"
    );
    assert!(!out.contains("FAKE-npm-password"));
    // never asked again
    let asked = s.fixture.asked().len();
    assert_eq!(s.moi(&["route", "list"]).0, 0);
    assert_eq!(s.fixture.asked().len(), asked);
    assert!(logins.lock().unwrap().iter().all(|user| user == "moi@example.com"));
}

// ------------------------------------------------------------------------------------------------ Homepage's cards

const SERVICES: &str = "/opt/services/homepage/config/services.yaml";

impl Server {
    /// The user said yes to Homepage.
    fn with_homepage(&self) {
        let config = self.read("/etc/moi/moi.toml");
        self.write("/etc/moi/moi.toml", &format!("{config}\n[homepage]\nenabled = true\n"), 0o644);
    }

    /// The daemon's look at the cards, which follows its look at the names.
    fn cards(&self) -> cestmoi::homepage::cards::Synced {
        let loaded = self.loaded();
        let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
        let db = self.db();
        let cx = routes::Cx { host: &self.host, loaded: &loaded, state: &state, db: &db };
        cestmoi::homepage::cards::keep(&cx, &Docker::new(self.host.clone())).expect("Homepage is on")
    }
}

#[test]
fn every_name_at_home_gets_a_card_and_route_edit_says_which_app_gets_none() {
    let s = Server::open("routes-homepage-cards");
    s.with_homepage();
    let owners = s.read(SERVICES);
    let kept = s.keep();
    let synced = s.cards();
    assert_eq!(synced.problem, None);
    // one for every name moi keeps, but not for Homepage itself; what the user wrote stands as it stood
    let home = s.book().names.iter().filter(|e| !e.public).count();
    assert_eq!((synced.cards, synced.added.len(), kept.names), (home - 1, home - 1, home), "{synced:?}");
    let text = s.read(SERVICES);
    assert!(text.starts_with(&owners), "{text}");
    assert!(
        text.contains(
            "    - Sonarr:\n        icon: sonarr.png\n        href: http://sonarr.home\n        container: sonarr\n"
        ),
        "{text}"
    );
    assert!(!text.contains("container: homepage\n"), "{text}");
    // Supabase's gateway carries Supabase's name, and its card
    assert!(text.contains("    - Supabase:\n        icon: supabase.png\n        href: http://supabase.home\n        container: supabase-envoy\n"), "{text}");

    // show on Homepage: no
    let (code, out) = s.moi(&["route", "edit", "sonarr", "--homepage", "no"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("sonarr.home is not to be shown on Homepage: moi takes its card away now and makes none again (`moi route edit sonarr.home --homepage yes` brings it back)\n"), "{out}");
    assert!(card_changed(&out, "sonarr.home", "→ gone"), "{out}");
    assert!(!s.read(SERVICES).contains("sonarr"));
    // the name itself stays, and the card does not come back
    assert!(s.file().contains("Host(`sonarr.home`)"));
    s.keep();
    assert_eq!(s.cards().summary(), None);
    // and yes again
    let (_, out) = s.moi(&["route", "edit", "sonarr.home", "--homepage", "yes"]);
    assert!(card_changed(&out, "sonarr.home", "had no card opening http://sonarr.home → a card"), "{out}");
    assert!(s.read(SERVICES).contains("container: sonarr\n"));

    // a name that is switched off loses its card with it, at once
    let (_, out) = s.moi(&["route", "edit", "radarr", "--off"]);
    assert!(card_changed(&out, "radarr.home", "→ gone"), "{out}");
    // a renamed one keeps its card, where it is, with the new address
    let (_, out) = s.moi(&["route", "edit", "bazarr", "--name", "subtitles"]);
    assert!(card_changed(&out, "subtitles.home", "subtitles.home"), "{out}");
    assert!(s.read(SERVICES).contains(
        "    - Bazarr:\n        icon: bazarr.png\n        href: http://subtitles.home\n        container: bazarr\n"
    ));
}

/// The apps atlas's Swarm runs besides dokploy, and dokploy's database.
const SWARM_APPS: [&str; 5] =
    ["compass-ui-a5b6", "dokploy-beacon-c7d8", "dokploy-postgres", "shelfmark-app-p9q1", "stencil-planner-x7k2"];

/// A container with a web page gets a name at home and a Homepage card, and the containers it manages
/// are its own. On atlas dokploy runs as a Swarm task with the Docker socket and /etc/dokploy: a
/// deployer. With the name free (its own route file gone), dokploy gets dokploy.home and a card by the
/// daemon's look alone, with no command of the user's; the services it deploys, its database included,
/// get neither.
#[test]
fn a_deployer_in_the_swarm_gets_its_name_and_card_and_what_it_deploys_gets_none() {
    let s = Server::open("routes-deployer-named");
    s.with_homepage();
    s.gone(&format!("{DYNAMIC}/dokploy.yml"));
    s.keep();
    let file = s.file();
    assert!(file.contains("Host(`dokploy.home`)"), "{file}");
    let book = s.book();
    let dokploy = book.names.iter().find(|e| e.name == "dokploy.home").expect("dokploy's name");
    assert!(dokploy.task, "{dokploy:?}");
    // no command of the user's made it
    let chosen = |c: &str| book.on.iter().any(|o| o.starts_with(c)) || book.labels.keys().any(|k| k.starts_with(c));
    assert!(!chosen("dokploy"), "{book:?}");
    for app in SWARM_APPS {
        assert!(!file.contains(&format!("Host(`{app}")), "{app}: {file}");
        assert!(!book.names.iter().any(|e| e.container.starts_with(app)), "{app}");
    }
    let synced = s.cards();
    assert_eq!(synced.problem, None);
    let text = s.read(SERVICES);
    assert!(text.contains("href: http://dokploy.home\n"), "{text}");
    for app in SWARM_APPS {
        assert!(!text.contains(app), "{app}: {text}");
    }
}

/// A task of atlas's Swarm as the fake engine inspects it, changed by `edit`.
fn edit_task(s: &Server, task: &str, edit: impl FnOnce(&mut Value)) {
    let id = s.id_of(task);
    let file = common::fixture_dir("atlas").join("docker/containers").join(&id).join("json.json");
    let mut inspected: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    edit(&mut inspected);
    s.fixture.set_docker(&format!("/containers/{id}/json"), &inspected.to_string());
    s.fixture.set_docker(&format!("/containers/{task}/json"), &inspected.to_string());
}

/// Atlas with no deployer in its Swarm: dokploy's task mounts no Docker socket, so nothing there
/// deploys the other services, and they are the user's (`docker stack deploy` by hand). compass-ui's
/// task says its page is on port 8080, where it answers, and is on the shared network too.
fn without_a_deployer(s: &Server) {
    edit_task(s, "dokploy.1.95aca2b6ec54770bef3e7fc04", |c| {
        c["Mounts"].as_array_mut().unwrap().retain(|m| m["Source"] != "/var/run/docker.sock");
    });
    edit_task(s, "compass-ui-a5b6.1.92a3925352edf88002c619712", |c| {
        c["Config"]["ExposedPorts"] = json!({ "8080/tcp": {} });
        c["NetworkSettings"]["Networks"]["homelab"] = json!({ "IPAddress": "172.19.0.250" });
    });
    for at in ["10.0.0.53:8080", "172.19.0.250:8080"] {
        s.fixture.set_http_at(at, Arc::new(|_, _| answer(200, "<html>compass</html>")));
    }
}

/// With no deployer in the Swarm, every Swarm service is the user's and treated like any container:
/// each with a web page gets a name at home keyed by its service (never by its task, whose name
/// changes with every update), and a card; a database gets none.
#[test]
fn a_swarm_with_no_deployer_is_the_owners_and_each_service_with_a_page_gets_a_name_and_a_card() {
    let s = Server::open("routes-swarm-no-deployer");
    s.with_homepage();
    without_a_deployer(&s);
    let docker = Docker::new(s.host.clone());
    let containers = docker.containers_inspect().unwrap();
    assert!(cestmoi::deployers::Deployers::of(&containers).tools.is_empty());
    s.keep();
    let (_, list) = s.moi(&["route", "list", "--all"]);
    assert!(!list.contains("left to it"), "{list}");
    let book = s.book();
    let named: Vec<&routes::Entry> = book.names.iter().filter(|e| e.task).collect();
    assert!(!named.is_empty(), "{list}");
    let file = s.file();
    let synced = s.cards();
    assert_eq!(synced.problem, None);
    let text = s.read(SERVICES);
    for entry in &named {
        // keyed by the service: `<service>.home`, never the task's name
        let service = entry.name.trim_end_matches(".home");
        assert!(!entry.name.contains(".1."), "{entry:?}");
        assert!(
            containers.iter().any(|c| c["Config"]["Labels"]["com.docker.swarm.service.name"] == service),
            "{entry:?}"
        );
        assert!(file.contains(&format!("Host(`{}`)", entry.name)), "{file}");
        assert!(text.contains(&format!("href: http://{}\n", entry.name)), "{text}");
    }
    assert!(named.iter().any(|e| e.name == "compass-ui-a5b6.home"), "{list}");
    // a database has no page: no name, no card
    assert!(!book.names.iter().any(|e| e.container.starts_with("dokploy-postgres")), "{list}");
}

/// Whether the summary at the end of `out` has a change of the card `name` whose line holds `holds`
/// (the summary's lines are wrapped: each change is joined back into one).
fn card_changed(out: &str, name: &str, holds: &str) -> bool {
    let mut changes: Vec<String> = Vec::new();
    for line in out.lines() {
        if let Some(first) = line.strip_prefix("    - ") {
            changes.push(first.to_string());
        } else if let (Some(rest), Some(last)) = (line.strip_prefix("      "), changes.last_mut()) {
            last.push(' ');
            last.push_str(rest.trim());
        }
    }
    changes.iter().any(|c| c.starts_with(&format!("card {name}: ")) && c.contains(holds))
}

#[test]
fn devrex_and_the_editor_have_a_card_each_that_asks_the_gateway_and_goes_with_the_name() {
    let s = Server::open("routes-homepage-devbox");
    s.with_homepage();
    s.keep();
    s.cards();
    let before = s.read(SERVICES);
    // devbox is set up here, its gateway on port 8080 of the server
    s.write("/etc/devbox/devbox.toml", "[gateway]\nlisten = \"0.0.0.0:8080\"\n", 0o644);
    let with = |s: &Server, f: &dyn Fn(&routes::Cx<'_>, &Docker)| {
        let loaded = s.loaded();
        let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
        let db = s.db();
        let cx = routes::Cx { host: &s.host, loaded: &loaded, state: &state, db: &db };
        f(&cx, &Docker::new(s.host.clone()));
    };
    // what `moi devbox up` does: the house's names for the two, then the look at the cards
    use cestmoi::house::Gateway;
    with(&s, &|cx, docker| {
        cestmoi::house::gateway_put(cx, docker, Gateway::Dev, "dev.example.com").unwrap();
        cestmoi::house::gateway_put(cx, docker, Gateway::Code, "code.example.com").unwrap();
    });
    assert_eq!(s.cards().added, ["dev.home", "code.home"]);
    let text = s.read(SERVICES);
    let card = text.split("    - DevRex:\n").nth(1).expect("DevRex's card");
    let lines: Vec<&str> = card.lines().map(str::trim).collect();
    assert_eq!(lines[..2], ["icon: mdi-robot", "href: http://dev.home"], "{card}");
    assert!(lines[2].ends_with(":8080/__devbox/health"), "{card}");
    let card = text.split("    - devbox:\n").nth(1).expect("the editor's card");
    let lines: Vec<&str> = card.lines().map(str::trim).collect();
    assert_eq!(lines[..2], ["icon: vscode.png", "href: http://code.home"], "{card}");
    // asked where the gateway listens on this server: not through Cloudflare, and never the VM
    let monitor = lines[2].strip_prefix("siteMonitor: http://").expect("a site to ask");
    assert!(monitor.ends_with(":8080/__devbox/health") && !monitor.contains("example.com"), "{monitor}");
    assert!(!card.contains("container:"), "{card}");
    // the daemon's looks keep it, and write nothing more
    s.keep();
    assert_eq!(s.cards().summary(), None);

    // show on Homepage: no, for the editor too, by its name or its first part
    let (_, out) = s.moi(&["route", "edit", "code.home", "--homepage", "no"]);
    assert!(card_changed(&out, "code.home", "→ gone"), "{out}");
    s.keep();
    assert_eq!(s.cards().summary(), None, "and it does not come back");
    let (_, out) = s.moi(&["route", "edit", "code", "--homepage", "yes"]);
    assert!(card_changed(&out, "code.home", "had no card opening http://code.home → a card"), "{out}");

    // what `moi devbox down` does: the name goes, and the card with it; nothing else changed
    with(&s, &|cx, docker| {
        for which in Gateway::BOTH {
            cestmoi::house::gateway_remove(cx, docker, which);
        }
    });
    let mut removed = s.cards().removed;
    removed.sort();
    assert_eq!(removed, ["code.home", "dev.home"]);
    assert_eq!(s.read(SERVICES), before);
}

#[test]
fn moi_s_own_beszel_hub_gets_a_name_at_home_and_a_card_though_it_publishes_no_port() {
    const BESZEL: &str = "beef1111beef2222beef3333beef4444beef5555beef6666beef7777beef8888";
    let s = Server::open("routes-homepage-beszel");
    s.with_homepage();
    // the hub as moi installs it (beszel::install::compose): on the shared network, no port published
    let image = format!("{}:{}", cestmoi::beszel::install::IMAGE, cestmoi::beszel::install::VERSION);
    let labels = json!({ "com.docker.compose.project": "beszel", "moi.made": "beszel" });
    let mut list: Value = serde_json::from_str(&s.fixture_docker("containers/json.json")).unwrap();
    list.as_array_mut()
        .unwrap()
        .push(json!({ "Id": BESZEL, "Names": ["/beszel"], "Image": image, "State": "running", "Labels": labels }));
    s.fixture.set_docker("/containers/json", &list.to_string());
    let inspect = json!({
        "Id": BESZEL, "Name": "/beszel", "State": { "Running": true, "Status": "running", "StartedAt": "2026-11-01T00:00:00Z" },
        "Config": { "Image": image, "Labels": labels, "Env": [], "ExposedPorts": { "8090/tcp": {} } },
        "HostConfig": { "NetworkMode": "homelab", "PortBindings": {} },
        "NetworkSettings": {
            "Ports": { "8090/tcp": null },
            "Networks": { "homelab": { "NetworkID": s.network("homelab"), "Gateway": "172.19.0.1", "IPAddress": "172.19.0.88" } }
        },
        "Mounts": []
    });
    for known_as in [BESZEL, "beszel"] {
        s.fixture.set_docker(&format!("/containers/{known_as}/json"), &inspect.to_string());
    }
    // the hub answers its page, so its name is in force and its card follows it (§ Homepage cards)
    s.fixture.set_http_at(
        "172.19.0.88:8090",
        Arc::new(|_, _| b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 9\r\n\r\n<html/>\r\n".to_vec()),
    );
    let kept = s.keep();
    assert!(kept.added.iter().any(|n| n == "beszel.home"), "{kept:?}");
    assert!(s.file().contains("Host(`beszel.home`)"), "{}", s.file());
    let synced = s.cards();
    assert_eq!(synced.problem, None);
    let text = s.read(SERVICES);
    assert!(
        text.contains(
            "    - Beszel:\n        icon: beszel.png\n        href: http://beszel.home\n        container: beszel\n"
        ),
        "{text}"
    );
}

// ------------------------------------------------------------------ the connector before the names

/// What the journal shows of a connector that does not connect.
const JOURNAL: &str = "Dec 11 03:00:01 atlas cloudflared[901]: ERR Failed to serve tunnel connection error=\"connection refused\"\nDec 11 03:00:06 atlas cloudflared[901]: INF Retrying connection in up to 2s";

impl Server {
    /// The user's own cloudflared, installed the usual way, on cloudflared's usual metrics port: it
    /// answers there with connections of its own tunnel.
    fn another_cloudflared(&self) {
        self.fixture.add_command(
            "ss -tulpnH",
            0,
            "tcp   LISTEN 0      4096       127.0.0.1:20241      0.0.0.0:*    users:((\"cloudflared\",pid=812,fd=7))\n",
        );
        self.write("/proc/812/cgroup", "0::/system.slice/cloudflared.service\n", 0o444);
        cloudflare::serve_metrics(&self.fixture, METRICS, 4);
    }

    fn unit(&self) -> String {
        self.read(tunnel::UNIT)
    }

    /// Nothing for the catch-all at Cloudflare: no record, and no rule for the domain in moi's tunnel.
    fn nothing_for_the_domain(&self) -> bool {
        let rules = self.api.tunnel("moi-atlas").map(|t| t.config.to_string()).unwrap_or_default();
        self.api.records_of(WILDCARD).is_empty() && !rules.contains(DOMAIN)
    }
}

#[test]
fn another_cloudflared_on_the_usual_port_moves_moi_s_connector_to_the_next_free_one() {
    let s = Server::open("routes-tunnel-port-held");
    s.public();
    s.another_cloudflared();
    cloudflare::serve_metrics(&s.fixture, "127.0.0.1:20242", 2);
    s.host.changes().take();
    let (ended, said, open) = s.domain_group(&flags(None, None, true), false, false);
    assert_eq!((ended, open.len()), (Ok(()), 0), "{said}");
    // the connector reports on the next port, the record stands, and the move is said
    assert!(s.unit().contains("--metrics 127.0.0.1:20242 run"), "{}", s.unit());
    assert_eq!(tunnel::metrics(s.host.as_ref()), "127.0.0.1:20242");
    assert_eq!(s.api.records_of(WILDCARD).len(), 1);
    let changes = s.host.changes().take();
    let moved = changes.iter().find(|c| c.what.starts_with("the port moi-tunnel.service reports on")).unwrap();
    assert_eq!(
        (moved.why.as_str(), moved.transition()),
        (
            "another cloudflared on this server holds the port moi's connector reports on: cloudflared.service, so moi's connector could not start there",
            "127.0.0.1:20241 → 127.0.0.1:20242: the next free port".to_string()
        )
    );
    // what `moi check ssh` reads is that port: the user's connector on 20241 is not taken for moi's
    let config = format!("{}\n[ssh]\nhostname = \"ssh.example.com\"\n", s.read("/etc/moi/moi.toml"));
    s.write("/etc/moi/moi.toml", &config, 0o644);
    let settings = cestmoi::ssh::settings_of(s.host.as_ref(), &s.loaded().config).unwrap();
    assert_eq!(settings.metrics, "127.0.0.1:20242");
    assert_eq!(
        cestmoi::ssh::health(&s.host, &settings, false),
        (true, "SSH tunnel up: 2 edge connections (ssh.example.com)".to_string())
    );
    // the overview has nothing to say about it
    assert!(s.domain_standing(&flags(None, None, true)).missing.is_empty());
}

#[test]
fn a_connector_whose_port_another_cloudflared_holds_changes_no_record() {
    let s = Server::open("routes-tunnel-port-taken-later");
    s.public();
    // moi's connector reported on 20241 before the user's cloudflared took it
    let unit = tunnel::unit(&tunnel::PROGRAM.path(), METRICS);
    s.write(tunnel::UNIT, &unit, 0o644);
    s.another_cloudflared();
    s.fixture.add_command("journalctl -u moi-tunnel.service -n 15", 0, JOURNAL);
    // moi moves it, and it does not connect on the new port either: nothing is pointed at it
    let (ended, said, _) = s.domain_group(&flags(None, None, true), false, false);
    let why = ended.unwrap_err();
    assert!(
        why.contains("another cloudflared on this server holds the port moi's connector reports on: cloudflared.service; moi moved it from port 20241 to 20242"),
        "{why}\n{said}"
    );
    assert!(why.contains("so moi changed no DNS record, tunnel rule or sign-in at Cloudflare"), "{why}");
    assert!(
        why.contains("What moi-tunnel.service wrote last (journalctl -u moi-tunnel.service -n 15):\n  Dec 11 03:00:01"),
        "{why}"
    );
    assert!(s.nothing_for_the_domain(), "{:#?}", s.api.changes());
    // the overview says so, before anything else of the group
    let missing = s.domain_standing(&flags(None, None, true)).missing;
    assert!(
        missing[0].starts_with("moi's tunnel connector (moi-tunnel.service) is not connected to Cloudflare, so no public name reaches this server: "),
        "{missing:#?}"
    );
}

#[test]
fn doctor_says_the_connector_is_not_connected_and_fix_moves_it_to_a_free_port() {
    let s = Server::open("routes-tunnel-doctor");
    s.public();
    // moi's connector was set up on 20241, and the user's cloudflared took that port since
    let unit = tunnel::unit(&tunnel::PROGRAM.path(), METRICS);
    s.write(tunnel::UNIT, &unit, 0o644);
    s.write(tunnel::TOKEN_FILE, "FAKEtunnelsecret-of-doctor", 0o600);
    s.another_cloudflared();
    let (_, out) = s.moi(&["doctor"]);
    assert!(
        out.contains("moi's tunnel connector (moi-tunnel.service) is not connected to Cloudflare, so no public name of moi's reaches this server: another cloudflared on this server holds the port moi's connector reports on: cloudflared.service"),
        "{out}"
    );
    assert!(out.contains("`moi doctor --fix` takes a free port for it"), "{out}");
    assert!(s.unit().contains("--metrics 127.0.0.1:20241 run"), "doctor alone changes nothing: {}", s.unit());
    // --fix takes the next free port, starts it again and waits until it connects
    cloudflare::serve_metrics(&s.fixture, "127.0.0.1:20242", 3);
    let (_, out) = s.moi(&["doctor", "--fix"]);
    assert!(out.contains("It is connected again (3 connections to Cloudflare)."), "{out}");
    assert!(s.unit().contains("--metrics 127.0.0.1:20242 run"), "{}", s.unit());
    assert!(out.contains("the port moi-tunnel.service reports on"), "the move is in the summary: {out}");
}

#[test]
fn a_connector_that_never_connects_changes_no_record_and_route_add_makes_nothing() {
    let s = Server::open("routes-tunnel-never-connects");
    s.public();
    cloudflare::serve_metrics(&s.fixture, METRICS, 0);
    s.fixture.add_command("journalctl -u moi-tunnel.service -n 15", 0, JOURNAL);
    let (ended, said, _) = s.domain_group(&flags(None, None, true), false, false);
    let why = ended.unwrap_err();
    assert!(
        why.starts_with("moi's tunnel connector (moi-tunnel.service) is not connected to Cloudflare after 60 seconds, so moi changed no DNS record, tunnel rule or sign-in at Cloudflare: your names lead where they did before.\nWhy: it runs, but has no connection to Cloudflare"),
        "{why}\n{said}"
    );
    assert!(why.contains("  Dec 11 03:00:06 atlas cloudflared[901]: INF Retrying connection in up to 2s\n"), "{why}");
    assert!(s.nothing_for_the_domain(), "{:#?}", s.api.changes());
    // a public name waits for it too: no sign-in, rule or record for it
    let (code, out) = s.add();
    assert!(code != 0 && out.contains("Why: it runs, but has no connection to Cloudflare"), "{code}: {out}");
    assert!(s.api.records_of(NAME).is_empty());
    assert!(!s.api.state().apps.iter().any(|a| a["domain"] == NAME));
    assert!(s.nothing_for_the_domain());
}

// ------------------------------------------------------------------------------------------------ the health path

/// The app answers only its own health path; a hand-made router of the user's rewrites `/status` to it.
fn seerr_with_a_rewrite(s: &Server) {
    s.fixture.set_http_at(
        "172.19.0.20:5055",
        Arc::new(|_, raw| {
            let (_, path) = asked_for(raw);
            if path == "/api/v1/status" { answer(200, r#"{"version":"2.7.3"}"#) } else { answer(404, "Not Found") }
        }),
    );
    s.write(
        &format!("{DYNAMIC}/requests-old.yml"),
        "http:\n  routers:\n    requests-old:\n      rule: Host(`requests-old.example.com`)\n      middlewares: [status-rewrite]\n      service: requests-old\n  middlewares:\n    status-rewrite:\n      replacePath:\n        path: /api/v1/status\n  services:\n    requests-old:\n      loadBalancer:\n        servers:\n          - url: http://seerr:5055\n",
        0o644,
    );
}

#[test]
fn the_health_path_comes_from_the_app_never_from_another_proxys_rewrite() {
    let s = Server::open("routes-health-rewrite");
    s.public();
    seerr_with_a_rewrite(&s);
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    let book = s.book();
    assert_eq!(book.entry(NAME).unwrap().health, "/api/v1/status", "the table's path, which the app answers itself");
}

#[test]
fn a_health_path_that_works_only_through_another_proxy_is_refused_and_nothing_is_saved() {
    let s = Server::open("routes-health-refused");
    s.public();
    seerr_with_a_rewrite(&s);
    let (code, out) = s.moi(&[
        "route",
        "add",
        "seerr",
        "--name",
        "media-requests",
        "--email",
        EMAIL,
        "--health",
        "/status",
        "--keyword",
        "none",
        "--yes",
    ]);
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("the health path /status does not work through moi's route, so nothing was saved: seerr answers HTTP 404 at /status: \"Not Found\""),
        "{out}"
    );
    assert!(out.contains("`moi route add seerr --name media-requests.example.com --health /api/v1/status`"), "{out}");
    assert!(s.book().entry(NAME).is_none());
    assert!(!s.file().contains(NAME));
    assert_eq!(s.api.records_of(NAME), Vec::<Value>::new());
}

// ------------------------------------------------------------------------------------------------ swarm services

const DOKPLOY_TASK: &str = "dokploy.1.95aca2b6ec54770bef3e7fc04";

/// Dokploy as a swarm service that publishes no port: only its overlay network, which the proxy is on
/// too, reaches it. Dokploy's own file for its domain is taken off.
fn dokploy_unpublished(s: &Server) {
    let mut services: Value = serde_json::from_str(&s.fixture_docker("services.json")).unwrap();
    for service in services.as_array_mut().unwrap() {
        if service["Spec"]["Name"] == "dokploy" {
            service["Spec"]["EndpointSpec"]["Ports"] = json!([]);
            service["Endpoint"]["Ports"] = json!([]);
        }
    }
    s.fixture.set_docker("/services", &services.to_string());
    s.gone(&format!("{DYNAMIC}/dokploy.yml"));
}

#[test]
fn a_swarm_service_without_a_published_port_is_reached_by_its_services_name() {
    let s = Server::open("routes-swarm-service");
    dokploy_unpublished(&s);
    // a deployer is an app like any other: its name at home by itself
    s.keep();
    let file = s.file();
    assert!(file.contains(r#""host":"dokploy.home","to":{"container":{"name":"dokploy","port":3000}}"#), "{file}");
    assert!(!file.contains(DOKPLOY_TASK), "a task's name changes with every update: {file}");
}

/// A route keyed by a swarm service's name is its tasks' route: no container has that name, and the
/// route stays while a task of the service runs.
#[test]
fn a_route_to_a_swarm_service_stays_while_a_task_of_it_runs() {
    let s = Server::open("routes-swarm-service-stays");
    dokploy_unpublished(&s);
    s.keep();
    assert!(s.file().contains(r#""host":"dokploy.home""#), "{}", s.file());
    for _ in 0..3 {
        s.fixture.advance(std::time::Duration::from_secs(11 * 60));
        let kept = s.keep();
        assert!(kept.removed.is_empty(), "{kept:?}");
    }
    assert!(s.file().contains(r#""host":"dokploy.home""#), "{}", s.file());
    let changes = s.host.changes().take();
    assert!(!changes.iter().any(|c| c.what.starts_with("route dokploy.home") && c.after.is_none()), "{changes:?}");
    // the one test of whether a route's container is this one
    assert!(lan::container_matches("dokploy", DOKPLOY_TASK, "dokploy"));
    assert!(lan::container_matches(DOKPLOY_TASK, DOKPLOY_TASK, "dokploy"));
    assert!(!lan::container_matches("dokploy", "dokploy-postgres", ""));
    assert!(!lan::container_matches("", "", ""));
}

#[test]
fn route_add_takes_a_swarm_services_name_or_one_of_its_tasks() {
    for (test, wanted, name) in
        [("routes-swarm-add-service", "dokploy", "deploy"), ("routes-swarm-add-task", DOKPLOY_TASK, "deploy")]
    {
        let s = Server::open(test);
        s.public();
        dokploy_unpublished(&s);
        s.keep();
        let (code, out) = s.moi(&[
            "route",
            "add",
            wanted,
            "--name",
            name,
            "--email",
            EMAIL,
            "--health",
            "/api/trpc/settings.health",
            "--yes",
        ]);
        assert_eq!(code, 0, "{wanted}: {out}");
        let book = s.book();
        let entry = book.entry("deploy.example.com").unwrap();
        assert_eq!(entry.container, "dokploy", "{wanted}");
        assert_eq!(entry.to, cestmoi::proxy::To::Container { name: "dokploy".to_string(), port: 3000 }, "{wanted}");
    }
}

// ------------------------------------------------------------------------------------------------ apps that list their names

/// Homepage's container with `HOMEPAGE_ALLOWED_HOSTS` set to `hosts`.
fn homepage_allows(s: &Server, hosts: &str) {
    let id = s.id_of("homepage");
    let mut inspect: Value = serde_json::from_str(&s.fixture_docker(&format!("containers/{id}/json.json"))).unwrap();
    let env = inspect["Config"]["Env"].as_array_mut().unwrap();
    env.retain(|e| !e.as_str().unwrap().starts_with("HOMEPAGE_ALLOWED_HOSTS="));
    env.push(json!(format!("HOMEPAGE_ALLOWED_HOSTS={hosts}")));
    for at in [id.as_str(), "homepage"] {
        s.fixture.set_docker(&format!("/containers/{at}/json"), &inspect.to_string());
    }
}

#[test]
fn an_app_that_lists_its_names_gets_the_one_it_lists_in_the_houses_ending() {
    let s = Server::open("routes-allowed-listed");
    homepage_allows(&s, "dash.home:3000,192.168.1.20:3000");
    s.keep();
    let file = s.file();
    assert!(file.contains(r#""host":"dash.home","to":{"container":{"name":"homepage","port":3000}}"#), "{file}");
    assert!(!file.contains("homepage.home"), "{file}");
}

#[test]
fn an_app_that_lists_no_name_of_the_house_gets_none_and_the_owner_is_shown_the_line_to_add() {
    let s = Server::open("routes-allowed-none");
    homepage_allows(&s, "dashboard.lan,192.168.1.20:3000");
    let kept = s.keep();
    assert!(!s.file().contains("Host(`homepage.home`)"), "{}", s.file());
    assert!(
        kept.waiting.iter().any(|p| p.contains(
            "Homepage answers only to the names in HOMEPAGE_ALLOWED_HOSTS (dashboard.lan, 192.168.1.20:3000), and homepage.home is not among them"
        )),
        "{kept:?}"
    );
    let (code, list) = s.moi(&["route", "list"]);
    assert_eq!(code, 0, "{list}");
    let flat = list.split_whitespace().collect::<Vec<_>>().join(" ");
    for said in [
        "moi makes no name it would refuse",
        "In /opt/services/homepage/docker-compose.yml, under environment, set HOMEPAGE_ALLOWED_HOSTS to:",
        "HOMEPAGE_ALLOWED_HOSTS: dashboard.lan,192.168.1.20:3000,homepage.home",
        "sudo docker compose --project-directory /opt/services/homepage up -d homepage",
        "moi asks Homepage under homepage.home at its next look",
    ] {
        assert!(flat.contains(said), "{said}\n{list}");
    }
    // the file is the user's: moi never writes it
    assert!(!s.host.changes().take().iter().any(|c| c.what.contains("docker-compose.yml")));
    // listed by the user, at the next look the name is made
    homepage_allows(&s, "dashboard.lan,homepage.home");
    s.keep();
    assert!(s.file().contains("Host(`homepage.home`)"), "{}", s.file());
}

#[test]
fn a_name_an_app_no_longer_lists_is_said_as_the_reason_of_its_400() {
    let s = Server::open("routes-allowed-refused");
    homepage_allows(&s, "homepage.home");
    s.keep();
    let docker = Docker::new(s.host.clone());
    assert_eq!(lan::refused(&s.db(), &docker, "homepage.home"), None, "listed: a 400 has another reason");
    // the user made the container again without it
    homepage_allows(&s, "dashboard.lan");
    assert_eq!(
        lan::refused(&s.db(), &docker, "homepage.home").as_deref(),
        Some("Homepage answers only to the names in HOMEPAGE_ALLOWED_HOSTS, and homepage.home is not among them")
    );
    assert_eq!(lan::refused(&s.db(), &docker, "seerr.home"), None, "Seerr keeps no list of names");
}

// ------------------------------------------------------------------------------------------------ another record keeper

#[test]
fn the_daemon_puts_back_a_record_somebody_else_changed_and_twice_in_an_hour_is_a_fight() {
    let s = Server::open("routes-records-put-back");
    s.public();
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    let right = s.api.records_of(NAME)[0]["content"].clone();
    let change_it = || {
        let mut state = s.api.state();
        let record = state.records.iter_mut().find(|r| r["name"] == NAME).unwrap();
        record["type"] = json!("A");
        record["content"] = json!("198.51.100.7");
    };
    let (loaded, db) = (s.loaded(), s.db());
    let quiet = cestmoi::cloudflare::keep_records(&s.host, &loaded, &db);
    assert_eq!((quiet.put_back.len(), quiet.problem.as_ref()), (0, None), "{quiet:?}");
    change_it();
    let done = cestmoi::cloudflare::keep_records(&s.host, &loaded, &db);
    assert_eq!(done.put_back.len(), 1, "{done:?}");
    assert!(done.put_back[0].starts_with(&format!("{NAME} had been changed to ")), "{done:?}");
    assert!(done.put_back[0].ends_with(": put back"), "{done:?}");
    assert_eq!(s.api.records_of(NAME)[0]["content"], right);
    let now = routes::unix(s.host.as_ref());
    assert_eq!(cestmoi::cloudflare::rivals::fights(&db, now), Vec::<String>::new());
    // again within the hour: a fight, for the screen and `moi status`
    s.fixture.advance(std::time::Duration::from_secs(900));
    change_it();
    cestmoi::cloudflare::keep_records(&s.host, &loaded, &db);
    let fights = cestmoi::cloudflare::rivals::fights(&db, routes::unix(s.host.as_ref()));
    assert_eq!(fights.len(), 1, "{fights:?}");
    assert!(fights[0].starts_with(&format!("something else changes {NAME}")), "{fights:?}");
}

// ------------------------------------------------------------------------------------------------ the container's address

/// Uptime Kuma's container on the overlay network `dokploy-network` first and the shared network
/// `homelab` second, as Docker lists them on a server that runs Dokploy.
fn kuma_on_two_networks(s: &Server) {
    let id = s.id_of("uptime-kuma");
    let mut inspect: Value = serde_json::from_str(&s.fixture_docker(&format!("containers/{id}/json.json"))).unwrap();
    let mut networks = serde_json::Map::new();
    networks.insert("dokploy-network".to_string(), json!({ "IPAddress": "10.0.1.37" }));
    networks.insert("homelab".to_string(), json!({ "IPAddress": "172.19.0.10" }));
    inspect["NetworkSettings"]["Networks"] = Value::Object(networks);
    for at in [id.as_str(), "uptime-kuma"] {
        s.fixture.set_docker(&format!("/containers/{at}/json"), &inspect.to_string());
    }
}

#[test]
fn the_container_is_asked_on_the_network_the_proxy_uses_never_on_an_overlay_network() {
    let s = Server::open("routes-address-overlay");
    kuma_on_two_networks(&s);
    let docker = cestmoi::docker::Docker::new(Arc::clone(&s.host));
    assert_eq!(cestmoi::routes::address_of(&docker, "uptime-kuma", Some("homelab")).unwrap(), "172.19.0.10");
    // without a shared network chosen, any network but an overlay one
    assert_eq!(cestmoi::routes::address_of(&docker, "uptime-kuma", None).unwrap(), "172.19.0.10");
    // only on an overlay network: there is nothing this server can ask, and it says why
    let id = s.id_of("uptime-kuma");
    let mut inspect: Value = serde_json::from_str(&s.fixture_docker(&format!("containers/{id}/json.json"))).unwrap();
    inspect["NetworkSettings"]["Networks"] = json!({ "dokploy-network": { "IPAddress": "10.0.1.37" } });
    s.fixture.set_docker("/containers/uptime-kuma/json", &inspect.to_string());
    assert_eq!(
        cestmoi::routes::address_of(&docker, "uptime-kuma", None).unwrap_err(),
        "uptime-kuma is only on overlay networks (dokploy-network), which this server cannot reach"
    );
}

#[test]
fn supabases_gateway_asks_for_its_key_on_auth_and_its_table_path_needs_none() {
    assert_eq!(
        cestmoi::apps::asks_key("Supabase", "/auth/v1/health").as_deref(),
        Some("Supabase's gateway asks for its key there (401 means it answers, not that it is well)")
    );
    // the storage service's status wants no key
    assert_eq!(cestmoi::apps::asks_key("Supabase", "/storage/v1/status"), None);
    assert_eq!(cestmoi::apps::asks_key("Outline", "/auth/v1/health"), None);
    // the table's path through the gateway is the one that wants no key
    let supabase = cestmoi::apps::APPS.iter().find(|a| a.name == "Supabase").unwrap();
    let front = supabase.front.as_ref().unwrap();
    assert_eq!(front.health, "/storage/v1/status");
    assert!(cestmoi::apps::asks_key("Supabase", front.health).is_none());
}

#[test]
fn route_test_says_when_only_this_servers_own_check_cannot_reach_a_container_the_proxy_reaches() {
    let s = Server::open("routes-test-overlay");
    s.public();
    s.keep();
    for answer in ["y", "y"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&[
        "route", "add", "outline", "--name", "notes", "--who", "me", "--email", EMAIL, "--port", "3000", "--health",
        "/_health", "--public", "none", "--block", "none", "--only", "none",
    ]);
    assert_eq!(code, 0, "{out}");
    s.fixture.set_http_at("notes.example.com:443", played_edge(true, "/_health"));
    // outline is on an overlay network only now: this server cannot ask it, visitors still reach it
    let id = s.id_of("outline");
    let mut inspect: Value = serde_json::from_str(&s.fixture_docker(&format!("containers/{id}/json.json"))).unwrap();
    inspect["NetworkSettings"]["Networks"] = json!({ "dokploy-network": { "IPAddress": "10.0.1.41" } });
    for at in [id.as_str(), "outline"] {
        s.fixture.set_docker(&format!("/containers/{at}/json"), &inspect.to_string());
    }
    let (code, out) = s.moi(&["route", "test", "notes.example.com"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        out.contains("outline is only on overlay networks (dokploy-network), which this server cannot reach: the proxy reaches it; only this server's own check couldn't"),
        "{out}"
    );
}

#[test]
fn a_health_path_behind_the_apps_key_is_refused_and_the_tables_path_is_offered() {
    let flags = [
        "route",
        "add",
        "supabase-envoy",
        "--name",
        "supa",
        "--who",
        "anyone",
        "--email",
        EMAIL,
        "--port",
        "8000",
        "--health",
        "/auth/v1/health",
        "--public",
        "none",
        "--block",
        "/pg/",
        "--only",
        "none",
    ];
    // nobody to ask: refused, with why and the path that works
    let s = Server::open("routes-health-keyed");
    s.public();
    s.keep();
    let mut with_yes = flags.to_vec();
    with_yes.push("--yes");
    let (code, out) = s.moi(&with_yes);
    assert_ne!(code, 0, "{out}");
    assert!(
        out.contains("the health path /auth/v1/health does not work through moi's route, so nothing was saved: supabase-envoy answers HTTP 401 at /auth/v1/health: Supabase's gateway asks for its key there (401 means it answers, not that it is well). What works here: `moi route add supabase-envoy --name supa.example.com --health /storage/v1/status`: a monitor in Uptime Kuma on https://supa.example.com/storage/v1/status; up on an answer of 2xx, which Supabase answers through moi's route without a key"),
        "{out}"
    );
    assert!(s.book().entry("supa.example.com").is_none(), "nothing saved");
    // at a terminal, the table's path is offered and a yes takes it
    let s = Server::open("routes-health-keyed-asked");
    s.public();
    s.keep();
    for answer in ["y", "y", "y"] {
        s.fixture.answer(answer);
    }
    let (code, out) = s.moi(&flags);
    assert_eq!(code, 0, "{out}");
    assert!(s.fixture.asked().iter().any(|q| q.contains("Use /storage/v1/status instead?")), "{:?}", s.fixture.asked());
    assert_eq!(s.book().entry("supa.example.com").unwrap().health, "/storage/v1/status");
}

// ---------------------------------------------------------------- an app on the host's network

/// AdGuard Home's answer on its page's port: its sign-in page at `/`, and `health` at its health path.
fn adguard_page(health: u16) -> HttpHandler {
    Arc::new(move |_, raw| {
        let (_, path) = asked_for(raw);
        let (status, body) = if path == "/" { (200, "<!doctype html><title>Login</title>") } else { (health, "") };
        format!(
            "HTTP/1.1 {status} X\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .into_bytes()
    })
}

impl Server {
    fn to_of(&self, name: &str) -> Option<cestmoi::proxy::To> {
        self.book().entry(name).map(|e| e.to.clone())
    }

    /// The machine without `ss`'s answer: nobody is seen listening.
    fn no_sockets(&self) {
        self.fixture.add_command("ss -tulpnH", 0, "");
    }
}

#[test]
fn an_app_on_the_hosts_network_is_routed_to_the_port_its_processes_listen_on() {
    // AdGuard Home on the host's network listens on 53 and 8085 and on nothing at 80, the table's port
    let s = Server::open("routes-host-network-listening");
    let kept = s.keep();
    assert!(kept.added.iter().any(|n| n == "adguard.home"), "{kept:?}");
    assert_eq!(s.to_of("adguard.home"), Some(cestmoi::proxy::To::Host { port: 8085 }));
    assert_eq!(s.book().entry("adguard.home").unwrap().problem, None);
}

#[test]
fn an_app_on_the_hosts_network_is_routed_to_the_port_its_own_settings_give() {
    // nobody seen listening: AdGuard Home's own http.address says where its page is
    let s = Server::open("routes-host-network-settings");
    s.no_sockets();
    s.write("/opt/services/adguard/conf/AdGuardHome.yaml", "http:\n  address: 0.0.0.0:8085\n", 0o600);
    s.keep();
    assert_eq!(s.to_of("adguard.home"), Some(cestmoi::proxy::To::Host { port: 8085 }));
}

#[test]
fn the_tables_port_of_an_app_on_the_hosts_network_is_tried_before_it_is_used() {
    // neither its settings nor its sockets say: 80 is the proxy's own port on this server, and no
    // port of the table answers with AdGuard Home's page, so it gets no name, and the list says why
    let s = Server::open("routes-host-network-guessed");
    s.no_sockets();
    let kept = s.keep();
    assert_eq!(s.to_of("adguard.home"), None, "{kept:?}");
    let (_, list) = s.moi(&["route", "list"]);
    assert!(
        list.contains("AdGuard Home's page answers on none of the ports moi tried (80, 3000, 8080): it is on the server's own network, its own settings do not say where its page is, and none of its processes is seen listening. If it is on another port, `moi route edit adguard.home --port` with that port, on this server, leads the name there"),
        "{list}"
    );
}

#[test]
fn a_name_on_the_lan_that_does_not_answer_is_a_problem_on_the_screen_with_why() {
    // AdGuard Home's page is there, but its health path fails: the daemon's look after making the
    // name asks it as `moi route test` does, and says so
    let s = Server::open("routes-lan-unanswered");
    s.fixture.set_http_at("127.0.0.1:8085", adguard_page(503));
    let kept = s.keep();
    let why = "it does not answer (container: this server answers HTTP 503 at /login.html on port 8085)";
    assert!(kept.problems.contains(&format!("adguard.home: {why}")), "{kept:?}");
    assert_eq!(s.book().entry("adguard.home").unwrap().problem.as_deref(), Some(why));
    let loaded = s.loaded();
    let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
    let facts = cestmoi::screen::gather(&s.host, &loaded.config, &state, &s.db(), &loaded.masker);
    assert!(
        facts
            .problems
            .iter()
            .any(|p| p.what == format!("adguard.home: {why}") && p.command == "moi route test adguard.home"),
        "{:?}",
        facts.problems
    );
    // once it answers, the next look says nothing more
    s.fixture.set_http_at("127.0.0.1:8085", adguard_page(200));
    s.keep();
    assert_eq!(s.book().entry("adguard.home").unwrap().problem, None);
}

// ------------------------------------------------------------------------------------------------ names saved before their checks

/// A name at home saved with AdGuard Home's usual port, while it listens on another, and a public
/// name saved with a health path its app answers only with a key, passed no check of `route add` or
/// `edit`: the daemon's look and `moi doctor` ask every saved name again, and `moi doctor --fix` puts
/// each right after a question.
#[test]
fn names_saved_before_their_checks_are_found_and_put_right_by_doctor_after_a_question() {
    let s = Server::open("routes-recheck");
    s.public();
    seerr_with_a_rewrite(&s);
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    s.keep();
    // AdGuard Home's page answers on 8085 only; 80 is the reverse proxy's
    s.fixture.set_http_at(
        "127.0.0.1:8085",
        Arc::new(|_, _| {
            b"HTTP/1.1 200 OK\r\nContent-Type: text/html\r\nContent-Length: 15\r\n\r\n<html>ok</html>".to_vec()
        }),
    );
    // saved without the checks of `route add` and `edit`
    let db = s.db();
    let mut book = Book::load(&db);
    book.ports.insert("adguard".to_string(), 80);
    book.names.iter_mut().find(|e| e.name == NAME).unwrap().health = "/status".to_string();
    book.save(&db);
    s.keep();
    // `moi doctor` finds both, and says the command that puts each right
    let (_, doctor) = s.moi(&["doctor"]);
    assert!(
        doctor.contains("Names: adguard.home: adguard has no page on port 80, where the name leads: its page answers on port 8085.\n`moi route edit adguard.home --port 8085` puts it right"),
        "{doctor}"
    );
    assert!(
        doctor.contains(&format!("Names: {NAME}: its health path /status does not work through moi's route: seerr answers HTTP 404 at /status")),
        "{doctor}"
    );
    assert!(doctor.contains(&format!("`moi route edit {NAME} --health /api/v1/status` puts it right")), "{doctor}");
    // the screen and `moi status` say them, from what the look stored
    let (_, status) = s.moi(&["status"]);
    assert!(status.contains("routes: adguard.home: adguard has no page on port 80"), "{status}");
    // a no keeps it; a yes puts it right
    s.fixture.answer("n");
    s.fixture.answer("y");
    let (_, fixed) = s.moi(&["doctor", "--fix"]);
    assert!(s.fixture.asked().iter().any(|q| q.contains("Put it right?")), "{fixed}");
    // each undo is the whole command with the value it has now
    let asked = s.fixture.asked().join("\n");
    assert!(asked.contains("`moi route edit adguard.home --port 80`"), "{asked}");
    assert!(asked.contains(&format!("`moi route edit {NAME} --health /status`")), "{asked}");
    assert!(!asked.contains("<the old value>"), "{asked}");
    let book = s.book();
    assert_eq!(book.ports.get("adguard"), Some(&80), "the no kept it: {fixed}");
    assert_eq!(book.entry(NAME).unwrap().health, "/api/v1/status", "{fixed}");
    assert_eq!(routes::recheck::kept(&s.db()).len(), 1, "{fixed}");
}

#[test]
fn a_name_the_daemons_look_takes_away_is_in_moi_log_under_its_job() {
    let s = Server::open("routes-daemon-log");
    s.keep();
    let db = s.db();
    let mut book = Book::load(&db);
    book.off.push("outline".to_string());
    book.save(&db);
    s.host.changes().take();
    // the daemon's own job, as it runs on the server, where Docker's socket is
    s.write(cestmoi::docker::DEFAULT_SOCKET, "", 0o660);
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), s.loaded()).unwrap();
    assert!(daemon.trigger("routes"), "{:?}", daemon.jobs().iter().map(|j| &j.name).collect::<Vec<_>>());
    let ran = daemon.tick().unwrap();
    assert!(ran.iter().any(|(name, _)| name == "routes"), "{ran:?}");
    let (code, log) = s.moi(&["log"]);
    assert_eq!(code, 0, "{log}");
    assert!(log.contains("the daemon's job routes changed route outline.home"), "{log}");
    assert!(log.contains("outline is to have no name at home"), "{log}");
}

/// A question that waits for the user is no failure of the routes job, is said in the journal once,
/// and is on the screen as a question.
#[test]
fn a_question_waiting_for_the_owner_is_no_failure_and_is_said_once() {
    let s = Server::open("routes-daemon-waiting");
    hand_made(&s, &["seerr.home"]);
    s.write(cestmoi::docker::DEFAULT_SOCKET, "", 0o660);
    // the service, whose lines go to the journal
    s.fixture.set_env("JOURNAL_STREAM", "8:12345");
    let mut daemon = cestmoi::daemon::Daemon::new(s.host.clone(), s.loaded()).unwrap();
    let said = |s: &Server| {
        s.fixture
            .journal_entries()
            .iter()
            .flatten()
            .filter(|(k, v)| k == "MESSAGE" && v.contains("waiting for you: seerr.home is answered already"))
            .count()
    };
    for _ in 0..2 {
        assert!(daemon.trigger("routes"));
        let ran = daemon.tick().unwrap();
        let (_, outcome) = ran.iter().find(|(name, _)| name == "routes").unwrap();
        assert_eq!(outcome.status, "ok", "{outcome:?}");
        assert!(outcome.message.contains("1 waiting for you (`moi doctor` asks)"), "{outcome:?}");
    }
    assert_eq!(
        said(&s),
        1,
        "{:?}",
        s.fixture.journal_entries().iter().flatten().filter(|(_, v)| v.contains("routes")).collect::<Vec<_>>()
    );
    let loaded = s.loaded();
    let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
    let facts = cestmoi::screen::gather(&s.host, &loaded.config, &state, &s.db(), &loaded.masker);
    assert!(
        facts.waiting.iter().any(|w| w.what == "1 question about names, asked by" && w.command == "moi doctor"),
        "{:?}",
        facts.waiting
    );
}

/// Supabase's gateway without its storage service: every path the gateway keeps for storage answers
/// 503, the auth service's health answers only with the key the app publishes.
fn supabase_without_storage(s: &Server, publishable: &'static str) {
    s.write(cestmoi::docker::DEFAULT_SOCKET, "", 0o660);
    for (container, running, env) in [
        ("supabase-storage", false, None),
        (
            "supabase-studio",
            true,
            Some(json!([
                "PATH=/usr/bin",
                format!("SUPABASE_ANON_KEY={publishable}"),
                "SERVICE_ROLE_KEY=FAKE-service-role-key"
            ])),
        ),
    ] {
        let mut inspect: Value =
            serde_json::from_str(&s.fixture_docker(&format!("containers/{}/json.json", s.id_of(container)))).unwrap();
        inspect["State"]["Running"] = json!(running);
        if let Some(env) = env {
            inspect["Config"]["Env"] = env;
        }
        for known_as in [s.id_of(container), container.to_string()] {
            s.fixture.set_docker(&format!("/containers/{known_as}/json"), &inspect.to_string());
        }
    }
    let gateway: cestmoi::host::HttpHandler = Arc::new(move |_, request| {
        let request = String::from_utf8_lossy(request).to_lowercase();
        let path = request.split_whitespace().nth(1).unwrap_or_default().to_string();
        let keyed = request.contains(&format!("apikey: {}", publishable.to_lowercase()));
        match path.as_str() {
            p if p.starts_with("/storage/") => answer(503, "no healthy upstream"),
            "/auth/v1/health" if keyed => answer(200, r#"{"version":"v2.182.1","name":"GoTrue"}"#),
            p if p.starts_with("/auth/") && !keyed => answer(401, r#"{"message":"No API key found in request"}"#),
            _ => answer(404, "{}"),
        }
    });
    // on the shared network and on the project's own
    for at in ["172.19.0.22:8000", "172.21.0.23:8000"] {
        s.fixture.set_http_at(at, Arc::clone(&gateway));
    }
}

#[test]
fn a_supabase_without_storage_is_put_right_by_doctor_with_the_key_it_publishes_and_never_a_secret() {
    let s = Server::open("routes-health-publishable");
    s.public();
    s.keep();
    let (code, out) = s.moi(&[
        "route",
        "add",
        "supabase-envoy",
        "--name",
        "supa",
        "--who",
        "anyone",
        "--email",
        EMAIL,
        "--port",
        "8000",
        "--health",
        "/storage/v1/status",
        "--public",
        "none",
        "--block",
        "/pg/",
        "--only",
        "none",
        "--yes",
    ]);
    assert_eq!(code, 0, "{out}");
    // then the storage service goes, as on the server it never ran on
    supabase_without_storage(&s, "sb_publishable_FAKE0000example");
    let (_, out) = s.moi(&["doctor"]);
    assert!(
        out.contains("Names: supa.example.com: its health path /storage/v1/status does not work through moi's route"),
        "{out}"
    );
    assert!(out.contains("`moi route edit supa.example.com --health-key publishable` puts it right"), "{out}");
    assert!(
        out.contains("Then: a monitor in Uptime Kuma on https://supa.example.com/auth/v1/health, sending Supabase's publishable key in the header apikey; up on an answer of 2xx that holds \"GoTrue\". That key is public by design"),
        "{out}"
    );
    assert!(!out.contains("moi route test"), "a fix that works is offered, not a test: {out}");
    // what the look found is the name's state in `moi route list`
    let (_, json) = s.moi(&["--json", "route", "list"]);
    let rows: Value = serde_json::from_str(&json).unwrap();
    let row = rows["names"].as_array().unwrap().iter().find(|r| r["name"] == "supa.example.com").cloned().unwrap();
    assert_eq!(row["state"], "fails", "{row}");
    assert!(s.moi(&["route", "list"]).1.lines().any(|l| l.starts_with("supa.example.com") && l.contains(" fails ")));
    s.fixture.answer("y");
    let (_, out) = s.moi(&["doctor", "--fix"]);
    let asked = s.fixture.asked().join("\n");
    assert!(asked.contains("Put it right?"), "{asked}");
    assert!(asked.contains("Undo:     `moi route edit supa.example.com --health-key none`"), "{asked}");
    let entry = s.book().entry("supa.example.com").cloned().unwrap();
    assert_eq!(
        (entry.health.as_str(), entry.key, entry.keyword.as_deref()),
        ("/auth/v1/health", true, Some("GoTrue")),
        "{out}"
    );
    // the change is shown and kept; the key itself is never written anywhere of moi's
    assert!(s.moi(&["log", "supa"]).1.contains("the settings of the public name supa.example.com"), "{out}");
    assert!(!s.moi(&["route", "list", "--json"]).1.contains("sb_publishable_FAKE0000example"));
    assert!(!out.contains("sb_publishable_FAKE0000example"), "{out}");
    // and the name is judged again at once: nothing wrong is left to show
    assert!(cestmoi::routes::recheck::kept(&s.db()).is_empty(), "{out}");
    // `moi route test` asks the health path as the monitor does, with the key, and passes where the
    // monitor is up; it never says the monitor holds no key
    s.fixture.set_http_at(
        "supa.example.com:443",
        Arc::new(|_, raw| {
            let asked = String::from_utf8_lossy(raw).to_lowercase();
            let (status, body) = if asked.contains("apikey: sb_publishable_fake0000example") {
                (200, "{\"name\":\"GoTrue\"}")
            } else {
                (401, "{\"message\":\"No API key found in request\"}")
            };
            format!(
                "HTTP/1.1 {status} X\r\nCF-RAY: FAKEray-AMS\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        }),
    );
    let (_, out) = s.moi(&["route", "test", "supa.example.com"]);
    assert!(
        out.contains("https://supa.example.com/auth/v1/health answers HTTP 200 without a sign-in, with Supabase's publishable key as its monitor sends it"),
        "{out}"
    );
    assert!(!out.contains("holds no key") && !out.contains("/storage/v1/status"), "{out}");
    // its monitor sends the key, read from the app at the sync, and says only the header's name
    let docker = cestmoi::docker::Docker::new(s.host.clone());
    let wanted = cestmoi::monitors::desired(s.host.as_ref(), &s.loaded().config, &docker, &s.db());
    let monitor = wanted.rows.iter().find(|d| d.owner == "route:supa.example.com").unwrap();
    let web = monitor.web.as_ref().unwrap();
    assert_eq!(monitor.url.as_deref(), Some("https://supa.example.com/auth/v1/health"));
    assert_eq!(web.headers.as_deref(), Some(r#"{"apikey":"sb_publishable_FAKE0000example"}"#));
    assert_eq!(format!("{web:?}"), r#"Web { retry: 20, timeout: 48, keyword: Some("GoTrue"), sends: ["apikey"] }"#);

    // a variable that holds a secret is never sent
    let s = Server::open("routes-health-secret-refused");
    s.public();
    s.keep();
    supabase_without_storage(&s, "FAKE-service-role-key");
    let (code, out) = s.moi(&[
        "route",
        "add",
        "supabase-envoy",
        "--name",
        "supa",
        "--who",
        "anyone",
        "--email",
        EMAIL,
        "--port",
        "8000",
        "--health-key",
        "publishable",
        "--public",
        "none",
        "--only",
        "none",
        "--yes",
    ]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("Supabase's SUPABASE_ANON_KEY does not hold a key it publishes"), "{out}");
    assert!(s.book().entry("supa.example.com").is_none());
}

#[test]
fn route_edit_asks_only_what_its_flags_leave_open_and_a_second_run_changes_nothing() {
    let s = Server::open("routes-edit-asks-nothing");
    s.public();
    s.keep();
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    // at a terminal, a flag says what changes: nothing else is asked, not even whether to go
    let (code, out) = s.moi(&["route", "edit", NAME, "--who", "anyone"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.fixture.asked(), Vec::<String>::new(), "{out}");
    assert_eq!(s.book().entry(NAME).unwrap().who, cestmoi::routes::Who::Anyone);
    assert!(s.moi(&["log", "media-requests"]).1.contains("the settings of the public name"), "{out}");
    // the same again: nothing to change, nothing asked, nothing kept
    let before = s.moi(&["log", "media-requests"]).1;
    let (code, out) = s.moi(&["route", "edit", NAME, "--who", "anyone"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains(&format!("{NAME} is already as you said: nothing to change")), "{out}");
    assert_eq!(s.moi(&["log", "media-requests"]).1, before);
    // `route add` again for the same container asks nothing and names the command that changes it
    let asked = s.fixture.asked().len();
    let (_, out) = s.moi(&["route", "add", "seerr"]);
    assert!(
        out.contains(&format!(
            "Seerr has a public name already, {NAME}, and nothing was changed: `moi route edit {NAME}` changes it"
        )),
        "{out}"
    );
    assert!(!s.fixture.asked()[asked..].iter().any(|q| q.contains("Let moi's route answer in its place?")), "{out}");
    // without a flag every setting is asked, and each question's Now says what is there
    for _ in 0..12 {
        s.fixture.answer("");
    }
    let _ = s.moi(&["route", "edit", NAME]);
    let asked = s.fixture.asked().join("\n");
    assert!(asked.contains(&format!("Now:      {NAME} is Seerr's public name through moi.")), "{asked}");
    assert!(asked.contains(&format!("Now:      the monitor of {NAME} asks /api/v1/status.")), "{asked}");
    assert!(asked.contains(&format!("Now:      {NAME} is open to anyone")), "{asked}");
    assert!(!asked.contains("has no name on the internet"), "{asked}");
    // the health path is asked before who may open it
    let health = asked.find("The path that says whether").unwrap();
    let who = asked.find("Who may open").unwrap();
    assert!(health < who, "{asked}");
}

/// A route the user wrote by hand in Traefik's directory, answering `hosts`, on a server where no
/// container that deploys apps mounts that directory. Where one does, as Dokploy mounts /etc/dokploy on
/// atlas, every file in it is that tool's route, which moi leaves alone (`deployers`):
/// `a_hand_made_route_in_a_tools_directory_is_the_tools` holds that.
fn hand_made(s: &Server, hosts: &[&str]) {
    // atlas's own file for uptime.home leads to the user's Uptime Kuma, so it would be asked about
    // too: without it, the name these tests write is the only one
    s.gone(&format!("{DYNAMIC}/uptime-kuma.yml"));
    let mut text = String::from("http:\n  routers:\n");
    for (i, host) in hosts.iter().enumerate() {
        text.push_str(&format!("    mine{i}:\n      rule: Host(`{host}`)\n      service: mine\n"));
    }
    text.push_str(
        "  services:\n    mine:\n      loadBalancer:\n        servers:\n          - url: http://192.168.1.20:3000\n",
    );
    s.write("/etc/dokploy/traefik/dynamic/homelab.yml", &text, 0o644);
}

/// A file a person wrote in a directory a deploying tool mounts (the proxy's folder lies inside the
/// tool's) leads to an address outside Docker, so it is not the tool's: the name it answers is still
/// said and asked about, never left to the tool.
#[test]
fn a_hand_made_route_in_a_tools_directory_is_still_asked_about() {
    let s = Server::open("routes-hand-made-tools");
    let text = "http:\n  routers:\n    mine0:\n      rule: Host(`seerr.home`)\n      service: mine\n  services:\n    mine:\n      loadBalancer:\n        servers:\n          - url: http://192.168.1.20:3000\n";
    s.write("/etc/dokploy/traefik/dynamic/homelab.yml", text, 0o644);
    let kept = s.keep();
    assert!(!s.file().contains("Host(`seerr.home`)"), "{}", s.file());
    assert!(
        kept.waiting.iter().any(|p| p.contains(
            "seerr.home is answered already by a route moi did not make (/etc/dokploy/traefik/dynamic/homelab.yml)"
        )),
        "{kept:?}"
    );
    let (_, list) = s.moi(&["route", "list"]);
    assert!(!list.contains("seerr.home is answered already by a route of the container dokploy"), "{list}");
}

#[test]
fn a_name_an_app_lists_is_kept_and_never_given_up_for_one_another_route_answers() {
    // a name moi gave it and the app still lists stays, before any other it lists
    let s = Server::open("routes-allowed-keeps");
    homepage_allows(&s, "homepage.home");
    s.keep();
    assert!(s.file().contains("Host(`homepage.home`)"), "{}", s.file());
    homepage_allows(&s, "192.168.1.165:3001,home,start.home,homepage.home");
    hand_made(&s, &["start.home"]);
    let kept = s.keep();
    assert!(s.file().contains("Host(`homepage.home`)") && kept.removed.is_empty(), "{kept:?}");
    // without one, <app>.<ending> comes before the first it lists
    let s = Server::open("routes-allowed-prefers");
    homepage_allows(&s, "192.168.1.165:3001,home,start.home,homepage.home");
    s.keep();
    assert!(s.file().contains("Host(`homepage.home`)") && !s.file().contains("start.home"), "{}", s.file());
    // every name it lists is taken by a route somebody wrote: the one it has stays, said in one line
    hand_made(&s, &["homepage.home", "start.home", "home"]);
    let kept = s.keep();
    assert!(kept.removed.is_empty(), "{kept:?}");
    assert!(s.file().contains("Host(`homepage.home`)"), "{}", s.file());
    // a note on the name, never a failure of the job
    let said: Vec<&String> =
        kept.waiting.iter().filter(|p| p.contains("homepage.home stays the name of homepage")).collect();
    assert_eq!(said.len(), 1, "{kept:?}");
    assert!(said[0].contains("start.home is answered by a route moi did not make"), "{said:?}");
    assert!(!kept.problems.iter().any(|p| p.contains("stays the name of homepage")), "{kept:?}");
}

#[test]
fn a_name_whose_page_one_look_does_not_find_stays_while_its_container_runs() {
    let s = Server::open("routes-lan-page-flake");
    // glances says its port and answers on it: it gets a name
    let id = s.id_of("glances");
    let mut inspect: Value = serde_json::from_str(&s.fixture_docker(&format!("containers/{id}/json.json"))).unwrap();
    inspect["Config"]["ExposedPorts"] = json!({ "61208/tcp": {} });
    for at in [id.as_str(), "glances"] {
        s.fixture.set_docker(&format!("/containers/{at}/json"), &inspect.to_string());
    }
    s.fixture.set_http_at("172.19.0.31:61208", Arc::new(|_, _| answer(200, "<html>glances</html>")));
    let kept = s.keep();
    assert!(s.file().contains("Host(`glances.home`)"), "{kept:?}");
    // started again, and this once its page does not answer the look
    inspect["State"]["StartedAt"] = json!("2026-12-01T09:00:00.000000000Z");
    for at in [id.as_str(), "glances"] {
        s.fixture.set_docker(&format!("/containers/{at}/json"), &inspect.to_string());
    }
    s.fixture.set_http_at("172.19.0.31:61208", Arc::new(|_, _| Vec::new()));
    let kept = s.keep();
    assert!(kept.removed.is_empty() && s.file().contains("Host(`glances.home`)"), "{kept:?}");
    // a note on the name, never a failure of the job
    assert!(kept.waiting.iter().any(|p| p.starts_with("glances.home stays the name of glances")), "{kept:?}");
    assert!(kept.problems.is_empty(), "{kept:?}");
}

#[test]
fn a_swarm_task_dokploy_serves_gets_its_port_from_dokploys_routing_file_and_its_name_is_asked_about_first() {
    let s = Server::open("routes-swarm-dokploy");
    s.public();
    // Dokploy serves compass under a public name: its routing file names the service and its port
    s.write(
        "/etc/dokploy/traefik/dynamic/compass-ui-a5b6.yml",
        "http:\n  routers:\n    compass-ui-a5b6-router-websecure-7:\n      rule: Host(`compass.example.com`)\n      service: compass-ui-a5b6-service-7\n      entryPoints:\n        - websecure\n  services:\n    compass-ui-a5b6-service-7:\n      loadBalancer:\n        servers:\n          - url: http://compass-ui-a5b6:8080\n        passHostHeader: true\n",
        0o644,
    );
    s.keep();
    let (_, list) = s.moi(&["route", "list", "--all"]);
    assert!(!list.contains("compass-ui-a5b6.1.92a3925352edf88002c619712: no web page was found"), "{list}");
    // the task's name, as `docker ps` shows it: the name is the route of the tool that deploys it,
    // which is what is said, and the port is the one that tool's file gives
    let (code, out) = s.moi(&[
        "route",
        "add",
        "compass-ui-a5b6.1.92a3925352edf88002c619712",
        "--name",
        "compass",
        "--who",
        "anyone",
        "--email",
        EMAIL,
        "--yes",
    ]);
    assert_ne!(code, 0, "{out}");
    assert!(!out.contains("no web page was found"), "{out}");
    assert!(out.starts_with("compass.example.com is answered by a route of dokploy, which runs in the Swarm with the Docker socket (/etc/dokploy/traefik/dynamic/compass-ui-a5b6.yml)"), "{out}");
    // with the port given, the port is never what moi asks for
    let (_, out) = s.moi(&["route", "add", "stencil-planner-x7k2", "--port", "80", "--name", "plans", "--yes"]);
    assert!(!out.contains("--port <port>"), "{out}");
}

#[test]
fn a_home_name_answered_by_a_hand_made_route_is_taken_over_only_after_a_yes() {
    let s = Server::open("routes-lan-take-over");
    hand_made(&s, &["seerr.home"]);
    let kept = s.keep();
    assert!(!s.file().contains("Host(`seerr.home`)"), "{}", s.file());
    // the daemon never asks: what waits for the user names the command that does, and is no
    // problem: the routes job does not fail on it
    assert!(
        kept.waiting.iter().any(|p| p.contains("seerr.home is answered already by a route moi did not make (/etc/dokploy/traefik/dynamic/homelab.yml): `moi route edit seerr.home` at a terminal asks")),
        "{kept:?}"
    );
    assert!(!kept.problems.iter().any(|p| p.contains("seerr.home")), "{kept:?}");
    assert!(kept.summary().ends_with("; 1 waiting for you (`moi doctor` asks)"), "{}", kept.summary());
    // without a terminal nothing is taken
    let (_, out) = s.moi(&["route", "edit", "seerr.home", "--on", "--yes"]);
    assert!(!s.file().contains("Host(`seerr.home`)"), "{out}");
    // at a terminal, the user's yes
    s.fixture.answer("y");
    let (code, out) = s.moi(&["route", "edit", "seerr.home"]);
    assert_eq!(code, 0, "{out}");
    let asked = s.fixture.asked().last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        asked.contains(
            "Now: seerr.home is answered by a route moi did not make (/etc/dokploy/traefik/dynamic/homelab.yml)."
        ),
        "{asked}"
    );
    assert!(s.file().contains("Host(`seerr.home`)"), "{}", s.file());
    assert!(s.moi(&["log", "seerr.home"]).1.contains("you said yes to moi's route taking the place"), "{out}");
    // the daemon's next look keeps it, and has nothing more to say
    let kept = s.keep();
    assert!(
        s.file().contains("Host(`seerr.home`)") && !kept.waiting.iter().any(|p| p.contains("seerr.home")),
        "{kept:?}"
    );
    let archive = s.host.read_dir(std::path::Path::new("/var/lib/moi/archive/routes")).unwrap();
    assert!(archive.iter().any(|d| d.ends_with("-seerr")), "{archive:?}");
    // the user's old rule is replaced for good. Even where moi's route is not found under the key it
    // was put with (a swarm task answers under a new name, or the file was lost), the old rule is never
    // in the way again, and moi's route is put back over it
    s.host.remove_file(&Path::new(DYNAMIC).join(FILE)).unwrap();
    let kept = s.keep();
    assert!(!kept.waiting.iter().any(|p| p.contains("seerr.home")), "{kept:?}");
    assert!(s.file().contains("Host(`seerr.home`)"), "{}", s.file());
}

/// A name another route answers is asked about once by `moi doctor` at a terminal, as `moi route edit`
/// asks; without one it is said, with where.
#[test]
fn moi_doctor_asks_once_whether_mois_route_takes_a_names_place() {
    let s = Server::open("routes-doctor-take-over");
    hand_made(&s, &["seerr.home"]);
    s.keep();
    let (_, out) = s.moi(&["doctor"]);
    assert!(
        out.contains("Names: seerr.home is answered by a route moi did not make (/etc/dokploy/traefik/dynamic/homelab.yml): `moi doctor` at a terminal asks once whether moi's route takes its place."),
        "{out}"
    );
    // a no at a terminal: nothing taken, and not asked again
    s.fixture.answer("n");
    s.moi(&["doctor"]);
    let asked = s.fixture.asked().len();
    assert!(s.fixture.asked().last().unwrap().contains("Let moi's route answer in its place?"));
    assert!(!s.file().contains("Host(`seerr.home`)"), "{}", s.file());
    s.fixture.answer("y");
    let (_, out) = s.moi(&["doctor"]);
    assert!(!s.fixture.asked()[asked..].iter().any(|q| q.contains("Let moi's route answer in its place?")), "{out}");
    assert!(!out.contains("seerr.home is answered"), "{out}");
    // a yes on another server: moi's route answers it
    let s = Server::open("routes-doctor-take-over-yes");
    hand_made(&s, &["seerr.home"]);
    s.keep();
    s.fixture.answer("y");
    let (_, out) = s.moi(&["doctor"]);
    assert!(out.contains("Names: seerr.home is answered by moi's route now, to seerr."), "{out}");
    assert!(s.file().contains("Host(`seerr.home`)"), "{}", s.file());
}

/// One general rule (`deployers::Deployers`): what another tool deploys is left to it, found by the
/// signs any orchestrator leaves, never by a tool's name. On atlas the Swarm task dokploy mounts the
/// Docker socket and /etc/dokploy, so it is a deployer that runs in the Swarm: every other Swarm task
/// and service is its, while dokploy itself is nobody's (an app like any other), and the user's own
/// stacks are not deployed by anyone, also where a container of theirs mounts the Docker socket.
#[test]
fn what_another_tool_deploys_on_atlas_is_found_by_its_signs() {
    use cestmoi::deployers::{By, Deployers};
    let host: Arc<dyn Host> = Arc::new(
        FixtureHost::open(&common::fixture_dir("atlas"))
            .unwrap()
            .with_overlay(&common::scratch("deployed-apps"))
            .unwrap(),
    );
    let docker = Docker::new(Arc::clone(&host));
    let containers = docker.containers_inspect().unwrap();
    let deployers = Deployers::of(&containers);
    let name = |c: &Value| c["Name"].as_str().unwrap().trim_start_matches('/').split('.').next().unwrap().to_string();
    let mut deployed: Vec<String> = containers.iter().filter(|c| deployers.by(c).is_some()).map(name).collect();
    deployed.sort();
    assert_eq!(
        deployed,
        [
            "compass-ui-a5b6",
            "dokploy-beacon-c7d8",
            "dokploy-postgres",
            "shelfmark-app-p9q1",
            "shelfmark-redis-m3n4",
            "stencil-planner-x7k2"
        ]
    );
    let swarm = Some(By::Swarm { name: "dokploy".to_string() });
    assert!(containers.iter().filter(|c| deployers.by(c).is_some()).all(|c| deployers.by(c) == swarm));
    assert_eq!(
        swarm.as_ref().unwrap().reason(),
        "deployed in the Swarm by dokploy, which runs there with the Docker socket: left to it"
    );
    // the deployer itself: its task, and its service
    let tool = containers.iter().find(|c| name(c) == "dokploy").expect("dokploy's task");
    assert_eq!(deployers.by(tool), None);
    assert_eq!(deployers.by_service("dokploy"), None);
    // a compose application under the directory the tool mounts with the socket, as Docker lists it
    let by = deployers
        .by(&json!({"Names": ["/blog-x1-web-1"], "State": "running",
            "Labels": {"com.docker.compose.project.working_dir": "/etc/dokploy/compose/blog-x1/code"}}))
        .unwrap();
    assert_eq!(
        by.reason(),
        "deployed by the container dokploy (it mounts /var/run/docker.sock and /etc/dokploy): left to it"
    );
    // a service as the snapshot keeps it, and as Docker describes it
    assert_eq!(deployers.by(&json!({"name": "blog-x1", "replicas": 1})), swarm);
    for service in docker.services().unwrap() {
        let expected = if service.pointer("/Spec/Name") == Some(&json!("dokploy")) { None } else { swarm.clone() };
        assert_eq!(deployers.by(&service), expected, "{service}");
    }
}

/// A running container as Docker inspects it: its name, its compose working directory, what it mounts.
fn inspected(name: &str, working_dir: &str, mounts: &[&str]) -> Value {
    let labels = if working_dir.is_empty() {
        json!({})
    } else {
        json!({ "com.docker.compose.project.working_dir": working_dir })
    };
    let mounts: Vec<Value> =
        mounts.iter().map(|m| json!({ "Type": "bind", "Source": m, "Destination": format!("/mnt{m}") })).collect();
    json!({ "Name": format!("/{name}"), "State": { "Running": true, "Status": "running" },
        "Config": { "Labels": labels }, "Mounts": mounts })
}

/// The same container as Docker lists it (`/containers/json`).
fn listed(name: &str, working_dir: &str, mounts: &[&str]) -> Value {
    let labels = if working_dir.is_empty() {
        json!({})
    } else {
        json!({ "com.docker.compose.project.working_dir": working_dir })
    };
    let mounts: Vec<Value> =
        mounts.iter().map(|m| json!({ "Type": "bind", "Source": m, "Destination": format!("/mnt{m}") })).collect();
    json!({ "Names": [format!("/{name}")], "State": "running", "Labels": labels, "Mounts": mounts })
}

/// What another tool deploys is judged by the signs any orchestrator leaves, never by a tool's name. A
/// Dokploy-like server (a tool container mounting the socket and /etc/dokploy, Swarm services, a
/// compose project under its directory) and a Coolify-like one with other names (a tool mounting the
/// socket and /data/coolify, a project under /data/coolify/applications) are judged the same, in the
/// form Docker inspects containers and in the form it lists them. The user's own stack under
/// /opt/services is nobody's, even beside a container of theirs that mounts the socket and a directory
/// of its own (a dashboard reading Docker).
#[test]
fn what_a_tool_deploys_is_judged_the_same_whatever_the_tool_is_called() {
    use cestmoi::deployers::{By, Deployers};
    for form in [inspected as fn(&str, &str, &[&str]) -> Value, listed] {
        for (tool, dir, project) in [
            ("deployer", "/etc/dokploy", "/etc/dokploy/compose/blog-x1/code"),
            ("coolify", "/data/coolify", "/data/coolify/applications/k3j4/docker-compose"),
        ] {
            let containers = vec![
                form(tool, "", &["/var/run/docker.sock", dir]),
                form("blog-x1-web-1", project, &[]),
                form("homepage", "/opt/services/homepage", &["/var/run/docker.sock", "/opt/services/homepage/config"]),
                form("jellyfin", "/opt/services/media", &["/mnt/storage/media"]),
                // the Docker socket alone, or with a directory every project is inside: no tool
                form("dozzle", "/opt/services/dozzle", &["/var/run/docker.sock"]),
                form(
                    "portainer",
                    "/opt/services/portainer",
                    &["/run/docker.sock", "/opt", "/var/lib/docker/volumes/p/_data"],
                ),
            ];
            let deployers = Deployers::of(&containers);
            let tools: Vec<&str> = deployers.tools.iter().map(|t| t.name.as_str()).collect();
            // homepage mounts the socket and a folder of its own, but deploys nothing: no deployer
            assert_eq!(tools, [tool], "{containers:?}");
            let by = deployers.by(&containers[1]).expect("the project under the tool's directory");
            assert_eq!(
                by,
                By::Tool { name: tool.to_string(), socket: "/var/run/docker.sock".to_string(), dir: dir.to_string() }
            );
            assert_eq!(
                by.reason(),
                format!("deployed by the container {tool} (it mounts /var/run/docker.sock and {dir}): left to it")
            );
            // the tool itself, and the user's own stack, are nobody's
            for own in [0, 2, 3, 4, 5] {
                assert_eq!(deployers.by(&containers[own]), None, "{}", containers[own]);
            }
            // a file of the reverse proxy's in the tool's directory is the tool's, but for the tool itself
            assert_eq!(deployers.by_dir(&format!("{dir}/traefik/dynamic/blog.yml"), "proxy"), Some(by.clone()));
            assert_eq!(deployers.by_dir(&format!("{dir}/traefik/dynamic/blog.yml"), tool), None);
            assert_eq!(deployers.by_dir("/opt/services/homepage/config/services.yaml", "homepage"), None);
            // a stopped tool deploys nothing now
            let mut stopped = containers.clone();
            stopped[0]["State"] =
                if stopped[0]["State"].is_object() { json!({ "Running": false }) } else { json!("exited") };
            assert_eq!(Deployers::of(&stopped).by(&containers[1]), None);
        }
    }
    // with a plain container as the deployer, Swarm services stay the user's
    let deployers = Deployers::of(&[
        inspected("coolify", "", &["/var/run/docker.sock", "/data/coolify"]),
        inspected("blog-x1-web-1", "/data/coolify/applications/k3j4", &[]),
    ]);
    assert_eq!(deployers.tools.len(), 1);
    assert!(!deployers.tools[0].swarm);
    assert_eq!(deployers.by_service("shop"), None);
    assert_eq!(deployers.by(&json!({ "name": "shop", "replicas": 1 })), None);
}

/// A Swarm task as Docker inspects it, mounting `mounts`.
fn task(service: &str, mounts: &[&str]) -> Value {
    let mounts: Vec<Value> =
        mounts.iter().map(|m| json!({ "Type": "bind", "Source": m, "Destination": format!("/mnt{m}") })).collect();
    json!({ "Name": format!("/{service}.1.abc{service}"), "State": { "Running": true, "Status": "running" },
        "Config": { "Labels": { "com.docker.swarm.service.name": service, "com.docker.swarm.task.id": format!("abc{service}") } },
        "Mounts": mounts })
}

/// A deployer that runs as a Swarm task (Dokploy does) is never itself "deployed by another tool";
/// every other Swarm service and its tasks are its, with the reason that names it. A Dokploy-like and
/// a Coolify-like Swarm with other names are judged the same, in every form Docker and the snapshot
/// give a service or a task. With no deployer in the Swarm, every Swarm service is the user's (`docker
/// stack deploy` by hand).
#[test]
fn a_deployer_in_the_swarm_deploys_the_other_services_and_is_nobodys_itself() {
    use cestmoi::deployers::{By, Deployers};
    for (tool, dir) in [("dokploy", "/etc/dokploy"), ("shipyard", "/srv/shipyard")] {
        let postgres = format!("{tool}-postgres");
        let items = vec![
            task(tool, &["/var/run/docker.sock", dir]),
            task(&postgres, &[]),
            task("blog-x1", &[]),
            task("shop-x1", &[]),
            json!({ "Spec": { "Name": tool } }),
            json!({ "Spec": { "Name": "shop-x1" } }),
        ];
        let deployers = Deployers::of(&items);
        assert_eq!(deployers.tools.len(), 1, "{items:?}");
        assert_eq!(deployers.tools[0].name, tool);
        assert!(deployers.tools[0].swarm);
        let by = By::Swarm { name: tool.to_string() };
        let swarm = Some(by.clone());
        // the deployer: its task, its service as Docker and the snapshot give it
        for own in [items[0].clone(), items[4].clone(), json!({ "name": tool, "replicas": 1 })] {
            assert_eq!(deployers.by(&own), None, "{own}");
        }
        assert_eq!(deployers.by_service(tool), None);
        // everything else in the Swarm, its database included
        for other in [
            items[1].clone(),
            items[2].clone(),
            items[5].clone(),
            json!({ "name": "shop-x1", "replicas": 1 }),
            json!({ "Names": ["/shop-x1.1.abc"], "Labels": { "com.docker.swarm.service.name": "shop-x1", "com.docker.swarm.task.id": "abc" } }),
            json!({ "Name": "/shop-x1.1.abc", "Config": { "Labels": { "com.docker.swarm.task.id": "abc" } } }),
        ] {
            assert_eq!(deployers.by(&other), swarm, "{other}");
        }
        assert_eq!(deployers.by_service(&postgres), swarm);
        assert_eq!(by.name(), tool);
        assert_eq!(
            by.reason(),
            format!("deployed in the Swarm by {tool}, which runs there with the Docker socket: left to it")
        );
        assert_eq!(by.who(), format!("{tool}, which runs in the Swarm with the Docker socket"));
        // a container outside the Swarm, of the user's own stack, is nobody's
        assert_eq!(deployers.by(&inspected("jellyfin", "/opt/services/media", &["/mnt/storage/media"])), None);
    }
    // no deployer in the Swarm (a task with the socket alone, or deploying nothing): the user's
    for items in [
        vec![task("blog-x1", &[]), task("shop-x1", &[])],
        vec![task("viewer", &["/var/run/docker.sock"]), task("shop-x1", &[])],
    ] {
        let deployers = Deployers::of(&items);
        assert!(deployers.tools.is_empty(), "{items:?}");
        for item in &items {
            assert_eq!(deployers.by(item), None, "{item}");
        }
        assert_eq!(deployers.by_service("shop-x1"), None);
    }
}

/// A name the user gives an app another tool deploys is their choice, and stays: moi gives it none by
/// itself, `moi route edit … --port` (or `--on`) gives it one, and the daemon's looks keep it.
#[test]
fn a_name_the_owner_gives_an_app_another_tool_deploys_stays() {
    let s = Server::open("routes-deployed-chosen");
    s.keep();
    assert!(!s.file().contains("Host(`compass-ui-a5b6.home`)"), "not by itself: {}", s.file());
    let (code, out) = s.moi(&["route", "edit", "compass-ui-a5b6", "--port", "8080"]);
    assert!(code <= 1, "{out}");
    for _ in 0..2 {
        s.fixture.advance(std::time::Duration::from_secs(11 * 60));
        let kept = s.keep();
        assert!(kept.removed.is_empty(), "{kept:?}");
        assert!(s.file().contains("Host(`compass-ui-a5b6.home`)"), "{kept:?}\n{}", s.file());
    }
}

/// A route of moi's to an app another tool deploys (a swarm service's name) goes once, with the
/// reason, and is never written again.
#[test]
fn a_route_of_mois_to_an_app_another_tool_deploys_goes_once_with_the_reason() {
    let s = Server::open("routes-dokploy-app-goes");
    s.keep();
    let loaded = s.loaded();
    let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
    let db = s.db();
    let cx = routes::Cx { host: &s.host, loaded: &loaded, state: &state, db: &db };
    let opened = routes::open(&cx, &Docker::new(s.host.clone()), false).unwrap();
    let entry: routes::Entry = serde_json::from_value(json!({
        "name": "compass-ui.home", "public": false, "container": "compass-ui-a5b6",
        "to": {"container": {"name": "compass-ui-a5b6", "port": 80}}, "app": "compass-ui-a5b6", "who": "anyone",
    }))
    .unwrap();
    opened.proxy.put(&entry.route()).unwrap();
    assert!(s.file().contains("compass-ui.home"), "{}", s.file());
    s.host.changes().take();
    let kept = s.keep();
    assert_eq!(kept.removed, ["compass-ui.home"]);
    let changes = s.host.changes().take();
    let gone = changes.iter().find(|c| c.what.starts_with("route compass-ui.home")).expect("the change");
    assert_eq!(
        gone.why,
        "compass-ui-a5b6: deployed in the Swarm by dokploy, which runs there with the Docker socket: left to it"
    );
    assert_eq!(gone.before.as_deref(), Some("compass-ui.home → compass-ui-a5b6"));
    for _ in 0..2 {
        s.fixture.advance(std::time::Duration::from_secs(11 * 60));
        let kept = s.keep();
        assert!(kept.removed.is_empty(), "{kept:?}");
        assert!(!s.file().contains("compass-ui"), "{}", s.file());
    }
}

/// A container's label that answers a name moi routes, leading elsewhere, is said with the command
/// that asks; moi never changes a label, so a yes lets moi's route go first (asked no more), and a no
/// switches moi's name at home off.
#[test]
fn a_label_that_answers_a_name_moi_routes_is_asked_about_and_a_yes_puts_mois_route_first() {
    let labelled = |s: &Server| {
        let mut list: Value = serde_json::from_str(&s.fixture_docker("containers/json.json")).unwrap();
        for c in list.as_array_mut().unwrap() {
            if c["Names"][0] == "/jellyfin" {
                c["Labels"]["traefik.http.routers.other.rule"] = json!("Host(`seerr.home`)");
            }
        }
        s.fixture.set_docker("/containers/json", &list.to_string());
    };
    let doubles = |s: &Server, ask: bool| {
        let loaded = s.loaded();
        let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
        let db = s.db();
        let cx = routes::Cx { host: &s.host, loaded: &loaded, state: &state, db: &db };
        let opened = routes::open(&cx, &Docker::new(s.host.clone()), false).unwrap();
        if ask {
            routes::doubles::ask(&cx, &opened)
        } else {
            routes::doubles::look(&cx, &opened).iter().map(|d| d.line()).collect()
        }
    };
    let s = Server::open("routes-double-label");
    s.keep();
    assert!(s.file().contains("Host(`seerr.home`)"), "{}", s.file());
    labelled(&s);
    let said = doubles(&s, false);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with("seerr.home is answered by moi's route and by the label of jellyfin as well"),
        "{said:?}"
    );
    assert!(said[0].ends_with("`moi doctor` at a terminal asks which one stays"), "{said:?}");
    // a yes: moi's route goes first, the label is not touched, and it is not asked again
    s.fixture.answer("y");
    assert_eq!(doubles(&s, true), ["seerr.home: moi's route goes first now"]);
    let asked = s.fixture.asked().last().unwrap().split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(asked.contains("moi does not change a container's labels"), "{asked}");
    assert!(asked.ends_with("Let moi's route for seerr.home go first? [y/N]"), "{asked}");
    assert!(s.file().contains("priority:"), "{}", s.file());
    let changes = s.host.changes().take();
    let first = changes.iter().find(|c| c.what.starts_with("route seerr.home")).expect("the change");
    assert!(first.undo.as_deref().is_some_and(|u| u.starts_with("`moi route edit seerr.home --off`")), "{first:?}");
    assert!(doubles(&s, false).is_empty() && doubles(&s, true).is_empty());
    // a no on another server: moi's name at home goes, and the label alone answers it
    let s = Server::open("routes-double-label-no");
    s.keep();
    labelled(&s);
    s.fixture.answer("n");
    assert!(doubles(&s, true).is_empty());
    assert!(!s.file().contains("Host(`seerr.home`)"), "{}", s.file());
    assert!(s.book().off.contains(&"seerr".to_string()));
}

/// `route edit` of a public name with `--homepage` names the command that works, with the app's own
/// name at home written out, never a placeholder to fill in.
#[test]
fn homepage_on_a_public_name_names_the_apps_name_at_home() {
    let s = Server::open("routes-public-homepage");
    s.keep();
    let db = s.db();
    let mut book = Book::load(&db);
    let home = book.names.iter().find(|e| !e.public && !e.container.is_empty()).expect("a name at home").clone();
    book.names.push(routes::Entry { name: "requests.example.com".into(), public: true, ..home.clone() });
    book.save(&db);
    let (code, out) = s.moi(&["route", "edit", "requests.example.com", "--homepage", "no"]);
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains(&format!("`moi route edit {} --homepage no` changes the card of {}", home.name, home.container)),
        "{out}"
    );
    assert!(!out.contains('<'), "{out}");
}

/// Without a terminal, `route add` with no container names each command whole, for the containers
/// with a page, never a placeholder to fill in.
#[test]
fn route_add_without_a_container_names_each_command_whole() {
    let s = Server::open("routes-add-which");
    s.keep();
    let (code, out) = s.moi(&["route", "add", "--name", "books.example.com", "--yes"]);
    assert_ne!(code, 0, "{out}");
    assert!(out.contains("which container gets the name? `moi route add "), "{out}");
    assert!(!out.contains("<container>"), "{out}");
}

/// dokploy runs as a Swarm task, and after the user's yes moi's route answers dokploy.home in the
/// place of dokploy's own file, keyed by the service (`lan:dokploy`), never by the task's name, so
/// every look knows it as moi's own. Ten looks later the job is ok, with nothing to say, and the list
/// names the service.
#[test]
fn mois_route_for_a_swarm_service_in_anothers_place_is_its_own_at_every_look() {
    let s = Server::open("routes-swarm-over");
    // the file that answers dokploy.home is one moi did not make, and leads outside Docker
    s.write(
        &format!("{DYNAMIC}/dokploy.yml"),
        "http:\n  routers:\n    dokploy-router:\n      rule: Host(`dokploy.home`)\n      service: dokploy-service\n  services:\n    dokploy-service:\n      loadBalancer:\n        servers:\n          - url: http://192.168.1.20:3000\n",
        0o644,
    );
    let kept = s.keep();
    assert!(kept.waiting.iter().any(|p| p.contains("dokploy.home is answered already by")), "{kept:?}");
    s.fixture.answer("y");
    let (code, out) = s.moi(&["route", "edit", "dokploy.home"]);
    assert_eq!(code, 0, "{out}");
    assert!(s.file().contains("\"key\":\"lan:dokploy\"") || s.file().contains("lan:dokploy"), "{}", s.file());
    for _ in 0..10 {
        let kept = s.keep();
        assert!(kept.problems.is_empty(), "{kept:?}");
        assert!(!kept.waiting.iter().any(|p| p.contains("dokploy.home")), "{kept:?}");
    }
    let (_, list) = s.moi(&["route", "list"]);
    let row = list.lines().find(|l| l.contains("dokploy.home")).unwrap_or_else(|| panic!("{list}"));
    assert!(row.contains("dokploy ") && !row.contains("dokploy.1."), "{list}");
    assert!(!list.contains("without a name:\n  dokploy"), "{list}");
}

/// `route remove`'s undo is the one `moi route add` that makes the name again as it was: the container
/// and every setting a flag gave it. Run as printed, it gives the same route in the proxy, the same
/// sign-in (none, for `--who anyone`), the same record and the same kind of monitor.
#[test]
fn route_removes_undo_run_as_printed_makes_the_same_name_again() {
    let s = Server::open("routes-remove-undo");
    s.public();
    let (code, out) =
        s.moi(&["route", "add", "seerr", "--name", "media-requests", "--who", "anyone", "--block", "/admin", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let entry = |s: &Server| s.book().names.into_iter().find(|e| e.public && e.name == NAME);
    let made = entry(&s).expect("the public name");
    let route = |s: &Server| s.file().lines().filter(|l| l.contains(NAME)).map(str::to_string).collect::<Vec<_>>();
    let routed = route(&s);
    let records = s.api.records_of(NAME).len();
    let (code, out) = s.moi(&["route", "remove", NAME]);
    assert_eq!(code, 0, "{out}");
    assert!(entry(&s).is_none());
    let flat = out.split_whitespace().collect::<Vec<_>>().join(" ");
    let at = flat.find(&format!("route {NAME} in the reverse proxy")).unwrap_or_else(|| panic!("{out}"));
    let undo = flat[at..].split("undo: `").nth(1).unwrap().split('`').next().unwrap().to_string();
    assert!(undo.starts_with("moi route add seerr --name media-requests.example.com --port "), "{undo}");
    assert!(undo.contains("--who anyone") && undo.contains("--block /admin"), "{undo}");
    // the words a shell gives the command: single quotes hold a word together
    let mut words: Vec<String> = Vec::new();
    let (mut word, mut quoted, mut any) = (String::new(), false, false);
    for c in undo.chars() {
        match c {
            '\'' => (quoted, any) = (!quoted, true),
            ' ' if !quoted => {
                if any || !word.is_empty() {
                    words.push(std::mem::take(&mut word));
                }
                any = false;
            }
            c => word.push(c),
        }
    }
    words.push(word);
    let args: Vec<&str> = words.iter().skip(1).map(String::as_str).collect();
    // the program of the tunnel went with moi's last public name: the fixture has it again
    s.write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
    let (code, out) = s.moi(&args);
    assert_eq!(code, 0, "{undo}\n{out}");
    let again = entry(&s).expect("made again");
    assert_eq!(
        (again.container.as_str(), again.who, &again.blocked, &again.to, again.health.as_str(), &again.keyword),
        (made.container.as_str(), made.who, &made.blocked, &made.to, made.health.as_str(), &made.keyword)
    );
    assert_eq!(route(&s), routed);
    assert_eq!(s.api.records_of(NAME).len(), records);
    assert!(s.api.app(NAME).is_none(), "no sign-in for a name anyone may open");
}

/// A public name of moi's has its own monitor, which asks it from outside; the services check leaves
/// it out of its edge section, so one problem gives one alert, and says how many it left to their own
/// monitors.
#[test]
fn a_public_name_with_its_own_monitor_is_left_out_of_the_services_edge_section() {
    let s = Server::open("routes-own-monitor-edge");
    let (_, before) = s.moi(&["check", "services"]);
    assert!(!before.contains("a monitor of"), "{before}");
    let db = s.db();
    let mut book = Book::load(&db);
    book.names.push(routes::Entry {
        name: "notes.example.com".into(),
        public: true,
        container: "notes".into(),
        to: cestmoi::proxy::To::Container { name: "notes".into(), port: 3000 },
        app: "Notes".into(),
        who: routes::Who::Anyone,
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
        direct: false,
    });
    book.save(&db);
    let (_, after) = s.moi(&["check", "services"]);
    assert!(!after.contains("public:notes.example.com"), "{after}");
    assert!(after.contains("1 has a monitor of its own"), "{after}");
}

/// Docker is stopped, and with it the proxy moi would write into: that is no server without one.
#[test]
fn a_docker_that_is_away_is_not_a_server_without_a_proxy() {
    let s = Server::open("routes-no-docker");
    s.public();
    let gone = || Err(std::io::Error::from(std::io::ErrorKind::ConnectionRefused));
    s.fixture.set_unix(Path::new(cestmoi::docker::DEFAULT_SOCKET), Arc::new(gone));
    let (code, out) = s.moi(&["route", "add", "seerr", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("Docker does not answer") && !out.contains("route proxy install"), "{out}");
}
