//! The phases that bring the applications back: the Docker engine, the data from the backup, stacks
//! with their databases first, swarm services, Incus — and then moi itself, the firewall, the
//! monitors and the final verification.

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use flate2::read::GzDecoder;
use serde_json::{Value, json};

use super::Run;
use crate::backup::offsite::Restic;
use crate::docker::{Docker, ExecOptions};
use crate::host::Cmd;
use crate::state::StateDir;
use crate::system::names::Tool;
use crate::talk::Question;

fn text(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

fn parsed(run: &Run<'_>, file: &str) -> Vec<Value> {
    serde_json::from_str::<Value>(&run.snapshot_file(file)).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
}

pub(super) fn docker_engine(run: &mut Run<'_>) {
    let had_docker = !run.snapshot_file("docker/version").trim().is_empty();
    if !had_docker {
        run.info("the old server had no Docker");
    } else if crate::system::docker_is_podman(run.host.as_ref()) {
        run.warn(&format!("{}, then run `moi restore --from docker-engine` again", crate::system::PODMAN_DOCKER));
        return;
    } else if !run.have("docker") {
        // what the old server used: Docker's own packages (their repository came back in the packages
        // phase), the compose package it had, or what this system calls them
        let manager = run.system.family.map_or("", crate::system::Family::manager);
        let manual = run.snapshot_lines(&format!("packages/{manager}-manual.txt"));
        let had = |name: &str| manual.iter().any(|p| p == name);
        // on another system than the old server's its package names do not fit: this system's own
        let had = |name: &str| run.crossing.is_none() && had(name);
        if had("docker-ce") {
            run.install(&[
                "docker-ce",
                "docker-ce-cli",
                "containerd.io",
                "docker-buildx-plugin",
                "docker-compose-plugin",
            ]);
        } else if had("docker.io") {
            let compose = ["docker-compose-v2", "docker-compose"].into_iter().find(|name| had(name));
            run.install(&["docker.io", compose.unwrap_or("docker-compose-plugin")]);
        } else {
            run.install_tool(Tool::Docker, "docker-engine");
        }
    }
    run.restore_path("/etc/docker", false);
    run.restore_path("/etc/systemd/system/docker.service.d", false);
    // a data root on another disk must exist before the engine starts
    let daemon: Value = run
        .host
        .read(&run.files.join("etc/docker/daemon.json"))
        .ok()
        .and_then(|raw| serde_json::from_slice(&raw).ok())
        .unwrap_or(Value::Null);
    if let Some(root) = daemon["data-root"].as_str().filter(|r| !r.is_empty()) {
        run.act(&["mkdir", "-p", root]);
    }
    run.act(&["systemctl", "daemon-reload"]);
    run.act(&["systemctl", "enable", "docker"]);
    if !run.act(&["systemctl", "restart", "docker"]) {
        run.warn("Docker did not start: journalctl -u docker -b");
    }
}

pub(super) fn data(run: &mut Run<'_>) {
    let Some(old) = &run.old else {
        run.warn("the bundle holds no moi.toml, so moi does not know where the backup is: restore the data yourself, then go on with `moi restore --from config`");
        return;
    };
    let config = old.config.clone();
    if !config.backup.offsite.enabled {
        run.warn("the old server had no off-site backup configured: there is nothing to restore the data from. Copy it over yourself, then go on with `moi restore --from config`");
        return;
    }
    let bucket = config.backup.offsite.repository.as_ref().and_then(|r| crate::cloudflare::r2::bucket_of(r.expose()));
    match &bucket {
        Some(bucket) => {
            run.say(&format!("  The data comes back from the R2 bucket {bucket} (the bundle holds none of it):"))
        }
        None => run.say("  The data comes back from the backup repository (the bundle holds none of it):"),
    }
    for path in &config.backup.paths {
        run.info(path);
    }
    for path in &config.data.fungible {
        let why = config
            .data
            .fungible_reason
            .get(path)
            .cloned()
            .unwrap_or_else(|| "declared data that can be had again".to_string());
        run.info(&format!("not in the backup: {path} — {why}"));
    }
    let mut restic = match Restic::new(run.host, &config.backup.offsite) {
        Ok(restic) => restic,
        Err(e) => {
            run.warn(&format!("cannot reach the repository: {e}"));
            return;
        }
    };
    // the bucket's keys, when the bundle's secrets do not have them: asked for, never guessed
    let keys = ["AWS_ACCESS_KEY_ID", "AWS_SECRET_ACCESS_KEY"];
    let without = |name: &&str| config.backup.offsite.env.get(*name).is_none_or(|v| v.expose().is_empty());
    if let (Some(bucket), false, true) = (&bucket, run.options.dry_run, keys.iter().any(without)) {
        let mut env = Vec::new();
        for (n, name) in keys.into_iter().enumerate() {
            let question = if n == 0 {
                Question::text(
                    format!("The key to the bucket {bucket}: its Access Key ID"),
                    "Access Key ID:",
                    "no data comes back now: the backups cannot be read without the key.",
                )
                .now(format!("the old server's data is in the bucket {bucket}, and the copy of its settings has no key to it."))
                .yes("moi uses the key and its secret for this restore. Your recovery card has them; or make new ones as below.")
                .after_steps(crate::cloudflare::r2::keys(bucket))
            } else {
                Question::secret(
                    "The key's Secret Access Key",
                    "Secret Access Key:",
                    "no data comes back now: the backups cannot be read without it.",
                )
                .yes("moi uses it for this restore.")
            };
            match crate::talk::ask_line(run.host.as_ref(), &question).filter(|v| !v.is_empty()) {
                Some(value) => env.push((name.to_string(), value)),
                None => {
                    run.warn(&format!("no key to the bucket {bucket} was typed, so no data came back: `moi restore --from data` asks again"));
                    return;
                }
            }
        }
        restic = restic.with(env);
    }
    // a snapshot from before moi's own bucket is in the repository the backups went to then
    if let Some(id) = &run.options.snapshot
        && let Some(previous) = Restic::previous(run.host, &config.backup.offsite)
        && !run.options.dry_run
        && !restic.run(&["snapshots", id, "--json"], Some(Duration::from_secs(600))).is_ok_and(|out| out.status == 0)
        && previous.run(&["snapshots", id, "--json"], Some(Duration::from_secs(600))).is_ok_and(|out| out.status == 0)
    {
        run.info(&format!("snapshot {id} is in the repository this server backed up to before: it is read from there"));
        restic = previous;
    }
    // which snapshot: the one asked for, or the newest of the nightly ones
    let tag = config.backup.offsite.tag.clone();
    let snapshot = match &run.options.snapshot {
        Some(id) => id.clone(),
        None => {
            let listed = restic.run(&["snapshots", "--tag", &tag, "--json"], Some(Duration::from_secs(600)));
            let snapshots: Vec<Value> = listed
                .ok()
                .filter(|o| o.status == 0)
                .and_then(|o| serde_json::from_slice(&o.stdout).ok())
                .unwrap_or_default();
            // restic's times carry the offset of the machine that made them: compared as instants
            match snapshots.iter().max_by_key(|s| crate::host::parse_rfc3339(text(&s["time"]))) {
                Some(latest) => {
                    run.info(&format!(
                        "latest `{tag}` snapshot: {} from {}",
                        text(&latest["short_id"]),
                        // restic's time, as this server's clock reads it
                        crate::state::history::local(run.host.as_ref(), text(&latest["time"]))
                    ));
                    text(&latest["id"]).to_string()
                }
                None if run.dry() => {
                    run.info(&format!("the repository does not answer from here yet (restic comes with the preflight phase): the latest `{tag}` snapshot would be used"));
                    "latest".to_string()
                }
                None => {
                    run.warn(&format!("the repository cannot be read or holds no `{tag}` snapshot: check the repository URL, password and keys in the bundle's secrets.toml"));
                    return;
                }
            }
        }
    };
    let question = Question::yes_no(
        format!("The old server's data, from the backup {snapshot}"),
        "Put it back where it was?",
        "no data comes back now; `moi restore --only data` asks again.",
    )
    .now(format!("the backup holds the old server's data: {}.", config.backup.paths.join(", ")))
    .yes("moi downloads it and writes each file where it was on the old server; a file that is there already is overwritten by the backup's. Then the databases are loaded from their dumps.")
    .undo("none for overwritten files: say no if this machine already holds data you want to keep, and copy it away first");
    if !run.confirm(&question, true) {
        return;
    }
    if run.dry() {
        // what restic writes over, as this machine has it now
        let here: Vec<&str> =
            config.backup.paths.iter().filter(|p| run.host.exists(Path::new(p))).map(String::as_str).collect();
        let before = if here.is_empty() {
            format!("none of the {} paths the backup holds is on this machine", config.backup.paths.len())
        } else {
            format!(
                "of the {} paths the backup holds, on this machine and written over: {}",
                config.backup.paths.len(),
                here.join(", ")
            )
        };
        run.step(
            before,
            format!("restic restore {snapshot} --target /: every file the backup holds is written where it was, over the one that is here, and no .pre-moi copy of it is kept"),
            Some("none: restic writes over the files that are here and keeps no copy of them; what this machine holds under those paths is copied away before the phase, and a no to its question leaves it"),
        );
    } else {
        match restic.restore(&snapshot, "/", None) {
            Ok(out) if out.status == 0 => {
                run.ok("data restored");
                databases_back(run, &config.state.dir);
                relabel(run, &config.backup.paths);
            }
            Ok(out) => {
                let said = out.stderr_str();
                let first: Vec<&str> = said.lines().map(str::trim).filter(|line| !line.is_empty()).take(5).collect();
                run.warn(&format!(
                    "restic restore ended with status {}: {}\n  {}",
                    out.status,
                    said.lines().last().unwrap_or_default().trim(),
                    first.join("\n  ")
                ));
                // what did come back still needs its databases and the labels of this machine
                databases_back(run, &config.state.dir);
                relabel(run, &config.backup.paths);
            }
            Err(e) => run.warn(&format!("cannot run restic: {e}")),
        }
    }
    // what was never backed up gets its place back, empty
    for path in &config.data.fungible {
        if !run.host.exists(Path::new(path)) {
            run.act(&["mkdir", "-p", path]);
        }
    }
}

/// A live SQLite database is not uploaded as it lies but as its consistent copy, which the backup
/// stages under `<state>/staging/sqlite/<its path>` with the user and mode of the original
/// (`backup::archive`). The repository brings the copies back there; each goes to its own path, in
/// place of whatever lies there with its write-ahead files, before any application starts: the
/// apps' and moi's own `moi.db`, whose state directory the backup takes without its being among the
/// configured paths. A copy is only ever of a file the old server's backup took.
fn databases_back(run: &mut Run<'_>, state: &str) {
    let staged = Path::new(state).join("staging/sqlite");
    let mut found = Vec::new();
    collect_files(run.host.as_ref(), &staged, &mut found);
    let mut back = Vec::new();
    for copy in &found {
        let Ok(relative) = copy.strip_prefix(&staged) else { continue };
        let target = Path::new("/").join(relative);
        if target.starts_with(&staged) {
            continue;
        }
        // a daemon that runs already (`moi doctor --fix` starts one) would go on writing to the file
        // it has open over the old server's record; the moi phase starts it again
        if target == Path::new(state).join("moi.db")
            && run
                .host
                .run(
                    &Cmd::new("systemctl")
                        .args(["is-active", "--quiet", "moi.service"])
                        .timeout(Duration::from_secs(20)),
                )
                .is_ok_and(|out| out.status == 0)
        {
            run.act(&["systemctl", "stop", "moi.service"]);
        }
        match database_back(run.host.as_ref(), copy, &target) {
            Ok(()) => back.push(target.display().to_string()),
            Err(e) => run.warn(&format!(
                "{}: its consistent copy from the backup could not be put in place ({e}); it is still in {}",
                target.display(),
                copy.display()
            )),
        }
    }
    if !back.is_empty() {
        run.ok(&format!(
            "{} SQLite database{} put in place from the consistent copies the backup took",
            back.len(),
            if back.len() == 1 { "" } else { "s" }
        ));
        for path in &back {
            run.say(&format!("      {path}"));
        }
        let _ = crate::init::remove_tree(run.host.as_ref(), &staged);
    }
}

fn collect_files(host: &dyn crate::host::Host, dir: &Path, found: &mut Vec<PathBuf>) {
    for name in host.read_dir(dir).unwrap_or_default() {
        let path = dir.join(name);
        match host.symlink_metadata(&path).map(|m| m.kind) {
            Ok(crate::host::FileKind::Dir) => collect_files(host, &path, found),
            Ok(crate::host::FileKind::File) => found.push(path),
            _ => {}
        }
    }
}

fn database_back(host: &dyn crate::host::Host, copy: &Path, target: &Path) -> std::io::Result<()> {
    let meta = host.metadata(copy)?;
    if let Some(parent) = target.parent() {
        host.create_dir_all(parent, 0o755)?;
    }
    // what lies there now, with its write-ahead files, belongs to no backup
    for suffix in ["-wal", "-shm", "-journal"] {
        let _ = host.remove_file(Path::new(&format!("{}{suffix}", target.display())));
    }
    let mut from = host.open(copy)?;
    let mut to = host.create(target, meta.mode)?;
    std::io::copy(&mut from, &mut to)?;
    drop(to);
    host.set_mode(target, meta.mode)?;
    host.set_owner(target, meta.uid, meta.gid)?;
    host.remove_file(copy)
}

/// SELinux: restic puts a file's label back as the old server had it, which is right between two
/// machines with the same policy and nothing where the old server had no SELinux. What came back is
/// given the labels this machine's policy has for its paths; a label the policy calls customizable
/// (a container's volume) stays. Only what the backup brought back is touched.
fn relabel(run: &mut Run<'_>, paths: &[String]) {
    run.brought_back = paths.iter().map(PathBuf::from).collect();
    if crate::selinux::mode(run.host.as_ref()).is_none() {
        return;
    }
    let mut done = 0;
    for path in paths {
        if !run.host.exists(Path::new(path)) {
            continue;
        }
        match crate::selinux::relabel(run.host.as_ref(), Path::new(path)) {
            Ok(()) => done += 1,
            Err(why) => run.warn(&format!("SELinux labels of {path} were not put right: {why} (restorecon -R {path})")),
        }
    }
    run.ok(&format!("SELinux labels put right on {done} restored paths (restorecon; containers' own labels kept)"));
}

/// Where Docker confines containers with SELinux, a container reads a directory of the host only
/// when it is labelled for containers. The old server's compose files say so themselves (`:z`) when
/// it ran SELinux; coming from a system without it, they do not. The directories that the backup
/// brought back and that a container had mounted are labelled here: they are moi's to label, since
/// this rebuild made them. Nothing else is, and never a system directory, a home or a disk.
fn label_volumes(run: &mut Run<'_>, containers: &[Value]) {
    if run.dry() || crate::selinux::mode(run.host.as_ref()).is_none() {
        return;
    }
    let confined = run
        .look(&["docker", "info", "--format", "{{json .SecurityOptions}}"])
        .and_then(|out| serde_json::from_slice::<Vec<String>>(&out.stdout).ok())
        .is_some_and(|options| crate::selinux::docker_confines(&options));
    if !confined {
        return;
    }
    let mut made = run.brought_back.clone();
    made.extend(run.old.iter().flat_map(|old| old.config.backup.paths.iter().map(PathBuf::from)));
    let mut sources: Vec<String> = containers
        .iter()
        .flat_map(|c| c["mounts"].as_array().into_iter().flatten())
        .filter(|m| text(&m["type"]) == "bind")
        .map(|m| text(&m["source"]).to_string())
        .filter(|source| made.iter().any(|made| Path::new(source).starts_with(made)))
        .collect();
    sources.sort();
    sources.dedup();
    for source in sources {
        // data that was left out of the backup (a database's files: its dump comes back instead) is
        // a directory Docker would make when the container starts, with the label of its parent
        if !run.host.exists(Path::new(&source)) && run.host.create_dir_all(Path::new(&source), 0o755).is_err() {
            continue;
        }
        match crate::selinux::label_volume(run.host.as_ref(), Path::new(&source), &made) {
            Ok(true) => run.info(&format!("{source}: labelled for containers (container_file_t)")),
            Ok(false) => {}
            // a single file (a socket, a configuration file) or a place moi does not relabel
            Err(why) => run.info(&format!("not labelled for containers: {why}")),
        }
    }
}

pub(super) fn incus(run: &mut Run<'_>) {
    let preseed = run.snapshot_file("incus/preseed.yaml");
    if preseed.trim().is_empty() {
        run.info("the old server had no Incus");
        return;
    }
    if !run.have("incus") {
        run.install_tool(Tool::Incus, "incus");
    }
    // storage pools, networks and profiles as they were
    let init = Cmd::new("incus").args(["admin", "init", "--preseed"]).stdin(preseed.into_bytes());
    if !run.act_cmd(init) {
        run.warn("incus admin init failed: the preseed is in the bundle under snapshot/incus/preseed.yaml");
    }
    let fungible = run
        .old
        .as_ref()
        .map(|l| (l.config.data.fungible.clone(), l.config.data.fungible_reason.clone()))
        .unwrap_or_default();
    let note = fungible
        .0
        .iter()
        .find(|p| p.contains("incus"))
        .map(|p| fungible.1.get(p).cloned().unwrap_or_else(|| "declared data that can be had again".to_string()));
    for file in run.host.read_dir(&run.snap.join("incus/instances")).unwrap_or_default() {
        let Some(name) = file.strip_suffix(".yaml") else { continue };
        match &note {
            // its disk was never backed up, on purpose: say how it comes back
            Some(note) => run.info(&format!("instance {name}: not restored — {note}")),
            None => run.warn(&format!("instance {name}: its configuration is in the bundle (snapshot/incus/instances/{name}.yaml); its disk must come from your own backup of the storage pool")),
        }
    }
}

/// A database among the old containers or services: how to reach it and where its data lives.
struct Database {
    /// Container name (or, for a service, the service name).
    name: String,
    /// The compose service it is, if it is one.
    service: String,
    engine: &'static str,
    user: String,
    env: Vec<String>,
    /// Host directories or volume names holding its raw data.
    data: Vec<(String, String)>,
}

fn database(entry: &Value) -> Option<Database> {
    let engine = crate::backup::database_engine(text(&entry["image"]), &entry["env"])?;
    let env_of = |key: &str| {
        entry["env"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_str)
            .find_map(|e| e.strip_prefix(&format!("{key}=")).map(str::to_string))
    };
    let (user, env) = if engine == "postgres" {
        (
            env_of("POSTGRES_USER").unwrap_or_else(|| "postgres".to_string()),
            env_of("POSTGRES_PASSWORD").map(|p| format!("PGPASSWORD={p}")).into_iter().collect(),
        )
    } else {
        (
            "root".to_string(),
            env_of("MARIADB_ROOT_PASSWORD")
                .or_else(|| env_of("MYSQL_ROOT_PASSWORD"))
                .map(|p| format!("MYSQL_PWD={p}"))
                .into_iter()
                .collect(),
        )
    };
    let data = entry["mounts"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|m| {
            ["/var/lib/postgresql", "/var/lib/mysql", "/var/lib/mariadb"]
                .iter()
                .any(|d| crate::backup::under(text(&m["destination"]), d))
        })
        .map(|m| {
            (
                text(&m["type"]).to_string(),
                if text(&m["type"]) == "volume" && !text(&m["name"]).is_empty() {
                    text(&m["name"]).to_string()
                } else {
                    text(&m["source"]).to_string()
                },
            )
        })
        .collect();
    Some(Database {
        name: text(&entry["name"]).to_string(),
        service: text(&entry["labels"]["com.docker.compose.service"]).to_string(),
        engine,
        user,
        env,
        data,
    })
}

impl Run<'_> {
    /// Whether a database's data directory holds nothing yet (so its dump is to be loaded).
    fn data_is_empty(&self, docker: &Docker, db: &Database) -> bool {
        db.data.iter().all(|(kind, source)| match kind.as_str() {
            "volume" => !docker.volumes().unwrap_or_default().iter().any(|v| v["Name"] == source.as_str()),
            _ => self.host.read_dir(Path::new(source)).map_or(true, |names| names.is_empty()),
        })
    }

    /// The newest dump of a database that the data phase brought back.
    fn dump_of(&self, name: &str) -> Option<String> {
        let local = self.old.as_ref()?.config.backup.local_dir.clone()?;
        let run = crate::backup::drill::latest_run(self.host.as_ref(), &local)?;
        let file = format!("{run}/db/{name}.sql.gz");
        self.host.exists(Path::new(&file)).then_some(file)
    }

    /// Wait until a container runs (and, if it has a health check, is healthy).
    fn wait_for(&self, docker: &Docker, container: &str, seconds: u64) -> bool {
        let ready = || {
            docker.container(container).is_ok_and(|c| match c["State"]["Health"]["Status"].as_str() {
                Some(health) => health == "healthy",
                None => c["State"]["Running"].as_bool().unwrap_or(false),
            })
        };
        let mut waited = 0;
        while !ready() && waited < seconds {
            self.host.sleep(Duration::from_secs(2));
            waited += 2;
        }
        ready()
    }

    /// Load a database's dump into its fresh, empty instance.
    fn import(&mut self, docker: &Docker, db: &Database, container: &str) {
        if self.dry() {
            self.say(&format!(
                "    [dry-run] {}: if its data directory is empty, load its newest dump ({}.sql.gz, in db/ of the newest backup the data phase brings back)",
                db.name, db.name
            ));
            return;
        }
        let Some(dump) = self.dump_of(&db.name) else {
            self.warn(&format!(
                "{}: its data directory is empty and no dump of it was restored: it starts empty",
                db.name
            ));
            return;
        };
        // accepting connections is more than running
        let ready = crate::backup::ready_script(db.engine, &db.user);
        let options = ExecOptions { env: db.env.clone(), ..ExecOptions::default() };
        let mut waited = 0;
        while !docker.exec(container, &["sh", "-c", &ready], &options).is_ok_and(|o| o.success())
            && waited < crate::backup::DATABASE_STARTUP
        {
            self.host.sleep(Duration::from_secs(2));
            waited += 2;
        }
        let client: Vec<&str> = if db.engine == "postgres" {
            vec!["psql", "-q", "-h", "127.0.0.1", "-U", &db.user, "-d", "postgres", "-f", "-"]
        } else {
            vec![
                "sh",
                "-c",
                "if command -v mariadb >/dev/null 2>&1; then exec mariadb -uroot; else exec mysql -uroot; fi",
            ]
        };
        let loaded = self.host.open(Path::new(&dump)).map_err(|e| e.to_string()).and_then(|file| {
            docker
                .clone()
                .with_timeout(Duration::from_secs(60))
                .exec_from(container, &client, &options, &mut GzDecoder::new(file))
                .map_err(|e| e.to_string())
        });
        match loaded {
            // a cluster dump recreates roles that exist: psql reports those, goes on and exits 0
            Ok((0, _)) => self.ok(&format!("{}: dump loaded ({dump})", db.name)),
            Ok((code, said)) => {
                let said = String::from_utf8_lossy(&said);
                let why = said.trim().lines().last().unwrap_or("no message");
                self.warn(&format!("{}: could not load all of {dump}: exit {code}: {why}", db.name));
            }
            Err(e) => self.warn(&format!("{}: could not load {dump}: {e}", db.name)),
        }
    }
}

