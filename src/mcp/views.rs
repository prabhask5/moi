//! What an answer is drawn from in the chat's list: marks for checks and stations, the apps with their
//! day, graphs, a diff, moments in time, a table, or a few values. An answer that fits none is shown as
//! the text it is.
//!
//! Spec: ARCHITECTURE.md § The connector (In the chat). A view is small, whatever the answer's size: the
//! list holds many, and the whole answer is the chat's.

use serde_json::{Value, json};

/// The most rows a view has.
const ROWS: usize = 24;
/// The most characters of a text in it.
const TEXT: usize = 160;

fn cut(text: &str, most: usize) -> String {
    let line = text.trim().lines().next().unwrap_or_default();
    if line.chars().count() <= most {
        return line.to_string();
    }
    format!("{}…", line.chars().take(most).collect::<String>())
}

fn said(v: &Value) -> String {
    match v {
        Value::String(s) => cut(s, TEXT),
        Value::Null => String::new(),
        Value::Bool(b) => if *b { "yes" } else { "no" }.to_string(),
        other => other.to_string(),
    }
}

fn list<'a>(v: &'a Value, key: &str) -> Option<&'a Vec<Value>> {
    v[key].as_array().filter(|a| !a.is_empty())
}

fn rows(kind: &str, all: &[Value], row: impl Fn(&Value) -> Value) -> Value {
    json!({ "kind": kind, "rows": all.iter().take(ROWS).map(row).collect::<Vec<_>>(), "more": all.len().saturating_sub(ROWS) })
}

/// The view of what the command `line` answered; `None` where the text says it best.
#[must_use]
pub fn of(line: &str, answer: &Value) -> Option<Value> {
    let words: Vec<&str> = line.split_whitespace().filter(|w| !w.starts_with('-')).collect();
    let first = words.first().copied().unwrap_or_default();
    if !answer.is_object() {
        return None;
    }
    // checks, and the stations of a name: how each is, in order
    if let Some(all) = list(answer, "checks") {
        return Some(rows("marks", all, |c| {
            let ok = c["ok"].as_bool().or_else(|| c["status"].as_str().map(|s| s == "up"));
            let name = if c["name"].is_string() { &c["name"] } else { &c["what"] };
            let line = if c["name"].is_string() { &c["message"] } else { &c["hint"] };
            json!({ "name": said(name), "ok": ok, "line": said(line) })
        }));
    }
    if let Some(all) = list(answer, "stages") {
        let mut view =
            rows("marks", all, |s| json!({ "name": said(&s["name"]), "ok": s["ok"], "line": said(&s["said"]) }));
        view["way"] = json!(true);
        return Some(view);
    }
    if let (true, Some(jobs)) = (answer["jobs"].is_array(), answer["jobs"].as_array()) {
        let mut all: Vec<Value> = Vec::new();
        for wrong in answer["not_working"].as_array().into_iter().flatten() {
            all.push(json!({ "name": "Not working", "ok": false, "line": said(wrong) }));
        }
        all.extend(jobs.iter().filter(|j| j["last"].is_object()).map(|j| {
            let ok = matches!(j["last"]["status"].as_str(), Some("ok" | "up"));
            json!({ "name": said(&j["name"]), "ok": ok, "line": said(&j["last"]["message"]) })
        }));
        // what is wrong comes first
        all.sort_by_key(|row| row["ok"] == true);
        if all.is_empty() {
            all.push(json!({ "name": "Everything moi runs works", "ok": true, "line": "" }));
        }
        let reminders = answer["reminders"].as_array().into_iter().flatten();
        all.extend(reminders.map(|r| json!({ "name": "To do", "ok": null, "line": said(r) })));
        return Some(rows("marks", &all, Clone::clone));
    }
    if let Some(all) = list(answer, "apps").filter(|_| first == "apps") {
        return Some(rows(
            "apps",
            all,
            |a| json!({ "name": said(&a["name"]), "state": a["state"], "day": a["day"], "line": said(&a["address"]), "next": a["next"] }),
        ));
    }
    if let Some(app) = answer["app"].as_object().filter(|_| first == "apps") {
        let parts = app.get("parts").and_then(Value::as_array).cloned().unwrap_or_default();
        let mut view = rows("marks", &parts, |p| {
            let again =
                p["restarts"].as_i64().filter(|n| *n > 0).map_or(String::new(), |n| format!(", started again {n}×"));
            json!({ "name": said(&p["name"]), "ok": p["state"] == "running", "line": format!("{}{again}", said(&p["image"])) })
        });
        view["head"] = json!({ "name": app["name"], "state": app["state"], "day": app["day"] });
        return Some(view);
    }
    if let Some(graphs) = answer["last_24_hours"].as_object() {
        let all: Vec<Value> = ["mem", "cpu", "heat", "disk", "swap"]
            .into_iter()
            .filter_map(|key| {
                let g = graphs.get(key)?;
                // every other reading is plenty for a graph this small
                let values: Vec<Value> = g["values"].as_array()?.iter().step_by(2).map(tenths).collect();
                let name = match key {
                    "mem" => "Memory",
                    "cpu" => "Processor",
                    "heat" => "Heat",
                    "disk" => "Disks",
                    _ => "Swap",
                };
                Some(json!({ "name": name, "now": tenths(&answer["now"][key]), "unit": g["unit"], "max": g["max"], "values": values }))
            })
            .collect();
        return Some(rows("graphs", &all, Clone::clone));
    }
    if let Some(files) = list(answer, "files").filter(|_| first == "diff") {
        let mut left = 60;
        let shown: Vec<Value> = files
            .iter()
            .take(8)
            .map(|f| {
                let lines: Vec<String> = f["diff"]
                    .as_str()
                    .unwrap_or_default()
                    .lines()
                    .take(left)
                    .map(|l| l.chars().take(200).collect())
                    .collect();
                left -= lines.len();
                json!({ "path": said(&f["path"]), "status": f["status"], "lines": lines })
            })
            .collect();
        return Some(json!({ "kind": "diff", "files": shown, "more": files.len().saturating_sub(8) }));
    }
    let moments: Vec<Value> =
        [("changes", "what"), ("devbox_changes", "what"), ("commits", "subject"), ("runs", "said")]
            .into_iter()
            .filter_map(|(key, what)| Some((what, list(answer, key)?)))
            .flat_map(|(what, all)| {
                all.iter().map(move |one| {
                    // a change is kept with its moment around it
                    let inner = if one["change"].is_object() { &one["change"] } else { one };
                    let at = if one["time"].is_null() { &one["at"] } else { &one["time"] };
                    let sides = match (inner["before"].as_str(), inner["after"].as_str()) {
                        (None, None) => said(&inner["by"]),
                        (before, after) => {
                            format!("{} → {}", cut(before.unwrap_or("none"), 60), cut(after.unwrap_or("none"), 60))
                        }
                    };
                    json!({ "at": at, "name": said(&inner[what]), "line": sides, "ok": one["ok"] })
                })
            })
            .collect();
    if !moments.is_empty() {
        let mut all = moments;
        all.sort_by(|a, b| b["at"].as_str().cmp(&a["at"].as_str()));
        return Some(rows("moments", &all, Clone::clone));
    }
    table(answer).or_else(|| values(answer)).or_else(|| nothing(answer))
}

