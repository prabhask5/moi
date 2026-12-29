//! What a plan, a change and a time left are in words, for moi's pages, its pushes and its tools.
//!
//! Spec: ARCHITECTURE.md § The connector (Approvals).

use serde_json::{Value, json};

use super::prints::Picture;
use super::tiers;

/// `58 min`, `3 h 12 min`, `6 days`.
#[must_use]
pub fn left(seconds: i64) -> String {
    let s = seconds.max(0);
    if s >= 2 * 86_400 {
        return format!("{} days", s / 86_400);
    }
    if s >= 86_400 {
        return "1 day".into();
    }
    let (h, m) = (s / 3600, (s % 3600) / 60);
    match (h, m) {
        (0, 0) => "less than a minute".into(),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
    }
}

/// A plan's command line as its title: `route remove photos.example.com`.
#[must_use]
pub fn command(plan: &Value) -> String {
    words(plan).map_or_else(|| plan["command"].as_str().unwrap_or_default().to_string(), |w| w.join(" "))
}

fn words(plan: &Value) -> Option<Vec<String>> {
    Some(plan["words"].as_array()?.iter().filter_map(Value::as_str).map(str::to_string).collect())
}

/// What a plan asks of the user, in words: "Remove the name photos", "Run as root: uptime".
#[must_use]
pub fn asks(plan: &Value) -> String {
    if plan["tier"] == "exec" {
        let line = command(plan);
        // a long command is read where it stands whole, not in a title
        return if line.chars().count() > 40 || line.contains('\n') {
            "Run a command as root".into()
        } else {
            format!("Run as root: {line}")
        };
    }
    let secret = plan["secrets_asked"].as_array().filter(|s| s.len() == 1).and_then(|s| s[0]["subject"].as_str());
    match (words(plan), secret) {
        (Some(w), Some(subject)) if w.starts_with(&["secret".into(), "set".into()]) => {
            format!("Save a new {}", subject.trim_end_matches('?'))
        }
        (Some(w), _) => tiers::asks(&w),
        (None, _) => command(plan),
    }
}

/// What ties an answer to what its page showed: a hash of everything a yes agrees to. It goes with the
/// answer, and an answer to another plan than the one that waits now is refused.
#[must_use]
pub fn shown(plan: &Value) -> String {
    let agreed: Vec<&Value> =
        ["tier", "words", "command", "place", "limit", "digest", "changes", "asked", "secrets_asked"]
            .map(|k| &plan[k])
            .to_vec();
    super::store::hash(&serde_json::to_string(&agreed).unwrap_or_default())[..32].to_string()
}

/// `before → after`, `none` where nothing was.
pub fn before_after(change: &Value) -> String {
    let side = |v: &Value| v.as_str().map_or_else(|| "none".to_string(), |s| s.lines().next().unwrap_or(s).to_string());
    format!("{} → {}", side(&change["before"]), side(&change["after"]))
}

/// The undo code of a change: what follows `moi undo` in its undo, if that is what it is.
pub fn undo_code_of(change: &Value) -> Option<String> {
    undo_code(change["undo"].as_str()?)
}

/// The undo code in an undo's words: `` `moi undo 7f3a` ``.
#[must_use]
pub fn undo_code(undo: &str) -> Option<String> {
    let rest = undo.trim_start_matches('`').strip_prefix("moi undo ")?;
    let code = rest.split(|c: char| c == '`' || c.is_whitespace()).next()?;
    (!code.is_empty()).then(|| code.to_string())
}

/// A change of a plan or one that was made, as a page shows it: its picture, what it is, before → after.
#[must_use]
pub fn change(i: usize, change: &Value) -> Value {
    let what = change["what"].as_str().unwrap_or_default();
    json!({
        "id": format!("{i}-{what}"),
        "icon": Picture::of_change(what).name(),
        "what": what,
        "note": before_after(change),
        "undo": undo_code_of(change),
    })
}

/// The questions a command asks, and what each is answered with: a yes to the plan is a yes to these.
#[must_use]
pub fn answers(plan: &Value) -> Vec<Value> {
    let asked = plan["asked"].as_array().into_iter().flatten().filter(|q| q["kind"] != "secret");
    asked
        .map(|q| {
            let question = serde_json::from_value::<crate::host::dry::Asked>(q.clone()).map(|q| q.question());
            json!({
                "question": question.unwrap_or_else(|_| q["text"].as_str().unwrap_or_default().to_string()),
                "answer": q["answer"].as_str().filter(|a| !a.is_empty()).unwrap_or("nothing"),
                "given": q["given"] == true,
            })
        })
        .collect()
}

/// What runs underneath: the files, programs and requests a plan would touch, a line each.
#[must_use]
pub fn underneath(plan: &Value) -> Vec<String> {
    let line = |e: &Value| {
        let of = |key: &str| e[key].as_str().unwrap_or_default();
        Some(match e["kind"].as_str()? {
            "write" => format!("writes {}", of("path")),
            "remove" => format!("removes {}", of("path")),
            "dir" => format!("makes {}", of("path")),
            "link" => format!("links {} → {}", of("path"), of("target")),
            "mode" => format!("sets {} to {}", of("path"), of("mode")),
            "run" => format!("runs {}", of("line")),
            "send" => format!("{} {}", of("method"), of("to")),
            _ => return None,
        })
    };
    plan["effects"].as_array().into_iter().flatten().filter_map(line).collect()
}
