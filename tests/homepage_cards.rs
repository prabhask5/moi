//! moi's cards in Homepage (ARCHITECTURE.md § Homepage cards): whose card it is, what the look adds,
//! puts right and takes away, what it never touches, the group of `moi init`, and the screen.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::path::Path;
use std::sync::Arc;

use cestmoi::config::{self, Paths};
use cestmoi::docker::Docker;
use cestmoi::homepage::cards::{self, Kept, Record, Want};
use cestmoi::homepage::{self, MARK, services};
use cestmoi::init::groups::{Flags, Session};
use cestmoi::init::homepage::{self as group, Answers};
use cestmoi::proxy::To;
use cestmoi::routes::{self, Book, Entry, Who};
use cestmoi::state::StateDir;
use common::server::{self, Build, Server};
use serde_json::json;

/// A file of an owner's: two groups, a card with a widget and its key, a comment.
/// Text as it reads, whatever the width it was wrapped to.
fn flat(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

const OWNERS: &str = "# my page\n- Media:\n    - Films:\n        icon: jellyfin.png\n        href: https://films.example.com/\n        server: my-docker\n        container: jellyfin\n        widget:\n          type: jellyfin\n          key: FAKE-key-of-a-widget\n\n- Links:\n    - Wiki:\n        href: http://wiki.example.com/\n";

fn container(name: &str, at: &str) -> Want {
    Want {
        container: name.into(),
        name: at.into(),
        title: name.into(),
        icon: None,
        monitor: None,
        siblings: Vec::new(),
    }
}

fn kept(name: &str, at: &str, added: bool) -> Kept {
    Kept { container: name.into(), name: at.into(), added }
}

// ------------------------------------------------------------------------------------- whose card

#[test]
fn a_container_with_a_name_gets_a_card_under_services_and_the_group_is_made_only_for_one() {
    // nothing to add: no group, no byte
    let nothing = cards::plan(OWNERS, &[], &[], Some("my-docker")).unwrap();
    assert_eq!((nothing.text.as_str(), nothing.kept.len()), (OWNERS, 0));

    let want = Want {
        container: "sonarr".into(),
        name: "sonarr.home".into(),
        title: "Sonarr".into(),
        icon: Some("sonarr.png".into()),
        monitor: None,
        siblings: Vec::new(),
    };
    let plan = cards::plan(OWNERS, std::slice::from_ref(&want), &[], Some("my-docker")).unwrap();
    assert_eq!(
        plan.text,
        format!(
            "{OWNERS}\n- Services: # {MARK}\n    - Sonarr:\n        icon: sonarr.png\n        href: http://sonarr.home\n        server: my-docker\n        container: sonarr\n"
        )
    );
    assert_eq!(
        (plan.added.as_slice(), plan.kept.as_slice()),
        (&["sonarr.home".to_string()][..], &[kept("sonarr", "sonarr.home", true)][..])
    );

    // the next look finds its card and writes nothing
    let again = cards::plan(&plan.text, &[want], &plan.kept, Some("my-docker")).unwrap();
    assert_eq!(again.text, plan.text);
    assert!(again.added.is_empty() && again.addressed.is_empty() && again.removed.is_empty());
    assert_eq!(again.kept, plan.kept);
}

#[test]
fn a_card_with_the_containers_line_is_moi_s_wherever_it_stands_and_only_its_address_is_put_right() {
    let plan = cards::plan(OWNERS, &[container("jellyfin", "jellyfin.home")], &[], Some("my-docker")).unwrap();
    // none is added for that container; its name, icon, place, widget and key stay; the address is its name's
    assert_eq!(plan.text, OWNERS.replace("https://films.example.com/", "http://jellyfin.home"));
    assert_eq!((plan.added.len(), plan.addressed.as_slice()), (0, &["jellyfin.home".to_string()][..]));
    // found, not written by moi
    assert_eq!(plan.kept, [kept("jellyfin", "jellyfin.home", false)]);

    // an address that is the name already, with a path of the owner's behind it, is right
    let with_path = OWNERS.replace("https://films.example.com/", "http://jellyfin.home/web/");
    let plan = cards::plan(&with_path, &[container("jellyfin", "jellyfin.home")], &[], None).unwrap();
    assert_eq!(plan.text, with_path);

    // a card without an address gets one as its first line, and a second card of the container too
    let two = "- A:\n    - One:\n        container: jellyfin\n    - Two:\n        container: jellyfin\n        href: http://old.home\n";
    let plan = cards::plan(two, &[container("jellyfin", "jellyfin.home")], &[], None).unwrap();
    assert_eq!(
        plan.text,
        "- A:\n    - One:\n        href: http://jellyfin.home\n        container: jellyfin\n    - Two:\n        container: jellyfin\n        href: http://jellyfin.home\n"
    );
}

#[test]
fn a_card_that_was_moved_stays_where_it_is_and_one_that_was_deleted_comes_back_under_services() {
    let want = [container("sonarr", "sonarr.home")];
    let first = cards::plan(OWNERS, &want, &[], None).unwrap();
    // the owner moves the card into a group of theirs, renames it, gives it another icon, and deletes moi's group
    let moved = format!(
        "{OWNERS}    - TV shows:\n        icon: mdi-television\n        href: http://sonarr.home\n        container: sonarr\n"
    );
    let plan = cards::plan(&moved, &want, &first.kept, None).unwrap();
    assert_eq!(plan.text, moved, "moi changes neither its name, its icon nor its place");
    assert_eq!(plan.kept, [kept("sonarr", "sonarr.home", true)]);

    // deleted: it comes back, under Services, which is made again
    let plan = cards::plan(OWNERS, &want, &first.kept, None).unwrap();
    assert_eq!(plan.text, first.text);
    assert_eq!(plan.added, ["sonarr.home"]);
}

#[test]
fn a_card_goes_with_its_name_and_the_group_moi_made_with_its_last_card() {
    let wants = [container("radarr", "radarr.home"), container("sonarr", "sonarr.home")];
    let both = cards::plan(OWNERS, &wants, &[], None).unwrap();
    // one name goes: its card goes, the other stays
    let one = cards::plan(&both.text, &wants[..1], &both.kept, None).unwrap();
    assert_eq!(one.removed, ["sonarr.home"]);
    assert!(one.text.contains("container: radarr") && !one.text.contains("sonarr"), "{}", one.text);
    // the last one: the file is the owner's again, byte for byte
    let none = cards::plan(&one.text, &[], &one.kept, None).unwrap();
    assert_eq!((none.text.as_str(), none.kept.len()), (OWNERS, 0));

    // a card the owner wrote for a container counts as moi's while the container has a name, and goes with it
    let plan = cards::plan(OWNERS, &[], &[kept("jellyfin", "jellyfin.home", false)], None).unwrap();
    assert_eq!(plan.removed, ["jellyfin.home"]);
    assert_eq!(plan.text, "# my page\n- Media: []\n\n- Links:\n    - Wiki:\n        href: http://wiki.example.com/\n");

    // what moi never took for its own is never taken out: a container that had no name
    let plan = cards::plan(OWNERS, &[], &[kept("sonarr", "sonarr.home", true)], None).unwrap();
    assert_eq!(plan.text, OWNERS);
}

#[test]
fn what_is_not_a_container_is_known_by_its_address() {
    let editor = Want {
        container: String::new(),
        name: "code.home".into(),
        title: "devbox".into(),
        icon: Some("vscode.png".into()),
        monitor: Some("http://172.20.0.1:8080/__devbox/health".into()),
        siblings: Vec::new(),
    };
    let plan = cards::plan(OWNERS, std::slice::from_ref(&editor), &[], Some("my-docker")).unwrap();
    // a site to ask in place of a container, and no Docker server
    assert!(
        plan.text.ends_with(&format!(
            "- Services: # {MARK}\n    - devbox:\n        icon: vscode.png\n        href: http://code.home\n        siteMonitor: http://172.20.0.1:8080/__devbox/health\n"
        )),
        "{}",
        plan.text
    );
    assert_eq!(plan.kept, [kept("", "code.home", true)]);

    // a card with that address is the one, whatever else the owner made of it
    let theirs = format!("{OWNERS}    - Editor:\n        href: http://code.home/\n");
    let plan = cards::plan(&theirs, std::slice::from_ref(&editor), &[], None).unwrap();
    assert_eq!((plan.text.as_str(), plan.added.len()), (theirs.as_str(), 0));
    // and it goes with the name; the card of another address stays
    let gone = cards::plan(&theirs, &[], &plan.kept, None).unwrap();
    assert_eq!(gone.text, OWNERS);

    // a card of the owner's that opens the address is the editor's card too, whatever container it
    // names: moi adds none beside it (N of QA pass 3)
    let other = format!("{OWNERS}    - Mine:\n        href: http://code.home\n        container: something\n");
    let plan = cards::plan(&other, &[editor], &[], None).unwrap();
    assert!(plan.added.is_empty(), "{:?}", plan.added);
}

#[test]
fn every_other_card_of_every_example_stays_byte_for_byte_through_a_card_s_whole_life() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/homepage");
    let mut seen = 0;
    for file in std::fs::read_dir(dir).unwrap() {
        let path = file.unwrap().path();
        let text = std::fs::read_to_string(&path).unwrap();
        let wants = [container("moi-test-one", "one.home"), container("moi-test-two", "two.home")];
        let with = cards::plan(&text, &wants, &[], Some("docker")).unwrap();
        // every card that was there is there as it was
        let before: Vec<_> = services::parse(&text).unwrap().cards().into_iter().cloned().collect();
        let after = services::parse(&with.text).unwrap();
        for card in &before {
            let same = |c: &&homepage::Card| {
                homepage::Card { line: 0, ..(**c).clone() } == homepage::Card { line: 0, ..card.clone() }
            };
            assert!(after.cards().iter().any(same), "{}: {card:?}", path.display());
        }
        assert_eq!(after.cards().len(), before.len() + 2, "{}", path.display());
        // a new address for one of them changes that card's line and no other
        let moved = [container("moi-test-one", "uno.home"), container("moi-test-two", "two.home")];
        let renamed = cards::plan(&with.text, &moved, &with.kept, Some("docker")).unwrap();
        assert_eq!(renamed.text, with.text.replace("http://one.home", "http://uno.home"), "{}", path.display());
        // both names gone: the file as it was
        let gone = cards::plan(&renamed.text, &[], &renamed.kept, Some("docker")).unwrap();
        assert_eq!(gone.text, text, "{}", path.display());
        seen += 1;
    }
    assert!(seen >= 14, "{seen} examples");
}

