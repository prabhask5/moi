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
    assert!(text.contains("Nothing was removed: the archive could not be written"), "{text}");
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
    assert!(deleted.iter().any(|r| r.contains(&server::id("shop-x1.1.old"))), "{deleted:?}");
    assert!(deleted.iter().any(|r| r.contains(&server::id("<none>:<none>"))), "{deleted:?}");
    for kept in ["shop-x1:v41", "shop-x1:v40", "shop-x1:latest", "traefik:v3.3"] {
        assert!(!deleted.iter().any(|r| r.contains(&server::id(kept))), "{kept} was deleted: {deleted:?}");
    }
    assert!(requests.iter().any(|r| r.starts_with("POST /build/prune")), "{requests:?}");
    assert_eq!(clean::tidied(&db).unwrap().removed, tidied.removed);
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
    assert!(waiting.contains(&("1 web page off the shared network, see", "moi init")), "{waiting:?}");
    assert!(waiting.contains(&("1.5 GB to free with", "moi clean")), "{waiting:?}");
    // the weekly cleanup ran: the screen says what it freed, and asks Docker nothing for that
    let engine = cestmoi::docker::Docker::new(Arc::clone(&server.host));
    clean::tidy(&server.host, &engine, &config, &db);
    let before = server.fixture.docker_requests().len();
    let facts = cestmoi::screen::gather(&server.host, &config, &state, &db, &masker);
    assert!(facts.lately.iter().any(|e| e.what.starts_with("weekly cleanup freed ")), "{:?}", facts.lately);
    assert_eq!(server.fixture.docker_requests().len(), before, "the screen asked Docker");
}
