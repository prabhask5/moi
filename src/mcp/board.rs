//! The one list a chat shows of what moi was asked: each call with what went in and what came out, a
//! plan's changes, what waits for the user, a command run as root.
//!
//! Spec: ARCHITECTURE.md § The connector (In the chat). A chat opens a list with `moi_board`, the only
//! tool that names the widget, and shows it again further down as the chat goes on: the new one has all
//! that the one before had, which stops. The widget asks `moi_board_feed`, which only it may call, for
//! what is new. Every call is written down as it begins and when it ends, with its answer as the chat got it
//! (secrets masked), and kept for a week.

use std::time::Duration;

use rusqlite::{OptionalExtension, params};
use serde_json::{Value, json};

use super::app::Here;
use super::said::{self, Kind};
use super::store::{self, Grant};

/// How long entries are kept.
const KEPT: i64 = 7 * 86_400;
/// What came shortly before a list was opened is of the same chat: how long before.
const BEFORE: i64 = 600;
/// The most of an output a list holds.
const OUTPUT: usize = 6000;
/// The longest the widget's question is held open while nothing is new.
const HELD: u64 = 25;
/// The most entries one list has: what is older drops off its top.
const ENTRIES: i64 = 500;

/// Whether a call of this tool is one the list shows: not the list itself, and a wait is part of what
/// it waits for.
#[must_use]
pub fn shows(tool: &str) -> bool {
    !matches!(tool, "moi_board" | "moi_board_feed" | "moi_board_deny" | "moi_wait")
}

/// Which chat a call is of: the one its app names (ChatGPT does), else the one of the list the call gives,
/// else the one whose list was busy last. Empty where there is none yet.
pub fn chat(here: &Here<'_>, grant: &Grant, session: &str, list: Option<&str>) -> String {
    if !session.is_empty() {
        return session.to_string();
    }
    if let Some(b) = list.and_then(|id| board(&here.db, id)).filter(|b| b.grant == grant.id) {
        return b.chat;
    }
    here.db
        .conn()
        .query_row(
            "SELECT chat FROM (
               SELECT chat, at FROM mcp_boards WHERE grant_id = ?1 AND stops IS NULL
               UNION ALL SELECT chat, at FROM mcp_entries WHERE grant_id = ?1 AND chat <> '')
             WHERE at >= ?2 ORDER BY at DESC LIMIT 1",
            params![grant.id, here.now - BEFORE],
            |r| r.get(0),
        )
        .unwrap_or_default()
}

/// The list a chat has now, for its answers: its id, and how many calls came since it was shown.
pub fn standing(here: &Here<'_>, grant: &Grant, chat: &str) -> Option<Value> {
    here.db
        .conn()
        .query_row(
            "SELECT b.id, (SELECT COUNT(*) FROM mcp_entries e WHERE e.grant_id = b.grant_id AND e.chat = b.chat AND e.id >= b.shown)
             FROM mcp_boards b WHERE b.grant_id = ?1 AND b.chat = ?2 AND b.stops IS NULL ORDER BY b.rowid DESC LIMIT 1",
            [&grant.id, chat],
            |r| Ok(json!({ "id": r.get::<_, String>(0)?, "calls_since_shown": r.get::<_, i64>(1)? })),
        )
        .ok()
}

const NEXT: &str = "(SELECT IFNULL(MAX(rev), 0) + 1 FROM mcp_entries)";

