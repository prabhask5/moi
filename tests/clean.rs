//! The cleanup (ARCHITECTURE.md § Cleanup): what is offered on each of the servers a test makes, what
//! never is, and that nothing is removed before its archive was written and read back.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::clean::{self, Class};
use cestmoi::config::{self, Config, Paths};
use cestmoi::state::StateDir;
use common::server::{self, Server};

fn config(server: &Server, text: &str) -> Arc<Config> {
    common::write_config(&server.fixture, text, None);
    Arc::new(config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config)
}

fn state(server: &Server) -> (StateDir, cestmoi::state::db::Db) {
    let state = StateDir::new("/var/lib/moi");
    state.ensure(server.host.as_ref()).unwrap();
    let db = state.open_db(server.host.as_ref()).unwrap();
    (state, db)
}

/// `test` names the scratch directories: two tests that run at once must not share them.
fn listed(test: &str, name: &str) -> (clean::Survey, String) {
    let server = server::named(name).open(&format!("clean-{test}-{name}"));
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    let marks = found.items.iter().enumerate().filter(|(_, i)| i.class == Class::Marked).map(|(n, _)| n).collect();
    let mut text = found.list(&marks, true);
    text.push_str("\nnever offered:\n");
    for (what, whose) in &found.never {
        text.push_str(&format!("  {what}: {whose}\n"));
    }
    (found, text)
}

#[test]
fn golden_list_of_every_server() {
    for name in server::NAMED {
        let (_, text) = listed("golden", name);
        let expected = Path::new(env!("CARGO_MANIFEST_DIR")).join(format!("tests/fixtures/expected/clean/{name}.txt"));
        common::assert_golden(&expected, &text);
    }
}

/// What must never be in the list, on any server: by the words that name it.
#[test]
fn nothing_of_the_kinds_that_are_never_offered_is_in_any_list() {
    let never = [
        // a service scaled to zero: its image, volume and network
        "registry.example/batch",
        "batch-data",
        "batch-net",
        // the images Dokploy rolls back to
        "shop-x1:v41",
        "shop-x1:v40",
        "shop-x1:latest",
        // what a package owns
        "sysstat",
        "logrotate",
        "/etc/crontab",
        "ssh.service",
        // what runs, and what a running or kept job starts
        "traefik",
        "whoami",
        "gitea",
        "wiki",
        "common.sh",
        // networks in use
        "dokploy-network",
        "web",
    ];
    for name in server::NAMED {
        let (found, _) = listed("never", name);
        for item in &found.items {
            for word in never {
                let hit = item.what.split([' ', '/', ',']).any(|part| part == word) || item.what == word;
                assert!(!hit, "{name}: {} is offered ({:?}), and {word} never is", item.what, item.class);
            }
        }
        // nothing that holds data is ever marked
        for item in found.items.iter().filter(|i| {
            ["stopped containers", "unused volumes", "other VMs", "directories nothing owns"].contains(&i.group)
        }) {
            assert_eq!(item.class, Class::Data, "{name}: {}", item.what);
        }
    }
}

/// A job that is nobody's is marked only when it can no longer work, and says which of the reasons it
/// is; one that still runs is shown with when it last ran and what starts it.
#[test]
fn a_job_is_marked_only_when_it_can_no_longer_work() {
    let (found, text) = listed("works", "jobs");
    let item = |what: &str| found.items.iter().find(|i| i.what == what).unwrap_or_else(|| panic!("{what}:\n{text}"));
    let marked = [
        ("cron job /etc/cron.d/export-db", "its command /usr/local/bin/export-db.sh is missing"),
        ("cron job /etc/cron.d/weekly-report", "its script /usr/local/bin/weekly-report.sh is missing"),
        ("cron job /etc/cron.d/mirror", "it names /mnt/old-disk/mirror, which is gone"),
        ("cron job /etc/cron.d/nextcloud", "it names the container nextcloud, which is gone"),
        ("cron job /etc/cron.d/proxy", "it names the unit tiny-proxy.service, which is gone"),
        ("cron job /etc/cron.d/pull", "it runs as the user deploy, who is gone"),
        ("cron job /etc/cron.d/digest", "it is due every day and has not run in the 25 days the journal goes back"),
        ("timer old-report.timer", "it is due every day and has not run since the machine started 10 days ago"),
        ("timer sweep-mail.timer", "it starts sweep.service, which is gone"),
        ("unit warm-cache.service", "its command /usr/local/bin/warm-cache is missing"),
    ];
    for (what, why) in marked {
        assert_eq!((item(what).class, item(what).note.as_str()), (Class::Marked, why), "{what}:\n{text}");
    }
    let shown = [
        ("cron job /etc/cron.d/nightly", "cron runs it: 15 3 * * *"),
        ("timer tidy-cache.timer", "systemd starts tidy-cache.service: OnCalendar=daily"),
        ("unit set-leds.service", "systemd starts it at boot"),
    ];
    for (what, starts) in shown {
        let item = item(what);
        assert_eq!((item.class, item.starts.as_str()), (Class::Shown, starts), "{what}:\n{text}");
        assert!(item.last_ran.is_some() && item.note.is_empty(), "{what}:\n{text}");
    }
    // nothing else of these kinds is marked
    let jobs = found.items.iter().filter(|i| ["cron jobs", "timers and units"].contains(&i.group));
    assert_eq!(jobs.filter(|i| i.class == Class::Marked).count(), marked.len(), "{text}");
}

