//! Homepage's cards (ARCHITECTURE.md § Homepage): finding a running one, reading `services.yaml`, and
//! the three changes, on the example files of `tests/fixtures/homepage/` and on random ones; what is
//! refused and how that reads; the files of a new install.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use crate::common;

use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use cestmoi::docker::Docker;
use cestmoi::homepage::{self, Card, Config, Drive, Error, First, Group, Homepage, MARK, Refused, Weather, services};
use cestmoi::host::{FixtureHost, Host, RealHost};
use serde_json::json;

fn examples() -> Vec<(String, String)> {
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/homepage");
    let mut names: Vec<String> = std::fs::read_dir(&dir)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .filter(|n| n.ends_with(".yaml"))
        .collect();
    names.sort();
    assert!(names.len() >= 10, "ten or more different files");
    names.into_iter().map(|n| (n.clone(), std::fs::read_to_string(dir.join(n)).unwrap())).collect()
}

fn expected(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/expected").join(name)
}

/// Every card in the order of the file, with the names of the groups it stands in.
fn cards(groups: &[Group]) -> Vec<(String, Card)> {
    fn walk(groups: &[Group], path: &str, out: &mut Vec<(String, Card)>) {
        for group in groups {
            let path = format!("{path}/{}", group.name);
            out.extend(group.cards.iter().map(|c| (path.clone(), c.clone())));
            walk(&group.groups, &path, out);
        }
    }
    let mut out = Vec::new();
    walk(groups, "", &mut out);
    out.sort_by_key(|(_, card)| card.line);
    out
}

/// The cards without their lines: what must stay the same when another card comes or goes.
fn placeless(groups: &[Group]) -> Vec<(String, Card)> {
    cards(groups).into_iter().map(|(path, card)| (path, Card { line: 0, ..card })).collect()
}

fn read(text: &str) -> services::Services {
    services::parse(text).unwrap_or_else(|e| panic!("{e}"))
}

/// The lines of `new` that are not in `old`, when `new` is `old` with lines put in; `None` when a line
/// of `old` is gone or changed. (Line endings aside: the last line of a file may have none.)
fn only_added<'a>(old: &str, new: &'a str) -> Option<Vec<&'a str>> {
    let bare = |line: &str| line.trim_end_matches(['\r', '\n']).to_string();
    let mut old = old.split_inclusive('\n').peekable();
    let mut added = Vec::new();
    for line in new.split_inclusive('\n') {
        if old.peek().is_some_and(|o| bare(o) == bare(line)) {
            old.next();
        } else {
            added.push(line);
        }
    }
    old.next().is_none().then_some(added)
}

fn card(name: &str) -> Card {
    Card {
        name: name.to_string(),
        icon: Some("mdi-flask".to_string()),
        address: Some("http://added.example.com:8080/".to_string()),
        container: Some("added".to_string()),
        server: Some(homepage::DOCKER_SERVER.to_string()),
        ..Card::default()
    }
}

#[test]
fn every_example_is_read_with_its_groups_cards_and_lines() {
    let mut out = String::new();
    for (name, text) in examples() {
        let services = read(&text);
        writeln!(out, "{name}").unwrap();
        for (path, card) in cards(services.groups()) {
            write!(out, "  {:>3} {path}/{}", card.line, card.name).unwrap();
            let fields = [("href", &card.address), ("icon", &card.icon), ("server", &card.server)];
            let more = [("container", &card.container), ("siteMonitor", &card.site_monitor)];
            for (key, value) in fields.into_iter().chain(more) {
                if let Some(value) = value {
                    write!(out, " {key}={value}").unwrap();
                }
            }
            out.push('\n');
        }
    }
    common::assert_golden(&expected("homepage-read.txt"), &out);
}

