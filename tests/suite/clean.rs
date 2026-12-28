//! The cleanup (ARCHITECTURE.md § Cleanup): what is offered on each of the servers a test makes, what
//! never is, and that nothing is removed before its archive was written and read back.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::clean::{self, Class, Goes};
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
    let mut text = found.list(server.host.as_ref(), &config, &state, &db);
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
    // one yes for what goes by itself; then the job that still works is asked about, and goes after a yes
    for _ in 0..6 {
        server.fixture.answer("y");
    }
    let mut out = Vec::new();
    let (_, done) =
        clean::run(&server.host, &config, &state, &db, &mut || panic!("no backup: nothing here is data"), &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    // the job and the script only it starts are gone, and both are in the archive its change names
    assert!(!server.host.exists(Path::new("/etc/cron.d/sync-photos")), "{text}");
    assert!(!server.host.exists(Path::new("/usr/local/bin/sync-photos.sh")));
    let changes = server.host.changes().since(0);
    let job = changes.iter().find(|c| c.what.contains("sync-photos")).expect("the job's removal is recorded");
    let archive = std::path::PathBuf::from(job.copy.clone().expect("its change names the archive"));
    assert!(server.host.metadata(&archive).unwrap().size > 0);
    let listing = common::tar_names(&server.host.read(&archive).unwrap());
    assert!(listing.iter().any(|n| n.ends_with("etc/cron.d/sync-photos")), "{listing:?}");
    assert!(listing.iter().any(|n| n.ends_with("usr/local/bin/sync-photos.sh")), "{listing:?}");
    // what a package owns stays, and so does the script two jobs share once both jobs are gone with it
    assert!(server.host.exists(Path::new("/etc/cron.d/sysstat")));
    // each removal is a change with how to put it back, and nothing asked for anything typed
    assert!(job.undo.as_deref().is_some_and(|u| u.starts_with("`moi undo ")), "{changes:#?}");
    let asked = server.fixture.asked().join("\n");
    assert!(!asked.contains("Type ") && !asked.contains("[x]"), "{asked}");
}

/// A service that ran and started at boot does both again once its removal is taken back.
#[test]
fn the_way_back_of_a_service_starts_it_again() {
    let server = server::named("service").open("clean-unit-back");
    for path in ["/etc/systemd/system/doorbell.service", "/opt/doorbell/listen"] {
        let text = server.host.read(Path::new(path)).unwrap();
        server.host.write(Path::new(path), &text, 0o755).unwrap();
    }
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    clean::remove_one(&server.host, &config, &state, &db, "doorbell.service", &mut Vec::new()).unwrap();
    let changes = server.host.changes().since(0);
    let undo = changes.iter().find(|c| c.what.contains("doorbell.service")).unwrap().undo.clone().unwrap();
    assert!(undo.contains("puts back what") && undo.contains("starts doorbell.service"), "{undo}");
    assert!(undo.contains("enables"), "{undo}");
}

/// One question for each thing that is nobody's and still works, the first time it is found: a yes
/// archives and removes it as a change with its undo, a no keeps it as the user's, and neither is
/// asked again. What goes by itself is never asked about.
#[test]
fn what_still_works_is_asked_about_once_and_both_answers_are_remembered() {
    let open = |test: &str| {
        let server = server::named("cron").open(test);
        for path in ["/etc/cron.d/sync-photos", "/usr/local/bin/sync-photos.sh"] {
            let text = server.host.read(Path::new(path)).unwrap();
            server.host.write(Path::new(path), &text, 0o755).unwrap();
        }
        server
    };
    // a yes
    let server = open("clean-offer-each");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    let asked_about: Vec<&str> =
        found.items.iter().filter(|i| i.goes == Goes::Asked).map(|i| i.what.as_str()).collect();
    assert_eq!(asked_about, ["cron job /etc/cron.d/sync-photos"], "{:#?}", found.items);
    server.fixture.answer("y");
    let mut out = Vec::new();
    let done = clean::offer_each(&server.host, &config, &state, &db, "moi doctor", &mut out);
    let text = String::from_utf8(out).unwrap();
    let asked = server.fixture.asked();
    assert_eq!(asked.len(), 1, "what goes by itself is not asked about: {asked:#?}");
    let first = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        first.starts_with("cron job /etc/cron.d/sync-photos (93 B)") && first.ends_with("Remove it? [y/N]"),
        "{first}"
    );
    assert!(first.contains("it still works") && first.contains("where it stays 2 weeks"), "{first}");
    assert_eq!(done.removed, ["cron job /etc/cron.d/sync-photos"], "{text}");
    assert!(done.failed.is_empty(), "{:?}", done.failed);
    let changes = server.host.changes().since(0);
    let change = changes.iter().find(|c| c.what.contains("sync-photos")).expect("the removal is a change");
    assert!(change.why.contains("`moi doctor`"), "{change:#?}");
    assert!(change.undo.as_deref().is_some_and(|u| u.starts_with("`moi undo ")), "{change:#?}");
    let again = clean::offer_each(&server.host, &config, &state, &db, "moi doctor", &mut Vec::new());
    assert!(again.removed.is_empty());
    assert_eq!(server.fixture.asked().len(), 1, "nothing more was asked");

    // a no: it is the user's, never asked about again, and the daily cleanup leaves it
    let server = open("clean-offer-each-no");
    let (state, db) = self::state(&server);
    server.fixture.answer("n");
    let done = clean::offer_each(&server.host, &config, &state, &db, "moi doctor", &mut Vec::new());
    assert!(done.removed.is_empty());
    server.fixture.answer("y");
    clean::offer_each(&server.host, &config, &state, &db, "moi doctor", &mut Vec::new());
    assert_eq!(server.fixture.asked().len(), 1, "nothing more was asked");
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    assert!(found.kept.iter().any(|k| k.contains("sync-photos")), "{:?}", found.kept);
    let daily = clean::daily(&server.host, &config, &Paths::new("/etc/moi/moi.toml".into(), None), &state, &db);
    assert!(daily.skipped.is_empty(), "{daily:?}");
    assert!(server.host.exists(Path::new("/etc/cron.d/sync-photos")));
    // the no is a change too: it is the user's from then on, until it is taken back
    let changes = server.host.changes().since(0);
    let kept: Vec<_> = changes.iter().filter(|c| c.what.contains("sync-photos")).collect();
    assert!(kept.len() == 1 && kept[0].undo.as_deref().unwrap().starts_with("`moi undo "), "{kept:?}");
}

