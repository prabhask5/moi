//! moi's tests that need nothing outside the machine, as one test binary.
//!
//! Each file of `tests/` used to be a binary of its own, and each linked the whole of moi and its
//! dependencies again: 73 binaries, 11.6 GB of `target/` (3.3 GB without debug info), and the time
//! to link each. Here they are modules of one. The files whose ignored tests use the real
//! services of `scripts/it-services.sh` (`tests/*_it.rs`, `monitors_sync.rs`, `share.rs`,
//! `firewall.rs`) stay binaries of their own: cargo runs binaries one after another, and those
//! tests were written against services that no other file's tests touch at the same time.
//!
//! A new file here is a new `mod` line below; `scripts/check-tests-location.sh` fails on a file
//! that has none, which would otherwise never be compiled or run.

#[path = "../common/mod.rs"]
mod common;

#[path = "../fakes/mod.rs"]
mod fakes;

mod adguard;
mod alerts;
mod apps;
mod audit;
mod backup;
mod beszel;
mod check_cases;
mod checks;
mod clean;
mod cli;
mod cloudflare;
mod config;
mod context;
mod daemon;
mod devbox;
mod docker;
mod edge_traefik;
mod elevate;
mod examples;
mod fuzz;
mod hardening;
mod history;
mod homepage;
mod homepage_cards;
mod host;
mod house;
mod init;
mod init_adguard;
mod init_asks;
mod log;
mod monitors;
mod network;
mod notes;
mod offsite;
mod packaging;
mod personal;
mod ports;
mod probe;
mod proxy;
mod qr;
mod r2;
mod redact;
mod restore;
mod rivals;
mod routes;
mod schedule;
mod screen;
mod secrets;
mod snapshot;
mod sources;
mod ssh;
mod state_db;
mod system;
mod systems;
mod talk;
mod uninstall;
mod upnp;
mod verify;
