//! A full disk: what only reads still answers, for that is when it is asked.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;

use cestmoi::host::{FixtureHost, Host};

use crate::common;

/// Each command that only shows says what it says with room, though `moi.db` takes nothing.
#[test]
fn what_only_shows_still_answers() {
    let overlay = common::scratch("full-disk-reads");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    let moi = |args: &[&str]| {
        let mut out = Vec::new();
        let ran = cestmoi::cli::execute(&cestmoi::cli::parse(args).unwrap(), host.clone(), &mut out);
        (ran.err().map(|e| e.to_string()), String::from_utf8(out).unwrap())
    };
    let _ = moi(&["snapshot"]);
    let commands: &[&[&str]] = &[
        &["check"],
        &["check", "storage"],
        &["status"],
        &["doctor"],
        &["log"],
        &["diff"],
        &["audit"],
        &["clean"],
        &["keep", "--list"],
        &["data"],
        &["boot"],
        &["archive"],
        &["undo"],
        &["updates"],
        &["verify"],
        &["monitors", "list"],
        &["route", "list"],
        &["firewall", "status"],
        &["secret", "list"],
        &["config", "check"],
        &["apps"],
        &["metrics"],
        &["mcp", "grants"],
        &["app", "devices"],
        &["cloudflare", "status"],
        &["certificate", "status"],
        &["ssh", "status"],
        &["devbox", "status"],
        &["adguard", "status"],
    ];
    let before: Vec<_> = commands.iter().map(|c| moi(c)).collect();
    let db = cestmoi::state::StateDir::new("/var/lib/moi").open_db(host.as_ref()).unwrap();
    common::room(&fixture, db.conn(), false);
    let mut wrong = Vec::new();
    for (command, before) in commands.iter().zip(before) {
        let now = moi(command);
        let full = |(error, out): &(Option<String>, String)| {
            error.as_deref().unwrap_or_default().contains("disk is full") || (out.is_empty() && !before.1.is_empty())
        };
        if full(&now) {
            wrong.push(format!("{command:?}: {now:?}, and before {:?}", before.0));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// The way out: moi's archive is emptied on a disk with no room for a line about it.
#[test]
fn the_archive_can_be_emptied() {
    let overlay = common::scratch("full-disk-archive");
    let fixture = Arc::new(FixtureHost::open(&common::fixture_dir("atlas")).unwrap().with_overlay(&overlay).unwrap());
    let host: Arc<dyn Host> = fixture.clone();
    let state = cestmoi::state::StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();
    let old = std::path::Path::new("/var/lib/moi/archive/routes/2026-11-01T101500Z-wiki");
    host.create_dir_all(old, 0o700).unwrap();
    host.write(&old.join("wiki.yml"), &[b'x'; 3000], 0o600).unwrap();
    common::room(&fixture, db.conn(), false);
    fixture.answer("delete");
    let mut out = Vec::new();
    let clean = cestmoi::cli::parse(&["archive", "clean"]).unwrap();
    let ran = cestmoi::cli::execute(&clean, host.clone(), &mut out);
    let out = String::from_utf8(out).unwrap();
    assert!(!host.exists(old), "{:?} {out}", ran.err().map(|e| e.to_string()));
    assert!(out.contains("freeing 3 KiB"), "{out}");
}
