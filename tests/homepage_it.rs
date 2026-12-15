//! Homepage's cards against the real things (ARCHITECTURE.md § Homepage): a Homepage that runs from the
//! first configuration, one that has only its `services.yaml` mounted, one of an owner's that was there
//! before moi and gets moi's cards (§ Homepage cards), and a full YAML reader as the judge of what a
//! change means. `scripts/it-services.sh` starts the three and names them in `MOI_IT_*`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use cestmoi::homepage::{self, Card, Config, Group, Homepage, services};
use cestmoi::host::{Host, RealHost};
use serde_json::{Value, json};

/// `GET` from a service of the integration job: status and body.
fn get(base: &str, path: &str) -> (u16, String) {
    let authority = base.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = std::net::TcpStream::connect(authority).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {authority}\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    let (head, body) = response.split_once("\r\n\r\n").unwrap_or((&response, ""));
    (head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0), body.to_string())
}

/// `GET` from a service of the integration job under another name in `Host`: the status.
fn status_as(base: &str, path: &str, name: &str) -> u16 {
    let authority = base.trim_start_matches("http://").trim_end_matches('/');
    let mut stream = std::net::TcpStream::connect(authority).unwrap();
    write!(stream, "GET {path} HTTP/1.0\r\nHost: {name}\r\n\r\n").unwrap();
    let mut response = String::new();
    stream.read_to_string(&mut response).unwrap();
    response.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0)
}

/// The names the Homepage of the first configuration is asked under to be refused.
const REFUSED: [&str; 2] = ["other.example.com", "homepage.home.example.com"];

#[test]
#[ignore = "needs MOI_IT services (a Homepage from the first configuration at MOI_IT_HOMEPAGE_URL)"]
fn the_homepage_moi_installs_answers_to_its_names_and_refuses_any_other() {
    let url = std::env::var("MOI_IT_HOMEPAGE_URL").expect("MOI_IT_HOMEPAGE_URL");
    // the compose file names homepage.home and the published port, as moi writes it: no "*"
    for path in ["/", "/api/services", "/api/healthcheck"] {
        assert_eq!(status_as(&url, path, "homepage.home"), 200, "{path} as homepage.home");
        // a name somebody else's DNS points at this machine (DNS rebinding) is refused
        for name in REFUSED {
            assert_eq!(status_as(&url, path, name), 400, "{path} as {name}");
        }
    }
    // the one name it always answers to, which moi's install waits on
    assert_eq!(status_as(&url, "/api/healthcheck", "localhost:3000"), 200);
}

fn shown(base: &str) -> Value {
    let (status, body) = get(base, "/api/services");
    assert_eq!(status, 200, "{body}");
    serde_json::from_str(&body).unwrap()
}

