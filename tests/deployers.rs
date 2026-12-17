//! What a deployer deploys, judged by one general rule and never by a tool's name (ARCHITECTURE.md
//! § Routes, Deployed by another tool, and § Backup): the same server laid out as a Dokploy-like and a
//! Coolify-like one, with other names, is judged the same. Its folders that the deployer writes again,
//! files a container writes again when it starts, and what a rebuild says of images built here.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;
use std::time::{Duration, SystemTime};

use cestmoi::audit::{self, Audit};
use cestmoi::backup::Identity;
use cestmoi::config::{self, Config, Paths};
use cestmoi::docker::Docker;
use cestmoi::snapshot::{self, View};
use cestmoi::state::StateDir;
use common::server::{self, Build, Container, Server};
use serde_json::{Value, json};

/// How a deployer is laid out on a server.
#[derive(Clone, Copy)]
struct Layout {
    tool: &'static str,
    /// The folder of its own it mounts beside the Docker socket.
    dir: &'static str,
    /// It runs as a Swarm task (Dokploy does), not a plain container (Coolify does).
    swarm: bool,
    /// The working directory of the Compose project it deploys.
    project: &'static str,
}

const DOKPLOY_LIKE: Layout =
    Layout { tool: "dokploy", dir: "/etc/dokploy", swarm: true, project: "/etc/dokploy/compose/shop-x1/code" };
const COOLIFY_LIKE: Layout =
    Layout { tool: "coolify", dir: "/data/coolify", swarm: false, project: "/data/coolify/applications/k3j4" };
/// A deployer that runs in the Swarm, with other names than Dokploy's.
const SHIPYARD: Layout =
    Layout { tool: "shipyard", dir: "/srv/shipyard", swarm: true, project: "/srv/shipyard/compose/shop-x1/code" };

/// When the deployer and its database started: a minute after the server did (its clock is
/// 2026-03-01 12:00 UTC, up for ten days).
const STARTED: &str = "2026-02-19T12:01:00Z";

/// A Swarm service, mounting these folders.
fn service(name: &str, image: &str, mounts: &[&str]) -> Value {
    let mut s = server::service(name, image, 1);
    s["Spec"]["TaskTemplate"]["ContainerSpec"]["Mounts"] =
        mounts.iter().map(|m| json!({ "Type": "bind", "Source": m, "Target": m })).collect();
    s
}

/// A container of `layout`, as a task of its service where the deployer runs in the Swarm.
fn workload(build: &mut Build, layout: Layout, name: &str, image: &str, task: &str, mounts: &[&str]) -> Container {
    if layout.swarm {
        build.service(service(name, image, mounts));
        server::container(&format!("{name}.1.{task}"), image).task_of(name)
    } else {
        server::container(name, image)
    }
}

