//! The certificate for real (ARCHITECTURE.md § The house (The certificate)): the release of lego moi
//! pins asks Pebble, Let's Encrypt's test server, for a certificate, and proves the name through a
//! TXT record that moi itself makes, called back by lego. Cloudflare is the fake in
//! `tests/fakes/cloudflare.rs`, served on port 8786 here; what it holds is given to Pebble's DNS server
//! (pebble-challtestsrv), which Pebble asks. Real Let's Encrypt and real Cloudflare are not asked.
//! `scripts/it-services.sh` starts Pebble and downloads lego. Ignored without `MOI_IT=1`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

#[path = "fakes/cloudflare.rs"]
mod cloudflare;
mod common;

use std::collections::BTreeSet;
use std::io::{Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Arc, Mutex};

use cestmoi::certificate::{self, LEGO};
use cestmoi::config::{self, Paths};
use cestmoi::host::{Host, RealHost};
use cestmoi::routes;
use cestmoi::state::StateDir;
use cloudflare::{FakeCloudflare, State, Watch};

const NAMES: [&str; 2] = ["code.example.com", "video.example.com"];

fn challtestsrv(path: &str, body: &serde_json::Value) {
    let url = format!("{}{path}", std::env::var("MOI_IT_CHALLTESTSRV").expect("MOI_IT_CHALLTESTSRV"));
    let out = Command::new("curl").args(["-fsS", "-X", "POST", "-d", &body.to_string(), &url]).output().unwrap();
    assert!(out.status.success(), "{url}: {}", String::from_utf8_lossy(&out.stderr));
}

/// The fake Cloudflare API on the port `MOI_CF_API_URL` names, for the moi that lego runs. Every TXT
/// record it holds is what Pebble's DNS server answers for that name.
fn serve(api: &FakeCloudflare) {
    let served: Arc<Mutex<BTreeSet<String>>> = Arc::default();
    let watch: Arc<cloudflare::Watching> = Arc::new(move |state: &State, _request: &str| {
        let mut served = served.lock().unwrap();
        let text: Vec<(String, String)> = state
            .records
            .iter()
            .filter(|r| r["type"] == "TXT")
            .map(|r| {
                (r["name"].as_str().unwrap().to_string(), r["content"].as_str().unwrap().trim_matches('"').to_string())
            })
            .collect();
        for name in served.iter() {
            challtestsrv("/clear-txt", &serde_json::json!({ "host": format!("{name}.") }));
        }
        served.clear();
        for (name, value) in text {
            challtestsrv("/set-txt", &serde_json::json!({ "host": format!("{name}."), "value": value }));
            served.insert(name);
        }
    });
    api.state().watch = Some(Watch(watch));
    let url = std::env::var("MOI_CF_API_URL").expect("MOI_CF_API_URL");
    let port: u16 = url.split(':').nth(2).unwrap().split('/').next().unwrap().parse().unwrap();
    let listener = TcpListener::bind(("127.0.0.1", port)).unwrap();
    let handler = api.handler();
    std::thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(mut stream) = stream else { continue };
            let mut raw = Vec::new();
            let mut buffer = [0_u8; 8192];
            // the head, then as much of the body as it says it has
            loop {
                let n = stream.read(&mut buffer).unwrap_or(0);
                raw.extend_from_slice(&buffer[..n]);
                let text = String::from_utf8_lossy(&raw).into_owned();
                if let Some((head, body)) = text.split_once("\r\n\r\n") {
                    let length = head
                        .lines()
                        .find_map(|l| {
                            l.to_ascii_lowercase().strip_prefix("content-length:").map(|v| v.trim().to_string())
                        })
                        .and_then(|v| v.parse::<usize>().ok())
                        .unwrap_or(0);
                    if body.len() >= length {
                        break;
                    }
                }
                if n == 0 {
                    break;
                }
            }
            let answer = handler("127.0.0.1", &raw);
            let _ = stream.write_all(&answer);
        }
    });
}

/// moi's configuration and state in a directory of the test's own, on the real machine.
fn server(dir: &Path) -> (Arc<dyn Host>, cestmoi::config::Loaded, StateDir) {
    std::fs::create_dir_all(dir).unwrap();
    let state_dir = dir.join("state");
    let config = format!(
        "[server]\nname = \"moi-it\"\n\n[state]\ndir = \"{}\"\n\n[cloudflare]\ndomain = \"example.com\"\n",
        state_dir.display()
    );
    std::fs::write(dir.join("moi.toml"), config).unwrap();
    let secrets = format!("[secrets]\ncloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN);
    std::fs::write(dir.join("secrets.toml"), secrets).unwrap();
    std::fs::set_permissions(dir.join("secrets.toml"), std::os::unix::fs::PermissionsExt::from_mode(0o600)).unwrap();
    let host: Arc<dyn Host> = Arc::new(RealHost::new());
    let loaded =
        config::load(host.as_ref(), &Paths::new(dir.join("moi.toml"), Some(dir.join("secrets.toml")))).unwrap();
    let state = StateDir::new(state_dir);
    state.ensure(host.as_ref()).unwrap();
    (host, loaded, state)
}

fn files_under(dir: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        if path.is_dir() {
            found.extend(files_under(&path));
        } else {
            found.push(path);
        }
    }
    found
}