#[test]
#[ignore = "needs MOI_IT services (a Homepage from the first configuration at MOI_IT_HOMEPAGE_URL, its files in MOI_IT_HOMEPAGE_DIR)"]
fn a_real_homepage_runs_from_the_first_configuration_and_shows_a_card_as_soon_as_it_is_added() {
    let url = std::env::var("MOI_IT_HOMEPAGE_URL").expect("MOI_IT_HOMEPAGE_URL");
    let dir = PathBuf::from(std::env::var("MOI_IT_HOMEPAGE_DIR").expect("MOI_IT_HOMEPAGE_DIR"));
    let host = RealHost::with_root(&dir);
    let homepage = Homepage { container: "homepage".into(), config: Config::Directory("/config".into()) };
    let file = Path::new("/config/services.yaml");
    let first = host.read_to_string(file).unwrap();

    // the page answers, under the title the caller gave
    let (status, page) = get(&url, "/");
    assert_eq!(status, 200);
    assert!(page.contains("<title") && page.contains("myserver"), "{page}");
    let (_, widgets) = get(&url, "/api/widgets");
    let widgets: Value = serde_json::from_str(&widgets).unwrap();
    let kinds: Vec<&str> = widgets.as_array().unwrap().iter().filter_map(|w| w["type"].as_str()).collect();
    assert_eq!(kinds, ["datetime", "search", "resources", "resources"]);
    assert_eq!(
        shown(&url),
        json!([{ "name": "myserver", "groups": [], "services": [
        { "name": "Example Model 7", "icon": "/icons/server.svg", "description": "Server", "weight": 100, "type": "service", "widgets": [] }
    ] }])
    );
    for picture in ["/images/background.svg", "/icons/server.svg", "/icons/drive.svg"] {
        assert_eq!(get(&url, picture).0, 200, "{picture}");
    }

    // a card for a container, and one for what is not a container: there at the next request, no restart
    let itself = Card {
        name: "Homepage".into(),
        icon: Some("/icons/server.svg".into()),
        address: Some(format!("{url}/")),
        container: Some("homepage".into()),
        server: Some(homepage::DOCKER_SERVER.into()),
        ..Card::default()
    };
    let site = Card {
        name: "The page: itself".into(),
        site_monitor: Some("http://localhost:3000/".into()),
        ..Card::default()
    };
    homepage.add(&host, homepage::GROUP, &itself).unwrap();
    homepage.add(&host, homepage::GROUP, &site).unwrap();
    let now = shown(&url);
    assert_eq!(now[0]["name"], homepage::GROUP, "{now}");
    let cards = now[0]["services"].as_array().unwrap();
    assert_eq!(cards.len(), 2, "{now}");
    assert_eq!(
        (&cards[0]["name"], &cards[0]["container"], &cards[0]["server"]),
        (&json!("Homepage"), &json!("homepage"), &json!("docker"))
    );
    assert_eq!(
        (&cards[1]["name"], &cards[1]["siteMonitor"]),
        (&json!("The page: itself"), &json!("http://localhost:3000/"))
    );
    assert_eq!(now[1]["name"], "myserver");

    // the container's state comes through the proxy that only lets reading through
    let (status, statuses) = get(&url, "/api/docker/statuses?server=docker");
    let statuses: Value = serde_json::from_str(&statuses).unwrap();
    assert_eq!(status, 200, "{statuses}");
    assert_eq!(statuses["statuses"]["homepage"]["status"], "running", "{statuses}");
    let (status, monitor) = get(&url, "/api/siteMonitor?groupName=Services&serviceName=The%20page%3A%20itself");
    assert_eq!(status, 200, "{monitor}");
    assert!(monitor.contains("\"status\":200"), "{monitor}");

    // another address, then both cards away: the file is the first one again, byte for byte
    let read = homepage.read(&host).unwrap();
    homepage.set_address(&host, &read.groups()[0].cards[1], "http://moved.example.com/").unwrap();
    assert_eq!(shown(&url)[0]["services"][1]["href"], "http://moved.example.com/");
    for name in ["Homepage", "The page: itself"] {
        let read = homepage.read(&host).unwrap();
        let card = read.groups()[0].cards.iter().find(|c| c.name == name).unwrap();
        homepage.remove(&host, card).unwrap();
    }
    assert_eq!(host.read_to_string(file).unwrap(), first);
    assert_eq!(shown(&url)[0]["name"], "myserver");

    // and Homepage had nothing to complain about, from its start to here, but the refusals the test
    // of its names asks for on purpose (the two run side by side against this Homepage)
    let log = host.read_to_string(Path::new("/config/logs/homepage.log")).unwrap();
    let refused = |line: &str| {
        REFUSED.iter().any(|name| line.ends_with(&format!("Host validation failed for: {name}. Hint: Set the HOMEPAGE_ALLOWED_HOSTS environment variable to allow requests from this host / port.")))
    };
    let complaints: Vec<&str> = log
        .lines()
        .filter(|line| !refused(line))
        .filter(|line| line.to_lowercase().contains("error") || line.to_lowercase().contains("warn"))
        .collect();
    assert!(complaints.is_empty(), "{complaints:#?}");
}

#[test]
#[ignore = "needs MOI_IT services (a Homepage with only services.yaml mounted at MOI_IT_HOMEPAGE_FILE_URL, the file at MOI_IT_HOMEPAGE_FILE)"]
fn a_real_homepage_with_only_its_services_file_mounted_sees_what_is_written_in_place() {
    let url = std::env::var("MOI_IT_HOMEPAGE_FILE_URL").expect("MOI_IT_HOMEPAGE_FILE_URL");
    let file = PathBuf::from(std::env::var("MOI_IT_HOMEPAGE_FILE").expect("MOI_IT_HOMEPAGE_FILE"));
    let host = RealHost::with_root(file.parent().unwrap());
    let name = Path::new("/").join(file.file_name().unwrap());
    let before = host.read_to_string(&name).unwrap();
    let inode = host.metadata(&name).unwrap().inode;
    let homepage = Homepage { container: "moi-it-homepage-file".into(), config: Config::File(name.clone()) };
    let names = |shown: &Value| -> Vec<String> {
        let groups = shown.as_array().unwrap().iter();
        groups
            .flat_map(|g| g["services"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()))
            .collect()
    };
    let at_first = names(&shown(&url));

    let new = Card {
        name: "Written in place".into(),
        address: Some("http://in-place.example.com/".into()),
        ..Card::default()
    };
    homepage.add(&host, "A Group Of Moi's", &new).unwrap();
    assert_eq!(host.metadata(&name).unwrap().inode, inode, "the file the container holds");
    let mut with_it = at_first.clone();
    with_it.push("Written in place".to_string());
    assert_eq!(names(&shown(&url)), with_it);

    // a rename into its place is what the container would not have seen
    let read = homepage.read(&host).unwrap();
    let card = read.groups().last().unwrap().cards[0].clone();
    homepage.remove(&host, &card).unwrap();
    assert_eq!(host.read_to_string(&name).unwrap(), before);
    assert_eq!(names(&shown(&url)), at_first);
}