#[test]
fn a_card_added_to_each_group_of_each_example_adds_its_lines_only_and_goes_without_a_trace() {
    for (name, text) in examples() {
        let before = read(&text);
        let mut groups: Vec<String> = before.groups().iter().map(|g| g.name.clone()).collect();
        groups.dedup();
        groups.push("A Group Nobody Has".to_string());
        for group in groups {
            let new = card("Added: by the test");
            let added = before.add(&group, &new).unwrap();
            // one line of another's may change: a group written as an empty list loses its `[]`
            let empty_list = text.contains(&format!("- {group}: []"));
            let opened = text.replacen(&format!("- {group}: []"), &format!("- {group}:"), 1);
            let lines =
                only_added(&opened, &added).unwrap_or_else(|| panic!("{name}, {group}: a line of the file changed"));
            let made = !before.groups().iter().any(|g| g.name == group);
            // the endings of the file are the endings of the new lines
            let windows = text.contains("\r\n");
            assert_eq!(added.matches("\r\n").count(), if windows { added.matches('\n').count() } else { 0 }, "{name}");
            assert_eq!(added.ends_with('\n'), text.ends_with('\n'), "{name}: the end of the last line");
            let own: Vec<&str> = lines.iter().map(|l| l.trim()).filter(|l| !l.is_empty()).collect();
            let mut want = vec![
                "- \"Added: by the test\":".to_string(),
                "icon: mdi-flask".to_string(),
                "href: http://added.example.com:8080/".to_string(),
                "server: docker".to_string(),
                "container: added".to_string(),
            ];
            if made {
                want.insert(0, format!("- {group}: # {MARK}"));
            }
            assert_eq!(own, want, "{name}, {group}");
            assert!(!(made && empty_list));

            let after = read(&added);
            let (path, there) = cards(after.groups()).into_iter().find(|(_, c)| c.name == new.name).unwrap();
            assert_eq!(path, format!("/{group}"));
            assert_eq!(Card { line: 0, ..there.clone() }, new, "{name}, {group}");
            let others: Vec<_> = placeless(after.groups()).into_iter().filter(|(_, c)| c.name != new.name).collect();
            assert_eq!(others, placeless(before.groups()), "{name}, {group}");
            // it is the last of the first group of that name
            let first = after.groups().iter().find(|g| g.name == group).unwrap();
            assert_eq!(first.cards.last().map(|c| c.line), Some(there.line), "{name}, {group}");
            assert_eq!(first.ours, made, "{name}, {group}");

            // another address: one line differs, and nothing else
            let moved = after.set_address(there.line, "https://moved.example.com/").unwrap();
            let differing: Vec<(&str, &str)> = added.lines().zip(moved.lines()).filter(|(a, b)| a != b).collect();
            assert_eq!(added.lines().count(), moved.lines().count());
            assert_eq!(differing.len(), 1, "{name}, {group}");
            assert_eq!(differing[0].1.trim(), "href: https://moved.example.com/");
            let again = read(&moved);
            let (_, there) = cards(again.groups()).into_iter().find(|(_, c)| c.name == new.name).unwrap();
            assert_eq!(there.address.as_deref(), Some("https://moved.example.com/"));

            assert_eq!(again.remove(there.line).unwrap(), text, "{name}, {group}: the bytes it had");
        }
    }
}

#[test]
fn another_address_for_each_card_of_each_example_changes_that_card_only() {
    for (name, text) in examples() {
        let before = read(&text);
        for (_, card) in cards(before.groups()) {
            let changed = before.set_address(card.line, "https://new.example.com/a?b=c").unwrap();
            let after = read(&changed);
            let mut want = placeless(before.groups());
            let index = cards(before.groups()).iter().position(|(_, c)| c.line == card.line).unwrap();
            want[index].1.address = Some("https://new.example.com/a?b=c".to_string());
            assert_eq!(placeless(after.groups()), want, "{name}, line {}", card.line);

            let old: Vec<&str> = text.split_inclusive('\n').collect();
            let new: Vec<&str> = changed.split_inclusive('\n').collect();
            let differing: Vec<&&str> = new.iter().filter(|l| !old.contains(l)).collect();
            assert_eq!(differing.len(), 1, "{name}, line {}: one line of the card", card.line);
            assert!(differing[0].contains("https://new.example.com/a?b=c"));
            assert!(new.len() == old.len() || new.len() == old.len() + 1);
            if new.len() == old.len() {
                // the address stood there: the line keeps its indentation, quotes, comment and ending
                let at = new.iter().position(|l| !old.contains(l)).unwrap();
                let (was, is) = (old[at], new[at]);
                assert_eq!(was.len() - was.trim_start().len(), is.len() - is.trim_start().len());
                assert_eq!(was.ends_with("\r\n"), is.ends_with("\r\n"));
                assert_eq!(was.contains('"'), is.contains('"'), "{name}: {is}");
                assert_eq!(was.contains('\''), is.contains('\''), "{name}: {is}");
                assert_eq!(was.split(" # ").nth(1), is.split(" # ").nth(1), "{name}: its comment");
            }
            // the same address again changes nothing
            assert_eq!(after.set_address(card.line, "https://new.example.com/a?b=c").unwrap(), changed);
        }
    }
}

#[test]
fn each_card_of_each_example_is_removed_with_its_own_lines_and_no_other() {
    for (name, text) in examples() {
        let before = read(&text);
        for (index, (path, card)) in cards(before.groups()).into_iter().enumerate() {
            let removed = before.remove(card.line).unwrap();
            let after = read(&removed);
            let mut want = placeless(before.groups());
            want.remove(index);
            assert_eq!(placeless(after.groups()), want, "{name}, line {}", card.line);
            // a group stays, also when this was its only card
            let names = |groups: &[Group]| groups.iter().map(|g| g.name.clone()).collect::<Vec<_>>();
            assert_eq!(names(after.groups()), names(before.groups()), "{name}, {path}");
            /// The line of the group whose only entry is the card on this line.
            fn alone(groups: &[Group], line: usize) -> Option<usize> {
                groups.iter().find_map(|g| {
                    let only = g.cards.len() + g.groups.len() == 1 && g.cards.iter().any(|c| c.line == line);
                    if only { Some(g.line) } else { alone(&g.groups, line) }
                })
            }
            let only = alone(before.groups(), card.line);
            // the group's line changes when this was its only card: it is an empty list now, because
            // Homepage cannot show a group with nothing under it
            let closed: String = removed
                .split_inclusive('\n')
                .enumerate()
                .map(|(i, l)| if Some(i + 1) == only { l.replacen(": []", ":", 1) } else { l.to_string() })
                .collect();
            assert_eq!(only.is_some(), closed != removed, "{name}, line {}", card.line);
            let gone =
                only_added(&closed, &text).unwrap_or_else(|| panic!("{name}, line {}: a line changed", card.line));
            let first = gone.iter().find(|l| !l.trim().is_empty()).unwrap();
            assert!(
                first.trim_start().starts_with(&format!("- {}", &card.name[..1])) || first.contains(&card.name[..1]),
                "{name}: {first}"
            );
            // one piece of the file went: what stood before the card and what stood behind it are whole
            let before_it: usize = text.split_inclusive('\n').take(card.line - 1).map(str::len).sum();
            let kept_before = text[..before_it].trim_end();
            assert!(closed.starts_with(kept_before), "{name}, line {}", card.line);
            assert!(
                text.ends_with(closed[kept_before.len()..].trim_start_matches(['\r', '\n'])),
                "{name}, line {}",
                card.line
            );
            // comments between cards are nobody's card
            let comments = |t: &str| {
                t.lines().filter(|l| l.trim_start().starts_with("# ") && !l.contains("still the text")).count()
            };
            assert_eq!(comments(&removed), comments(&text), "{name}: a comment went with the card");
        }
    }
}