/// A server with a deployer laid out as `layout`: the deployer (the Docker socket and its folder), its
/// database, an app it deploys as a Compose project in its folder, in the Swarm an app service built
/// here, and the owner's own stack in /opt/services with its data and logs.
fn build(layout: Layout, socket: bool) -> Build {
    let Layout { tool, dir, project, .. } = layout;
    let mut b = Build::debian();
    b.network(server::network("web", "bridge"));
    let mut mounts = vec![dir];
    if socket {
        mounts.insert(0, "/var/run/docker.sock");
    }
    let mut deployer = workload(&mut b, layout, tool, &format!("example/{tool}:1"), "aaa", &mounts).exposes(3000);
    for m in &mounts {
        deployer = deployer.bind(m, m);
    }
    deployer.0["State"]["StartedAt"] = json!(STARTED);
    b.container(deployer.on("web"));
    let postgres = format!("{tool}-postgres");
    let mut db = workload(&mut b, layout, &postgres, "postgres:16", "ccc", &[])
        .env("POSTGRES_PASSWORD=FAKEpostgrespassword")
        .env(&format!("POSTGRES_USER={tool}"))
        .env("PGDATA=/var/lib/postgresql/data")
        .volume(&format!("{postgres}-data"), "/var/lib/postgresql/data");
    db.0["State"]["StartedAt"] = json!(STARTED);
    b.container(db.on("web"));
    b.volume(server::volume(&format!("{postgres}-data")), 40);
    // its own files, and what it writes for its apps
    b.file(&format!("{dir}/traefik/traefik.yml"), "entryPoints: {}\n");
    b.file(&format!("{dir}/logs/blog-x1/build.log"), "built\n");
    b.file(&format!("{project}/docker-compose.yml"), "services: {}\n");
    b.container(
        server::container("shop-x1-web-1", "example/shop:2")
            .label("com.docker.compose.project", "shop-x1")
            .label("com.docker.compose.project.working_dir", project)
            .exposes(80)
            .on("web"),
    );
    // an app service, its image built on this server
    if layout.swarm {
        b.file(&format!("{dir}/applications/blog-x1/code/index.html"), "<html></html>\n");
        b.service(service("blog-x1", "blog-x1:latest", &[]));
        b.container(server::container("blog-x1.1.bbb", "blog-x1:latest").task_of("blog-x1").exposes(80).on("web"));
        b.image(server::image(&["blog-x1:latest"], 80, false));
    }
    // the owner's own stack
    b.file("/opt/services/notes/compose.yaml", "services: {}\n");
    b.file("/opt/services/notes/data/notes.json", "{}\n");
    b.file("/opt/services/notes/logs/notes.log", "started\n");
    b.container(
        server::container("notes", "example/notes:1")
            .label("com.docker.compose.project", "notes")
            .label("com.docker.compose.project.working_dir", "/opt/services/notes")
            .bind("/opt/services/notes/data", "/data")
            .bind("/opt/services/notes/logs", "/logs")
            .exposes(80)
            .on("web"),
    );
    b.dir("/mnt/backups");
    b
}

fn open(build: &Build, test: &str, backed_up: &[&str]) -> Server {
    let server = build.open(test);
    let paths: Vec<String> = backed_up.iter().map(|p| format!("\"{p}\"")).collect();
    common::write_config(
        &server.fixture,
        &format!(
            "[server]\nname = \"box\"\n\n[backup]\nenabled = true\nlocal_dir = \"/mnt/backups\"\npaths = [{}]\n",
            paths.join(", ")
        ),
        Some("[secrets]\n"),
    );
    // an engine that answers, in a Swarm of one node
    server.fixture.set_docker("/_ping", "\"OK\"");
    let info = json!({ "DockerRootDir": "/var/lib/docker",
        "Swarm": { "LocalNodeState": "active", "NodeID": "n0debox", "ControlAvailable": true } });
    server.fixture.set_docker("/info", &info.to_string());
    server.fixture.set_docker("/nodes", "[]");
    server
}

fn moi(server: &Server, args: &[&str]) -> String {
    let mut out = Vec::new();
    let _ = cestmoi::cli::execute(&cestmoi::cli::parse(args).unwrap(), server.host.clone(), &mut out);
    String::from_utf8(out).unwrap()
}

fn loaded(server: &Server) -> config::Loaded {
    config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap()
}

/// Snapshot, then audit.
fn audited(server: &Server) -> (Arc<Config>, Audit) {
    let loaded = loaded(server);
    let config = Arc::new(loaded.config);
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    let db = state.open_db(server.host.as_ref()).unwrap();
    snapshot::capture(&server.host, &config, &state, &db, &loaded.masker).unwrap();
    let audit = audit::run(&server.host, &config, &state, &loaded.masker).unwrap();
    (config, audit)
}

/// Every container as Docker inspects it, and every Swarm service.
fn items(server: &Server) -> Vec<Value> {
    let docker = Docker::new(server.host.clone());
    docker.containers_inspect().unwrap().into_iter().chain(docker.services().unwrap()).collect()
}