// ---------------------------------------------------------------------------------------- the look

const CONFIG: &str = "[server]\nname = \"myserver\"\n\n[network]\nshared = \"web\"\n";
const DIR: &str = "/srv/homepage/config";

fn paths() -> Paths {
    Paths::new("/etc/moi/moi.toml".into(), None)
}

fn owners_homepage() -> server::Container {
    server::container("dash", "ghcr.io/gethomepage/homepage:v1.5.0").exposes(3000).bind(DIR, "/app/config").on("web")
}

/// A server with a proxy, three apps on the shared network, and a Homepage of the owner's.
fn build() -> Build {
    let mut b = Build::debian();
    b.network(server::network("web", "bridge"));
    let mut proxy = server::container("traefik", "traefik:v3.3").publishes(80).on("web");
    proxy.0["NetworkSettings"]["Networks"]["web"]["Gateway"] = json!("172.20.0.1");
    b.container(proxy);
    b.container(server::container("jellyfin", "jellyfin/jellyfin:10.10").exposes(8096).on("web"));
    b.container(server::container("sonarr", "linuxserver/sonarr:4").exposes(8989).on("web"));
    b.container(server::container("notes", "example/notes:1").exposes(80).on("web"));
    b
}

fn open(test: &str, with_homepage: bool, enabled: Option<bool>) -> Server {
    let mut b = build();
    if with_homepage {
        b.container(owners_homepage());
        b.file(&format!("{DIR}/services.yaml"), OWNERS);
        b.file(&format!("{DIR}/docker.yaml"), "my-docker:\n  socket: /var/run/docker.sock\n");
    }
    let server = b.open(test);
    let homepage = enabled.map(|on| format!("\n[homepage]\nenabled = {on}\n")).unwrap_or_default();
    common::write_config(&server.fixture, &format!("{CONFIG}{homepage}"), Some("[secrets]\n"));
    server
}

fn entry(container: &str, name: &str, app: &str, port: u16) -> Entry {
    Entry {
        name: name.into(),
        public: false,
        container: container.into(),
        to: To::Container { name: container.into(), port },
        app: app.into(),
        who: Who::Anyone,
        health: String::new(),
        open: Vec::new(),
        blocked: Vec::new(),
        only: Vec::new(),
        keyword: None,
        over: false,
        problem: None,
        task: false,
        home: None,
        key: false,
    }
}

struct Run<'a> {
    server: &'a Server,
    loaded: config::Loaded,
    state: StateDir,
    db: cestmoi::state::db::Db,
}

impl<'a> Run<'a> {
    fn new(server: &'a Server) -> Self {
        let loaded = config::load(server.host.as_ref(), &paths()).unwrap();
        let state = StateDir::new(loaded.config.state.dir.clone());
        state.ensure(server.host.as_ref()).unwrap();
        let db = state.open_db(server.host.as_ref()).unwrap();
        Self { server, loaded, state, db }
    }

    fn names(&self, entries: Vec<Entry>) {
        let mut book = Book::load(&self.db);
        book.names = entries;
        book.save(&self.db);
    }

    fn keep(&self) -> Option<cards::Synced> {
        let cx = routes::Cx { host: &self.server.host, loaded: &self.loaded, state: &self.state, db: &self.db };
        cards::keep(&cx, &Docker::new(self.server.host.clone()))
    }
}

fn file(server: &Server) -> String {
    server.host.read_to_string(&Path::new(DIR).join("services.yaml")).unwrap()
}

fn the_three() -> Vec<Entry> {
    vec![
        entry("dash", "dash.home", "Homepage", 3000),
        entry("jellyfin", "jellyfin.home", "Jellyfin", 8096),
        entry("notes", "notes.home", "notes", 80),
        entry("sonarr", "sonarr.home", "Sonarr", 8989),
    ]
}

#[test]
fn the_look_keeps_a_card_for_every_name_at_home_in_a_homepage_that_was_there() {
    let server = open("cards-look", true, Some(true));
    let run = Run::new(&server);
    run.names(the_three());
    let synced = run.keep().unwrap();
    assert_eq!((synced.problem.as_ref(), synced.homepage.as_deref()), (None, Some("dash")));
    // the owner's card for Jellyfin's container is the card; the address is put right, nothing added for it
    assert_eq!(synced.addressed, ["jellyfin.home"]);
    assert_eq!(synced.added, ["notes.home", "sonarr.home"]);
    // name and icon from the table of apps, else the container's name; the Docker server of this
    // Homepage's own docker.yaml; no card for Homepage itself
    assert_eq!(
        file(&server),
        format!(
            "{}\n- Services: # {MARK}\n    - notes:\n        href: http://notes.home\n        server: my-docker\n        container: notes\n    - Sonarr:\n        icon: sonarr.png\n        href: http://sonarr.home\n        server: my-docker\n        container: sonarr\n",
            OWNERS.replace("https://films.example.com/", "http://jellyfin.home")
        )
    );
    let record = Record::load(&run.db);
    assert_eq!(
        record.cards.iter().map(|k| (k.container.as_str(), k.added)).collect::<Vec<_>>(),
        [("jellyfin", false), ("notes", true), ("sonarr", true)]
    );
    assert_eq!(cards::written(&run.db), ["notes.home", "sonarr.home"]);

    // the second look writes nothing
    let before = file(&server);
    let again = run.keep().unwrap();
    assert_eq!((again.summary(), again.cards), (None, 3));
    assert_eq!(file(&server), before);

    // "show on Homepage: no" for one, and another's name gone: both cards go, and the file as it was is kept
    let mut book = Book::load(&run.db);
    book.no_card.push("notes".into());
    book.names.retain(|e| e.container != "sonarr");
    book.save(&run.db);
    let synced = run.keep().unwrap();
    assert_eq!(synced.removed, ["notes.home", "sonarr.home"]);
    assert_eq!(file(&server), OWNERS.replace("https://films.example.com/", "http://jellyfin.home"));
    let archived = synced.archived.expect("a copy of the file as it was");
    assert!(archived.starts_with("/var/lib/moi/archive/homepage"), "{}", archived.display());
    assert_eq!(server.host.read_to_string(&archived).unwrap(), before);
    assert_eq!(server.host.metadata(&archived).unwrap().mode & 0o777, 0o600, "widget keys stand in it");
    // and it does not come back while the owner's word stands
    assert_eq!(run.keep().unwrap().summary(), None);
}