/// Host directories that hold a database's raw data. Nothing may be put into them before the
/// database has started for the first time: it initializes only a directory that is empty.
pub(super) fn database_dirs(run: &Run<'_>) -> Vec<String> {
    parsed(run, "docker/containers.json")
        .iter()
        .chain(&parsed(run, "docker/services.json"))
        .filter_map(database)
        .flat_map(|db| db.data)
        .filter(|(kind, _)| kind != "volume")
        .map(|(_, source)| source)
        .collect()
}

/// moi's own AdGuard Home listens for DNS on the old server's address; on other hardware that
/// address is not this machine's, and AdGuard Home would not start (ARCHITECTURE.md § The house).
fn listen_here(run: &mut Run<'_>, workdir: &str) {
    if !crate::adguard::made_in(run.host.as_ref(), std::path::Path::new(workdir)) {
        return;
    }
    let Some(lan) = crate::lan::look(run.host.as_ref()) else { return };
    let address = std::net::IpAddr::V4(lan.address);
    match crate::adguard::listen_here(run.host.as_ref(), std::path::Path::new(workdir), address, run.dry()) {
        Ok(old) if old.is_empty() => {}
        Ok(old) if run.dry() => {
            run.say(&format!("    [dry-run] AdGuard Home listens for DNS on {address} instead of {}", old.join(", ")));
        }
        Ok(old) => run.info(&format!("AdGuard Home listens for DNS on {address} now, not on {}", old.join(", "))),
        Err(e) => run.warn(&format!(
            "AdGuard Home's configuration in {workdir} could not be changed to this machine's address {address}: {e}"
        )),
    }
}

