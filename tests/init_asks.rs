//! `moi init` asks for everything (ARCHITECTURE.md § Init).
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;

use std::collections::BTreeSet;

use cestmoi::config;
use cestmoi::host::FixtureHost;
use cestmoi::init::keys;

/// One entry in every list of tables, so that the schema asks for the keys inside them too.
const EVERY_LIST: &str = r#"
[[heal]]
name = "x"
[boot]
reach = [{ from = "x" }]
[[checks.custom]]
name = "x"
[checks.storage]
disks = [{ device = "/dev/sda" }]
[checks.services]
http = [{ name = "x" }]
exec = [{ name = "x" }]
"#;

#[test]
fn every_key_of_moi_toml_has_a_place_it_comes_from() {
    let host = FixtureHost::open(&common::fixture_dir("minimal")).unwrap();
    let (asked, lists) = config::keys(&host, EVERY_LIST);
    // a new list of tables must get an entry above, or its keys would go unseen here
    let unseen: Vec<&String> =
        lists.iter().filter(|list| !asked.iter().any(|key| key.starts_with(&format!("{list}[].")))).collect();
    assert!(
        unseen.is_empty(),
        "lists of tables without an entry in EVERY_LIST, so that their keys go unseen here: {unseen:#?}\nall keys: {asked:#?}"
    );
    // tables are not settings: what is listed are the keys that hold a value
    let settings: BTreeSet<&str> = asked
        .iter()
        .map(String::as_str)
        .filter(|key| {
            !asked.iter().any(|other| other.starts_with(&format!("{key}.")) || other.starts_with(&format!("{key}[].")))
        })
        .collect();
    let listed: BTreeSet<&str> = keys::KEYS.iter().map(|k| k.key).collect();
    let missing: Vec<&&str> = settings.difference(&listed).collect();
    assert!(
        missing.is_empty(),
        "these keys of moi.toml have no entry in init::keys::KEYS (does `moi init` ask for it, is its default right on any server, or does a command set it?):\n{missing:#?}"
    );
    let gone: Vec<&&str> = listed.difference(&settings).collect();
    assert!(gone.is_empty(), "init::keys::KEYS lists keys the schema does not read: {gone:#?}");
    assert_eq!(listed.len(), keys::KEYS.len(), "a key is listed twice");
}