#[test]
fn a_card_follows_a_new_name_only_once_it_is_in_force() {
    let server = open("cards-in-force", true, Some(true));
    let run = Run::new(&server);
    run.names(the_three());
    run.keep().unwrap();
    let card = |text: &str, name: &str| text.contains(&format!("href: http://{name}\n"));
    assert!(card(&file(&server), "sonarr.home"));
    // AdGuard Home sends the house here for every name in .home
    cestmoi::house::keep(
        &run.db,
        &cestmoi::house::Kept {
            in_use: true,
            rewrites: vec![("*.home".into(), "192.168.1.10".into())],
            ..cestmoi::house::Kept::default()
        },
    );
    // Sonarr's name is changed, and its new route does not answer yet: the card keeps the name it had
    let rename = |problem: Option<&str>| {
        let mut book = Book::load(&run.db);
        let sonarr = book.names.iter_mut().find(|e| e.container == "sonarr").unwrap();
        sonarr.name = "series.home".into();
        sonarr.problem = problem.map(str::to_string);
        book.save(&run.db);
    };
    rename(Some("the proxy does not answer for it"));
    let synced = run.keep().unwrap();
    assert_eq!(synced.summary(), None, "nothing changed: {synced:?}");
    assert!(card(&file(&server), "sonarr.home") && !card(&file(&server), "series.home"), "{}", file(&server));
    // it answers now, but AdGuard Home has no rewrite that sends the house to it: still the old name
    cestmoi::house::keep(&run.db, &cestmoi::house::Kept { in_use: true, ..cestmoi::house::Kept::default() });
    rename(None);
    run.keep().unwrap();
    assert!(card(&file(&server), "sonarr.home") && !card(&file(&server), "series.home"), "{}", file(&server));
    // in force: the look after moves the card
    cestmoi::house::keep(
        &run.db,
        &cestmoi::house::Kept {
            in_use: true,
            rewrites: vec![("*.home".into(), "192.168.1.10".into())],
            ..cestmoi::house::Kept::default()
        },
    );
    let synced = run.keep().unwrap();
    assert_eq!(synced.addressed, ["series.home"], "{synced:?}");
    assert!(card(&file(&server), "series.home") && !card(&file(&server), "sonarr.home"), "{}", file(&server));
    // and a name that has never worked gets no card until it does
    let mut book = Book::load(&run.db);
    let mut radarr = entry("radarr", "radarr.home", "Radarr", 7878);
    radarr.problem = Some("the proxy does not answer for it".into());
    book.names.push(radarr);
    book.save(&run.db);
    run.keep().unwrap();
    assert!(!file(&server).contains("radarr"), "{}", file(&server));
}

#[test]
fn a_swarm_task_and_what_runs_on_the_server_get_a_card_that_asks_the_server_where_the_proxy_reaches_it() {
    let server = open("cards-sites", true, Some(true));
    let run = Run::new(&server);
    let task = Entry {
        to: To::Host { port: 3000 },
        health: "/api/trpc/settings.health".into(),
        task: true,
        ..entry("dokploy.1.95aca2b6ec54770bef3e7fc04", "dokploy.home", "Dokploy", 3000)
    };
    // devbox's editor: the house's name for it, and its gateway on port 8080 of the server
    let mut house = cestmoi::house::kept(&run.db);
    house.code = Some("code.home".into());
    cestmoi::house::keep(&run.db, &house);
    server.host.create_dir_all(Path::new("/etc/devbox"), 0o755).unwrap();
    server.host.write(Path::new("/etc/devbox/devbox.toml"), b"[gateway]\nlisten = \"0.0.0.0:8080\"\n", 0o644).unwrap();
    run.names(vec![task]);
    let synced = run.keep().unwrap();
    assert_eq!((synced.problem, synced.added.len()), (None, 2));
    let text = file(&server);
    assert!(
        text.ends_with(&format!(
            "- Services: # {MARK}\n    - Dokploy:\n        icon: dokploy.png\n        href: http://dokploy.home\n        siteMonitor: http://172.20.0.1:3000/api/trpc/settings.health\n    - devbox:\n        icon: vscode.png\n        href: http://code.home\n        siteMonitor: http://172.20.0.1:8080/__devbox/health\n"
        )),
        "{text}"
    );
    // a task's name appears nowhere: it changes with every update
    assert!(!text.contains("95aca2b6"), "{text}");
}

#[test]
fn a_no_means_no_homepage_is_read_or_touched() {
    for enabled in [None, Some(false)] {
        let server = open("cards-off", true, enabled);
        let run = Run::new(&server);
        run.names(the_three());
        assert_eq!(run.keep(), None);
        assert_eq!(file(&server), OWNERS);
        assert_eq!(Record::load(&run.db), Record::default());
    }
}

#[test]
fn a_file_moi_does_not_understand_is_left_as_it_is_and_is_a_problem_on_the_screen_until_it_reads_again() {
    let server = open("cards-refused", true, Some(true));
    let run = Run::new(&server);
    run.names(the_three());
    let path = Path::new(DIR).join("services.yaml");
    let broken = format!("{OWNERS}\t- Broken:\n");
    server.host.write(&path, broken.as_bytes(), 0o644).unwrap();
    let synced = run.keep().unwrap();
    let why = format!(
        "{DIR}/services.yaml, line 15: a tab in the indentation. moi changes this file only when it understands all of it: nothing was changed"
    );
    assert_eq!(synced.problem.as_deref(), Some(why.as_str()));
    assert_eq!(file(&server), broken);
    let facts = |run: &Run<'_>| {
        cestmoi::screen::gather(&server.host, &run.loaded.config, &run.state, &run.db, &run.loaded.masker)
    };
    let problems = facts(&run).problems;
    let problem = problems.iter().find(|p| p.what.starts_with("Homepage: ")).expect("a problem on the screen");
    assert_eq!(problem.what, format!("Homepage: moi cannot write its cards: {why}"));
    assert_eq!(problem.command, "moi init homepage");
    // the key of the owner's widget is in no message
    assert!(!problem.what.contains("FAKE-key"));
    // no line of its own among the services: it is a container like any other
    assert!(!facts(&run).services.iter().any(|line| line.name.to_lowercase().contains("homepage")));

    // the owner puts the file right: the cards come, and the problem is gone
    server.host.write(&path, OWNERS.as_bytes(), 0o644).unwrap();
    assert_eq!(run.keep().unwrap().problem, None);
    assert!(!facts(&run).problems.iter().any(|p| p.what.starts_with("Homepage: moi cannot write its cards")));
}

#[test]
fn a_homepage_whose_configuration_is_not_on_this_server_is_a_problem_with_that_reason() {
    let mut b = build();
    b.container(server::container("dash", "ghcr.io/gethomepage/homepage:v1.5.0").on("web"));
    let server = b.open("cards-inside");
    common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
    let run = Run::new(&server);
    run.names(the_three());
    assert_eq!(
        run.keep().unwrap().problem.as_deref(),
        Some("the configuration of the Homepage in container dash is not in a directory of this server")
    );
}

#[test]
fn where_no_homepage_runs_the_cards_wait_and_nothing_is_a_problem() {
    let server = open("cards-none", false, Some(true));
    let run = Run::new(&server);
    run.names(the_three());
    let synced = run.keep().unwrap();
    assert_eq!((synced.homepage, synced.problem, synced.cards), (None, None, 0));
}

// ------------------------------------------------------------------------------------- `moi init`

fn init(server: &Server, answers: Answers, yes: bool, change: bool) -> (String, Vec<String>) {
    let found = cestmoi::init::discover(&server.host);
    let flags = Flags { yes, homepage_flags: answers, ..Flags::default() };
    let mut out = Vec::new();
    let paths = paths();
    let mut session = Session {
        host: &server.host,
        paths: &paths,
        flags: &flags,
        found: &found,
        change,
        first: false,
        out: &mut out,
        open: Vec::new(),
        cleanup: None,
    };
    let result = group::ask(&mut session);
    let open = session.open.clone();
    if let Err(e) = result {
        panic!("{e}\n{}", String::from_utf8_lossy(&out));
    }
    (String::from_utf8(out).unwrap(), open)
}

fn standing(server: &Server, answers: Answers) -> cestmoi::init::groups::Standing {
    let found = cestmoi::init::discover(&server.host);
    let flags = Flags { homepage_flags: answers, ..Flags::default() };
    let mut out = Vec::new();
    let paths = paths();
    let session = Session {
        host: &server.host,
        paths: &paths,
        flags: &flags,
        found: &found,
        change: false,
        first: false,
        out: &mut out,
        open: Vec::new(),
        cleanup: None,
    };
    group::look(&session)
}

/// The owner's answer so far.
fn enabled(server: &Server) -> Option<bool> {
    let run = Run::new(server);
    group::answer(&run.loaded.config, &run.db)
}

const UP: &str = "docker compose --project-directory /opt/services/homepage up -d --quiet-pull";
const DOWN: &str = "docker compose --project-directory /opt/services/homepage down --remove-orphans";

/// A server without Homepage on which `docker compose up` makes moi's own appear, and answer.
fn without_homepage(test: &str) -> Server {
    let server = open(test, false, None);
    let mut after = build();
    after.container(
        server::container(homepage::CONTAINER, "ghcr.io/gethomepage/homepage:v2.9.1")
            .exposes(3000)
            .label("moi.made", "homepage")
            .bind("/opt/services/homepage/config", "/app/config")
            .on("web"),
    );
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    server.fixture.set_http(Arc::new(|_, raw| {
        let text = String::from_utf8_lossy(raw);
        // like Homepage: its health address under the container's address is refused, as
        // `localhost:<port>` it is answered (the install waits on it, so it must ask that way)
        if text.contains("/api/healthcheck") && !text.contains("\r\nHost: localhost:3000\r\n") {
            return b"HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec();
        }
        let body = if text.contains("/api/healthcheck") { "up" } else { "" };
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
    }));
    server
}