/// A call begins: its entry's id.
pub fn begin(here: &Here<'_>, grant: &Grant, chat: &str, tool: &str, args: &Value) -> Option<i64> {
    let c = here.db.conn();
    let line = match tool {
        "moi_apply" => {
            let plan = here.store().plan(args["plan"].as_str().unwrap_or_default()).ok().flatten();
            let plan = plan.filter(|(owner, _, _)| *owner == grant.id).map(|(_, p, _)| super::words::command(&p));
            plan.unwrap_or_else(|| "a plan that is not there".into())
        }
        _ => args["command"].as_str().unwrap_or_default().trim().trim_start_matches("moi ").to_string(),
    };
    // what an apply will change is known before it is made: each is shown as it is
    let plan = args["plan"].as_str().filter(|_| tool == "moi_apply");
    let wanted = plan.and_then(|id| here.store().plan(id).ok().flatten()).filter(|(owner, _, _)| *owner == grant.id);
    let wanted = wanted.and_then(|(_, p, _)| p["changes"].as_array().filter(|c| !c.is_empty()).map(|c| short(c)));
    let mut asked = args.clone();
    if let Some(map) = asked.as_object_mut() {
        map.remove("command");
        map.remove("list");
    }
    let data = json!({
        "tool": tool,
        "line": cut(&here.loaded.masker.mask(&line), 600),
        "changes": wanted,
        "plan": plan,
        "asked": if asked.as_object().is_some_and(|m| !m.is_empty()) { asked } else { Value::Null },
    });
    let _ = c.execute("DELETE FROM mcp_entries WHERE at < ?1", [here.now - KEPT]);
    let _ = c.execute("DELETE FROM mcp_boards WHERE at < ?1", [here.now - KEPT]);
    let sql = format!(
        "INSERT INTO mcp_entries (grant_id, chat, at, rev, state, data) VALUES (?1, ?2, ?3, {NEXT}, 'running', ?4)"
    );
    c.execute(&sql, params![grant.id, chat, here.now, here.loaded.masker.mask(&data.to_string())]).ok()?;
    Some(c.last_insert_rowid())
}

/// A call has its answer: what the list says of it from now on.
pub fn finish(db: &crate::state::db::Db, id: i64, words: &str, value: &Value, took: Option<Duration>) {
    let c = db.conn();
    let Ok(Some(text)) =
        c.query_row("SELECT data FROM mcp_entries WHERE id = ?1", [id], |r| r.get::<_, String>(0)).optional()
    else {
        return;
    };
    let mut data: Value = serde_json::from_str(&text).unwrap_or(json!({}));
    let state = state_of(value);
    let kept = |key: &str| value.get(key).filter(|v| !v.is_null()).cloned();
    data["says"] = json!(says(words, value));
    data["output"] = json!(cut(&output(words, value), OUTPUT));
    if let Some(id) = value["waiting"].as_str() {
        data["approval"] = json!(id);
    }
    for key in ["problem", "link", "until", "why", "reason", "exit", "approved", "window", "kind"] {
        if let Some(v) = kept(key) {
            data[key] = v;
        }
    }
    // a command that only reads is read, whichever tool was asked
    if value.get("answer").is_some() {
        data["read"] = json!(true);
        let line = data["line"].as_str().unwrap_or_default().to_string();
        if let Some(view) = super::views::of(&line, &value["answer"]) {
            data["view"] = view;
        }
    }
    if value["commands"].is_array()
        && let Some(view) = super::views::of("commands", &json!({ "commands": value["commands"] }))
    {
        data["view"] = view;
    }
    let changes = [&value["changes"], &value["plan"]["changes"], &value["wanted"]]
        .into_iter()
        .find(|c| c.as_array().is_some_and(|c| !c.is_empty()));
    if let Some(changes) = changes.and_then(Value::as_array) {
        data["changes"] = short(changes);
        // of a change that ended, how many were made
        if matches!(state, "done" | "failed") && value["changes"].is_array() {
            data["made"] = json!(value["changes"].as_array().map_or(0, Vec::len));
        }
    }
    if let Some(waits) = value["plan"]["waits"].as_str() {
        data["waits"] = json!(waits);
    }
    let asks: Vec<&str> = value["plan"]["asked"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| q["text"].as_str()?.lines().last().map(str::trim))
        .collect();
    if !asks.is_empty() {
        data["asks"] = json!(asks);
    }
    if let Some(took) = took {
        data["ms"] = json!(took.as_millis());
    }
    // what it waits for: an approval, a job, a look that goes on
    let waits_for = matches!(state, "waiting" | "running")
        .then(|| value["waiting"].as_str().or_else(|| value["id"].as_str()))
        .flatten();
    let _ = c.execute(
        &format!("UPDATE mcp_entries SET state = ?2, data = ?3, ref = ?4, rev = {NEXT} WHERE id = ?1"),
        params![id, state, data.to_string(), waits_for],
    );
}

/// The changes as the list draws them: the first line of each side, and the undo.
fn short(changes: &[Value]) -> Value {
    let short = changes.iter().take(40).map(|c| {
        let side = |key: &str| c[key].as_str().map(|t| cut(t.lines().next().unwrap_or_default(), 200));
        json!({ "what": c["what"], "before": side("before"), "after": side("after"), "undo": side("undo") })
    });
    json!(short.collect::<Vec<_>>())
}