/// moi 0.9.14, rule A and B4 (the owner, 2026-12-17): a deployer that runs as a Swarm task (Dokploy-like)
/// or as a plain container (Coolify-like) is an app like any other: nobody's; what it deploys in its
/// folder is its; and a backup still dumps its database, which is never left to it.
#[test]
fn a_deployer_is_nobodys_and_its_database_is_dumped_whatever_it_is_called() {
    for layout in [DOKPLOY_LIKE, COOLIFY_LIKE] {
        let Layout { tool, dir, .. } = layout;
        let server = open(&build(layout, true), &format!("deployers-dump-{tool}"), &[dir, "/opt/services"]);
        let items = items(&server);
        let deployers = cestmoi::deployers::Deployers::of(&items);
        assert_eq!(deployers.tools.iter().map(|t| t.name.as_str()).collect::<Vec<_>>(), [tool]);
        let name = |c: &Value| c["Name"].as_str().unwrap_or_default().trim_start_matches('/').to_string();
        let by: Vec<(String, Option<String>)> = items
            .iter()
            .filter(|c| c["Name"].is_string())
            .map(|c| (name(c), deployers.by(c).map(|b| b.name().to_string())))
            .collect();
        for (container, by) in &by {
            let expected = if container.starts_with("shop-x1")
                || (layout.swarm && (container.starts_with("blog-x1") || container.contains("-postgres")))
            {
                Some(tool.to_string())
            } else {
                None
            };
            assert_eq!(by, &expected, "{container}");
        }
        audited(&server);
        let out = moi(&server, &["backup", "--dry-run"]);
        let dumped = out.split("paths:").next().unwrap();
        assert!(dumped.contains(&format!("  {tool}-postgres ")), "{out}");
        assert!(dumped.contains(&format!("user {tool}")), "{out}");
    }
}

/// moi 0.9.14, B1: the working directory of a Compose project a deployer deploys, the folder of a
/// Swarm service it deploys, and the logs folder of any app are written again by themselves: left out
/// of the backup as fungible, never a gap, never in the snapshot's copy of /etc; the deployer's own
/// folder and its data stay in the backup. A Dokploy-like and a Coolify-like layout alike.
#[test]
fn what_a_deployer_writes_again_and_every_apps_logs_are_fungible_and_its_own_folder_is_not() {
    for layout in [DOKPLOY_LIKE, COOLIFY_LIKE] {
        let Layout { tool, dir, project, .. } = layout;
        let server = open(&build(layout, true), &format!("deployers-remade-{tool}"), &[dir, "/opt/services"]);
        let remade = cestmoi::deployers::remade(server.host.as_ref(), &items(&server));
        let paths: Vec<&str> = remade.iter().map(|(p, _)| p.as_str()).collect();
        let mut expected = vec![format!("{dir}/logs"), project.to_string(), "/opt/services/notes/logs".to_string()];
        if layout.swarm {
            expected.push(format!("{dir}/applications/blog-x1"));
        }
        expected.sort();
        assert_eq!(paths, expected, "{remade:#?}");
        let why = |path: &str| remade.iter().find(|(p, _)| p == path).unwrap().1.clone();
        let who = format!("the container {tool} (it mounts /var/run/docker.sock and {dir})");
        assert_eq!(
            why(project),
            format!(
                "the working directory of the Compose project shop-x1, which {who} deploys and writes again on a redeploy"
            )
        );
        if layout.swarm {
            assert_eq!(
                why(&format!("{dir}/applications/blog-x1")),
                format!(
                    "the working directory of the Swarm service blog-x1, which {tool} deploys and writes again on a redeploy"
                )
            );
        }
        assert_eq!(why(&format!("{dir}/logs")), format!("logs of {tool}: written again as it runs"));
        assert_eq!(why("/opt/services/notes/logs"), "logs of notes: written again as it runs");

        // the backup: fungible, left out with the reason; the deployer's own folder and data are in it
        let (config, audit) = audited(&server);
        let state = StateDir::new("/var/lib/moi");
        let identity = Identity::compute(&config, &View::new(server.host.as_ref(), &state));
        for path in &expected {
            assert!(identity.fungible_root(&format!("{path}/x")).is_some(), "{path}: {:?}", identity.fungible());
        }
        for own in [format!("{dir}/traefik/traefik.yml"), "/opt/services/notes/data/notes.json".to_string()] {
            assert!(identity.fungible_root(&own).is_none(), "{own}");
        }
        let out = moi(&server, &["backup", "--dry-run"]);
        let left_out = out.split("left out:").nth(1).unwrap();
        assert!(left_out.contains(&format!("{project} ")), "{out}");
        assert!(left_out.contains("/opt/services/notes/logs"), "{out}");
        let kept = out.split("left out:").next().unwrap();
        assert!(kept.contains(&format!("  {dir} ")), "{out}");
        assert!(!kept.contains(project), "{out}");
        // never a gap of the audit
        let report = audit.markdown(1);
        for path in &expected {
            let gaps: Vec<&str> = report.lines().filter(|l| l.contains(path.as_str()) && l.contains('✗')).collect();
            assert!(gaps.is_empty(), "{path}: {gaps:?}");
        }
        assert!(
            report.contains(&format!("- fungible `{project}`: the working directory of the Compose project shop-x1")),
            "{report}"
        );
        // nor in the snapshot's copy of /etc (a Compose project's own file is kept by the snapshot of
        // Docker, as for every project)
        if dir.starts_with("/etc/") {
            let files = state.state().join("snapshot/files");
            assert!(server.host.exists(&files.join(&dir[1..]).join("traefik/traefik.yml")));
            for path in [format!("{dir}/logs"), format!("{dir}/applications")] {
                assert!(!server.host.exists(&files.join(&path[1..])), "{path}");
            }
        }
    }
}