#[test]
fn the_question_is_asked_and_yes_without_a_word_about_it_leaves_it_open() {
    let server = open("cards-init-open", true, None);
    assert_eq!(
        standing(&server, Answers::default()).missing,
        ["whether you want Homepage, a page that shows your apps"]
    );
    // `--yes` does not answer: with a Homepage that is there, a yes means writing into a file of the owner's
    let (_, open) = init(&server, Answers::default(), true, false);
    assert_eq!(
        open,
        [
            "whether you want Homepage, a page that shows your apps: `moi init homepage` at a terminal asks; `--homepage` says yes, `--no-homepage` no"
        ]
    );
    assert_eq!((enabled(&server), file(&server).as_str()), (None, OWNERS));
    // at a terminal it is the question of the step, and Enter is yes
    server.fixture.answer("");
    let (out, open) = init(&server, Answers::default(), false, false);
    let asked = server.fixture.asked();
    assert_eq!(asked.len(), 1, "{asked:#?}");
    let question = asked[0].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(question.starts_with("Homepage, a page that shows your apps Now: Homepage runs here, in the container dash; moi has not touched it."), "{question}");
    assert!(question.contains("No other card of yours changes"), "{question}");
    assert!(question.ends_with("Would you like it? [Y/n]"), "{question}");
    assert_eq!((enabled(&server), open.len()), (Some(true), 0), "{out}");
}

#[test]
fn a_homepage_that_runs_is_used_where_it_is_and_gets_moi_s_cards_at_once() {
    let server = open("cards-init-there", true, None);
    Run::new(&server).names(the_three());
    let (out, open) = init(&server, Answers { homepage: true, ..Answers::default() }, true, false);
    assert!(open.is_empty(), "{open:?}");
    assert!(
        flat(&out).contains("Homepage runs here (the container dash): moi uses it where it is, with its own settings"),
        "{out}"
    );
    assert!(flat(&out).contains("Homepage (the container dash) shows 3 cards of moi's. A card follows its app's name at home. `moi route edit "), "{out}");
    // nothing was installed, and nothing of Homepage's but its cards was written
    assert!(!server.fixture.commands_run().iter().any(|c| c.starts_with("docker compose")));
    assert!(!server.host.exists(Path::new("/opt/services/homepage")));
    assert_eq!(
        server.host.read_to_string(&Path::new(DIR).join("docker.yaml")).unwrap(),
        "my-docker:\n  socket: /var/run/docker.sock\n"
    );
    assert!(file(&server).contains("container: sonarr"));
    assert_eq!(enabled(&server), Some(true));
    assert_eq!(standing(&server, Answers::default()).set, ["Homepage (the container dash) shows 3 cards of moi's"]);
}

#[test]
fn where_none_runs_moi_s_own_is_installed_pinned_on_the_shared_network_with_weather_only_for_a_place() {
    let server = without_homepage("cards-init-install");
    let answers =
        Answers { homepage: true, homepage_weather: Some("Springfield, 39.8, -89.64".into()), ..Answers::default() };
    let (out, open) = init(&server, answers, true, false);
    assert!(open.is_empty(), "{open:?}\n{out}");
    assert!(server.fixture.commands_run().contains(&UP.to_string()));
    let read = |file: &str| server.host.read_to_string(&Path::new(homepage::DIR).join(file)).unwrap();
    let compose = read("compose.yaml");
    for line in [
        "image: ghcr.io/gethomepage/homepage:v2.9.1\n",
        "image: ghcr.io/tecnativa/docker-socket-proxy:v0.4.2\n",
        "      POST: 0\n",
        "moi.made: \"homepage\"\n",
        "    name: \"web\"\n    external: true\n",
    ] {
        assert!(compose.contains(line), "{line} in {compose}");
    }
    assert_eq!(compose.matches("com.centurylinklabs.watchtower.enable: \"false\"").count(), 2);
    assert!(!compose.contains("ports:") && !compose.contains("latest"), "{compose}");
    assert!(read("config/settings.yaml").contains("title: \"myserver\""));
    assert!(
        read("config/widgets.yaml")
            .contains("- openmeteo:\n    label: \"Springfield\"\n    latitude: 39.80\n    longitude: -89.64\n"),
        "{}",
        read("config/widgets.yaml")
    );
    let changes = server.host.changes().take();
    let installed = changes.iter().find(|c| c.what == "Homepage in /opt/services/homepage").expect("recorded");
    assert!(installed.after.as_deref().is_some_and(|a| a.contains("on the network web")), "{installed:?}");
    assert_eq!(enabled(&server), Some(true));
    assert!(homepage::install::installed(server.host.as_ref()));
    // it answers to its name at home and to no other: no "*", which would turn off Homepage's guard
    // against DNS rebinding; the header says which line moi goes on keeping
    assert!(compose.contains("      HOMEPAGE_ALLOWED_HOSTS: \"homepage.home\"\n"), "{compose}");
    assert!(!compose.contains('*'), "{compose}");
    assert!(compose.starts_with("# Written by moi for a new Homepage. From here on it is yours to edit, but for one line:\n# moi keeps HOMEPAGE_ALLOWED_HOSTS to the names it gives this Homepage"), "{compose}");

    // a second run installs nothing again
    let before = server.fixture.commands_run().iter().filter(|c| *c == UP).count();
    init(&server, Answers { homepage: true, ..Answers::default() }, true, false);
    assert_eq!(server.fixture.commands_run().iter().filter(|c| *c == UP).count(), before);

    // without a place there is no weather: nothing in the files asks a weather service
    let other = without_homepage("cards-init-install-plain");
    init(&other, Answers { homepage: true, ..Answers::default() }, true, false);
    let widgets = other.host.read_to_string(&Path::new(homepage::DIR).join("config/widgets.yaml")).unwrap();
    assert!(!widgets.contains("openmeteo") && !widgets.contains("latitude"), "{widgets}");
}

#[test]
fn a_directory_that_is_somebody_s_is_never_installed_over() {
    let server = without_homepage("cards-init-theirs");
    server.host.create_dir_all(Path::new("/opt/services/homepage"), 0o755).unwrap();
    server.host.write(Path::new("/opt/services/homepage/compose.yaml"), b"services: {}\n", 0o644).unwrap();
    let (_, open) = init(&server, Answers { homepage: true, ..Answers::default() }, true, false);
    assert!(
        open[0].starts_with("no Homepage yet: /opt/services/homepage is there and holds files moi did not write"),
        "{open:?}"
    );
    assert_eq!(server.host.read_to_string(Path::new("/opt/services/homepage/compose.yaml")).unwrap(), "services: {}\n");
    assert!(!server.fixture.commands_run().contains(&UP.to_string()));
    assert_eq!(enabled(&server), None);
}

#[test]
fn a_no_installs_nothing_touches_nothing_and_is_kept() {
    let server = open("cards-init-no", true, None);
    Run::new(&server).names(the_three());
    let (out, open) = init(&server, Answers { no_homepage: true, ..Answers::default() }, true, false);
    assert!(open.is_empty());
    assert!(
        flat(&out).contains(
            "No Homepage: moi installs none, adds no card and touches none that is here. Names at home work the same."
        ),
        "{out}"
    );
    assert_eq!((enabled(&server), file(&server).as_str()), (Some(false), OWNERS));
    assert!(server.fixture.commands_run().iter().all(|c| !c.starts_with("docker compose")));
    assert_eq!(standing(&server, Answers::default()).set, ["no Homepage, as you chose"]);
    // not asked again, and `--yes` changes nothing
    let (_, open) = init(&server, Answers::default(), true, false);
    assert!(open.is_empty());
    assert_eq!(enabled(&server), Some(false));
    // the flag in a later run is this group's to do
    assert_eq!(
        standing(&server, Answers { homepage: true, ..Answers::default() }).missing,
        ["Homepage is to be switched on (--homepage)"]
    );
}