fn state_of(value: &Value) -> &'static str {
    if value["waiting"].is_string() {
        return "waiting";
    }
    match value["state"].as_str() {
        // of a job or a look that goes on
        Some("waiting") => "running",
        Some("denied") => "denied",
        Some("expired") => "expired",
        Some("done") | None if value["ok"] != false => "done",
        _ => "failed",
    }
}

/// What an answer comes down to, in a line.
fn says(words: &str, value: &Value) -> String {
    let first = |text: &str| cut(text.trim().lines().find(|l| !l.trim().is_empty()).unwrap_or_default().trim(), 200);
    if let Some(answer) = value.get("answer") {
        if let Some(error) = value["error"].as_str() {
            return first(error);
        }
        let said = gist(answer);
        return if said.is_empty() { "Read.".into() } else { said };
    }
    if value["kind"] == "exec" && value["state"] == "done" {
        let output = first(value["output"].as_str().unwrap_or_default());
        return if output.is_empty() { "It printed nothing.".into() } else { output };
    }
    // the command is beside it already
    let words = words.strip_prefix("Plan of ").and_then(|w| w.split_once("`: ")).map_or(words, |(_, said)| said);
    first(words)
}

/// The gist of what a command printed: its first line, or how many of what it lists.
fn gist(answer: &Value) -> String {
    match answer {
        Value::String(text) => cut(text.trim().lines().next().unwrap_or_default(), 200),
        Value::Array(all) => count(all.len(), "entry", "entries"),
        Value::Object(map) => {
            let lists: Vec<String> = map
                .iter()
                .filter_map(|(k, v)| Some((k, v.as_array()?.len())))
                .filter(|(_, n)| *n > 0)
                .take(3)
                .map(|(k, n)| {
                    let k = k.replace('_', " ");
                    format!("{n} {}", if n == 1 { k.trim_end_matches('s') } else { &k })
                })
                .collect();
            if !lists.is_empty() {
                return lists.join(" · ");
            }
            map.iter()
                .filter(|(k, v)| *k != "ok" && (v.is_string() || v.is_number() || v.is_boolean()))
                .take(3)
                .map(|(k, v)| {
                    let v = v.as_str().map_or_else(|| v.to_string(), |t| cut(t.lines().next().unwrap_or_default(), 60));
                    format!("{} {v}", k.replace('_', " "))
                })
                .collect::<Vec<_>>()
                .join(" · ")
        }
        _ => String::new(),
    }
}

fn count(n: usize, one: &str, many: &str) -> String {
    format!("{n} {}", if n == 1 { one } else { many })
}

/// What came out, as the list opens it.
fn output(words: &str, value: &Value) -> String {
    match value.get("answer") {
        Some(Value::String(text)) if !text.trim().is_empty() => text.clone(),
        Some(answer) if !answer.is_null() && *answer != json!("") => {
            serde_json::to_string_pretty(answer).unwrap_or_default()
        }
        _ => {
            let printed = value["output"].as_str().or_else(|| value["plan"]["output"].as_str()).unwrap_or_default();
            if let Some(help) = value["help"].as_str() {
                help.to_string()
            } else if let Some(list) = value["commands"].as_array() {
                list.iter().filter_map(|c| c["command"].as_str()).collect::<Vec<_>>().join("\n")
            } else if printed.trim().is_empty() {
                words.to_string()
            } else {
                printed.to_string()
            }
        }
    }
}

fn cut(text: &str, most: usize) -> String {
    if text.chars().count() <= most {
        return text.to_string();
    }
    let kept: String = text.chars().take(most).collect();
    format!("{kept} …")
}

/// What was waited for has an answer: its entry says it. The chat's own `moi_wait` and the widget's
/// questions both end here.
pub fn settled(db: &crate::state::db::Db, grant: &str, waited: &str, words: &str, value: &Value) {
    if state_of(value) == "running" && value["state"].is_string() {
        return;
    }
    let mut statement = match db.conn().prepare("SELECT id FROM mcp_entries WHERE ref = ?1 AND grant_id = ?2") {
        Ok(s) => s,
        Err(_) => return,
    };
    let ids: Vec<i64> =
        statement.query_map([waited, grant], |r| r.get(0)).map(|rows| rows.flatten().collect()).unwrap_or_default();
    for id in ids {
        finish(db, id, words, value, None);
    }
}

