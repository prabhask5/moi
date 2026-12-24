//! Fixture servers made from a description: a Debian machine with its package records, the files a
//! test names, and a Docker engine that holds the containers, networks, images, services and volumes
//! the test lists (tests/fixtures/README.md § Servers made by a test).
#![allow(dead_code, clippy::unwrap_used, clippy::expect_used)]

use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::path::Path;
use std::sync::Arc;

use cestmoi::host::{FixtureHost, Host};
use serde_json::{Value, json};

/// A 64-digit id that is the same for the same name.
pub fn id(name: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    let mut out = String::new();
    for round in 0..4u8 {
        for byte in name.bytes().chain([round]) {
            hash ^= u64::from(byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let _ = write!(out, "{hash:016x}");
    }
    out
}

/// A container, as Docker describes it.
#[derive(Debug, Clone)]
pub struct Container(pub Value);

/// A running container of an image.
pub fn container(name: &str, image: &str) -> Container {
    Container(json!({
        "Id": id(name),
        "Name": format!("/{name}"),
        "Image": format!("sha256:{}", id(image)),
        "Args": [],
        "Config": { "Image": image, "Env": [], "Labels": {}, "ExposedPorts": {}, "Cmd": [], "Entrypoint": [] },
        "State": { "Running": true, "Restarting": false, "Status": "running", "FinishedAt": "0001-01-01T00:00:00Z" },
        "HostConfig": { "NetworkMode": "bridge", "PortBindings": {}, "RestartPolicy": { "Name": "unless-stopped" } },
        "NetworkSettings": { "Networks": {}, "Ports": {} },
        "Mounts": [],
    }))
}

impl Container {
    pub fn name(&self) -> String {
        self.0["Name"].as_str().unwrap().trim_start_matches('/').to_string()
    }

    /// On this network (the first one named is its network mode).
    pub fn on(mut self, network: &str) -> Self {
        let n = self.0["NetworkSettings"]["Networks"].as_object().map_or(0, serde_json::Map::len);
        if n == 0 {
            self.0["HostConfig"]["NetworkMode"] = json!(network);
        }
        self.0["NetworkSettings"]["Networks"][network] =
            json!({ "NetworkID": id(network), "IPAddress": format!("172.20.{}.{}", id(network).len() % 200, n + 2) });
        self
    }

    /// A TCP port its image exposes.
    pub fn exposes(mut self, port: u16) -> Self {
        self.0["Config"]["ExposedPorts"][format!("{port}/tcp")] = json!({});
        self
    }

    /// … and publishes on the machine.
    pub fn publishes(mut self, port: u16) -> Self {
        self = self.exposes(port);
        self.0["HostConfig"]["PortBindings"][format!("{port}/tcp")] =
            json!([{ "HostIp": "", "HostPort": port.to_string() }]);
        self.0["NetworkSettings"]["Ports"][format!("{port}/tcp")] =
            json!([{ "HostIp": "0.0.0.0", "HostPort": port.to_string() }]);
        self
    }

    /// … and publishes on one address of the machine only, at a port of the machine's that may differ.
    pub fn publishes_on(mut self, address: &str, at: u16, port: u16) -> Self {
        self = self.exposes(port);
        let bound = json!([{ "HostIp": address, "HostPort": at.to_string() }]);
        self.0["HostConfig"]["PortBindings"][format!("{port}/tcp")] = bound.clone();
        self.0["NetworkSettings"]["Ports"][format!("{port}/tcp")] = bound;
        self
    }

    pub fn label(mut self, key: &str, value: &str) -> Self {
        self.0["Config"]["Labels"][key] = json!(value);
        self
    }

    /// A service of a compose project in `/opt/<project>`.
    pub fn compose(self, project: &str, service: &str) -> Self {
        self.label("com.docker.compose.project", project)
            .label("com.docker.compose.service", service)
            .label("com.docker.compose.project.working_dir", &format!("/opt/{project}"))
            .label("com.docker.compose.project.config_files", &format!("/opt/{project}/compose.yaml"))
    }

    /// A task of a swarm service.
    pub fn task_of(self, service: &str) -> Self {
        let task = id(&format!("{}-task", self.name()));
        self.label("com.docker.swarm.service.name", service).label("com.docker.swarm.task.id", &task)
    }

    pub fn stopped(mut self, finished: &str) -> Self {
        self.0["State"] =
            json!({ "Running": false, "Restarting": false, "Status": "exited", "ExitCode": 0, "FinishedAt": finished });
        self
    }

    pub fn env(mut self, line: &str) -> Self {
        self.0["Config"]["Env"].as_array_mut().unwrap().push(json!(line));
        self
    }

    pub fn volume(mut self, name: &str, at: &str) -> Self {
        self.0["Mounts"].as_array_mut().unwrap().push(json!({
            "Type": "volume", "Name": name, "Source": format!("/var/lib/docker/volumes/{name}/_data"), "Destination": at,
        }));
        self
    }

    pub fn bind(mut self, source: &str, at: &str) -> Self {
        self.0["Mounts"].as_array_mut().unwrap().push(json!({ "Type": "bind", "Source": source, "Destination": at }));
        self
    }
}

/// A network. `driver`: `bridge` or `overlay`.
pub fn network(name: &str, driver: &str) -> Value {
    json!({
        "Name": name, "Id": id(name), "Driver": driver,
        "Scope": if driver == "overlay" { "swarm" } else { "local" },
        "Internal": false, "Ingress": false, "Labels": {},
    })
}

/// An image with its tags; `pulled` says whether a registry has it.
pub fn image(tags: &[&str], megabytes: u64, pulled: bool) -> Value {
    let first = tags.first().copied().unwrap_or("untagged");
    let digest: Vec<String> = if pulled {
        tags.iter().map(|t| format!("{}@sha256:{}", t.split(':').next().unwrap(), id(t))).collect()
    } else {
        Vec::new()
    };
    json!({
        "Id": format!("sha256:{}", id(first)), "RepoTags": tags, "RepoDigests": digest,
        "Size": megabytes << 20, "SharedSize": 0, "Created": 1_750_000_000, "Containers": 0, "Labels": {},
    })
}

/// A swarm service with its image and how many replicas it is to have.
pub fn service(name: &str, image: &str, replicas: u64) -> Value {
    json!({
        "ID": id(name),
        "Spec": {
            "Name": name, "Labels": {},
            "Mode": { "Replicated": { "Replicas": replicas } },
            "TaskTemplate": { "ContainerSpec": { "Image": image, "Mounts": [] }, "Networks": [] },
        },
    })
}

pub fn volume(name: &str) -> Value {
    json!({ "Name": name, "Driver": "local", "Labels": {}, "CreatedAt": "2026-01-10T08:00:00Z", "Mountpoint": format!("/var/lib/docker/volumes/{name}/_data") })
}

/// The server being described.
#[derive(Debug, Default, Clone)]
pub struct Build {
    files: Vec<(String, String, u32)>,
    dirs: Vec<String>,
    /// Package → the paths it owns.
    packages: BTreeMap<String, Vec<String>>,
    mtimes: Vec<(String, String)>,
    pub containers: Vec<Container>,
    pub networks: Vec<Value>,
    pub images: Vec<Value>,
    pub services: Vec<Value>,
    pub volumes: Vec<Value>,
    /// (megabytes, in use)
    cache: Vec<(u64, bool)>,
    volume_sizes: BTreeMap<String, u64>,
    unwritable: Vec<String>,
    /// What a command prints: the line (`prefix...` for every command that starts like it) and its output.
    commands: Vec<(String, String)>,
    docker: bool,
    /// Gigabytes free on the one disk, where a test says so.
    free: Option<u64>,
}

/// A fixture server and its host.
pub struct Server {
    pub fixture: Arc<FixtureHost>,
    pub host: Arc<dyn Host>,
}

impl Build {
    /// A Debian 13 server with systemd and cron, and nothing of anybody's on it.
    pub fn debian() -> Self {
        let mut build = Self::default();
        build.files.push((
            "/etc/os-release".into(),
            "PRETTY_NAME=\"Debian GNU/Linux 13 (trixie)\"\nNAME=\"Debian GNU/Linux\"\nVERSION_ID=\"13\"\nVERSION_CODENAME=trixie\nID=debian\n".into(),
            0o644,
        ));
        build.files.push((
            "/etc/passwd".into(),
            "root:x:0:0:root:/root:/bin/bash\nada:x:1000:1000::/home/ada:/bin/bash\n".into(),
            0o644,
        ));
        build.files.push(("/etc/group".into(), "root:x:0:\nada:x:1000:\n".into(), 0o644));
        build.files.push(("/proc/uptime".into(), "864000.00 3400000.00\n".into(), 0o444));
        build.owned(
            "cron",
            "/etc/crontab",
            "SHELL=/bin/sh\n17 *\t* * *\troot\tcd / && run-parts --report /etc/cron.hourly\n",
        );
        build.owned("logrotate", "/etc/cron.daily/logrotate", "#!/bin/sh\n/usr/sbin/logrotate /etc/logrotate.conf\n");
        build.owned("systemd", "/etc/systemd/journald.conf", "[Journal]\n#SystemMaxUse=\n");
        build.dir("/etc/systemd/system");
        build
    }

    pub fn file(&mut self, path: &str, text: &str) -> &mut Self {
        self.files.push((path.to_string(), text.to_string(), 0o644));
        self
    }

    /// A file that can be run.
    pub fn script(&mut self, path: &str, text: &str) -> &mut Self {
        self.files.push((path.to_string(), text.to_string(), 0o755));
        self
    }

    /// A file a package owns.
    pub fn owned(&mut self, package: &str, path: &str, text: &str) -> &mut Self {
        self.files.push((path.to_string(), text.to_string(), 0o644));
        self.packages.entry(package.to_string()).or_default().push(path.to_string());
        self
    }

    /// A file of this many bytes.
    pub fn bytes(&mut self, path: &str, size: usize) -> &mut Self {
        self.files.push((path.to_string(), "x".repeat(size), 0o644));
        self
    }

    /// The one disk has this many gigabytes free (without it, a fixture says nothing about its disk).
    pub fn free(&mut self, gigabytes: u64) -> &mut Self {
        self.free = Some(gigabytes);
        self
    }

    pub fn dir(&mut self, path: &str) -> &mut Self {
        self.dirs.push(path.to_string());
        self
    }

    /// When a file was last changed (RFC 3339); every other file is 30 days older than the clock.
    pub fn changed(&mut self, path: &str, at: &str) -> &mut Self {
        self.mtimes.push((path.to_string(), at.to_string()));
        self
    }

    /// What a command prints (`prefix...` answers every command that starts like it).
    pub fn command(&mut self, line: &str, stdout: &str) -> &mut Self {
        self.commands.push((line.to_string(), stdout.to_string()));
        self
    }

    /// Nothing can be written below this path.
    pub fn unwritable(&mut self, path: &str) -> &mut Self {
        self.unwritable.push(path.to_string());
        self
    }

    pub fn container(&mut self, container: Container) -> &mut Self {
        self.docker = true;
        self.containers.push(container);
        self
    }

    pub fn network(&mut self, network: Value) -> &mut Self {
        self.docker = true;
        self.networks.push(network);
        self
    }

    pub fn image(&mut self, image: Value) -> &mut Self {
        self.docker = true;
        self.images.push(image);
        self
    }

    pub fn service(&mut self, service: Value) -> &mut Self {
        self.docker = true;
        self.services.push(service);
        self
    }

    pub fn volume(&mut self, volume: Value, megabytes: u64) -> &mut Self {
        self.docker = true;
        self.volume_sizes.insert(volume["Name"].as_str().unwrap().to_string(), megabytes << 20);
        self.volumes.push(volume);
        self
    }

    pub fn build_cache(&mut self, megabytes: u64, in_use: bool) -> &mut Self {
        self.docker = true;
        self.cache.push((megabytes, in_use));
        self
    }

    /// The server, with somewhere to write. `test` names its scratch directories.
    pub fn open(&self, test: &str) -> Server {
        let case = super::scratch(&format!("{test}-case"));
        let root = case.join("root");
        let mut modes = String::new();
        let put = |path: &str, text: &str| {
            let real = root.join(path.trim_start_matches('/'));
            std::fs::create_dir_all(real.parent().unwrap()).unwrap();
            std::fs::write(real, text).unwrap();
        };
        for (path, text, mode) in &self.files {
            put(path, text);
            if *mode != 0o644 {
                let _ = writeln!(modes, "{mode:04o} 0 0 {path}");
            }
        }
        for dir in &self.dirs {
            std::fs::create_dir_all(root.join(dir.trim_start_matches('/'))).unwrap();
        }
        // what dpkg knows: every package installed, with the files it owns
        let mut status = String::new();
        for (package, paths) in &self.packages {
            let _ = writeln!(
                status,
                "Package: {package}\nStatus: install ok installed\nArchitecture: amd64\nVersion: 1.0-1\n"
            );
            put(&format!("/var/lib/dpkg/info/{package}.list"), &format!("{}\n", paths.join("\n")));
        }
        put("/var/lib/dpkg/status", &status);
        std::fs::write(case.join("modes"), modes).unwrap();
        let mtimes: String = self.mtimes.iter().map(|(path, at)| format!("{at} {path}\n")).collect();
        std::fs::write(case.join("mtimes"), mtimes).unwrap();
        std::fs::write(case.join("unwritable"), self.unwritable.iter().map(|p| format!("{p}\n")).collect::<String>())
            .unwrap();
        // moi was never set up here: a test writes the configuration it wants
        std::fs::write(case.join("absent"), "/etc/moi\n").unwrap();
        if let Some(gigabytes) = self.free {
            let blocks = gigabytes * 262_144;
            std::fs::write(case.join("statvfs"), format!("/ {} {blocks} {blocks} 1000000 900000\n", blocks * 2))
                .unwrap();
        }
        std::fs::write(case.join("clock"), "2026-03-01T12:00:00Z\n").unwrap();
        if self.docker {
            std::fs::create_dir_all(case.join("docker")).unwrap();
            std::fs::write(case.join("docker/version.json"), "{\"Version\":\"28.0.0\",\"ApiVersion\":\"1.48\"}")
                .unwrap();
        }
        let fixture = Arc::new(
            FixtureHost::open(&super::fixture_dir("minimal"))
                .unwrap()
                .with_case(&case)
                .unwrap()
                .with_overlay(&super::scratch(test))
                .unwrap(),
        );
        if self.docker {
            self.engine(&fixture);
        }
        let server = Server { host: fixture.clone(), fixture };
        server.host.create_dir_all(Path::new("/usr/local/bin"), 0o755).unwrap();
        server.host.write(Path::new("/usr/local/bin/moi"), b"#!moi\n", 0o755).unwrap();
        for (line, stdout) in &self.commands {
            server.fixture.add_command(line, 0, stdout);
        }
        for line in ["daemon-reload", "enable --now moi.service", "disable --now moi.service"] {
            server.fixture.add_command(&format!("systemctl {line}"), 0, "");
        }
        server
    }

    /// Tell the fake engine what it holds.
    pub fn engine(&self, fixture: &FixtureHost) {
        let summaries: Vec<Value> = self
            .containers
            .iter()
            .map(|c| {
                json!({
                    "Id": c.0["Id"], "Names": [c.0["Name"]], "Image": c.0["Config"]["Image"],
                    "State": c.0["State"]["Status"], "Labels": c.0["Config"]["Labels"],
                })
            })
            .collect();
        // the fake engine drops the query: the one list holds every container, with its state
        fixture.set_docker("/containers/json", &json!(summaries).to_string());
        for c in &self.containers {
            let id = c.0["Id"].as_str().unwrap();
            fixture.set_docker(&format!("/containers/{id}/json"), &c.0.to_string());
            fixture.set_docker(&format!("/containers/{}/json", c.name()), &c.0.to_string());
        }
        let mut networks = vec![network("bridge", "bridge"), network("host", "host"), network("none", "null")];
        networks.extend(self.networks.iter().cloned());
        for network in &networks {
            fixture.set_docker(&format!("/networks/{}", network["Id"].as_str().unwrap()), &network.to_string());
        }
        fixture.set_docker("/networks", &json!(networks).to_string());
        fixture.set_docker("/images/json", &json!(self.images).to_string());
        for image in &self.images {
            let id = image["Id"].as_str().unwrap();
            fixture.set_docker(&format!("/images/{id}/json"), &image.to_string());
            fixture.set_docker(&format!("/images/{}/json", id.replace(':', "%3A")), &image.to_string());
        }
        fixture.set_docker("/services", &json!(self.services).to_string());
        fixture.set_docker("/volumes", &json!({ "Volumes": self.volumes }).to_string());
        let df = json!({
            "Images": self.images,
            "Containers": self.containers.iter().map(|c| json!({ "Id": c.0["Id"], "SizeRw": 4 << 20 })).collect::<Vec<_>>(),
            "Volumes": self.volumes.iter().map(|v| {
                let name = v["Name"].as_str().unwrap();
                json!({ "Name": name, "UsageData": { "Size": self.volume_sizes.get(name).copied().unwrap_or(0) } })
            }).collect::<Vec<_>>(),
            "BuildCache": self.cache.iter().map(|(mb, in_use)| json!({ "Size": mb << 20, "InUse": in_use })).collect::<Vec<_>>(),
        });
        fixture.set_docker("/system/df", &df.to_string());
    }
}

/// A unit file.
pub fn unit(description: &str, kind: &str, exec: &str) -> String {
    format!(
        "[Unit]\nDescription={description}\n\n[Service]\nType={kind}\nExecStart={exec}\n\n[Install]\nWantedBy=multi-user.target\n"
    )
}

/// The names of the servers [`named`] makes: one for each shape the network and the cleanup must get right.
pub const NAMED: [&str; 11] =
    ["shared", "two", "none", "overlay", "recreated", "zero", "rollback", "cron", "service", "stopped", "jobs"];

fn traefik() -> Container {
    container("traefik", "traefik:v3.3").publishes(80).publishes(443)
}

/// One of the servers of [`NAMED`].
pub fn named(name: &str) -> Build {
    let mut b = Build::debian();
    if !["none", "cron", "service", "jobs"].contains(&name) {
        b.image(image(&["traefik:v3.3"], 180, true));
    }
    match name {
        // the proxy on a bridge that most apps share; one app on its own project's network
        "shared" => {
            b.network(network("web", "bridge")).network(network("wiki_default", "bridge"));
            b.container(traefik().on("web"));
            b.container(container("whoami", "traefik/whoami:v1.10").exposes(80).on("web"));
            b.container(container("gitea", "gitea/gitea:1.23").exposes(3000).compose("gitea", "server").on("web"));
            b.container(
                container("gitea-db", "postgres:17")
                    .exposes(5432)
                    .env("POSTGRES_PASSWORD=FAKE")
                    .compose("gitea", "db")
                    .on("web"),
            );
            b.container(
                container("wiki", "requarks/wiki:2").publishes(3000).compose("wiki", "wiki").on("wiki_default"),
            );
        }
        // the proxy on two bridges, each with apps
        "two" => {
            b.network(network("web", "bridge")).network(network("apps", "bridge"));
            b.container(traefik().on("web").on("apps"));
            b.container(container("whoami", "traefik/whoami:v1.10").exposes(80).on("web"));
            b.container(container("gitea", "gitea/gitea:1.23").exposes(3000).on("apps"));
            b.container(container("wiki", "requarks/wiki:2").exposes(3000).on("apps"));
        }
        // no proxy, and nothing shared: every app on Docker's own bridge
        "none" => {
            b.container(container("whoami", "traefik/whoami:v1.10").publishes(80).on("bridge"));
            b.container(container("wiki", "requarks/wiki:2").publishes(3000).on("bridge"));
        }
        // Dokploy: its proxy and its apps on an overlay
        "overlay" => {
            b.network(network("dokploy-network", "overlay"));
            b.container(
                container("dokploy-traefik", "traefik:v3.3").publishes(80).publishes(443).on("dokploy-network"),
            );
            b.service(service("shop-x1", "shop-x1:latest", 1));
            b.container(
                container("shop-x1.1.aaa", "shop-x1:latest").exposes(3000).task_of("shop-x1").on("dokploy-network"),
            );
            b.image(image(&["shop-x1:latest"], 300, false));
        }
        // `shared`, after gitea was recreated by its compose file and came back on its own network only
        "recreated" => {
            b.network(network("web", "bridge")).network(network("gitea_default", "bridge"));
            b.container(traefik().on("web"));
            b.container(container("whoami", "traefik/whoami:v1.10").exposes(80).on("web"));
            b.container(
                container("gitea", "gitea/gitea:1.23").publishes(3000).compose("gitea", "server").on("gitea_default"),
            );
        }
        // a swarm service scaled to zero: its image, its volume and its network are in use by nothing that runs
        "zero" => {
            b.network(network("web", "bridge")).network(network("batch-net", "overlay"));
            b.container(traefik().on("web"));
            let mut batch = service("batch", "registry.example/batch:7", 0);
            batch["Spec"]["TaskTemplate"]["ContainerSpec"]["Mounts"] =
                json!([{ "Type": "volume", "Source": "batch-data", "Target": "/data" }]);
            batch["Spec"]["TaskTemplate"]["Networks"] = json!([{ "Target": id("batch-net") }]);
            b.service(batch);
            b.image(image(&["registry.example/batch:7"], 420, true));
            b.volume(volume("batch-data"), 900);
            // … and what really is left over
            b.image(image(&["registry.example/old-tool:1"], 250, true));
            b.build_cache(1500, false);
        }
        // Dokploy keeps the images an app could be rolled back to
        "rollback" => {
            b.network(network("dokploy-network", "overlay"));
            b.container(
                container("dokploy-traefik", "traefik:v3.3").publishes(80).publishes(443).on("dokploy-network"),
            );
            b.service(service("shop-x1", "shop-x1:latest", 1));
            b.container(
                container("shop-x1.1.aaa", "shop-x1:latest").exposes(3000).task_of("shop-x1").on("dokploy-network"),
            );
            b.image(image(&["shop-x1:latest"], 300, false));
            b.image(image(&["shop-x1:v41"], 290, false));
            b.image(image(&["shop-x1:v40"], 290, false));
            // a finished task of the service, and an image no repository of an app holds
            b.container(
                container("shop-x1.1.old", "shop-x1:latest")
                    .task_of("shop-x1")
                    .on("dokploy-network")
                    .stopped("2026-02-20T03:00:00Z"),
            );
            b.image(image(&["<none>:<none>"], 120, false));
            b.build_cache(600, false);
        }
        // a nightly cron job with the script only it starts and two weekly ones that stopped running,
        // beside a job the system's package owns
        "cron" => {
            b.file(
                "/etc/cron.d/sync-photos",
                "# m h dom mon dow user command\n15 3 * * * root /usr/local/bin/sync-photos.sh >/dev/null 2>&1\n",
            );
            b.script("/usr/local/bin/sync-photos.sh", "#!/bin/sh\nrsync -a /srv/photos/ /mnt/usb/photos/\n");
            // a script two jobs start is not only the first one's
            b.file("/etc/cron.d/report", "0 6 * * 1 root /usr/local/bin/common.sh report\n");
            b.file("/etc/cron.d/rotate", "0 7 * * 1 root /usr/local/bin/common.sh rotate\n");
            b.script("/usr/local/bin/common.sh", "#!/bin/sh\necho \"$1\"\n");
            // cron ran the first one last night; the other two not once in the 25 days its lines go back
            b.command(
                "journalctl -t CRON...",
                "1770206400.000000 box CRON[801]: (root) CMD (command -v debian-sa1 > /dev/null && debian-sa1 1 1)\n1772334900.120000 box CRON[4121]: (root) CMD (/usr/local/bin/sync-photos.sh >/dev/null 2>&1)\n",
            );
            b.owned(
                "sysstat",
                "/etc/cron.d/sysstat",
                "5-55/10 * * * * root command -v debian-sa1 > /dev/null && debian-sa1 1 1\n",
            );
        }
        // a service somebody wrote and that runs all day, and a timer with its unit and script
        "service" => {
            b.file(
                "/etc/systemd/system/doorbell.service",
                &unit("Doorbell listener", "simple", "/opt/doorbell/listen"),
            );
            b.script("/opt/doorbell/listen", "#!/bin/sh\nexec nc -lk 9000\n");
            b.file(
                "/etc/systemd/system/prune-tmp.service",
                &unit("Prune old temp files", "oneshot", "/usr/local/sbin/prune-tmp"),
            );
            b.file("/etc/systemd/system/prune-tmp.timer", "[Unit]\nDescription=Prune old temp files\n\n[Timer]\nOnCalendar=daily\n\n[Install]\nWantedBy=timers.target\n");
            b.script("/usr/local/sbin/prune-tmp", "#!/bin/sh\nfind /tmp -mtime +7 -delete\n");
            // the listener has run since the machine started; the timer last fired this morning
            b.command(
                "systemctl show...",
                "Id=doorbell.service\nType=simple\nActiveState=active\nSubState=running\nUnitFileState=enabled\nMemoryCurrent=18874368\nCPUUsageNSec=4320000000000\nActiveEnterTimestampMonotonic=30000000\nExecMainStartTimestampMonotonic=30000000\n\nId=prune-tmp.timer\nActiveState=active\nSubState=waiting\nUnitFileState=enabled\nLastTriggerUSecMonotonic=820800000000\n\nId=prune-tmp.service\nType=oneshot\nActiveState=inactive\nSubState=dead\nUnitFileState=static\nExecMainStartTimestampMonotonic=820800000000\n",
            );
            b.owned(
                "openssh-server",
                "/usr/lib/systemd/system/ssh.service",
                &unit("OpenSSH", "notify", "/usr/sbin/sshd -D"),
            );
        }
        // jobs that are nobody's: one for each reason a job can no longer work, and ones that run fine
        "jobs" => {
            b.network(network("web", "bridge"));
            b.container(container("wiki", "requarks/wiki:2").on("web").exposes(3000));
            b.image(image(&["requarks/wiki:2"], 400, true));
            b.dir("/mnt");
            b.owned(
                "openssh-server",
                "/usr/lib/systemd/system/ssh.service",
                &unit("OpenSSH", "notify", "/usr/sbin/sshd -D"),
            );
            for script in ["nightly.sh", "mirror.sh", "pull.sh", "digest.sh", "old-report", "tidy-cache", "set-leds"] {
                b.script(&format!("/usr/local/bin/{script}"), "#!/bin/sh\ntrue\n");
            }
            // runs fine: cron ran it last night
            b.file("/etc/cron.d/nightly", "15 3 * * * root /usr/local/bin/nightly.sh\n");
            // its command is missing; its script is missing
            b.file("/etc/cron.d/export-db", "0 4 * * * root /usr/local/bin/export-db.sh\n");
            b.file("/etc/cron.d/weekly-report", "30 4 * * 1 root sh /usr/local/bin/weekly-report.sh\n");
            // cron still starts these four, and each names something that is gone: a path, a
            // container, a unit, a user
            b.file("/etc/cron.d/mirror", "0 5 * * * root /usr/local/bin/mirror.sh /mnt/old-disk/mirror\n");
            b.file("/etc/cron.d/nextcloud", "*/10 * * * * root docker exec -u www-data nextcloud php cron.php\n");
            b.file("/etc/cron.d/proxy", "0 2 * * * root systemctl restart tiny-proxy.service\n");
            b.file("/etc/cron.d/pull", "0 1 * * * deploy /usr/local/bin/pull.sh\n");
            // everything it names is there, and cron has not run it in the 25 days its lines go back
            b.file("/etc/cron.d/digest", "0 6 * * * root /usr/local/bin/digest.sh\n");
            let ran =
                |at: u64, user: &str, command: &str| format!("{at}.000000 box CRON[900]: ({user}) CMD ({command})\n");
            b.command(
                "journalctl -t CRON...",
                &[
                    ran(1_770_206_400, "root", "/usr/local/bin/nightly.sh"),
                    ran(1_772_326_800, "deploy", "/usr/local/bin/pull.sh"),
                    ran(1_772_330_400, "root", "systemctl restart tiny-proxy.service"),
                    ran(1_772_334_900, "root", "/usr/local/bin/nightly.sh"),
                    ran(1_772_341_200, "root", "/usr/local/bin/mirror.sh /mnt/old-disk/mirror"),
                    ran(1_772_366_000, "root", "docker exec -u www-data nextcloud php cron.php"),
                ]
                .concat(),
            );
            let timer = |what: &str, rest: &str| {
                format!("[Unit]\nDescription={what}\n\n[Timer]\n{rest}\n\n[Install]\nWantedBy=timers.target\n")
            };
            // runs fine: the timer fired this morning
            b.file("/etc/systemd/system/tidy-cache.timer", &timer("Tidy the cache", "OnCalendar=daily"));
            b.file(
                "/etc/systemd/system/tidy-cache.service",
                &unit("Tidy the cache", "oneshot", "/usr/local/bin/tidy-cache"),
            );
            // due every day, and not once since the machine started ten days ago
            b.file("/etc/systemd/system/old-report.timer", &timer("Old report", "OnCalendar=*-*-* 05:00:00"));
            b.file(
                "/etc/systemd/system/old-report.service",
                &unit("Old report", "oneshot", "/usr/local/bin/old-report"),
            );
            // the service it starts is gone
            b.file(
                "/etc/systemd/system/sweep-mail.timer",
                &timer("Sweep mail", "OnCalendar=weekly\nUnit=sweep.service"),
            );
            // a unit whose command is missing, and one the machine's start runs
            b.file(
                "/etc/systemd/system/warm-cache.service",
                &unit("Warm the cache", "oneshot", "/usr/local/bin/warm-cache --all"),
            );
            b.file(
                "/etc/systemd/system/set-leds.service",
                &unit("Set the LEDs", "oneshot", "/usr/local/bin/set-leds off"),
            );
            let state = |id: &str, enabled: &str, key: &str, micros: u64| {
                format!(
                    "Id={id}\nType=oneshot\nActiveState=inactive\nSubState=dead\nUnitFileState={enabled}\n{key}={micros}\n\n"
                )
            };
            b.command(
                "systemctl show...",
                &[
                    state("tidy-cache.timer", "enabled", "LastTriggerUSecMonotonic", 820_800_000_000),
                    state("tidy-cache.service", "static", "ExecMainStartTimestampMonotonic", 820_800_000_000),
                    state("old-report.timer", "disabled", "LastTriggerUSecMonotonic", 0),
                    state("old-report.service", "static", "ExecMainStartTimestampMonotonic", 0),
                    state("sweep-mail.timer", "enabled", "LastTriggerUSecMonotonic", 0),
                    state("warm-cache.service", "enabled", "ExecMainStartTimestampMonotonic", 0),
                    state("set-leds.service", "enabled", "ExecMainStartTimestampMonotonic", 30_000_000),
                ]
                .concat(),
            );
        }
        // a stopped container that holds a volume, and a volume nothing holds
        "stopped" => {
            b.network(network("web", "bridge"));
            b.container(traefik().on("web"));
            b.container(
                container("old-blog", "ghost:5")
                    .exposes(2368)
                    .volume("blog-content", "/var/lib/ghost/content")
                    .on("web")
                    .stopped("2025-11-02T10:00:00Z"),
            );
            b.image(image(&["ghost:5"], 550, true));
            b.volume(volume("blog-content"), 640);
            b.volume(volume("scratch-data"), 75);
        }
        other => panic!("no server named {other}"),
    }
    b
}