#[test]
fn turning_it_off_asks_about_the_cards_moi_wrote_and_leaves_the_owner_s() {
    let server = open("cards-init-off", true, Some(true));
    let run = Run::new(&server);
    run.names(the_three());
    run.keep().unwrap();
    let with_cards = file(&server);
    // the owner says no to Homepage, yes to removing moi's cards
    for answer in ["n", "y"] {
        server.fixture.answer(answer);
    }
    let (out, _) = init(&server, Answers::default(), false, true);
    let question = server.fixture.asked()[1].split_whitespace().collect::<Vec<_>>().join(" ");
    assert!(
        question.starts_with(
            "The cards moi wrote into Homepage Now: Homepage shows 2 cards of moi's: notes.home, sonarr.home."
        ),
        "{question}"
    );
    assert!(question.ends_with("Remove them? [Y/n]"), "{question}");
    let changes = server.host.changes().take();
    for card in ["card notes.home", "card sonarr.home"] {
        let removed = changes.iter().find(|c| c.what == card && c.after.is_none()).expect(card);
        assert!(removed.copy.as_deref().is_some_and(|c| c.starts_with("/var/lib/moi/archive/homepage")), "{removed:?}");
    }
    assert!(!flat(&out).contains("card notes.home"), "a change is recorded, not said again: {out}");
    // the card the owner wrote stays, with the address moi gave it; moi's group went with its last card
    assert_eq!(file(&server), OWNERS.replace("https://films.example.com/", "http://jellyfin.home"));
    assert_eq!((enabled(&server), Record::load(&run.db)), (Some(false), Record::default()));
    // this Homepage is not moi's: nothing asked about removing it, nothing run
    assert_eq!(server.fixture.asked().len(), 2);
    assert!(server.fixture.commands_run().iter().all(|c| !c.starts_with("docker compose")));

    // keeping them: they are the owner's from then on
    let other = open("cards-init-off-keep", true, Some(true));
    let run = Run::new(&other);
    run.names(the_three());
    run.keep().unwrap();
    let answers = Answers { no_homepage: true, homepage_cards: Some("keep".into()), ..Answers::default() };
    let (out, _) = init(&other, answers, true, false);
    assert!(flat(&out).contains("The cards moi wrote stay in Homepage, and are yours from now on."), "{out}");
    assert_eq!(file(&other), with_cards);
    assert_eq!(Record::load(&run.db), Record::default());
}

#[test]
fn a_homepage_moi_installed_is_removed_only_after_a_yes_and_its_files_are_kept() {
    let server = without_homepage("cards-init-uninstall");
    init(&server, Answers { homepage: true, ..Answers::default() }, true, false);
    server.fixture.add_command(DOWN, 0, "");
    // `--yes` alone keeps the install: the default
    let (out, _) = init(&server, Answers { no_homepage: true, ..Answers::default() }, true, false);
    assert!(
        flat(&out).contains("Homepage stays installed in /opt/services/homepage, and is yours from now on."),
        "{out}"
    );
    assert!(!server.fixture.commands_run().contains(&DOWN.to_string()));
    assert_eq!(enabled(&server), Some(false));

    // on again (it is there: nothing is installed a second time), then off with the word for it
    init(&server, Answers { homepage: true, ..Answers::default() }, true, false);
    let answers = Answers { no_homepage: true, homepage_install: Some("remove".into()), ..Answers::default() };
    let (out, _) = init(&server, answers, true, false);
    assert!(server.fixture.commands_run().contains(&DOWN.to_string()), "{out}");
    assert!(!server.host.exists(Path::new("/opt/services/homepage")), "{out}");
    let changes = server.host.changes().take();
    let gone =
        changes.iter().find(|c| c.what == "Homepage in /opt/services/homepage" && c.after.is_none()).expect("recorded");
    let kept = gone.copy.as_deref().expect("where it went");
    assert!(kept.starts_with("/var/lib/moi/archive/homepage/"), "{kept}");
    assert!(
        server
            .host
            .read_to_string(&Path::new(kept).join("config/services.yaml"))
            .unwrap()
            .starts_with("# Written by moi")
    );
}

#[test]
fn moi_keeps_the_names_its_own_homepage_answers_to_and_never_touches_another_s() {
    const RESTART: &str = "docker compose --project-directory /opt/services/homepage up -d homepage";
    let server = without_homepage("cards-allowed-hosts");
    init(&server, Answers { homepage: true, ..Answers::default() }, true, false);
    server.fixture.add_command(RESTART, 0, "");
    let compose = || server.host.read_to_string(Path::new("/opt/services/homepage/compose.yaml")).unwrap();
    let before = compose();
    let restarts = || server.fixture.commands_run().iter().filter(|c| *c == RESTART).count();
    let run = Run::new(&server);
    // its name at home, and a public name that `moi route add` made: the one at home comes first
    let public = Entry { public: true, ..entry(homepage::CONTAINER, "dash.example.com", "Homepage", 3000) };
    let home = entry(homepage::CONTAINER, "homepage.home", "Homepage", 3000);
    run.names(vec![public.clone(), home.clone(), entry("sonarr", "sonarr.home", "Sonarr", 8989)]);
    let names = homepage::install::names(&Book::load(&run.db));
    assert_eq!(names, ["homepage.home", "dash.example.com"]);
    server.host.changes().take();
    // the change is recorded, before → after, so nothing is left to say
    assert_eq!(homepage::install::allow(server.host.as_ref(), &names).unwrap(), None);
    let changes = server.host.changes().take();
    assert_eq!(changes.len(), 1, "{changes:#?}");
    assert_eq!(
        changes[0].what,
        "the names Homepage answers to (HOMEPAGE_ALLOWED_HOSTS in /opt/services/homepage/compose.yaml)"
    );
    assert_eq!(changes[0].before.as_deref(), Some("homepage.home"));
    assert_eq!(changes[0].after.as_deref(), Some("homepage.home, dash.example.com; Homepage started again with them"));
    // that one line, and nothing else of the file; and Homepage is made again with it
    let after = compose();
    assert_eq!(
        after,
        before.replace(
            "HOMEPAGE_ALLOWED_HOSTS: \"homepage.home\"",
            "HOMEPAGE_ALLOWED_HOSTS: \"homepage.home,dash.example.com\""
        )
    );
    assert_eq!(restarts(), 1);
    // the same names again: nothing written, nothing restarted
    assert_eq!(homepage::install::allow(server.host.as_ref(), &names).unwrap(), None);
    assert_eq!(restarts(), 1);
    // the public name taken away: the line follows
    run.names(vec![home]);
    let names = homepage::install::names(&Book::load(&run.db));
    homepage::install::allow(server.host.as_ref(), &names).unwrap();
    assert_eq!(compose(), before);
    assert_eq!(restarts(), 2);
    // a line the owner took out stays out
    let without: String =
        before.lines().filter(|l| !l.contains("HOMEPAGE_ALLOWED_HOSTS")).map(|l| format!("{l}\n")).collect();
    server.host.write(Path::new("/opt/services/homepage/compose.yaml"), without.as_bytes(), 0o644).unwrap();
    assert_eq!(homepage::install::allow(server.host.as_ref(), &["other.home".to_string()]).unwrap(), None);
    assert_eq!(compose(), without);

    // a Homepage moi did not install keeps its own setting: nothing is read, written or restarted
    let theirs = open("cards-allowed-hosts-theirs", true, Some(true));
    theirs.host.create_dir_all(Path::new("/opt/services/homepage"), 0o755).unwrap();
    let own = "services:\n  homepage:\n    environment:\n      HOMEPAGE_ALLOWED_HOSTS: \"*\"\n";
    theirs.host.write(Path::new("/opt/services/homepage/compose.yaml"), own.as_bytes(), 0o644).unwrap();
    assert_eq!(homepage::install::allow(theirs.host.as_ref(), &["homepage.home".to_string()]).unwrap(), None);
    assert_eq!(theirs.host.read_to_string(Path::new("/opt/services/homepage/compose.yaml")).unwrap(), own);
    assert!(theirs.fixture.commands_run().iter().all(|c| !c.starts_with("docker compose")));
}

/// N of QA pass 3: the owner's card "Supabase" names the database container and opens
/// `http://supabase.home`; moi added a second "Supabase" for the gateway. A card of the owner's that
/// opens the same name, or names another container of the same app, is the app's card: moi adds none,
/// takes out the one it added, and changes nothing of the owner's.
#[test]
fn a_card_of_the_owners_that_opens_the_name_or_names_the_same_app_is_the_apps_card() {
    let owners =
        "- Infrastructure:\n    - Supabase:\n        href: http://supabase.home\n        container: supabase-db\n";
    let mut gateway = container("supabase-envoy", "supabase.home");
    gateway.siblings = vec!["supabase-db".into(), "supabase-studio".into()];
    // nothing is added beside it
    let plan = cards::plan(owners, std::slice::from_ref(&gateway), &[], Some("my-docker")).unwrap();
    assert_eq!((plan.text.as_str(), plan.added.len()), (owners, 0));
    // the one moi added before goes, and the owner's stays as it was
    let doubled = format!(
        "{owners}\n- Services: # {MARK}\n    - Supabase:\n        href: http://supabase.home\n        server: my-docker\n        container: supabase-envoy\n"
    );
    let plan =
        cards::plan(&doubled, std::slice::from_ref(&gateway), &[kept("supabase-envoy", "supabase.home", true)], None)
            .unwrap();
    assert!(plan.text.starts_with(owners) && !plan.text.contains("supabase-envoy"), "{}", plan.text);
    assert_eq!(plan.doubled, ["supabase.home"]);
    // by the name alone too: a card of the owner's that opens it, naming no container
    let links = "- Links:\n    - Database:\n        href: http://supabase.home/project/default\n";
    let plan = cards::plan(links, &[container("supabase-envoy", "supabase.home")], &[], None).unwrap();
    assert_eq!(plan.text, links);
    // the cards moi adds for apps of one Compose project are not the owner's: each gets its own, at
    // once and on every later look
    let mut sonarr = container("sonarr", "sonarr.home");
    sonarr.siblings = vec!["prowlarr".into()];
    let mut prowlarr = container("prowlarr", "prowlarr.home");
    prowlarr.siblings = vec!["sonarr".into()];
    let both = [sonarr, prowlarr];
    let first = cards::plan(links, &both, &[], None).unwrap();
    assert_eq!(first.added, ["sonarr.home", "prowlarr.home"]);
    let again = cards::plan(&first.text, &both, &first.kept, None).unwrap();
    assert_eq!((again.text.as_str(), again.added.len(), again.doubled.len()), (first.text.as_str(), 0, 0));
}

