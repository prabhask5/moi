//! The router's port by UPnP (ARCHITECTURE.md § The house (The router port)) against the fake
//! gateway in `tests/fakes/igd.rs`: finding a router, the one port moi opens for devbox, keeping it
//! open, and leaving alone what somebody else mapped. A real gateway is in `tests/upnp_it.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used)]

mod common;
#[path = "fakes/igd.rs"]
mod fake;

use std::sync::Arc;

use cestmoi::devbox::router::{self, DESCRIPTION, EXTERNAL, LEASE, Standing};
use cestmoi::host::{FixtureHost, Host};
use cestmoi::state::StateDir;
use cestmoi::state::db::Db;
use cestmoi::upnp;
use fake::{FakeIgd, ROUTER, SERVER};

const GATEWAY_PORT: u16 = 2222;

fn server(test: &str) -> (Arc<FixtureHost>, Arc<dyn Host>, Db, FakeIgd) {
    let fixture = common::minimal_rw(test);
    let host: Arc<dyn Host> = fixture.clone();
    let state = StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();
    let igd = FakeIgd::new();
    igd.serve(&fixture);
    (fixture, host, db, igd)
}

/// The port as moi opens it after a yes.
fn opened(host: &Arc<dyn Host>, db: &Db) -> String {
    let looked = router::look(host, db, GATEWAY_PORT);
    assert_eq!(looked.standing, Standing::Free);
    router::open(host.as_ref(), db, &looked, GATEWAY_PORT, Some("you said yes")).unwrap()
}

#[test]
fn a_router_that_offers_upnp_is_found_and_says_its_public_address() {
    let (_fixture, host, _db, _igd) = server("upnp-find");
    let found = upnp::find(&host, Some(ROUTER)).expect("the router answers");
    assert_eq!(found.address, ROUTER);
    assert_eq!(found.external_address().unwrap(), "203.0.113.7");
    assert_eq!(found.mapping(EXTERNAL).unwrap(), None);
}

#[test]
fn a_network_without_upnp_has_no_router_to_ask_and_that_is_no_error() {
    let fixture = common::minimal_rw("upnp-none");
    fixture.add_command("ip route", 0, fake::ROUTES);
    let host: Arc<dyn Host> = fixture.clone();
    assert!(upnp::find(&host, Some(ROUTER)).is_none());
    let state = StateDir::new("/var/lib/moi");
    state.ensure(host.as_ref()).unwrap();
    let db = state.open_db(host.as_ref()).unwrap();
    assert_eq!(router::look(&host, &db, GATEWAY_PORT).standing, Standing::NoUpnp);
    assert_eq!(router::keep_open(&host, &db, 1_000).unwrap(), None, "moi keeps no port it never opened");
}

#[test]
fn an_answer_that_points_at_another_machine_or_comes_from_outside_is_not_followed() {
    let (fixture, host, _db, igd) = server("upnp-elsewhere");
    igd.serve_as(&fixture, ROUTER, "http://192.168.1.66:5000/rootDesc.xml");
    assert!(upnp::find(&host, Some(ROUTER)).is_none(), "the description is on another machine");
    igd.serve_as(&fixture, "203.0.113.9", "http://203.0.113.9:5000/rootDesc.xml");
    assert!(upnp::find(&host, Some(ROUTER)).is_none(), "the answer is not from the home network");
    assert_eq!(igd.asked("AddPortMapping"), 0);
}

#[test]
fn the_port_is_opened_to_devboxs_gateway_with_mois_mark_and_written_down() {
    let (_fixture, host, db, igd) = server("upnp-open");
    let said = opened(&host, &db);
    assert_eq!(said, "the router (192.168.1.1) forwards port 22 to this server's port 2222; moi keeps it open");
    let mapped = igd.state().mappings[&EXTERNAL].clone();
    assert_eq!((mapped.client.as_str(), mapped.port, mapped.lease), (SERVER, GATEWAY_PORT, LEASE));
    assert_eq!(mapped.description, DESCRIPTION);
    let made = router::kept(&db).made.expect("written down");
    assert_eq!((made.router.as_str(), made.external, made.client.as_str(), made.port), (ROUTER, 22, SERVER, 2222));
    assert!(matches!(router::look(&host, &db, GATEWAY_PORT).standing, Standing::Ours(_)));
}

#[test]
fn a_router_that_keeps_only_mappings_without_an_end_gets_one() {
    let (_fixture, host, db, igd) = server("upnp-permanent");
    igd.state().permanent_only = true;
    let said = opened(&host, &db);
    assert_eq!(said, "the router (192.168.1.1) forwards port 22 to this server's port 2222");
    assert_eq!(igd.state().mappings[&EXTERNAL].lease, 0);
    assert_eq!(igd.asked("AddPortMapping"), 2);
}