#[test]
fn a_group_left_empty_stays_as_an_empty_list_and_takes_a_card_again() {
    let text =
        "- Mine:\n    - Only:\n        href: http://one.example.com/\n\n- Other:\n    - B:\n        href: http://b/\n";
    let removed = read(text).remove(2).unwrap();
    assert_eq!(removed, "- Mine: []\n\n- Other:\n    - B:\n        href: http://b/\n");
    let back = read(&removed)
        .add("Mine", &Card { name: "Only".into(), address: Some("http://one.example.com/".into()), ..Card::default() });
    assert_eq!(back.unwrap(), text);
}

#[test]
fn a_group_moi_made_goes_with_its_last_card_and_stays_once_its_mark_is_gone() {
    let text = "- Theirs:\n    - A:\n        href: http://a/\n";
    let one = read(text).add("Services", &card("One")).unwrap();
    let two = read(&one).add("Services", &card("Two")).unwrap();
    assert!(two.contains(&format!("\n\n- Services: # {MARK}\n    - One:\n        icon")), "{two}");
    let services = read(&two);
    let line = |name: &str| cards(read(&two).groups()).into_iter().find(|(_, c)| c.name == name).unwrap().1.line;
    assert!(services.groups()[1].ours);
    // one of two: the group stays
    assert_eq!(services.remove(line("Two")).unwrap(), one);
    let without_one = services.remove(line("One")).unwrap();
    assert!(without_one.contains("- Services: #"));
    let last = cards(read(&without_one).groups()).pop().unwrap().1;
    assert_eq!(read(&without_one).remove(last.line).unwrap(), text);

    // the owner took the comment away: the group is theirs and stays
    let theirs = one.replace(&format!(" # {MARK}"), "");
    let kept = read(&theirs).remove(line("One")).unwrap();
    assert_eq!(kept, "- Theirs:\n    - A:\n        href: http://a/\n\n- Services: []\n");
}

#[test]
fn the_first_card_of_a_file_without_groups() {
    let none = [
        "",
        "\n\n",
        "---\n",
        "# only a comment\n",
        "---\n# For configuration options\n\n",
        "# no end of line",
        "\u{feff}# after a mark\n",
    ];
    for text in none {
        let added = read(text).add("Services", &card("First")).unwrap();
        assert!(
            added.contains(&format!("- Services: # {MARK}\n    - First:\n        icon: mdi-flask\n")),
            "{text:?}: {added:?}"
        );
        assert_eq!(only_added(text, &added).map(|l| l.len()), Some(6), "{text:?}");
        let there = cards(read(&added).groups()).pop().unwrap().1;
        assert_eq!(read(&added).remove(there.line).unwrap(), text, "{text:?}");
    }
}

#[test]
fn names_and_values_are_written_so_that_they_read_back_the_same() {
    let awkward = [
        "plain",
        "with: a colon",
        "ends with colon:",
        "a # that is no comment",
        "\"quoted\" and 'single'",
        "- starts like a list",
        "{{HOMEPAGE_VAR_NAME}}",
        "[brackets]",
        "true",
        "null",
        "42",
        "1.5",
        "0x1f",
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
        "~",
        "a:b",
        "http://host:8080/path?x=1#frag",
    ];
    let mut text = String::from("- Group:\n    - Existing:\n        href: http://existing/\n");
    for value in awkward {
        let new = Card {
            name: value.to_string(),
            icon: Some(value.to_string()),
            address: Some(value.to_string()),
            container: Some(value.to_string()),
            server: Some(value.to_string()),
            site_monitor: Some(value.to_string()),
            line: 0,
        };
        text = read(&text).add(value, &new).unwrap();
        let services = read(&text);
        let group = services.groups().last().unwrap();
        assert_eq!(group.name, value);
        assert_eq!(Card { line: 0, ..group.cards[0].clone() }, new, "{value:?}");
        // and as the address of a card that has one in each kind of quotes
        for old in
            ["href: http://old/", "href: \"http://old/\"  # why", "href: 'http://old/'", "href:", "href:   # empty"]
        {
            let before = format!("- G:\n    - C:\n        {old}\n        description: stays\n");
            let after = read(&before).set_address(2, value).unwrap();
            assert_eq!(read(&after).groups()[0].cards[0].address.as_deref(), Some(value), "{old:?} {value:?}: {after}");
            assert_eq!(after.contains("# why"), old.contains("# why"));
            assert_eq!(after.contains("# empty"), old.contains("# empty"));
            assert!(after.ends_with("        description: stays\n"));
        }
    }
}

