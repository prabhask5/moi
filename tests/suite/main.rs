//! moi's tests that need nothing outside the machine, as one test binary.
//!
//! A binary for each file would link the whole of moi and its dependencies each time: 73 binaries,
//! 11.6 GB of `target/`. Here they are modules of one. The files whose ignored tests use the real
//! services of `tests/it/services.sh` (`tests/*_it.rs`, `monitors_sync.rs`, `share.rs`,
//! `firewall.rs`) stay binaries of their own, and run one at a time: they share the services.
//!
//! A new file here is a new `mod` line below; CI's `sync` check fails on a file
//! that has none, which would otherwise never be compiled or run.

#[path = "../common/mod.rs"]
mod common;

#[path = "../fakes/mod.rs"]
mod fakes;

mod adguard;
mod alerts;
mod app;
mod apps;
mod archive;
mod audit;
mod backup;
mod beszel;
mod check_cases;
mod checks;
mod clean;
mod cli;
mod cloudflare;
mod compose;
mod config;
mod connector;
mod context;
mod daemon;
mod deployers;
mod devbox;
mod docker;
mod edge_traefik;
mod elevate;
mod examples;
mod full_disk;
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
mod mcp;
mod monitors;
mod network;
mod notes;
mod offsite;
mod own_proxy;
mod packaging;
mod plans;
mod ports;
mod prints;
mod probe;
mod proxy;
mod qr;
mod r2;
mod records;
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
mod terminal;
mod uninstall;
mod update;
mod updates;
mod upnp;
mod verify;
mod web;
