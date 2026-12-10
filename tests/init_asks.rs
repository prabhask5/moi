//! `moi init` asks for everything (ARCHITECTURE.md § Init).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeSet;
use std::path::Path;

use cestmoi::config;
use cestmoi::host::FixtureHost;
use cestmoi::init::keys;

/// One entry in every list of tables, so that the schema asks for the keys inside them too.
const EVERY_LIST: &str = r#"
[[heal]]
name = "x"
[boot]
reach = [{ from = "x" }]
[[checks.custom]]
name = "x"
[checks.storage]
disks = [{ device = "/dev/sda" }]
[checks.services]
http = [{ name = "x" }]
exec = [{ name = "x" }]
"#;

#[test]
fn every_key_of_moi_toml_has_a_place_it_comes_from() {
    let host = FixtureHost::open(&common::fixture_dir("minimal")).unwrap();
    let (asked, lists) = config::keys(&host, EVERY_LIST);
    // a new list of tables must get an entry above, or its keys would go unseen here
    let unseen: Vec<&String> =
        lists.iter().filter(|list| !asked.iter().any(|key| key.starts_with(&format!("{list}[].")))).collect();
    assert!(
        unseen.is_empty(),
        "lists of tables without an entry in EVERY_LIST, so that their keys go unseen here: {unseen:#?}\nall keys: {asked:#?}"
    );
    // tables are not settings: what is listed are the keys that hold a value
    let settings: BTreeSet<&str> = asked
        .iter()
        .map(String::as_str)
        .filter(|key| {
            !asked.iter().any(|other| other.starts_with(&format!("{key}.")) || other.starts_with(&format!("{key}[].")))
        })
        .collect();
    let listed: BTreeSet<&str> = keys::KEYS.iter().map(|k| k.key).collect();
    let missing: Vec<&&str> = settings.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "these keys of moi.toml have no entry in init::keys::KEYS (does `moi init` ask for it, is its default right on any server, or does a command set it?):\n{missing:#?}"
    );
    let gone: Vec<&&str> = listed.difference(&settings).collect();
    assert!(gone.is_empty(), "init::keys::KEYS lists keys the schema does not read: {gone:#?}");
    assert_eq!(listed.len(), keys::KEYS.len(), "a key is listed twice");
}

/// The table of keys in ARCHITECTURE.md is the one the code prints; `MOI_UPDATE_GOLDEN=1` writes it there.
#[test]
fn the_table_of_keys_in_architecture_md_is_the_one_in_the_code() {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("ARCHITECTURE.md");
    let text = std::fs::read_to_string(&path).unwrap();
    let (begin, end) = ("<!-- keys:begin -->\n", "<!-- keys:end -->");
    let start = text.find(begin).expect("the table's first marker") + begin.len();
    let stop = text.find(end).expect("the table's last marker");
    let table = keys::markdown();
    if std::env::var_os("MOI_UPDATE_GOLDEN").is_some() {
        std::fs::write(&path, format!("{}{table}{}", &text[..start], &text[stop..])).unwrap();
        return;
    }
    assert!(text[start..stop] == table, "ARCHITECTURE.md § Init: the table of keys is not the one `init::keys` prints");
}

// ------------------------------------------------------------------ the groups, on servers a test makes

use cestmoi::cli;
use common::server::{self, Server};

fn moi(server: &Server, args: &[&str]) -> (u8, String) {
    let mut out = Vec::new();
    let code = match cli::execute(&cli::parse(args).unwrap(), server.host.clone(), &mut out) {
        Ok(()) => 0,
        Err(e) => {
            out.extend_from_slice(e.to_string().as_bytes());
            e.exit_code()
        }
    };
    (code, String::from_utf8(out).unwrap())
}

fn toml(server: &Server) -> String {
    server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap()
}

/// A server with everything the cleanup could want to remove, and nothing configured.
fn cluttered(test: &str) -> Server {
    let mut build = server::named("cron");
    for part in ["zero", "stopped"] {
        let other = server::named(part);
        // both have the proxy on `web`: once is enough
        build.containers.extend(other.containers.into_iter().filter(|c| part == "zero" || c.name() != "traefik"));
        build.networks.extend(other.networks.into_iter().filter(|n| part == "zero" || n["Name"] != "web"));
        build.images.extend(other.images.into_iter().filter(|i| part == "zero" || i["RepoTags"][0] != "traefik:v3.3"));
        build.services.extend(other.services);
        build.volumes.extend(other.volumes);
    }
    build.container(server::container("placeholder", "traefik/whoami:v1.10").exposes(80).on("web"));
    build.build_cache(1500, false);
    build.open(test)
}

