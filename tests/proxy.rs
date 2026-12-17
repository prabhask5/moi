//! Routes in the proxy that runs on the server (ARCHITECTURE.md § Proxy routes): which proxy there is,
//! whose each name is, and moi's own routes in Traefik's directory and in Nginx Proxy Manager, against
//! the `atlas` fixture. The two proxies are played here; `tests/proxy_it.rs` asks the real ones.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use cestmoi::docker::Docker;
use cestmoi::host::{FixtureHost, Host, HttpHandler};
use cestmoi::proxy::traefik::{self, FILE, MARK};
use cestmoi::proxy::{self, Applied, Error, Kind, Login, Owner, Paths, Proxy, Route, Scheme, To, Write};
use serde_json::{Value, json};

const DYNAMIC: &str = "/etc/dokploy/traefik/dynamic";
/// The fixture's `dokploy-traefik`.
const TRAEFIK: &str = "62dab2e5188e20148616fbae683846a3b04d52959315514b7060407804914320";

struct Server {
    fixture: Arc<FixtureHost>,
    host: Arc<dyn Host>,
    docker: Docker,
    /// While set, the played Traefik keeps what it loaded last: a reload that is refused.
    frozen: Arc<AtomicBool>,
}

fn answer(status: u16, body: &str) -> Vec<u8> {
    format!("HTTP/1.1 {status} X\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
        .into_bytes()
}

/// (method, path, `Host`, body) of a raw request.
fn request(raw: &[u8]) -> (String, String, String, String) {
    let text = String::from_utf8_lossy(raw);
    let mut first = text.lines().next().unwrap_or_default().split(' ');
    let (method, path) = (first.next().unwrap_or_default().to_string(), first.next().unwrap_or_default().to_string());
    let name = text.lines().find_map(|l| l.strip_prefix("Host: ")).unwrap_or_default().trim().to_string();
    let body = text.split_once("\r\n\r\n").map(|(_, b)| b.to_string()).unwrap_or_default();
    (method, path, name, body)
}

/// A Traefik that answers from moi's file as the real one does from its routers: the probe path of a
/// route that is loaded with 418, its other paths with 200, an unknown name with 404.
fn played_traefik(overlay: PathBuf, frozen: Arc<AtomicBool>) -> HttpHandler {
    let loaded = Mutex::new(String::new());
    Arc::new(move |_, raw| {
        let (_, path, name, _) = request(raw);
        let mut loaded = loaded.lock().unwrap();
        if !frozen.load(Ordering::SeqCst) {
            *loaded = std::fs::read_to_string(overlay.join(&DYNAMIC[1..]).join(FILE)).unwrap_or_default();
        }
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

fn server_with(test: &str, case: Option<&Path>) -> Server {
    let overlay = common::scratch(test);
    let mut fixture = FixtureHost::open(&common::fixture_dir("atlas")).unwrap();
    if let Some(case) = case {
        fixture = fixture.with_case(case).unwrap();
    }
    let fixture = Arc::new(fixture.with_overlay(&overlay).unwrap());
    let frozen = Arc::new(AtomicBool::new(false));
    fixture.set_http(played_traefik(overlay, frozen.clone()));
    let host: Arc<dyn Host> = fixture.clone();
    Server { docker: Docker::new(host.clone()), fixture, host, frozen }
}

fn server(test: &str) -> Server {
    server_with(test, None)
}

impl Server {
    fn traefik(&self) -> Box<dyn Proxy> {
        proxy::open(&self.host, &self.docker, Kind::Traefik, None).unwrap()
    }

    fn file(&self) -> Option<String> {
        self.host.read_to_string(&Path::new(DYNAMIC).join(FILE)).ok()
    }

    fn write(&self, path: &str, text: &str) {
        self.host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    }
}

fn route(host: &str, to: To) -> Route {
    Route { host: host.into(), to, scheme: Scheme::Http, paths: Paths::All, key: format!("route:{host}") }
}

fn container(name: &str, port: u16) -> To {
    To::Container { name: name.into(), port }
}

const DONE: Applied = Applied { changed: true, in_force: true, why_not: None };
const SAME: Applied = Applied { changed: false, in_force: true, why_not: None };

#[test]
fn the_traefik_that_runs_is_found_and_can_be_written_to() {
    let s = server("proxy-find");
    let found = proxy::find(&s.host, &s.docker);
    assert_eq!(found.len(), 1, "{found:?}");
    assert_eq!(
        (found[0].kind, found[0].container.as_str(), &found[0].write),
        (Kind::Traefik, "dokploy-traefik", &Write::Ready)
    );
}

#[test]
fn whose_a_name_is() {
    let s = server("proxy-whose");
    // a file a person wrote, in the directory of the tool that deploys apps
    s.write(
        &format!("{DYNAMIC}/printer.yml"),
        "http:\n  routers:\n    printer:\n      rule: Host(`printer.home`)\n      service: printer\n  services:\n    printer:\n      loadBalancer:\n        servers:\n          - url: http://192.168.7.9:631\n",
    );
    let traefik = s.traefik();
    assert_eq!(traefik.put(&route("wiki.home", container("outline", 3000))).unwrap(), DONE);
    let names = traefik.list().unwrap();
    let of = |host: &str| {
        let found: Vec<_> = names.iter().filter(|n| n.host == host).collect();
        assert_eq!(found.len(), 1, "{host}: {found:?}");
        (found[0].owner.clone(), found[0].to.clone(), found[0].source.clone())
    };
    // moi's own, by its file and record
    assert_eq!(
        of("wiki.home"),
        (Owner::Moi("route:wiki.home".into()), "http://outline:3000".into(), format!("{DYNAMIC}/{FILE}"))
    );
    // another tool's (moi 0.9.14, `deployers`): a route that leads to an app the tool deploys, by its
    // labels or by the container or service its file names, and a file in the tool's directory that
    // names a bare Docker name with nothing of that name here (the tool's app, stopped) or no server
    // at all (the tool's own panel, whose service is defined elsewhere)
    let dokploy = || Owner::Tool("the container dokploy (it mounts /var/run/docker.sock and /etc/dokploy)".into());
    assert_eq!(of("dokploy.home").0, dokploy());
    s.write(
        &format!("{DYNAMIC}/stopped.yml"),
        "http:\n  routers:\n    gone-router-1:\n      rule: Host(`gone.example.com`)\n      service: gone\n  services:\n    gone:\n      loadBalancer:\n        servers:\n          - url: http://gone-app:8080\n",
    );
    let again = traefik.list().unwrap();
    let gone = again.iter().find(|n| n.host == "gone.example.com").unwrap();
    assert_eq!(gone.owner, dokploy());
    // somebody else's, though the file lies in the tool's directory: it leads to the owner's own
    // stack (`/opt/yams`, `/opt/services/database`), or to an address outside Docker (a file a person
    // wrote: the name answered twice is still asked about, V of QA pass 3)
    assert_eq!(of("books.example.com"), (Owner::Other, "bookorbit".into(), format!("{DYNAMIC}/bookorbit.yml")));
    assert_eq!(of("studio.home"), (Owner::Other, "supabase-studio".into(), format!("{DYNAMIC}/database.yml")));
    assert_eq!(of("printer.home"), (Owner::Other, "192.168.7.9".into(), format!("{DYNAMIC}/printer.yml")));
    assert_eq!(
        of("stencil.example.com"),
        (
            Owner::Tool("Swarm (moi never deploys a Swarm service), for the service stencil-planner-x7k2".into()),
            "service stencil-planner-x7k2".into(),
            "label of service stencil-planner-x7k2".into()
        )
    );
    // somebody else's: labels on a compose container of the owner's own stack
    assert_eq!(of("notes.example.com"), (Owner::Other, "container outline".into(), "label of outline".into()));
    assert_eq!(of("tv.example.com").0, Owner::Other);
    let mut sorted = names.clone();
    sorted.sort_by(|a, b| (&a.host, &a.source).cmp(&(&b.host, &b.source)));
    assert_eq!(names, sorted);
}

#[test]
fn a_route_is_put_changed_and_removed_in_one_file_of_moi_s() {
    let s = server("proxy-put");
    let traefik = s.traefik();
    assert_eq!(s.file(), None);
    let wiki = route("wiki.home", container("outline", 3000));
    assert_eq!(traefik.put(&wiki).unwrap(), DONE);
    let first = s.file().unwrap();
    assert_eq!(first.lines().next(), Some(MARK));
    assert!(first.contains("url: 'http://outline:3000'"), "{first}");
    // again: nothing changes, and it is still asked for
    assert_eq!(traefik.put(&wiki).unwrap(), SAME);
    assert_eq!(s.file().unwrap(), first);
    // more routes of every kind: the whole file, in the order of the names whatever the order they came in
    let supabase = Route {
        host: "db.example.com".into(),
        to: container("uptime-kuma", 3001),
        scheme: Scheme::Both,
        paths: Paths::Refuse(vec!["/pg".into(), "/admin.php".into()]),
        key: "app:supabase".into(),
    };
    let api = Route {
        host: "api.example.com".into(),
        to: To::Host { port: 8080 },
        scheme: Scheme::Https,
        paths: Paths::Only(vec!["/rest".into(), "/auth/v1/".into()]),
        key: "app:api".into(),
    };
    let old = route("old.home", To::Redirect("https://wiki.example.com/start".into()));
    for r in [&supabase, &old, &api] {
        assert_eq!(traefik.put(r).unwrap(), DONE, "{}", r.host);
    }
    common::assert_golden(&common::fixture_dir("atlas").join("../../expected/proxy/moi.yml"), &s.file().unwrap());
    // a change of one route changes that route
    let moved = route("wiki.home", container("outline", 3001));
    assert_eq!(traefik.put(&moved).unwrap(), DONE);
    assert!(s.file().unwrap().contains("url: 'http://outline:3001'"));
    assert!(!s.file().unwrap().contains("url: 'http://outline:3000'"));
    // removed one by one; the last one takes the file with it, because a file that holds nothing
    // stops Traefik's reloads
    for host in ["db.example.com", "old.home", "api.example.com"] {
        assert_eq!(traefik.remove(host).unwrap(), DONE);
        assert!(!s.file().unwrap().contains(host));
    }
    assert_eq!(traefik.remove("api.example.com").unwrap(), SAME);
    assert_eq!(traefik.remove("wiki.home").unwrap(), DONE);
    assert_eq!(s.file(), None);
    assert!(s.host.read_dir(Path::new(DYNAMIC)).unwrap().iter().all(|f| !f.contains("moi")));
}

#[test]
fn a_name_somebody_else_answers_is_left_alone() {
    let s = server("proxy-taken");
    let traefik = s.traefik();
    for (host, by) in [
        ("books.example.com", "router bookorbit-router-3 (/etc/dokploy/traefik/dynamic/bookorbit.yml)"),
        // a rule with more than the name in it
        ("studio.home", "router database-studio-router-8 (/etc/dokploy/traefik/dynamic/database.yml)"),
        ("notes.example.com", "router outline (label of outline)"),
    ] {
        match traefik.put(&route(host, container("outline", 3000))) {
            Err(Error::Taken { host: taken, by: who }) => assert_eq!((taken.as_str(), who.as_str()), (host, by)),
            other => panic!("{host}: {other:?}"),
        }
    }
    assert_eq!(s.file(), None);
}

#[test]
fn a_moi_yml_without_the_mark_is_somebody_else_s() {
    let s = server("proxy-not-ours");
    let theirs = "http:\n  routers:\n    mine:\n      rule: Host(`mine.home`)\n      service: mine\n";
    s.write(&format!("{DYNAMIC}/{FILE}"), theirs);
    let found = proxy::find(&s.host, &s.docker);
    assert_eq!(
        found[0].write,
        Write::No(format!(
            "{DYNAMIC}/{FILE} is there and moi did not write it, so moi leaves it as it is and writes no routes: move it away if nothing uses it"
        ))
    );
    let traefik = s.traefik();
    let refused = traefik.put(&route("wiki.home", container("outline", 3000))).unwrap_err();
    assert!(matches!(&refused, Error::NotOurs(file) if file == &format!("{DYNAMIC}/{FILE}")), "{refused:?}");
    assert!(matches!(traefik.remove("mine.home"), Err(Error::NotOurs(_))));
    assert!(matches!(traefik.list(), Err(Error::NotOurs(_))));
    assert_eq!(s.file().unwrap(), theirs);
}

#[test]
fn a_file_traefik_refuses_goes_back_to_what_it_was() {
    // Traefik's log, as 3.x writes it on a terminal, about moi's file
    let case = common::scratch("proxy-refused-case");
    let logs = case.join("docker/containers").join(TRAEFIK);
    std::fs::create_dir_all(&logs).unwrap();
    std::fs::write(
        logs.join("logs.txt"),
        format!("\u{1b}[90m2026-01-01T00:00:01Z\u{1b}[0m \u{1b}[31mERR\u{1b}[0m \u{1b}[1mError occurred during watcher callback\u{1b}[0m \u{1b}[36merror=\u{1b}[0m\u{1b}[31m\u{1b}[1m\"collecting file configs: {DYNAMIC}/{FILE}: yaml: line 9: did not find expected key\"\u{1b}[0m\u{1b}[0m \u{1b}[36mproviderName=\u{1b}[0mfile\n"),
    )
    .unwrap();
    let s = server_with("proxy-refused", Some(&case));
    let traefik = s.traefik();
    assert_eq!(traefik.put(&route("wiki.home", container("outline", 3000))).unwrap(), DONE);
    let before = s.file().unwrap();
    s.frozen.store(true, Ordering::SeqCst);
    match traefik.put(&route("tv.home", container("jellyfin", 8096))) {
        Err(Error::Refused(why)) => {
            assert_eq!(why, format!("Traefik says of {DYNAMIC}/{FILE}: yaml: line 9: did not find expected key"));
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.file().unwrap(), before);
    // and a first route that is refused leaves no file
    let fresh = server_with("proxy-refused-first", Some(&case));
    fresh.frozen.store(true, Ordering::SeqCst);
    assert!(matches!(fresh.traefik().put(&route("tv.home", container("jellyfin", 8096))), Err(Error::Refused(_))));
    assert_eq!(fresh.file(), None);
}

#[test]
fn somebody_else_s_file_that_stops_every_reload_is_named_and_can_be_repaired() {
    let s = server("proxy-broken");
    // what Dokploy writes for an application without a domain
    let dokploy = "http:\n  routers: {}\n  services: {}\n";
    s.write(&format!("{DYNAMIC}/blog-x1y2z3.yml"), dokploy);
    s.frozen.store(true, Ordering::SeqCst);
    let traefik = s.traefik();
    let applied = traefik.put(&route("wiki.home", container("outline", 3000))).unwrap();
    assert_eq!((applied.changed, applied.in_force), (true, false));
    assert_eq!(
        applied.why_not.as_deref(),
        Some(
            "Traefik reloads nothing because of /etc/dokploy/traefik/dynamic/blog-x1y2z3.yml: http.routers, http.services are there and empty: Traefik refuses the file, and with it every reload"
        )
    );
    // moi's file is right and stays: it comes into force when the other one is repaired
    assert!(s.file().is_some());
    let broken = traefik::broken(s.host.as_ref(), &s.docker);
    assert_eq!(broken.len(), 1, "{broken:?}");
    assert_eq!(broken[0].file, Path::new(DYNAMIC).join("blog-x1y2z3.yml"));
    let keep = Path::new("/var/lib/moi/archive/proxy");
    assert!(traefik::repair(s.host.as_ref(), &broken[0].file, keep).unwrap());
    assert_eq!(s.host.read_to_string(&broken[0].file).unwrap(), "");
    let kept = s.host.read_dir(keep).unwrap();
    assert_eq!(kept.len(), 1);
    assert!(kept[0].starts_with("blog-x1y2z3.yml."));
    assert_eq!(s.host.read_to_string(&keep.join(&kept[0])).unwrap(), dokploy);
    assert_eq!(traefik::broken(s.host.as_ref(), &s.docker), Vec::new());
    assert!(!traefik::repair(s.host.as_ref(), &broken[0].file, keep).unwrap());
    s.frozen.store(false, Ordering::SeqCst);
    assert_eq!(traefik.put(&route("wiki.home", container("outline", 3000))).unwrap(), SAME);
}

#[test]
fn the_repair_takes_out_the_empty_sections_and_nothing_else() {
    let s = server("proxy-repair");
    let keep = Path::new("/var/lib/moi/archive/proxy");
    let service = "    blog:\n      loadBalancer:\n        servers:\n          - url: http://blog:80\n";
    let cases = [
        // (before, after; the same when moi must not touch it)
        ("http:\n  routers: {}\n".to_string(), String::new()),
        (
            format!("# Dokploy\nhttp:\n  routers: {{}}\n  services:\n{service}"),
            format!("# Dokploy\nhttp:\n  services:\n{service}"),
        ),
        (
            format!("http:\n  services:\n{service}  routers:\n  middlewares: {{}} # none\n"),
            format!("http:\n  services:\n{service}"),
        ),
        ("http:\ntcp:\n  routers: {}\n".to_string(), String::new()),
        (
            "http:\n  routers: {}\ntls:\n  options:\n    default:\n      minVersion: VersionTLS12\n".to_string(),
            "tls:\n  options:\n    default:\n      minVersion: VersionTLS12\n".to_string(),
        ),
        // nothing wrong with it
        (format!("http:\n  services:\n{service}"), format!("http:\n  services:\n{service}")),
    ];
    for (n, (before, after)) in cases.iter().enumerate() {
        let file = PathBuf::from(format!("{DYNAMIC}/case-{n}.yml"));
        s.host.write(&file, before.as_bytes(), 0o640).unwrap();
        assert_eq!(traefik::repair(s.host.as_ref(), &file, keep).unwrap(), before != after, "{before}");
        assert_eq!(&s.host.read_to_string(&file).unwrap(), after, "{before}");
        assert_eq!(s.host.metadata(&file).unwrap().mode, 0o640);
    }
}

#[test]
fn a_traefik_moi_cannot_write_to_says_what_is_missing() {
    let static_file = "/etc/dokploy/traefik/traefik.yml";
    let missing = |test: &str, edit: &dyn Fn(String) -> String| {
        let s = server(test);
        s.write(static_file, &edit(s.host.read_to_string(Path::new(static_file)).unwrap()));
        let found = proxy::find(&s.host, &s.docker);
        let why = match proxy::open(&s.host, &s.docker, Kind::Traefik, None) {
            Err(Error::Missing(why)) => why,
            other => panic!("{other:?}"),
        };
        assert_eq!(found[0].write, Write::No(why.clone()));
        why
    };
    assert_eq!(
        missing("proxy-single-file", &|t| t
            .replace("directory: /etc/dokploy/traefik/dynamic", "filename: /etc/dokploy/traefik/dynamic/all.yml")),
        "dokploy-traefik's file provider reads the single file /etc/dokploy/traefik/dynamic/all.yml: moi adds a file of its own and needs a directory (providers.file.directory, with watch)"
    );
    assert_eq!(
        missing("proxy-no-provider", &|t| t
            .replace("  file:\n    directory: /etc/dokploy/traefik/dynamic\n    watch: true\n", "")),
        "dokploy-traefik has no file provider: moi needs providers.file.directory (with watch) in its static configuration"
    );
    assert_eq!(
        missing("proxy-not-mounted", &|t| t
            .replace("directory: /etc/dokploy/traefik/dynamic", "directory: /config/dynamic")),
        "/config/dynamic, the directory dokploy-traefik reads routes from (its file provider), is not mounted from this server, so moi has nowhere to write its routes: mount it from a directory of this server in dokploy-traefik's compose file"
    );
    assert_eq!(
        missing("proxy-no-watch", &|t| t.replace("    watch: true\nentryPoints", "    watch: false\nentryPoints")),
        "dokploy-traefik's file provider does not watch /etc/dokploy/traefik/dynamic (providers.file.watch is false), so a new file would not be read"
    );
    // a Traefik that redirects everything on port 80 cannot answer a name on the LAN, and one without
    // port 443 cannot answer HTTPS
    let s = server("proxy-redirects");
    let text = s.host.read_to_string(Path::new(static_file)).unwrap();
    s.write(
        static_file,
        &text.replace("    address: ':80'\n", "    address: ':80'\n    http:\n      redirections:\n        entryPoint:\n          to: websecure\n          scheme: https\n").replace("':443'", "':8443'"),
    );
    let traefik = s.traefik();
    let mut wiki = route("wiki.home", container("outline", 3000));
    match traefik.put(&wiki) {
        Err(Error::Missing(why)) => assert_eq!(
            why,
            "dokploy-traefik redirects everything on its entry point web to websecure: no name can be answered over plain HTTP there"
        ),
        other => panic!("{other:?}"),
    }
    wiki.scheme = Scheme::Https;
    match traefik.put(&wiki) {
        Err(Error::Missing(why)) => {
            assert_eq!(why, "dokploy-traefik has no entry point on port 443, so it cannot answer HTTPS");
        }
        other => panic!("{other:?}"),
    }
    assert_eq!(s.file(), None);
}

#[test]
fn a_target_the_proxy_cannot_reach_is_said_before_anything_is_written() {
    let s = server("proxy-reach");
    let traefik = s.traefik();
    let unreachable = |to: To| match traefik.put(&route("x.home", to)) {
        Err(Error::Unreachable(why)) => why,
        other => panic!("{other:?}"),
    };
    assert_eq!(
        unreachable(container("supabase-studio", 3000)),
        "supabase-studio shares no network with dokploy-traefik (which is on dokploy-network, homelab): connect it to one (docker network connect dokploy-network supabase-studio)"
    );
    assert_eq!(unreachable(container("nothing-here", 80)), "there is no container nothing-here");
    assert_eq!(s.file(), None);
    // the host is the gateway of a bridge network Traefik is on, not of Dokploy's overlay network
    assert_eq!(traefik.put(&route("adguard.home", To::Host { port: 3000 })).unwrap(), DONE);
    assert!(s.file().unwrap().contains("url: 'http://172.19.0.1:3000'"), "{}", s.file().unwrap());
}

#[test]
fn a_route_is_held_to_what_can_be_written() {
    let good = Route {
        host: "db.example.com".into(),
        to: container("supabase_kong-1.x", 8000),
        scheme: Scheme::Both,
        paths: Paths::Refuse(vec![
            "/pg".into(),
            "/pg/".into(),
            "/auth/v1".into(),
            "/admin.php".into(),
            "/~user".into(),
        ]),
        key: "app:supabase/kong".into(),
    };
    good.check().unwrap();
    let bad = |change: &dyn Fn(&mut Route)| {
        let mut route = good.clone();
        change(&mut route);
        assert!(matches!(route.check(), Err(Error::Invalid(_))), "{route:?}");
    };
    for host in ["", "Wiki.home", "wiki..home", "wiki.home.", "-wiki.home", "wiki_1.home", "*.home", "a`b.home", "a b"]
    {
        bad(&|r| r.host = host.into());
    }
    for key in ["", "two words", "new\nline", "quote\"d"] {
        bad(&|r| r.key = key.into());
    }
    for path in [
        "", "/", "pg", "//pg", "/pg//x", "/pg/../x", "/./pg", "/p g", "/pg|x", "/pg(", "/pg`", "/p%67", "/pg;",
        "/pg\\x", "/pg$",
    ] {
        bad(&|r| r.paths = Paths::Refuse(vec![path.into()]));
        // among the only paths let through, `/` is the first page and nothing below it (a status page)
        if path != "/" {
            bad(&|r| r.paths = Paths::Only(vec!["/ok".into(), path.into()]));
        }
    }
    let mut first_page = good.clone();
    first_page.paths = Paths::Only(vec!["/".into(), "/assets".into()]);
    first_page.check().unwrap();
    bad(&|r| r.paths = Paths::Only(Vec::new()));
    for to in [container("", 80), container("-x", 80), container("a b", 80), container("x", 0), To::Host { port: 0 }] {
        bad(&|r| r.to = to.clone());
    }
    for address in [
        "",
        "wiki.example.com",
        "ftp://x",
        "https://",
        "https:///x",
        "https://x/ y",
        "https://x/$1",
        "https://x/;",
        "https://x/'",
        "https://x/`",
        "https://x/{",
        "https://x/\"",
        "https://x/\\",
    ] {
        bad(&|r| r.to = To::Redirect(address.into()));
    }
    for address in ["https://wiki.example.com", "http://10.0.0.2:8080/a/b?c=d&e=f#g"] {
        let mut route = good.clone();
        route.to = To::Redirect(address.into());
        route.check().unwrap();
    }
    // nothing is written for a route that is not one
    let s = server("proxy-invalid");
    assert!(matches!(s.traefik().put(&route("Wiki.home", container("outline", 3000))), Err(Error::Invalid(_))));
    assert_eq!(s.file(), None);
}

// ---- Nginx Proxy Manager, played: its API as 2.17 answers, and its nginx for the probe

const NPM_ID: &str = "aaaa1111bbbb2222cccc3333dddd4444eeee5555ffff6666aaaa7777bbbb8888";
const EMAIL: &str = "moi@example.com";
const PASSWORD: &str = "FAKE-npm-password";

#[derive(Default)]
struct PlayedNpm {
    hosts: Vec<Value>,
    next: u64,
    /// The API's nginx says 502: the application behind it is not up.
    starting: bool,
    /// nginx takes no entry.
    nginx_refuses: bool,
    calls: Vec<String>,
}

fn played_npm(state: Arc<Mutex<PlayedNpm>>) -> HttpHandler {
    Arc::new(move |authority, raw| {
        let (method, path, name, body) = request(raw);
        let mut npm = state.lock().unwrap();
        if authority.ends_with(":80") || authority.ends_with(":443") {
            // nginx: an entry's probe location, the entry, or the default site
            let entry =
                npm.hosts.iter().find(|h| h["domain_names"][0] == name.as_str() && h["meta"]["nginx_online"] == true);
            let advanced = entry.and_then(|e| e["advanced_config"].as_str()).unwrap_or_default();
            let probe = advanced.contains(&format!("location = {path} {{ return 418; }}"));
            return answer(if probe { 418 } else { 200 }, "");
        }
        npm.calls.push(format!("{method} {path}"));
        if npm.starting {
            return answer(502, "<html><h1>502 Bad Gateway</h1></html>");
        }
        let body: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
        let authorized = String::from_utf8_lossy(raw).contains("Authorization: Bearer FAKE-token");
        let parts: Vec<&str> = path.trim_start_matches("/api/").split('/').collect();
        match (method.as_str(), parts.as_slice()) {
            ("POST", ["tokens"]) if body["identity"] == EMAIL && body["secret"] == PASSWORD => {
                answer(200, r#"{"token":"FAKE-token","expires":"2030-01-01T00:00:00.000Z"}"#)
            }
            ("POST", ["tokens"]) => answer(400, r#"{"error":{"code":400,"message":"Invalid email or password"}}"#),
            _ if !authorized => answer(403, r#"{"error":{"code":403,"message":"Permission Denied"}}"#),
            ("GET", ["nginx", "proxy-hosts"]) => answer(200, &Value::Array(npm.hosts.clone()).to_string()),
            ("GET", ["nginx", "redirection-hosts"]) => answer(
                200,
                r#"[{"id":1,"domain_names":["old.example.com"],"forward_domain_name":"new.example.com","advanced_config":"","meta":{}}]"#,
            ),
            ("GET", ["nginx", "dead-hosts"]) => {
                answer(200, r#"[{"id":1,"domain_names":["gone.example.com"],"advanced_config":"","meta":{}}]"#)
            }
            ("GET", ["nginx", "certificates"]) => answer(200, r#"[{"id":7,"domain_names":["*.example.com"]}]"#),
            ("POST", ["nginx", "proxy-hosts"]) | ("PUT", ["nginx", "proxy-hosts", _]) => {
                let online = !npm.nginx_refuses;
                let meta = json!({ "nginx_online": online, "nginx_err": if online { Value::Null } else { json!("nginx: [emerg] no\n") } });
                let id = parts.get(2).map(|id| id.parse::<u64>().unwrap());
                let taken = npm
                    .hosts
                    .iter()
                    .any(|h| h["domain_names"] == body["domain_names"] && Some(h["id"].as_u64().unwrap()) != id);
                if taken {
                    return answer(400, r#"{"error":{"code":400,"message":"taken.home is already in use"}}"#);
                }
                let mut entry = match id {
                    Some(id) => npm.hosts.iter().find(|h| h["id"] == id).unwrap().clone(),
                    None => {
                        npm.next += 1;
                        json!({ "id": npm.next + 1, "enabled": true })
                    }
                };
                for (key, value) in body.as_object().unwrap() {
                    // the API stores switches as numbers and gives them back so
                    entry[key] = if value.is_boolean() { json!(u8::from(value == true)) } else { value.clone() };
                }
                entry["meta"] = meta;
                npm.hosts.retain(|h| h["id"] != entry["id"]);
                npm.hosts.push(entry.clone());
                answer(if id.is_some() { 200 } else { 201 }, &entry.to_string())
            }
            ("DELETE", ["nginx", "proxy-hosts", id]) => {
                let id: u64 = id.parse().unwrap();
                npm.hosts.retain(|h| h["id"] != id);
                answer(200, "true")
            }
            other => panic!("the played Nginx Proxy Manager was asked {other:?}"),
        }
    })
}

/// The fixture server with an Nginx Proxy Manager container on its `homelab` network, its page
/// published on port 8181, and one entry a person made.
fn with_npm(test: &str) -> (Server, Arc<Mutex<PlayedNpm>>) {
    let s = server(test);
    let list = std::fs::read(common::fixture_dir("atlas").join("docker/containers/json.json")).unwrap();
    let mut list: Value = serde_json::from_slice(&list).unwrap();
    list.as_array_mut().unwrap().push(json!({
        "Id": NPM_ID, "Names": ["/npm"], "Image": "jc21/nginx-proxy-manager:2.17.1", "State": "running", "Labels": {}
    }));
    s.fixture.set_docker("/containers/json", &list.to_string());
    let port = |host: &str| json!([{ "HostIp": "0.0.0.0", "HostPort": host }]);
    let inspect = json!({
        "Id": NPM_ID, "Name": "/npm",
        "HostConfig": { "NetworkMode": "homelab" },
        "NetworkSettings": {
            "Ports": { "80/tcp": port("80"), "81/tcp": port("8181"), "443/tcp": port("443") },
            "Networks": { "homelab": { "Gateway": "172.19.0.1" } }
        }
    });
    s.fixture.set_docker(&format!("/containers/{NPM_ID}/json"), &inspect.to_string());
    let state = Arc::new(Mutex::new(PlayedNpm::default()));
    state.lock().unwrap().hosts.push(json!({
        "id": 1, "enabled": true, "domain_names": ["taken.home", "Also.home"], "forward_scheme": "http",
        "forward_host": "192.168.7.5", "forward_port": 8080, "advanced_config": "", "meta": { "nginx_online": true }
    }));
    s.fixture.set_http(played_npm(state.clone()));
    (s, state)
}

fn login() -> Login {
    Login { email: EMAIL.into(), password: PASSWORD.into() }
}

#[test]
fn nginx_proxy_manager_is_found_and_a_wrong_login_is_not_a_server_that_does_not_answer() {
    let (s, state) = with_npm("proxy-npm-login");
    let found = proxy::find(&s.host, &s.docker);
    let npm = found.iter().find(|f| f.kind == Kind::NginxProxyManager).unwrap();
    assert_eq!(
        (npm.container.as_str(), &npm.write),
        ("npm", &Write::WithLogin { api: "http://127.0.0.1:8181".into() })
    );
    let open = |login: Option<&Login>| proxy::open(&s.host, &s.docker, Kind::NginxProxyManager, login).map(|_| ());
    open(Some(&login())).unwrap();
    let wrong = Login { email: EMAIL.into(), password: "FAKE-wrong".into() };
    match open(Some(&wrong)) {
        Err(Error::Login(why)) => assert_eq!(why, "Invalid email or password"),
        other => panic!("{other:?}"),
    }
    assert!(matches!(open(None), Err(Error::Login(_))));
    // its nginx answers 502 while the application starts
    state.lock().unwrap().starting = true;
    match open(Some(&login())) {
        Err(Error::NoAnswer(what)) => assert_eq!(what, "http://127.0.0.1:8181 (HTTP 502 without an answer of its API)"),
        other => panic!("{other:?}"),
    }
    // nothing listens
    let silent = server("proxy-npm-silent");
    let (other, _) = with_npm("proxy-npm-silent-docker");
    silent
        .fixture
        .set_docker("/containers/json", &serde_json::to_string(&other.docker.containers(false).unwrap()).unwrap());
    silent
        .fixture
        .set_docker(&format!("/containers/{NPM_ID}/json"), &other.docker.container(NPM_ID).unwrap().to_string());
    silent.fixture.set_http(Arc::new(|_, _| Vec::new()));
    let refused = proxy::open(&silent.host, &silent.docker, Kind::NginxProxyManager, Some(&login())).unwrap_err();
    assert!(matches!(&refused, Error::NoAnswer(what) if what.starts_with("http://127.0.0.1:8181 (")), "{refused:?}");
    // the password is in no message
    assert!(!format!("{:?} {refused} {refused:?}", login()).contains(PASSWORD));
}

#[test]
fn routes_in_nginx_proxy_manager_are_entries_with_moi_s_record_in_them() {
    let (s, state) = with_npm("proxy-npm-routes");
    let npm = proxy::open(&s.host, &s.docker, Kind::NginxProxyManager, Some(&login())).unwrap();
    let entry = |name: &str| state.lock().unwrap().hosts.iter().find(|h| h["domain_names"][0] == name).cloned();
    let wiki = Route {
        host: "wiki.example.com".into(),
        to: container("outline", 3000),
        scheme: Scheme::Both,
        paths: Paths::Refuse(vec!["/pg".into(), "/admin.php".into()]),
        key: "app:wiki".into(),
    };
    assert_eq!(npm.put(&wiki).unwrap(), DONE);
    let made = entry("wiki.example.com").unwrap();
    assert_eq!(
        (&made["forward_host"], &made["forward_port"], &made["certificate_id"]),
        (&json!("outline"), &json!(3000), &json!(7))
    );
    assert_eq!((&made["ssl_forced"], &made["allow_websocket_upgrade"]), (&json!(0), &json!(1)));
    common::assert_golden(
        &common::fixture_dir("atlas").join("../../expected/proxy/npm-refuse.conf"),
        made["advanced_config"].as_str().unwrap(),
    );
    // again: asked, not written
    let writes =
        |state: &Arc<Mutex<PlayedNpm>>| state.lock().unwrap().calls.iter().filter(|c| !c.starts_with("GET")).count();
    let before = writes(&state);
    assert_eq!(npm.put(&wiki).unwrap(), SAME);
    assert_eq!(writes(&state), before);
    // changed in place: the same entry
    let only =
        Route { paths: Paths::Only(vec!["/rest".into(), "/auth/v1".into()]), scheme: Scheme::Https, ..wiki.clone() };
    assert_eq!(npm.put(&only).unwrap(), DONE);
    let changed = entry("wiki.example.com").unwrap();
    assert_eq!(changed["id"], made["id"]);
    common::assert_golden(
        &common::fixture_dir("atlas").join("../../expected/proxy/npm-only.conf"),
        changed["advanced_config"].as_str().unwrap(),
    );
    // a person changed the entry in the page and kept moi's first line: put right in place
    let mut hosts = state.lock().unwrap().hosts.clone();
    for h in &mut hosts {
        if h["id"] == made["id"] {
            h["forward_port"] = json!(9999);
        }
    }
    state.lock().unwrap().hosts = hosts;
    assert_eq!(npm.put(&only).unwrap(), DONE);
    assert_eq!(entry("wiki.example.com").unwrap()["forward_port"], 3000);
    // a redirect, and a plain name on the LAN to a port of the host
    let old = route("old.home", To::Redirect("https://wiki.example.com/start".into()));
    assert_eq!(npm.put(&old).unwrap(), DONE);
    let redirect = entry("old.home").unwrap();
    assert!(
        redirect["advanced_config"]
            .as_str()
            .unwrap()
            .ends_with("location ~ ^ { return 302 https://wiki.example.com/start; }\n")
    );
    assert_eq!(redirect["certificate_id"], 0);
    assert_eq!(npm.put(&route("adguard.home", To::Host { port: 3000 })).unwrap(), DONE);
    assert_eq!(entry("adguard.home").unwrap()["forward_host"], "172.19.0.1");
    // whose each name is
    let names = npm.list().unwrap();
    let whose: Vec<(&str, &Owner, &str, &str)> =
        names.iter().map(|n| (n.host.as_str(), &n.owner, n.to.as_str(), n.source.as_str())).collect();
    let moi = |key: &str| Owner::Moi(key.into());
    assert_eq!(
        whose,
        vec![
            ("adguard.home", &moi("route:adguard.home"), "http://172.19.0.1:3000", "proxy host 4"),
            ("also.home", &Owner::Other, "http://192.168.7.5:8080", "proxy host 1"),
            ("gone.example.com", &Owner::Other, "404", "404 host 1"),
            ("old.example.com", &Owner::Other, "redirect to new.example.com", "redirection host 1"),
            ("old.home", &moi("route:old.home"), "redirect to https://wiki.example.com/start", "proxy host 3"),
            ("taken.home", &Owner::Other, "http://192.168.7.5:8080", "proxy host 1"),
            ("wiki.example.com", &moi("app:wiki"), "http://outline:3000", "proxy host 2"),
        ]
    );
    // names somebody else's entries answer, of every kind
    for (host, by) in [
        ("taken.home", "proxy host 1"),
        ("also.home", "proxy host 1"),
        ("old.example.com", "redirection host 1"),
        ("gone.example.com", "404 host 1"),
    ] {
        match npm.put(&route(host, container("outline", 3000))) {
            Err(Error::Taken { host: taken, by: who }) => assert_eq!((taken.as_str(), who.as_str()), (host, by)),
            other => panic!("{host}: {other:?}"),
        }
    }
    // no certificate for the name: said, nothing made
    let mut secure = route("secure.home", container("outline", 3000));
    secure.scheme = Scheme::Https;
    match npm.put(&secure) {
        Err(Error::Missing(why)) => assert_eq!(
            why,
            "Nginx Proxy Manager has no certificate for secure.home: make one there (Certificates), then moi uses it"
        ),
        other => panic!("{other:?}"),
    }
    assert!(matches!(npm.put(&route("x.home", container("supabase-studio", 3000))), Err(Error::Unreachable(_))));
    assert_eq!(entry("secure.home"), None);
    // nginx refuses: a new entry goes away again, a changed one gets its fields back
    state.lock().unwrap().nginx_refuses = true;
    match npm.put(&route("new.home", container("outline", 3000))) {
        Err(Error::Refused(why)) => assert_eq!(why, "nginx: [emerg] no"),
        other => panic!("{other:?}"),
    }
    assert_eq!(entry("new.home"), None);
    let kept = entry("old.home").unwrap()["advanced_config"].clone();
    assert!(matches!(
        npm.put(&route("old.home", To::Redirect("https://elsewhere.example.com".into()))),
        Err(Error::Refused(_))
    ));
    assert_eq!(entry("old.home").unwrap()["advanced_config"], kept);
    state.lock().unwrap().nginx_refuses = false;
    // removed: moi's only
    assert_eq!(npm.remove("taken.home").unwrap(), SAME);
    assert_eq!(npm.remove("old.home").unwrap(), DONE);
    assert_eq!(npm.remove("old.home").unwrap(), SAME);
    assert_eq!(entry("old.home"), None);
    assert!(entry("taken.home").is_some());
}