/// `moi_board`: the list of this chat. The first time it begins with what came just before it; shown
/// again, it has all that the one before had, and that one stops.
pub fn open(here: &Here<'_>, grant: &Grant, session: &str, list: Option<&str>) -> (String, Value, bool) {
    let c = here.db.conn();
    let Ok(id) = store::random(here.host(), 12) else {
        return said::no(Kind::Failed, "No random bytes.");
    };
    let named = list.and_then(|id| board(&here.db, id)).filter(|b| b.grant == grant.id);
    // a chat its app does not name is called after its first list
    let chat = match (session, named) {
        ("", Some(before)) => before.chat,
        ("", None) => id.clone(),
        (session, _) => session.to_string(),
    };
    let made = c.unchecked_transaction().and_then(|t| {
        // the calls of a chat that has no list yet began before it: the last few minutes are its own
        t.execute(
            "UPDATE mcp_entries SET chat = ?2 WHERE grant_id = ?1 AND chat = '' AND at >= ?3",
            params![grant.id, chat, here.now - BEFORE],
        )?;
        let next: i64 = t.query_row("SELECT IFNULL(MAX(id), 0) + 1 FROM mcp_entries", [], |r| r.get(0))?;
        let first: i64 = t.query_row(
            "SELECT IFNULL(MIN(id), ?3) FROM mcp_entries WHERE grant_id = ?1 AND chat = ?2",
            params![grant.id, chat, next],
            |r| r.get(0),
        )?;
        let again = t.execute(
            "UPDATE mcp_boards SET stops = ?3 WHERE grant_id = ?1 AND chat = ?2 AND stops IS NULL",
            params![grant.id, chat, next],
        )?;
        t.execute(
            "INSERT INTO mcp_boards (id, grant_id, chat, at, first, shown) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
            params![id, grant.id, chat, here.now, first, next],
        )?;
        t.commit()?;
        Ok(again > 0)
    });
    match made {
        Ok(again) => (
            format!(
                "The list is in the chat{}. Its id is {id}: a call that gives it as `list` shows there by itself, with what went in and what came out.",
                if again { " again, with everything it had; the one before it stopped" } else { "" }
            ),
            json!({ "ok": true, "board": id, "again": again }),
            false,
        ),
        Err(e) => said::no(Kind::Failed, format!("The list could not be kept: {e}")),
    }
}

struct Board {
    grant: String,
    chat: String,
    first: i64,
    /// The first entry that is not its own any more; none while it is the chat's list.
    stops: Option<i64>,
}

fn board(db: &crate::state::db::Db, id: &str) -> Option<Board> {
    db.conn()
        .query_row("SELECT grant_id, chat, first, stops FROM mcp_boards WHERE id = ?1", [id], |r| {
            Ok(Board { grant: r.get(0)?, chat: r.get(1)?, first: r.get(2)?, stops: r.get(3)? })
        })
        .ok()
}

/// `moi_board_feed`: the entries of a list that changed since `after`, as soon as there are any, or
/// after `seconds` with none.
pub fn feed(here: &Here<'_>, grant: &Grant, args: &Value) -> (String, Value, bool) {
    let id = args["board"].as_str().unwrap_or_default();
    let after = args["after"].as_i64().unwrap_or(0);
    let limit = Duration::from_secs(args["seconds"].as_u64().unwrap_or(0).min(HELD));
    let Some(b) = board(&here.db, id).filter(|b| b.grant == grant.id) else {
        return said::no(Kind::Missing, "This list is not kept any more: moi keeps one for a week.");
    };
    let start = here.host().monotonic();
    loop {
        refresh(here, grant, &b);
        let (rev, entries) = changed(&here.db, &b, after);
        let over = b.stops.is_some() || board(&here.db, id).is_none_or(|now| now.stops.is_some());
        if !entries.is_empty() || over || here.host().monotonic().saturating_sub(start) >= limit {
            return (
                String::new(),
                json!({ "ok": true, "rev": rev.max(after), "entries": entries, "over": over, "now": store::now(here.host()) }),
                false,
            );
        }
        here.host().sleep(Duration::from_millis(400));
    }
}