/// Every file of a directory but the cards and Homepage's own log, with its bytes.
fn others(dir: &Path) -> Vec<(PathBuf, Vec<u8>)> {
    let mut found = Vec::new();
    let mut todo = vec![dir.to_path_buf()];
    while let Some(next) = todo.pop() {
        for entry in std::fs::read_dir(&next).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                if path.file_name().is_some_and(|name| name != "logs") {
                    todo.push(path);
                }
            } else if path.file_name().is_some_and(|name| name != "services.yaml") {
                found.push((path.clone(), std::fs::read(&path).unwrap()));
            }
        }
    }
    found.sort();
    found
}

#[test]
#[ignore = "needs MOI_IT services (a Homepage of an owner's at MOI_IT_HOMEPAGE_OWNER_URL, its directory in MOI_IT_HOMEPAGE_OWNER_DIR)"]
fn in_a_homepage_that_was_there_before_moi_nothing_changes_but_moi_s_cards() {
    use cestmoi::homepage::cards::{self, Want};
    let url = std::env::var("MOI_IT_HOMEPAGE_OWNER_URL").expect("MOI_IT_HOMEPAGE_OWNER_URL");
    let dir = PathBuf::from(std::env::var("MOI_IT_HOMEPAGE_OWNER_DIR").expect("MOI_IT_HOMEPAGE_OWNER_DIR"));
    let host = RealHost::with_root(&dir);
    let homepage = Homepage { container: "moi-it-homepage-owner".into(), config: Config::Directory("/".into()) };
    let first = homepage.text(&host).unwrap();
    let before = shown(&url);
    let theirs = before.as_array().unwrap().len();
    let files = others(&dir);
    assert!(files.iter().any(|(path, _)| path.ends_with("settings.yaml")), "Homepage wrote its own files: {files:?}");
    // the Docker server is called what this Homepage calls it
    assert_eq!(homepage.docker_server(&host).as_deref(), Some("my-docker"));

    // the look, for a container with a name at home and for what is not a container
    let wants = [
        Want {
            container: "moi-it-homepage-owner".into(),
            name: "homepage.home".into(),
            title: "Homepage".into(),
            icon: Some("homepage.png".into()),
            monitor: None,
            siblings: Vec::new(),
        },
        Want {
            container: String::new(),
            name: "code.home".into(),
            title: "devbox".into(),
            icon: Some("vscode.png".into()),
            // what answers on this network without waking anything: Homepage's own health address
            monitor: Some("http://localhost:3000/api/healthcheck".into()),
            siblings: Vec::new(),
        },
    ];
    let plan = cards::plan(&first, &wants, &[], homepage.docker_server(&host).as_deref()).unwrap();
    homepage.replace(&host, &first, &plan.text).unwrap();
    let now = shown(&url);
    let groups = now.as_array().unwrap();
    // every group and card of the owner's is what it was, in its place; moi's group stands behind them
    assert_eq!(groups[..theirs], before.as_array().unwrap()[..], "{now}");
    assert_eq!((groups.len(), &groups[theirs]["name"]), (theirs + 1, &json!(homepage::GROUP)), "{now}");
    let mine = groups[theirs]["services"].as_array().unwrap();
    assert_eq!(
        (&mine[0]["name"], &mine[0]["href"], &mine[0]["container"], &mine[0]["server"], &mine[0]["icon"]),
        (
            &json!("Homepage"),
            &json!("http://homepage.home"),
            &json!("moi-it-homepage-owner"),
            &json!("my-docker"),
            &json!("homepage.png")
        )
    );
    assert_eq!(
        (&mine[1]["name"], &mine[1]["href"], &mine[1]["siteMonitor"]),
        (&json!("devbox"), &json!("http://code.home"), &json!("http://localhost:3000/api/healthcheck"))
    );
    // the dot of a container's card is Docker's word, that of the other card the site's answer
    let (status, statuses) = get(&url, "/api/docker/statuses?server=my-docker");
    let statuses: Value = serde_json::from_str(&statuses).unwrap();
    assert_eq!(status, 200, "{statuses}");
    assert_eq!(statuses["statuses"]["moi-it-homepage-owner"]["status"], "running", "{statuses}");
    let (status, monitor) = get(&url, "/api/siteMonitor?groupName=Services&serviceName=devbox");
    assert_eq!(status, 200, "{monitor}");
    assert!(monitor.contains("\"status\":200"), "{monitor}");
    // the next look finds its cards and writes nothing
    let again = cards::plan(&plan.text, &wants, &plan.kept, Some("my-docker")).unwrap();
    assert_eq!(again.text, plan.text);

    // both names go: the file is the owner's again byte for byte, and so is the page
    let gone = cards::plan(&plan.text, &[], &plan.kept, Some("my-docker")).unwrap();
    homepage.replace(&host, &plan.text, &gone.text).unwrap();
    assert_eq!(homepage.text(&host).unwrap(), first);
    assert_eq!(shown(&url), before);
    // and no other file of this Homepage was touched at any point
    assert_eq!(others(&dir), files);
}