/// 5O of QA pass 5: a card of the owner's that moi counts as one of its names' but whose `container:`
/// is another one's (its status dot shows the proxy, not the app) is asked about once, at a terminal.
/// A yes sets that one line, with the file kept and an undo that puts it back; nobody at a terminal
/// leaves it, and once asked it is not asked again.
#[test]
fn a_card_of_the_owners_that_names_another_container_is_asked_about_once() {
    let mut b = build();
    b.container(owners_homepage());
    let wrong = "- Apps:\n    - Sonarr:\n        href: http://sonarr.home\n        server: my-docker\n        container: traefik\n";
    b.file(&format!("{DIR}/services.yaml"), wrong);
    b.file(&format!("{DIR}/docker.yaml"), "my-docker:\n  socket: /var/run/docker.sock\n");
    let server = b.open("cards-wrong-container");
    common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
    let run = Run::new(&server);
    run.names(vec![entry("sonarr", "sonarr.home", "Sonarr", 8989)]);
    // nobody at a terminal: nothing changes, nothing is asked
    run.keep().unwrap();
    assert_eq!(file(&server), wrong);
    // asked: Now, If yes, If no and the undo; a yes sets the line
    server.fixture.answer("y");
    run.keep().unwrap();
    let asked = server.fixture.asked().join("\n");
    assert!(asked.contains("Make its status dot show sonarr?"), "{asked}");
    assert_eq!(file(&server), wrong.replace("container: traefik", "container: sonarr"));
    let (_, log) = {
        let mut out = Vec::new();
        let done = cestmoi::cli::execute(&cestmoi::cli::parse(&["log"]).unwrap(), server.host.clone(), &mut out);
        (done, String::from_utf8(out).unwrap())
    };
    let log = flat(&log);
    assert!(log.contains("container: traefik → container: sonarr"), "{log}");
    assert!(log.contains("undo: `moi undo "), "{log}");
    // never asked again
    server.fixture.answer("n");
    run.keep().unwrap();
    assert_eq!(server.fixture.asked().len(), 1, "{:?}", server.fixture.asked());
}

/// 6F of QA pass 6: the owner's card for `dokploy.home` said `container: dokploy-traefik`, and neither
/// `moi doctor --fix` nor `moi init homepage` at a terminal ever asked about it. Dokploy is a swarm
/// task, whose want names no container (its name changes with every update), and only a want with a
/// container was compared with the owner's card. Asked once; a yes makes the card ask where the proxy
/// reaches the task, as moi's own card for a task does.
#[test]
fn a_card_of_the_owners_for_a_swarm_tasks_name_that_shows_another_container_is_asked_about_once() {
    let mut b = build();
    b.container(owners_homepage());
    let wrong = "- Apps:\n    - Dokploy:\n        href: http://dokploy.home\n        server: my-docker\n        container: dokploy-traefik\n";
    b.file(&format!("{DIR}/services.yaml"), wrong);
    b.file(&format!("{DIR}/docker.yaml"), "my-docker:\n  socket: /var/run/docker.sock\n");
    let server = b.open("cards-wrong-container-task");
    common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
    let run = Run::new(&server);
    run.names(vec![Entry {
        to: To::Host { port: 3000 },
        health: "/api/trpc/settings.health".into(),
        task: true,
        ..entry("dokploy.1.95aca2b6ec54770bef3e7fc04", "dokploy.home", "Dokploy", 3000)
    }]);
    // nobody at a terminal: nothing changes, nothing is asked, and nothing is marked as asked
    run.keep().unwrap();
    assert_eq!(file(&server), wrong);
    assert_eq!(Record::load(&run.db).asked, Vec::<String>::new());
    // asked at a terminal; a yes makes the dot show whether Dokploy answers
    server.fixture.answer("y");
    run.keep().unwrap();
    let asked = flat(&server.fixture.asked().join("\n"));
    assert!(asked.contains("Make its status dot show Dokploy?"), "{asked}");
    assert!(asked.contains("says `container: dokploy-traefik`, so its dot shows dokploy-traefik's state"), "{asked}");
    assert!(
        asked.contains("moi replaces `container: dokploy-traefik` in that card with `siteMonitor: http://"),
        "{asked}"
    );
    let now = file(&server);
    assert!(!now.contains("dokploy-traefik"), "{now}");
    assert!(now.contains("        siteMonitor: http://") && now.contains(":3000/api/trpc/settings.health\n"), "{now}");
    assert!(
        now.contains("    - Dokploy:\n        href: http://dokploy.home\n"),
        "the rest of the card is the owner's: {now}"
    );
    // never asked again, and no second card beside the owner's
    server.fixture.answer("n");
    run.keep().unwrap();
    assert_eq!(server.fixture.asked().len(), 1, "{:?}", server.fixture.asked());
    assert_eq!(file(&server).matches("dokploy.home").count(), 1);
}

/// What Homepage's own container reaches: the canned answer to the try moi makes from inside it.
fn reaches(test: &str, homepage: &str, address: &str) {
    let line = format!("wget -q -T 5 -O /dev/null {address}");
    let canned = common::scratch_path(&format!("{test}-case"))
        .join("docker/exec")
        .join(homepage)
        .join(format!("{}.out", cestmoi::host::FixtureHost::command_key(&line)));
    std::fs::create_dir_all(canned.parent().unwrap()).unwrap();
    std::fs::write(&canned, "").unwrap();
}

/// How often moi tried an address from inside a container.
fn tries(server: &Server) -> usize {
    server
        .fixture
        .docker_requests()
        .iter()
        .filter(|r| r.contains("/exec") && r.starts_with("POST /containers/"))
        .count()
}

/// Dokploy as it runs on a real server: a swarm service whose route leads to it by the service's name.
fn dokploy_by_its_service() -> Entry {
    Entry {
        to: To::Container { name: "dokploy".into(), port: 3000 },
        health: "/api/trpc/settings.health".into(),
        task: true,
        ..entry("dokploy.1.95aca2b6ec54770bef3e7fc04", "dokploy.home", "Dokploy", 3000)
    }
}

/// Seen on a real server, a pass after the test above: the same card, still never asked about.
/// There the route leads to the swarm service by its name (`dokploy:3000`), not to a port of the
/// server, and only a task reached on a port of the server had an address for Homepage to ask. A
/// task reached by its service's name is asked there too, at an address moi has tried from inside
/// Homepage's own container; then the card is asked about, once, and a yes sets it right.
#[test]
fn a_card_of_the_owners_for_a_swarm_service_routed_by_its_name_is_asked_about_once_and_set_right() {
    let test = "cards-wrong-container-service-by-name";
    let mut b = build();
    b.container(owners_homepage());
    let wrong = "- Apps:\n    - Dokploy:\n        icon: dokploy.png\n        href: http://dokploy.home\n        server: my-docker\n        container: dokploy-traefik\n";
    b.file(&format!("{DIR}/services.yaml"), wrong);
    b.file(&format!("{DIR}/docker.yaml"), "my-docker:\n  socket: /var/run/docker.sock\n");
    let server = b.open(test);
    reaches(test, "dash", "http://dokploy:3000/api/trpc/settings.health");
    common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
    let run = Run::new(&server);
    run.names(vec![dokploy_by_its_service()]);
    // nobody at a terminal: nothing changes, nothing is asked, and nothing is marked as asked
    run.keep().unwrap();
    assert_eq!(file(&server), wrong);
    assert_eq!(Record::load(&run.db).asked, Vec::<String>::new());
    // asked at a terminal; a yes makes the dot show whether Dokploy answers
    server.fixture.answer("y");
    run.keep().unwrap();
    let asked = flat(&server.fixture.asked().join("\n"));
    assert!(asked.contains("Make its status dot show Dokploy?"), "{asked}");
    assert!(asked.contains("says `container: dokploy-traefik`, so its dot shows dokploy-traefik's state"), "{asked}");
    assert!(
        asked.contains("moi replaces `container: dokploy-traefik` in that card with `siteMonitor: http://dokploy:3000/api/trpc/settings.health`"),
        "{asked}"
    );
    assert_eq!(
        file(&server),
        "- Apps:\n    - Dokploy:\n        icon: dokploy.png\n        href: http://dokploy.home\n        server: my-docker\n        siteMonitor: http://dokploy:3000/api/trpc/settings.health\n",
        "one line of the owner's card changed, and no other"
    );
    // never asked again, no second card beside the owner's, and the address is not tried at every look
    let tried = tries(&server);
    assert_eq!(tried, 1, "{:?}", server.fixture.docker_requests());
    server.fixture.answer("n");
    run.keep().unwrap();
    assert_eq!(server.fixture.asked().len(), 1, "{:?}", server.fixture.asked());
    assert_eq!(file(&server).matches("dokploy.home").count(), 1);
    assert_eq!(tries(&server), tried);
}