/// `moi init` ends with the same question as `moi doctor`, for what still works only: what goes by
/// itself is not asked about there.
#[test]
fn init_asks_only_about_what_still_works() {
    let server = server::named("cron").open("clean-init-each");
    for path in ["/etc/cron.d/sync-photos", "/usr/local/bin/sync-photos.sh"] {
        let text = server.host.read(Path::new(path)).unwrap();
        server.host.write(Path::new(path), &text, 0o755).unwrap();
    }
    let _ = config(&server, "[server]\nname = \"box\"\n");
    let _ = state(&server);
    server.fixture.answer("y");
    let mut out = Vec::new();
    let _ = cestmoi::cli::execute(&cestmoi::cli::parse(&["init", "cleanup"]).unwrap(), server.host.clone(), &mut out);
    let text = String::from_utf8(out).unwrap();
    let asked: Vec<String> =
        server.fixture.asked().iter().map(|a| a.split_whitespace().collect::<Vec<_>>().join(" ")).collect();
    assert!(
        asked.iter().any(|a| a.starts_with("cron job /etc/cron.d/sync-photos") && a.ends_with("Remove it? [y/N]")),
        "{asked:#?}\n{text}"
    );
    assert!(
        !asked.iter().any(|a| a.contains("/etc/cron.d/report")),
        "what goes by itself is not asked about: {asked:#?}"
    );
    let said = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(said.contains("you said yes to removing it in `moi init`"), "{text}");
}

/// One image already gone (removed between the list and the yes) is said to be gone already, and the rest
/// goes.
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
    let (_, done) =
        clean::run(&server.host, &config, &state, &db, &mut || panic!("no backup: nothing here is data"), &mut out);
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
    let (_, done) =
        clean::run(&server.host, &config, &state, &db, &mut || panic!("no backup: nothing here is data"), &mut out);
    let text = String::from_utf8(out).unwrap();
    assert!(done.removed.is_empty(), "{text}");
    assert!(done.archive.is_none());
    assert!(server.host.exists(Path::new("/etc/cron.d/sync-photos")));
    assert!(server.host.exists(Path::new("/usr/local/bin/sync-photos.sh")));
    assert!(text.contains("Nothing was removed: moi keeps a copy of everything before it removes it, and the archive could not be written"), "{text}");
}

/// Data goes only once an off-site backup holds it: where none is set up, a yes removes nothing of
/// it, takes no backup, and says why it stays.
#[test]
fn data_stays_where_no_off_site_backup_can_hold_it() {
    let server = server::named("stopped").open("clean-data");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    server.fixture.answer("y");
    let mut out = Vec::new();
    let (_, done) = clean::run(&server.host, &config, &state, &db, &mut || panic!("no backup can hold it"), &mut out);
    let text = String::from_utf8(out).unwrap();
    let requests = server.fixture.docker_requests();
    assert!(
        !requests.iter().any(|r| r.starts_with("DELETE /containers/") || r.starts_with("DELETE /volumes/")),
        "{requests:?}"
    );
    assert!(done.removed.is_empty(), "{:?}", done.removed);
    assert!(text.contains("stays: old-blog (no off-site backup is set up to hold it (`moi init backup`))"), "{text}");
    assert!(text.contains("stays: scratch-data ("), "{text}");
    // the daily cleanup leaves them too, and counts them as waiting
    let daily = clean::daily(&server.host, &config, &Paths::new("/etc/moi/moi.toml".into(), None), &state, &db);
    assert_eq!((daily.removed, daily.waiting), (0, 2), "{daily:?}");
    let requests = server.fixture.docker_requests();
    assert!(!requests.iter().any(|r| r.starts_with("DELETE")), "{requests:?}");
}

/// What a stopped container holds is not a directory the backup could take: before it may go, moi
/// exports it next to its description into the state directory, the next upload takes that along,
/// and its way back imports it from there.
#[test]
fn a_stopped_container_is_exported_for_the_backup_that_must_hold_it() {
    let server = server::named("stopped").free(20).open("clean-container-export");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    let item = found.items.iter().find(|i| i.what == "old-blog").expect("the stopped container is left over");
    assert_eq!(item.goes, Goes::AfterBackup);
    let place = "/var/lib/moi/held/container-old-blog";
    let host = server.host.clone();
    server.fixture.on_command(
        "docker export...",
        Arc::new(move || {
            host.write(Path::new(&format!("{place}/files.tar")), b"FAKE tar of its files", 0o600).unwrap()
        }),
    );
    server.fixture.add_command("docker export...", 0, "");
    clean::held::want(&server.host, &state, &db, item).unwrap();
    let ran = server.fixture.commands_run();
    assert!(
        ran.iter().any(|c| c.starts_with(&format!("docker export -o {place}/files.tar "))),
        "the container's files are exported: {ran:#?}"
    );
    let described = server.host.read_to_string(Path::new(&format!("{place}/container.json"))).unwrap();
    assert!(described.contains("ghost:5"), "how it was made is kept with it: {described}");
    assert_eq!(clean::held::extras(server.host.as_ref(), &config, &db), [place], "the next upload takes it along");
    // asked again, nothing is exported twice
    clean::held::want(&server.host, &state, &db, item).unwrap();
    assert_eq!(server.fixture.commands_run().iter().filter(|c| c.starts_with("docker export")).count(), 1);
    // its way back, worked out while it is still there
    let back = clean::held::way_back(&state, item).map(cestmoi::undo::command).expect("a way back");
    assert!(back.starts_with("`moi undo ") && back.contains("old-blog"), "{back}");
}

#[test]
fn without_a_terminal_the_list_is_all_there_is() {
    let server = server::named("zero").open("clean-no-terminal");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let mut out = Vec::new();
    let (found, done) = clean::run(&server.host, &config, &state, &db, &mut || panic!("nobody to ask"), &mut out);
    assert!(!found.items.is_empty());
    assert!(done.removed.is_empty() && done.archive.is_none());
    let requests = server.fixture.docker_requests();
    assert!(!requests.iter().any(|r| r.starts_with("DELETE") || r.starts_with("POST")), "{requests:?}");
}

#[test]
fn the_daily_cleanup_leaves_the_images_an_app_could_go_back_to() {
    let server = server::named("rollback").open("clean-weekly");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let daily = clean::daily(&server.host, &config, &Paths::new("/etc/moi/moi.toml".into(), None), &state, &db);
    assert!(daily.problems.is_empty(), "{daily:?}");
    let requests = server.fixture.docker_requests();
    let deleted: Vec<&String> = requests.iter().filter(|r| r.starts_with("DELETE")).collect();
    // no deployer runs in this Swarm: it is the user's own, and a finished task of it goes
    assert!(deleted.iter().any(|r| r.contains(&server::id("shop-x1.1.old"))), "{deleted:?}");
    assert!(deleted.iter().any(|r| r.contains(&server::id("<none>:<none>"))), "{deleted:?}");
    for kept in ["shop-x1:v41", "shop-x1:v40", "shop-x1:latest", "traefik:v3.3"] {
        assert!(!deleted.iter().any(|r| r.contains(&server::id(kept))), "{kept} was deleted: {deleted:?}");
    }
    assert!(requests.iter().any(|r| r.starts_with("POST /build/prune")), "{requests:?}");
    assert_eq!(clean::last_daily(&db).unwrap().removed, daily.removed);
    // what a build or a pull makes again has no archive to come back from, and says so
    let changes = server.host.changes().since(0);
    let image = changes.iter().find(|c| c.what.contains("untagged")).expect("the image's removal is a change");
    assert_eq!(image.undo.as_deref(), Some("none needed: a pull or a build makes it again"), "{image:#?}");
}

