//! Starting a Compose project of moi's own (ARCHITECTURE.md § Init): a registry that is away for a moment
//! is asked again; what is wrong with the project is said at once.
#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::sync::Arc;
use std::time::Duration;

use crate::common;
use cestmoi::compose;
use cestmoi::host::{FixtureHost, Host};

const DIR: &str = "/opt/services/homepage";
const UP: &str = "docker compose --project-directory /opt/services/homepage up -d --quiet-pull";
const IMAGES: &str = "docker compose --project-directory /opt/services/homepage config --images";
const PAGE: &str = "docker image inspect --format {{.Id}} ghcr.io/gethomepage/homepage:v2.9.1";
const SOCKET: &str = "docker image inspect --format {{.Id}} ghcr.io/tecnativa/docker-socket-proxy:v0.4.2";

fn server(test: &str) -> Arc<FixtureHost> {
    let fixture = common::minimal_rw(test);
    fixture.add_command(
        IMAGES,
        0,
        "ghcr.io/gethomepage/homepage:v2.9.1\nghcr.io/tecnativa/docker-socket-proxy:v0.4.2\n",
    );
    fixture.add_command(SOCKET, 0, "sha256:1");
    fixture
}

fn up(fixture: &Arc<FixtureHost>) -> (Result<(), String>, usize, Duration) {
    let began = fixture.monotonic();
    let done = compose::up(fixture.as_ref(), DIR, Duration::from_secs(900));
    (done, fixture.commands_run().iter().filter(|c| *c == UP).count(), fixture.monotonic().saturating_sub(began))
}

#[test]
fn an_image_that_could_not_be_downloaded_is_asked_for_again() {
    let fixture = server("compose-again");
    fixture.add_command(PAGE, 1, "");
    fixture.add_command_then(UP, 1, "");
    fixture.add_command_then(UP, 1, "");
    fixture.add_command_then(UP, 0, "");
    let (done, tries, waited) = up(&fixture);
    assert_eq!((done, tries), (Ok(()), 3));
    assert!(waited >= Duration::from_secs(40), "{waited:?}");
}

#[test]
fn a_registry_that_stays_away_is_said_after_the_third_try() {
    let fixture = server("compose-away");
    fixture.add_command(PAGE, 1, "");
    fixture.add_command_failing(UP, 1, "Error response from daemon: net/http: TLS handshake timeout\n");
    let (done, tries, _) = up(&fixture);
    assert_eq!(
        done.unwrap_err(),
        "docker compose up in /opt/services/homepage failed: Error response from daemon: net/http: TLS handshake timeout"
    );
    assert_eq!(tries, 3);
}

#[test]
fn what_is_not_a_download_is_said_at_once() {
    let fixture = server("compose-port");
    fixture.add_command(PAGE, 0, "sha256:2");
    fixture.add_command_failing(UP, 1, "Bind for 0.0.0.0:80 failed: port is already allocated\n");
    let (done, tries, waited) = up(&fixture);
    assert!(done.unwrap_err().ends_with("port is already allocated"));
    assert_eq!((tries, waited < Duration::from_secs(10)), (1, true));
}
