//! `[checks.edge] public_urls = "traefik"`: the public URLs derived from Traefik's routers on each run,
//! paused backends skipped and named (ARCHITECTURE.md § Checks (Edge from Traefik)).
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::Arc;

use cestmoi::checks::{self, Mode, Status};
use cestmoi::config::{self, Config, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host};
use cestmoi::state::StateDir;
use cestmoi::traefik::{self, Backend};
use serde_json::{Value, json};

fn server(test: &str) -> Arc<FixtureHost> {
    Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&common::scratch(test)).unwrap())
}

/// The hand-written list of the fixture's `moi.toml`, replaced by `"traefik"` and what makes it the same.
const DERIVED: &str = r#"public_urls = "traefik"
paths = { "database.example.com" = "/auth/v1/health", "shelfmark.example.com" = "/api/health", "compass.example.com" = "/healthz" }
# on the LAN only, or not meant to be watched from outside
exclude = ["dokploy.home", "jellyfin.home", "tv.example.com", "uptime.home", "stencil.example.com"]
# served by the tunnel straight to Uptime Kuma, not by Traefik
also = ["https://status.example.com/"]
"#;

fn use_traefik(host: &FixtureHost, extra: &str) {
    let path = Path::new("/etc/moi/moi.toml");
    let text = host.read_to_string(path).unwrap();
    let start = text.find("public_urls = [").unwrap();
    let end = start + text[start..].find("]\n").unwrap() + 2;
    let text = format!("{}{DERIVED}{extra}{}", &text[..start], &text[end..]);
    host.write(path, text.as_bytes(), 0o644).unwrap();
}