/// Where a deployer runs in the Swarm (a task that mounts the Docker socket and a folder of its own), a
/// stopped task of another service is that deployer's, and moi never removes it; without one, the same
/// task is the user's and the weekly cleanup takes it.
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
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    assert!(!found.items.iter().any(|i| i.what == "shop-x1.1.old"), "{:?}", found.items);
    assert!(
        found.never.iter().any(|(what, whose)| what == "the container shop-x1.1.old"
            && whose == "deployed in the Swarm by shipyard, which runs there with the Docker socket: left to it"),
        "{:?}",
        found.never
    );
    clean::daily(&server.host, &config, &Paths::new("/etc/moi/moi.toml".into(), None), &state, &db);
    let requests = server.fixture.docker_requests();
    let deleted: Vec<&String> = requests.iter().filter(|r| r.starts_with("DELETE")).collect();
    assert!(!deleted.iter().any(|r| r.contains(&server::id("shop-x1.1.old"))), "{deleted:?}");
    assert!(deleted.iter().any(|r| r.contains(&server::id("<none>:<none>"))), "{deleted:?}");
}

/// The screen reads what the jobs stored: the daemon's look at the network, and what the cleanup of
/// the daily job removed, or why it did not run.
#[test]
fn the_screen_says_what_the_daily_cleanup_removed_or_why_it_did_not_run() {
    let mut build = server::named("recreated");
    build.build_cache(1500, false);
    let server = build.open("clean-screen");
    common::write_config(&server.fixture, "[server]\nname = \"box\"\n\n[network]\nshared = \"web\"\n", None);
    let loaded = config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap();
    let config = Arc::new(loaded.config.clone());
    let masker = loaded.masker.clone();
    let paths = loaded.paths.clone();
    let (state, db) = state(&server);
    let mut daemon = cestmoi::daemon::Daemon::new(server.host.clone(), loaded).unwrap();
    // no job of its own: the cleanup is the daily job's
    let status = daemon.status();
    let names: Vec<String> =
        status["jobs"].as_array().unwrap().iter().map(|j| j["name"].as_str().unwrap().to_string()).collect();
    assert!(names.contains(&"network".to_string()) && !names.contains(&"clean".to_string()), "{names:?}");
    daemon.tick().unwrap();
    let facts = cestmoi::screen::read(server.host.as_ref()).unwrap();
    let waiting: Vec<(&str, &str)> = facts.waiting.iter().map(|w| (w.what.as_str(), w.command.as_str())).collect();
    assert!(waiting.contains(&("1 web page off the shared network, see", "moi init network")), "{waiting:?}");
    assert!(!waiting.iter().any(|(_, command)| *command == "moi clean"), "nothing waits for a cleanup: {waiting:?}");
    // the cleanup ran: the screen says what it removed, and asks Docker nothing for that
    let daily = clean::daily(&server.host, &config, &paths, &state, &db);
    assert!(daily.removed > 0, "{daily:?}");
    let before = server.fixture.docker_requests().len();
    let facts = cestmoi::screen::gather(&server.host, &config, &state, &db, &masker);
    assert!(
        facts
            .lately
            .iter()
            .any(|e| e.what.starts_with("cleaned up: ") && e.what.ends_with("`moi log clean` lists them")),
        "{:?}",
        facts.lately
    );
    assert_eq!(server.fixture.docker_requests().len(), before, "the screen asked Docker");
    // a night whose backup failed: the cleanup skips, and the screen says why
    common::write_config(&server.fixture, "[server]\nname = \"box\"\n\n[backup]\nlocal_dir = \"/srv/backups\"\n", None);
    let with_backup =
        Arc::new(config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config);
    db.conn()
        .execute(
            "INSERT INTO backup_runs (at, status, bytes, duration_s, message) VALUES (?1, 'failed', 0, 1, 'restic backup failed (1)')",
            [cestmoi::host::unix_seconds(server.host.now())],
        )
        .unwrap();
    let skipped = clean::daily(&server.host, &with_backup, &paths, &state, &db);
    assert_eq!(skipped.skipped, "the last backup failed (restic backup failed (1))");
    assert_eq!(skipped.removed, 0);
    let facts = cestmoi::screen::gather(&server.host, &with_backup, &state, &db, &masker);
    assert!(
        facts.lately.iter().any(|e| e.what.starts_with("the cleanup did not run: the last backup failed")),
        "{:?}",
        facts.lately
    );
}

/// The image `moi verify` runs its `[[boot.reach]]` probes with is moi's: `docker run --rm` pulls it
/// again at every boot, so the cleanup never offers it, by its default name or another.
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

/// Directories no package's file list names, but which the system made, are never offered: one a
/// package's install script makes for a package called like it, one systemd keeps for its DynamicUser=
/// services, one a unit's StateDirectory= or a tmpfiles.d rule names, and a program's own default. A
/// directory nothing explains is still offered.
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

/// What the look for directories nothing owns found, and the list as `moi clean` prints it.
fn directories(server: &Server, toml: &str) -> (Vec<String>, clean::Survey, String) {
    let config = config(server, &format!("[server]\nname = \"box\"\n{toml}"));
    let (state, db) = state(server);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    let text = found.list(server.host.as_ref(), &config, &state, &db);
    let dirs = found.items.iter().filter(|i| i.group == "directories nothing owns").map(|i| i.what.clone()).collect();
    (dirs, found, text)
}

/// A server whose apps are in `/opt/services/monitoring`: one a path of the backup, one a
/// container's mount.
fn monitoring() -> server::Build {
    let mut build = server::named("zero");
    quiet_dir(&mut build, "/opt/services/monitoring/glances");
    quiet_dir(&mut build, "/opt/services/monitoring/uptime-kuma/data");
    build.container(
        server::container("uptime-kuma", "louislam/uptime-kuma:2")
            .bind("/opt/services/monitoring/uptime-kuma/data", "/app/data"),
    );
    build
}

const MONITORING: &str = "[backup]\nlocal_dir = \"/mnt/backups\"\npaths = [\"/opt/services/monitoring/glances\"]\n";

/// A directory nothing uses is found also where the directory above it holds something in use: the
/// look goes down while a directory is in use only by what is below it.
#[test]
fn a_directory_nothing_uses_is_found_below_one_that_is_in_use_in_part() {
    let mut build = monitoring();
    quiet_dir(&mut build, "/opt/services/monitoring/oldhub");
    build.bytes("/opt/services/monitoring/oldhub/data/data.db", 4096);
    let server = build.open("clean-below");
    let (dirs, found, text) = directories(&server, MONITORING);
    assert_eq!(dirs, ["/opt/services/monitoring/oldhub"], "{:?}", found.never);
    let item = found.items.iter().find(|i| i.what == "/opt/services/monitoring/oldhub").unwrap();
    assert_eq!((item.class, item.goes), (Class::Data, Goes::AfterBackup));
    let data = text.split("Holds data: goes with the daily cleanup once an off-site backup holds it").nth(1);
    assert!(data.is_some_and(|rest| rest.contains("    /opt/services/monitoring/oldhub  ")), "{text}");
    // what is in use beside it is said to be, each by itself
    for dir in [
        "/opt/services",
        "/opt/services/monitoring",
        "/opt/services/monitoring/glances",
        "/opt/services/monitoring/uptime-kuma",
    ] {
        assert!(found.never.iter().any(|(what, whose)| what == dir && whose.starts_with("in use: ")), "{dir}");
    }
}