pub(super) fn docker(run: &mut Run<'_>) {
    let docker = Docker::new(Arc::clone(run.host));
    if !run.dry() && !docker.ping() {
        run.warn("Docker does not answer: run the docker-engine phase first (`moi restore --from docker-engine`)");
        return;
    }
    let containers = parsed(run, "docker/containers.json");
    label_volumes(run, &containers);
    let existing_networks: Vec<String> =
        docker.networks().unwrap_or_default().iter().map(|n| text(&n["Name"]).to_string()).collect();
    let network_spec = |n: &Value| {
        let subnets: Vec<Value> = n["subnets"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|s| json!({ "Subnet": s["subnet"], "Gateway": s["gateway"] }))
            .collect();
        json!({
            "Name": n["name"], "Driver": n["driver"], "Options": n["options"].as_object().cloned().unwrap_or_default(),
            // compose finds its own networks by these labels and adopts them instead of failing on the name
            "Labels": n["labels"].as_object().cloned().unwrap_or_default(),
            "Attachable": n["attachable"].as_bool().unwrap_or(false), "IPAM": { "Config": subnets },
        })
    };
    let networks = parsed(run, "docker/networks.json");
    let builtin = ["bridge", "host", "none", "ingress", "docker_gwbridge"];
    // ---- networks with the subnets they had (addresses in configs and firewall rules stay true)
    for network in networks.iter().filter(|n| text(&n["scope"]) == "local" && !builtin.contains(&text(&n["name"]))) {
        let name = text(&network["name"]);
        if existing_networks.iter().any(|e| e == name) {
            continue;
        }
        if ["macvlan", "ipvlan"].contains(&text(&network["driver"])) {
            run.warn(&format!(
                "network {name} is {}: check that its parent interface exists under that name here",
                text(&network["driver"])
            ));
        }
        if run.dry() {
            let subnets: Vec<&str> =
                network["subnets"].as_array().into_iter().flatten().map(|s| text(&s["subnet"])).collect();
            run.say(&format!(
                "    [dry-run] create network {name} ({} {})",
                text(&network["driver"]),
                subnets.join(" ")
            ));
        } else if let Err(e) = docker.network_create(&network_spec(network)) {
            run.warn(&format!("could not create the network {name}: {e}"));
        }
    }

    // ---- compose stacks: the configured boot order first, then the rest by name
    let mut projects = parsed(run, "docker/compose-projects.json");
    let order: Vec<String> = run.old.as_ref().map(|l| l.config.boot.compose_up.clone()).unwrap_or_default();
    let rank = |project: &Value| {
        let dir = text(&project["workdir"]);
        order
            .iter()
            .position(|entry| {
                entry == dir || entry.strip_suffix("/**").is_some_and(|top| crate::backup::under(dir, top))
            })
            .unwrap_or(order.len())
    };
    projects.sort_by_key(|p| (rank(p), text(&p["project"]).to_string()));
    let was_running: Vec<String> = run
        .volatile_file("docker-ps.tsv")
        .lines()
        .filter_map(|l| {
            let mut cells = l.split('\t');
            let (name, state) = (cells.next()?, cells.next()?);
            (state == "running").then(|| name.to_string())
        })
        .collect();
    for project in &projects {
        let (name, workdir) = (text(&project["project"]).to_string(), text(&project["workdir"]).to_string());
        let list = |key: &str| -> Vec<String> {
            project[key].as_array().into_iter().flatten().map(|v| text(v).to_string()).collect()
        };
        // the stack's files: what the data phase did not bring back comes from the bundle
        if !workdir.is_empty() {
            run.restore_path(&workdir, true);
            listen_here(run, &workdir);
        }
        for file in list("config_files")
            .iter()
            .chain(&list("env_files"))
            .filter(|f| workdir.is_empty() || !crate::backup::under(f, &workdir))
        {
            run.restore_path(file, true);
        }
        let members = list("containers");
        if !members.iter().any(|c| was_running.contains(c)) {
            run.info(&format!("stack {name} was not running on the old server: its files are back, it is not started"));
            continue;
        }
        let mut base: Vec<String> = vec!["compose".into(), "-p".into(), name.clone()];
        if !workdir.is_empty() {
            base.extend(["--project-directory".to_string(), workdir.clone()]);
        }
        for file in list("config_files") {
            base.extend(["-f".to_string(), file]);
        }
        for file in list("env_files") {
            base.extend(["--env-file".to_string(), file]);
        }
        // Compose's own flags for this project, without the word `compose`
        let project: Vec<&str> = base[1..].iter().map(String::as_str).collect();
        let compose = |run: &mut Run<'_>, rest: &[&str]| {
            let mut command: Vec<&str> = vec!["docker"];
            command.extend(base.iter().map(String::as_str));
            command.extend(rest.iter().copied());
            if rest.first() != Some(&"up") {
                return run.act(&command);
            }
            // a registry has bad moments, and a stack whose image it did not serve would stay away for good
            let host = std::sync::Arc::clone(run.host);
            crate::compose::tried(host.as_ref(), &project, || if run.act(&command) { Ok(()) } else { Err(()) }).is_ok()
        };
        run.say(&format!("  stack {name}"));
        compose(run, &["pull", "-q", "--ignore-pull-failures"]);
        // databases first: up, ready, and — if their data directory is empty — loaded from their dump
        let databases: Vec<Database> = containers
            .iter()
            .filter(|c| text(&c["labels"]["com.docker.compose.project"]) == name)
            .filter_map(database)
            .filter(|d| !d.service.is_empty())
            .collect();
        if !databases.is_empty() {
            let empty: Vec<bool> = databases.iter().map(|db| run.data_is_empty(&docker, db)).collect();
            let mut up = vec!["up", "-d"];
            up.extend(databases.iter().map(|d| d.service.as_str()));
            if !compose(run, &up) {
                run.warn(&format!("the databases of stack {name} did not start: docker {} logs", base.join(" ")));
            }
            for (db, empty) in databases.iter().zip(empty) {
                if !run.dry() && !run.wait_for(&docker, &db.name, 120) {
                    run.warn(&format!("{} did not become healthy within 2 minutes", db.name));
                }
                if empty {
                    run.import(&docker, db, &db.name.clone());
                } else {
                    run.info(&format!(
                        "{}: its data directory has data (the disk was moved over?): no dump is loaded",
                        db.name
                    ));
                }
            }
        }
        if !compose(run, &["up", "-d"]) {
            if crate::compose::lacks_an_image(run.host.as_ref(), &project) {
                run.warn(&format!(
                    "stack {name} did not start: an image of it could not be downloaded. `moi restore --only docker` tries again"
                ));
            } else {
                run.warn(&format!("stack {name} did not start: docker {} logs", base.join(" ")));
            }
        }
    }

    // ---- swarm: a one-node swarm, its networks, and the services that can be recreated from what was captured
    let services = parsed(run, "docker/services.json");
    if run.snapshot_file("docker/swarm-state").trim() == "active" {
        if run.dry() {
            run.say("    [dry-run] docker swarm init");
        } else if !docker.swarm_active().unwrap_or(false)
            && let Err(e) = docker.swarm_init(None)
        {
            run.warn(&format!("could not start a swarm ({e}): run `docker swarm init --advertise-addr <this machine's address>`, then `moi restore --only docker`"));
        }
        for network in networks.iter().filter(|n| text(&n["scope"]) == "swarm" && !builtin.contains(&text(&n["name"])))
        {
            let name = text(&network["name"]);
            if existing_networks.iter().any(|e| e == name) {
                continue;
            }
            if run.dry() {
                run.say(&format!("    [dry-run] create overlay network {name}"));
            } else if let Err(e) = docker.network_create(&network_spec(network)) {
                run.warn(&format!("could not create the network {name}: {e}"));
            }
        }
        let have: Vec<String> =
            docker.services().unwrap_or_default().iter().map(|s| text(&s["Spec"]["Name"]).to_string()).collect();
        let mut rebuild: Vec<String> = Vec::new();
        for service in &services {
            let name = text(&service["name"]).to_string();
            let image = text(&service["image"]);
            if have.contains(&name) {
                continue;
            }
            // Docker never gives the value of a secret back, so neither the snapshot nor the backup has it
            let sealed: Vec<&str> = ["secrets", "configs"]
                .iter()
                .flat_map(|key| service[*key].as_array().into_iter().flatten().filter_map(Value::as_str))
                .collect();
            if !sealed.is_empty() {
                run.warn(&format!(
                    "service {name} uses Docker secrets or configs ({}) whose values Docker does not give back: create them, then the service (its description is in the bundle, snapshot/docker/services.json)",
                    sealed.join(", ")
                ));
                continue;
            }
            // an image built on the old server for this very service exists nowhere else
            let repository = image.split(':').next().unwrap_or(image);
            if repository == name {
                rebuild.push(name);
                continue;
            }
            let mounts: Vec<Value> = service["mounts"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|m| json!({ "Type": m["type"], "Source": m["source"], "Target": m["destination"], "ReadOnly": m["ro"].as_bool().unwrap_or(false) }))
                .collect();
            let attach: Vec<Value> = service["networks"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|n| json!({ "Target": n["name"], "Aliases": n["aliases"] }))
                .collect();
            let ports: Vec<Value> = service["ports"].as_array().into_iter().flatten().map(|p| json!({ "Protocol": p["protocol"], "TargetPort": p["target"], "PublishedPort": p["published"], "PublishMode": p["mode"] })).collect();
            let mut container = json!({ "Image": image, "Env": service["env"].as_array().cloned().unwrap_or_default(), "Mounts": mounts });
            for (key, field) in
                [("command", "Command"), ("args", "Args"), ("hostname", "Hostname"), ("container_labels", "Labels")]
            {
                if !service[key].is_null() {
                    container[field] = service[key].clone();
                }
            }
            let spec = json!({
                "Name": name, "Labels": service["labels"].as_object().cloned().unwrap_or_default(),
                "TaskTemplate": {
                    "ContainerSpec": container,
                    "RestartPolicy": { "Condition": service["restart"].as_str().unwrap_or("any") },
                    "Placement": { "Constraints": service["constraints"].as_array().cloned().unwrap_or_default() },
                    "Networks": attach,
                },
                "Mode": { "Replicated": { "Replicas": service["replicas"].as_u64().unwrap_or(1) } },
                "EndpointSpec": { "Ports": ports },
            });
            let db = database(service);
            let empty = db.as_ref().is_some_and(|db| run.data_is_empty(&docker, db));
            if run.dry() {
                run.say(&format!("    [dry-run] create service {name} ({image})"));
            } else if let Err(e) = docker.service_create(&spec) {
                run.warn(&format!("could not create the service {name}: {e}"));
                continue;
            }
            if let Some(db) = db.filter(|_| empty) {
                // the service's task is the container to load the dump into
                let task = || {
                    docker
                        .containers(false)
                        .unwrap_or_default()
                        .iter()
                        .find(|c| crate::docker::service_of(c) == name.as_str())
                        .and_then(|c| c["Id"].as_str().map(str::to_string))
                };
                let mut waited = 0;
                while !run.dry() && task().is_none() && waited < 120 {
                    run.host.sleep(Duration::from_secs(2));
                    waited += 2;
                }
                match task() {
                    Some(container) => run.import(&docker, &db, &container),
                    None if run.dry() => run.import(&docker, &db, &name),
                    None => {
                        run.warn(&format!("{name}: its task did not start within 2 minutes; its dump was not loaded"))
                    }
                }
            }
        }
        if !rebuild.is_empty() {
            // who deployed them on the old server, from its snapshot (`deployers`)
            let items: Vec<Value> =
                parsed(run, "docker/containers.json").into_iter().chain(services.iter().cloned()).collect();
            let deployers = crate::deployers::Deployers::of(&items);
            let mut by: std::collections::BTreeMap<Option<String>, Vec<String>> = std::collections::BTreeMap::new();
            for name in rebuild {
                by.entry(deployers.by_service(&name).map(|b| b.name().to_string())).or_default().push(name);
            }
            for (deployer, names) in by {
                let whence = match deployer {
                    Some(deployer) => format!("deploy them again from the container {deployer}, which deployed them"),
                    None => "deploy them again from where they were built".to_string(),
                };
                run.warn(&format!(
                    "these services ran images that were built on the old server and exist nowhere else — {whence}: {}",
                    names.join(" ")
                ));
            }
        }
    }

    // ---- containers nobody wrote a compose file for: their generated scripts, reviewed one by one
    let standalone = run.snap.join("docker/standalone");
    let running_now: Vec<String> = docker
        .containers(true)
        .unwrap_or_default()
        .iter()
        .flat_map(|c| {
            c["Names"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|n| n.trim_start_matches('/').to_string())
                .collect::<Vec<_>>()
        })
        .collect();
    for file in run.host.read_dir(&standalone).unwrap_or_default() {
        let Some(name) = file.strip_suffix(".sh") else { continue };
        if running_now.iter().any(|n| n == name) {
            continue;
        }
        let script = run.host.read_to_string(&standalone.join(&file)).unwrap_or_default();
        run.say("");
        for line in script.lines() {
            // values of the environment stay in the file: the terminal and the log get the names
            match line.trim_start().strip_prefix("-e ").and_then(|e| e.split_once('=')) {
                Some((key, _)) => run.say(&format!("      -e {key}=… \\")),
                None => run.say(&format!("    {line}")),
            }
        }
        let question = Question::yes_no(
            format!("The container {name}, which ran without Compose"),
            "Make it again with the command above?",
            format!("{name} is not made; the command stays in {}.", standalone.join(&file).display()),
        )
        .now(format!("the old server ran {name} from a `docker run` command; it does not run here."))
        .yes(format!(
            "moi runs the command above: {name} is made and started as it was, with its data from the backup."
        ))
        .undo(crate::restore::undo_text("docker"));
        if run.confirm(&question, true) {
            let script = standalone.join(&file).to_string_lossy().into_owned();
            if run.act(&["sh", &script]) {
                run.way_back(crate::undo::Action::ContainerGone { name: name.to_string() });
            } else {
                run.warn(&format!("container {name} could not be created"));
            }
        }
    }
}