/// xorshift64: the same sequence everywhere, so a failure names an input that fails again.
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        usize::try_from(self.0 % n.max(1) as u64).unwrap()
    }
}

#[test]
fn whatever_is_added_and_removed_again_in_any_order_leaves_the_bytes_as_they_were() {
    let mut rng = Rng(0x9e37_79b9_7f4a_7c15);
    let words = [
        "Grafana",
        "it's",
        "a: b",
        "# hash",
        "Ünï",
        "x",
        "Services",
        "42",
        "{{HOMEPAGE_VAR_X}}",
        "long name with spaces",
    ];
    for (name, text) in examples() {
        let groups: Vec<String> = read(&text).groups().iter().map(|g| g.name.clone()).collect();
        for round in 0..40 {
            let mut now = text.clone();
            let mut mine: Vec<String> = Vec::new();
            let mut addresses: Vec<(usize, Option<String>)> = Vec::new();
            for step in 0..1 + rng.below(8) {
                match rng.below(5) {
                    // take one of the added away, not always the last one
                    0 if !mine.is_empty() => {
                        let gone = mine.remove(rng.below(mine.len()));
                        let line = cards(read(&now).groups()).into_iter().find(|(_, c)| c.name == gone).unwrap().1.line;
                        now = read(&now).remove(line).unwrap();
                    }
                    // another address for one of the file's own cards, put back at the end
                    1 => {
                        let all = cards(read(&now).groups());
                        let theirs: Vec<_> =
                            all.iter().enumerate().filter(|(_, (_, c))| !mine.contains(&c.name)).collect();
                        if let Some((_, (_, card))) = theirs.get(rng.below(theirs.len())) {
                            let index = cards(read(&text).groups())
                                .iter()
                                .position(|(_, c)| c.name == card.name && c.address == card.address);
                            if let (Some(index), Some(_)) = (index, &card.address)
                                && !addresses.iter().any(|(i, _)| *i == index)
                            {
                                addresses.push((index, card.address.clone()));
                                now = read(&now)
                                    .set_address(card.line, &format!("http://moved-{}.example.com/", rng.below(99)))
                                    .unwrap();
                            }
                        }
                    }
                    _ => {
                        let group = if rng.below(3) == 0 || groups.is_empty() {
                            format!("New {}", words[rng.below(words.len())])
                        } else {
                            groups[rng.below(groups.len())].clone()
                        };
                        let unique = format!("{} {round}-{step}", words[rng.below(words.len())]);
                        let mut new = Card { name: unique.clone(), ..Card::default() };
                        match rng.below(3) {
                            0 => new.site_monitor = Some(format!("http://{}/", rng.below(1000))),
                            1 => new.container = Some(words[rng.below(words.len())].to_string()),
                            _ => new.address = Some(words[rng.below(words.len())].to_string()),
                        }
                        if rng.below(2) == 0 {
                            new.icon = Some("icon.png".to_string());
                        }
                        now = read(&now).add(&group, &new).unwrap();
                        mine.push(unique);
                    }
                }
            }
            while !mine.is_empty() {
                let gone = mine.remove(rng.below(mine.len()));
                let line = cards(read(&now).groups()).into_iter().find(|(_, c)| c.name == gone).unwrap().1.line;
                now = read(&now).remove(line).unwrap();
            }
            for (index, address) in addresses {
                let line = cards(read(&now).groups())[index].1.line;
                let old_quotes = cards(read(&text).groups())[index].1.line;
                assert_eq!(line, old_quotes, "{name}, round {round}: the cards are on their lines again");
                now = read(&now).set_address(line, &address.unwrap()).unwrap();
            }
            assert_eq!(now, text, "{name}, round {round}");
        }
    }
}

#[test]
fn damaged_examples_are_read_or_refused_and_never_half_changed() {
    let mut rng = Rng(0x2545_f491_4f6c_dd1d);
    for (name, text) in examples() {
        for _ in 0..300 {
            let mut bytes = text.clone().into_bytes();
            for _ in 0..=rng.below(2) {
                if bytes.is_empty() {
                    break;
                }
                let at = rng.below(bytes.len());
                match rng.below(5) {
                    0 => bytes.truncate(at),
                    1 => bytes[at] = b"[]{}:\"'#-\t\r\n |>&*"[rng.below(17)],
                    2 => {
                        bytes.remove(at);
                    }
                    3 => bytes.insert(at, b' '),
                    _ => {
                        let start = bytes[..at].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
                        let end = bytes[at..].iter().position(|b| *b == b'\n').map_or(bytes.len(), |i| at + i + 1);
                        bytes.drain(start..end);
                    }
                }
            }
            let Ok(damaged) = String::from_utf8(bytes) else { continue };
            let Ok(services) = services::parse(&damaged) else { continue };
            // what it took for understood, it can change and put back
            let added = services.add("Damaged", &card("Probe")).unwrap_or_else(|e| panic!("{name}: {e}\n{damaged}"));
            let probe = cards(read(&added).groups()).into_iter().find(|(_, c)| c.name == "Probe").unwrap().1;
            assert_eq!(read(&added).remove(probe.line).unwrap(), damaged, "{name}");
        }
    }
}

