//! moi's app: the server on a phone and in a browser. What its pages show, what its buttons do, who is
//! signed in, and what rings.
//!
//! Spec: ARCHITECTURE.md § The app. The pages are files ([`crate::web`]) that draw themselves from one
//! JSON object ([`state`]); every button is a moi command ([`acts`]), run with the same lock, the same
//! line in the log and the same undo as at the terminal.

pub mod activity;
pub mod acts;
pub mod alerts;
pub mod api;
pub mod apps;
pub mod devices;
pub mod live;
pub mod metrics;
pub mod passcode;
pub mod phones;
pub mod push;
pub mod session;
pub mod state;
pub mod terminal;
pub mod ws;
