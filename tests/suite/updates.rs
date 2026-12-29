//! Containers kept up to date (ARCHITECTURE.md § Updates): what a night does with a newer image, a
//! bad one put back with its data, what lives in another's network, what is only said, the list and
//! its undo, a release that is pinned, a plain container, and Watchtower. The registry is played in
//! its own protocol; Docker is an engine that makes a container again on the image its tag names.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;
use crate::common::fake_kuma::FakeKuma;

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::{Arc, Mutex};

use cestmoi::cli;
use cestmoi::config::{self, Loaded, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::{Cmd, CmdOutput, FixtureHost, Host};
use cestmoi::routes::Cx;
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;
use cestmoi::updates::{self, Report};
use common::server::{self, Build, Server};
use serde_json::{Value, json};

const CONFIG: &str = "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n";

fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ----------------------------------------------------------------------------- the registry

/// What the registry has: each `repository:tag`, with its digest, labels and environment.
#[derive(Debug, Clone, Default)]
struct Registry(Arc<Mutex<BTreeMap<String, Value>>>);

impl Registry {
    /// Put an image under a tag. Its digest is made from `build`.
    fn has(&self, name: &str, build: &str, version: Option<&str>, env: &[&str]) {
        let labels = version.map_or(json!({}), |v| json!({ "org.opencontainers.image.version": v }));
        let image = json!({ "digest": digest(build), "Labels": labels, "Env": env });
        self.0.lock().unwrap().insert(name.to_string(), image);
    }

    fn get(&self, name: &str) -> Option<Value> {
        self.0.lock().unwrap().get(name).cloned()
    }

    fn serve(&self, fixture: &FixtureHost) {
        let answer = |status: &str, headers: &str, body: &str| {
            format!("HTTP/1.1 {status}\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len())
                .into_bytes()
        };
        fixture.set_http_at(
            "auth.docker.io:443",
            Arc::new(move |_, raw| {
                let text = String::from_utf8_lossy(raw).into_owned();
                assert!(text.contains("scope=repository%3A") && text.contains("%3Apull"), "{text}");
                answer("200 OK", "", "{\"token\":\"FAKE-registry-token\"}")
            }),
        );
        let images = self.0.clone();
        fixture.set_http_at(
            "registry-1.docker.io:443",
            Arc::new(move |_, raw| {
                let text = String::from_utf8_lossy(raw).into_owned();
                let mut words = text.split(' ');
                let (method, path) = (words.next().unwrap(), words.next().unwrap());
                if !text.contains("Authorization: Bearer FAKE-registry-token\r\n") {
                    let ask = "WWW-Authenticate: Bearer realm=\"https://auth.docker.io/token\",service=\"registry.docker.io\"\r\n";
                    return answer("401 Unauthorized", ask, "");
                }
                let images = images.lock().unwrap();
                let rest = path.trim_start_matches("/v2/");
                if let Some((repository, _)) = rest.split_once("/tags/list") {
                    let tags: Vec<&str> =
                        images.keys().filter_map(|k| k.rsplit_once(':')).filter(|(r, _)| *r == repository).map(|(_, t)| t).collect();
                    return answer("200 OK", "", &json!({ "tags": tags }).to_string());
                }
                if let Some((_, blob)) = rest.split_once("/blobs/") {
                    let image = images.values().find(|i| i["digest"] == blob).unwrap();
                    return answer("200 OK", "", &json!({ "config": image }).to_string());
                }
                let (repository, wanted) = rest.split_once("/manifests/").unwrap();
                if wanted.starts_with("sha256:") {
                    return answer("200 OK", "", &json!({ "config": { "digest": wanted } }).to_string());
                }
                let Some(image) = images.get(&format!("{repository}:{wanted}")) else { return answer("404 Not Found", "", "") };
                let digest = image["digest"].as_str().unwrap();
                let index = json!({ "manifests": [
                    { "digest": "sha256:other", "platform": { "os": "linux", "architecture": "arm64" } },
                    { "digest": digest, "platform": { "os": "linux", "architecture": "amd64" } },
                ] });
                let body = if method == "HEAD" { String::new() } else { index.to_string() };
                answer("200 OK", &format!("Docker-Content-Digest: {digest}\r\n"), &body)
            }),
        );
    }
}

fn digest(build: &str) -> String {
    format!("sha256:{}", server::id(build))
}

// ------------------------------------------------------------------------------- the engine

/// Docker as far as an update sees it: images by their id, tags, and containers that are made again
/// on what their tag names.
struct Engine {
    build: Build,
    /// Tag → image.
    tags: BTreeMap<String, Value>,
    images: Vec<Value>,
    containers: Vec<Value>,
    /// The images nothing runs well on.
    bad: Vec<String>,
    made: usize,
    registry: Registry,
    /// What an app does to its data when it starts: a file it writes, with its image.
    writes: Vec<(String, String)>,
}

fn library(reference: &str) -> String {
    let name = reference.trim_start_matches("docker.io/");
    let name = if name.rsplit('/').next().unwrap().contains(':') { name.to_string() } else { format!("{name}:latest") };
    if name.contains('/') { name } else { format!("library/{name}") }
}

impl Engine {
    fn image(reference: &str, from: &Value) -> Value {
        let digest = from["digest"].as_str().unwrap();
        let name = reference.rsplit_once(':').filter(|(_, tag)| !tag.contains('/')).map_or(reference, |(name, _)| name);
        json!({
            "Id": digest.replace("sha256:", "sha256:1d"), "RepoTags": [reference], "RepoDigests": [format!("{name}@{digest}")],
            "Architecture": "amd64", "Config": { "Labels": from["Labels"], "Env": from["Env"] }, "Labels": from["Labels"],
        })
    }

    fn publish(&self, fixture: &FixtureHost) {
        let mut build = self.build.clone();
        for c in &self.containers {
            build.container(server::Container(c.clone()));
        }
        build.engine(fixture);
        for image in &self.images {
            fixture.set_docker(&at(image["Id"].as_str().unwrap()), &image.to_string());
        }
        for (tag, image) in &self.tags {
            fixture.set_docker(&at(tag), &image.to_string());
        }
    }

    fn make(&mut self, fixture: &FixtureHost, name: &str) {
        self.made += 1;
        let n = self.made;
        let c = self.containers.iter_mut().find(|c| c["Name"] == format!("/{name}")).unwrap();
        let tag = c["Config"]["Image"].as_str().unwrap().to_string();
        let image = &self.tags[&tag];
        c["Image"] = image["Id"].clone();
        c["Id"] = json!(server::id(&format!("{name} {n}")));
        let well =
            !self.bad.iter().any(|bad| image["Id"].as_str().unwrap().contains(bad.trim_start_matches("sha256:")));
        c["State"]["Running"] = json!(well);
        c["State"]["ExitCode"] = json!(if well { 0 } else { 1 });
        for (_, file) in self.writes.iter().filter(|(app, _)| app == name) {
            fixture.write(Path::new(file), format!("written by {}", image["Id"]).as_bytes(), 0o644).unwrap();
        }
    }
}

fn at(reference: &str) -> String {
    format!("/images/{}/json", cestmoi::net::encode(reference))
}

/// A server whose containers run what the registry had, each with what it runs now.
struct Home {
    server: Server,
    engine: Arc<Mutex<Engine>>,
    registry: Registry,
}

/// Copy or move a folder of the fixture's, as `cp -a` and `mv` do.
fn copy(host: &dyn Host, from: &Path, to: &Path) {
    if host.metadata(from).unwrap().kind == cestmoi::host::FileKind::Dir {
        host.create_dir_all(to, 0o755).unwrap();
        for name in host.read_dir(from).unwrap() {
            copy(host, &from.join(&name), &to.join(&name));
        }
    } else {
        host.create_dir_all(to.parent().unwrap(), 0o755).unwrap();
        host.write(to, &host.read(from).unwrap(), 0o644).unwrap();
    }
}

impl Home {
    fn open(test: &str, containers: Vec<server::Container>, registry: &Registry) -> Self {
        let mut build = Build::debian();
        build.network(server::network("web", "bridge")).free(200);
        let server = build.open(test);
        common::write_config(&server.fixture, CONFIG, None);
        registry.serve(&server.fixture);
        let mut engine = Engine {
            build,
            tags: BTreeMap::new(),
            images: Vec::new(),
            containers: containers.into_iter().map(|c| c.0).collect(),
            bad: Vec::new(),
            made: 0,
            registry: registry.clone(),
            writes: Vec::new(),
        };
        for c in &mut engine.containers {
            let tag = c["Config"]["Image"].as_str().unwrap().to_string();
            if let Some(from) = registry.get(&library(&tag)) {
                let image = Engine::image(&tag, &from);
                c["Image"] = image["Id"].clone();
                engine.images.push(image.clone());
                engine.tags.insert(tag, image);
            }
            // Docker says of a mount whether it may be written
            for mount in c["Mounts"].as_array_mut().unwrap() {
                if mount["RW"].is_null() {
                    mount["RW"] = json!(true);
                }
                let source = Path::new(mount["Source"].as_str().unwrap());
                if source.starts_with("/opt") || source.starts_with("/srv") {
                    server.host.create_dir_all(source, 0o755).unwrap();
                }
            }
        }
        engine.publish(&server.fixture);
        let engine = Arc::new(Mutex::new(engine));
        let (of, fixture) = (engine.clone(), Arc::downgrade(&server.fixture));
        server.fixture.set_programs(Arc::new(move |cmd: &Cmd| {
            let fixture = fixture.upgrade()?;
            let line = cmd.line();
            let words: Vec<&str> = line.split(' ').collect();
            let ok = CmdOutput { status: 0, ..CmdOutput::default() };
            match words.as_slice() {
                ["cp", "-a", "--reflink=auto", "-T", from, to] => {
                    copy(fixture.as_ref(), Path::new(from), Path::new(to))
                }
                ["mv", "-T", from, to] => {
                    copy(fixture.as_ref(), Path::new(from), Path::new(to));
                    cestmoi::init::remove_tree(fixture.as_ref(), Path::new(from)).unwrap();
                }
                ["chown" | "chmod", like, _] if like.starts_with("--reference=") => {}
                ["docker", "pull", "--quiet", tag] => {
                    let mut engine = of.lock().unwrap();
                    let from = engine.registry.get(&library(tag)).unwrap();
                    let image = Engine::image(tag, &from);
                    engine.images.push(image.clone());
                    engine.tags.insert((*tag).to_string(), image);
                    engine.publish(&fixture);
                }
                ["docker", "tag", id, tag] => {
                    let mut engine = of.lock().unwrap();
                    let named = engine.tags.get(*id).cloned();
                    let image = named.or_else(|| engine.images.iter().find(|i| i["Id"] == *id).cloned()).unwrap();
                    engine.tags.insert((*tag).to_string(), image);
                    engine.publish(&fixture);
                }
                ["docker", "rm", "-f", name] => {
                    let mut engine = of.lock().unwrap();
                    engine.containers.retain(|c| c["Name"] != format!("/{name}"));
                    engine.publish(&fixture);
                }
                [
                    "docker",
                    "compose",
                    "-p",
                    _,
                    "--project-directory",
                    dir,
                    ..,
                    "never",
                    "--force-recreate",
                    service,
                ]
                | ["docker", "compose", "-p", _, "--project-directory", dir, .., "never", service] => {
                    let mut engine = of.lock().unwrap();
                    let file = fixture.read_to_string(&Path::new(dir).join("compose.yaml")).unwrap();
                    let c = engine
                        .containers
                        .iter_mut()
                        .find(|c| {
                            c["Config"]["Labels"]["com.docker.compose.service"] == *service
                                && c["Config"]["Labels"]["com.docker.compose.project.working_dir"] == *dir
                        })
                        .unwrap();
                    let image = &cestmoi::yaml::parse(&file)["services"][*service]["image"];
                    if image.is_string() {
                        c["Config"]["Image"] = image.clone();
                    }
                    let name = c["Name"].as_str().unwrap().trim_start_matches('/').to_string();
                    engine.make(&fixture, &name);
                    engine.publish(&fixture);
                }
                _ => return None,
            }
            Some(ok)
        }));
        Self { server, engine, registry: registry.clone() }
    }

    fn put(&self, path: &str, text: &str) {
        self.server.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        self.server.host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    }

    fn read(&self, path: &str) -> String {
        self.server.host.read_to_string(Path::new(path)).unwrap_or_else(|e| panic!("{path}: {e}"))
    }

    fn loaded(&self) -> Loaded {
        config::load(self.server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap()
    }

    fn db(&self) -> Db {
        let state = StateDir::new("/var/lib/moi");
        state.ensure(self.server.host.as_ref()).unwrap();
        state.open_db(self.server.host.as_ref()).unwrap()
    }

    /// What a night does, with its changes kept as the daemon keeps them.
    fn night(&self) -> Report {
        let (loaded, state, db) = (self.loaded(), StateDir::new("/var/lib/moi"), self.db());
        let cx = Cx { host: &self.server.host, loaded: &loaded, state: &state, db: &db };
        let report = updates::run(&cx, &Docker::new(self.server.host.clone()), None).unwrap();
        let changes = self.server.host.changes().take();
        cestmoi::talk::store(&db, self.server.host.now(), &changes).unwrap();
        report
    }

    fn moi(&self, args: &[&str]) -> (u8, String) {
        let mut out = Vec::new();
        match cli::execute(&cli::parse(args).unwrap(), self.server.host.clone(), &mut out) {
            Ok(()) => (0, String::from_utf8(out).unwrap()),
            Err(e) => (e.exit_code(), format!("{}{e}", String::from_utf8(out).unwrap())),
        }
    }

    /// The image a container runs, by its build.
    fn runs(&self, name: &str, build: &str) -> bool {
        let engine = self.engine.lock().unwrap();
        let c = engine.containers.iter().find(|c| c["Name"] == format!("/{name}")).unwrap();
        c["Image"] == digest(build).replace("sha256:", "sha256:1d") && c["State"]["Running"] == true
    }

    /// Where a command starting like this was run, among all.
    fn when(&self, start: &str) -> usize {
        let ran = self.server.fixture.commands_run();
        ran.iter().position(|c| c.starts_with(start)).unwrap_or_else(|| panic!("{start} in {ran:#?}"))
    }

    fn ran(&self, start: &str) -> usize {
        self.server.fixture.commands_run().iter().filter(|c| c.starts_with(start)).count()
    }

    fn log(&self) -> String {
        self.moi(&["log"]).1
    }
}

/// The first `moi undo <code>` of a log.
fn undo_code(log: &str) -> String {
    let codes = log.split("`moi undo ").skip(1).filter_map(|rest| rest.split('`').next());
    codes.map(str::to_string).find(|code| !code.contains(char::is_whitespace)).unwrap_or_else(|| panic!("{log}"))
}

/// A Compose service in `/opt/<project>`.
fn service(project: &str, name: &str, image: &str) -> server::Container {
    let mut c = server::container(name, image).compose(project, name).on("web");
    let dir = format!("/opt/{project}");
    c.0["Config"]["Labels"]["com.docker.compose.project.working_dir"] = json!(dir);
    c.0["Config"]["Labels"]["com.docker.compose.project.config_files"] = json!(format!("{dir}/compose.yaml"));
    c
}

/// A reading app with its database, and films it shares with another app.
fn library_stack(test: &str) -> Home {
    let registry = Registry::default();
    registry.has("example/reader:latest", "reader 1.4", Some("1.4.0"), &[]);
    registry.has("example/player:latest", "player 1", None, &[]);
    registry.has("library/postgres:16", "postgres 16.3", None, &["PG_MAJOR=16", "PG_VERSION=16.3"]);
    let mut database = service("reader", "reader-db", "postgres:16").bind("/opt/reader/db", "/var/lib/postgresql/data");
    database.0["Config"]["Env"] = json!(["PG_MAJOR=16", "PG_VERSION=16.3"]);
    let containers = vec![
        service("reader", "reader", "example/reader:latest")
            .bind("/opt/reader/config", "/config")
            .bind("/srv/books", "/books"),
        database,
        server::container("player", "example/player:latest").bind("/srv/books", "/books").on("web"),
    ];
    let home = Home::open(test, containers, &registry);
    home.put(
        "/opt/reader/compose.yaml",
        "services:\n  reader:\n    image: example/reader:latest\n  reader-db:\n    image: postgres:16\n",
    );
    home.put("/opt/reader/config/app.db", "the old schema");
    home.put("/opt/reader/db/base", "rows");
    home.put("/srv/books/one.epub", "a book");
    home.engine.lock().unwrap().writes.push(("reader".into(), "/opt/reader/config/app.db".into()));
    let (code, out) = home.moi(&["updates", "watch", "reader"]);
    assert_eq!(code, 0, "{out}");
    home
}

// ------------------------------------------------------------------------------------- tests

#[test]
fn a_newer_image_is_taken_after_a_copy_of_what_the_app_keeps_and_can_be_undone() {
    let home = library_stack("updates-night");
    assert_eq!(home.night().line(), "1 app looked at, nothing new to take");
    assert_eq!(home.ran("docker pull"), 0);

    home.registry.has("example/reader:latest", "reader 1.5", Some("1.5.0"), &[]);
    home.registry.has("example/player:latest", "player 2", None, &[]);
    let report = home.night();
    assert_eq!((report.updated.len(), report.failed.len()), (1, 0), "{report:?}");
    assert!(report.updated[0].starts_with("reader updated to 1.5.0 ("), "{report:?}");
    assert!(home.runs("reader", "reader 1.5"));
    // nobody asked for the player
    assert!(home.runs("player", "player 1") && home.ran("docker pull") == 1);

    // the image first, while the app still runs; then its settings and its database's data; never
    // the books another app writes as well
    let copies: Vec<String> =
        home.server.fixture.commands_run().into_iter().filter(|c| c.starts_with("cp -a")).collect();
    assert_eq!(copies.len(), 2, "{copies:#?}");
    assert!(
        copies[0].contains(" /opt/reader/config /var/lib/moi/archive/updates/")
            && copies[1].contains(" /opt/reader/db ")
    );
    assert!(home.when("docker pull") < home.when("cp -a") && home.when("cp -a") < home.when("docker compose"));
    let asked = home.server.fixture.docker_requests();
    let stop = |name: &str| asked.iter().position(|r| r.starts_with(&format!("POST /containers/{name}/stop"))).unwrap();
    assert!(stop("reader") < stop("reader-db"), "{asked:#?}");
    assert!(asked.iter().any(|r| r.starts_with("POST /containers/reader-db/start")));

    let log = home.log();
    assert!(
        flat(&log).contains("example/reader:latest, 1.4.0 (")
            && flat(&log).contains("→ example/reader:latest, 1.5.0 ("),
        "{log}"
    );
    assert!(flat(&log).contains("not in moi's copy from before: /srv/books (other apps write there too)"), "{log}");
    assert!(home.read("/opt/reader/config/app.db").contains("written by"));

    // its undo: the old image, and what it kept then
    let code = undo_code(&log);
    let (status, out) = home.moi(&["undo", &code, "--yes"]);
    assert_eq!(status, 0, "{out}");
    assert!(home.runs("reader", "reader 1.4"), "{out}");
    // the old image had a name of moi's from before its own moved on
    assert!(home.when("docker tag sha256:") < home.when("docker pull"));
    let since = home.moi(&["archive"]).1;
    assert!(since.contains("-reader-since"), "{since}");
    // and the night does not take it again
    let report = home.night();
    assert!(report.updated.is_empty() && report.failed.is_empty(), "{report:?}");
    assert!(home.runs("reader", "reader 1.4"));
    // until the registry has yet another
    home.registry.has("example/reader:latest", "reader 1.5.1", Some("1.5.1"), &[]);
    assert_eq!(home.night().updated.len(), 1);
}

/// A chat's update: its plan cannot look at an image that nobody pulled yet, and shows the change that the
/// apply then makes.
#[test]
fn an_update_is_planned_whole_and_then_made() {
    use cestmoi::mcp::plan::{self, Applied};
    let home = library_stack("updates-planned");
    home.registry.has("example/reader:latest", "reader 1.5", Some("1.5.0"), &[]);
    let words = ["updates", "now", "reader"].map(str::to_string);
    let made = plan::make(&home.server.host, &words, &BTreeMap::new()).unwrap();
    assert_eq!((made.error.as_deref(), made.changes.len()), (None, 1), "{}", made.output);
    assert!(home.runs("reader", "reader 1.4") && home.ran("docker pull") == 0);
    let Applied::Done { changes, error, .. } =
        plan::apply(&home.server.host, &made, &BTreeMap::new(), "Claude", None).unwrap()
    else {
        panic!("nothing moved since the plan");
    };
    assert_eq!((error, &changes[0].what), (None, &made.changes[0].what));
    assert_eq!((&changes[0].before, &changes[0].after), (&made.changes[0].before, &made.changes[0].after));
    assert!(home.runs("reader", "reader 1.5"));
}

/// An app's logs are in no copy of what it keeps, however large, and go on where they were when the
/// app is put back.
#[test]
fn an_apps_logs_are_not_copied_and_stay_when_it_is_put_back() {
    let home = library_stack("updates-logs");
    home.put("/opt/reader/config/logs/reader.log", "a long year");
    home.registry.has("example/reader:latest", "reader 1.5", Some("nightly"), &[]);
    let report = home.night();
    // a label that names no release is not said as one
    assert!(report.updated[0].starts_with("reader updated to the build "), "{report:?}");
    let kept = |what: &str| -> Vec<String> {
        let root = Path::new("/var/lib/moi/archive/updates");
        let host = &home.server.host;
        let copies = host.read_dir(root).unwrap().into_iter();
        // (what it wrote since is kept without the `data`)
        let has =
            |name: &str, data: &str| host.exists(&root.join(name).join(data).join("opt/reader/config").join(what));
        copies.filter(|name| has(name, "data") || has(name, "")).collect()
    };
    assert_eq!((kept("app.db").len(), kept("logs").len()), (1, 0));
    assert!(home.ran("chown --reference=/opt/reader/config ") == 1 && home.ran("chmod --reference=") == 1);

    home.put("/opt/reader/config/logs/reader.log", "a long year and a day");
    let (status, out) = home.moi(&["undo", &undo_code(&home.log()), "--yes"]);
    assert_eq!(status, 0, "{out}");
    assert_eq!(home.read("/opt/reader/config/logs/reader.log"), "a long year and a day");
    assert_eq!((kept("app.db").len(), kept("logs").len()), (2, 0));
}

#[test]
fn an_image_that_is_not_well_is_put_back_with_the_data_and_not_tried_again() {
    let home = library_stack("updates-bad");
    let kuma = FakeKuma::new("2.5.13", "admin", "FAKE-pw");
    kuma.serve(&home.server.fixture);
    home.registry.has("example/reader:latest", "reader 1.5", Some("1.5.0"), &[]);
    home.engine.lock().unwrap().bad.push(digest("reader 1.5"));
    let report = home.night();
    assert_eq!((report.updated.len(), report.failed.len()), (0, 1), "{report:?}");
    assert!(report.failed[0].starts_with("reader was not well on 1.5.0 ("), "{report:?}");
    assert!(
        report.failed[0].contains("is back on 1.4.0") && report.failed[0].contains("reader does not run (exit code 1)"),
        "{report:?}"
    );
    assert!(home.runs("reader", "reader 1.4"));
    // the copy of the data went back before the old image started
    let copies: Vec<String> =
        home.server.fixture.commands_run().into_iter().filter(|c| c.starts_with("cp -a")).collect();
    assert!(copies.last().unwrap().ends_with(" /opt/reader/db"), "{copies:#?}");
    assert!(copies.iter().any(|c| c.ends_with(" /opt/reader/config")), "{copies:#?}");
    // told once: the next night is fine, and the screen says what happened
    let next = home.night();
    assert!(next.failed.is_empty() && home.ran("docker pull") == 1, "{next:?}");
    let lately = updates::lately(&home.db(), 0);
    assert!(lately[0].1.starts_with("reader was not well on 1.5.0"), "{lately:?}");
    assert!(updates::waiting(&home.loaded().config, &home.db()).is_empty());
    // asked for by name, it is tried again
    home.engine.lock().unwrap().bad.clear();
    let (code, out) = home.moi(&["updates", "now", "reader"]);
    assert_eq!(code, 0, "{out}");
    assert!(home.runs("reader", "reader 1.5"), "{out}");
}

#[test]
fn what_lives_in_a_vpns_network_is_made_again_after_it() {
    let registry = Registry::default();
    registry.has("example/vpn:latest", "vpn 1", None, &[]);
    registry.has("example/torrents:latest", "torrents 1", None, &[]);
    let vpn = service("media", "vpn", "example/vpn:latest");
    let mut torrents = service("media", "torrents", "example/torrents:latest");
    torrents.0["HostConfig"]["NetworkMode"] = json!(format!("container:{}", server::id("vpn")));
    let home = Home::open("updates-vpn", vec![vpn, torrents], &registry);
    home.put("/opt/media/compose.yaml", "services:\n  vpn:\n    image: example/vpn:latest\n  torrents:\n    image: example/torrents:latest\n    network_mode: service:vpn\n");
    home.moi(&["updates", "watch", "vpn"]);
    registry.has("example/vpn:latest", "vpn 2", None, &[]);
    let report = home.night();
    assert_eq!(report.updated.len(), 1, "{report:?}");
    let up = |service: &str| {
        let ran = home.server.fixture.commands_run();
        ran.iter().position(|c| c.starts_with("docker compose") && c.ends_with(&format!(" {service}"))).unwrap()
    };
    assert!(up("vpn") < up("torrents"));
    assert!(home.server.fixture.commands_run()[up("torrents")].contains("--force-recreate"));
    // on the image it had: it was not asked about
    assert!(home.runs("vpn", "vpn 2") && home.runs("torrents", "torrents 1"));
}

#[test]
fn a_databases_new_major_version_is_only_said_and_a_new_minor_one_is_taken() {
    let home = library_stack("updates-database");
    home.moi(&["updates", "watch", "reader-db"]);
    home.registry.has("library/postgres:16", "postgres 16.4", None, &["PG_MAJOR=16", "PG_VERSION=16.4"]);
    let report = home.night();
    assert_eq!(report.updated.len(), 1, "{report:?}");
    assert!(home.runs("reader-db", "postgres 16.4"));

    // the tag moves to a major version whose files the old data is not
    home.registry.has("library/postgres:16", "postgres 17.0", None, &["PG_MAJOR=17", "PG_VERSION=17.0"]);
    let report = home.night();
    assert!(report.updated.is_empty() && report.failed.is_empty(), "{report:?}");
    assert!(report.waiting[0].contains("it is a database, and 17 does not read the data 16 wrote"), "{report:?}");
    assert!(home.runs("reader-db", "postgres 16.4"));
    let (code, out) = home.moi(&["updates", "bump", "reader-db", "--yes"]);
    assert_eq!(code, 2, "{out}");
    assert!(out.contains("Its data goes over with a dump"), "{out}");
}

#[test]
fn a_large_step_waits_for_a_yes_and_for_an_app_before_its_first_major_a_minor_one_is_large() {
    let registry = Registry::default();
    registry.has("example/notes:latest", "notes 0.18.1", Some("0.18.1"), &[]);
    let home = Home::open("updates-large", vec![server::container("notes", "example/notes").on("web")], &registry);
    // named without a tag, which is `latest`
    home.moi(&["updates", "watch", "notes"]);
    registry.has("example/notes:latest", "notes 0.19.0", Some("0.19.0"), &[]);
    let report = home.night();
    assert!(report.updated.is_empty(), "{report:?}");
    assert!(report.waiting[0].starts_with("notes 0.19.0 is out: it is a new major version"), "{report:?}");
    let waiting = updates::waiting(&home.loaded().config, &home.db());
    assert_eq!(
        waiting,
        [("notes 0.19.0 is out: look at it and take it with".to_string(), "moi updates bump notes".to_string())]
    );
    // `major = "take"` takes it like any other
    let config =
        format!("{}\n", home.read("/etc/moi/moi.toml").replace("[updates]\n", "[updates]\nmajor = \"take\"\n"));
    home.put("/etc/moi/moi.toml", &config);
    assert_eq!(home.loaded().config.updates.major, "take", "{config}");
    assert_eq!(home.night().updated.len(), 1);
}

#[test]
fn the_list_is_kept_by_two_commands_each_the_others_undo_and_what_is_anothers_is_refused() {
    let registry = Registry::default();
    registry.has("example/reader:latest", "reader 1", None, &[]);
    registry.has("example/deployed:latest", "deployed 1", None, &[]);
    let mut tool = server::container("deployer", "example/deployer:1")
        .bind("/var/run/docker.sock", "/var/run/docker.sock")
        .bind("/opt/deployed", "/opt/deployed")
        .on("web");
    tool.0["Config"]["Labels"] = json!({});
    let containers = vec![
        service("reader", "reader", "example/reader:latest"),
        service("deployed/site", "site", "example/deployed:latest"),
        tool,
    ];
    let home = Home::open("updates-list", containers, &registry);
    let (code, out) = home.moi(&["updates", "watch", "reader"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(home.loaded().config.updates.watch, ["reader/reader"]);
    assert!(home.log().contains("`moi updates unwatch reader`"), "{}", home.log());
    let (_, out) = home.moi(&["updates", "watch", "reader"]);
    assert!(out.contains("reader is kept up to date by moi already"), "{out}");
    let (code, _) = home.moi(&["updates", "unwatch", "reader"]);
    assert_eq!((code, home.loaded().config.updates.watch.len()), (0, 0));
    assert!(home.log().contains("`moi updates watch reader`"), "{}", home.log());

    let (code, out) = home.moi(&["updates", "watch", "reader", "site"]);
    assert_eq!((code, home.loaded().config.updates.watch.len()), (2, 0), "{out}");
    assert!(out.contains("deployed by the container deployer"), "{out}");
    let (code, out) = home.moi(&["updates", "watch", "nobody"]);
    assert_eq!(code, 2, "{out}");

    registry.has("example/reader:latest", "reader 2", None, &[]);
    let (_, out) = home.moi(&["updates"]);
    let line = out.lines().find(|l| l.starts_with("reader ")).unwrap();
    assert_eq!(flat(line), "reader example/reader:latest no a newer image is out", "{out}");
    assert!(
        out.contains("Not moi's to update:\n  ") && out.contains("site: deployed by the container deployer"),
        "{out}"
    );
    // nothing on the list: a night touches nothing
    assert_eq!(home.night().looked, 0);
    assert_eq!(home.ran("docker pull"), 0);
}

#[test]
fn moi_s_own_release_moves_within_its_major_version_and_the_owners_only_after_a_yes() {
    let registry = Registry::default();
    for (tag, build) in
        [("2.5.13", "kuma 2.5.13"), ("2.6.0", "kuma 2.6.0"), ("2.7.0-beta.1", "kuma beta"), ("3.0.0", "kuma 3")]
    {
        registry.has(&format!("louislam/uptime-kuma:{tag}"), build, None, &[]);
    }
    for tag in ["10.10.7", "10.11.0"] {
        registry.has(&format!("example/films:{tag}"), &format!("films {tag}"), None, &[]);
    }
    let mut kuma = service("uptime-kuma", "uptime-kuma", "louislam/uptime-kuma:2.5.13");
    let labels = &mut kuma.0["Config"]["Labels"];
    labels["com.docker.compose.project.working_dir"] = json!("/opt/services/uptime-kuma");
    labels["com.docker.compose.project.config_files"] = json!("/opt/services/uptime-kuma/compose.yaml");
    let home = Home::open("updates-pins", vec![kuma, service("films", "films", "example/films:10.10.7")], &registry);
    home.put("/opt/services/uptime-kuma/compose.yaml", &cestmoi::monitors::install::compose("web", 3001));
    let films = "services:\n  films:\n    image: example/films:10.10.7   # tested\n";
    home.put("/opt/films/compose.yaml", films);
    home.moi(&["updates", "watch", "films"]);

    // what moi installed is on the list from the first look, said in the log and not asked
    let report = home.night();
    assert_eq!(home.loaded().config.updates.watch, ["uptime-kuma/uptime-kuma", "films/films"]);
    assert!(home.log().contains("moi installed it, and keeps what it installed up to date"), "{}", home.log());
    assert_eq!(report.updated.len(), 1, "{report:?}");
    assert!(home.runs("uptime-kuma", "kuma 2.6.0"), "{report:?}");
    assert!(home.read("/opt/services/uptime-kuma/compose.yaml").contains("image: louislam/uptime-kuma:2.6.0\n"));
    let waiting = report.waiting.join("\n");
    assert!(
        waiting.contains("Uptime Kuma 3.0.0 is out") && waiting.contains("films 10.11.0 is out: your compose file"),
        "{waiting}"
    );
    assert_eq!(home.read("/opt/films/compose.yaml"), films);

    // taken off the list, it stays off
    home.moi(&["updates", "unwatch", "uptime-kuma"]);
    home.night();
    assert_eq!(home.loaded().config.updates.watch, ["films/films"]);

    // the user's: asked, then written into the file, with the copy the undo puts back
    home.server.fixture.answer("");
    let (_, out) = home.moi(&["updates", "bump", "films"]);
    assert!(out.contains("Nothing was changed: films stays on example/films:10.10.7"), "{out}");
    let asked = flat(&home.server.fixture.asked()[0]);
    assert!(
        asked.contains("writes it into /opt/films/compose.yaml") && asked.ends_with("Update it now? [y/N]"),
        "{asked}"
    );
    home.server.fixture.answer("y");
    let (code, out) = home.moi(&["updates", "bump", "films"]);
    assert_eq!(code, 0, "{out}");
    assert_eq!(home.read("/opt/films/compose.yaml"), films.replace("10.10.7", "10.11.0"));
    assert!(home.runs("films", "films 10.11.0"));
    let log = home.log();
    let code = undo_code(&log);
    let (status, out) = home.moi(&["undo", &code, "--yes"]);
    assert_eq!((status, home.read("/opt/films/compose.yaml").as_str()), (0, films), "{out}");
    assert!(home.runs("films", "films 10.10.7"));
}

#[test]
fn a_plain_container_is_made_again_with_the_settings_it_was_given() {
    let registry = Registry::default();
    registry.has("example/dns:latest", "dns 1", None, &["PATH=/bin", "MODE=image"]);
    let mut c = server::container("dns", "example/dns:latest").publishes(53).on("web");
    c.0["Config"]["Env"] = json!(["PATH=/bin", "MODE=image", "UPSTREAM=1.1.1.1"]);
    c.0["Config"]["Hostname"] = json!(server::id("dns")[..12]);
    c.0["Config"]["Labels"] = json!({ "mine": "yes" });
    c.0["Mounts"] = json!([{ "Type": "volume", "Name": "abc", "Source": "/var/lib/docker/volumes/abc/_data", "Destination": "/data", "RW": true }]);
    let home = Home::open("updates-plain", vec![c.clone()], &registry);
    home.moi(&["updates", "watch", "dns"]);
    registry.has("example/dns:latest", "dns 2", None, &["PATH=/bin", "MODE=newer"]);
    // the engine answers with the new container once it was made
    let mut new = c.0.clone();
    new["Image"] = json!(digest("dns 2").replace("sha256:", "sha256:1d"));
    new["Id"] = json!(server::id("dns again"));
    home.server.fixture.set_docker_after("POST /containers/create", "/containers/dns/json", &new.to_string());
    let report = home.night();
    assert_eq!(report.updated.len(), 1, "{report:?}");
    let asked = home.server.fixture.docker_requests();
    let at = |request: &str| {
        asked.iter().position(|r| r.starts_with(request)).unwrap_or_else(|| panic!("{request}: {asked:#?}"))
    };
    assert!(at("POST /containers/dns/rename?name=dns-before-moi") < at("POST /containers/create?name=dns"));
    assert!(at("POST /containers/create?name=dns") < at("DELETE /containers/dns-before-moi?force=true"));
    let sent = home.server.fixture.docker_sent();
    let (_, body) = sent.iter().find(|(request, _)| request.contains("/containers/create")).unwrap();
    let spec: Value = serde_json::from_slice(body).unwrap();
    assert_eq!(spec["Image"], "example/dns:latest");
    assert_eq!(spec["Env"], json!(["UPSTREAM=1.1.1.1"]), "the image's own lines come from the new image");
    assert_eq!((spec["Labels"].clone(), spec["Hostname"].clone()), (json!({ "mine": "yes" }), Value::Null));
    assert_eq!(
        spec["HostConfig"]["Binds"],
        json!(["abc:/data"]),
        "a volume without a name of the user's stays its own"
    );
    assert!(spec["NetworkingConfig"]["EndpointsConfig"]["web"].is_object());
}

#[test]
fn watchtowers_list_is_offered_once_and_then_watchtower_goes_from_its_compose_file() {
    let registry = Registry::default();
    for app in ["radio", "films", "other"] {
        registry.has(&format!("example/{app}:latest"), app, None, &[]);
    }
    registry.has("containrrr/watchtower:latest", "watchtower", None, &[]);
    let label = |c: server::Container| c.label("com.centurylinklabs.watchtower.enable", "true");
    let mut tower = service("media", "watchtower", "containrrr/watchtower").env("WATCHTOWER_LABEL_ENABLE=true");
    tower = tower.bind("/var/run/docker.sock", "/var/run/docker.sock");
    let containers = vec![
        label(service("media", "radio", "example/radio:latest")),
        label(service("media", "films", "example/films:latest")),
        server::container("other", "example/other:latest").on("web"),
        tower,
    ];
    let home = Home::open("updates-watchtower", containers, &registry);
    let file = "services:\n  radio:\n    image: example/radio:latest\n\n  watchtower:\n    image: containrrr/watchtower\n    environment:\n      WATCHTOWER_LABEL_ENABLE: \"true\"\n\n  films:\n    image: example/films:latest\n";
    home.put("/opt/media/compose.yaml", file);
    let (_, out) = home.moi(&["updates"]);
    assert!(out.contains("Watchtower updates 2 of these: `moi doctor`"), "{out}");

    // a session that plans it takes the yes Enter gives, and that yes is the user's to give
    let words = ["doctor".to_string()];
    let plan = cestmoi::mcp::plan::make(&home.server.host, &words, &std::collections::BTreeMap::new()).unwrap();
    assert_eq!((plan.tier.as_str(), plan.why.as_deref()), ("waits", Some("answer")), "{plan:#?}");
    assert!(!plan.window_lets_through);

    home.server.fixture.answer("y");
    home.server.fixture.answer("y");
    let (_, out) = home.moi(&["doctor"]);
    let asked: Vec<String> = home.server.fixture.asked().iter().map(|q| flat(q)).collect();
    assert!(
        asked[0].contains("updates films, radio.") && asked[0].ends_with("Let moi do it instead? [Y/n]"),
        "{asked:#?}\n{out}"
    );
    assert!(
        asked[1].contains("takes it out of /opt/media/compose.yaml") && asked[1].ends_with("Remove it? [Y/n]"),
        "{asked:#?}"
    );
    assert_eq!(home.loaded().config.updates.watch, ["media/films", "media/radio"]);
    let left = home.read("/opt/media/compose.yaml");
    assert_eq!(
        left,
        "services:\n  radio:\n    image: example/radio:latest\n\n  films:\n    image: example/films:latest\n"
    );
    assert_eq!(home.ran("docker rm -f watchtower"), 1);
    // asked once
    home.moi(&["doctor"]);
    assert_eq!(home.server.fixture.asked().len(), 2);
    // the undo has the file as it was
    let log = home.log();
    assert!(log.contains("Watchtower (the container watchtower)"), "{log}");

    // a no is a no for good
    let home = Home::open(
        "updates-watchtower-no",
        vec![
            label(service("media", "radio", "example/radio:latest")),
            service("media", "watchtower", "containrrr/watchtower").env("WATCHTOWER_LABEL_ENABLE=true"),
        ],
        &registry,
    );
    home.put("/opt/media/compose.yaml", file);
    home.moi(&["updates"]);
    home.server.fixture.answer("n");
    home.moi(&["doctor"]);
    home.moi(&["doctor"]);
    assert_eq!(home.server.fixture.asked().len(), 1);
    assert!(home.loaded().config.updates.watch.is_empty() && home.ran("docker rm") == 0);
}

#[test]
fn the_nights_updates_wait_for_the_backup_and_the_backup_for_them() {
    let home = library_stack("updates-order");
    let config = format!(
        "{}\n[backup]\nenabled = true\nlocal_dir = \"/srv/backups\"\nschedule = \"03:30\"\n",
        home.read("/etc/moi/moi.toml")
    );
    home.put("/etc/moi/moi.toml", &config);
    home.put("/var/run/docker.sock", "");
    let mut daemon = cestmoi::daemon::Daemon::new(home.server.host.clone(), home.loaded()).unwrap();
    let next =
        |daemon: &cestmoi::daemon::Daemon, name: &str| daemon.jobs().iter().find(|j| j.name == name).unwrap().next;
    assert_eq!(next(&daemon, "updates"), next(&daemon, "backup"));
    let night = u64::try_from(next(&daemon, "backup")).unwrap();
    home.server.fixture.set_now(std::time::UNIX_EPOCH + std::time::Duration::from_secs(night + 1));
    let due = |daemon: &cestmoi::daemon::Daemon| daemon.due_now();
    assert!(
        due(&daemon).contains(&"backup".to_string()) && !due(&daemon).contains(&"updates".to_string()),
        "{:?}",
        due(&daemon)
    );
    assert!(daemon.begin("backup"));
    assert!(!due(&daemon).contains(&"updates".to_string()));
}

/// Why the newer version is not here is said for each app, in one sentence.
#[test]
fn why_an_app_is_not_on_its_newest_version_is_said() {
    use cestmoi::updates::{App, Newer, One, reason};
    let one = |watched: bool, not: Option<&str>| {
        let mut one = One::default();
        (one.container, one.watched, one.not) = ("notes".into(), watched, not.map(str::to_string));
        one
    };
    let newer = |waits: Option<&str>| App {
        newer: Some(Newer { digest: "sha256:new".into(), waits: waits.map(str::to_string), ..Newer::default() }),
        looked: 1,
        ..App::default()
    };
    assert_eq!(reason(&one(true, None), &App { looked: 1, ..App::default() }), None, "nothing is newer");
    assert!(reason(&one(true, None), &App::default()).unwrap().contains("not asked yet"));
    assert_eq!(reason(&one(true, None), &newer(None)).unwrap(), "it comes tonight");
    let not_watched = reason(&one(false, None), &newer(None)).unwrap();
    assert!(not_watched.contains("`moi updates watch notes`"), "{not_watched}");
    let waits = reason(&one(true, None), &newer(Some("it is a new major release"))).unwrap();
    assert!(waits.starts_with("it waits for you: it is a new major release"), "{waits}");
    let refused = App { refused: vec!["sha256:new".into()], ..newer(None) };
    assert!(reason(&one(true, None), &refused).unwrap().contains("put back"));
    assert!(reason(&one(true, Some("dokploy deploys it")), &newer(None)).unwrap().contains("dokploy deploys it"));
}