/// Where Homepage's container is not on the service's network, the name at home is what it can
/// ask: moi offers no address it has not seen answer from there, and what did not answer is tried
/// again after an hour. A card of the owner's that shows another container is asked about all the
/// same ([`a_card_that_shows_another_container_is_asked_about_whatever_homepage_reaches`]); a no
/// here leaves it, and an address that answers later is not a second question.
#[test]
fn a_swarm_service_is_asked_where_homepages_own_container_reaches_it_or_not_at_all() {
    let test = "cards-service-by-name-reach";
    let mut b = build();
    b.container(owners_homepage());
    b.file(&format!("{DIR}/services.yaml"), "- Apps: []\n");
    b.file(&format!("{DIR}/docker.yaml"), "my-docker:\n  socket: /var/run/docker.sock\n");
    let server = b.open(test);
    common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
    let run = Run::new(&server);
    run.names(vec![dokploy_by_its_service()]);
    // nothing answers from inside Homepage: moi's card has no dot, and the tries are not repeated at once
    run.keep().unwrap();
    assert!(
        file(&server).contains("href: http://dokploy.home\n") && !file(&server).contains("siteMonitor"),
        "{}",
        file(&server)
    );
    assert_eq!(tries(&server), 2, "the service by its name, then the name at home");
    run.keep().unwrap();
    assert_eq!(tries(&server), 2, "not again within the hour");
    // an hour later the name at home answers from there: a wrong card of the owner's is offered
    // that address
    let wrong = "- Apps:\n    - Dokploy:\n        href: http://dokploy.home\n        container: dokploy-traefik\n";
    server.host.write(&Path::new(DIR).join("services.yaml"), wrong.as_bytes(), 0o644).unwrap();
    reaches(test, "dash", "http://dokploy.home/api/trpc/settings.health");
    server.fixture.advance(std::time::Duration::from_secs(3601));
    server.fixture.answer("y");
    run.keep().unwrap();
    let asked = flat(&server.fixture.asked().join("\n"));
    assert!(asked.contains("with `siteMonitor: http://dokploy.home/api/trpc/settings.health`"), "{asked}");
    assert!(
        file(&server).contains("        siteMonitor: http://dokploy.home/api/trpc/settings.health\n"),
        "{}",
        file(&server)
    );
}

/// Seen on a real server: Homepage's container was on another network than the service, so no
/// address of the service answered from inside it, and the card that opened `dokploy.home` and
/// said `container: dokploy-traefik` was never asked about. The question is which container the
/// card shows, whatever Homepage reaches: asked once at a terminal, and a yes sets the card to
/// what this Homepage can show. With `swarm: true` in its `docker.yaml` that is the service's
/// name; without it nothing is, and the line that shows another container goes.
#[test]
fn a_card_that_shows_another_container_is_asked_about_whatever_homepage_reaches() {
    let wrong = "- Apps:\n    - Dokploy:\n        icon: dokploy.png\n        href: http://dokploy.home\n        server: my-docker\n        container: dokploy-traefik\n";
    let open = |test: &str, docker: &str| {
        let mut b = build();
        b.container(owners_homepage());
        b.file(&format!("{DIR}/services.yaml"), wrong);
        b.file(&format!("{DIR}/docker.yaml"), docker);
        let server = b.open(test);
        common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
        server
    };
    // Homepage does not ask the swarm: it can show nothing of the service
    let server = open("cards-wrong-container-unreached", "my-docker:\n  socket: /var/run/docker.sock\n");
    let run = Run::new(&server);
    run.names(vec![dokploy_by_its_service()]);
    // nobody at a terminal: nothing changes, and nothing is marked as asked
    run.keep().unwrap();
    assert_eq!(file(&server), wrong);
    assert_eq!(Record::load(&run.db).asked, Vec::<String>::new());
    server.fixture.answer("y");
    run.keep().unwrap();
    let asked = flat(&server.fixture.asked().join("\n"));
    assert!(asked.contains("The card \"Dokploy\" in"), "{asked}");
    assert!(asked.contains("says `container: dokploy-traefik`, so its dot shows dokploy-traefik's state"), "{asked}");
    assert!(asked.contains("this Homepage's `docker.yaml` does not ask the swarm (`swarm: true`), and no address of it answers from inside Homepage's container"), "{asked}");
    assert!(asked.contains("Take its `container:` line off?"), "{asked}");
    assert_eq!(
        file(&server),
        "- Apps:\n    - Dokploy:\n        icon: dokploy.png\n        href: http://dokploy.home\n        server: my-docker\n",
        "one line of the owner's card went, and no other"
    );
    // asked once, and no second card beside the owner's
    server.fixture.answer("n");
    run.keep().unwrap();
    assert_eq!(server.fixture.asked().len(), 1, "{:?}", server.fixture.asked());
    assert_eq!(file(&server).matches("dokploy.home").count(), 1);
    // Homepage asks the swarm: the card names the service
    let server = open("cards-wrong-container-swarm", "my-docker:\n  socket: /var/run/docker.sock\n  swarm: true\n");
    let run = Run::new(&server);
    run.names(vec![dokploy_by_its_service()]);
    server.fixture.answer("y");
    run.keep().unwrap();
    let asked = flat(&server.fixture.asked().join("\n"));
    assert!(asked.contains("Make its status dot show Dokploy?"), "{asked}");
    assert!(
        asked.contains(
            "moi sets `container: dokploy` in that card, the service's name, which Homepage shows in a swarm"
        ),
        "{asked}"
    );
    assert_eq!(file(&server), wrong.replace("container: dokploy-traefik", "container: dokploy"));
    // a no is remembered too
    let server = open("cards-wrong-container-no", "my-docker:\n  socket: /var/run/docker.sock\n");
    let run = Run::new(&server);
    run.names(vec![dokploy_by_its_service()]);
    server.fixture.answer("n");
    run.keep().unwrap();
    run.keep().unwrap();
    assert_eq!(server.fixture.asked().len(), 1, "{:?}", server.fixture.asked());
    assert_eq!(file(&server), wrong);
}

/// 6F: `moi doctor --fix` at a terminal asks about such a card too; without a terminal it asks
/// nothing and marks nothing.
#[test]
fn doctor_fix_asks_about_a_card_of_the_owners_that_shows_another_container() {
    let mut b = build();
    b.container(owners_homepage());
    let wrong = "- Apps:\n    - Sonarr:\n        href: http://sonarr.home\n        server: my-docker\n        container: traefik\n";
    b.file(&format!("{DIR}/services.yaml"), wrong);
    b.file(&format!("{DIR}/docker.yaml"), "my-docker:\n  socket: /var/run/docker.sock\n");
    let server = b.open("cards-wrong-container-doctor");
    common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
    let run = Run::new(&server);
    run.names(vec![entry("sonarr", "sonarr.home", "Sonarr", 8989)]);
    let doctor = || {
        let mut out = Vec::new();
        let _ =
            cestmoi::cli::execute(&cestmoi::cli::parse(&["doctor", "--fix"]).unwrap(), server.host.clone(), &mut out);
        String::from_utf8(out).unwrap()
    };
    doctor();
    assert_eq!(file(&server), wrong);
    assert_eq!(Record::load(&run.db).asked, Vec::<String>::new());
    server.fixture.answer("y");
    let out = doctor();
    let asked = server.fixture.asked().join("\n");
    assert!(asked.contains("Make its status dot show sonarr?"), "{asked}\n{out}");
    assert_eq!(file(&server), wrong.replace("container: traefik", "container: sonarr"), "{asked}");
}

// --------------------------------------------------------- a Homepage of the owner's that does not fit