fn config(host: &FixtureHost) -> Arc<Config> {
    Arc::new(config::load(host, &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config)
}

fn hand_written() -> Vec<String> {
    let host = server("edge-traefik-hand");
    let mut urls = config(&host).checks.edge.public_urls.list().to_vec();
    urls.sort();
    urls
}

fn derived(host: &Arc<FixtureHost>) -> traefik::Public {
    let config = config(host);
    let h: Arc<dyn Host> = host.clone();
    traefik::derive(&h, &Docker::new(h.clone()), &config.checks.edge, &config.routes.ending)
}

/// Set the replicas of these swarm services (the others as in the fixture).
fn scale(host: &FixtureHost, replicas: &[(&str, u64)]) {
    let file = common::fixture_dir("atlas").join("docker/services.json");
    let mut list: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    for s in list.as_array_mut().unwrap() {
        if let Some((_, n)) = replicas.iter().find(|(name, _)| s["Spec"]["Name"] == *name) {
            s["Spec"]["Mode"]["Replicated"]["Replicas"] = json!(n);
        }
    }
    host.set_docker("/services", &list.to_string());
}

fn edge_message(host: &Arc<FixtureHost>) -> (Status, String) {
    look(host, Mode::Dry)
}

fn look(host: &Arc<FixtureHost>, mode: Mode) -> (Status, String) {
    host.add_command(
        "iptables -S DOCKER-USER",
        0,
        "Intra-network container traffic\nSwarm outbound Internet\ndevbox: VM to Internet\n-A DOCKER-USER -j DROP\n",
    );
    let config = config(host);
    let state = StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();
    let check = checks::enabled(&config).into_iter().find(|c| c.name() == "services").unwrap();
    let h: Arc<dyn Host> = host.clone();
    let r = checks::run(&h, &config, &db, &check, mode).unwrap();
    (r.status, r.message)
}

#[test]
fn a_rule_counts_when_it_is_host_terms_only() {
    assert_eq!(traefik::rule_hosts("Host(`a.example.com`)"), ["a.example.com"]);
    assert_eq!(
        traefik::rule_hosts("Host(`a.example.com`, `B.example.com`) || Host(`c`)"),
        ["a.example.com", "b.example.com", "c"]
    );
    assert_eq!(traefik::rule_hosts("(Host(`a`) || Host(`b`))"), ["a", "b"]);
    assert!(traefik::rule_hosts("Host(`a`) && PathPrefix(`/api`)").is_empty());
    assert!(traefik::rule_hosts("HostRegexp(`.+`)").is_empty());
    assert!(traefik::rule_hosts("PathPrefix(`/`)").is_empty());
}

#[test]
fn routers_come_from_the_file_provider_and_from_labels() {
    let host = server("edge-traefik-routers");
    let h: Arc<dyn Host> = host.clone();
    let routers = traefik::routers(h.as_ref(), &Docker::new(h.clone()));
    let find = |name: &str| routers.iter().find(|r| r.name == name).unwrap_or_else(|| panic!("{name}: {routers:#?}"));
    // the file provider: found from the Traefik container's mounted static configuration
    let books = find("bookorbit-router-websecure-3");
    assert_eq!(books.hosts, ["books.example.com"]);
    assert_eq!(books.entrypoints, ["websecure"]);
    assert!(books.tls);
    assert_eq!(books.backend, Backend::Named("bookorbit".into()));
    assert_eq!(books.source, "/etc/dokploy/traefik/dynamic/bookorbit.yml");
    assert_eq!(find("uptime-kuma-router-5").entrypoints, ["web"]);
    assert!(find("database-studio-router-8").hosts.is_empty(), "a rule with a path is not counted");
    // labels of a container and of a swarm service
    let media = find("jellyfin-public");
    assert_eq!(media.hosts, ["media.example.com", "tv.example.com"]);
    assert_eq!(media.backend, Backend::Container("jellyfin".into()));
    assert_eq!(find("shelfmark-app-p9q1").backend, Backend::Service("shelfmark-app-p9q1".into()));
}

#[test]
fn derived_urls_are_the_hand_written_list() {
    let host = server("edge-traefik-same");
    use_traefik(&host, "");
    let public = derived(&host);
    let mut urls = public.urls.clone();
    urls.sort();
    assert_eq!(urls, hand_written());
    assert!(public.paused.is_empty());
    // and the check says what it said with the list
    assert_eq!(
        edge_message(&host),
        (Status::Up, "All 35 containers + 7 swarm services running, 17 app, 4 database, 10 edge checks OK".to_string())
    );
}

#[test]
fn a_service_at_0_replicas_is_skipped_and_named_and_checked_again_when_it_is_back() {
    let host = server("edge-traefik-paused");
    use_traefik(&host, "");
    scale(&host, &[("shelfmark-app-p9q1", 0), ("compass-ui-a5b6", 0)]);
    let public = derived(&host);
    assert!(!public.urls.iter().any(|u| u.contains("shelfmark") || u.contains("compass")), "{:?}", public.urls);
    assert_eq!(
        public.paused,
        [
            ("compass.example.com".to_string(), "0 replicas".to_string()),
            ("shelfmark.example.com".to_string(), "0 replicas".to_string())
        ]
    );
    let (status, message) = edge_message(&host);
    assert_eq!(status, Status::Up);
    assert!(
        message.ends_with(", 8 edge checks OK; paused: compass.example.com, shelfmark.example.com (0 replicas)"),
        "{message}"
    );
    // nothing is probed for them: no line for them in the probe log either way
    scale(&host, &[("compass-ui-a5b6", 0)]);
    let public = derived(&host);
    assert!(public.urls.contains(&"https://shelfmark.example.com/api/health".to_string()));
    assert_eq!(public.paused, [("compass.example.com".to_string(), "0 replicas".to_string())]);
}

#[test]
fn a_backend_with_only_stopped_containers_is_paused() {
    let host = server("edge-traefik-stopped");
    use_traefik(&host, "");
    let file = common::fixture_dir("atlas").join("docker/containers/json.json");
    let mut list: Value = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    for c in list.as_array_mut().unwrap() {
        if c["Names"][0] == "/bookorbit" {
            c["State"] = json!("exited");
        }
    }
    host.set_docker("/containers/json", &list.to_string());
    assert_eq!(derived(&host).paused, [("books.example.com".to_string(), "stopped".to_string())]);
}

#[test]
fn exclude_paths_and_entrypoints_are_honoured() {
    let host = server("edge-traefik-settings");
    use_traefik(&host, "");
    let config = config(&host);
    let edge = &config.checks.edge;
    assert_eq!(edge.entrypoints, ["web", "websecure"]);
    let h: Arc<dyn Host> = host.clone();
    let docker = Docker::new(h.clone());
    let routers = traefik::routers(h.as_ref(), &docker);
    let paths = BTreeMap::from([("books.example.com".to_string(), "/healthz".to_string())]);
    let only_web = ["web".to_string()];
    let how = traefik::Derive {
        entrypoints: &only_web,
        paths: &paths,
        exclude: &["notes.example.com".to_string()],
        ending: "home",
    };
    let public = traefik::public(&routers, &[], &[], &how);
    // on `web` only: http; the books router on web counts, its websecure twin does not
    assert!(public.urls.contains(&"http://books.example.com/healthz".to_string()), "{:?}", public.urls);
    assert!(public.urls.contains(&"http://media.example.com/".to_string()), "{:?}", public.urls);
    assert!(!public.urls.iter().any(|u| u.contains("notes.example.com")));
    assert!(!public.urls.iter().any(|u| u.contains("database.example.com")), "websecure only");
}

/// The address of a pull request's preview is the pull request's to watch: it is not derived, while the
/// app's own is.
#[test]
fn the_address_of_a_preview_is_not_probed() {
    let doc = traefik::parse(
        Path::new("previews.yml"),
        "http:
  routers:
    shelf:
      rule: Host(`shelf.example.com`)
      service: shelf
      entryPoints: [web]
    preview:
      rule: Host(`preview-shelf.example.com`)
      service: preview
      entryPoints: [web]
  services:
    shelf:
      loadBalancer:
        servers:
          - url: http://shelfmark-app-p9q1:3000
    preview:
      loadBalancer:
        servers:
          - url: http://preview-shelfmark-app-p9q1-r0fvwy:3000
",
    );
    let file = common::fixture_dir("atlas").join("docker/services.json");
    let mut services: Vec<Value> = serde_json::from_slice(&std::fs::read(file).unwrap()).unwrap();
    services.push(json!({ "Spec": { "Name": "preview-shelfmark-app-p9q1-r0fvwy" } }));
    let paths = BTreeMap::new();
    let entrypoints = ["web".to_string()];
    let how = traefik::Derive { entrypoints: &entrypoints, paths: &paths, exclude: &[], ending: "home" };
    let public = traefik::public(&traefik::file_routers(&doc, "previews.yml"), &[], &services, &how);
    assert_eq!(public.urls, ["http://shelf.example.com/"]);
    assert!(public.paused.is_empty(), "{:?}", public.paused);
    // it has its address before it is built, and for a moment after it is taken away
    services.pop();
    let unbuilt = traefik::public(&traefik::file_routers(&doc, "previews.yml"), &[], &services, &how);
    assert_eq!(unbuilt.urls, ["http://shelf.example.com/"]);
}

/// An app has its address before its first build is done: nothing is behind it yet, and that is told
/// only when it stays so. A name that leads to another machine is told at once.
#[test]
fn an_address_with_nothing_behind_it_yet_is_told_at_the_third_look() {
    let host = server("edge-traefik-first-deploy");
    use_traefik(&host, "");
    let route = |url: &str| {
        let file = format!(
            "http:\n  routers:\n    new:\n      rule: Host(`new.home`)\n      service: new\n      entryPoints: [web]\n  services:\n    new:\n      loadBalancer:\n        servers:\n          - url: {url}\n"
        );
        host.write(Path::new("/etc/dokploy/traefik/dynamic/new.yml"), file.as_bytes(), 0o644).unwrap();
    };
    let answers = |status: &'static str| {
        let said = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\n\r\n").into_bytes();
        host.set_http_at("127.0.0.1:80", Arc::new(move |_, _| said.clone()));
    };
    answers("502 Bad Gateway");
    route("http://new-app-a1b2c3:3000");
    assert!(derived(&host).deploying.contains("new.home"));
    // a route the proxy does not have is no deploy's doing: told at once
    answers("404 Not Found");
    assert!(edge_message(&host).1.contains("traefik-lan:new.home (HTTP 404)"));
    answers("502 Bad Gateway");
    for _ in 0..2 {
        let (_, message) = look(&host, Mode::Record);
        assert!(!message.contains("new.home (HTTP"), "{message}");
        assert!(message.contains("being deployed: traefik-lan:new.home"), "{message}");
    }
    let (status, message) = look(&host, Mode::Record);
    assert_eq!(status, Status::Down);
    assert!(message.contains("traefik-lan:new.home (HTTP 502)"), "{message}");
    route("http://192.0.2.7:3000");
    assert!(!derived(&host).deploying.contains("new.home"));
}