/// What a full YAML reader makes of each text: PyYAML, after Homepage's own substitution of
/// `{{HOMEPAGE_VAR_…}}` (which is not YAML before it).
fn full_reader(texts: &[String]) -> Vec<Value> {
    const READER: &str = r#"
import json, re, sys, yaml
for path in sys.argv[1:]:
    text = open(path, newline="").read()
    text = re.sub(r"\{\{(HOMEPAGE_(?:VAR|FILE)_\w+)\}\}", r"\1", text)
    print(json.dumps(yaml.safe_load(text)))
"#;
    let dir = common::scratch("homepage-full-reader");
    let mut out = Vec::new();
    for (chunk, texts) in texts.chunks(200).enumerate() {
        let mut command = Command::new("python3");
        command.arg("-c").arg(READER);
        for (i, text) in texts.iter().enumerate() {
            let path = dir.join(format!("{chunk}-{i}.yaml"));
            std::fs::write(&path, text).unwrap();
            command.arg(path);
        }
        let output = command.output().expect("python3");
        assert!(output.status.success(), "python3 with PyYAML: {}", String::from_utf8_lossy(&output.stderr));
        let stdout = String::from_utf8(output.stdout).unwrap();
        out.extend(stdout.lines().map(|l| serde_json::from_str::<Value>(l).unwrap()));
    }
    assert_eq!(out.len(), texts.len());
    out
}

fn lines_of_cards(groups: &[Group], out: &mut Vec<usize>) {
    for group in groups {
        out.extend(group.cards.iter().map(|c| c.line));
        lines_of_cards(&group.groups, out);
    }
}

/// The list that holds the `nth` card of a document (in the order of the file), and its place in it.
fn nth_card<'a>(list: &'a mut Value, nth: &mut usize) -> Option<(&'a mut Value, usize)> {
    let mut found = None;
    for (i, entry) in list.as_array().into_iter().flatten().enumerate() {
        let inner = entry.as_object().unwrap().values().next().unwrap();
        if inner.is_array() {
            continue;
        }
        if *nth == 0 {
            found = Some(i);
            break;
        }
        *nth -= 1;
    }
    if let Some(i) = found {
        return Some((list, i));
    }
    for entry in list.as_array_mut().into_iter().flatten() {
        let inner = entry.as_object_mut().unwrap().values_mut().next().unwrap();
        if inner.is_array()
            && let Some(found) = nth_card(inner, nth)
        {
            return Some(found);
        }
    }
    None
}

/// What a change does to the document a full reader made of the file before it.
type Change = Box<dyn Fn(&mut Value)>;