/// devbox (ARCHITECTURE.md § devbox): the VM is rebuilt from the restored `/etc/devbox` — its disk was never in the backup
/// — or used again when the disk came along. No question is asked: the configuration says what the VM
/// is, and the restored secrets hold the password hashes.
pub(super) fn devbox(run: &mut Run<'_>) {
    if !run.host.exists(Path::new(crate::devbox::CONFIG)) {
        run.info(
            "no /etc/devbox on this machine: the old server had no devbox, or its configuration was not in the backup",
        );
        return;
    }
    let Some(loaded) = restored_config(run) else {
        run.warn("moi's configuration is not in place (run the moi phase first): the devbox was not rebuilt — `moi devbox up` afterwards");
        return;
    };
    let instance = run
        .host
        .read_to_string(Path::new(crate::devbox::CONFIG))
        .ok()
        .and_then(|text| text.parse::<toml::Table>().ok())
        .and_then(|config| config.get("instance").and_then(toml::Value::as_str).map(str::to_string))
        .unwrap_or_else(|| "devbox".to_string());
    // there already (its disk was moved over): devbox.toml names it, so it is devbox's and is used
    let exists = run
        .look(&["incus", "list", "-c", "n", "-f", "csv"])
        .is_some_and(|o| o.status == 0 && o.stdout_str().lines().any(|l| l.trim() == instance));
    run.info(&if exists {
        format!("the instance {instance} exists: used again, its disk and data kept")
    } else {
        format!("the instance {instance} does not exist: rebuilt from /etc/devbox (its disk was never backed up)")
    });
    let state = StateDir::new(loaded.config.state.dir.clone());
    match crate::devbox::rebuild(run.host, &loaded.config, &state, run.dry()) {
        Ok((text, health)) => {
            for line in text.lines() {
                run.say(&format!("    {line}"));
            }
            match health.as_deref() {
                Some("ok") => {
                    run.ok("devbox answers: health ok. Repositories come back with its own sync on the first wake")
                }
                Some(other) => {
                    run.warn(&format!("the devbox is back but reports its health as {other}: `moi devbox doctor`"))
                }
                None if run.dry() => run.step(
                    if exists {
                        format!("the instance {instance} exists")
                    } else {
                        format!("no instance {instance} on this machine")
                    },
                    "moi devbox up, as devbox plans it above",
                    Some("`moi devbox down` removes the devbox and what devbox set up on this server"),
                ),
                None => run.warn(
                    "the devbox was set up but its health could not be asked: `moi devbox status` after the restore",
                ),
            }
            // the server's own shell, when the old server had it on: devbox.toml came back with it, the keys
            // that may use it (/etc/devbox/host_authorized_keys) and the gateway's key with the backup
            if let Some(reach) = crate::devbox::host_shell(run.host.as_ref(), &loaded.config).flatten() {
                run.ok(&format!(
                    "the server's own shell through the gateway is on again, as on the old server: {reach}, with the same keys"
                ));
            }
        }
        Err(why) => run.warn(&format!("the devbox was not rebuilt: {why}")),
    }
}

