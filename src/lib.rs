//! # cestmoi — the library behind the `moi` binary
//!
//! `ARCHITECTURE.md` describes, area by area, how moi behaves and why; every module below names
//! the section it implements.

#![forbid(unsafe_code)]

pub mod adguard;
pub mod app;
pub mod apps;
pub mod archive;
pub mod audit;
pub mod backup;
pub mod beszel;
pub mod boot;
pub mod bundle;
pub mod certificate;
pub mod checks;
pub mod clean;
pub mod cli;
pub mod cloudflare;
pub mod compose;
pub mod config;
pub mod context;
pub mod daemon;
pub mod deployers;
pub mod devbox;
pub mod dhcp;
pub mod docker;
pub mod elevate;
pub mod error;
pub mod exposure;
pub mod firewall;
pub mod fit;
pub mod heal;
pub mod homepage;
pub mod host;
pub mod house;
pub mod init;
pub mod lan;
pub mod log;
pub mod mcp;
pub mod monitors;
pub mod net;
pub mod network;
pub mod pinned;
pub mod proxy;
pub mod qr;
pub mod redact;
pub mod remade;
pub mod restore;
pub mod routes;
pub mod screen;
pub mod secret;
pub mod selinux;
pub mod snapshot;
pub mod sockets;
pub mod ssh;
pub mod state;
pub mod system;
pub mod talk;
pub mod traefik;
pub mod typed;
pub mod undo;
pub mod uninstall;
pub mod update;
pub mod updates;
pub mod upnp;
pub mod web;
/// The terminal (ARCHITECTURE.md § The terminal): devbox's own module, so `moi` and `devbox` look
/// the same and there is one copy.
pub use devbox_core::ui;
pub mod yaml;

/// Version string shown by `moi --version`: version, git sha, build date, target.
pub const VERSION_LONG: &str = concat!(
    env!("CARGO_PKG_VERSION"),
    " (",
    env!("MOI_BUILD_SHA"),
    " ",
    env!("MOI_BUILD_DATE"),
    " ",
    env!("MOI_BUILD_TARGET"),
    ")"
);
