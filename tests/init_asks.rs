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

/// Keys a configuration of before may name, which load with a warning that they are no longer used.
fn retired() -> Vec<String> {
    cestmoi::config::retired::RETIRED.iter().map(|r| format!("{}.{}", r.section, r.key)).collect()
}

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
    // tables are not settings: what is listed are the keys that hold a value; nor are the keys moi no
    // longer reads, which a file of before may still name and is told so (moi 0.9.14)
    let settings: BTreeSet<&str> = asked
        .iter()
        .map(String::as_str)
        .filter(|key| {
            !asked.iter().any(|other| other.starts_with(&format!("{key}.")) || other.starts_with(&format!("{key}[].")))
        })
        .filter(|key| !retired().iter().any(|r| r == key))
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

/// `text` with every run of white space one space: what a question says, however it is wrapped.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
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
    assert!(flat(&out).contains("nothing was removed: `moi clean` at a terminal shows them and asks"), "{out}");
    assert!(flat(&out).contains("whether moi may clear Docker's leftovers every week"), "{out}");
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
    assert!(asked[0].trim_start().starts_with("The Docker network your apps share: web\n"), "{asked:#?}");
    assert!(
        flat(&asked[0]).contains("the reverse proxy, whoami, gitea, gitea-db are on the Docker network web.")
            && asked[0].ends_with("Use web? [Y/n] "),
        "{asked:#?}"
    );
    // what connecting does, what each container is, and why someone would say no
    let connect = &flat(&asked[1]);
    assert!(connect.starts_with("Apps with a web page that are not on web Now: "), "{asked:#?}");
    assert!(connect.contains("wiki (image requarks/wiki): a web page on port 3000; on wiki_default"), "{connect}");
    assert!(connect.contains("it gets a name at home, like wiki.home"), "{connect}");
    assert!(connect.contains("Say no for a container that serves only other programs"), "{connect}");
    assert!(connect.contains("Undo: `moi undo` lists it once it is done, with the code that undoes it"), "{connect}");
    assert!(connect.ends_with("Connect it to web? [Y/n]"), "{connect}");
    let text = toml(&server);
    assert!(text.ends_with("\n[network]\nshared = \"web\"\nconnect = [\"wiki\"]\n"), "{text}");
    assert!(server.fixture.docker_requests().iter().any(|r| r.starts_with("POST /networks/web/connect")), "{out}");
    // the connection is a change of the server's, shown with how to undo it
    assert!(
        flat(&out).contains("container wiki: not on web → on web as well; because you said so in `moi init`"),
        "{out}"
    );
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
    assert!(
        flat(&out).contains("no Docker network is chosen for your proxy and apps to share, so no app gets a name at home: `moi init network` at a terminal asks which"),
        "{out}"
    );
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
    assert!(asked[0].contains("dokploy-network is") && asked[0].ends_with("Make moi? [Y/n] "), "{asked:#?}");
    assert!(
        flat(&out).contains("Docker network moi: none: Docker had no network moi → a bridge network, marked as moi's"),
        "{out}"
    );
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
    assert!(out.contains("/etc/moi/moi.toml is there. Each group of it"), "{out}");
    assert!(out.contains("  ✓ The shared network [network]: web: "), "{out}");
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
    let change =
        &flat(asked.iter().find(|q| q.trim_start().starts_with("Change a group as well?\n")).expect("the question"));
    // each group with what it is, in a few words
    for line in [
        "server: what moi checks on this machine",
        "network: the Docker network your proxy and your apps share",
        "domain: what names at home end in",
        "cleanup: what is left over on this server",
    ] {
        assert!(change.contains(line), "{change}");
    }
    // the network that is shared is what the question is about, and Enter would keep it
    let keep = flat(
        asked
            .iter()
            .find(|q| q.trim_start().starts_with("The Docker network your apps share: web\n"))
            .expect("the question"),
    );
    assert!(
        keep.contains("Now: web is the Docker network your apps share") && keep.contains("Keep web? [Y/n]"),
        "{keep}"
    );
    assert_eq!(toml(&server), first, "the owner said no, and nothing else was asked");
    // R of QA pass 3: a run that names its group shows that group and the keys it uses, not the whole
    // table of parts, every group and every password first
    server.fixture.answer("n");
    let (code, out) = moi(&server, &["init", "network"]);
    assert_eq!(code, 0, "{out}");
    assert!(out.contains("/etc/moi/moi.toml is there. The group you named:"), "{out}");
    assert!(out.contains("  ✓ The shared network [network]: web: "), "{out}");
    assert!(!out.contains("[server]") && !out.contains("[cleanup]"), "{out}");
    assert!(!out.contains("The Cloudflare API token"), "{out}");
}