/// The deployer of `layout` as the fake engine inspects it now.
fn deployer(server: &Server, layout: Layout) -> Value {
    let name = if layout.swarm { format!("{}.1.aaa", layout.tool) } else { layout.tool.to_string() };
    Docker::new(server.host.clone()).container(&name).unwrap()
}

/// A boot of the server: its id, how long it has been up, and when the deployer started in it.
fn boot(server: &Server, layout: Layout, id: &str, up: u64, started: &str) {
    let write = |path: &str, text: &str| {
        server.host.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        server.host.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    };
    write("/proc/sys/kernel/random/boot_id", &format!("{id}\n"));
    write("/proc/uptime", &format!("{up}.00 1.00\n"));
    let mut c = deployer(server, layout);
    c["State"]["StartedAt"] = json!(started);
    let name = c["Name"].as_str().unwrap().trim_start_matches('/').to_string();
    server.fixture.set_docker(&format!("/containers/{}/json", c["Id"].as_str().unwrap()), &c.to_string());
    server.fixture.set_docker(&format!("/containers/{name}/json"), &c.to_string());
}

/// What the daemon does after a boot: note what the containers that started wrote in /etc.
fn record(server: &Server) {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    let db = state.open_db(server.host.as_ref()).unwrap();
    cestmoi::remade::record(server.host.as_ref(), &Docker::new(server.host.clone()).containers_inspect().unwrap(), &db);
}

fn known(server: &Server) -> Vec<(String, String)> {
    let db = StateDir::new("/var/lib/moi").open_db(server.host.as_ref()).unwrap();
    cestmoi::remade::known(&db).into_iter().collect()
}

