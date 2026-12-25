//! An update on a real Docker engine and a real registry (`tests/it/services.sh`): the image is
//! pulled, Compose makes the service again with what lives in its network, a plain container keeps
//! its settings and its volumes, a bad image is put back with the data, and an undo is the way back.
//! What `tests/suite/updates.rs` plays, on the programs moi runs for it.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Arc;
use std::time::Duration;

use cestmoi::config::{self, Paths};
use cestmoi::docker::Docker;
use cestmoi::host::{Cmd, CmdOutput, FixtureHost, Host};
use cestmoi::routes::Cx;
use cestmoi::state::StateDir;
use cestmoi::updates::{self, Report};

fn var(name: &str) -> String {
    std::env::var(name).unwrap_or_else(|_| panic!("{name}: `eval \"$(tests/it/services.sh env)\"`"))
}

fn sh(program: &str, args: &[&str]) -> String {
    let out = Command::new(program).args(args).output().unwrap();
    assert!(out.status.success(), "{program} {args:?}: {}", String::from_utf8_lossy(&out.stderr));
    String::from_utf8(out.stdout).unwrap().trim().to_string()
}

fn docker(args: &[&str]) -> String {
    sh("docker", args)
}

/// Build a release of the test's app and push it; `bad` ends as soon as it starts.
fn publish(name: &str, version: &str, bad: bool) {
    let image = format!("{}/{name}:latest", var("MOI_IT_REGISTRY"));
    let file = format!(
        "FROM moi-it-app\nLABEL org.opencontainers.image.version={version}\nENV APP_VERSION={version} APP_BAD={}\n",
        u8::from(bad)
    );
    let mut build = Command::new("docker")
        .args(["build", "-q", "-t", &image, "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .spawn()
        .unwrap();
    build.stdin.take().unwrap().write_all(file.as_bytes()).unwrap();
    assert!(build.wait().unwrap().success());
    docker(&["push", "-q", &image]);
}

struct Home {
    dir: PathBuf,
    host: Arc<dyn Host>,
}

impl Home {
    /// A fixture host whose files are this machine's below `dir`, and whose Docker, registry and
    /// commands are the real ones.
    fn open(test: &str) -> Self {
        let dir = PathBuf::from(var("MOI_IT_UPDATES_DIR")).join(test);
        for name in ["state", "config", "guest"] {
            std::fs::create_dir_all(dir.join(name)).unwrap();
        }
        // every path of the test is absolute and below `dir`: the overlay is the machine's root
        let fixture =
            Arc::new(FixtureHost::open(&common::fixture_dir("minimal")).unwrap().with_overlay(Path::new("/")).unwrap());
        fixture.set_now(std::time::SystemTime::now());
        fixture.set_unix(
            Path::new(cestmoi::docker::DEFAULT_SOCKET),
            Arc::new(|| {
                // the fixture's clock does not wait, so each look at the engine does
                std::thread::sleep(Duration::from_millis(150));
                Ok(Box::new(UnixStream::connect(cestmoi::docker::DEFAULT_SOCKET)?))
            }),
        );
        fixture.set_http(Arc::new(|authority, raw| {
            let Ok(mut stream) = std::net::TcpStream::connect(authority) else {
                return b"HTTP/1.1 502 X\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
            };
            stream.write_all(raw).unwrap();
            let mut answer = Vec::new();
            stream.read_to_end(&mut answer).unwrap();
            answer
        }));
        fixture.set_programs(Arc::new(|cmd: &Cmd| {
            let line = cmd.line();
            let words: Vec<&str> = line.split(' ').collect();
            assert!(matches!(words[0], "docker" | "cp" | "mv" | "chown" | "chmod"), "{line}");
            let out = Command::new(words[0]).args(&words[1..]).output().unwrap();
            Some(CmdOutput {
                status: out.status.code().unwrap_or(-1),
                stdout: out.stdout,
                stderr: out.stderr,
                timed_out: false,
            })
        }));
        Self { dir, host: fixture }
    }

    fn path(&self, name: &str) -> String {
        self.dir.join(name).display().to_string()
    }

    /// A night, with `watch` on the list.
    fn night(&self, watch: &[&str]) -> Report {
        let file = self.dir.join("moi.toml");
        let list = watch.iter().map(|w| format!("\"{w}\"")).collect::<Vec<_>>().join(", ");
        let text = format!(
            "[server]\nname = \"it\"\n\n[state]\ndir = \"{}\"\n\n[updates]\nwatch = [{list}]\n",
            self.path("state")
        );
        std::fs::write(&file, text).unwrap();
        self.with(&file, |cx| updates::run(cx, &Docker::new(self.host.clone()), None).unwrap())
    }

    fn with<T>(&self, file: &Path, work: impl FnOnce(&Cx<'_>) -> T) -> T {
        let loaded = config::load(self.host.as_ref(), &Paths::new(file.into(), None)).unwrap();
        let state = StateDir::new(self.path("state"));
        let db = state.open_db(self.host.as_ref()).unwrap();
        work(&Cx { host: &self.host, loaded: &loaded, state: &state, db: &db })
    }
}

fn version(container: &str) -> String {
    docker(&["inspect", "-f", "{{range .Config.Env}}{{println .}}{{end}}", container])
        .lines()
        .find_map(|l| l.strip_prefix("APP_VERSION="))
        .unwrap()
        .to_string()
}

#[test]
#[ignore = "talks to the services of tests/it/services.sh"]
fn a_service_and_what_lives_in_its_network_are_made_again_and_a_bad_image_is_put_back() {
    let home = Home::open("compose");
    let registry = var("MOI_IT_REGISTRY");
    publish("moi-it-vpn", "1.0.0", false);
    publish("moi-it-guest", "1.0.0", false);
    let compose = format!(
        "name: moi-it-updates\nservices:\n  vpn:\n    image: {registry}/moi-it-vpn:latest\n    container_name: moi-it-vpn\n    volumes:\n      - ./config:/config\n  guest:\n    image: {registry}/moi-it-guest:latest\n    container_name: moi-it-guest\n    environment:\n      PORT: 8081\n    network_mode: service:vpn\n    volumes:\n      - ./guest:/config\n"
    );
    std::fs::write(home.dir.join("compose.yaml"), compose).unwrap();
    docker(&["compose", "--project-directory", &home.path(""), "up", "-d"]);
    let ran = || std::fs::read_to_string(home.dir.join("config/ran")).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!((ran().trim(), version("moi-it-vpn").as_str()), ("1.0.0", "1.0.0"));

    let watch = ["moi-it-updates/vpn"];
    let first = home.night(&watch);
    assert!(first.updated.is_empty() && first.failed.is_empty() && first.unknown.is_empty(), "{first:?}");

    // the tag moves on, here as well: what runs has no name of its own any more
    publish("moi-it-vpn", "1.1.0", false);
    let report = home.night(&watch);
    assert_eq!((report.updated.len(), report.failed.len()), (1, 0), "{report:?}");
    assert_eq!((version("moi-it-vpn").as_str(), ran().trim()), ("1.1.0", "1.1.0"));
    // the guest lives in the new container's network
    let id = docker(&["inspect", "-f", "{{.Id}}", "moi-it-vpn"]);
    assert_eq!(docker(&["inspect", "-f", "{{.HostConfig.NetworkMode}}", "moi-it-guest"]), format!("container:{id}"));
    assert_eq!(docker(&["inspect", "-f", "{{.State.Running}}", "moi-it-guest"]), "true");
    assert_eq!(version("moi-it-guest"), "1.0.0");

    // one that does not start: back, with what it kept before it
    publish("moi-it-vpn", "1.2.0", true);
    let report = home.night(&watch);
    assert_eq!((report.updated.len(), report.failed.len()), (0, 1), "{report:?}");
    assert!(report.failed[0].contains("is back on 1.1.0"), "{report:?}");
    assert_eq!((version("moi-it-vpn").as_str(), ran().trim()), ("1.1.0", "1.1.0"));
    assert_eq!(docker(&["inspect", "-f", "{{.State.Running}}", "moi-it-guest"]), "true");
    let id = docker(&["inspect", "-f", "{{.Id}}", "moi-it-vpn"]);
    assert_eq!(docker(&["inspect", "-f", "{{.HostConfig.NetworkMode}}", "moi-it-guest"]), format!("container:{id}"));

    // the image that was not well went again
    let images = || docker(&["images", "--no-trunc", "--format", "{{.Repository}} {{.ID}}"]);
    assert_eq!(images().lines().filter(|l| l.contains("moi-before-update/moi-it-vpn")).count(), 1, "{}", images());

    // the next one is taken, and its undo puts the image and the data back, but not the app's logs,
    // which no copy holds
    let log = home.dir.join("config/logs/app.log");
    std::fs::create_dir_all(log.parent().unwrap()).unwrap();
    std::fs::write(&log, "a line").unwrap();
    publish("moi-it-vpn", "1.2.1", false);
    let report = home.night(&watch);
    assert_eq!(report.updated.len(), 1, "{report:?}");
    assert_eq!(ran().trim(), "1.2.1");
    std::fs::write(home.dir.join("config/ran"), "written since").unwrap();
    let kept = std::fs::read_dir(home.dir.join("state/archive/updates"))
        .unwrap()
        .map(|entry| entry.unwrap().path())
        .filter(|path| !path.display().to_string().ends_with("-since"))
        .max()
        .unwrap();
    let copied = kept.join("data").join(home.path("config").trim_start_matches('/'));
    assert!(copied.join("ran").is_file() && !copied.join("logs").exists(), "{copied:?}");
    std::fs::write(&log, "a line, and another").unwrap();
    let file = home.dir.join("moi.toml");
    let undone = home.with(&file, |cx| {
        let record = updates::Kept::load(cx.db);
        let last = record.apps["moi-it-updates/vpn"].last.clone().unwrap();
        assert_eq!(last.kept, kept.display().to_string());
        let back = updates::Back {
            key: "moi-it-updates/vpn".into(),
            app: "vpn".into(),
            container: "moi-it-vpn".into(),
            reference: format!("{registry}/moi-it-vpn:latest"),
            image: last.image,
            was: "1.1.0".into(),
            got: String::new(),
            file: None,
            kept: last.kept.clone(),
            data: vec![updates::Copied {
                path: home.path("config"),
                copy: format!("{}/data{}", last.kept, home.path("config")),
            }],
            logs: vec![home.path("config/logs")],
        };
        updates::put_back(cx, &Docker::new(home.host.clone()), &back)
    });
    undone.unwrap();
    assert_eq!((version("moi-it-vpn").as_str(), ran().trim()), ("1.1.0", "1.1.0"));
    assert_eq!(std::fs::read_to_string(&log).unwrap(), "a line, and another");
    docker(&["compose", "--project-directory", &home.path(""), "down"]);
}

#[test]
#[ignore = "talks to the services of tests/it/services.sh"]
fn a_plain_container_keeps_its_settings_its_name_and_its_volumes() {
    let home = Home::open("plain");
    let registry = var("MOI_IT_REGISTRY");
    publish("moi-it-plain", "1.0.0", false);
    let image = format!("{registry}/moi-it-plain:latest");
    docker(&["network", "create", "moi-it-updates-net"]);
    docker(&[
        "run",
        "-d",
        "--name",
        "moi-it-plain",
        "--network",
        "moi-it-updates-net",
        "--network-alias",
        "plain",
        "-e",
        "MINE=yes",
        "-l",
        "mine=yes",
        "-p",
        "127.0.0.1:18099:8080",
        "-v",
        "/config",
        "--restart",
        "unless-stopped",
        "--memory",
        "64m",
        &image,
    ]);
    let volume = || docker(&["inspect", "-f", "{{range .Mounts}}{{.Name}}{{end}}", "moi-it-plain"]);
    let before = volume();
    publish("moi-it-plain", "1.1.0", false);
    let report = home.night(&["moi-it-plain"]);
    assert_eq!((report.updated.len(), report.failed.len()), (1, 0), "{report:?}");
    assert_eq!((version("moi-it-plain"), volume()), ("1.1.0".to_string(), before.clone()));
    let is = |format: &str| docker(&["inspect", "-f", format, "moi-it-plain"]);
    assert_eq!(
        is("{{.HostConfig.Memory}} {{.HostConfig.RestartPolicy.Name}} {{.Config.Labels.mine}}"),
        "67108864 unless-stopped yes"
    );
    assert!(is("{{json .Config.Env}}").contains("MINE=yes"));
    assert!(is("{{json .NetworkSettings.Networks}}").contains("\"plain\""));
    assert_eq!(
        sh("curl", &["-fsS", "--retry", "5", "--retry-connrefused", "http://127.0.0.1:18099/healthz"]).trim(),
        "1.1.0"
    );
    // nothing of it is left aside
    assert_eq!(docker(&["ps", "-a", "--filter", "name=before-moi", "--format", "{{.Names}}"]), "");

    publish("moi-it-plain", "1.2.0", true);
    let report = home.night(&["moi-it-plain"]);
    assert_eq!(report.failed.len(), 1, "{report:?}");
    assert_eq!((version("moi-it-plain"), volume()), ("1.1.0".to_string(), before));
    docker(&["rm", "-fv", "moi-it-plain"]);
    docker(&["network", "rm", "moi-it-updates-net"]);
}