/// Fix 5: a no to connecting a container is remembered: shown under what is set, not missing, not
/// connected by `--yes`, and asked about again only when the group is named.
#[test]
fn a_no_to_connecting_a_container_is_remembered_until_the_group_is_named() {
    let server = server::named("shared").open("init-remembered-no");
    // the network: yes; connect wiki: no
    server.fixture.answer("y");
    server.fixture.answer("n");
    let (code, out) = moi(&server, &["init"]);
    assert_eq!(code, 0, "{out}");
    assert!(flat(&out).contains("the containers moi leaves off web, as you chose"), "{out}");
    let connected = |server: &Server| {
        server.fixture.docker_requests().iter().filter(|r| r.starts_with("POST /networks/web/connect")).count()
    };
    assert_eq!(connected(&server), 0, "{out}");
    // again, with --yes, whose default would connect it: it stays off, and is shown as chosen
    let (code, out) = moi(&server, &["init", "--yes", "--verbose"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(connected(&server), 0, "{out}");
    assert!(flat(&out).contains("not connected: wiki, as you chose"), "{out}");
    assert!(!flat(&out).contains("wiki has a web page and is not on web"), "{out}");
    // named, the group asks about it again; a yes connects it and forgets the no
    server.fixture.answer("y");
    server.fixture.answer("y");
    let (code, out) = moi(&server, &["init", "network"]);
    assert_eq!(code, 0, "{out}");
    assert!(server.fixture.asked().iter().any(|q| q.trim_end().ends_with("Connect it to web? [Y/n]")), "{out}");
    assert_eq!(connected(&server), 1, "{out}");
    let (_, out) = moi(&server, &["init", "--yes", "--verbose"]);
    assert!(!flat(&out).contains("not connected: wiki"), "{out}");
}

#[test]
fn a_named_group_says_what_is_there_and_enter_keeps_what_was_decided() {
    let server = server::named("shared").open("init-enter-keeps");
    assert_eq!(moi(&server, &["init", "--yes"]).0, 0);
    // a no to the weekly cleanup: asked again when named, said as it is, and Enter keeps the no
    server.fixture.answer("n");
    assert_eq!(moi(&server, &["init", "cleanup"]).0, 0);
    assert!(toml(&server).contains("weekly = false"), "{}", toml(&server));
    server.fixture.answer("");
    let (_, out) = moi(&server, &["init", "cleanup"]);
    let asked = flat(server.fixture.asked().iter().rev().find(|q| q.contains("Clear them every week?")).unwrap());
    assert!(
        asked.contains("Now: Docker's leftovers are cleared only when you say so") && asked.ends_with("[y/N]"),
        "{asked}"
    );
    assert!(toml(&server).contains("weekly = false"), "{out}");
    // a no to the screen at login: Enter keeps it a no
    server.fixture.answer("n");
    assert_eq!(moi(&server, &["init", "login"]).0, 0);
    server.fixture.answer("");
    assert_eq!(moi(&server, &["init", "login"]).0, 0);
    let asked = flat(server.fixture.asked().last().unwrap());
    assert!(asked.ends_with("Show it at login? [y/N]"), "{asked}");
    assert!(!server.host.exists(std::path::Path::new(cestmoi::screen::login::SCRIPT)));
}