/// Homepage on, with one of the owner's whose configuration is inside its container. `UP` brings
/// moi's own, once the old container went.
fn on_with_a_homepage_that_does_not_fit(test: &str) -> Server {
    let theirs = || server::container("dash", "ghcr.io/gethomepage/homepage:v1.5.0").exposes(3000).on("web");
    let mut b = build();
    b.container(theirs());
    let server = b.open(test);
    common::write_config(&server.fixture, &format!("{CONFIG}\n[homepage]\nenabled = true\n"), Some("[secrets]\n"));
    let run = Run::new(&server);
    run.db.set_setting(group::ASKED, "yes");
    run.names(the_three());
    let mut after = build();
    after.container(
        server::container(homepage::CONTAINER, "ghcr.io/gethomepage/homepage:v2.9.1")
            .exposes(3000)
            .label("moi.made", "homepage")
            .bind("/opt/services/homepage/config", "/app/config")
            .on("web"),
    );
    let fixture = server.fixture.clone();
    server.fixture.add_command(UP, 0, "");
    server.fixture.on_command(UP, Arc::new(move || after.engine(&fixture)));
    server.fixture.set_http(Arc::new(|_, raw| {
        let text = String::from_utf8_lossy(raw);
        let body = if text.contains("/api/healthcheck") { "up" } else { "" };
        format!("HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).into_bytes()
    }));
    server
}

fn facts(run: &Run<'_>) -> cestmoi::screen::Facts {
    cestmoi::screen::gather(&run.server.host, &run.loaded.config, &run.state, &run.db, &run.loaded.masker)
}

fn replace_questions(server: &Server) -> Vec<String> {
    server.fixture.asked().iter().filter(|q| q.contains("Replace it with moi's own?")).map(|q| flat(q)).collect()
}

fn ran(server: &Server, line: &str) -> usize {
    server.fixture.commands_run().iter().filter(|c| c.as_str() == line).count()
}

/// One question, with what does not fit and what it costs. A yes installs moi's own Homepage, with
/// a card for every app with a name at home, and stops and removes the old container.
#[test]
fn a_homepage_of_the_owners_that_does_not_fit_is_asked_about_once_and_a_yes_puts_mois_own_in_its_place() {
    let server = on_with_a_homepage_that_does_not_fit("cards-replace-yes");
    server.fixture.answer("y");
    server.fixture.answer("");
    let (out, open) = init(&server, Answers::default(), false, false);
    let asked = replace_questions(&server);
    assert_eq!(asked.len(), 1, "{:?}", server.fixture.asked());
    let q = &asked[0];
    assert!(q.contains("Homepage in the container dash, which is yours"), "{q}");
    assert!(q.contains("it keeps its configuration inside its container, not in a directory of this server, so moi cannot write a card into it, and what you set up in it is gone whenever its container is made again."), "{q}");
    assert!(
        q.contains(
            "moi stops and removes the container dash, then installs its own Homepage in /opt/services/homepage"
        ),
        "{q}"
    );
    assert!(q.contains("makes what is moi's again in it (a card for every app with a name at home). The names, the cards, the monitors and the checks that lead to dash lead to moi's own afterwards."), "{q}");
    assert!(q.contains("copy it out first if you want it (`docker cp dash:/app/config ./homepage-config`)"), "{q}");
    assert!(q.contains("Not moved: your own cards, bookmarks, widgets and settings."), "{q}");
    assert!(q.contains("the container dash does not come back by itself"), "{q}");
    assert!(open.is_empty(), "{open:?}\n{out}");
    assert_eq!(ran(&server, UP), 1);
    let requests = server.fixture.docker_requests();
    assert!(requests.iter().any(|r| r == "POST /containers/dash/stop"), "{requests:?}");
    assert!(requests.iter().any(|r| r == "DELETE /containers/dash?force=true"), "{requests:?}");
    let cards = server.host.read_to_string(Path::new("/opt/services/homepage/config/services.yaml")).unwrap();
    for name in ["jellyfin.home", "sonarr.home", "notes.home"] {
        assert!(cards.contains(&format!("href: http://{name}\n")), "{cards}");
    }
}

/// What named the owner's Homepage names moi's own after the yes: the name at home it had stays
/// (`dash.home`, not a new one after the new container), the public name keeps everything but
/// where its route leads, and the probe of the services check asks the new container.
#[test]
fn what_named_the_old_homepage_names_mois_own_after_it_is_replaced() {
    let server = on_with_a_homepage_that_does_not_fit("cards-replace-follow");
    let text = server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    let with = format!(
        "{text}\n[checks.services]\nenabled = true\nnetwork = \"web\"\nhttp = [\n  {{ name = \"start page\", target = \"dash\", path = \"3000/api/healthcheck\" }},\n]\n"
    );
    server.host.write(Path::new("/etc/moi/moi.toml"), with.as_bytes(), 0o644).unwrap();
    let run = Run::new(&server);
    let mut names = the_three();
    names.push(entry("dash", "dash.home", "Homepage", 3000));
    names.push(Entry { public: true, ..entry("dash", "start.example.com", "Homepage", 3000) });
    run.names(names);
    server.fixture.answer("y");
    server.fixture.answer("");
    let (out, open) = init(&server, Answers::default(), false, false);
    assert!(open.is_empty(), "{open:?}\n{out}");
    let book = Book::load(&run.db);
    let to = To::Container { name: homepage::CONTAINER.into(), port: 3000 };
    for name in ["dash.home", "start.example.com"] {
        let entry = book.entry(name).unwrap_or_else(|| panic!("{name}: {:?}", book.names));
        assert_eq!((entry.container.as_str(), &entry.to), (homepage::CONTAINER, &to), "{name}");
    }
    assert_eq!(book.labels.get(homepage::CONTAINER).map(String::as_str), Some("dash"), "the name at home stays");
    let toml = server.host.read_to_string(Path::new("/etc/moi/moi.toml")).unwrap();
    assert!(
        toml.contains("{ name = \"start page\", target = \"homepage\", path = \"3000/api/healthcheck\" },"),
        "{toml}"
    );
    let requests = server.fixture.docker_requests();
    assert!(requests.iter().any(|r| r == "DELETE /containers/dash?force=true"), "{requests:?}");
    assert_eq!(ran(&server, UP), 1);
}

/// A no is remembered: never asked again, by `moi init` or `moi doctor --fix`, nothing is
/// installed or removed, and the Homepage moi cannot write into is no problem from then on.
#[test]
fn a_no_to_replacing_homepage_is_remembered_and_is_no_problem_afterwards() {
    let server = on_with_a_homepage_that_does_not_fit("cards-replace-no");
    let run = Run::new(&server);
    assert!(run.keep().unwrap().problem.is_some());
    server.fixture.answer("n");
    let (_, open) = init(&server, Answers::default(), false, false);
    assert_eq!(replace_questions(&server).len(), 1);
    assert!(open.is_empty(), "{open:?}");
    assert_eq!(ran(&server, UP), 0);
    assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
    let synced = run.keep().unwrap();
    assert_eq!((synced.homepage.as_deref(), synced.problem), (Some("dash"), None));
    let problems = facts(&run).problems;
    assert!(!problems.iter().any(|p| p.what.starts_with("Homepage: moi cannot write its cards")), "{problems:?}");
    assert!(!facts(&run).waiting.iter().any(|w| w.what.contains("does not fit moi")));
    let said = standing(&server, Answers::default());
    assert!(said.set.iter().any(|line| line.contains("stays as it is, as you chose")), "{said:?}");
    for _ in 0..3 {
        server.fixture.answer("y");
    }
    init(&server, Answers::default(), false, false);
    let mut out = Vec::new();
    let _ = cestmoi::cli::execute(&cestmoi::cli::parse(&["doctor", "--fix"]).unwrap(), server.host.clone(), &mut out);
    assert_eq!(replace_questions(&server).len(), 1, "{:?}", server.fixture.asked());
    assert_eq!(ran(&server, UP), 0);
}

/// Nobody at a terminal, or `--yes`: nothing is replaced, and the question waits with its command,
/// in what init leaves open and on moi's screen. A Homepage whose configuration is in a directory
/// of this server fits, and is never asked about.
#[test]
fn without_a_terminal_a_homepage_that_does_not_fit_is_left_as_it_is_and_one_that_fits_is_never_asked_about() {
    let server = on_with_a_homepage_that_does_not_fit("cards-replace-nobody");
    for yes in [false, true] {
        let (_, open) = init(&server, Answers::default(), yes, false);
        assert_eq!(server.fixture.asked(), Vec::<String>::new());
        assert_eq!(ran(&server, UP), 0);
        assert!(server.fixture.docker_requests().iter().all(|r| r.starts_with("GET ")));
        assert!(
            open.iter().any(|line| line
                == "Homepage in the container dash is yours and does not fit moi (it keeps its configuration inside its container, not in a directory of this server): whether moi's own replaces it is asked by `moi init homepage` at a terminal (or `--homepage-own`)"),
            "{open:?}"
        );
    }
    let run = Run::new(&server);
    let waiting = facts(&run).waiting;
    assert!(
        waiting.iter().any(|w| w.command == "moi init homepage" && w.what.contains("does not fit moi")),
        "{waiting:?}"
    );

    let fits = open("cards-replace-fits", true, Some(true));
    let run = Run::new(&fits);
    run.db.set_setting(group::ASKED, "yes");
    run.names(the_three());
    fits.fixture.answer("y");
    init(&fits, Answers::default(), false, false);
    assert_eq!(replace_questions(&fits), Vec::<String>::new());
    assert!(!facts(&run).waiting.iter().any(|w| w.what.contains("does not fit moi")));
}
