//! How a tool's answer is said: every time the same way, who may open a name in the same words, a
//! failure with what kind it is, a plan's files as what changes in them. What a command prints with
//! `--json` at the terminal is its own contract and stays as it is.
//!
//! Spec: ARCHITECTURE.md § The connector (What an answer says).

use serde_json::{Value, json};

use super::plan::{self, Plan};
use crate::host::dry::Effect;

/// What kept a tool from doing what it was asked.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// The grant is not one that may.
    Access,
    /// No grant may: it is for the user, at the terminal or in the app.
    NotOffered,
    /// The line is not one moi takes.
    Usage,
    /// What it names is not there.
    Missing,
    /// It was tried, and did not work.
    Failed,
}

impl Kind {
    /// As an answer has it, in `problem`.
    #[must_use]
    pub fn key(self) -> &'static str {
        match self {
            Kind::Access => "access",
            Kind::NotOffered => "not_offered",
            Kind::Usage => "usage",
            Kind::Missing => "missing",
            Kind::Failed => "failed",
        }
    }
}

/// An answer that is a no: its words, and what kind it is.
#[must_use]
pub fn no(kind: Kind, words: impl Into<String>) -> (String, Value, bool) {
    let words = words.into();
    let value = json!({ "ok": false, "problem": kind.key(), "error": words });
    (words, value, true)
}

/// What an error of a command is: about something that is not there, or anything else.
#[must_use]
pub fn kind_of(error: &str) -> Kind {
    let e = error.to_lowercase();
    let missing = [
        "no such ",
        "no app here is called",
        "no container here is called",
        "there is no container called",
        "nothing on this server answers for",
        "is not a public name of moi's",
        "no snapshot",
        "unknown revision",
        "not a check",
        "has this id",
        "nothing has the code",
    ];
    if missing.iter().any(|m| e.contains(m)) { Kind::Missing } else { Kind::Failed }
}

/// The keys whose number is a moment.
const MOMENTS: [&str; 20] = [
    "at",
    "since",
    "until",
    "looked",
    "last",
    "next",
    "started",
    "ended",
    "made",
    "used",
    "stale_at",
    "backed_up",
    "up_since",
    "muted_until",
    "synced",
    "last_run",
    "time",
    "booted",
    "from_time",
    "sent_at",
];

/// Every moment as `2026-12-29T04:15:57Z`, whether a command gives it in seconds or milliseconds, and
/// `who` as `home`, `me`, `anyone` or `unknown`.
pub fn same(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (key, v) in map.iter_mut() {
                if key == "who" {
                    if let Some(word) = v.as_str().and_then(who) {
                        *v = word.map_or(Value::Null, |w| json!(w));
                    }
                } else if MOMENTS.contains(&key.as_str())
                    && let Some(text) = v.as_i64().and_then(moment)
                {
                    *v = json!(text);
                }
                same(v);
            }
        }
        Value::Array(all) => all.iter_mut().for_each(same),
        _ => {}
    }
}

fn moment(n: i64) -> Option<String> {
    // 2001 to 2096: anything else under such a key is a count or a length
    let seconds = match n {
        1_000_000_000..=3_999_999_999 => n,
        1_000_000_000_000..=3_999_999_999_999 => n / 1000,
        _ => return None,
    };
    let at = std::time::UNIX_EPOCH + std::time::Duration::from_secs(u64::try_from(seconds).ok()?);
    Some(crate::host::format_rfc3339(at))
}

/// Who may open a name, in one word; `Some(None)` where there is no name to open.
#[allow(clippy::option_option)] // not a word of these, a word for nobody, a word
fn who(word: &str) -> Option<Option<&'static str>> {
    match word {
        "lan" | "home" => Some(Some("home")),
        "only me" | "you" | "me" => Some(Some("me")),
        "anyone" => Some(Some("anyone")),
        "public" | "not known" => Some(Some("unknown")),
        "" => Some(None),
        _ => None,
    }
}

/// The most of a new file an answer shows.
const NEW: usize = 1500;

/// A plan as its answer has it: of a file that is there, what changes in it; of a new one, how it begins;
/// of what moi writes where it keeps its own, how much. The plan that is kept, and applied, is whole.
#[must_use]
pub fn effects(plan: &Plan, kept: &[String]) -> Value {
    let mut own = 0;
    let mut all: Vec<Value> = Vec::new();
    for effect in &plan.effects {
        if plan::own(effect, kept) {
            own += 1;
            continue;
        }
        all.push(match effect {
            Effect::Write { path, before: Some(before), after: Some(after) } => {
                json!({ "kind": "write", "path": path, "diff": crate::state::diff::unified(before, after, 2) })
            }
            Effect::Write { path, before, after: Some(after) } if after.len() > NEW => {
                let cut = after.char_indices().map(|(i, _)| i).take_while(|i| *i <= NEW).last().unwrap_or(0);
                json!({ "kind": "write", "path": path, "before": before, "after": format!("{} …", &after[..cut]), "bytes": after.len() })
            }
            other => serde_json::to_value(other).unwrap_or_default(),
        });
    }
    if own > 0 {
        all.push(json!({ "kind": "own", "files": own, "what": "files moi keeps for itself (its state, copies of what it replaces, a backup)" }));
    }
    Value::Array(all)
}