#[test]
fn what_is_not_understood_is_refused_with_the_line_where_the_reading_stopped() {
    let cases = [
        ("a mapping, not a list", "Group:\n  - Card:\n      href: http://a/\n"),
        ("a tab", "- Group:\n\t- Card:\n\t\thref: http://a/\n"),
        ("a second document", "- Group:\n    - Card:\n        href: http://a/\n---\n- Other:\n"),
        ("a list on one line", "- Group: [{Card: {href: http://a/}}]\n"),
        ("a value behind the group", "- Group: something\n"),
        ("a card that is not `name:`", "- Group:\n    - just a text\n"),
        ("the keys beside the name", "- Group:\n    - Emby:\n      icon: emby.png\n      href: http://emby/\n"),
        ("a card in place of a group", "- Card:\n    href: http://a/\n"),
        ("crooked entries", "- Group:\n    - A:\n        href: http://a/\n   - B:\n        href: http://b/\n"),
        ("crooked groups", "- Group:\n    - A:\n        href: http://a/\n - Other:\n"),
        ("a text over two lines", "- Group:\n    - A:\n        description: \"it goes\n          on\"\n"),
        ("an address over two lines", "- Group:\n    - A:\n        href: http://a/\n          and/more\n"),
        ("an address in a block", "- Group:\n    - A:\n        href: >-\n          http://a/\n"),
        ("an address by reference", "- Group:\n    - A:\n        href: *address\n"),
        ("brackets over two lines", "- Group:\n    - A:\n        fields: [\"a\",\n          \"b\"]\n"),
        ("a key twice", "- Group:\n    - A:\n        href: http://a/\n        href: http://b/\n"),
        ("an anchor on a name", "- &group Group:\n    - A:\n        href: http://a/\n"),
        ("a `-` alone", "- Group:\n    -\n      A:\n        href: http://a/\n"),
        ("lines under an empty list", "- Group: []\n    - A:\n        href: http://a/\n"),
        ("an old Mac's line endings", "- Group:\r    - A:\r        href: http://a/\r"),
        ("a list under a card's name", "- Group:\n    - A:\n        href: http://a/\n        - b\n"),
    ];
    let mut out = String::new();
    let path = Path::new("/srv/homepage/config/services.yaml");
    for (what, text) in cases {
        let reason = services::parse(text).expect_err(what);
        let Refused::NotUnderstood { line, .. } = reason else { panic!("{what}: {reason}") };
        assert!(line >= 1 && line <= text.lines().count(), "{what}: line {line}");
        writeln!(out, "{what}:\n  {}\n", Error::Refused { path: path.to_path_buf(), reason }).unwrap();
    }
    common::assert_golden(&expected("homepage-refused.txt"), &out);

    let services = read("- Group:\n    - A:\n        href: http://a/\n");
    assert_eq!(services.remove(1), Err(Refused::NoCard(1)), "a group is not a card");
    assert_eq!(services.remove(3), Err(Refused::NoCard(3)));
    assert_eq!(services.set_address(9, "http://b/"), Err(Refused::NoCard(9)));
    assert_eq!(services.add("Group", &Card { name: "Only a name".into(), ..Card::default() }), Err(Refused::NoContent));
    assert_eq!(
        services.add("Group", &Card { address: Some("http://b/".into()), ..Card::default() }),
        Err(Refused::NoContent)
    );
}

#[test]
fn the_keys_and_passwords_of_widgets_appear_in_no_message() {
    let mut seen = 0;
    for (name, text) in examples() {
        let secrets: Vec<&str> = text
            .lines()
            .filter_map(|l| {
                l.trim()
                    .strip_prefix("key: ")
                    .or(l.trim().strip_prefix("password: "))
                    .or(l.trim().strip_prefix("X-Auth-Key: "))
            })
            .map(|s| s.trim_matches('"'))
            .filter(|s| !s.is_empty())
            .collect();
        seen += secrets.len();
        let mut said = format!("{:?}", read(&text));
        // the file cut short and broken on every line in turn: each refusal as it would be shown
        let lines: Vec<&str> = text.split_inclusive('\n').collect();
        for cut in 0..lines.len() {
            for breakage in ["\t", "  : [", "\"open", "- - x"] {
                let broken = format!(
                    "{}{}{breakage}\n{}",
                    lines[..cut].concat(),
                    lines[cut].trim_end(),
                    lines[cut + 1..].concat()
                );
                if let Err(reason) = services::parse(&broken) {
                    let error = Error::Refused { path: PathBuf::from("/config/services.yaml"), reason };
                    write!(said, "{error}\n{error:?}\n").unwrap();
                }
            }
        }
        for secret in secrets {
            assert!(!said.contains(secret), "{name}: {secret} is in a message");
        }
        assert!(!said.contains("FAKE"), "{name}");
    }
    assert!(seen > 20, "the examples have keys to look for: {seen}");
}