#[test]
fn init_yes_without_a_terminal_removes_nothing_moi_did_not_make() {
    let server = cluttered("init-yes-removes-nothing");
    let (code, out) = moi(&server, &["init", "--yes"]);
    assert_eq!(code, 0, "{out}");
    // nothing asked, nothing of anybody's removed: not a file, not a container, an image, a volume
    assert!(server.fixture.asked().is_empty(), "{:?}", server.fixture.asked());
    for path in ["/etc/cron.d/sync-photos", "/usr/local/bin/sync-photos.sh", "/etc/cron.d/report"] {
        assert!(server.host.exists(Path::new(path)), "{path} is gone\n{out}");
    }
    let requests = server.fixture.docker_requests();
    assert!(!requests.iter().any(|r| r.starts_with("DELETE") || r.contains("/prune")), "{requests:?}");
    assert!(!server.fixture.commands_run().iter().any(|c| c.contains("disable") && !c.contains("moi.service")));
    // the questions about removing are not answered by --yes: the weekly cleanup stays off and open
    let text = toml(&server);
    assert!(!text.lines().any(|l| l.trim() == "weekly = true"), "{text}");
    assert!(out.contains("left open:\n"), "{out}");
    assert!(out.contains("`moi clean` shows them and asks"), "{out}");
    assert!(out.contains("whether the daemon may clear Docker's leftovers every week"), "{out}");
    // what has a default was taken: the one network the proxy and the apps share
    assert!(text.contains("[network]\nshared = \"web\"\n"), "{text}");
}

#[test]
fn init_asks_for_the_network_connects_what_is_off_it_and_prints_the_compose_lines() {
    let server = server::named("shared").open("init-network");
    // the network: yes; connect wiki: yes
    server.fixture.answer("y");
    server.fixture.answer("y");
    let (code, out) = moi(&server, &["init"]);
    assert_eq!(code, 0, "{out}");
    let asked = server.fixture.asked();
    assert!(
        asked[0].starts_with("Your containers share `web` (the proxy, whoami, gitea, gitea-db). Use it?"),
        "{asked:#?}"
    );
    assert!(asked[1].starts_with("Connect them to web?"), "{asked:#?}");
    let text = toml(&server);
    assert!(text.ends_with("\n[network]\nshared = \"web\"\nconnect = [\"wiki\"]\n"), "{text}");
    assert!(server.fixture.docker_requests().iter().any(|r| r.starts_with("POST /networks/web/connect")), "{out}");
    assert!(out.contains("These have a web page and are not on web: wiki\n"), "{out}");
    assert!(out.contains("        wiki:\n          networks: [default, web]\n"), "{out}");
    // the database was never offered
    assert!(!asked.iter().skip(1).any(|q| q.contains("gitea-db")), "{asked:#?}");
}

#[test]
fn with_yes_two_candidate_networks_are_left_to_the_owner_and_a_flag_names_one() {
    let server = server::named("two").open("init-two");
    let (code, out) = moi(&server, &["init", "--yes"]);
    assert_eq!(code, 0, "{out}");
    assert!(!toml(&server).contains("shared ="), "{}", toml(&server));
    assert!(out.contains("  no shared network is chosen: `moi init` asks which\n"), "{out}");
    // the flag is how a run without a terminal says which
    let (code, out) = moi(&server, &["init", "--yes", "--network", "apps"]);
    assert_eq!(code, 0, "{out}");
    assert!(toml(&server).contains("shared = \"apps\"\n"), "{}", toml(&server));
}

#[test]
fn with_no_shared_network_one_named_moi_is_made_after_a_yes() {
    let server = server::named("overlay").open("init-overlay");
    server.fixture.answer("y");
    let (code, out) = moi(&server, &["init"]);
    assert_eq!(code, 0, "{out}");
    let asked = server.fixture.asked();
    assert!(asked[0].contains("dokploy-network is") && asked[0].contains("Create one named `moi`?"), "{asked:#?}");
    assert!(server.fixture.docker_requests().iter().any(|r| r.starts_with("POST /networks/create")), "{out}");
    assert!(toml(&server).contains("shared = \"moi\"\n"));
}

#[test]
fn running_init_again_shows_what_is_set_and_changes_only_the_group_the_owner_names() {
    let server = server::named("shared").open("init-again");
    assert_eq!(moi(&server, &["init", "--yes"]).0, 0);
    let first = toml(&server);
    assert!(first.contains("shared = \"web\"\n"), "{first}");
    // again, with nobody there: shown, and nothing changes
    let (code, out) = moi(&server, &["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("/etc/moi/moi.toml is there. What it holds:\n"), "{out}");
    assert!(out.contains("  the shared network: web: "), "{out}");
    assert_eq!(toml(&server), first);
    // again, at a terminal: the owner names the network group, and only its key changes
    server.fixture.set_docker(
        "/networks",
        &serde_json::json!([
            server::network("bridge", "bridge"),
            server::network("web", "bridge"),
            server::network("wiki_default", "bridge"),
            server::network("lan", "bridge")
        ])
        .to_string(),
    );
    server.fixture.answer("network");
    server.fixture.answer("n");
    let (code, out) = moi(&server, &["init"]);
    assert_eq!(code, 0, "{out}");
    let asked = server.fixture.asked();
    assert!(
        asked.iter().any(|q| q.starts_with(
            "Change a group as well? Its name (server, network, domain, r2, backup, monitors, adguard, homepage, beszel, login, cleanup)"
        )),
        "{asked:#?}"
    );
    assert!(asked.iter().any(|q| q.starts_with("Your containers share `web`")), "{asked:#?}");
    assert_eq!(toml(&server), first, "the owner said no, and nothing else was asked");
}
