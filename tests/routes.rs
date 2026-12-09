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
const DOMAIN: &str = "example.com";
const EMAIL: &str = "owner@example.com";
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
    fn open(test: &str) -> Self {
        let overlay = common::scratch(test);
        let fixture =
            Arc::new(FixtureHost::open(&common::fixture_dir("cestmoi")).unwrap().with_overlay(&overlay).unwrap());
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

    /// A file of the fixture server that is no longer there.
    fn gone(&self, path: &str) {
        self.write(path, "", 0o644);
        self.host.remove_file(Path::new(path)).unwrap();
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
        let why = format!(
            "  {one}: it shares the network of gluetun with {other}, and both say port 8080 is theirs: `moi route edit {one}.home --port <port>` says which is its own\n"
        );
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
    let mut inspect: Value =
        serde_json::from_str(&s.fixture_docker(&format!("containers/{}/json.json", s.id_of(id)))).unwrap();
    inspect["NetworkSettings"]["Networks"]["homelab"] =
        json!({ "IPAddress": "172.19.0.99", "NetworkID": s.network("homelab") });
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

const NAME: &str = "media-requests.example.com";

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

    fn add(&self) -> (u8, String) {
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

    /// `route add` by the owner at a terminal, every value said by a flag: what is left to ask is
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
        out.ends_with(
            "next: `moi route test media-requests.example.com` follows the name from outside to the container\n"
        ),
        "{out}"
    );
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
    let said =
        "media-requests.example.com is a name of moi's already: `moi route edit media-requests.example.com` changes it";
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
        out.ends_with("Nothing was changed. `moi route add` at a terminal asks whether moi's replaces it"),
        "{out}"
    );
    assert_eq!(s.api.changes(), Vec::<String>::new(), "{out}");
    // and a no changes nothing
    let (code, out) = s.add_at_a_terminal(&["n"]);
    assert_eq!((code, out.as_str()), (0, "nothing was changed\n"));
    assert_eq!(s.api.changes(), Vec::<String>::new(), "{out}");

    let (code, out) = s.add_at_a_terminal(&["y", "y"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(s.fixture.asked().len(), 3, "{:#?}", s.fixture.asked());
    assert!(s.fixture.asked()[1].ends_with(
        "Replace it with moi's? (A copy is kept; moi's sign-in is in force before the old one goes.) [y/N] "
    ));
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
    assert!(out.contains("the name is off the air until moi's stands"), "{out}");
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
    assert!(out.contains("the proxy does not answer for media-requests.example.com"), "{out}");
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
    assert!(s.api.tunnel("moi-cestmoi").is_none(), "{out}");
}

#[test]
fn a_name_that_is_taken_is_refused_or_asked_about() {
    let s = Server::open("routes-public-taken");
    s.public();
    // a name a Dokploy application serves is Dokploy's
    let (code, out) = s.moi(&["route", "add", "supabase-envoy", "--name", "database", "--email", EMAIL, "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert_eq!(
        out,
        "database.example.com is served by Dokploy's application database (/etc/dokploy/traefik/dynamic/database.yml): the name is Dokploy's. Take the domain off the application there, or give this app another name"
    );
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
        out.starts_with("media.example.com is answered in the proxy by a route moi did not make (media.example.com → container jellyfin (label of jellyfin)); nothing was changed."),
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
    assert!(asked[0].starts_with(said.trim_end()) && asked[0].contains("home"), "{asked:#?}");
    assert_eq!(s.api.changes(), Vec::<String>::new());
    let (code, out) = s.moi(&[&add[..], &["--video", "public", "--yes"]].concat());
    assert_eq!(code, 0, "{out}");
    assert!(s.file().contains("Host(`books.example.com`)"), "{out}");
}

#[test]
fn a_public_name_is_edited_and_renamed() {
    let s = Server::open("routes-public-edit");
    s.public();
    assert_eq!(s.add().0, 0);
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
    assert!(out.contains("open to everybody, without Access in front and without a line in its log"), "{out}");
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
    // the owner took these domains off their Dokploy applications first: a name Dokploy serves is refused
    for app in ["bookorbit", "database"] {
        s.gone(&format!("{DYNAMIC}/{app}.yml"));
    }
    s.keep();
    let seven = "/auth/v1/,/rest/v1/,/graphql/v1/,/realtime/v1/,/storage/v1/,/functions/v1/,/analytics/v1/";
    let only = "/status/,/assets/,/api/status-page/,/upload/,/icon.svg";
    // (container, the flags, what the owner answers at the terminal)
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
        assert!(out.contains("in the proxy, over HTTPS only\n"), "{container}: {out}");
    }
    // the editor runs on the server itself, behind devbox's gateway: what `moi devbox up` adds
    let loaded = s.loaded();
    let state = cestmoi::state::StateDir::new(loaded.config.state.dir.clone());
    let db = s.db();
    let cx = routes::Cx { host: &s.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(s.host.clone());
    let code = routes::public::Asked {
        name: Some("code.example.com".to_string()),
        on_host: Some((8080, "devbox".to_string())),
        who: Some(routes::Who::Me),
        health: Some("/__devbox/health".to_string()),
        open: Some("none".to_string()),
        yes: true,
        ..routes::public::Asked::default()
    };
    let routes::public::Planned::Go(plan) = routes::public::plan(&cx, &docker, &code).unwrap() else {
        panic!("the editor's name was not planned")
    };
    routes::public::apply(&cx, &routes::open(&cx, &docker, false).unwrap(), &plan).unwrap();
    assert_eq!(seen.lock().unwrap().open, Vec::<String>::new());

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
        let (status, more) = if behind_access && path != open {
            (302, "Location: https://FAKEteam.cloudflareaccess.com/cdn-cgi/access/login/x\r\n")
        } else {
            (200, "")
        };
        format!("HTTP/1.1 {status} X\r\nCF-RAY: FAKEray-AMS\r\n{more}Content-Length: 0\r\nConnection: close\r\n\r\n")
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
    // a name on the LAN has two stages
    let (code, out) = s.moi(&["route", "test", "bazarr.home"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("proxy") && out.contains("container") && !out.contains("DNS"), "{out}");
    assert_eq!(s.moi(&["route", "test", "nothing.home"]).0, 2);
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
    let sites = after.services.iter().find(|line| line.name == "sites").unwrap();
    assert_eq!(sites.says, "13 at home, 1 public, 1 not working", "{sites:?}");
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
            "Nginx Proxy Manager runs here, and moi has no login for it. `moi route list` at a terminal asks for it"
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
    assert!(s.fixture.asked()[0].contains("Users → Add User"), "{:#?}", s.fixture.asked());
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