/// SSH from anywhere (ARCHITECTURE.md § SSH): this server's tunnel connected from the new machine, from the old
/// server's `[ssh]`, `[cloudflare]` and secrets. What Cloudflare holds for the name is found again by
/// its marks (`moi.db` comes back later, with the `moi` phase) and only put right where it is not.
pub(super) fn ssh(run: &mut Run<'_>) {
    use crate::cloudflare::pieces;
    let Some(old) = run.old.clone() else {
        run.info("the bundle holds no moi.toml: `moi ssh up` by hand once moi is configured");
        return;
    };
    let settings = crate::ssh::settings_of(run.host.as_ref(), &old.config);
    let state = StateDir::new(old.config.state.dir.clone());
    // without [ssh] only a moi.db that came back with the data says whether there is a tunnel; none is made
    if settings.is_none() && !run.host.exists(&state.root().join("moi.db")) {
        run.info("the old server had no [ssh]");
        return;
    }
    let opened = state.ensure(run.host.as_ref()).and_then(|()| state.open_db(run.host.as_ref()));
    let db = match opened {
        Ok(db) => db,
        Err(e) if settings.is_some() => {
            run.warn(&format!("SSH from anywhere: {e}"));
            return;
        }
        Err(_) => {
            run.info("the old server had no [ssh]");
            return;
        }
    };
    if settings.is_none() && pieces::Pieces::load(&db).tunnel.is_none() {
        run.info("the old server had no [ssh]");
        return;
    }
    let Some(settings) = settings else {
        // moi's tunnel for the public names alone: its connector comes back as the daemon's daily
        // look would bring it, but now, so that the names lead here from the start
        let name = pieces::tunnel_name(&old.config.server.name);
        if run.dry() {
            let program = crate::cloudflare::tunnel::PROGRAM.path();
            run.step(
                if run.host.exists(&program) {
                    format!("{} is on this machine", program.display())
                } else {
                    format!("no {} on this machine: it does not serve the tunnel", program.display())
                },
                format!(
                    "the tunnel {name}'s connector here, with its secret and cloudflared {}",
                    crate::cloudflare::tunnel::PROGRAM.version
                ),
                Some("none: nothing of this machine's is replaced; `moi uninstall` asks about the tunnel and its connector, and removes them"),
            );
            return;
        }
        let report = crate::cloudflare::keep(run.host, &old, &db, true);
        for line in &report.fixed {
            run.info(line);
        }
        for problem in &report.problems {
            run.warn(&format!("Cloudflare: {problem}: `moi cloudflare status` once it is solved"));
        }
        if report.problems.is_empty() {
            run.ok(&format!(
                "the tunnel {name} and its connector {} as on the old server",
                crate::cloudflare::tunnel::SERVICE
            ));
        }
        return;
    };
    let cx = crate::ssh::Cx { host: run.host, loaded: &old, state: &state, db: &db };
    // a rebuild can run while the old server is still on: both would serve the tunnel, and
    // Cloudflare spreads the visitors over both
    if let Some(token) = crate::cloudflare::token::stored(run.host.as_ref(), &old) {
        let api = crate::cloudflare::Api::new(run.host, token);
        let name = pieces::tunnel_name(&old.config.server.name);
        let serving = api.zone(&settings.hostname).ok().flatten().and_then(|zone| {
            let account = pieces::Account { api: &api, id: &zone.account, server: &old.config.server.name };
            let id = account.find_tunnel(None).ok().flatten()?;
            api.tunnel_connectors(&zone.account, &id).ok()
        });
        for connector in serving.unwrap_or_default() {
            let from = connector["conns"][0]["origin_ip"].as_str().unwrap_or("an unknown address");
            run.warn(&format!(
                "the tunnel {name} is still served from {from} (cloudflared {}): that is the old server. Switch it off, or stop its `moi-tunnel.service`: while both run, Cloudflare sends every other visitor there",
                connector["version"].as_str().unwrap_or("?")
            ));
        }
    }
    let plan = match crate::ssh::plan(&cx, Some(&settings.hostname), crate::ssh::Asking::Nobody) {
        Ok(plan) => plan,
        Err(e) => {
            run.warn(&format!("SSH from anywhere: {e}"));
            return;
        }
    };
    for line in crate::ssh::render(&plan).lines().filter(|l| l.starts_with("  ")) {
        run.say(&format!("  {line}"));
    }
    if let Some(stop) = plan.stopped() {
        run.warn(&format!("SSH from anywhere was not set up ({}): `moi ssh up` when that is solved", stop.name));
        return;
    }
    if run.dry() {
        run.step(
            "this machine as the plan above found it",
            "moi ssh up --yes; then the look from outside through the public name",
            Some("`moi ssh down` removes what moi made for SSH from anywhere"),
        );
        return;
    }
    let archive = crate::ssh::new_archive(run.host.as_ref(), &state);
    let done = crate::ssh::apply_path(&cx, &plan, &archive).and_then(|mut lines| {
        lines.extend(crate::ssh::close_passwords(&cx, &plan, &archive)?);
        Ok(lines)
    });
    match done {
        Ok(lines) => {
            for line in lines {
                run.info(&line);
            }
        }
        Err(why) => {
            run.warn(&format!("SSH from anywhere: {why}"));
            return;
        }
    }
    match crate::ssh::handshake(run.host, &plan.settings.hostname) {
        Ok(ms) => run.ok(&format!(
            "an SSH server answers at https://{}/ ({ms} ms): `ssh {}` works again",
            plan.settings.hostname, plan.settings.alias
        )),
        Err(e) if e.stage == "access" => run.ok(&format!(
            "the tunnel answers at https://{}/, behind Cloudflare Access: `ssh {}` works again",
            plan.settings.hostname, plan.settings.alias
        )),
        Err(e) => run.warn(&format!(
            "the look from outside failed ({}: {}): `moi ssh status` after the restore",
            e.stage, e.error
        )),
    }
}