/// The Compose projects nobody runs, as the look found them.
fn projects(server: &Server, toml: &str) -> (Vec<String>, clean::Survey, String) {
    let (_, found, text) = directories(server, toml);
    let of = |i: &&clean::Item| i.group == "Compose projects nobody runs";
    (found.items.iter().filter(of).map(|i| i.what.clone()).collect(), found, text)
}

/// The whole folder of the apps is in the backup, which says to keep a copy of what is in it and not
/// that all of it runs: a Compose project there without a container is asked about, once, and so is
/// one no backup covers. A plain directory in the backup stays the user's.
#[test]
fn a_compose_project_nobody_runs_is_asked_about_also_in_the_backups_folder() {
    let whole = "[backup]\nlocal_dir = \"/mnt/backups\"\npaths = [\"/opt/services\"]\n";
    for (n, toml) in [whole, MONITORING].iter().enumerate() {
        let mut build = monitoring();
        compose(&mut build, "/opt/services/monitoring/oldhub", OLD);
        build.bytes("/opt/services/monitoring/oldhub/data/data.db", 4096);
        quiet_dir(&mut build, "/opt/services/monitoring/plain");
        let server = build.open(&format!("clean-stack-{n}"));
        let (found, survey, text) = projects(&server, toml);
        assert_eq!(found, ["/opt/services/monitoring/oldhub"], "{:?}", survey.never);
        let item = survey.items.iter().find(|i| i.what == found[0]).unwrap();
        assert_eq!((item.class, item.goes), (Class::Shown, Goes::Asked));
        assert!(item.note.starts_with(
            "no container of /opt/services/monitoring/oldhub/docker-compose.yaml is there, running or stopped, and nothing starts it; last changed "
        ), "{}", item.note);
        let asked = text.split("Still works: moi asks once whether it goes, at a terminal").nth(1);
        assert!(asked.is_some_and(|rest| rest.contains("    /opt/services/monitoring/oldhub  ")), "{text}");
        assert_eq!(survey.items.iter().any(|i| i.what.ends_with("/plain")), n == 1, "{text}");
    }
}