fn container(name: &str, image: &str, labelled: bool, env: &[&str], mounts: serde_json::Value) -> serde_json::Value {
    let labels = if labelled {
        json!({ "org.opencontainers.image.source": "https://github.com/gethomepage/homepage" })
    } else {
        json!({})
    };
    json!({ "Id": format!("id-{name}"), "Name": format!("/{name}"), "Config": { "Image": image, "Labels": labels, "Env": env }, "Mounts": mounts })
}

#[test]
fn a_running_homepage_is_found_by_its_image_with_the_hosts_side_of_its_configuration() {
    let host = Arc::new(FixtureHost::open(&common::fixture_dir("docker")).unwrap());
    let bind = |source: &str, destination: &str| json!({ "Type": "bind", "Source": source, "Destination": destination, "RW": true });
    let all = [
        // the directory is the mount
        container(
            "dash",
            "ghcr.io/gethomepage/homepage:v2.9.1",
            true,
            &["PORT=3000"],
            json!([bind("/srv/homepage/config", "/app/config")]),
        ),
        // a file is the mount, beside pictures
        container(
            "start",
            "ghcr.io/gethomepage/homepage@sha256:0123",
            true,
            &[],
            json!([
                bind("/opt/start/services.yaml", "/app/config/services.yaml"),
                bind("/opt/start/images", "/app/public/images")
            ]),
        ),
        // another directory inside, a volume, and an image under its old name without the label
        container(
            "old",
            "registry.example.com:5000/benphelps/homepage",
            false,
            &["HOMEPAGE_CONFIG_DIR=/data/conf"],
            json!([{ "Type": "volume", "Name": "old_data", "Source": "/var/lib/docker/volumes/old_data/_data", "Destination": "/data" }]),
        ),
        // nothing mounted
        container("bare", "gethomepage/homepage:latest", true, &[], json!([])),
        // called homepage, and is not one
        container("homepage", "nginx:1.27", false, &[], json!([bind("/srv/www", "/app/config")])),
        container("homepage-docs", "ghcr.io/example/not-gethomepage/homepage-docs:1", false, &[], json!([])),
    ];
    let list: Vec<_> = all.iter().map(|c| json!({ "Id": c["Id"], "Names": [c["Name"]] })).collect();
    host.set_docker("/containers/json", &serde_json::Value::Array(list).to_string());
    for c in &all {
        host.set_docker(&format!("/containers/{}/json", c["Id"].as_str().unwrap()), &c.to_string());
    }
    let h: Arc<dyn Host> = host.clone();
    let found = homepage::find(&Docker::new(h)).unwrap();
    let want = [
        ("dash", Config::Directory("/srv/homepage/config".into())),
        ("start", Config::File("/opt/start/services.yaml".into())),
        ("old", Config::Directory("/var/lib/docker/volumes/old_data/_data/conf".into())),
        ("bare", Config::Inside),
    ];
    let want: Vec<Homepage> =
        want.into_iter().map(|(name, config)| Homepage { container: name.to_string(), config }).collect();
    assert_eq!(found, want);

    let error = found[3].read(host.as_ref()).unwrap_err();
    assert_eq!(
        error.to_string(),
        "the configuration of the Homepage in container bare is not in a directory of this server"
    );
}

const SMALL: &str = "- Apps:\n    - Wiki:\n        href: http://wiki.example.com/\n        widget:\n          type: customapi\n          key: FAKE-key-of-a-widget\n";