pub(super) fn moi(run: &mut Run<'_>) {
    // the configuration and the secrets as they were (a configuration already here is kept next to them)
    let etc = run.etc_moi.clone();
    let mut stack = vec![etc.clone()];
    let mut files = Vec::new();
    while let Some(at) = stack.pop() {
        match run.host.symlink_metadata(&at).map(|m| m.kind) {
            Ok(crate::host::FileKind::Dir) => {
                stack.extend(run.host.read_dir(&at).unwrap_or_default().into_iter().map(|n| at.join(n)))
            }
            Ok(_) => files.push(at),
            Err(_) => {}
        }
    }
    files.sort();
    // a file of /etc/moi that differs is kept next to the old server's; the phase keeps no record
    // for `moi restore --undo`
    const UNDO: &str = "none: this phase keeps no record for `moi restore --undo moi`; a file of /etc/moi it replaces is kept next to it with .pre-moi at the end of its name, and `moi uninstall` removes the service";
    if run.dry() {
        let here = files
            .iter()
            .filter(|from| from.strip_prefix(&etc).is_ok_and(|r| run.host.exists(&Path::new("/etc/moi").join(r))))
            .count();
        run.step(
            format!("{here} of them in /etc/moi on this machine"),
            format!("restore /etc/moi ({} {})", files.len(), if files.len() == 1 { "file" } else { "files" }),
            Some(UNDO),
        );
    }
    for from in &files {
        let Ok(relative) = from.strip_prefix(&etc) else { continue };
        let target = Path::new("/etc/moi").join(relative);
        if run.dry() {
            continue;
        }
        let Ok(content) = run.host.read(from) else { continue };
        if let Some(parent) = target.parent() {
            let _ = run.host.create_dir_all(parent, 0o755);
        }
        if let Ok(existing) = run.host.read(&target) {
            if existing == content {
                continue;
            }
            let _ = run.host.write(Path::new(&format!("{}.pre-moi", target.display())), &existing, 0o600);
        }
        let mode = if target.ends_with("secrets.toml") { 0o600 } else { 0o644 };
        if let Err(e) = run.host.write(&target, &content, mode) {
            run.warn(&format!("could not write {}: {e}", target.display()));
        }
    }
    // the history goes on where the old server's stopped
    let state_dir = run.old.as_ref().map_or_else(|| "/var/lib/moi".to_string(), |l| l.config.state.dir.clone());
    let state = StateDir::new(state_dir.clone());
    let bundle_state = run.snap.parent().map(Path::to_path_buf).unwrap_or_default();
    if run.host.exists(&state.state().join(".git")) {
        run.info(&format!("{} already has a history: kept", state.state().display()));
    } else if run.dry() {
        run.step(
            format!("no history in {}", state.state().display()),
            format!("copy the old server's state and history to {}", state.state().display()),
            Some(UNDO),
        );
    } else {
        let mut copied = 0;
        let mut stack = vec![bundle_state.clone()];
        while let Some(at) = stack.pop() {
            let Ok(relative) = at.strip_prefix(&bundle_state) else { continue };
            let target = state.state().join(relative);
            match run.host.symlink_metadata(&at).map(|m| m.kind) {
                Ok(crate::host::FileKind::Dir) => {
                    let _ = run.host.create_dir_all(&target, 0o700);
                    stack.extend(run.host.read_dir(&at).unwrap_or_default().into_iter().map(|n| at.join(n)));
                }
                Ok(_) => {
                    if let Ok(content) = run.host.read(&at) {
                        let mode = run.host.metadata(&at).map_or(0o600, |m| m.mode);
                        if run.host.write(&target, &content, mode).is_ok() {
                            copied += 1;
                        }
                    }
                }
                Err(_) => {}
            }
        }
        run.ok(&format!("state and history copied to {} ({copied} files)", state.state().display()));
    }
    if run.dry() {
        run.step(
            if run.host.exists(Path::new(crate::init::UNIT_PATH)) {
                format!("{} is there", crate::init::UNIT_PATH)
            } else {
                format!("no {}", crate::init::UNIT_PATH)
            },
            "install /etc/systemd/system/moi.service; systemctl daemon-reload; systemctl enable --now moi.service",
            Some(UNDO),
        );
    } else {
        match crate::init::install_service(run.host.as_ref()) {
            Ok(_) => {}
            Err(e) => run.warn(&format!("moi's service was not installed, so nothing checks or backs up this machine yet: {e}. `moi doctor --fix` installs it")),
        }
    }
    connector(run);
    login(run);
}

/// moi's app and connector, where the old server had them on: moi-app's user and unit, and the shell's
/// (the grants and passkeys came with moi.db, the name comes back with the `routes` job).
fn connector(run: &mut Run<'_>) {
    let Ok(loaded) =
        crate::config::load(run.host.as_ref(), &crate::config::Paths::new(PathBuf::from("/etc/moi/moi.toml"), None))
    else {
        return;
    };
    if !loaded.config.app.enabled {
        return;
    }
    if run.dry() {
        run.step(
            format!("no {}", crate::init::app::UNIT_FILE),
            format!(
                "make the user {} and {}; systemctl enable --now {}",
                crate::mcp::serve::USER,
                crate::init::app::UNIT_FILE,
                crate::init::app::UNIT
            ),
            Some("none: `moi uninstall` removes them"),
        );
        return;
    }
    let binary = crate::init::binary(run.host.as_ref()).unwrap_or("/usr/local/bin/moi").to_string();
    match crate::init::app::put_back(run.host.as_ref(), &binary, &loaded.config) {
        Ok(done) if done.is_empty() => {}
        Ok(done) => run.ok(&format!("moi's app: {}", done.join(", "))),
        Err(e) => run.warn(&format!("moi's app was not set up again: {e}. `moi init app` does it")),
    }
}