#[test]
fn the_daemon_renews_a_lease_that_runs_out_and_makes_a_lost_mapping_again() {
    let (_fixture, host, db, igd) = server("upnp-keep");
    opened(&host, &db);
    // a lease with most of its day left is not asked for again
    let said = router::keep_open(&host, &db, 1_000).unwrap();
    assert_eq!(said.as_deref(), Some("the router forwards port 22 to devbox"));
    assert_eq!(igd.asked("AddPortMapping"), 1);
    // an hour is left: renewed
    igd.state().mappings.get_mut(&EXTERNAL).unwrap().lease = 3_600;
    let said = router::keep_open(&host, &db, 2_000).unwrap().unwrap();
    assert!(said.starts_with("opened again: the router (192.168.1.1) forwards port 22"), "{said}");
    assert_eq!(igd.state().mappings[&EXTERNAL].lease, LEASE);
    // the router was restarted and forgot it
    igd.state().mappings.clear();
    router::keep_open(&host, &db, 3_000).unwrap();
    assert_eq!(igd.state().mappings[&EXTERNAL].client, SERVER);
    assert_eq!(router::kept(&db).problem, None);
}

#[test]
fn a_port_somebody_else_mapped_is_never_changed_and_the_owner_is_told_what_to_do() {
    let (_fixture, host, db, igd) = server("upnp-theirs");
    igd.map(EXTERNAL, "192.168.1.50", 22, "nas");
    let looked = router::look(&host, &db, GATEWAY_PORT);
    assert!(matches!(looked.standing, Standing::Theirs(_)));
    assert_eq!(
        router::open(host.as_ref(), &db, &looked, GATEWAY_PORT, Some("you said yes")).unwrap_err(),
        "port 22 on the router is not moi's to open"
    );
    assert_eq!(igd.asked("AddPortMapping"), 0);
    assert_eq!(router::kept(&db).made, None);

    // the same once moi had it and something else took it over
    igd.state().mappings.clear();
    opened(&host, &db);
    igd.map(EXTERNAL, "192.168.1.50", 22, "nas");
    let why = router::keep_open(&host, &db, 5_000).unwrap_err();
    assert!(
        why.starts_with("port 22 on the router now leads to 192.168.1.50:22 (\"nas\"), which moi did not make and does not change: devbox's SSH is not reached from outside. Remove that forwarding on your router's page: open ")
            && why.ends_with("; moi opens the port again by itself"),
        "{why}"
    );
    assert_eq!(router::kept(&db).problem, Some((why.clone(), 5_000)));
    // it is a problem since it began, not since the last look
    router::keep_open(&host, &db, 6_000).unwrap_err();
    assert_eq!(router::kept(&db).problem, Some((why, 5_000)));
    assert_eq!(igd.state().mappings[&EXTERNAL].client, "192.168.1.50");
    assert_eq!(igd.asked("DeletePortMapping"), 0);
    let lines = router::close(&host, &db, false);
    assert_eq!(
        lines,
        ["port 22 on the router leads to 192.168.1.50:22 (\"nas\"), which is not moi's mapping: left as it is"]
    );
    assert_eq!(igd.asked("DeletePortMapping"), 0);
}

#[test]
fn a_mapping_to_the_gateway_that_moi_did_not_make_works_and_stays_the_owners() {
    let (_fixture, host, db, igd) = server("upnp-already");
    igd.map(EXTERNAL, SERVER, GATEWAY_PORT, "by hand");
    assert!(matches!(router::look(&host, &db, GATEWAY_PORT).standing, Standing::Already(_)));
    router::close(&host, &db, false);
    assert_eq!(igd.state().mappings.len(), 1, "not moi's: not removed");
}

#[test]
fn down_closes_the_port_moi_opened_and_a_dry_run_only_says_so() {
    let (_fixture, host, db, igd) = server("upnp-close");
    opened(&host, &db);
    // the dry run says what would change; the close itself is a change on record
    let would = router::close(&host, &db, true);
    assert!(
        would.len() == 1
            && would[0].starts_with("would change port 22 on the router (192.168.1.1): forwarded to this server"),
        "{would:?}"
    );
    assert_eq!(igd.state().mappings.len(), 1);
    let before = host.changes().len();
    assert!(router::close(&host, &db, false).is_empty());
    assert_eq!(host.changes().len(), before + 1, "the close is recorded");
    assert!(igd.state().mappings.is_empty());
    assert_eq!(router::kept(&db).made, None);
}

#[test]
fn a_router_that_gives_no_description_back_is_known_by_what_moi_wrote_down() {
    let (_fixture, host, db, igd) = server("upnp-no-description");
    igd.state().forgets_descriptions = true;
    opened(&host, &db);
    assert!(matches!(router::look(&host, &db, GATEWAY_PORT).standing, Standing::Ours(_)));
}