#[test]
fn in_a_mounted_directory_the_file_is_replaced_whole_and_a_mounted_file_stays_the_same_file() {
    use std::io::{Read, Seek, SeekFrom};
    let root = common::scratch("homepage-write");
    std::fs::create_dir_all(root.join("dir")).unwrap();
    for file in ["dir/services.yaml", "single.yaml"] {
        std::fs::write(root.join(file), SMALL).unwrap();
        std::fs::set_permissions(root.join(file), std::os::unix::fs::PermissionsExt::from_mode(0o640)).unwrap();
    }
    let host = RealHost::with_root(&root);
    // What a container that was given the file holds: the file itself, not its name. Opened before the
    // change and read after it, it says whether the change went into that file or into a new one of
    // the same name. (Inode numbers do not say it: one that was set free is given out again.)
    let held = |file: &str| std::fs::File::open(root.join(file)).unwrap();
    let reads = |file: &mut std::fs::File| {
        let mut text = String::new();
        file.seek(SeekFrom::Start(0)).unwrap();
        file.read_to_string(&mut text).unwrap();
        text
    };

    let directory = Homepage { container: "a".into(), config: Config::Directory("/dir".into()) };
    let single = Homepage { container: "b".into(), config: Config::File("/single.yaml".into()) };
    for (homepage, file, replaced) in [(&directory, "dir/services.yaml", true), (&single, "single.yaml", false)] {
        let path = Path::new("/").join(file);
        let mut before = held(file);
        let new = Card { name: "Grafana".into(), site_monitor: Some("http://grafana:3000/".into()), ..Card::default() };
        homepage.add(&host, "Apps", &new).unwrap();
        let grown = host.read_to_string(&path).unwrap();
        assert_eq!(grown, format!("{SMALL}    - Grafana:\n        siteMonitor: http://grafana:3000/\n"));
        if replaced {
            assert_eq!(
                reads(&mut before),
                SMALL,
                "{file}: the old file is whole and as it was; a new one has its name"
            );
        } else {
            assert_eq!(reads(&mut before), grown, "{file}: the file the container holds is the one that changed");
        }
        let read = homepage.read(&host).unwrap();
        let there = &read.groups()[0].cards[1];
        assert_eq!((there.name.as_str(), there.line), ("Grafana", 7));
        let mut grown_file = held(file);
        homepage.set_address(&host, there, "https://grafana.example.com/").unwrap();
        let read = homepage.read(&host).unwrap();
        assert_eq!(read.groups()[0].cards[1].address.as_deref(), Some("https://grafana.example.com/"));
        // shorter again: nothing of the longer text is left behind it
        homepage.remove(&host, &read.groups()[0].cards[1]).unwrap();
        assert_eq!(host.read_to_string(&path).unwrap(), SMALL);
        if replaced {
            assert_eq!(reads(&mut grown_file), grown, "{file}: every change is a new file");
        } else {
            assert_eq!(reads(&mut before), SMALL, "{file}: still the file the container holds");
        }
        assert_eq!(host.metadata(&path).unwrap().mode, 0o640, "{file}: its mode");
        assert_eq!(std::fs::read_dir(root.join("dir")).unwrap().count(), 1, "nothing is left beside the file");
    }
}

#[test]
fn a_card_that_is_no_longer_where_it_was_read_is_not_touched() {
    let host = common::minimal_rw("homepage-moved");
    host.create_dir_all(Path::new("/srv/hp"), 0o755).unwrap();
    let path = Path::new("/srv/hp/services.yaml");
    host.write(path, SMALL.as_bytes(), 0o644).unwrap();
    let homepage = Homepage { container: "a".into(), config: Config::Directory("/srv/hp".into()) };
    let wiki = homepage.read(host.as_ref()).unwrap().groups()[0].cards[0].clone();

    // the owner put a card above it in the meantime
    let edited = SMALL.replace("    - Wiki:", "    - Other:\n        href: http://other/\n    - Wiki:");
    host.write(path, edited.as_bytes(), 0o644).unwrap();
    for result in [homepage.remove(host.as_ref(), &wiki), homepage.set_address(host.as_ref(), &wiki, "http://new/")] {
        let error = result.unwrap_err();
        assert_eq!(
            error.to_string(),
            "/srv/hp/services.yaml has changed since it was read: no card \"Wiki\" begins on line 2 any more. Read it again"
        );
    }
    assert_eq!(host.read_to_string(path).unwrap(), edited);

    // and a file that is not understood is not changed, by any of the three
    let broken = format!("{edited}\t- Broken:\n");
    host.write(path, broken.as_bytes(), 0o644).unwrap();
    let error = homepage.add(host.as_ref(), "Apps", &card("New")).unwrap_err();
    assert_eq!(
        error.to_string(),
        "/srv/hp/services.yaml, line 9: a tab in the indentation. moi changes this file only when it understands all of it: nothing was changed"
    );
    assert!(homepage.read(host.as_ref()).is_err());
    assert_eq!(host.read_to_string(path).unwrap(), broken);
}

fn first_for_the_test_server() -> First {
    First {
        server: "myserver".to_string(),
        model: "Example Model 7".to_string(),
        drives: Vec::new(),
        // its name at home, and the published port the integration stage asks it on
        hosts: vec!["homepage.home".to_string(), "localhost:3005".to_string()],
        listen: Some("127.0.0.1:3005".to_string()),
        network: None,
        search: "duckduckgo".to_string(),
        swarm: false,
        weather: None,
    }
}

fn assert_first(dir: &str, from: &First) -> Vec<(&'static str, String)> {
    let files = homepage::first(from);
    for (path, text) in &files {
        common::assert_golden(&expected(dir).join(path), text);
    }
    let on_disk = |d: &Path| std::fs::read_dir(d).map(|entries| entries.count()).unwrap_or(0);
    let count = on_disk(&expected(dir)) - 3
        + on_disk(&expected(dir).join("config"))
        + on_disk(&expected(dir).join("images"))
        + on_disk(&expected(dir).join("icons"));
    assert_eq!(count, files.len(), "{dir} holds what the module writes and nothing else");
    files
}