/// The screen at login, where the old server showed it: set up for this machine, which turns off this
/// system's own text and writes down what it turned off, so that `moi uninstall` puts back this
/// machine's (the old server's record named the old system's files).
fn login(run: &mut Run<'_>) {
    if !run.host.exists(&run.files.join("etc/profile.d/moi.sh")) {
        return;
    }
    if run.dry() {
        run.step(
            "the system's own text at login",
            "show moi's screen at login, as the old server did, in place of this system's own text",
            None,
        );
        return;
    }
    // shown already, by a run of this phase before: set up again for this machine, and no change
    let shown = crate::screen::login::installed(run.host.as_ref());
    let done = crate::init::binary(run.host.as_ref())
        .and_then(|binary| crate::screen::login::install(run.host.as_ref(), binary));
    match done {
        Ok(()) if shown => {}
        Ok(()) => crate::talk::changed(
            run.host.as_ref(),
            crate::talk::Change::new(
                crate::talk::Place::Server,
                crate::screen::login::SCRIPT,
                "the old server showed moi's screen at login",
            )
            .before("the system's own text at login")
            .after("moi's screen at every login")
            .undo("`moi init login` and answer no"),
        ),
        Err(e) => run.warn(&format!("moi's screen at login was not set up: {e}. `moi init login` asks again")),
    }
}

/// What only the user can do, at the router, for this machine (ARCHITECTURE.md § The whole
/// (Restore)): said again at every rebuild, because the router still knows the old server's address.
fn router_steps(run: &mut Run<'_>, db: &crate::state::db::Db) {
    let Some(address) = crate::lan::look(run.host.as_ref()).map(|lan| lan.address) else { return };
    match crate::house::kept(db).devices.as_deref() {
        Some("router") => run.say(&format!(
            "  {}: there, the DNS server it hands out must now be {address}, this machine, and no second one (devices take it when they next join the network).",
            crate::lan::capital(&crate::lan::router_page(run.host.as_ref()))
        )),
        Some("dhcp") => run.say(&format!(
            "  AdGuard Home hands out the addresses in the house again, with its settings from the old server: check on its page (http://{address}) that its gateway and range fit this network; the router's own DHCP stays off."
        )),
        _ => {}
    }
    let router = crate::devbox::router::kept(db);
    if router.made.is_some() {
        run.info("the router's port for devbox is mapped again over UPnP by the daemon, to this machine");
    } else if router.agreed == Some(false) {
        run.say(&format!(
            "  {}: there, the forwarding of TCP port {} for devbox must now lead to {address}, this machine, at the same port as before.",
            crate::lan::capital(&crate::lan::router_page(run.host.as_ref())),
            crate::devbox::router::EXTERNAL
        ));
    }
}

/// The restored configuration of this machine, once the moi phase has put it in place.
/// The ports the old server's own rules let in, opened in the firewall in charge here once the user
/// says so (never by `--yes`: no port is opened that nobody asked for), as `moi firewall open` would;
/// without an answer each one's command, written out.
/// The undo of what the firewall phase opens in a firewall that is in charge.
const FIREWALL_UNDO: &str = "none: nothing of this machine's is replaced; a port moi opens here is one `moi firewall status` lists, and `moi firewall close` with that port closes it";

fn open_in_charge(
    run: &mut Run<'_>,
    loaded: &crate::config::Loaded,
    charge: crate::firewall::ports::Charge,
    let_in: &[String],
) {
    use crate::firewall::ports::Port;
    if let_in.is_empty() {
        return;
    }
    let commands = || let_in.iter().map(|port| format!("moi firewall open {port}")).collect::<Vec<_>>().join("; ");
    if run.dry() {
        run.step(
            format!("{} decides what this machine lets in", charge.name()),
            format!("asks whether to open in {} the ports the old server let in: {}", charge.name(), let_in.join(", ")),
            Some(FIREWALL_UNDO),
        );
        return;
    }
    let question = Question::text(
        format!("The ports the old server let in: {}", let_in.join(", ")),
        "Type \"yes\" to open them:",
        format!(
            "they stay closed: what answered on them from outside does not answer here. `{}` opens them later.",
            commands()
        ),
    )
    .now(format!("{} is the firewall in charge on this machine, and these ports are closed in it.", charge.name()))
    .yes(format!(
        "moi opens each in {}: what answered on them from outside on the old server answers here too.",
        charge.name()
    ))
    .undo(let_in.iter().map(|port| format!("`moi firewall close {port}`")).collect::<Vec<_>>().join(", "));
    if !crate::typed::asked(&question, "yes", |question| Some(run.prompt(question))) {
        run.warn(&format!("the ports stay closed. To open them later, on this server: {}", commands()));
        return;
    }
    let state = StateDir::new(loaded.config.state.dir.clone());
    let door = match crate::firewall::ports::ports(run.host, &loaded.config, &state, true) {
        Ok(door) => door,
        Err(e) => {
            run.warn(&format!("{e}: nothing was opened"));
            return;
        }
    };
    for text in let_in {
        let (port, from) = text.split_once(" --from ").map_or((text.as_str(), None), |(p, f)| (p, Some(f.to_string())));
        let Some(mut wanted) = Port::parse(port) else { continue };
        wanted.from = from;
        match door.allow("owner", &wanted) {
            Ok(change) => run.ok(&format!("{}: {}", door.name(), change.summary)),
            Err(e) => run.warn(&format!("{text} was not opened ({e}): on this server, moi firewall open {text}")),
        }
    }
    crate::firewall::ports::record(run.host, &loaded.config, &state);
}

/// What moi had opened in the firewall in charge on the old server, by its record that came back in
/// moi.db, is opened here again for the same part of moi: moi's own, put back without a question,
/// before `verify` looks for it (seen in CI: the daemon's first look came after verify's).
fn reopen_own(run: &mut Run<'_>, loaded: &crate::config::Loaded, charge: crate::firewall::ports::Charge) {
    let state = StateDir::new(loaded.config.state.dir.clone());
    let Ok(door) = crate::firewall::ports::ports(run.host, &loaded.config, &state, true) else { return };
    let missing: Vec<crate::firewall::ports::Opened> = door
        .opened()
        .unwrap_or_default()
        .into_iter()
        .filter(|opened| !door.in_force(&opened.port).unwrap_or(true))
        .collect();
    if missing.is_empty() {
        return;
    }
    if run.dry() {
        let what: Vec<String> = missing.iter().map(|o| format!("{} for {}", o.port.what(), o.owner)).collect();
        run.step(
            format!("not open in {}: {}", charge.name(), what.join(", ")),
            format!("opens again in {} what moi had opened: {}", charge.name(), what.join(", ")),
            Some(FIREWALL_UNDO),
        );
        return;
    }
    for opened in &missing {
        match door.allow(&opened.owner, &opened.port) {
            Ok(change) => run.ok(&format!("{}: {}", door.name(), change.summary)),
            Err(e) => run.warn(&format!(
                "{} for {} was not opened again ({e}): on this server, {}",
                opened.port.what(),
                opened.owner,
                super::verify::again(opened)
            )),
        }
    }
    crate::firewall::ports::record(run.host, &loaded.config, &state);
}

/// `manage = false` in `[firewall]` of the restored moi.toml: another firewall is in charge here,
/// and moi's own rules are not applied next to it. moi's own setting, so moi writes it.
fn manage_off(run: &mut Run<'_>) {
    let path = Path::new("/etc/moi/moi.toml");
    if run.dry() {
        run.step(
            "firewall.manage = true, as on the old server",
            "sets firewall.manage = false in /etc/moi/moi.toml",
            Some(FIREWALL_UNDO),
        );
        return;
    }
    match crate::firewall::ports::manage_off(run.host.as_ref(), path) {
        Ok(true) => run.ok("firewall.manage = false in /etc/moi/moi.toml: the firewall in charge keeps the rules"),
        Ok(false) => {}
        Err(e) => run.warn(&e),
    }
}

fn restored_config(run: &Run<'_>) -> Option<crate::config::Loaded> {
    // a dry run has put nothing in place: it reads what would be
    if run.dry() {
        return run.old.clone();
    }
    crate::config::load(run.host.as_ref(), &crate::config::Paths::new("/etc/moi/moi.toml".into(), None)).ok()
}

/// Beszel (ARCHITECTURE.md § Beszel (A hub that lost its key)): the hub came back with the docker
/// phase; the agent and the relay are host services and are made again here. The hub's key file is
/// in its data directory: a backup that lost it leaves a hub that makes a new key, which every agent
/// refuses, and this is where that is noticed.
pub(super) fn metrics(run: &mut Run<'_>) {
    let Some(loaded) = restored_config(run) else {
        run.warn("moi's configuration is not in place (run the moi phase first)");
        return;
    };
    if !loaded.config.beszel.enabled {
        run.info("Beszel is not in use");
        return;
    }
    if run.dry() {
        let unit = Path::new("/etc/systemd/system").join(crate::beszel::agent::SERVICE);
        run.step(
            if run.host.exists(&unit) { format!("{} is there", unit.display()) } else { format!("no {}", unit.display()) },
            "Beszel's agent as moi-metrics-agent.service with the hub's key, the relay to the devbox's agent, and a look whether the hub still has the key it had",
            Some("none: nothing of this machine's is replaced; `moi uninstall` asks about Beszel's agent and relay, and removes them"),
        );
        return;
    }
    let state = StateDir::new(loaded.config.state.dir.clone());
    let Ok(db) = state.open_db(run.host.as_ref()) else {
        run.warn("moi's history is not in place (run the moi phase first): `moi init beszel` afterwards");
        return;
    };
    let kept = crate::beszel::keep(run.host, &loaded.config, &db);
    for line in &kept.done {
        run.say(&format!("    {line}"));
    }
    if kept.new_key {
        run.warn("Beszel's hub did not get its key back (id_ed25519 in its data directory was not in the backup) and made a new one. The agent on this server has the new key now; the devbox's agent gets it with `moi devbox up`");
    }
    match kept.standing.problem() {
        Some(problem) => run.warn(&format!("Beszel: {problem}: `moi init beszel` goes on from here")),
        None if kept.new_key => {}
        None => run.ok(&format!("Beszel: {}; the hub has the key it had", kept.standing.parts())),
    }
    for (what, command) in &kept.standing.waiting {
        run.warn(&format!("{what} `{command}`"));
    }
}

