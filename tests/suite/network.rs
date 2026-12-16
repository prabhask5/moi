//! The shared Docker network (ARCHITECTURE.md § The shared network): which network is proposed on each
//! of the servers a test makes, what is connected, and what the daemon puts back.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::sync::Arc;

use cestmoi::config::{self, Config, Paths};
use cestmoi::docker::Docker;
use cestmoi::network::{self, Proposal};
use cestmoi::state::StateDir;
use common::server::{self, Server};

fn config(server: &Server, text: &str) -> Arc<Config> {
    common::write_config(&server.fixture, text, None);
    Arc::new(config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config)
}

fn db(server: &Server) -> cestmoi::state::db::Db {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    state.open_db(server.host.as_ref()).unwrap()
}

/// `test` names the scratch directories: two tests that run at once must not share them.
fn survey(test: &str, name: &str) -> (Server, network::Survey) {
    let server = server::named(name).open(&format!("network-{test}-{name}"));
    let found = network::survey(&server.host, &Docker::new(Arc::clone(&server.host)));
    (server, found)
}

fn names(members: Vec<&network::Member>) -> Vec<String> {
    members.into_iter().map(|m| m.name.clone()).collect()
}

#[test]
fn the_bridge_the_proxy_and_most_apps_share_is_proposed() {
    let (_, found) = survey("1", "shared");
    let Proposal::Use(candidate) = found.proposal() else { panic!("{:?}", found.proposal()) };
    assert_eq!(candidate.name, "web");
    assert!(candidate.proxy);
    assert_eq!(candidate.pages, ["whoami", "gitea"]);
    // the database is on it, and is nothing to connect or to count
    assert_eq!(candidate.others, ["gitea-db"]);
    // the one app with a web page that is elsewhere
    assert_eq!(names(found.off("web")), ["wiki"]);
}

#[test]
fn two_networks_the_proxy_is_on_are_a_choice_with_their_containers() {
    let (_, found) = survey("2", "two");
    let Proposal::Choose(candidates) = found.proposal() else { panic!("{:?}", found.proposal()) };
    // the one with more web pages first
    assert_eq!(candidates.iter().map(|c| c.name.as_str()).collect::<Vec<_>>(), ["apps", "web"]);
    assert_eq!(candidates[0].pages, ["gitea", "wiki"]);
    assert_eq!(candidates[1].pages, ["whoami"]);
}

#[test]
fn with_nothing_shared_one_is_made() {
    let (server, found) = survey("3", "none");
    assert_eq!(found.proposal(), Proposal::Create);
    let db = db(&server);
    network::create(&Docker::new(Arc::clone(&server.host)), &db, network::OWN, "a test").unwrap();
    let sent = server.fixture.docker_sent();
    let (line, body) = sent.iter().find(|(line, _)| line.starts_with("POST /networks/create")).unwrap();
    let body: serde_json::Value = serde_json::from_slice(body).unwrap();
    assert_eq!(body["Name"], "moi", "{line}");
    assert_eq!(body["Driver"], "bridge");
    // moi knows its own by the mark, not by the name
    assert!(body["Labels"][network::MARK].is_string(), "{body}");
}

#[test]
fn an_overlay_is_not_proposed_however_many_apps_are_on_it() {
    let (_, found) = survey("4", "overlay");
    assert_eq!(found.proposal(), Proposal::Create);
    assert_eq!(found.unfit.len(), 1, "{:?}", found.unfit);
    assert_eq!(found.unfit[0].0, "dokploy-network");
    assert!(found.unfit[0].1.contains("overlay"), "{:?}", found.unfit);
}

