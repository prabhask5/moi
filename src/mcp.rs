//! moi's connector for Claude and ChatGPT: a session uses moi through it, within a grant, and what is
//! risky waits for the user's approval on their phone.
//!
//! Spec: ARCHITECTURE.md § The connector.
//!
//! `tiers` is what each command is to a session; `plan` makes and applies plans; `lock` lets one change
//! run at a time.

pub mod lock;
pub mod plan;
pub mod tiers;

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