#[test]
#[ignore = "needs MOI_IT services (Pebble, its DNS server, lego at MOI_LEGO; MOI_ACME_*, MOI_CF_API_URL, MOI_EXE)"]
fn lego_gets_a_certificate_from_pebble_with_a_proof_moi_makes_and_takes_away() {
    // the binary lego calls back is the one cargo built for these tests
    assert_eq!(std::env::var("MOI_EXE").expect("MOI_EXE"), env!("CARGO_BIN_EXE_moi"));
    let api = FakeCloudflare::new();
    serve(&api);
    let dir = common::scratch("certificate-it");
    let (host, loaded, state) = server(&dir);
    let db = state.open_db(host.as_ref()).unwrap();
    let cx = routes::Cx { host: &host, loaded: &loaded, state: &state, db: &db };
    let names: Vec<String> = NAMES.iter().map(|n| (*n).to_string()).collect();

    let made = certificate::obtain(&cx, &names, true, None).unwrap();
    // in the order the CA wrote them: moi compares names as a set
    let mut got = made.names.clone();
    got.sort();
    assert_eq!(got, names);
    let (from, until, _) = certificate::read(&made.chain).unwrap();
    assert!(until > from, "{from} {until}");
    // it is Pebble's: its chain leads to the root Pebble made when it started
    let roots = Command::new("curl")
        .args(["-fsSk", &std::env::var("MOI_IT_PEBBLE_ROOTS").expect("MOI_IT_PEBBLE_ROOTS")])
        .output()
        .unwrap();
    std::fs::write(dir.join("root.pem"), &roots.stdout).unwrap();
    std::fs::write(dir.join("chain.pem"), &made.chain).unwrap();
    let leaf_end = made.chain.find("-----END CERTIFICATE-----").unwrap() + "-----END CERTIFICATE-----".len();
    std::fs::write(dir.join("leaf.pem"), &made.chain[..leaf_end]).unwrap();
    let verified = Command::new("openssl")
        .args(["verify", "-CAfile"])
        .arg(dir.join("root.pem"))
        .arg("-untrusted")
        .arg(dir.join("chain.pem"))
        .arg(dir.join("leaf.pem"))
        .output()
        .unwrap();
    assert!(verified.status.success(), "{}", String::from_utf8_lossy(&verified.stdout));

    // the proof went through moi: a record per name was made, and every one is gone again
    let changes = api.changes();
    let made_records = changes.iter().filter(|c| c.starts_with("POST ") && c.contains("dns_records")).count();
    assert!(made_records >= NAMES.len(), "{changes:#?}");
    let left: Vec<serde_json::Value> = api.state().records.iter().filter(|r| r["type"] == "TXT").cloned().collect();
    assert_eq!(left, Vec::<serde_json::Value>::new());
    // the token is in no file moi or lego wrote
    for file in files_under(&state.root().join("certificate")) {
        let text = String::from_utf8_lossy(&std::fs::read(&file).unwrap()).into_owned();
        assert!(!text.contains(cloudflare::API_TOKEN), "{}", file.display());
    }
    let key = std::fs::metadata(state.root().join("certificate/lego/certificates/code.example.com.key")).unwrap();
    assert_eq!(std::os::unix::fs::PermissionsExt::mode(&key.permissions()) & 0o077, 0);

    // not due: lego leaves it as it is, and that is no failure
    let kept = certificate::obtain(&cx, &names, false, Some(1)).unwrap();
    assert_eq!(kept.chain, made.chain);
    // renewed now: another one, for the same names
    let renewed = certificate::obtain(&cx, &names, false, None).unwrap();
    assert_ne!(renewed.chain, made.chain);
    let mut got = renewed.names.clone();
    got.sort();
    assert_eq!(got, names);
}

#[test]
#[ignore = "needs MOI_IT services (the release of lego scripts/it-services.sh downloads)"]
fn the_lego_the_integration_stage_runs_is_the_release_moi_pins() {
    let script = std::fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("scripts/it-services.sh")).unwrap();
    assert!(script.contains(&format!("lego_version={}\n", LEGO.version)), "scripts/it-services.sh");
    let (_, _, sum) = LEGO.builds.iter().find(|(cpu, ..)| *cpu == "x86_64").unwrap();
    assert!(script.contains(&format!("lego_sha256={sum}\n")), "scripts/it-services.sh");
    let out = Command::new(std::env::var("MOI_LEGO").expect("MOI_LEGO")).arg("--version").output().unwrap();
    let said = String::from_utf8_lossy(&out.stdout);
    assert!(said.contains(LEGO.version), "{said}");
}
