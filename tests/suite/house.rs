//! The house (ARCHITECTURE.md § The house): the certificate for the names answered at home, AdGuard
//! Home's rewrites, the editor's name at home, and the server's own DNS servers. Cloudflare's API and
//! AdGuard Home are the fakes in `tests/fakes/`, Traefik is played from moi's files as in
//! `tests/suite/routes.rs`, and `lego` is played by a command that writes the files the real one would.
//! The real ones are in `tests/adguard_it.rs` and `tests/certificate_it.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::adguard;
use crate::fakes::cloudflare;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use adguard::FakeAdGuard;
use cestmoi::certificate::{self, LEGO};
use cestmoi::cli;
use cestmoi::cloudflare::tunnel;
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host, HttpHandler};
use cestmoi::house;
use cestmoi::routes::{self, Book};
use cloudflare::FakeCloudflare;
use serde_json::{Value, json};

const DYNAMIC: &str = "/etc/dokploy/traefik/dynamic";
const EMAIL: &str = "owner@example.com";
const ADDRESS: &str = "192.168.1.10";
const ROUTES: &str = "default via 192.168.1.1 dev eth0 proto dhcp src 192.168.1.10 metric 100\n192.168.1.0/24 dev eth0 proto kernel scope link src 192.168.1.10 metric 100\n";
const NAME: &str = "video.example.com";
/// 2027-01-02 00:00 UTC: a day into the life of the certificate in `tests/fixtures/certificate/`,
/// which holds from 2027-01-01 to 2027-04-01 for code.example.com and video.example.com.
const NOW: u64 = 1_798_848_000;
const DAY: u64 = 86_400;
const UNTIL: i64 = 1_806_537_600;

fn fixture_certificate() -> String {
    std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/certificate/example.crt"))
        .unwrap()
}

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    api: FakeCloudflare,
    adguard: FakeAdGuard,
    /// What the played `lego` does when it is run: `Some(text)` writes a certificate, `None` fails.
    lego: Arc<Mutex<Option<String>>>,
}