/// moi 0.9.14, B2 (in place of the list of files Dokploy writes again): a file in /etc below a folder a
/// container mounts, changed within ten minutes of that container's start, after two boots, is
/// "written again when <container> starts": named by the audit, not a gap. After one boot it is still
/// reported as usual, and a file changed long after the start is never noted. A deployer in the Swarm
/// (noted by its service's name) and one that is a plain container alike.
#[test]
fn a_file_written_again_when_its_container_starts_after_two_boots_is_named_and_not_a_gap() {
    for layout in [DOKPLOY_LIKE, Layout { tool: "shipyard", dir: "/etc/shipyard", ..COOLIFY_LIKE }] {
        let Layout { tool, dir, .. } = layout;
        let test = format!("deployers-started-{tool}");
        let monitoring = format!("{dir}/monitoring/monitoring.json");
        let late = format!("{dir}/settings.json");
        let mut b = build(layout, true);
        b.file(&monitoring, "{}\n").changed(&monitoring, "2026-02-19T12:03:00Z");
        b.file(&late, "{}\n").changed(&late, "2026-02-19T14:00:00Z");
        // nothing restores the deployer's folder: its files are the audit's to judge
        let server = open(&b, &test, &["/opt/services"]);
        let gap = |report: &str, path: &str| report.contains("custom file(s) in /etc") && report.contains(path);
        let named = format!(
            "written again when {tool} starts (seen after 2 boots or more), so a restore needs none of it: `{monitoring}`"
        );
        // the first boot: noted, still reported as usual
        boot(&server, layout, "11111111-2222-3333-4444-555555555555", 864_000, STARTED);
        record(&server);
        assert_eq!(known(&server), []);
        let report = audited(&server).1.markdown(1);
        assert!(gap(&report, &monitoring) && !report.contains("written again when"), "{report}");
        // the second boot, a day later: up for an hour, the deployer started a minute after, and the
        // file written again two minutes later
        server.fixture.advance(Duration::from_secs(86_400));
        boot(&server, layout, "66666666-7777-8888-9999-000000000000", 3600, "2026-03-02T11:01:00Z");
        server.host.write(Path::new(&monitoring), b"{\"again\": true}\n", 0o644).unwrap();
        let at = SystemTime::UNIX_EPOCH + Duration::from_secs(1_772_449_380); // 2026-03-02T11:03:00Z
        std::fs::File::options()
            .write(true)
            .open(common::scratch_path(&test).join(&monitoring[1..]))
            .unwrap()
            .set_modified(at)
            .unwrap();
        record(&server);
        assert_eq!(known(&server), [(monitoring.clone(), tool.to_string())]);
        let report = audited(&server).1.markdown(1);
        assert!(report.contains(&named), "{report}");
        // the file changed long after its container started is still a gap
        assert!(gap(&report, &late), "{report}");
        let custom = report.split("```").nth(1).unwrap_or_default();
        assert!(!custom.contains(&monitoring), "{report}");
    }
}

/// moi 0.9.14, B4: an image built on this server for a Swarm service names the deployer that deploys
/// it, found by the rule (a Dokploy-like and another), and with no deployer in the Swarm says it cannot
/// be pulled again. The Swarm's review line says what a rebuild of a deployer's services needs.
#[test]
fn an_image_built_here_names_the_deployer_found_or_says_it_cannot_be_pulled_again() {
    for (layout, socket) in [(DOKPLOY_LIKE, true), (SHIPYARD, true), (DOKPLOY_LIKE, false)] {
        let tool = layout.tool;
        let server = open(&build(layout, socket), &format!("deployers-images-{tool}-{socket}"), &["/opt/services"]);
        let (_, audit) = audited(&server);
        let report = audit.markdown(1);
        let image = if socket {
            format!(
                "image **blog-x1:latest** has no registry digest: built on this server for its swarm service; deploy it again from the container {tool}, which deployed it and builds it again on a redeploy"
            )
        } else {
            "image **blog-x1:latest** has no registry digest: built on this server for its swarm service, so it cannot be pulled again — keep its build context captured or push it to a registry".to_string()
        };
        assert!(report.contains(&image), "{report}");
        let swarm = "3 swarm services: a rebuild needs their definitions back before they can be redeployed";
        let line = report.lines().find(|l| l.contains(swarm)).unwrap_or_else(|| panic!("{report}"));
        if socket {
            assert!(
                line.ends_with(&format!(
                    "{swarm} (for those {tool} deploys: {tool} itself and its data, its databases dumped)"
                )),
                "{line}"
            );
        } else {
            assert!(line.ends_with(swarm), "{line}");
        }
        // the audit says nothing of a tool by its name but what it found
        assert!(!report.to_lowercase().contains("dokploy") || tool == "dokploy", "{report}");
    }
}