#[test]
fn the_first_configuration_holds_nothing_but_what_the_caller_gave() {
    // these files are also what `scripts/it-services.sh` starts a real Homepage from
    let files = assert_first("homepage-first", &first_for_the_test_server());
    let all: String = files.iter().map(|(_, text)| text.as_str()).collect();
    // no address but the proxy's socket path and the caller's, nothing fetched from anywhere
    for line in all.lines().filter(|l| l.contains("http") || l.contains("//")) {
        assert!(line.contains("http://www.w3.org/2000/svg"), "{line}");
    }
    let file = |name: &str| files.iter().find(|(path, _)| *path == name).unwrap().1.clone();
    let compose = file("compose.yaml");
    assert!(
        compose.contains("image: ghcr.io/gethomepage/homepage:v") && compose.contains("docker-socket-proxy:v"),
        "pinned versions"
    );
    assert!(!compose.contains("latest"));
    assert_eq!(compose.matches("com.centurylinklabs.watchtower.enable: \"false\"").count(), 2);
    assert!(compose.contains("HOMEPAGE_ALLOWED_HOSTS: \"homepage.home,localhost:3005\""));
    assert!(compose.contains("POST: 0") && !compose.contains("SERVICES: 1"));
    // Docker's socket goes to the proxy, and to nothing else
    let (homepage_part, proxy_part) = compose.split_once("  docker-proxy:\n").unwrap();
    assert!(
        !homepage_part.contains("docker.sock") && proxy_part.contains("/var/run/docker.sock:/var/run/docker.sock:ro")
    );
    assert!(!proxy_part.contains("ports:"));

    // moi reads its own first file, and the Services group takes a card and gives it back
    let text = file("config/services.yaml");
    let services = read(&text);
    assert_eq!(services.groups().iter().map(|g| g.name.as_str()).collect::<Vec<_>>(), [homepage::GROUP, "myserver"]);
    assert_eq!(services.groups()[1].cards[0].name, "Example Model 7");
    let added = services.add(homepage::GROUP, &card("Wiki")).unwrap();
    let there = read(&added).groups()[0].cards[0].clone();
    assert_eq!(read(&added).remove(there.line).unwrap(), text);
}

#[test]
fn the_first_configuration_with_drives_a_swarm_and_names_that_need_quotes() {
    let from = First {
        server: "box: the #1".to_string(),
        model: "ACME \"Mini\" 5".to_string(),
        drives: vec![
            Drive { name: "Backup".to_string(), mount: "/mnt/backup".into(), size: "3.6 TB".to_string() },
            Drive { name: "media: films".to_string(), mount: "/mnt/with space".into(), size: String::new() },
        ],
        hosts: vec!["home.example.com".to_string(), "192.0.2.7:8080".to_string()],
        listen: Some("8080".to_string()),
        network: None,
        search: "brave".to_string(),
        swarm: true,
        weather: None,
    };
    let files = assert_first("homepage-first-drives", &from);
    let file = |name: &str| files.iter().find(|(path, _)| *path == name).unwrap().1.clone();
    let services = read(&file("config/services.yaml"));
    let server = &services.groups()[1];
    assert_eq!(server.name, "box: the #1");
    let names: Vec<&str> = server.cards.iter().map(|c| c.name.as_str()).collect();
    assert_eq!(names, ["ACME \"Mini\" 5", "Backup", "media: films"]);
    // a drive's size is what the caller read off the disk, and is left out where it is not known
    let text = file("config/services.yaml");
    assert!(
        text.contains("description: \"3.6 TB, /mnt/backup\"\n") && text.contains("description: \"/mnt/with space\"\n")
    );
    assert!(file("compose.yaml").contains("      - \"/mnt/with space:/mnt/with space:ro\"\n"));
    assert!(file("compose.yaml").contains("      SERVICES: 1\n      TASKS: 1\n      POST: 0\n"));
    assert!(file("config/docker.yaml").ends_with("docker:\n  host: docker-proxy\n  port: 2375\n  swarm: true\n"));
    assert!(file("config/widgets.yaml").ends_with("      - /\n      - \"/mnt/backup\"\n      - \"/mnt/with space\"\n"));
}

#[test]
fn the_first_configuration_moi_installs_is_on_the_shared_network_with_no_port_and_weather_only_for_a_place() {
    let from = First {
        hosts: vec!["homepage.home".to_string()],
        listen: None,
        network: Some("web".to_string()),
        weather: Some(Weather {
            place: "Springfield".to_string(),
            latitude: "39.80".to_string(),
            longitude: "-89.64".to_string(),
        }),
        ..first_for_the_test_server()
    };
    let files = assert_first("homepage-first-shared", &from);
    let file = |name: &str| files.iter().find(|(path, _)| *path == name).unwrap().1.clone();
    let compose = file("compose.yaml");
    assert!(!compose.contains("ports:"), "nothing is published: the proxy reaches it by name");
    assert!(compose.contains("      - shared\n      - docker\n") && !compose.contains("- default"));
    assert!(
        compose
            .ends_with("networks:\n  docker:\n    internal: true\n  shared:\n    name: \"web\"\n    external: true\n")
    );
    assert!(compose.contains("moi.made: \"homepage\"") && compose.contains("moi.made: \"homepage-docker-proxy\""));
    assert!(file("config/widgets.yaml").ends_with(
        "- openmeteo:\n    label: \"Springfield\"\n    latitude: 39.80\n    longitude: -89.64\n    units: metric\n    cache: 15\n"
    ));
    // without a place there is no weather, and the page asks no weather service
    let without = homepage::first(&First { weather: None, ..from });
    assert!(without.iter().all(|(_, text)| !text.contains("openmeteo") && !text.contains("latitude")));
}