/// Never asked about: a project with a container, stopped ones included; one moi brings up at boot or
/// was told to leave; one the backup, a unit or a script names; one a Swarm runs at any number of
/// replicas; one written today; one in a home; and any where Docker does not answer.
#[test]
fn a_compose_project_somebody_uses_is_never_asked_about() {
    const DIR: &str = "/opt/services/wiki";
    const BACKUP: &str = "[backup]\nlocal_dir = \"/mnt/backups\"\npaths = [\"/opt/services\"";
    let labels = move |build: &mut server::Build, running: bool| {
        let container = server::container("wiki", "example/hub:1")
            .label("com.docker.compose.project", "wiki")
            .label("com.docker.compose.project.working_dir", DIR);
        build.container(if running { container } else { container.stopped("2026-11-01T00:00:00Z") });
    };
    type Case = (&'static str, Box<dyn Fn(&mut server::Build)>, String);
    let cases: Vec<Case> = vec![
        ("running", Box::new(move |b| labels(b, true)), format!("{BACKUP}]\n")),
        ("stopped", Box::new(move |b| labels(b, false)), format!("{BACKUP}]\n")),
        ("boot", Box::new(|_| ()), format!("{BACKUP}]\n[boot]\ncompose_up = [\"{DIR}\"]\n")),
        ("boot-pattern", Box::new(|_| ()), format!("{BACKUP}]\n[boot]\ncompose_up = [\"/opt/services/**\"]\n")),
        ("leave", Box::new(|_| ()), format!("{BACKUP}]\n[boot]\nleave = [\"{DIR}\"]\n")),
        ("named", Box::new(|_| ()), format!("{BACKUP}, \"{DIR}\"]\n")),
        (
            "unit",
            Box::new(|b| {
                b.file("/etc/systemd/system/wiki.service", &server::unit("Wiki", "oneshot", "/usr/local/bin/wiki-up"));
                b.file("/usr/local/bin/wiki-up", &format!("#!/bin/sh\ncd {DIR} && docker compose up -d\n"));
            }),
            format!("{BACKUP}]\n"),
        ),
        (
            "swarm",
            Box::new(|b| {
                b.service(server::service("docs_hub", "example/hub:2", 0));
            }),
            format!("{BACKUP}]\n"),
        ),
        (
            "today",
            Box::new(|b| {
                b.changed(&format!("{DIR}/docker-compose.yaml"), "2026-11-26T11:00:00Z");
            }),
            format!("{BACKUP}]\n"),
        ),
    ];
    for (name, make, toml) in &cases {
        let mut build = server::named("zero");
        compose(&mut build, DIR, OLD);
        make(&mut build);
        let server = build.open(&format!("clean-stack-used-{name}"));
        let (found, survey, _) = projects(&server, toml);
        assert_eq!(found, Vec::<String>::new(), "{name}: {:?}", survey.never);
        assert!(!survey.items.iter().any(|i| i.what == DIR), "{name}: offered as something else");
    }
    // the same server without any of it: asked about, so each case above is what holds it
    let mut build = server::named("zero");
    compose(&mut build, DIR, OLD);
    let (found, ..) = projects(&build.open("clean-stack-used-none"), &format!("{BACKUP}]\n"));
    assert_eq!(found, [DIR]);
}

const BACKED_UP: &str =
    "[server]\nname = \"box\"\n[backup]\nlocal_dir = \"/mnt/backups\"\npaths = [\"/opt/services\"]\n";
const WIKI: &str = "/opt/services/wiki";
const DAY: std::time::Duration = std::time::Duration::from_secs(86_400);

/// A server with a Compose project nobody runs, its data and an empty directory beside its file.
fn old_wiki(test: &str) -> Server {
    let server = server::named("zero").open(test);
    let write = |path: &str, text: &str| {
        let path = format!("{WIKI}/{path}");
        server.host.create_dir_all(Path::new(&path).parent().unwrap(), 0o750).unwrap();
        server.host.write(Path::new(&path), text.as_bytes(), 0o640).unwrap();
    };
    write("docker-compose.yaml", "services:\n  wiki:\n    image: example/wiki:1\n");
    write("data/pages.db", "FAKE pages");
    server.host.create_dir_all(Path::new(&format!("{WIKI}/uploads")), 0o750).unwrap();
    // what a test writes is as old as the test: two days later nobody is still at work on it
    server.fixture.set_now(std::time::SystemTime::now() + 2 * DAY);
    server
}

/// A yes to a Compose project nobody runs puts everything of it into moi's archive, the empty
/// directories and each owner with it, then removes it, and the undo makes it the user's.
#[test]
fn a_yes_archives_the_whole_compose_project_and_a_no_keeps_it() {
    let server = old_wiki("clean-stack-yes");
    let config = config(&server, BACKED_UP);
    let (state, db) = state(&server);
    server.fixture.answer("y");
    let mut out = Vec::new();
    let done = clean::offer_each(&server.host, &config, &state, &db, "moi clean", &mut out);
    let text = String::from_utf8(out).unwrap();
    let asked = server.fixture.asked()[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(asked.starts_with(&format!("{WIKI} (")) && asked.ends_with("Remove it? [y/N]"), "{asked}");
    assert!(asked.contains("it still works") && asked.contains("into an archive"), "{asked}");
    assert_eq!((done.removed.as_slice(), done.failed.len()), ([WIKI.to_string()].as_slice(), 0), "{text}");
    assert!(!server.host.exists(Path::new(WIKI)) && server.host.exists(Path::new("/opt/services")));
    let archive = server.host.read(&done.archive.unwrap()).unwrap();
    let mut kept = std::collections::BTreeMap::new();
    for entry in tar::Archive::new(flate2::read::GzDecoder::new(archive.as_slice())).entries().unwrap() {
        let entry = entry.unwrap();
        let path = entry.path().unwrap().to_string_lossy().trim_end_matches('/').to_string();
        kept.insert(path, entry.header().entry_type());
    }
    for (path, kind) in [
        ("opt/services/wiki", tar::EntryType::Directory),
        ("opt/services/wiki/docker-compose.yaml", tar::EntryType::Regular),
        ("opt/services/wiki/data/pages.db", tar::EntryType::Regular),
        ("opt/services/wiki/uploads", tar::EntryType::Directory),
    ] {
        assert_eq!(kept.get(path), Some(&kind), "{path}: {kept:?}");
    }
    assert!(done.undo.is_some_and(|undo| undo.starts_with("`moi undo ")));

    // a no: the user's, not asked about again, and in every backup
    let server = old_wiki("clean-stack-no");
    let (state, db) = self::state(&server);
    server.fixture.answer("n");
    for _ in 0..2 {
        clean::offer_each(&server.host, &config, &state, &db, "moi clean", &mut Vec::new());
    }
    assert_eq!(server.fixture.asked().len(), 1, "asked once");
    assert!(server.host.exists(Path::new(WIKI)));
    clean::look(&server.host, &config, &state, &db);
    server.fixture.advance(30 * DAY);
    clean::look(&server.host, &config, &state, &db);
    assert_eq!(clean::stacks::left(&db, i64::MAX), std::collections::BTreeSet::new(), "a kept one is the user's");
}

/// A yes to one too large for moi's archive removes nothing by itself: it is data from then on, and goes
/// once an off-site backup holds it.
#[test]
fn a_compose_project_too_large_for_the_archive_goes_once_a_backup_holds_it() {
    let server = old_wiki("clean-stack-large");
    // over a gigabyte, and nothing on this disk: a file of one hole
    let media = common::scratch_path("clean-stack-large").join("opt/services/wiki/data/media.bin");
    std::fs::File::create(media).unwrap().set_len((1 << 30) + 4096).unwrap();
    let config = config(&server, BACKED_UP);
    let (state, db) = state(&server);
    server.fixture.answer("y");
    let mut out = Vec::new();
    let done = clean::offer_each(&server.host, &config, &state, &db, "moi clean", &mut out);
    let text = String::from_utf8(out).unwrap();
    let asked = server.fixture.asked()[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(asked.contains("too large for moi's archive"), "{asked}");
    assert!(done.removed.is_empty() && done.archive.is_none() && server.host.exists(Path::new(WIKI)), "{text}");
    assert!(text.contains(&format!("{WIKI}: it stays, since no off-site backup is set up to hold it")), "{text}");
    // it waits for its backup, and is not asked about again
    let mut config = (*config).clone();
    (config.backup.enabled, config.backup.offsite.enabled) = (true, true);
    let config = std::sync::Arc::new(config);
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    let item = found.items.iter().find(|i| i.what == WIKI).unwrap();
    assert_eq!((item.class, item.goes), (Class::Data, Goes::AfterBackup));
    clean::offer_each(&server.host, &config, &state, &db, "moi clean", &mut Vec::new());
    assert_eq!(server.fixture.asked().len(), 1);
    assert!(clean::held::holds(server.host.as_ref(), &config, &state, &db, item).is_err(), "no backup yet");
    clean::held::want(&server.host, &state, &db, item).unwrap();
    let started = cestmoi::host::unix_seconds(server.host.now());
    let sent = [vec!["/etc/moi".to_string()], clean::held::extras(server.host.as_ref(), &config, &db)].concat();
    clean::held::record(&db, started, &sent, &[]);
    let held = clean::held::holds(server.host.as_ref(), &config, &state, &db, item);
    assert!(held.is_ok(), "{sent:?}: {held:?}");
    let back = clean::held::way_back(&state, item).map(cestmoi::undo::command).expect("a way back");
    assert!(back.starts_with("`moi undo ") && back.contains("wiki"), "{back}");
}

/// The backup takes a Compose project as one of the user's stacks until it has been left over for a
/// week: one that is only down for a while stays in every backup, and one that runs again is the
/// user's from then on.
#[test]
fn the_backup_leaves_a_compose_project_out_once_it_was_left_over_for_a_week() {
    let server = old_wiki("clean-stack-backup");
    let toml = "[server]\nname = \"box\"\n[backup]\nlocal_dir = \"/mnt/backups\"\npaths = [\"/etc/moi\"]\n";
    let config = config(&server, toml);
    let (state, db) = state(&server);
    // as a snapshot has it
    let projects = format!(r#"[{{"project":"wiki","workdir":"{WIKI}","containers":[],"source":"found on disk"}}]"#);
    let file = state.snapshot().join("docker/compose-projects.json");
    server.host.create_dir_all(file.parent().unwrap(), 0o755).unwrap();
    server.host.write(&file, projects.as_bytes(), 0o644).unwrap();
    let in_backup = || {
        let view = cestmoi::snapshot::View::new(server.host.as_ref(), &state);
        let identity = cestmoi::backup::Identity::compute(&config, &view);
        let taken = identity.paths.iter().any(|(path, why)| path == WIKI && why == "compose stack wiki");
        assert_eq!(identity.left_over(WIKI), !taken, "{:?}", identity.paths);
        taken
    };
    assert!(in_backup(), "never looked at: the user's");
    clean::look(&server.host, &config, &state, &db);
    assert!(in_backup(), "left over since today");
    server.fixture.advance(6 * DAY);
    clean::look(&server.host, &config, &state, &db);
    assert!(in_backup(), "for six days");
    server.fixture.advance(2 * DAY);
    assert!(!in_backup(), "for more than a week");
    // it runs again: the user's from the next look on
    let running = server::container("wiki", "example/wiki:1")
        .label("com.docker.compose.project", "wiki")
        .label("com.docker.compose.project.working_dir", WIKI);
    let mut build = server::named("zero");
    build.container(running);
    build.engine(&server.fixture);
    clean::look(&server.host, &config, &state, &db);
    assert!(in_backup());
}

/// A directory whose every entry is in use holds nothing left over.
#[test]
fn a_directory_whose_every_entry_is_in_use_is_not_listed() {
    let server = monitoring().open("clean-all-in-use");
    let (dirs, found, _) = directories(&server, MONITORING);
    assert_eq!(dirs, Vec::<String>::new(), "{:?}", found.never);
}

/// The look never goes into a user's home or into a path that is somebody's as a whole: what is in
/// them is theirs, whatever it is.
#[test]
fn a_home_and_a_claimed_path_are_not_looked_into() {
    let mut build = monitoring();
    build.file("/etc/passwd", "root:x:0:0:root:/root:/bin/bash\ngit:x:1001:1001::/srv/git:/bin/bash\n");
    quiet_dir(&mut build, "/srv/git/repos/old");
    quiet_dir(&mut build, "/opt/services/monitoring/glances/cache/old");
    let server = build.open("clean-not-into");
    let (dirs, found, _) = directories(&server, MONITORING);
    assert_eq!(dirs, Vec::<String>::new(), "{:?}", found.never);
    for inside in ["/srv/git/", "/opt/services/monitoring/glances/"] {
        assert!(!found.never.iter().any(|(what, _)| what.starts_with(inside)), "{inside}: {:?}", found.never);
    }
}

/// The look below a directory is bounded: one that holds more directories than the look reads on a
/// server counts as in use, as a whole, and five levels down nothing is read.
#[test]
fn the_look_below_a_directory_is_bounded() {
    let mut build = monitoring();
    for n in 0..1100 {
        build.dir(&format!("/opt/services/many/dir{n}"));
    }
    quiet_dir(&mut build, "/opt/services/many/used");
    quiet_dir(&mut build, "/srv/a/b/c/d/e/used");
    quiet_dir(&mut build, "/srv/a/b/c/d/e/old");
    quiet_dir(&mut build, "/srv/a/b/c/d/old");
    let server = build.open("clean-bounded");
    let toml = "[backup]\nlocal_dir = \"/mnt/backups\"\npaths = [\"/opt/services/monitoring/glances\", \"/opt/services/many/used\", \"/srv/a/b/c/d/e/used\"]\n";
    let (dirs, found, _) = directories(&server, toml);
    assert_eq!(dirs, ["/srv/a/b/c/d/old"], "{:?}", found.never);
    assert!(!found.never.iter().any(|(what, _)| what.starts_with("/opt/services/many/")), "{:?}", found.never);
}

/// What an app left when moi's own replaced it is said to be that, and a directory of it that
/// something uses again leaves moi's record.
#[test]
fn what_a_replaced_app_left_says_what_it_was() {
    let mut build = monitoring();
    quiet_dir(&mut build, "/opt/services/monitoring/oldhub");
    build.volume(server::volume("oldhub-data"), 3);
    let server = build.open("clean-replaced");
    let (_, db) = state(&server);
    let at = cestmoi::host::unix_seconds(cestmoi::host::parse_rfc3339("2026-11-20T15:00:00Z").unwrap());
    clean::replaced::record(
        &db,
        "metrics-hub",
        clean::replaced::Replaced {
            app: "Beszel's hub".into(),
            at,
            paths: vec!["/opt/services/monitoring/oldhub".into(), "/opt/services/monitoring/uptime-kuma/data".into()],
            volumes: vec!["oldhub-data".into()],
        },
    );
    let (dirs, found, text) = directories(&server, MONITORING);
    assert_eq!(dirs, ["/opt/services/monitoring/oldhub"], "{:?}", found.never);
    let was = "left by Beszel's hub (the container metrics-hub), which moi's own replaced on 2026-11-20 15:00 UTC";
    for what in ["/opt/services/monitoring/oldhub", "oldhub-data"] {
        let item = found.items.iter().find(|i| i.what == what).unwrap_or_else(|| panic!("{what}:\n{text}"));
        assert!(item.note.starts_with(was), "{what}: {}", item.note);
    }
    assert!(text.contains(&format!("          {was}; last changed ")), "{text}");
    // the directory a container mounts again is nothing moi replaced
    let kept = clean::replaced::all(&db);
    assert_eq!(kept["metrics-hub"].paths, ["/opt/services/monitoring/oldhub"]);
}

/// A name moi wrote into moi.toml for a container goes once no container of it has been there for two
/// weeks, with an undo; one whose container is there, stopped or not, stays, and so does one that is
/// back before that.
#[test]
fn the_name_of_a_container_that_is_gone_leaves_the_settings_after_two_weeks() {
    let server = server::named("shared").open("clean-names");
    let paths = Paths::new("/etc/moi/moi.toml".into(), None);
    let text = "[server]\nname = \"box\"\n\n[network]\nshared = \"web\"\nconnect = [\"wiki\", \"trial\"]\n\n[updates]\nwatch = [\"trial\", \"whoami\"]\n";
    let loaded = config(&server, text);
    let (_, db) = state(&server);
    let read = || config::load(server.host.as_ref(), &paths).unwrap().config;
    assert!(clean::names::tidy(&server.host, &loaded, &paths, &db).is_empty());
    server.fixture.advance(13 * DAY);
    assert!(clean::names::tidy(&server.host, &loaded, &paths, &db).is_empty());
    assert_eq!(read().network.connect, ["wiki", "trial"]);

    server.fixture.advance(2 * DAY);
    assert_eq!(clean::names::tidy(&server.host, &loaded, &paths, &db), ["trial", "trial"]);
    let now = read();
    assert_eq!(
        (now.network.connect.as_slice(), now.updates.watch.as_slice()),
        (["wiki".into()].as_slice(), ["whoami".into()].as_slice())
    );
    let changes = server.host.changes().take();
    assert_eq!(changes.len(), 2, "{changes:?}");
    assert!(
        changes[0].undo.as_deref().unwrap().contains("puts \"trial\" into network.connect in moi.toml again"),
        "{changes:?}"
    );
    // what was taken out is not looked for again
    assert!(clean::names::tidy(&server.host, &now, &paths, &db).is_empty());
}

/// The screen's "to free with moi clean" is what the last look found, and the audit's look is one: after
/// it, the screen and the audit's line say the same, however old the daily look was.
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
    // nothing of it is the user's to do: the audit has no gap for it
    let said = audit
        .findings(cestmoi::audit::Level::Gap)
        .into_iter()
        .find(|(id, _)| *id == "leftovers")
        .map(|(_, t)| t.to_string());
    assert_eq!(said, None);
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

/// A Compose project on disk, written at `at`.
fn compose(b: &mut server::Build, dir: &str, at: &str) {
    let file = format!("{dir}/docker-compose.yaml");
    b.dir(dir).file(&file, "services:\n  hub:\n    image: example/hub:1\n").changed(&file, at).changed(dir, OLD);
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
            kind: "stack",
            made: [
                case(
                    "moi's",
                    |b| {
                        let compose =
                            format!("{}services:\n  kuma:\n    image: kuma\n", cestmoi::monitors::install::BY_MOI);
                        b.file("/opt/services/uptime-kuma/compose.yaml", &compose);
                        b.changed("/opt/services/uptime-kuma/compose.yaml", OLD);
                    },
                    "/opt/services/uptime-kuma",
                ),
                N("devbox's: devbox is no Compose project"),
                case(
                    "the system's: a package's",
                    |b| {
                        compose(b, "/opt/vendor", OLD);
                        b.owned("vendor-app", "/opt/vendor/bin/app", "x");
                    },
                    "/opt/vendor",
                ),
            ],
            nobodys: nobodys(
                |b| {
                    // Docker answers, and has nothing of it
                    b.container(server::container("web", "nginx:1"));
                    compose(b, "/srv/oldwiki", OLD);
                },
                "/srv/oldwiki",
            ),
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
            kind: "copy",
            made: [
                case(
                    "moi's: what a restore phase replaced",
                    |b| {
                        b.file("/etc/sysctl.d/90-tuning.conf.pre-moi", "vm.swappiness = 10\n");
                    },
                    "/etc/sysctl.d/90-tuning.conf.pre-moi",
                ),
                case(
                    "in use: a cron job reads it",
                    |b| {
                        b.file("/etc/tuning/limits.conf.bak", "nofile 65536\n")
                            .file("/usr/local/bin/limits.sh", "#!/bin/sh\ncat /etc/tuning/limits.conf.bak\n")
                            .file("/etc/cron.d/limits", "0 4 * * * root /usr/local/bin/limits.sh\n");
                    },
                    "/etc/tuning/limits.conf.bak",
                ),
                case(
                    "the system's: a package's",
                    |b| {
                        b.owned("openssl", "/etc/ssl/openssl.cnf.bak", "# a package ships this\n");
                    },
                    "/etc/ssl/openssl.cnf.bak",
                ),
            ],
            nobodys: nobodys(
                |b| {
                    b.file("/etc/sysctl.d/90-tuning.conf.bak", "vm.swappiness = 10\n");
                },
                "/etc/sysctl.d/90-tuning.conf.bak",
            ),
        },
        Kind {
            kind: "replaced",
            made: [
                N("what moi replaces is the user's, and is offered as that: moi does its job now"),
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

/// Nothing moi, devbox or the system made is ever left over. Every kind of thing `moi clean` can offer,
/// which `moi doctor` and `moi init` ask about from the same look, has its cases in [`kinds`]: each thing
/// moi, devbox or the system makes of it is never offered, and a thing of it that is nobody's is, so that
/// the case is known to be looked at. A kind the code makes and the table does not name fails here.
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

/// moi's own services, as moi writes them and with a program that runs: none is a service somebody wrote.
#[test]
fn the_services_of_moi_are_never_asked_about() {
    use cestmoi::init::app;
    let mut build = server::Build::debian();
    build
        .file("/usr/local/bin/moi", "moi")
        .file("/usr/local/bin/other", "other")
        .file(app::UNIT_FILE, &app::unit("/usr/local/bin/moi", "127.0.0.1:8471"))
        .file(app::SHELL_SOCKET_FILE, &app::shell_socket())
        .file(app::SHELL_FILE, &app::shell_unit("/usr/local/bin/moi", "alex"))
        .file("/etc/systemd/system/other.service", &server::unit("Other", "simple", "/usr/local/bin/other"));
    let server = build.open("clean-own-services");
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let found: Vec<String> =
        clean::survey(&server.host, &config, &state, Some(&db)).items.iter().map(|i| i.id.clone()).collect();
    assert!(found.iter().any(|id| id.contains("other.service")), "{found:?}");
    assert!(!found.iter().any(|id| id.contains("moi")), "{found:?}");
}

/// Every kind of thing the cleanup removes by itself, through the daily job: what moi, devbox or the
/// system made of that kind is never taken, and what is nobody's goes only the way its kind goes: at
/// once into the archive, never without a backup that holds it where it is data, and never without
/// the user's answer where it still works.
#[test]
fn the_daily_cleanup_never_takes_a_used_thing_of_any_kind() {
    let mut faults = Vec::new();
    for kind in &kinds() {
        let cases = kind.made.iter().filter_map(|m| match m {
            Made::Case(case) => Some((case, false)),
            Made::None(_) => None,
        });
        for (n, (case, nobodys)) in cases.chain(kind.nobodys.iter().map(|c| (c, true))).enumerate() {
            let mut build = server::Build::debian();
            (case.build)(&mut build);
            build.file("/usr/bin/apt-get", "").command("apt-get...", "");
            let server = build.open(&format!("clean-daily-{}-{n}", kind.kind));
            let config = config(&server, &format!("[server]\nname = \"box\"\n{}", case.toml));
            let (state, db) = state(&server);
            let found = clean::survey(&server.host, &config, &state, Some(&db));
            let item = found.items.iter().find(|i| {
                i.id.starts_with(kind.kind)
                    && (i.what.contains(case.word) || i.note.split_whitespace().any(|w| w == case.word))
            });
            // the fixture's own files cannot be removed: the ones the cleanup may remove are written over them
            for path in item.iter().flat_map(|i| {
                i.with.iter().map(|(p, _)| p.clone()).chain(i.id.split_once(':').map(|(_, p)| p.to_string()))
            }) {
                if let Ok(text) = server.host.read(Path::new(&path)) {
                    server.host.write(Path::new(&path), &text, 0o644).unwrap();
                }
            }
            let daily = clean::daily(&server.host, &config, &Paths::new("/etc/moi/moi.toml".into(), None), &state, &db);
            let changes = server.host.changes().since(0);
            let by_the_cleanup =
                |what: &str| changes.iter().any(|c| c.why.starts_with("the daily cleanup") && c.what == what);
            let taken = match item {
                Some(item) => by_the_cleanup(&item.what),
                None => {
                    changes.iter().any(|c| c.why.starts_with("the daily cleanup") && c.what.contains(case.word))
                        || server.fixture.commands_run().iter().any(|c| c.contains("remove") && c.contains(case.word))
                }
            };
            let goes = item.map(|i| i.goes);
            let should = nobodys && goes == Some(Goes::Daily);
            if taken != should || !daily.problems.is_empty() {
                faults.push(format!(
                    "{} ({}): {} {} by the daily cleanup (it goes {goes:?}); problems: {:?}",
                    kind.kind,
                    case.whose,
                    case.word,
                    if taken { "was taken" } else { "was not taken" },
                    daily.problems
                ));
            }
        }
    }
    assert!(faults.is_empty(), "{}", faults.join("\n"));
}

/// `moi keep` makes something left over the user's, `moi keep --list` shows it, and its undo takes
/// that back; what is not left over cannot be kept, and the answer says what lists what is.
#[test]
fn moi_keep_keeps_a_leftover_as_the_owners_and_its_undo_takes_that_back() {
    let server = server::named("cron").open("clean-keep");
    // two jobs that cannot work: the script each runs is gone
    for name in ["report-old", "rotate-old"] {
        let line = format!("0 3 * * * root /usr/local/bin/{name}.sh\n");
        server.host.write(Path::new(&format!("/etc/cron.d/{name}")), line.as_bytes(), 0o644).unwrap();
    }
    let config = config(&server, "[server]\nname = \"box\"\n");
    let (state, db) = state(&server);
    let moi = |args: &[&str]| {
        let mut out = Vec::new();
        let result = cestmoi::cli::execute(&cestmoi::cli::parse(args).unwrap(), server.host.clone(), &mut out);
        (result.map_err(|e| e.to_string()), String::from_utf8(out).unwrap())
    };
    let (kept, text) = moi(&["keep", "/etc/cron.d/report-old"]);
    assert!(kept.is_ok() && text.contains("kept as yours: cron job /etc/cron.d/report-old"), "{kept:?}\n{text}");
    let (_, list) = moi(&["keep", "--list"]);
    assert!(list.contains("cron job /etc/cron.d/report-old"), "{list}");
    // the daily cleanup takes the other job that cannot work, and leaves this one
    let daily = clean::daily(&server.host, &config, &Paths::new("/etc/moi/moi.toml".into(), None), &state, &db);
    let changes = server.host.changes().since(0);
    assert!(changes.iter().any(|c| c.what.contains("/etc/cron.d/rotate-old")), "{daily:?} {changes:#?}");
    assert!(
        server.host.exists(Path::new("/etc/cron.d/report-old"))
            && !server.host.exists(Path::new("/etc/cron.d/rotate-old"))
    );
    // its undo: a code of moi's, which makes it nobody's again
    let (_, undos) = moi(&["undo"]);
    let line = undos.lines().find(|l| l.contains("no longer keeps")).unwrap_or_else(|| panic!("{undos}"));
    // … which names the job as the list does, by its file, and not by the key moi keeps it under
    assert!(line.contains("no longer keeps /etc/cron.d/report-old as yours"), "{line}");
    let code = line.split("moi undo ").nth(1).unwrap().split(['`', ' ']).next().unwrap().to_string();
    let (undone, text) = moi(&["undo", &code, "--yes"]);
    assert!(undone.is_ok(), "{undone:?}\n{text}");
    let found = clean::survey(&server.host, &config, &state, Some(&db));
    assert!(found.items.iter().any(|i| i.what == "cron job /etc/cron.d/report-old"), "{:#?}", found.items);
    // a kept thing that is on this server no more leaves the list, as a change
    let (kept, _) = moi(&["keep", "/etc/cron.d/report-old"]);
    assert!(kept.is_ok(), "{kept:?}");
    server.host.remove_file(Path::new("/etc/cron.d/report-old")).unwrap();
    let (_, list) = moi(&["keep", "--list"]);
    let said = list.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(list.starts_with("Nothing is kept: "), "{list}");
    assert!(said.contains("/etc/cron.d/report-old: kept as yours: the cleanup left it → no longer kept"), "{list}");
    let (_, list) = moi(&["keep", "--list"]);
    assert!(!list.contains("report-old"), "{list}");
    // what is in use is not left over, and cannot be kept
    let (refused, _) = moi(&["keep", "/etc/cron.d/sysstat"]);
    assert!(refused.as_ref().is_err_and(|e| e.contains("`moi clean` lists what is")), "{refused:?}");
}

/// `moi data`: a path is declared data that can be had again with its reason, kept in the backup, or
/// taken back, by a command each, never by editing moi.toml; each is a change whose undo is another
/// of these commands, and the file loads after every one of them.
#[test]
fn moi_data_declares_keeps_and_forgets_a_path_without_an_edit_of_the_file() {
    let server = server::named("cron").open("clean-data-commands");
    common::write_config(
        &server.fixture,
        "[server]\nname = \"box\"\n\n[data]\nfungible = [\"/srv/mirror\"]\nfungible_reason = { \"/srv/mirror\" = \"a mirror of a public archive\" }\n\n[backup]\nlocal_dir = \"/srv/backups\"\npaths = [\"/etc/moi\"]\n",
        None,
    );
    let _ = state(&server);
    let moi = |args: &[&str]| {
        let mut out = Vec::new();
        let result = cestmoi::cli::execute(&cestmoi::cli::parse(args).unwrap(), server.host.clone(), &mut out);
        (result.map_err(|e| e.to_string()), String::from_utf8(out).unwrap())
    };
    let load = || config::load(server.host.as_ref(), &Paths::new("/etc/moi/moi.toml".into(), None)).unwrap().config;

    // declared, with its reason, beside the one the file had
    let (done, text) = moi(&["data", "fungible", "/srv/films", "--why", "ripped from discs on the shelf"]);
    assert!(done.is_ok(), "{done:?}\n{text}");
    let said = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(said.contains("undo: `moi data forget /srv/films`"), "its undo is a command: {text}");
    let now = load();
    assert_eq!(now.data.fungible, ["/srv/mirror", "/srv/films"]);
    assert_eq!(now.data.fungible_reason["/srv/films"], "ripped from discs on the shelf");
    assert_eq!(now.data.fungible_reason["/srv/mirror"], "a mirror of a public archive");
    let (_, list) = moi(&["data"]);
    assert!(list.contains("/srv/films") && list.contains("ripped from discs on the shelf"), "{list}");
    assert!(list.contains("a mirror of a public archive"), "{list}");

    // what is declared cannot also be kept: the answer names the command that takes it back
    let (refused, _) = moi(&["data", "keep", "/srv/films"]);
    assert!(refused.as_ref().is_err_and(|e| e.contains("`moi data forget /srv/films`")), "{refused:?}");

    // forgotten: the path and its reason go, and the other stays
    let (done, text) = moi(&["data", "forget", "/srv/mirror"]);
    assert!(done.is_ok(), "{done:?}\n{text}");
    let now = load();
    assert_eq!(now.data.fungible, ["/srv/films"]);
    assert!(!now.data.fungible_reason.contains_key("/srv/mirror"));
    let (done, _) = moi(&["data", "forget", "/srv/films"]);
    assert!(done.is_ok(), "{done:?}");
    assert!(load().data.fungible.is_empty());

    // the same in a file that had no list: the reasons moi writes itself are a table of their own
    common::write_config(&server.fixture, "[server]\nname = \"box\"\n\n[backup]\nlocal_dir = \"/srv/backups\"\n", None);
    for path in ["/srv/films", "/srv/music"] {
        assert!(moi(&["data", "fungible", path]).0.is_ok());
    }
    let (done, text) = moi(&["data", "forget", "/srv/films"]);
    assert!(done.is_ok(), "{done:?}\n{text}");
    let now = load();
    assert_eq!(now.data.fungible, ["/srv/music"]);
    assert_eq!(now.data.fungible_reason.keys().collect::<Vec<_>>(), ["/srv/music"]);
    let (done, _) = moi(&["data", "forget", "/srv/music"]);
    assert!(done.is_ok() && load().data.fungible_reason.is_empty(), "{done:?}");

    // kept in the backup, once; and taken out again
    let (done, text) = moi(&["data", "keep", "/srv/photos"]);
    assert!(done.is_ok() && text.contains("/srv/photos is in the backup from the next one on."), "{done:?}\n{text}");
    assert!(load().backup.paths.contains(&"/srv/photos".to_string()));
    let (_, text) = moi(&["data", "keep", "/srv/photos"]);
    assert!(text.contains("in the backup already: nothing to change"), "{text}");
    let (done, text) = moi(&["data", "forget", "/srv/photos"]);
    let said = text.split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(done.is_ok() && said.contains("undo: `moi data keep /srv/photos`"), "{done:?}\n{text}");
    assert!(!load().backup.paths.contains(&"/srv/photos".to_string()));
}