fn changed(db: &crate::state::db::Db, b: &Board, after: i64) -> (i64, Vec<Value>) {
    let read = || -> Result<Vec<(i64, Value)>, rusqlite::Error> {
        let mut st = db.conn().prepare(
            "SELECT * FROM (SELECT id, at, rev, state, data FROM mcp_entries
              WHERE grant_id = ?1 AND chat = ?2 AND id >= ?3 AND id < ?4 AND rev > ?5 ORDER BY id DESC LIMIT ?6) ORDER BY id",
        )?;
        let rows =
            st.query_map(params![b.grant, b.chat, b.first, b.stops.unwrap_or(i64::MAX), after, ENTRIES], |r| {
                let mut data: Value = serde_json::from_str(&r.get::<_, String>(4)?).unwrap_or(json!({}));
                data["id"] = json!(r.get::<_, i64>(0)?);
                data["at"] = json!(r.get::<_, i64>(1)?);
                data["state"] = json!(r.get::<_, String>(3)?);
                Ok((r.get::<_, i64>(2)?, data))
            })?;
        rows.collect()
    };
    let found = read().unwrap_or_default();
    (found.iter().map(|(rev, _)| *rev).max().unwrap_or(0), found.into_iter().map(|(_, data)| data).collect())
}

/// Look at what the entries of a list wait for, whether or not the chat asks: the user's yes, a job's end,
/// and each change of a job as it is made.
fn refresh(here: &Here<'_>, grant: &Grant, b: &Board) {
    type Open = (i64, Option<String>, String, String);
    let open: Vec<Open> = here
        .db
        .conn()
        .prepare(
            "SELECT id, ref, state, data FROM mcp_entries WHERE grant_id = ?1 AND chat = ?2 AND id >= ?3 AND id < ?4
               AND state IN ('waiting', 'running')",
        )
        .and_then(|mut st| {
            let rows = st.query_map(params![b.grant, b.chat, b.first, b.stops.unwrap_or(i64::MAX)], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))
            })?;
            rows.collect()
        })
        .unwrap_or_default();
    for (id, waited, state, data) in open {
        let look = waited.as_deref().map(|waited| super::tools::look(here, grant, waited));
        if let Some(super::tools::Look::Ended((words, mut value, _))) = look {
            said::same(&mut value);
            finish(&here.db, id, &words, &value, None);
            continue;
        }
        let runs = state == "running" || matches!(look, Some(super::tools::Look::Runs));
        let mut data: Value = serde_json::from_str(&data).unwrap_or(json!({}));
        let made = if runs { made(here, waited.as_deref(), data["plan"].as_str()) } else { None };
        let more = made.is_some_and(|n| data["made"].as_u64().unwrap_or(0) < n);
        if let (true, Some(n)) = (more, made) {
            data["made"] = json!(n);
        }
        if more || (runs && state == "waiting") {
            let sql = format!("UPDATE mcp_entries SET state = 'running', data = ?2, rev = {NEXT} WHERE id = ?1");
            let _ = here.db.conn().execute(&sql, params![id, data.to_string()]);
        }
    }
}

/// How many changes the job of an approval, or of a plan that is applied, has made so far.
fn made(here: &Here<'_>, waited: Option<&str>, plan: Option<&str>) -> Option<u64> {
    let s = here.store();
    let approved = waited.and_then(|id| s.approval(id).ok().flatten()).map(|a| a.plan);
    let of = approved.as_deref().or(plan).and_then(|id| s.plan(id).ok().flatten());
    let job = of.and_then(|(_, p, _)| p["job"].as_str().map(str::to_string)).or_else(|| waited.map(str::to_string))?;
    s.job(&job).ok().flatten()?.changes.as_array().map(|c| c.len() as u64)
}

/// `moi_board_deny`: the user's no, said in the list. A yes needs their passkey, on moi's own page; a no
/// lets nothing through, so whoever says it can only stop what this grant itself asked for.
pub fn deny(here: &Here<'_>, grant: &Grant, args: &Value) -> (String, Value, bool) {
    let id = args["approval"].as_str().unwrap_or_default();
    let mine = here.store().approval(id).ok().flatten().is_some_and(|a| a.grant == grant.id);
    if !mine {
        return said::no(Kind::Missing, "No approval of this grant's has this id.");
    }
    let reason: String = args["reason"].as_str().unwrap_or_default().trim().chars().take(400).collect();
    match super::approvals::deny(here, id, Some(reason.as_str()).filter(|r| !r.is_empty()), "in the chat's list") {
        Ok(()) => ("Denied: nothing changes.".into(), json!({ "ok": true, "state": "denied" }), false),
        Err(why) => said::no(Kind::Failed, format!("It was not denied: {why}.")),
    }
}