#[test]
#[ignore = "needs python3 with PyYAML, which the integration stage installs"]
fn a_full_yaml_reader_reads_every_change_as_that_change_and_nothing_else() {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/homepage");
    let mut names: Vec<String> =
        std::fs::read_dir(&dir).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
    names.retain(|n| n.ends_with(".yaml"));
    names.sort();
    let awkward = [
        "plain",
        "with: a colon",
        "ends with colon:",
        "a # that is no comment",
        "\"quoted\" and 'single'",
        "- starts like a list",
        "[brackets]",
        "{braces}",
        "true",
        "Yes",
        "NO",
        "on",
        "null",
        "~",
        "42",
        "1.5",
        "0x1f",
        "1e3",
        "12:30",
        "1_000",
        "+1",
        ".5",
        "=",
        "<<",
        " spaces around ",
        "back\\slash",
        "tab\there",
        "two\nlines",
        "ünïcödé 😎",
        "*star",
        "&and",
        "!bang",
        "%percent",
        "@at",
        "`tick",
        "a:b",
        "http://host:8080/path?x=1#frag",
        "line\u{2028}separator",
        "next\u{85}line",
        "'",
        "\"",
        "#",
        "?",
        "-",
        ":",
        "",
    ];
    // every text to judge, with what the full reader must make of it
    let mut texts: Vec<String> = Vec::new();
    let mut wanted: Vec<(String, Change)> = Vec::new();
    let mut origin: Vec<usize> = Vec::new();
    for name in &names {
        let text = std::fs::read_to_string(dir.join(name)).unwrap();
        let before = services::parse(&text).unwrap();
        let base = texts.len();
        texts.push(text.clone());
        wanted.push((format!("{name} as it is"), Box::new(|_| {})));
        origin.push(base);

        let mut groups: Vec<String> = before.groups().iter().map(|g| g.name.clone()).collect();
        groups.dedup();
        groups.push("A New Group".to_string());
        for (i, group) in groups.into_iter().enumerate() {
            let word = awkward[(base + i) % awkward.len()].to_string();
            let name_of_card = if word.is_empty() { "empty".to_string() } else { word.clone() };
            let new = Card {
                name: name_of_card.clone(),
                icon: Some(word.clone()),
                address: Some(word.clone()),
                site_monitor: Some(word.clone()),
                ..Card::default()
            };
            texts.push(before.add(&group, &new).unwrap());
            origin.push(base);
            wanted.push((
                format!("{name}: a card {word:?} in {group}"),
                Box::new(move |doc: &mut Value| {
                    let entry = json!({ name_of_card.clone(): { "icon": word, "href": word, "siteMonitor": word } });
                    if doc.is_null() {
                        *doc = json!([]);
                    }
                    let list = doc.as_array_mut().unwrap();
                    match list.iter_mut().find(|g| g.as_object().unwrap().contains_key(&group)) {
                        Some(found) if found[&group].is_array() => found[&group].as_array_mut().unwrap().push(entry),
                        Some(found) => found[&group] = json!([entry]),
                        None => list.push(json!({ group.clone(): [entry] })),
                    }
                }),
            ));
        }
        let mut lines = Vec::new();
        lines_of_cards(before.groups(), &mut lines);
        for (nth, line) in lines.into_iter().enumerate() {
            let word = awkward[(base + nth) % awkward.len()].to_string();
            texts.push(before.set_address(line, &word).unwrap());
            origin.push(base);
            wanted.push((
                format!("{name}: the address {word:?} for the card on line {line}"),
                Box::new(move |doc: &mut Value| {
                    let (list, at) = nth_card(doc, &mut nth.clone()).unwrap();
                    let card = list[at].as_object_mut().unwrap().values_mut().next().unwrap();
                    if card.is_null() {
                        *card = json!({});
                    }
                    card["href"] = json!(word);
                }),
            ));
            texts.push(before.remove(line).unwrap());
            origin.push(base);
            wanted.push((
                format!("{name}: without the card on line {line}"),
                Box::new(move |doc: &mut Value| {
                    let (list, at) = nth_card(doc, &mut nth.clone()).unwrap();
                    list.as_array_mut().unwrap().remove(at);
                }),
            ));
        }
    }
    // every awkward text once as the name of a new group and of its card, and as each value
    let small = "- G:\n    - C:\n        href: http://c/\n";
    let base = texts.len();
    texts.push(small.to_string());
    wanted.push(("the small file as it is".to_string(), Box::new(|_| {})));
    origin.push(base);
    for word in awkward.into_iter().filter(|w| !w.is_empty()) {
        let new = Card {
            name: word.to_string(),
            icon: Some(word.to_string()),
            address: Some(word.to_string()),
            container: Some(word.to_string()),
            server: Some(word.to_string()),
            site_monitor: Some(word.to_string()),
            line: 0,
        };
        texts.push(services::parse(small).unwrap().add(word, &new).unwrap());
        origin.push(base);
        wanted.push((
            format!("a group and a card called {word:?}"),
            Box::new(move |doc: &mut Value| {
                let card =
                    json!({ "icon": word, "href": word, "server": word, "container": word, "siteMonitor": word });
                doc.as_array_mut().unwrap().push(json!({ word: [{ word: card }] }));
            }),
        ));
    }
    let read = full_reader(&texts);
    assert!(read.len() > 200, "{} texts", read.len());
    for (i, (what, change)) in wanted.iter().enumerate() {
        let mut want = read[origin[i]].clone();
        change(&mut want);
        assert_eq!(read[i], want, "{what}");
    }
}