fn answer(status: u16, body: &str) -> Vec<u8> {
    format!(
        "HTTP/1.1 {status} X\r\nContent-Type: text/html\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
    .into_bytes()
}

/// Traefik as far as moi asks it: the probe path of a route of moi's answers 418, a name it has a
/// router for 200, anything else 404.
fn played_traefik(overlay: PathBuf) -> HttpHandler {
    Arc::new(move |_, raw| {
        let text = String::from_utf8_lossy(raw);
        let path = text.lines().next().unwrap_or_default().split(' ').nth(1).unwrap_or_default().to_string();
        let name = text.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap_or_default().trim().to_string();
        let loaded = std::fs::read_to_string(overlay.join(&DYNAMIC[1..]).join("moi.yml")).unwrap_or_default();
        let status = if loaded.contains(&format!("Host(`{name}`) && Path(`{path}`)")) {
            418
        } else if loaded.contains(&format!("Host(`{name}`)")) {
            200
        } else {
            404
        };
        answer(status, "")
    })
}

impl Server {
    /// The atlas server on 192.168.1.10 with a token for example.com, an AdGuard Home moi uses and
    /// has the login of, and a `lego` that makes the fixture's certificate.
    fn open(test: &str) -> Self {
        Self::open_with(test, &[0])
    }

    /// … whose `lego` ends its runs with these codes, one after the other; the last one stays.
    fn open_with(test: &str, lego_ends: &[i32]) -> Self {
        let overlay = common::scratch(test);
        let fixture =
            Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
        for door in ["127.0.0.1:80", "127.0.0.1:443"] {
            fixture.set_http_at(door, played_traefik(overlay.clone()));
        }
        fixture.set_now(UNIX_EPOCH + Duration::from_secs(NOW));
        fixture.add_command("ip route", 0, ROUTES);
        let api = FakeCloudflare::new();
        api.serve(&fixture);
        let adguard = FakeAdGuard::new();
        adguard.state().upstream = true;
        adguard.serve(&fixture, "127.0.0.1:8085");
        adguard.serve_dns(&fixture, &format!("{ADDRESS}:53"));
        let s = Self {
            host: fixture.clone(),
            fixture,
            api,
            adguard,
            lego: Arc::new(Mutex::new(Some(fixture_certificate()))),
        };
        s.write("/opt/services/adguard/conf/AdGuardHome.yaml", "http:\n  address: 0.0.0.0:8085\n", 0o600);
        let secrets = s.read("/etc/moi/secrets.toml");
        s.write(
            "/etc/moi/secrets.toml",
            &format!(
                "{secrets}cloudflare_api_token = \"{}\"\nadguard_password = \"{}\"\n",
                cloudflare::API_TOKEN,
                adguard::PASSWORD
            ),
            0o600,
        );
        let config = s.read("/etc/moi/moi.toml");
        s.write(
            "/etc/moi/moi.toml",
            &format!(
                "{config}\n[cloudflare]\ndomain = \"example.com\"\n\n[adguard]\nusername = \"{}\"\npassword = \"secret:adguard_password\"\n",
                adguard::USERNAME
            ),
            0o644,
        );
        s.write(&tunnel::PROGRAM.path().to_string_lossy(), "", 0o755);
        for command in [
            "systemctl daemon-reload",
            "systemctl enable moi-tunnel.service",
            "systemctl restart moi-tunnel.service",
            "systemctl disable --now moi-tunnel.service",
            "systemctl is-active --quiet moi-tunnel.service",
        ] {
            s.fixture.add_command(command, 0, "");
        }
        cloudflare::serve_metrics(&s.fixture, "127.0.0.1:20241", 4);
        // Let's Encrypt may make certificates for the domain: no CAA record says otherwise
        s.caa("nothing", json!([]));
        // the played lego: there already, and what it writes when it is run
        let program = LEGO.path().to_string_lossy().into_owned();
        s.write(&program, "", 0o755);
        for code in lego_ends {
            s.fixture.add_command_then(&format!("{program} run..."), *code, "the played lego\n");
        }
        let (host, lego) = (s.host.clone(), s.lego.clone());
        let made = Path::new(&s.loaded().config.state.dir).join("certificate/lego/certificates");
        s.fixture.on_command(
            &format!("{program} run..."),
            Arc::new(move || {
                if let Some(text) = lego.lock().unwrap().as_ref() {
                    host.create_dir_all(&made, 0o700).unwrap();
                    host.write(&made.join("code.example.com.crt"), text.as_bytes(), 0o600).unwrap();
                    host.write(&made.join("code.example.com.key"), b"FAKE key\n", 0o644).unwrap();
                    host.write(&made.join("video.example.com.crt"), text.as_bytes(), 0o600).unwrap();
                    host.write(&made.join("video.example.com.key"), b"FAKE key\n", 0o644).unwrap();
                } else {
                    // what the script lego calls keeps of a proof that failed
                    let said = made.join("../../dns-proof.said");
                    host.write(&said, b"error: Cloudflare did not answer\nmore of it\n", 0o600).unwrap();
                }
            }),
        );
        let mut record = house::kept(&s.db());
        record.in_use = true;
        house::keep(&s.db(), &record);
        s
    }

    /// The CAA records of the name `at`, as the resolver moi asks gives them; no other name has any.
    fn caa(&self, at: &'static str, records: Value) {
        let handler: HttpHandler = Arc::new(move |_, raw| {
            let asked = String::from_utf8_lossy(raw).contains(&format!("name={at}&"));
            let body = if asked { json!({ "Status": 0, "Answer": records }) } else { json!({ "Status": 0 }) };
            let body = body.to_string();
            format!(
                "HTTP/1.1 200 X\r\nContent-Type: application/dns-json\r\nContent-Length: {}\r\n\r\n{body}",
                body.len()
            )
            .into_bytes()
        });
        self.fixture.set_http_at("cloudflare-dns.com:443", handler);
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

    fn there(&self, path: &str) -> bool {
        self.host.exists(Path::new(path))
    }

    fn loaded(&self) -> cestmoi::config::Loaded {
        cestmoi::config::load(self.host.as_ref(), &cestmoi::config::Paths::new("/etc/moi/moi.toml".into(), None))
            .unwrap()
    }

    fn state(&self) -> cestmoi::state::StateDir {
        cestmoi::state::StateDir::new(self.loaded().config.state.dir.clone())
    }

    fn db(&self) -> cestmoi::state::db::Db {
        let state = self.state();
        state.ensure(self.host.as_ref()).unwrap();
        state.open_db(self.host.as_ref()).unwrap()
    }

    /// With a context for the modules that take one.
    fn with<T>(&self, work: impl FnOnce(&routes::Cx<'_>, &Docker) -> T) -> T {
        let (loaded, state, db) = (self.loaded(), self.state(), self.db());
        let cx = routes::Cx { host: &self.host, loaded: &loaded, state: &state, db: &db };
        work(&cx, &Docker::new(self.host.clone()))
    }

    /// The daemon's look.
    fn look(&self) -> house::Looked {
        self.with(house::look)
    }

    /// A public name for seerr that AdGuard Home answers at home.
    fn add(&self) -> (u8, String) {
        self.moi(&["route", "add", "seerr", "--name", "video", "--email", EMAIL, "--at-home", "direct", "--yes"])
    }

    fn lego_runs(&self) -> Vec<String> {
        let program = LEGO.path().to_string_lossy().into_owned();
        self.fixture.commands_run().into_iter().filter(|line| line.starts_with(&program)).collect()
    }

    fn at(&self, days: u64) {
        self.fixture.set_now(UNIX_EPOCH + Duration::from_secs(NOW + days * DAY));
    }

    fn facts(&self) -> cestmoi::screen::Facts {
        let loaded = self.loaded();
        cestmoi::screen::gather(&self.host, &loaded.config, &self.state(), &self.db(), &loaded.masker)
    }
}

fn pair(name: &str) -> (String, String) {
    (name.to_string(), ADDRESS.to_string())
}

// ------------------------------------------------------------------------------------ the certificate

#[test]
fn a_certificates_names_and_dates_are_read_from_the_file_itself() {
    let (from, until, names) = certificate::read(&fixture_certificate()).expect("a certificate");
    assert_eq!((from, until), (1_798_761_600, UNTIL));
    assert_eq!(names, ["code.example.com", "video.example.com"]);
    assert_eq!(certificate::date(until), "2027-04-01");
    assert_eq!(certificate::read("-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n"), None);
    assert_eq!(certificate::read("not a certificate"), None);
}

#[test]
fn a_name_at_home_gets_a_certificate_and_adguard_answers_it_only_once_the_proxy_has_it() {
    let s = Server::open("house-certificate");
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    // both are recorded as changes, the certificate before AdGuard Home's answer
    let said = flat(&out);
    let certificate = said
        .find("- certificate in Traefik (dokploy-traefik): none → from Let's Encrypt for code.example.com, video.example.com, until 2027-04-01")
        .unwrap_or_else(|| panic!("{out}"));
    let answer = said
        .find(&format!("- DNS rewrite {NAME}: none: AdGuard Home had no rewrite for {NAME} → devices at home that ask for {NAME} get {ADDRESS}, this server"))
        .unwrap_or_else(|| panic!("{out}"));
    assert!(certificate < answer, "{out}");
    // Traefik: moi's own file beside the routes, the key for root only
    let file = s.read(&format!("{DYNAMIC}/moi-certificate.yml"));
    assert!(file.starts_with("# Written by moi"), "{file}");
    assert!(file.contains("certFile: ") && file.contains("keyFile: "), "{file}");
    assert_eq!(s.read(&format!("{DYNAMIC}/moi-certificate.crt")), fixture_certificate());
    let key = s.host.metadata(Path::new(&format!("{DYNAMIC}/moi-certificate.key"))).unwrap();
    assert_eq!(key.mode & 0o777, 0o600);
    // the house: the two names for the ending, and the public name
    assert_eq!(s.adguard.rewrites(), [pair("*.home"), pair("home"), pair(NAME)]);
    // one run of lego, for the name, with the proof through moi: the token is in nothing it gets
    let runs = s.lego_runs();
    assert_eq!(runs.len(), 1, "{runs:#?}");
    assert!(runs[0].contains("--dns exec") && runs[0].ends_with(&format!("--domains {NAME}")), "{runs:#?}");
    assert!(runs[0].contains("--email owner@example.com"), "{runs:#?}");
    let state = s.loaded().config.state.dir.clone();
    let hook = s.read(&format!("{state}/certificate/dns-proof"));
    assert!(hook.contains("certificate dns \"$@\""), "{hook}");
    for text in [&hook, &runs[0], &file] {
        assert!(!text.contains(cloudflare::API_TOKEN), "{text}");
    }
    // written down, and the screen has nothing to say about it
    let kept = certificate::kept(&s.db());
    assert_eq!((kept.not_after, kept.problem.clone()), (UNTIL, None), "{kept:?}");
    let facts = s.facts();
    assert!(!facts.waiting.iter().any(|w| w.what.contains("certificate")), "{:?}", facts.waiting);
    assert!(!facts.problems.iter().any(|p| p.what.contains("certificate")), "{:?}", facts.problems);
    // the daemon's look changes nothing and asks Let's Encrypt nothing
    let looked = s.look();
    assert_eq!(looked.problems, Vec::<String>::new());
    assert_eq!(s.lego_runs().len(), 1);
    let (code, status) = s.moi(&["certificate", "status"]);
    assert_eq!(code, 0, "{status}");
    assert!(status.contains("2027-04-01"), "{status}");
}

#[test]
fn without_a_certificate_the_name_keeps_going_through_cloudflare_and_the_reason_waits_on_the_screen() {
    let s = Server::open_with("house-certificate-fails", &[1, 0]);
    *s.lego.lock().unwrap() = None;
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    let why = "its proof could not be made: error: Cloudflare did not answer";
    assert!(out.contains(&format!("  NOT done: Let's Encrypt gave no certificate for {NAME}: {why}")), "{out}");
    // the name stands and is public; at home it is answered like anywhere else
    assert!(s.read(&format!("{DYNAMIC}/moi.yml")).contains(&format!("Host(`{NAME}`)")));
    assert_eq!(s.adguard.rewrites(), [pair("*.home"), pair("home")]);
    assert!(!s.there(&format!("{DYNAMIC}/moi-certificate.yml")));
    let facts = s.facts();
    let waits: Vec<&str> = facts.waiting.iter().map(|w| w.what.as_str()).collect();
    assert!(waits.contains(&"the certificate for the names at home could not be made, see"), "{waits:?}");
    // Let's Encrypt counts failures: the next look does not ask again, half a day later it does
    s.look();
    assert_eq!(s.lego_runs().len(), 1);
    s.fixture.advance(Duration::from_secs(13 * 3600));
    *s.lego.lock().unwrap() = Some(fixture_certificate());
    let looked = s.look();
    assert_eq!(looked.problems, Vec::<String>::new());
    assert_eq!(s.lego_runs().len(), 2);
    assert_eq!(s.adguard.rewrites(), [pair("*.home"), pair("home"), pair(NAME)]);
    assert!(!s.facts().waiting.iter().any(|w| w.what.contains("certificate")));
}

#[test]
fn the_daemon_renews_with_a_third_of_the_life_left_and_the_screen_says_when_that_fails() {
    let s = Server::open_with("house-certificate-renews", &[0, 1]);
    assert_eq!(s.add().0, 0);
    // 59 days of its 90 gone: not due
    s.at(58);
    s.look();
    assert_eq!(s.lego_runs().len(), 1);
    // 29 days left: due, and Let's Encrypt gives nothing. What an earlier run left is no new certificate
    s.at(60);
    let looked = s.look();
    assert_eq!(s.lego_runs().len(), 2);
    assert!(looked.problems.iter().any(|p| p.starts_with("Let's Encrypt gave no certificate")), "{looked:?}");
    // the one in the proxy stays, and so does AdGuard Home's answer
    assert_eq!(s.read(&format!("{DYNAMIC}/moi-certificate.crt")), fixture_certificate());
    assert!(s.adguard.rewrites().contains(&pair(NAME)));
    let quiet = s.facts();
    assert!(!quiet.waiting.iter().any(|w| w.what.contains("certificate")), "29 days left: {:?}", quiet.waiting);
    // 19 days left: it waits
    s.at(70);
    let facts = s.facts();
    let waits: Vec<(&str, &str)> = facts.waiting.iter().map(|w| (w.what.as_str(), w.command.as_str())).collect();
    assert!(
        waits.contains(&("the certificate runs out in 19 days and was not renewed, see", "moi certificate status")),
        "{waits:?}"
    );
    assert!(!facts.problems.iter().any(|p| p.what.contains("certificate")), "{:?}", facts.problems);
    // 6 days left: a problem, with the command that tries now
    s.at(83);
    let facts = s.facts();
    let problem = facts.problems.iter().find(|p| p.command == "moi certificate renew").expect("a problem");
    assert!(
        problem.what.starts_with("the certificate for code.example.com, video.example.com runs out in 6 days and was not renewed: Let's Encrypt gave no certificate"),
        "{problem:?}"
    );
    assert!(!facts.waiting.iter().any(|w| w.what.contains("certificate")), "{:?}", facts.waiting);
    let (code, status) = s.moi(&["certificate", "status"]);
    assert_eq!(code, 1, "{status}");
}

#[test]
fn the_certificate_goes_with_the_last_name_and_nobody_elses_is_touched() {
    let s = Server::open("house-certificate-goes");
    // the default certificate, as somebody set it up for Traefik
    let theirs = format!("{DYNAMIC}/certs.yml");
    let default = "tls:\n  stores:\n    default:\n      defaultCertificate:\n        certFile: /certs/own.crt\n        keyFile: /certs/own.key\n";
    s.write(&theirs, default, 0o644);
    assert_eq!(s.add().0, 0);
    assert_eq!(s.read(&theirs), default);
    // switched off for a TV that does not take it: AdGuard Home's answer goes at once
    let (code, out) = s.moi(&["route", "edit", NAME, "--at-home", "cloudflare", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(
        flat(&out).contains(&format!(
            "- DNS rewrite {NAME}: devices at home that ask for {NAME} get {ADDRESS} → gone; because nothing of moi's is called {NAME} any more"
        )),
        "{out}"
    );
    assert_eq!(s.adguard.rewrites(), [pair("*.home"), pair("home")]);
    for file in ["moi-certificate.yml", "moi-certificate.crt", "moi-certificate.key"] {
        assert!(!s.there(&format!("{DYNAMIC}/{file}")), "{file}");
    }
    assert_eq!(certificate::kept(&s.db()), certificate::Kept::default());
    assert_eq!(s.read(&theirs), default);
    assert!(s.read(&format!("{DYNAMIC}/moi.yml")).contains(&format!("Host(`{NAME}`)")), "the name itself stays");
    assert_eq!(Book::load(&s.db()).entry(NAME).unwrap().home, Some(false));
}

#[test]
fn caa_records_that_shut_lets_encrypt_out_are_said_before_it_is_asked() {
    let s = Server::open("house-caa");
    s.caa("example.com", json!([{ "name": "example.com", "type": 257, "data": "0 issue \"ca.example.net\"" }]));
    let (code, out) = s.add();
    assert_eq!(code, 0, "{out}");
    assert!(
        flat(&out).contains("NOT done: example.com's CAA records (which say who may make certificates for it) let only ca.example.net make them, and not Let's Encrypt. In a browser: https://dash.cloudflare.com → the domain → DNS → Records → Add record, with Type CAA, Name example.com, Flags 0, Tag \"Only allow specific hostnames\""),
        "{out}"
    );
    assert_eq!(s.lego_runs(), Vec::<String>::new());
    // Let's Encrypt among them, or records that only speak of wildcards and mail: fine
    for answer in [
        json!([{ "type": 257, "data": "0 issue \"ca.example.net\"" }, { "type": 257, "data": "0 issue \"letsencrypt.org; validationmethods=dns-01\"" }]),
        json!([{ "type": 257, "data": "0 iodef \"mailto:owner@example.com\"" }]),
    ] {
        s.caa("example.com", answer);
        assert_eq!(certificate::caa(&s.host, NAME), Ok(()));
    }
    // a resolver that cannot be asked stops nothing
    s.fixture.set_http_at("cloudflare-dns.com:443", Arc::new(|_, _| answer(500, "")));
    assert_eq!(certificate::caa(&s.host, NAME), Ok(()));
}

#[test]
fn the_proof_is_a_record_moi_makes_and_removes_itself_and_no_other() {
    let s = Server::open("house-proof");
    let proof = "_acme-challenge.video.example.com.";
    let other = s.api.add(json!({ "type": "TXT", "name": "_acme-challenge.video.example.com", "content": "\"somebody else's\"", "ttl": 60 }));
    let loaded = s.loaded();
    certificate::dns_proof(&s.host, &loaded, "present", proof, "FAKEproofvalue").unwrap();
    let records = s.api.records_of("_acme-challenge.video.example.com");
    assert_eq!(records.len(), 2, "{records:#?}");
    let mine = records.iter().find(|r| r["content"] == "\"FAKEproofvalue\"").expect("moi's record");
    assert_eq!((mine["type"].as_str(), mine["ttl"].as_u64()), (Some("TXT"), Some(60)));
    // asked twice, made once
    certificate::dns_proof(&s.host, &loaded, "present", proof, "FAKEproofvalue").unwrap();
    assert_eq!(s.api.records_of("_acme-challenge.video.example.com").len(), 2);
    certificate::dns_proof(&s.host, &loaded, "cleanup", proof, "FAKEproofvalue").unwrap();
    let left = s.api.records_of("_acme-challenge.video.example.com");
    assert_eq!(left.len(), 1, "{left:#?}");
    assert_eq!(left[0]["id"], other.as_str());
    // the command lego calls, and what it is never used for
    assert_eq!(s.moi(&["certificate", "dns", "present", proof, "FAKEproofvalue"]).0, 0);
    assert_eq!(s.moi(&["certificate", "dns", "cleanup", proof, "FAKEproofvalue"]).0, 0);
    // the value is random text of letters, digits, _ and -: one in 64 begins like an option
    assert_eq!(s.moi(&["certificate", "dns", "present", proof, "-GFAKEproofvalue"]).0, 0);
    assert_eq!(s.moi(&["certificate", "dns", "cleanup", proof, "--FAKEproofvalue"]).0, 0);
    let (code, out) = s.moi(&["certificate", "dns", "present", "www.example.com.", "x"]);
    assert_eq!((code, out.as_str()), (2, "www.example.com is not the name of a certificate's proof"));
    assert_eq!(s.api.records_of("www.example.com"), Vec::<Value>::new());
}

// ---------------------------------------------------------------------------------- AdGuard's answers

#[test]
fn a_rewrite_moi_did_not_make_is_asked_about_and_never_changed_without_a_yes() {
    let s = Server::open("house-rewrite-theirs");
    s.adguard.add_rewrite("*.home", "192.168.1.77");
    // nobody to ask: left open, nothing changed
    let synced = s.with(|cx, docker| house::sync(cx, docker, None));
    assert_eq!(
        synced.open,
        [
            "AdGuard Home answers *.home with 192.168.1.77, which moi did not make: `moi init adguard` on this server, at a terminal, asks whether 192.168.1.10 takes its place"
        ]
    );
    assert_eq!(s.adguard.rewrites(), [("*.home".to_string(), "192.168.1.77".to_string()), pair("home")]);
    // a no is remembered and not asked again
    let mut asked = Vec::new();
    let mut no = |name: &str, to: &[String], address: &str| {
        asked.push(format!("{name} {} {address}", to.join(",")));
        Some(false)
    };
    let synced = s.with(|cx, docker| house::sync(cx, docker, Some(&mut no)));
    assert_eq!(synced.lines, ["kept: AdGuard Home answers *.home with 192.168.1.77"]);
    assert_eq!(asked, ["*.home 192.168.1.77 192.168.1.10"]);
    let synced = s.with(|cx, docker| house::sync(cx, docker, Some(&mut |_, _, _| panic!("asked again"))));
    assert_eq!((synced.lines.len(), synced.open.len()), (0, 0), "{synced:?}");
    assert_eq!(s.adguard.rewrites()[0].1, "192.168.1.77");
}

#[test]
fn after_a_yes_the_other_rewrite_goes_into_the_archive_and_mois_takes_its_place() {
    let s = Server::open("house-rewrite-replaced");
    s.adguard.add_rewrite("home", "192.168.1.77");
    let synced = s.with(|cx, docker| house::sync(cx, docker, Some(&mut |_, _, _| Some(true))));
    assert_eq!(synced.problems, Vec::<String>::new());
    // the change, with how it was, how it is, the copy and the way back
    let changes = s.host.changes().take();
    let replaced = changes
        .iter()
        .find(|c| c.what == "DNS rewrite home" && c.before.is_some())
        .unwrap_or_else(|| panic!("{changes:?}"));
    assert_eq!(replaced.before.as_deref(), Some("devices at home that ask for home get 192.168.1.77"));
    assert_eq!(replaced.after.as_deref(), Some("they get 192.168.1.10, this server"));
    assert!(replaced.copy.as_deref().is_some_and(|c| c.contains("/archive/house/")), "{replaced:?}");
    let mut rewrites = s.adguard.rewrites();
    rewrites.sort();
    assert_eq!(rewrites, [pair("*.home"), pair("home")]);
    let archive = s.state().archive().join("house");
    let copies = s.host.read_dir(&archive).unwrap();
    assert_eq!(copies.len(), 1, "{copies:?}");
    let copy: Value = serde_json::from_str(&s.host.read_to_string(&archive.join(&copies[0])).unwrap()).unwrap();
    assert_eq!(copy, json!({ "name": "home", "answers": ["192.168.1.77"] }));
}

#[test]
fn a_login_adguard_refuses_is_sent_once_and_never_again_by_the_daemon() {
    let s = Server::open("house-login-refused");
    s.adguard.state().login = Some(("owner".to_string(), "FAKEanother".to_string()));
    let first = s.look();
    assert!(first.problems.iter().any(|p| p.contains("owner")), "{first:?}");
    let second = s.look();
    assert_eq!(s.adguard.state().logins, 1, "AdGuard Home locks an address out after five");
    assert!(
        second.problems.contains(&"AdGuard Home refused the login moi has, and it is not tried again: `moi init adguard` on this server asks for the new one".to_string()),
        "{second:?}"
    );
    assert!(house::kept(&s.db()).login_refused);
}

#[test]
fn the_screen_has_a_line_for_the_houses_dns_from_what_the_daemon_found() {
    let s = Server::open("house-screen-dns");
    let line = |s: &Server| s.facts().services.into_iter().find(|line| line.name == "dns").expect("a line");
    assert_eq!(line(&s).says, "not looked at yet");
    let looked = s.look();
    assert!(looked.said.contains(&"AdGuard Home answers on 192.168.1.10".to_string()), "{looked:?}");
    assert_eq!((line(&s).says.as_str(), line(&s).state), ("AdGuard answers", cestmoi::screen::State::Good));
    // it stops answering: the line, and a problem since the look that found it
    s.fixture.set_http_at(&format!("{ADDRESS}:53"), Arc::new(|_, _| Vec::new()));
    s.fixture.advance(Duration::from_secs(300));
    let looked = s.look();
    assert!(
        looked.problems.iter().any(|p| p.starts_with("AdGuard Home does not answer on 192.168.1.10:53")),
        "{looked:?}"
    );
    assert_eq!((line(&s).says.as_str(), line(&s).state), ("AdGuard does not answer", cestmoi::screen::State::Bad));
    let facts = s.facts();
    let problem =
        facts.problems.iter().find(|p| p.what.starts_with("AdGuard Home does not answer")).expect("a problem");
    assert_eq!(problem.since, Some(i64::try_from(NOW).unwrap() + 300));
    assert!(problem.what.ends_with("nobody at home resolves a name"), "{problem:?}");
    // the screen asked AdGuard Home nothing itself
    let before = s.adguard.state().requests.len();
    s.facts();
    assert_eq!(s.adguard.state().requests.len(), before);
}

// ------------------------------------------------------------------------ DevRex and the editor at home

#[test]
fn devboxs_two_names_at_home_send_the_browser_to_their_public_names_and_go_again() {
    use house::Gateway;
    let s = Server::open("house-code");
    for (which, name, what) in [(Gateway::Dev, "dev", "DevRex"), (Gateway::Code, "code", "the devbox's editor")] {
        let public = format!("{name}.example.com");
        let put = || s.with(|cx, docker| house::gateway_put(cx, docker, which, &public)).unwrap();
        put();
        let changes = s.host.changes().take();
        assert_eq!(changes.len(), 1, "{changes:?}");
        assert_eq!(changes[0].what, format!("route {name}.home"));
        assert!(changes[0].why.starts_with(&format!("{what} is at https://{public}")), "{changes:?}");
        assert_eq!(
            changes[0].after,
            Some(format!("a browser at home that opens {name}.home is sent on to https://{public}"))
        );
        let file = s.read(&format!("{DYNAMIC}/moi.yml"));
        assert!(
            file.contains(&format!("Host(`{name}.home`)")) && file.contains(&format!("https://{public}")),
            "{file}"
        );
        // again: nothing changes
        put();
        assert!(s.host.changes().take().is_empty());
        assert_eq!(house::kept(&s.db()).gateway(which), Some(&format!("{name}.home")));
    }
    // one goes and the other stays
    let remove = |which| s.with(|cx, docker| house::gateway_remove(cx, docker, which));
    assert_eq!(remove(Gateway::Code), ["code.home taken out of the proxy"]);
    let left = s.read(&format!("{DYNAMIC}/moi.yml"));
    assert!(!left.contains("code.home") && left.contains("dev.home"), "{left}");
    assert_eq!(remove(Gateway::Code), Vec::<String>::new());
    assert_eq!(remove(Gateway::Dev), ["dev.home taken out of the proxy"]);
}

/// A `devbox.yml` made by hand in Traefik's folder leads the editor's names to its gateway beside moi's
/// route: it is offered to go into the archive, and a no is remembered.
#[test]
fn a_hand_made_file_that_leads_to_the_editor_is_offered_to_go_into_the_archive_and_a_no_is_remembered() {
    let s = Server::open("house-code-hand-made");
    let file = format!("{DYNAMIC}/devbox.yml");
    let text = "http:\n  routers:\n    devbox:\n      rule: Host(`code.example.com`)\n      service: devbox\n  services:\n    devbox:\n      loadBalancer:\n        servers:\n          - url: http://172.17.0.1:8080\n";
    s.host.write(Path::new(&file), text.as_bytes(), 0o644).unwrap();
    let offer = |ask: bool| {
        s.with(|cx, docker| {
            let opened = routes::open(cx, docker, false).unwrap();
            cestmoi::devbox::hand_made(cx, &opened, &["dev.home".to_string(), "code.home".to_string()], 8080, ask)
        })
    };
    // without a terminal: said, with the command that asks, and nothing moved
    let said = offer(false);
    assert_eq!(said.len(), 1, "{said:?}");
    assert!(
        said[0].starts_with(&format!("{file}, a file moi did not make, leads code.example.com → "))
            && said[0].ends_with("`moi devbox up` at a terminal asks whether it goes"),
        "{said:?}"
    );
    assert!(s.there(&file) && s.fixture.asked().is_empty());
    // a no: kept, recorded, and not asked again
    s.fixture.answer("n");
    assert!(offer(true).is_empty());
    let asked = s.fixture.asked();
    assert_eq!(asked.len(), 1);
    let question = flat(&asked[0]);
    assert!(question.contains("is a file moi did not make. It leads code.example.com"), "{question}");
    assert!(question.contains("Move it out of the proxy's folder, into moi's archive?"), "{question}");
    assert!(s.there(&file));
    let changes = s.host.changes().take();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(changes[0].after.as_deref(), Some("kept as yours, not asked again"));
    assert!(offer(true).is_empty() && offer(false).is_empty());
    assert_eq!(s.fixture.asked().len(), 1, "not asked again");
    // a yes, where the no was not said: the file goes into the archive, with the change and its undo
    s.db().unset_setting("devbox.hand_made_kept");
    s.fixture.answer("y");
    let said = offer(true);
    assert!(said.len() == 1 && said[0].starts_with(&format!("{file} is in moi's archive now: ")), "{said:?}");
    assert!(!s.there(&file));
    let changes = s.host.changes().take();
    assert_eq!(changes.len(), 1, "{changes:?}");
    let copy = changes[0].copy.clone().expect("the copy");
    assert_eq!(s.read(&copy), text);
    assert!(changes[0].undo.as_deref().is_some_and(|u| u.contains(&copy)), "{changes:?}");
    // a file that also leads somewhere else is not the editor's alone: never offered
    let other = format!("{DYNAMIC}/mixed.yml");
    let mixed = "http:\n  routers:\n    a:\n      rule: Host(`code.example.com`)\n      service: a\n    b:\n      rule: Host(`notes.example.com`)\n      service: b\n  services:\n    a:\n      loadBalancer:\n        servers:\n          - url: http://172.17.0.1:8080\n    b:\n      loadBalancer:\n        servers:\n          - url: http://172.17.0.1:3000\n";
    s.host.write(Path::new(&other), mixed.as_bytes(), 0o644).unwrap();
    assert!(offer(false).is_empty());
}

/// A `devbox.yml` of devbox's own answers the editor's name beside moi's route. The routes job and `moi
/// route list` say so, naming the file and who made it; `moi doctor` at a terminal asks which one stays:
/// a yes moves the file into the archive (`moi undo` puts it back), a no keeps both and is not asked
/// again. On a server where no container that deploys apps mounts the proxy's directory: where one does
/// (Dokploy mounts /etc/dokploy on atlas), every file in it is that tool's route, which moi leaves alone
/// (`deployers`).
#[test]
fn a_second_file_that_answers_a_name_moi_routes_is_found_named_and_asked_about() {
    let s = Server::open("house-code-double");
    s.with(|cx, docker| house::gateway_put(cx, docker, house::Gateway::Code, "code.example.com")).unwrap();
    s.host.changes().take();
    let file = format!("{DYNAMIC}/devbox.yml");
    let text = "http:\n  routers:\n    devbox:\n      rule: Host(`code.home`)\n      service: devbox\n  services:\n    devbox:\n      loadBalancer:\n        servers:\n          - url: http://172.17.0.1:8080\n";
    s.write(&file, text, 0o644);
    let found = s.with(|cx, docker| routes::doubles::look(cx, &routes::open(cx, docker, false).unwrap()));
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!((found[0].host.as_str(), found[0].source.as_str()), ("code.home", file.as_str()));
    assert_eq!(found[0].by, "devbox's own route file, which devbox wrote for DevRex and its editor");
    let line = found[0].line();
    assert!(line.ends_with("`moi doctor` at a terminal asks which one stays"), "{line}");
    // the routes job and `moi route list` say it: as what waits for the user's answer, never as a failure
    // of the job
    let kept = s.with(|cx, docker| routes::lan::keep(cx, docker, false));
    assert!(kept.waiting.contains(&line) && !kept.problems.contains(&line), "{kept:?}");
    let (_, list) = s.moi(&["route", "list"]);
    assert!(flat(&list).contains(&format!("answered twice: {}", flat(&line))), "{list}");
    let (_, json) = s.moi(&["route", "list", "--json"]);
    let json: Value = serde_json::from_str(&json).unwrap();
    assert_eq!(json["doubles"][0]["source"], file.as_str());
    // the other files in the directory answer names moi does not route
    assert_eq!(json["doubles"].as_array().map(Vec::len), Some(1), "{json}");
    // at a terminal: a yes keeps moi's route and moves the file, with a way back of one command
    s.fixture.answer("y");
    let said = s.with(|cx, docker| routes::doubles::ask(cx, &routes::open(cx, docker, false).unwrap()));
    assert!(said.len() == 1 && said[0].starts_with(&format!("{file} is in moi's archive now: ")), "{said:?}");
    let question = flat(&s.fixture.asked()[0]);
    for part in [
        "code.home, answered twice in the reverse proxy",
        "Now: code.home is answered by moi's route and by /etc/dokploy/traefik/dynamic/devbox.yml, a file moi did not make (devbox's own route file",
        "If yes:",
        "If no:",
        "Undo: `moi undo` lists it",
        "Keep moi's route, and move /etc/dokploy/traefik/dynamic/devbox.yml into moi's archive?",
    ] {
        assert!(question.contains(part), "{part}: {question}");
    }
    assert!(!s.there(&file));
    let changes = s.host.changes().since(0);
    let undo = changes[0].undo.clone().unwrap();
    assert!(undo.starts_with("`moi undo "), "{undo}");
    // the way back: kept with the next command's changes, the code its undo names puts the file back
    s.moi(&["config", "check"]);
    let code = undo.trim_start_matches("`moi undo ").split('`').next().unwrap().to_string();
    let (status, out) = s.moi(&["undo", &code, "--yes"]);
    assert_eq!(status, 0, "{out}");
    assert_eq!(s.read(&file), text);
    // a no: both stay, and it is not asked again
    s.fixture.answer("n");
    let said = s.with(|cx, docker| routes::doubles::ask(cx, &routes::open(cx, docker, false).unwrap()));
    assert!(said.is_empty(), "{said:?}");
    assert!(s.there(&file));
    let asked = s.fixture.asked().len();
    let again = s.with(|cx, docker| routes::doubles::ask(cx, &routes::open(cx, docker, false).unwrap()));
    assert!(again.is_empty() && s.fixture.asked().len() == asked, "not asked again");
}

// ------------------------------------------------------------------------------ the server's own DNS

#[test]
fn the_server_keeps_public_dns_servers_and_uninstall_puts_systemd_resolved_back() {
    let s = Server::open("house-resolved");
    s.fixture.add_command("systemctl is-active systemd-resolved", 0, "active\n");
    s.fixture.add_command("systemctl restart systemd-resolved", 0, "");
    assert!(house::resolved_runs(s.host.as_ref()));
    // beside AdGuard Home: the server asks public servers, the listener stays
    house::own_dns(s.host.as_ref(), &s.db(), false).unwrap();
    let changes = s.host.changes().take();
    assert_eq!(changes.len(), 1, "{changes:?}");
    assert_eq!(
        (changes[0].what.as_str(), changes[0].after.as_deref()),
        (house::RESOLVED_FILE, Some("this server asks 9.9.9.9 and 1.1.1.1 itself"))
    );
    let file = s.read(house::RESOLVED_FILE);
    assert!(file.contains("DNS=9.9.9.9 1.1.1.1\n") && !file.contains("DNSStubListener"), "{file}");
    // again: nothing to do, and systemd-resolved is not restarted for it
    assert_eq!(house::own_dns(s.host.as_ref(), &s.db(), false).unwrap(), Vec::<String>::new());
    let restarts =
        |s: &Server| s.fixture.commands_run().iter().filter(|c| c.contains("restart systemd-resolved")).count();
    assert_eq!(restarts(&s), 1);
    // the listener is in AdGuard Home's way, and the user said yes
    house::own_dns(s.host.as_ref(), &s.db(), true).unwrap();
    assert!(s.read(house::RESOLVED_FILE).contains("DNSStubListener=no\n"));
    assert!(house::kept(&s.db()).resolved.is_some_and(|r| r.stub_off));
    let back = house::resolved_back(s.host.as_ref(), &s.db());
    assert_eq!(back, ["removed /etc/systemd/resolved.conf.d/moi.conf"]);
    assert!(!s.there(house::RESOLVED_FILE));
    assert_eq!((house::kept(&s.db()).resolved, restarts(&s)), (None, 3));
    // nothing of moi's there: nothing done
    assert_eq!(house::resolved_back(s.host.as_ref(), &s.db()), Vec::<String>::new());
}

/// The text with every run of white space one space: a change's line is wrapped to the terminal.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `moi certificate status` without one names a public name of this server's in the command it gives,
/// never `<name>`, or says there is none yet.
#[test]
fn without_a_certificate_status_names_a_public_name_of_this_servers() {
    let s = Server::open("house-cert-status");
    let db = s.db();
    let mut book = cestmoi::routes::Book::load(&db);
    book.names.retain(|e| !e.public);
    book.save(&db);
    let lines = certificate::status(&db, 0);
    assert!(lines[0].contains("there is no public name yet (`moi route add` makes one)"), "{lines:?}");
    book.names.push(cestmoi::routes::Entry {
        name: "books.example.com".into(),
        public: true,
        container: "audiobookshelf".into(),
        to: cestmoi::proxy::To::Container { name: "audiobookshelf".into(), port: 80 },
        app: "Audiobookshelf".into(),
        who: cestmoi::routes::Who::Me,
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
    let lines = certificate::status(&db, 0);
    assert!(
        lines[0].contains("`moi route edit books.example.com --at-home direct` makes books.example.com one that is"),
        "{lines:?}"
    );
}