fn tenths(v: &Value) -> Value {
    v.as_f64().map_or(Value::Null, |n| json!((n * 10.0).round() / 10.0))
}

/// The first list of things an answer has, as a table of the four columns that say the most.
fn table(answer: &Value) -> Option<Value> {
    const FIRST: [&str; 14] = [
        "name",
        "app",
        "command",
        "title",
        "path",
        "container",
        "who",
        "state",
        "tier",
        "status",
        "reason",
        "to",
        "what",
        "port",
    ];
    let (key, all) = answer
        .as_object()?
        .iter()
        .filter_map(|(k, v)| Some((k, v.as_array().filter(|a| a.first().is_some_and(Value::is_object))?)))
        .max_by_key(|(_, all)| all.len())?;
    let filled = |c: &str| all.iter().any(|row| !said(&row[c]).is_empty() && !row[c].is_array() && !row[c].is_object());
    let mut columns: Vec<String> = FIRST.iter().filter(|c| filled(c)).map(|c| (*c).to_string()).collect();
    for c in all[0].as_object()?.keys() {
        if !columns.iter().any(|have| have == c) && filled(c) {
            columns.push(c.clone());
        }
    }
    columns.truncate(4);
    if columns.is_empty() {
        return None;
    }
    let mut view = rows("table", all, |row| json!(columns.iter().map(|c| said(&row[c.as_str()])).collect::<Vec<_>>()));
    view["columns"] = json!(columns.iter().map(|c| c.replace('_', " ")).collect::<Vec<_>>());
    view["of"] = json!(key.replace('_', " "));
    Some(view)
}

/// A few values by their names.
fn values(answer: &Value) -> Option<Value> {
    let all: Vec<Value> = answer
        .as_object()?
        .iter()
        .filter(|(k, v)| *k != "ok" && (v.is_string() || v.is_number() || v.is_boolean()))
        .map(|(k, v)| json!([k.replace('_', " "), said(v)]))
        .collect();
    (!all.is_empty()).then(|| rows("values", &all, Clone::clone))
}

/// Of an answer whose lists are all empty: what there is none of.
fn nothing(answer: &Value) -> Option<Value> {
    let none: Vec<Value> = answer
        .as_object()?
        .iter()
        .filter(|(_, v)| v.as_array().is_some_and(Vec::is_empty))
        .map(|(k, _)| json!({ "name": format!("No {}", k.replace('_', " ")), "ok": null, "line": "" }))
        .collect();
    (!none.is_empty()).then(|| rows("marks", &none, Clone::clone))
}