#[test]
fn a_host_that_does_not_resolve_is_reported_as_today() {
    let host = server("edge-traefik-dns");
    use_traefik(&host, "");
    // stencil is not excluded here: its router exists, its name does not resolve
    let path = Path::new("/etc/moi/moi.toml");
    let text = host.read_to_string(path).unwrap().replace(", \"stencil.example.com\"]", "]");
    host.write(path, text.as_bytes(), 0o644).unwrap();
    let (status, message) = edge_message(&host);
    assert_eq!(status, Status::Down);
    assert!(message.contains("public:stencil.example.com/ ("), "{message}");
    assert!(message.contains("DNS now: NOT RESOLVING)"), "{message}");
}

#[test]
fn a_home_name_is_asked_of_the_proxy_on_this_machine_and_never_of_dns() {
    let host = server("edge-traefik-home");
    use_traefik(&host, "");
    // a new LAN route that nobody listed anywhere, and one that only answers HTTPS
    let route = "http:
  routers:
    beszel-home:
      rule: Host(`beszel.home`)
      entryPoints: [web]
      service: beszel
    secure-home:
      rule: Host(`secure.home`)
      entryPoints: [websecure]
      service: beszel
      tls: {}
  services:
    beszel:
      loadBalancer:
        servers: [{url: \"http://beszel:8090\"}]
";
    host.write(Path::new("/etc/dokploy/traefik/dynamic/beszel.yml"), route.as_bytes(), 0o644).unwrap();
    let public = derived(&host);
    assert_eq!(public.lan, [("beszel.home".to_string(), "/".to_string())], "excluded names stay out");
    assert!(!public.urls.iter().any(|u| u.contains(".home")), "{:?}", public.urls);

    // the proxy has no such route (404): reported as a LAN name
    let (status, message) = edge_message(&host);
    assert_eq!(status, Status::Down);
    assert!(message.contains("traefik-lan:beszel.home (HTTP 404)"), "{message}");
    assert!(!message.contains("DNS") && !message.contains("public:"), "{message}");

    // the proxy answers, although the name does not resolve: up, and counted
    host.set_http_at("127.0.0.1:80", Arc::new(|_, _| b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n".to_vec()));
    let (status, message) = edge_message(&host);
    assert_eq!(status, Status::Up, "{message}");
    assert!(message.ends_with(", 11 edge checks OK"), "{message}");
}

#[test]
fn a_home_name_in_lan_hosts_is_checked_once() {
    let host = server("edge-traefik-home-once");
    use_traefik(&host, "");
    let path = Path::new("/etc/moi/moi.toml");
    let text = host.read_to_string(path).unwrap().replace("exclude = [\"dokploy.home\", ", "exclude = [");
    host.write(path, text.as_bytes(), 0o644).unwrap();
    assert_eq!(derived(&host).lan, [("dokploy.home".to_string(), "/".to_string())]);
    let (status, message) = edge_message(&host);
    assert_eq!(status, Status::Up, "{message}");
    assert!(message.ends_with(", 10 edge checks OK"), "{message}");
}

#[test]
fn the_config_takes_a_list_or_traefik_and_nothing_else() {
    let host = common::minimal_rw("edge-traefik-config");
    common::write_config(&host, "[checks.edge]\npublic_urls = \"all\"\n", None);
    let e = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap_err().to_string();
    assert!(e.contains("public_urls") && e.contains("\"traefik\""), "{e}");
    common::write_config(
        &host,
        "[checks.edge]\npublic_urls = \"traefik\"\nentrypoints = [\"websecure\"]\npaths = { \"a.example.com\" = \"health\" }\n",
        None,
    );
    let e = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap_err().to_string();
    assert!(e.contains("must start with /"), "{e}");
    common::write_config(&host, "[checks.edge]\npublic_urls = \"traefik\"\n", None);
    let loaded = config::load(host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    assert!(loaded.config.checks.edge.public_urls.is_traefik());
    assert!(loaded.effective_toml().contains("public_urls = \"traefik\""));
}

#[test]
fn a_home_name_of_mois_whose_container_is_gone_is_said_as_gone_not_failing() {
    let host = server("edge-traefik-home-gone");
    use_traefik(&host, "");
    let route = "http:
  routers:
    qa-web:
      rule: Host(`qa-web.home`)
      entryPoints: [web]
      service: qa-web
  services:
    qa-web:
      loadBalancer:
        servers: [{url: \"http://qa-web:80\"}]
";
    host.write(Path::new("/etc/dokploy/traefik/dynamic/qa-web.yml"), route.as_bytes(), 0o644).unwrap();
    // moi made the name for a container that `docker rm -f` took away since
    let h: Arc<dyn Host> = host.clone();
    let state = StateDir::new("/var/lib/moi");
    state.ensure(h.as_ref()).unwrap();
    let db = state.open_db(h.as_ref()).unwrap();
    let mut book = cestmoi::routes::Book::load(&db);
    book.put(cestmoi::routes::Entry {
        name: "qa-web.home".to_string(),
        public: false,
        container: "qa-web".to_string(),
        to: cestmoi::proxy::To::Container { name: "qa-web".to_string(), port: 80 },
        app: "qa-web".to_string(),
        who: cestmoi::routes::Who::Anyone,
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
    // Traefik answers 502 for it: no backend
    host.set_http_at(
        "127.0.0.1:80",
        Arc::new(|_, _| b"HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\n\r\n".to_vec()),
    );
    let (_, message) = edge_message(&host);
    assert!(!message.contains("traefik-lan:qa-web.home"), "{message}");
    assert!(message.contains("qa-web.home (its container qa-web is gone)"), "{message}");
}
