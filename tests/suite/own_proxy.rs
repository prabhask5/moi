//! moi's own Traefik (ARCHITECTURE.md § Proxy routes (moi's own Traefik)): the question where a
//! server has no proxy, what is installed, a name at home and a public one through it, what stands
//! in the way, taking it away, and another proxy that comes later.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::fakes::cloudflare::{self, FakeCloudflare};

use std::path::Path;
use std::sync::Arc;

use cestmoi::cli;
use cestmoi::cloudflare::tunnel;
use cestmoi::config::{self, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::Host;
use cestmoi::proxy::{self, Kind, own};
use cestmoi::routes::{self, Book, lan};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;
use common::server::{self, Build, Server};
use serde_json::json;

const UP: &str = "docker compose --project-directory /opt/services/traefik up -d --quiet-pull";
const DOWN: &str = "docker compose --project-directory /opt/services/traefik down --remove-orphans";
const FILE: &str = "/opt/services/traefik/dynamic/moi.yml";
const CONFIG: &str = "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n\n[checks.resources]\n";

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// An app on the shared network, and no reverse proxy.
fn build() -> Build {
    let mut b = Build::debian();
    b.network(server::network("web", "bridge"));
    b.container(server::container("gitea", "gitea/gitea:1.23").exposes(3000).on("web"));
    b
}

/// moi's Traefik as Docker shows it once Compose made it: its flags are those of the compose file.
fn made() -> server::Container {
    let compose = own::compose("web");
    let flags: Vec<&str> =
        compose.lines().filter_map(|l| l.trim().strip_prefix("- ")).filter(|l| l.starts_with("--")).collect();
    assert!(flags.len() > 5, "{compose}");
    let mut made = server::container(own::CONTAINER, &format!("{}:{}", own::IMAGE, own::VERSION))
        .exposes(own::DASHBOARD)
        .publishes(80)
        .publishes(443)
        .label("moi.made", "traefik")
        .bind("/opt/services/traefik/dynamic", "/etc/traefik/dynamic")
        .on("web");
    made.0["Config"]["Cmd"] = json!(flags);
    made
}

/// A server that lacks a proxy, on which Compose makes moi's appear and go.
fn open(test: &str, before: &Build) -> Server {
    let server = before.open(test);
    common::write_config(&server.fixture, CONFIG, None);
    let mut after = before.clone();
    after.container(made());
    for (command, then) in [(UP, after), (DOWN, before.clone())] {
        let fixture = server.fixture.clone();
        server.fixture.add_command(command, 0, "");
        server.fixture.on_command(command, Arc::new(move || then.engine(&fixture)));
    }
    // like Traefik: what it serves is what the files of its directory say
    let host = server.fixture.clone();
    server.fixture.set_http(Arc::new(move |_, raw| {
        let text = String::from_utf8_lossy(raw);
        let path = text.split(' ').nth(1).unwrap_or_default().to_string();
        let name = text.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap_or_default().trim().to_string();
        let mut loaded = String::new();
        for dir in ["/opt/services/traefik/dynamic", "/etc/dokploy/traefik/dynamic"] {
            loaded.push_str(&host.read_to_string(&Path::new(dir).join("moi.yml")).unwrap_or_default());
        }
        let status = if loaded.contains(&format!("Host(`{name}`) && Path(`{path}`)")) {
            418
        } else if loaded.contains(&format!("Host(`{name}`)")) {
            200
        } else {
            404
        };
        // Gitea's own answer at its health path, asked at its address or through a route
        let (status, body) = if path == "/api/healthz" { (200, "{\"status\": \"pass\"}") } else { (status, "") };
        format!("HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
    }));
    server
}

fn moi(server: &Server, args: &[&str]) -> (u8, String) {
    let mut out = Vec::new();
    match cli::execute(&cli::parse(args).unwrap(), server.host.clone(), &mut out) {
        Ok(()) => (0, String::from_utf8(out).unwrap()),
        Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
    }
}

fn db(server: &Server) -> Db {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    state.open_db(server.host.as_ref()).unwrap()
}

fn ran(server: &Server, command: &str) -> usize {
    server.fixture.commands_run().iter().filter(|c| *c == command).count()
}

/// What the daemon's look at the names does.
fn keep(server: &Server) -> lan::Kept {
    let loaded = config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let (state, db) = (StateDir::new("/var/lib/moi"), db(server));
    let cx = routes::Cx { host: &server.host, loaded: &loaded, state: &state, db: &db };
    let docker = Docker::new(server.host.clone());
    let kept = lan::keep(&cx, &docker, false);
    own::look(server.host.as_ref(), &docker, &db);
    kept
}

fn names(server: &Server) -> Vec<String> {
    let mut names: Vec<String> = Book::load(&db(server)).names.iter().map(|e| e.name.clone()).collect();
    names.sort();
    names
}

#[test]
fn a_server_without_a_proxy_is_asked_once_and_gets_moi_s_traefik_with_every_name() {
    let server = open("own-proxy-install", &build());
    server.fixture.answer("");
    let (code, out) = moi(&server, &["route", "proxy", "install"]);
    assert_eq!(code, 0, "{out}");
    let asked = flat(&server.fixture.asked()[0]);
    assert!(asked.starts_with("A reverse proxy for this server Now: no reverse proxy runs on this server"), "{asked}");
    assert!(asked.contains("on the ports 80 and 443 of this server"), "{asked}");
    assert!(asked.contains("traefik.home at home"), "{asked}");
    assert!(asked.ends_with("Install Traefik? [Y/n]"), "{asked}");

    let compose = server.host.read_to_string(Path::new("/opt/services/traefik/compose.yaml")).unwrap();
    assert_eq!(compose, own::compose("web"));
    for line in [
        &format!("    image: traefik:{}\n", own::VERSION),
        "    container_name: moi-traefik\n",
        "      - \"80:80\"\n      - \"443:443\"\n",
        "    name: web\n    external: true\n",
        "      moi.made: \"traefik\"\n",
    ] {
        assert!(compose.contains(line), "{line} in {compose}");
    }
    // it gets no certificates of its own, never sees Docker's socket, and publishes no dashboard
    for never in ["docker.sock", "acme", "8080:8080", "providers.docker"] {
        assert!(!compose.contains(never), "{never} in {compose}");
    }

    // moi writes into it as into any other: the app's name, and its own page's at home
    let docker = Docker::new(server.host.clone());
    let found = proxy::find(&server.host, &docker);
    assert_eq!((found.len(), found[0].kind, found[0].container.as_str()), (1, Kind::Traefik, own::CONTAINER));
    assert_eq!(names(&server), ["gitea.home", "traefik.home"], "{out}");
    let routes = server.host.read_to_string(Path::new(FILE)).unwrap();
    assert!(routes.contains("http://gitea:3000") && routes.contains("http://moi-traefik:8080"), "{routes}");
    let (_, log) = moi(&server, &["log"]);
    assert!(log.contains("the container moi-traefik"), "{log}");

    // again: there is one
    let (code, out) = moi(&server, &["route", "proxy", "install"]);
    assert_eq!((code, ran(&server, UP)), (0, 1), "{out}");
    assert!(out.contains("runs here already, the container moi-traefik"), "{out}");
}

#[test]
fn a_public_name_goes_through_it_like_through_any_other() {
    let server = open("own-proxy-public", &build());
    let config = format!("{CONFIG}\n[cloudflare]\ndomain = \"example.com\"\n");
    let secrets = format!("[secrets]\ncloudflare_api_token = \"{}\"\n", cloudflare::API_TOKEN);
    common::write_config(&server.fixture, &config, Some(&secrets));
    let api = FakeCloudflare::new();
    api.serve(&server.fixture);
    let program = tunnel::PROGRAM.path();
    server.host.create_dir_all(program.parent().unwrap(), 0o755).unwrap();
    server.host.write(&program, b"", 0o755).unwrap();
    for command in ["enable", "restart", "is-active --quiet"] {
        server.fixture.add_command(&format!("systemctl {command} moi-tunnel.service"), 0, "");
    }
    cloudflare::serve_metrics(&server.fixture, "127.0.0.1:20241", 4);

    moi(&server, &["route", "proxy", "install", "--yes"]);
    let (code, out) =
        moi(&server, &["route", "add", "gitea", "--name", "git", "--email", "owner@example.com", "--yes"]);
    assert_eq!(code, 0, "{out}");
    let routes = server.host.read_to_string(Path::new(FILE)).unwrap();
    assert!(routes.contains("Host(`git.example.com`)"), "{routes}");
    assert_eq!(names(&server), ["git.example.com", "gitea.home", "traefik.home"]);
    // the tunnel is sent to its HTTPS port on this server
    let state = api.state();
    let rules = state.tunnels.iter().find(|t| !t.deleted).unwrap().config["ingress"].to_string();
    assert!(rules.contains("https://127.0.0.1:443"), "{rules}");
}

#[test]
fn what_has_the_ports_is_named_and_nothing_is_installed() {
    let mut b = build();
    b.container(server::container("caddy", "caddy:2").publishes(80).publishes(443).on("web"));
    let server = open("own-proxy-ports", &b);
    let (code, out) = moi(&server, &["route", "proxy", "install", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(
        out.contains("the container caddy has port 80; the container caddy has port 443: moi installs none beside it"),
        "{out}"
    );
    assert_eq!(ran(&server, UP), 0);
    assert!(!server.host.exists(Path::new("/opt/services/traefik")));

    // a proxy that is there and stopped is started, not doubled
    let mut b = build();
    b.container(server::container("npm", "jc21/nginx-proxy-manager:2").on("web").stopped("2026-02-01T00:00:00Z"));
    let server = open("own-proxy-stopped", &b);
    let (code, out) = moi(&server, &["route", "proxy", "install", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("`docker start npm` starts it"), "{out}");

    // a directory of somebody's is never written over
    let server = open("own-proxy-directory", &build());
    server.host.create_dir_all(Path::new("/opt/services/traefik"), 0o755).unwrap();
    server.host.write(Path::new("/opt/services/traefik/compose.yaml"), b"services: {}\n", 0o644).unwrap();
    let (code, out) = moi(&server, &["route", "proxy", "install", "--yes"]);
    assert_eq!((code, ran(&server, UP)), (2, 0), "{out}");
    assert!(out.contains("holds something moi did not write"), "{out}");
}

#[test]
fn a_no_is_kept_and_route_add_asks_only_where_nobody_said_no() {
    let server = open("own-proxy-no", &build());
    server.fixture.answer("n");
    let (code, out) = moi(&server, &["route", "add", "gitea"]);
    assert_ne!(code, 0, "{out}");
    assert!(flat(&server.fixture.asked()[0]).ends_with("Install Traefik? [Y/n]"));
    assert!(out.contains("`moi route proxy install` installs Traefik"), "{out}");
    let (_, out) = moi(&server, &["route", "add", "gitea"]);
    assert_eq!(server.fixture.asked().len(), 1, "{out}");
    assert!(own::declined(&db(&server)));
    assert_eq!(ran(&server, UP), 0);

    // the user's own word is asked for all the same, and a yes forgets the no
    server.fixture.answer("y");
    let (code, out) = moi(&server, &["route", "proxy", "install"]);
    assert_eq!((code, ran(&server, UP)), (0, 1), "{out}");
    assert!(!own::declined(&db(&server)));
}

#[test]
fn moi_init_asks_in_the_network_group_and_yes_alone_leaves_it_open() {
    let server = open("own-proxy-init", &build());
    let (_, out) = moi(&server, &["init", "network", "--yes"]);
    assert_eq!(ran(&server, UP), 0, "{out}");
    assert!(flat(&out).contains("`--proxy` says yes, `--no-proxy` no"), "{out}");

    // at a terminal: Enter keeps the network, and a no is kept, said, and asked again when named
    server.fixture.answer("");
    server.fixture.answer("n");
    let (_, out) = moi(&server, &["init", "network"]);
    let asked = server.fixture.asked();
    assert!(flat(&asked[1]).ends_with("Install Traefik? [Y/n]"), "{asked:?}\n{out}");
    assert!(own::declined(&db(&server)) && ran(&server, UP) == 0);

    let (_, out) = moi(&server, &["init", "network", "--yes", "--proxy"]);
    assert_eq!(ran(&server, UP), 1, "{out}");
    assert!(own::installed(server.host.as_ref()));

    // the ports are another's for good: said to whoever names the group
    let mut b = build();
    b.container(server::container("caddy", "caddy:2").publishes(443).on("web"));
    let server = open("own-proxy-init-ports", &b);
    let (_, out) = moi(&server, &["init", "network", "--yes"]);
    assert!(flat(&out).contains("the container caddy has port 443"), "{out}");
}

#[test]
fn moi_uninstall_asks_about_it_and_the_audit_counts_it_among_what_moi_made() {
    let server = open("own-proxy-uninstall", &build());
    moi(&server, &["route", "proxy", "install", "--yes"]);
    let (_, out) = moi(&server, &["audit"]);
    assert!(out.contains("Traefik: `/opt/services/traefik`"), "{out}");
    for _ in 0..12 {
        server.fixture.answer("y");
    }
    let (_, out) = moi(&server, &["uninstall"]);
    let asked = server.fixture.asked();
    assert!(
        asked.iter().any(|q| flat(q).contains("Traefik, which moi installed in /opt/services/traefik")),
        "{asked:#?}"
    );
    assert_eq!(ran(&server, DOWN), 1, "{out}");
}

#[test]
fn it_goes_with_one_command_and_the_next_proxy_gets_every_name() {
    let server = open("own-proxy-handover", &build());
    moi(&server, &["route", "proxy", "install", "--yes"]);
    server.fixture.answer("");
    let (code, out) = moi(&server, &["route", "proxy", "remove"]);
    assert_eq!((code, ran(&server, DOWN)), (0, 0), "{out}");
    server.fixture.answer("y");
    let (code, out) = moi(&server, &["route", "proxy", "remove"]);
    assert_eq!((code, ran(&server, DOWN)), (0, 1), "{out}");
    assert!(!server.host.exists(Path::new("/opt/services/traefik")));
    keep(&server);
    assert_eq!(names(&server), ["gitea.home", "traefik.home"]);

    // Dokploy is installed: its Traefik gets the names within the daemon's next looks
    dokploys(&server, true, false).engine(&server.fixture);
    let kept = keep(&server);
    assert!(kept.stopped.is_none() && kept.problems.is_empty(), "{kept:?}");
    let theirs = server.host.read_to_string(Path::new("/etc/dokploy/traefik/dynamic/moi.yml")).unwrap();
    assert!(theirs.contains("Host(`gitea.home`)"), "{theirs}");
    // nothing of moi's is left to take away
    let (code, out) = moi(&server, &["route", "proxy", "remove", "--yes"]);
    assert_eq!(code, 2, "{out}");
}

/// The server with Dokploy's Traefik on it, running or refused by the ports, beside moi's or not.
fn dokploys(server: &Server, runs: bool, beside: bool) -> Build {
    let mut b = build();
    if beside {
        b.container(made());
    }
    let mut theirs = server::container("dokploy-traefik", "traefik:v3.6.1")
        .bind("/etc/dokploy/traefik/dynamic", "/etc/dokploy/traefik/dynamic")
        .on("web");
    theirs.0["Config"]["Cmd"] = json!([
        "--entrypoints.web.address=:80",
        "--entrypoints.websecure.address=:443",
        "--providers.file.directory=/etc/dokploy/traefik/dynamic",
        "--providers.file.watch=true"
    ]);
    server.host.create_dir_all(Path::new("/etc/dokploy/traefik/dynamic"), 0o755).unwrap();
    b.container(if runs { theirs.publishes(80).publishes(443) } else { theirs.stopped("2026-02-01T00:00:00Z") });
    b
}

#[test]
fn a_proxy_that_comes_later_is_asked_about_and_only_one_carries_the_names() {
    for yes in [false, true] {
        let server = open(if yes { "own-proxy-rival-yes" } else { "own-proxy-rival-no" }, &build());
        moi(&server, &["route", "proxy", "install", "--yes"]);
        dokploys(&server, false, true).engine(&server.fixture);
        // the names go on through moi's, and the screen says what waits for the user
        assert!(keep(&server).stopped.is_none());
        assert_eq!(own::standing(&db(&server)).as_deref(), Some("dokploy-traefik"));
        assert_eq!(proxy::find(&server.host, &Docker::new(server.host.clone()))[0].container, own::CONTAINER);

        let after = dokploys(&server, true, false);
        let gone = dokploys(&server, false, false);
        let fixture = server.fixture.clone();
        server.fixture.on_command(DOWN, Arc::new(move || gone.engine(&fixture)));
        let fixture = server.fixture.clone();
        server.fixture.add_command("docker start dokploy-traefik", 0, "");
        server.fixture.on_command("docker start dokploy-traefik", Arc::new(move || after.engine(&fixture)));

        server.fixture.answer(if yes { "y" } else { "n" });
        let (_, out) = moi(&server, &["doctor"]);
        let asked = server.fixture.asked();
        let question =
            flat(asked.iter().find(|q| q.contains("Two reverse proxies")).unwrap_or_else(|| panic!("{out}")));
        assert!(question.ends_with("Let dokploy-traefik carry the names? [y/N]"), "{question}");
        let theirs = server.host.read_to_string(Path::new("/etc/dokploy/traefik/dynamic/moi.yml"));
        if yes {
            assert!(out.contains("dokploy-traefik carries the names now."), "{out}");
            assert!(theirs.unwrap().contains("Host(`gitea.home`)"));
            assert!(!own::installed(server.host.as_ref()));
        } else {
            assert!(out.contains("moi's Traefik keeps the names; dokploy-traefik stays as it is."), "{out}");
            assert!(theirs.is_err() && ran(&server, DOWN) == 0);
        }
        // answered: neither the screen nor doctor asks again
        keep(&server);
        assert_eq!(own::standing(&db(&server)), None);
        moi(&server, &["doctor"]);
        assert_eq!(server.fixture.asked().iter().filter(|q| q.contains("Two reverse proxies")).count(), 1);
    }
}

#[test]
fn the_release_it_installs_is_the_one_the_integration_stage_writes_into() {
    let stage = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/tests/it/services.sh")).unwrap();
    assert!(stage.contains(&format!(" {}:{} ", own::IMAGE, own::VERSION)), "tests/it/services.sh runs another Traefik");
    // and with every flag moi gives it
    for flag in own::compose("web").lines().filter_map(|l| l.trim().strip_prefix("- --")) {
        assert!(stage.contains(&format!("--{flag} ")), "tests/it/services.sh does not start it with --{flag}");
    }
}