pub(super) fn firewall(run: &mut Run<'_>) {
    let old: Vec<String> = run
        .snapshot_lines("network/links.txt")
        .iter()
        .filter_map(|l| l.split_whitespace().next().map(str::to_string))
        .filter(|i| i != "lo")
        .collect();
    run.info(&format!("rules may name the old server's interfaces: {}", old.join(" ")));
    let Some(loaded) = restored_config(run) else {
        run.warn("moi's configuration is not in place (run the moi phase first): the firewall was not touched");
        return;
    };
    // a firewall of this system's own that runs is in charge here: moi's rules file is not applied
    // next to it, and no port is opened that nobody asked for
    let charge = crate::firewall::ports::in_charge(run.host.as_ref(), Some(&loaded.config));
    if charge.theirs() {
        run.info(&format!(
            "{} runs on this machine and is in charge of its firewall: moi applies no rules of its own here, and closes nothing",
            charge.name()
        ));
        // moi's own first, then the question about what else the old server let in
        reopen_own(run, &loaded, charge);
        if loaded.config.firewall.manage {
            let text = run.host.read_to_string(Path::new(&loaded.config.firewall.rules_v4)).unwrap_or_default();
            let mut let_in: Vec<String> = Vec::new();
            for line in text.lines().filter(|l| l.starts_with("-A INPUT ") && l.trim_end().ends_with("-j ACCEPT")) {
                let words: Vec<&str> = line.split_whitespace().collect();
                let after = |flag: &str| words.iter().position(|w| *w == flag).and_then(|i| words.get(i + 1)).copied();
                if let (Some(port), Some(proto)) = (after("--dport"), after("-p")) {
                    let from = after("-s").map(|net| format!(" --from {net}")).unwrap_or_default();
                    let_in.push(format!("{port}/{proto}{from}"));
                }
            }
            let_in.dedup();
            open_in_charge(run, &loaded, charge, &let_in);
            manage_off(run);
        }
        return;
    }
    if !loaded.config.firewall.manage {
        run.info("the old server's firewall was not managed by moi: its rule files came back with /etc; enable its own tool (firewalld, ufw, nftables, iptables-persistent) by hand after checking the interface names");
        return;
    }
    run.info(&format!("managed chains: {}", loaded.config.firewall.chains.join(", ")));
    if run.dry() {
        run.step(
            format!(
                "the rules this machine runs with now in {}, which `moi firewall diff` compares with the old server's",
                loaded.config.firewall.chains.join(", ")
            ),
            "moi firewall apply (previous rules saved; over SSH the rollback is scheduled first and the rules kept only when confirmed)",
            Some("none in a rehearsal: the apply saves the rules in place, and its own change names the `moi firewall restore` with that saving, which puts them back"),
        );
        return;
    }
    // never taken by --yes: a wrong rule on a machine reached over the network locks its owner out
    let question = Question::text(
        format!("The old server's firewall rules ({})", loaded.config.firewall.chains.join(", ")),
        "Type \"yes\" to apply them:",
        "the rules in place now stay; `moi firewall apply` applies the old server's when you are ready.",
    )
    .now("this machine runs with the firewall rules it has now; the old server's are in /etc/moi.")
    .yes("moi saves the rules in place, then applies the old server's. Over SSH it asks you to confirm afterwards, and puts the saved rules back by itself when you don't, so a wrong rule cannot lock you out.")
    .undo("none needed now: the apply's change says the whole command, with its saving, that puts back the rules in place now; over SSH they come back by themselves unless you confirm");
    if !crate::typed::asked(&question, "yes", |question| Some(run.prompt(question))) {
        run.info("the firewall was not changed: on this server, `moi firewall apply` when you are ready");
        return;
    }
    let state = StateDir::new(loaded.config.state.dir.clone());
    let applied = state
        .open_db(run.host.as_ref())
        .and_then(|db| crate::firewall::apply_guarded(run.host, &loaded.config, &state, &db));
    match applied {
        Ok(done) => run.ok(&format!(
            "firewall applied: {}",
            done.applied
                .iter()
                .map(|a| format!("{} rules ({})", a.rules, a.family.name()))
                .collect::<Vec<_>>()
                .join(", ")
        )),
        Err(e) => run.warn(&format!("the firewall was not applied: {e}")),
    }
}

pub(super) fn monitors(run: &mut Run<'_>) {
    let Some(loaded) = restored_config(run) else {
        run.warn("moi's configuration is not in place (run the moi phase first)");
        return;
    };
    if !loaded.config.monitors.kuma.enabled {
        run.info("no Uptime Kuma is configured");
        return;
    }
    if run.dry() {
        run.say("    [dry-run] moi monitors sync --dry-run: every monitor of moi's must be found again and none created (Kuma's data came back with the backup; push tokens are unchanged)");
        return;
    }
    let docker = Docker::new(Arc::clone(run.host));
    let state = StateDir::new(loaded.config.state.dir.clone());
    // Kuma says whose its monitors are, so they are found again whatever `moi.db` holds
    let plan = state.open_db(run.host.as_ref()).and_then(|db| {
        let host = run.host.as_ref();
        let inventory = crate::monitors::local_inventory(host, &loaded.config, &docker)?;
        let look = crate::monitors::look(host, &loaded.config, &docker, &db, &inventory, false)?;
        crate::monitors::remember(&db, &inventory, &look.wanted, crate::host::unix_seconds(host.now()), false)?;
        crate::monitors::plan_for(&loaded.config, &db, &look, &inventory)
    });
    match plan {
        Ok(plan) => {
            let create: Vec<&str> = plan
                .steps
                .iter()
                .filter(|s| s.action == crate::monitors::Action::Create)
                .map(|s| s.monitor.as_str())
                .collect();
            if create.is_empty() {
                run.ok("every monitor moi uses is there, with the token it had: pushes go on as before");
            } else {
                run.warn(&format!(
                    "these monitors would have to be created — Kuma's data did not all come back: {}",
                    create.join(", ")
                ));
            }
        }
        Err(e) => run.warn(&format!(
            "could not look at Uptime Kuma: {e} (is its container up? `moi monitors sync --dry-run` later)"
        )),
    }
}

pub(super) fn verify(run: &mut Run<'_>) {
    if run.dry() {
        run.say(
            "    [dry-run] moi verify against what ran on the old server; then the reboot that proves it survives one",
        );
        return;
    }
    let Some(loaded) = restored_config(run) else {
        run.warn("moi's configuration is not in place (run the moi phase first): nothing to verify against");
        return;
    };
    let state = StateDir::new(loaded.config.state.dir.clone());
    let config = Arc::new(loaded.config);
    let Ok(db) = state.open_db(run.host.as_ref()) else { return };
    // held to what ran on the old server, not to what happens to run here now
    let bundle = StateDir::new(run.snap.parent().and_then(Path::parent).map(Path::to_path_buf).unwrap_or_default());
    let mut expect = super::verify::Expect::from_state(run.host.as_ref(), &bundle);
    if run.crossing.is_some() {
        expect = expect.on_another_system(run.host.as_ref(), &bundle, &run.system);
        run.info("held to on this other system: containers, the ports Docker and sshd listened on, your own units, timers and cron jobs; the old system's own services are not owed here");
    }
    let _ = expect.save(run.host.as_ref(), &state);
    router_steps(run, &db);
    match super::verify::verify(run.host, &config, &loaded.paths, &state, &db) {
        Ok(items) => {
            for line in super::verify::render(&items).lines() {
                run.say(&format!("  {line}"));
            }
            if items.iter().any(|i| !i.ok) {
                run.warnings += 1;
            }
        }
        Err(e) => run.warn(&format!("verification could not run: {e}")),
    }
    // a rebuild is only done when it has survived a reboot: the daemon verifies again after it
    if let Some(boot) =
        run.host.read_to_string(Path::new("/proc/sys/kernel/random/boot_id")).ok().map(|b| b.trim().to_string())
    {
        super::verify::expect_verification(&db, &boot);
    }
    run.say("");
    run.say("  Last step — reboot, so that what was rebuilt is proven to come up on its own:");
    run.say("      sudo systemctl reboot");
    run.say(&format!(
        "  {} after the boot the daemon runs this verification again; its result is on the screen `moi` shows",
        config.boot.verify_after
    ));
    run.say("  (and at login), in `journalctl -t moi MOI_JOB=verify`, and on the boot monitor if you have one.");
}