#[test]
fn the_archive_is_written_before_anything_is_removed() {
    let server = server::named("cron").open("clean-archive-first");
    // the fixture's own files cannot be removed: the ones this test removes are written over them
    for path in ["/etc/cron.d/report", "/etc/cron.d/rotate", "/etc/cron.d/sync-photos", "/usr/local/bin/sync-photos.sh"]
    {
        let text = server.host.read(Path::new(path)).unwrap();
        server.host.write(Path::new(path), &text, 0o755).unwrap();
    }
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    // the nightly job still runs, so it is only shown: the owner marks it, then says yes
    server.fixture.answer("+3");
    server.fixture.answer("y");
    let mut out = Vec::new();
    let (_, done) = clean::run(&server.host, &config, &state, &db, false, &mut out);
    let text = String::from_utf8(out).unwrap();
    let archive = done.archive.clone().expect(&text);
    assert!(server.host.exists(&archive), "{text}");
    assert!(server.host.metadata(&archive).unwrap().size > 0);
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    // the job and the script only it starts are gone, and both are in the archive
    assert!(!server.host.exists(Path::new("/etc/cron.d/sync-photos")));
    assert!(!server.host.exists(Path::new("/usr/local/bin/sync-photos.sh")));
    let listing = common::tar_names(&server.host.read(&archive).unwrap());
    assert!(listing.iter().any(|n| n.ends_with("etc/cron.d/sync-photos")), "{listing:?}");
    assert!(listing.iter().any(|n| n.ends_with("usr/local/bin/sync-photos.sh")), "{listing:?}");
    // what a package owns stays, and so does the script two jobs share once both jobs are gone with it
    assert!(server.host.exists(Path::new("/etc/cron.d/sysstat")));
    assert!(text.contains(&archive.display().to_string()), "the owner is told where it is:\n{text}");
    // each removal is a change, with the archive as its copy and how to put it back
    let changes = server.host.changes().since(0);
    let job = changes.iter().find(|c| c.what.contains("sync-photos")).expect("the job's removal is recorded");
    assert_eq!(job.copy.as_deref(), Some(archive.display().to_string().as_str()), "{changes:#?}");
    assert!(job.undo.as_deref().is_some_and(|u| u.starts_with("`moi undo ")), "{changes:#?}");
}

/// 4M of QA pass 4: `moi doctor` asks about each thing left over, one at a time, with its size; a yes
/// archives and removes it as a change with its undo, a no is kept and never asked again.
#[test]
fn each_leftover_is_asked_about_once_with_its_size_and_a_no_is_kept() {
    let server = server::named("zero").open("clean-offer-each");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    // the old image: yes; the build cache: no
    server.fixture.answer("y");
    server.fixture.answer("n");
    let mut out = Vec::new();
    let done = clean::offer_each(&server.host, &config, &state, &db, "moi doctor", &mut out);
    let text = String::from_utf8(out).unwrap();
    let asked = server.fixture.asked();
    assert_eq!(asked.len(), 2, "{asked:#?}");
    let first = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        first.starts_with("registry.example/old-tool:1 (250 MB)") && first.ends_with("Remove it? [y/N]"),
        "{first}"
    );
    // its date is local, with the zone's name
    assert!(first.contains("made 2025-06-15 15:06 UTC"), "{first}");
    assert_eq!(done.removed, ["registry.example/old-tool:1"], "{text}");
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    assert!(text.contains("Removed 1 left over"), "{text}");
    let changes = server.host.changes().since(0);
    let change = changes.iter().find(|c| c.what == "registry.example/old-tool:1").expect("the removal is a change");
    assert!(change.why.contains("`moi doctor`"), "{change:#?}");
    assert!(change.undo.as_deref().is_some_and(|u| u.starts_with("`moi undo ")), "{change:#?}");
    // asked again: the cache was kept, and the image is gone
    let again = clean::offer_each(&server.host, &config, &state, &db, "moi doctor", &mut Vec::new());
    assert!(again.removed.is_empty());
    assert_eq!(server.fixture.asked().len(), 2, "nothing more was asked");
    // `moi clean` shows the cache as the owner's own now
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    assert!(found.kept.iter().any(|k| k.contains("build cache")), "{:?}", found.kept);
}

/// 4M of QA pass 4: `moi init` ends with the same questions as `moi doctor`, one for each leftover,
/// and a yes there is said to be init's.
#[test]
fn init_asks_about_each_leftover_as_doctor_does() {
    let server = server::named("zero").open("clean-init-each");
    let _ = config(&server, "[server]\nname = \"box\"\n");
    let _ = state(&server);
    server.fixture.answer("y");
    server.fixture.answer("n");
    let mut out = Vec::new();
    let _ = cestmoi::cli::execute(&cestmoi::cli::parse(&["init", "cleanup"]).unwrap(), server.host.clone(), &mut out);
    let text = String::from_utf8(out).unwrap();
    let asked: Vec<String> =
        server.fixture.asked().iter().map(|a| a.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    assert!(
        asked.iter().any(|a| a.starts_with("registry.example/old-tool:1 (250 MB)") && a.ends_with("Remove it? [y/N]")),
        "{asked:#?}\n{text}"
    );
    assert!(!asked.iter().any(|a| a.contains("marked [x]")), "never the list of `moi clean`: {asked:#?}");
    // a change of init's run, with init's reason and an undo
    let said = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        said.contains(
            "registry.example/old-tool:1: left over, 250 MB → gone; because you said yes to removing it in `moi init`"
        ),
        "{text}"
    );
}