#[test]
fn a_database_and_a_private_container_are_never_connected() {
    let mut build = server::named("shared");
    // no published port, and on its own project's network only: kept apart unless the owner says so
    build.network(server::network("vault_default", "bridge"));
    build.container(
        server::container("vault", "vaultwarden/server:1").exposes(80).compose("vault", "vault").on("vault_default"),
    );
    build.container(
        server::container("vault-db", "postgres:17")
            .publishes(5432)
            .env("POSTGRES_PASSWORD=FAKE")
            .compose("vault", "db")
            .on("vault_default"),
    );
    let server = build.open("network-apart");
    let found = network::survey(&server.host, &Docker::new(Arc::clone(&server.host)));
    assert_eq!(names(found.off("web")), ["wiki"]);
    assert_eq!(names(found.kept_apart("web")), ["vault"]);
    // and nothing the daemon does connects them
    let config = config(&server, "[network]\nshared = \"web\"\n");
    let kept =
        network::keep(&server.host, &Docker::new(Arc::clone(&server.host)), &config, &db(&server), true).unwrap();
    assert!(kept.connected.is_empty(), "{:?}", kept.connected);
    assert_eq!(kept.standing.off, ["wiki"]);
    let requests = server.fixture.docker_requests();
    assert!(!requests.iter().any(|r| r.starts_with("POST")), "{requests:?}");
}

#[test]
fn a_pooler_that_answers_on_its_admin_port_is_no_web_page_and_is_never_offered() {
    let mut build = server::named("shared");
    // Supabase's pooler publishes its admin port, which answers HTTP; it is a store of data all the same
    build.container(
        server::container("supabase-pooler", "supabase/supavisor:2.5.1")
            .publishes(4000)
            .exposes(5432)
            .compose("supabase", "supavisor")
            .on("supabase_default"),
    );
    build.network(server::network("supabase_default", "bridge"));
    let server = build.open("network-pooler");
    let found = network::survey(&server.host, &Docker::new(Arc::clone(&server.host)));
    let pooler = found.members.iter().find(|m| m.name == "supabase-pooler").unwrap();
    assert_eq!(pooler.page, None);
    assert_eq!(pooler.what, "Supavisor, Supabase's pooler in front of its database");
    assert_eq!(names(found.off("web")), ["wiki"]);
    assert!(names(found.kept_apart("web")).is_empty());
    // the table says so for every publisher's image of it, and for the other stores
    for image in ["supabase/supavisor", "ghcr.io/supabase/supavisor:2", "bitnami/pgbouncer", "valkey/valkey:8"] {
        assert!(cestmoi::apps::store(image, &serde_json::json!([])).is_some(), "{image}");
    }
    assert!(cestmoi::apps::store("supabase/studio", &serde_json::json!([])).is_none());
}

#[test]
fn a_container_recreated_off_the_network_is_put_back() {
    let (server, _) = survey("5", "recreated");
    let config = config(&server, "[network]\nshared = \"web\"\nconnect = [\"gitea\"]\n");
    let db = db(&server);
    let kept = network::keep(&server.host, &Docker::new(Arc::clone(&server.host)), &config, &db, true).unwrap();
    assert_eq!(kept.connected, ["gitea"]);
    let sent = server.fixture.docker_sent();
    let (line, body) = sent.iter().find(|(line, _)| line.contains("/connect")).unwrap();
    assert!(line.starts_with("POST /networks/web/connect"), "{line}");
    assert!(String::from_utf8_lossy(body).contains("gitea"), "{line}");
    // what the screen reads is what this look stored
    let standing = network::standing(&db).unwrap();
    assert_eq!(standing.network, "web");
    assert!(standing.problems.is_empty(), "{:?}", standing.problems);
}

#[test]
fn a_proxy_that_lost_the_network_is_put_back() {
    let mut build = server::named("shared");
    // Dokploy made Traefik again: it is on Docker's own bridge only
    build.containers.retain(|c| c.name() != "traefik");
    build.container(server::container("traefik", "traefik:v3.3").publishes(80).publishes(443).on("bridge"));
    let server = build.open("network-proxy-back");
    let config = config(&server, "[network]\nshared = \"web\"\n");
    let kept =
        network::keep(&server.host, &Docker::new(Arc::clone(&server.host)), &config, &db(&server), true).unwrap();
    assert_eq!(kept.connected, ["traefik"]);
}

#[test]
fn the_lines_for_a_compose_file_name_the_service_and_the_network_as_external() {
    let (_, found) = survey("6", "shared");
    let wiki = found.members.iter().find(|m| m.name == "wiki").unwrap();
    let lines = network::compose_lines(wiki, "web");
    assert!(lines.contains("/opt/wiki/compose.yaml"), "{lines}");
    assert!(lines.contains("  wiki:\n        networks: [default, web]"), "{lines}");
    assert!(lines.contains("networks:\n      web:\n        external: true"), "{lines}");
}
