//! moi's connector for Claude and ChatGPT: a session uses moi through it, within a grant, and what is
//! risky waits for the user's approval on their phone.
//!
//! Spec: ARCHITECTURE.md § The connector.
//!
//! `tiers` is what each command is to a session; `plan` makes and applies plans; `lock` lets one change
//! run at a time.

pub mod app;
pub mod approvals;
pub mod auth;
pub mod b64;
pub mod board;
pub mod cbor;
pub mod http;
pub mod jobs;
pub mod lock;
pub mod long;
pub mod oauth;
pub mod plan;
pub mod prints;
pub mod push;
pub mod said;
pub mod serve;
pub mod store;
pub mod tiers;
pub mod tools;
pub mod views;
pub mod webauthn;
pub mod widgets;
pub mod words;

use serde_json::{Value, json};

/// Every command and its tier, as `moi mcp commands` prints them.
#[must_use]
pub fn commands() -> Vec<Value> {
    tiers::TABLE
        .iter()
        .map(|r| {
            let (tier, why) = match r.tier {
                tiers::Tier::Read => ("read", None),
                tiers::Tier::Write => ("write", None),
                tiers::Tier::Waits(w) => ("waits", Some(w.because())),
                tiers::Tier::NotATool(w) => ("not a tool", Some(w)),
            };
            json!({ "command": format!("moi {}", r.path), "tier": tier, "why": why, "note": r.note })
        })
        .collect()
}