/// 4S of QA pass 4: one image already gone (removed between the list and the yes) made the whole
/// cleanup remove nothing. Now it is said to be gone already, and the rest goes.
#[test]
fn an_item_gone_before_the_yes_is_said_so_and_the_rest_is_removed() {
    let server = server::named("zero").open("clean-gone-already");
    // the engine no longer knows the old image: it answers its inspect and its removal with 404
    let image = format!("/images/sha256%3A{}", server::id("registry.example/old-tool:1"));
    std::fs::write(
        common::scratch_path("clean-gone-already-case").join("docker/fail"),
        format!("GET {image} 404 No such image\nDELETE {image} 404 No such image\n"),
    )
    .unwrap();
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    server.fixture.answer("y");
    let mut out = Vec::new();
    let (_, done) = clean::run(&server.host, &config, &state, &db, false, &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(done.failed.is_empty(), "{:?}\n{text}", done.failed);
    assert!(text.contains("registry.example/old-tool:1 is gone already: nothing to do"), "{text}");
    // the build cache, the other item, was removed, with its archive
    assert!(done.removed.iter().any(|r| r.contains("build cache")), "{:?}\n{text}", done.removed);
    let archive = done.archive.clone().expect(&text);
    // what puts it back is moi's own command, never one to type after sudo
    assert!(!text.contains("sudo tar"), "{text}");
    assert!(text.contains("`moi archive` lists it") && text.contains("`moi undo "), "{text}");
    assert!(server.host.exists(&archive));
}

#[test]
fn nothing_is_removed_when_the_archive_cannot_be_written() {
    let mut build = server::named("cron");
    build.unwritable("/var/lib/moi/archive");
    let server = build.open("clean-no-archive");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    server.fixture.answer("y");
    let mut out = Vec::new();
    let (_, done) = clean::run(&server.host, &config, &state, &db, false, &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(done.removed.is_empty(), "{text}");
    assert!(done.archive.is_none());
    assert!(server.host.exists(Path::new("/etc/cron.d/sync-photos")));
    assert!(server.host.exists(Path::new("/usr/local/bin/sync-photos.sh")));
    assert!(text.contains("Nothing was removed: moi keeps a copy of everything before it removes it, and the archive could not be written"), "{text}");
}

#[test]
fn data_is_not_offered_without_a_backup_in_this_run_and_needs_the_groups_name() {
    let server = server::named("stopped").open("clean-data");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    // no backup: a yes removes what is marked and the stopped container is not even asked about
    server.fixture.answer("y");
    let mut out = Vec::new();
    let (_, done) = clean::run(&server.host, &config, &state, &db, false, &mut out);
    let requests = server.fixture.docker_requests();
    assert!(
        !requests.iter().any(|r| r.starts_with("DELETE /containers/") || r.starts_with("DELETE /volumes/")),
        "{requests:?}"
    );
    assert!(!done.removed.iter().any(|r| r.contains("old-blog")), "{:?}", done.removed);
    // with one: a plain yes is still not enough for data
    server.fixture.answer("y");
    server.fixture.answer("y");
    let mut out = Vec::new();
    clean::run(&server.host, &config, &state, &db, true, &mut out);
    let requests = server.fixture.docker_requests();
    assert!(
        !requests.iter().any(|r| r.starts_with("DELETE /volumes/")),
        "{requests:?}\n{}",
        String::from_utf8_lossy(&out)
    );
}

#[test]
fn without_a_terminal_the_list_is_all_there_is() {
    let server = server::named("zero").open("clean-no-terminal");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let mut out = Vec::new();
    let (found, done) = clean::run(&server.host, &config, &state, &db, true, &mut out);
    assert!(!found.items.is_empty());
    assert!(done.removed.is_empty() && done.archive.is_none());
    let requests = server.fixture.docker_requests();
    assert!(!requests.iter().any(|r| r.starts_with("DELETE") || r.starts_with("POST")), "{requests:?}");
}

#[test]
fn the_weekly_cleanup_leaves_the_images_an_app_could_go_back_to() {
    let server = server::named("rollback").open("clean-weekly");
    let config = config(&server, "[server]\nname = \"box\"\n\n[clean]\nweekly = true\n");
    let (_, db) = state(&server);
    let engine = cestmoi::docker::Docker::new(Arc::clone(&server.host));
    let tidied = clean::tidy(&server.host, &engine, &config, &db);
    let requests = server.fixture.docker_requests();
    let deleted: Vec<&String> = requests.iter().filter(|r| r.starts_with("DELETE")).collect();
    // no deployer runs in this Swarm: it is the owner's own, and a finished task of it goes (moi 0.9.14)
    assert!(deleted.iter().any(|r| r.contains(&server::id("shop-x1.1.old"))), "{deleted:?}");
    assert!(deleted.iter().any(|r| r.contains(&server::id("<none>:<none>"))), "{deleted:?}");
    for kept in ["shop-x1:v41", "shop-x1:v40", "shop-x1:latest", "traefik:v3.3"] {
        assert!(!deleted.iter().any(|r| r.contains(&server::id(kept))), "{kept} was deleted: {deleted:?}");
    }
    assert!(requests.iter().any(|r| r.starts_with("POST /build/prune")), "{requests:?}");
    assert_eq!(clean::tidied(&db).unwrap().removed, tidied.removed);
}

/// moi 0.9.14, rule A: where a deployer runs in the Swarm (a task that mounts the Docker socket and a
/// folder of its own), a stopped task of another service is that deployer's, and moi never removes it
/// (L of QA pass 3); without one, the same task is the owner's and the weekly cleanup takes it.
#[test]
fn a_finished_task_is_left_to_a_deployer_that_runs_in_the_swarm() {
    let mut build = server::named("rollback");
    build.service(server::service("shipyard", "shipyard:1", 1));
    build.container(
        server::container("shipyard.1.ddd", "shipyard:1")
            .task_of("shipyard")
            .bind("/var/run/docker.sock", "/var/run/docker.sock")
            .bind("/srv/shipyard", "/srv/shipyard")
            .exposes(3000),
    );
    let server = build.open("clean-weekly-deployer");
    let config = config(&server, "[server]\nname = \"box\"\n\n[clean]\nweekly = true\n");
    let (state, db) = state(&server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    assert!(!found.items.iter().any(|i| i.what == "shop-x1.1.old"), "{:?}", found.items);
    assert!(
        found.never.iter().any(|(what, whose)| what == "the container shop-x1.1.old"
            && whose == "deployed in the Swarm by shipyard, which runs there with the Docker socket: left to it"),
        "{:?}",
        found.never
    );
    let engine = cestmoi::docker::Docker::new(Arc::clone(&server.host));
    clean::tidy(&server.host, &engine, &config, &db);
    let requests = server.fixture.docker_requests();
    let deleted: Vec<&String> = requests.iter().filter(|r| r.starts_with("DELETE")).collect();
    assert!(!deleted.iter().any(|r| r.contains(&server::id("shop-x1.1.old"))), "{deleted:?}");
    assert!(deleted.iter().any(|r| r.contains(&server::id("<none>:<none>"))), "{deleted:?}");
}

/// The screen reads what the jobs stored: the daemon's look at the network, the daily look at what is
/// left over, and what the weekly cleanup freed.
#[test]
fn the_screen_says_what_waits_and_what_the_weekly_cleanup_freed() {
    let mut build = server::named("recreated");
    build.build_cache(1500, false);
    let server = build.open("clean-screen");
    common::write_config(
        &server.fixture,
        "[server]\nname = \"box\"\n\n[network]\nshared = \"web\"\n\n[clean]\nweekly = true\n",
        None,
    );
    let loaded = config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let config = Arc::new(loaded.config.clone());
    let masker = loaded.masker.clone();
    let (state, db) = state(&server);
    assert!(clean::look(&server.host, &config, &state, &db).bytes >= clean::WORTH_SAYING);
    let mut daemon = cestmoi::daemon::Daemon::new(server.host.clone(), loaded).unwrap();
    // the plan holds the two jobs of this step
    let status = daemon.status();
    let names: Vec<String> =
        status["jobs"].as_array().unwrap().iter().map(|j| j["name"].as_str().unwrap().to_string()).collect();
    assert!(names.contains(&"network".to_string()) && names.contains(&"clean".to_string()), "{names:?}");
    daemon.tick().unwrap();
    let facts = cestmoi::screen::read(server.host.as_ref()).unwrap();
    let waiting: Vec<(&str, &str)> = facts.waiting.iter().map(|w| (w.what.as_str(), w.command.as_str())).collect();
    assert!(waiting.contains(&("1 web page off the shared network, see", "moi init network")), "{waiting:?}");
    assert!(waiting.contains(&("1.5 GB to free with", "moi clean")), "{waiting:?}");
    // the weekly cleanup ran: the screen says what it freed, and asks Docker nothing for that
    let engine = cestmoi::docker::Docker::new(Arc::clone(&server.host));
    clean::tidy(&server.host, &engine, &config, &db);
    let before = server.fixture.docker_requests().len();
    let facts = cestmoi::screen::gather(&server.host, &config, &state, &db, &masker);
    assert!(facts.lately.iter().any(|e| e.what.starts_with("weekly cleanup freed ")), "{:?}", facts.lately);
    assert_eq!(server.fixture.docker_requests().len(), before, "the screen asked Docker");
}

/// The server's own shell through devbox's gateway (`moi devbox up --host-shell`) leaves the owner's
/// Rex server running for them and a marked block in their `authorized_keys`: devbox's, so moi's, and
/// never offered.
#[test]
fn the_owners_rex_server_and_devboxs_key_block_are_never_offered() {
    let server = server::named(server::NAMED[0]).open("clean-host-shell");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let h = server.host.as_ref();
    let write = |path: &str, text: &str| {
        h.create_dir_all(Path::new(path).parent().unwrap(), 0o755).unwrap();
        h.write(Path::new(path), text.as_bytes(), 0o644).unwrap();
    };
    write("/etc/devbox/devbox.toml", "[hosts]\nssh = \"devbox.example.com\"\n\n[host_shell]\nuser = \"alex\"\n");
    write("/etc/devbox/host_authorized_keys", "ssh-ed25519 AAAAFAKEphonekey alex-phone\n");
    write(
        "/home/alex/.ssh/authorized_keys",
        "# >>> devbox host shell: the gateway's key; `devbox up --no-host-shell` takes it out\nfrom=\"127.0.0.1,::1\" ssh-ed25519 AAAAFAKEgateway devbox-gateway host shell\n# <<< devbox host shell\nssh-ed25519 AAAAFAKEowners alex@laptop\n",
    );
    write("/home/alex/.config/systemd/user/rex.service", "[Service]\nExecStart=/usr/bin/rex server\n");
    write("/home/alex/.config/systemd/user/rex.socket", "[Socket]\nListenStream=%t/rex.sock\n");
    write("/home/alex/.config/systemd/user/sockets.target.wants/rex.socket", "[Socket]\nListenStream=%t/rex.sock\n");
    write("/home/alex/.local/share/rex/sessions.json", "{}\n");
    write("/home/alex/.local/state/rex/server.log", "started\n");
    write("/var/lib/systemd/linger/alex", "");
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    for item in &found.items {
        let what = item.what.to_lowercase();
        for word in ["rex", "linger", "authorized_keys", "/home/alex", "host_authorized_keys"] {
            assert!(!what.contains(word), "{} is offered ({:?}), and {word} never is", item.what, item.class);
        }
    }
}

/// 5AB of QA pass 5: the image `moi verify` runs its `[[boot.reach]]` probes with is moi's: `docker run
/// --rm` pulls it again at every boot, so the cleanup never offers it, by its default name or another.
#[test]
fn the_image_moi_verify_probes_with_is_never_left_over() {
    let mut build = server::named("zero");
    build.image(server::image(&["busybox:latest"], 4, true));
    build.image(server::image(&["ghcr.io/someone/probe:2"], 5, true));
    build.image(server::image(&["alpine:3.20"], 7, true));
    let server = build.open("clean-own-images");
    let config = config(
        &server,
        "[server]\nname = \"box\"\n\n[boot]\nreach = [\n  { name = \"a\", network = \"n\", host = \"db\", port = 5432 },\n  { name = \"b\", network = \"n\", host = \"x\", port = 1, image = \"ghcr.io/someone/probe:2\" },\n]\n",
    );
    let (state, db) = state(&server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    for own in ["busybox:latest", "ghcr.io/someone/probe:2"] {
        assert!(!found.items.iter().any(|i| i.what == own), "{own}: {:?}", found.items);
        assert!(
            found
                .never
                .iter()
                .any(|(what, whose)| what == &format!("the image {own}")
                    && whose.starts_with("moi's: `moi verify` runs it")),
            "{own}: {:?}",
            found.never
        );
    }
    assert!(found.items.iter().any(|i| i.what == "alpine:3.20"), "an image nothing uses is offered: {:?}", found.items);
}

/// 5J of QA pass 5: directories no package's file list names, but which the system made, are never
/// offered: one a package's install script makes for a package called like it, one systemd keeps for
/// its DynamicUser= services, one a unit's StateDirectory= or a tmpfiles.d rule names, and a
/// program's own default. A directory nothing explains is still offered.
#[test]
fn directories_the_system_made_are_never_offered() {
    let mut build = server::named("zero");
    let old = "2025-01-01T00:00:00Z";
    for dir in [
        "/var/lib/cloud",
        "/opt/containerd",
        "/var/lib/private",
        "/var/lib/libuuid",
        "/var/lib/tpm",
        "/var/lib/tpm2-tss",
        "/var/lib/python",
        "/var/lib/oldapp",
    ] {
        build.dir(dir).file(&format!("{dir}/x"), "x").changed(&format!("{dir}/x"), old).changed(dir, old);
    }
    build.owned("cloud-init", "/usr/bin/cloud-init", "");
    build.owned("containerd.io", "/usr/bin/containerd", "");
    build.owned("libuuid1", "/usr/lib/libuuid.so.1", "");
    build.owned("python3-minimal", "/usr/bin/python3", "");
    build.owned("tpm-udev", "/usr/lib/tmpfiles.d/tpm-udev.conf", "d /var/lib/tpm 0755 tss tss -\n");
    build.owned("tpm2-abrmd", "/usr/lib/systemd/system/tpm2-abrmd.service", "[Service]\nStateDirectory=tpm2-tss\n");
    let server = build.open("clean-system-made");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    let offered: Vec<&str> =
        found.items.iter().filter(|i| i.group == "directories nothing owns").map(|i| i.what.as_str()).collect();
    assert_eq!(offered, ["/var/lib/oldapp"], "{:?}", found.never);
    for (dir, why) in [
        ("/var/lib/cloud", "the package cloud-init, installed, is called like it"),
        ("/opt/containerd", "containerd, installed, makes it for itself"),
        ("/var/lib/private", "systemd keeps the directories of its DynamicUser= services in it"),
        ("/var/lib/libuuid", "the package libuuid1, installed, is called like it"),
        ("/var/lib/tpm", "a tmpfiles.d rule makes it"),
        ("/var/lib/tpm2-tss", "the unit tpm2-abrmd.service makes it"),
        ("/var/lib/python", "the package python3-minimal, installed, is called like it"),
    ] {
        assert!(
            found.never.iter().any(|(what, whose)| what == dir && *whose == format!("the system's: {why}")),
            "{dir}: {:?}",
            found.never
        );
    }
}

/// 5I of QA pass 5: the screen's "to free with moi clean" is what the last look found, and the audit's
/// look is one: after it, the screen and the audit's line say the same, however old the daily look was.
#[test]
fn the_screen_and_the_audit_count_the_same_cleanup() {
    let mut build = server::named("recreated");
    build.build_cache(1500, false);
    let server = build.open("clean-screen-audit");
    common::write_config(&server.fixture, "[server]\nname = \"box\"\n", None);
    let loaded = config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let config = Arc::new(loaded.config.clone());
    let (state, db) = state(&server);
    // a daily look of before, which found nothing
    clean::keep_standing(server.host.as_ref(), &db, &clean::Survey::default());
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    cestmoi::snapshot::capture(&server.host, &config, &state, &db, &loaded.masker).unwrap();
    let audit = cestmoi::audit::run(&server.host, &config, &state, &loaded.masker).unwrap();
    let said = audit
        .findings(cestmoi::audit::Level::Review)
        .into_iter()
        .find(|(id, _)| *id == "leftovers")
        .map(|(_, t)| t.to_string());
    let words = cestmoi::audit::human(found.marked_bytes());
    assert!(said.as_deref().is_some_and(|s| s.contains(&format!("would free {words}"))), "{said:?}");
    assert_eq!(clean::standing(&db).map(|s| s.bytes), Some(found.marked_bytes()));
}

/// One thing of a kind the cleanup can offer: what makes it, the server that has it, and the word its
/// item would be offered under.
struct Case {
    whose: &'static str,
    build: fn(&mut server::Build),
    word: &'static str,
    /// What moi.toml says besides the server's name.
    toml: &'static str,
}

/// Where nothing of a kind can be made by one of moi, devbox or the system, why not.
enum Made {
    Case(Case),
    /// Why not, which the table says so that a reader can disagree.
    #[allow(dead_code)]
    None(&'static str),
}

/// What moi, devbox and the system make of a kind, and one thing of it that is nobody's.
struct Kind {
    kind: &'static str,
    made: [Made; 3],
    nobodys: Option<Case>,
}

const DEVBOX_TOML: &str = "/etc/devbox/devbox.toml";
const OLD: &str = "2025-01-01T00:00:00Z";

fn devbox_is_here(b: &mut server::Build) {
    b.file(DEVBOX_TOML, "[hosts]\nssh = \"devbox.example.com\"\n");
}

/// A directory of one file, unchanged since long ago: quiet, so only whose it is keeps it.
fn quiet_dir(b: &mut server::Build, dir: &str) {
    let file = format!("{dir}/x");
    b.dir(dir).file(&file, "x").changed(&file, OLD).changed(dir, OLD);
}

fn unneeded(b: &mut server::Build, packages: &[&str]) {
    let text: String = packages.iter().map(|p| format!("Remv {p} [1.0-1]\n")).collect();
    b.command("apt-get -s -q autoremove", &text);
}

fn stopped_vm(b: &mut server::Build, name: &str) {
    b.command("incus list --format json", &format!("[{{\"name\":\"{name}\",\"status\":\"Stopped\"}}]"));
}

/// Every kind of item the cleanup makes, by the first word of its id (`cron:…`), with its cases: what
/// moi, devbox and the system make of it, and a thing of it that is nobody's, which is offered, so that
/// each case is known to reach the cleanup's look. A new kind without its cases fails
/// [`nothing_moi_devbox_or_the_system_made_is_ever_offered`].
fn kinds() -> Vec<Kind> {
    use Made::{Case as C, None as N};
    let case = |whose, build, word| C(Case { whose, build, word, toml: "" });
    let nobodys = |build, word| Some(Case { whose: "nobody's", build, word, toml: "" });
    let trimmed = "it is trimmed, never removed, and what writes it keeps working";
    vec![
        Kind {
            kind: "cron",
            made: [
                case(
                    "moi's",
                    |b| {
                        b.file("/etc/cron.d/moi-tidy", "# Written by moi\n0 3 * * * root /usr/local/bin/moi-tidy\n");
                    },
                    "/etc/cron.d/moi-tidy",
                ),
                case(
                    "devbox's",
                    |b| {
                        devbox_is_here(b);
                        b.file("/etc/cron.d/devbox-tidy", "0 3 * * * root /usr/local/bin/devbox-tidy\n");
                    },
                    "/etc/cron.d/devbox-tidy",
                ),
                case(
                    "the system's: a package's",
                    |b| {
                        b.owned(
                            "sysstat",
                            "/etc/cron.d/sysstat",
                            "5-55/10 * * * * root /usr/lib/sysstat/debian-sa1 1 1\n",
                        );
                    },
                    "/etc/cron.d/sysstat",
                ),
            ],
            nobodys: nobodys(
                |b| {
                    b.file("/etc/cron.d/old-job", "0 4 * * * root /usr/local/bin/gone.sh\n");
                },
                "/etc/cron.d/old-job",
            ),
        },
        Kind {
            kind: "unit",
            made: [
                case(
                    "moi's",
                    |b| {
                        b.file(
                            "/etc/systemd/system/moi-metrics-agent.service",
                            &format!(
                                "# Written by moi (`moi init`, the group Beszel); it goes when Beszel is turned off there.\n{}",
                                server::unit("Metrics", "simple", "/opt/gone/agent")
                            ),
                        );
                    },
                    "moi-metrics-agent",
                ),
                case(
                    "devbox's",
                    |b| {
                        devbox_is_here(b);
                        b.file(
                            "/etc/systemd/system/devbox-gateway.service",
                            &server::unit("Gateway", "simple", "/opt/gone/gateway"),
                        );
                    },
                    "devbox-gateway",
                ),
                case(
                    "the system's: a package's",
                    |b| {
                        b.owned(
                            "openssh-server",
                            "/etc/systemd/system/sshd-keygen.service",
                            &server::unit("Keys", "oneshot", "/opt/gone/keygen"),
                        );
                    },
                    "sshd-keygen",
                ),
            ],
            nobodys: nobodys(
                |b| {
                    b.file("/etc/systemd/system/old.service", &server::unit("Old", "simple", "/opt/gone/run"));
                },
                "old.service",
            ),
        },
        Kind {
            kind: "packages",
            made: [
                // what moi runs, which apt installed only for another package that is gone
                case("moi's", |b| unneeded(b, &["restic", "libold1"]), "restic"),
                case(
                    "devbox's",
                    |b| {
                        devbox_is_here(b);
                        unneeded(b, &["incus", "libold1"]);
                    },
                    "incus",
                ),
                N(
                    "the system's: the package manager's own list of what nothing needs leaves out what the system needs",
                ),
            ],
            nobodys: nobodys(|b| unneeded(b, &["libold1"]), "libold1"),
        },
        Kind { kind: "log", made: [N(trimmed), N(trimmed), N(trimmed)], nobodys: None },
        Kind { kind: "journal", made: [N(trimmed), N(trimmed), N(trimmed)], nobodys: None },
        Kind { kind: "build-cache", made: [N(trimmed), N(trimmed), N(trimmed)], nobodys: None },
        Kind {
            kind: "dir",
            made: [
                // moi's stacks, with their data beside their compose.yaml, while none of their
                // containers is there (Docker was reinstalled, or they are down)
                case(
                    "moi's",
                    |b| {
                        quiet_dir(b, "/opt/services");
                        let compose = format!("{}services: {{}}\n", cestmoi::monitors::install::BY_MOI);
                        b.file("/opt/services/uptime-kuma/compose.yaml", &compose);
                        b.changed("/opt/services/uptime-kuma/compose.yaml", OLD);
                    },
                    "/opt/services",
                ),
                case(
                    "devbox's",
                    |b| {
                        devbox_is_here(b);
                        quiet_dir(b, "/var/lib/devbox");
                    },
                    "/var/lib/devbox",
                ),
                case(
                    "the system's: a unit's StateDirectory=",
                    |b| {
                        quiet_dir(b, "/var/lib/tpm2-tss");
                        b.owned(
                            "tpm2-abrmd",
                            "/usr/lib/systemd/system/tpm2-abrmd.service",
                            "[Service]\nStateDirectory=tpm2-tss\n",
                        );
                    },
                    "/var/lib/tpm2-tss",
                ),
            ],
            nobodys: nobodys(|b| quiet_dir(b, "/var/lib/oldapp"), "/var/lib/oldapp"),
        },
        Kind {
            kind: "vm",
            made: [
                N("moi makes no virtual machine but devbox's"),
                case("devbox's", |b| stopped_vm(b, "devbox"), "devbox"),
                N("the system makes no virtual machine"),
            ],
            nobodys: nobodys(|b| stopped_vm(b, "old-vm"), "old-vm"),
        },
        Kind {
            kind: "image",
            made: [
                C(Case {
                    whose: "moi's: what `moi verify` probes with",
                    build: |b| {
                        b.image(server::image(&["busybox:latest"], 4, true));
                    },
                    word: "busybox:latest",
                    toml: "\n[boot]\nreach = [{ name = \"db\", network = \"n\", host = \"db\", port = 5432 }]\n",
                }),
                N("devbox runs no Docker image on this host: its VM is Incus's"),
                N("the system makes no Docker image"),
            ],
            nobodys: nobodys(
                |b| {
                    b.image(server::image(&["alpine:3.20"], 7, true));
                },
                "alpine:3.20",
            ),
        },
        Kind {
            kind: "network",
            made: [
                case(
                    "moi's: the shared network",
                    |b| {
                        let mut network = server::network("homelab", "bridge");
                        network["Labels"][cestmoi::network::MARK] = "1".into();
                        b.network(network);
                    },
                    "homelab",
                ),
                N("devbox's gateway is on moi's shared network, and makes none of its own"),
                case(
                    "the system's: Docker's own",
                    |b| {
                        b.network(server::network("docker_gwbridge", "bridge"));
                    },
                    "docker_gwbridge",
                ),
            ],
            nobodys: nobodys(
                |b| {
                    b.network(server::network("old-net", "bridge"));
                },
                "old-net",
            ),
        },
        Kind {
            kind: "volume",
            made: [
                N("moi's stacks keep their data in directories beside their compose.yaml, never in a volume"),
                N("devbox keeps nothing in a Docker volume"),
                N("the system makes no Docker volume"),
            ],
            nobodys: nobodys(
                |b| {
                    b.volume(server::volume("old-data"), 10);
                },
                "old-data",
            ),
        },
        Kind {
            kind: "stopped",
            made: [
                case(
                    "moi's: a container of one of its stacks",
                    |b| {
                        b.container(
                            server::container("uptime-kuma", "louislam/uptime-kuma:2")
                                .compose("uptime-kuma", "uptime-kuma")
                                .stopped("2026-01-01T00:00:00Z"),
                        );
                    },
                    "uptime-kuma",
                ),
                N("devbox runs no container on this host"),
                N("the system makes no container"),
            ],
            nobodys: nobodys(
                |b| {
                    b.container(server::container("old-app", "alpine:3.20").stopped("2026-01-01T00:00:00Z"));
                },
                "old-app",
            ),
        },
        Kind {
            kind: "task",
            made: [
                N("moi runs nothing in the Swarm"),
                N("devbox runs nothing in the Swarm"),
                N("the system runs nothing in the Swarm"),
            ],
            nobodys: nobodys(
                |b| {
                    b.container(
                        server::container("batch.1.aaa", "alpine:3.20")
                            .task_of("batch")
                            .stopped("2026-01-01T00:00:00Z"),
                    );
                },
                "batch.1.aaa",
            ),
        },
        Kind {
            kind: "replaced",
            made: [
                N("what moi replaces is the owner's, and is offered as that: moi does its job now"),
                N("devbox's containers are none on this host"),
                N("the system's containers are none"),
            ],
            nobodys: None,
        },
    ]
}

/// The kinds of item the cleanup's code makes: the first word of the id of each `Item::new(…)`.
fn kinds_in_source() -> std::collections::BTreeSet<String> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![dir.join("clean.rs")];
    for entry in std::fs::read_dir(dir.join("clean")).unwrap() {
        files.push(entry.unwrap().path());
    }
    let mut out = std::collections::BTreeSet::new();
    for file in files {
        let text = std::fs::read_to_string(&file).unwrap();
        for (at, call) in text.match_indices("Item::new(") {
            let rest = text[at + call.len()..].trim_start();
            let kind = if let Some(rest) = rest.strip_prefix("format!(\"") {
                rest.split([':', '"']).next()
            } else if let Some(rest) = rest.strip_prefix('"') {
                rest.split('"').next()
            } else if rest.starts_with("id") {
                // `Item::new(id, …)`, the constructor's own signature
                continue;
            } else {
                panic!(
                    "{}: an Item::new whose id this test cannot read: {}",
                    file.display(),
                    &rest[..40.min(rest.len())]
                );
            };
            out.insert(kind.unwrap().to_string());
        }
    }
    out
}

/// Sweep 6 of QA pass 5: nothing moi, devbox or the system made is ever left over. Every kind of thing
/// `moi clean` can offer, which `moi doctor` and `moi init` ask about from the same look, has its cases
/// in [`kinds`]: each thing moi, devbox or the system makes of it is never offered, and a thing of it
/// that is nobody's is, so that the case is known to be looked at. A kind the code makes and the table
/// does not name fails here.
#[test]
fn nothing_moi_devbox_or_the_system_made_is_ever_offered() {
    let table = kinds();
    let named: std::collections::BTreeSet<String> = table.iter().map(|k| k.kind.to_string()).collect();
    assert_eq!(kinds_in_source(), named, "every kind of item the cleanup makes has its cases here, and only those");
    let mut faults = Vec::new();
    for kind in &table {
        let cases = kind.made.iter().filter_map(|m| match m {
            Made::Case(case) => Some((case, false)),
            Made::None(_) => None,
        });
        for (n, (case, offered)) in cases.chain(kind.nobodys.iter().map(|c| (c, true))).enumerate() {
            let mut build = server::Build::debian();
            (case.build)(&mut build);
            let server = build.open(&format!("clean-sweep6-{}-{n}", kind.kind));
            let config = config(&server, &format!("[server]\nname = \"box\"\n{}", case.toml));
            let (state, db) = state(&server);
            let found = clean::survey(&server.host, &config, &state, Some(&db));
            let hit = found.items.iter().any(|i| {
                i.id.starts_with(kind.kind)
                    && (i.what.contains(case.word) || i.note.split_whitespace().any(|w| w == case.word))
            });
            if hit != offered {
                faults.push(format!(
                    "{} ({}): {} {}; never: {:?}",
                    kind.kind,
                    case.whose,
                    case.word,
                    if offered { "is not offered" } else { "is offered" },
                    found.never
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}
