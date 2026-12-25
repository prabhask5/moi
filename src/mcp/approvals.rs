//! Approvals, grants and windows: what waits for the user, how it is answered, what it lets through.
//!
//! Spec: ARCHITECTURE.md § The connector (Approvals). An approval is
//! answered once, with a passkey or the PIN, on moi's own page; approving applies the exact plan it
//! showed, made again first. A write window lets a grant's writes through for up to 12 hours, but
//! never root, secrets or data gone for good; a root window lets a grant's exec commands on the
//! real server run without asking. Only the user opens either, on moi's page.

use std::collections::BTreeMap;

use serde_json::{Value, json};

use super::app::{Here, refuse};
use super::http::Response;
use super::pages::{self, Standing};
use super::plan::Plan;
use super::store::{self, Approval, Grant, Level};

/// The approvals that ran out are marked so, windows past their time closed (with their push), and
/// the push before a window ends sent: on every request, and every 30 seconds in the daemon.
pub fn tidy(here: &Here<'_>) {
    let s = here.store();
    for id in s.expire(here.now).unwrap_or_default() {
        if let Ok(Some(a)) = s.approval(&id) {
            let _ = s.call(here.now, &a.grant, "approval", None, "ran out unanswered", None);
        }
    }
    super::push::windows(here);
    for w in s.windows(i64::MIN).unwrap_or_default() {
        if w.until <= here.now && s.close_window(&w.id, "its time ended", w.until).unwrap_or(false) {
            super::push::ended(here, &w);
        }
    }
}

/// What Needs you shows.
pub fn home(here: &Here<'_>) -> pages::Home {
    let s = here.store();
    let mut home = pages::Home { grants: s.grants(here.now).map_or(0, |g| g.len()), ..pages::Home::default() };
    for a in s.waiting(here.now).unwrap_or_default() {
        let plan = s.plan(&a.plan).ok().flatten().map(|(_, p, _)| p).unwrap_or(Value::Null);
        let grant = s.grant(&a.grant).ok().flatten();
        home.waiting.push((a, plan, grant));
    }
    for w in s.windows(here.now).unwrap_or_default() {
        let grant = s.grant(&w.grant).ok().flatten();
        let count = s.jobs_of_window(&w.id).map_or(0, |j| j.len());
        home.windows.push((w, grant, count));
    }
    for j in s.running().unwrap_or_default() {
        let grant = s.grant(&j.grant).ok().flatten();
        home.running.push((j, grant));
    }
    home.lately = s
        .calls(40)
        .unwrap_or_default()
        .into_iter()
        .filter(|c| {
            !matches!(c.tool.as_str(), "moi_wait" | "moi_plan" | "moi_commands") && !c.outcome.starts_with("refused")
        })
        .take(8)
        .collect();
    home
}

/// Where an approval stands now.
pub fn standing(here: &Here<'_>, a: &Approval) -> (Standing, Value) {
    let s = here.store();
    let plan = s.plan(&a.plan).ok().flatten().map(|(_, p, _)| p).unwrap_or(Value::Null);
    let job = plan["job"].as_str().and_then(|j| s.job(j).ok().flatten());
    let standing = match (a.answer.as_deref(), job) {
        (None, _) if plan["remade"] == true => Standing::Changed,
        (None, _) => Standing::Waiting,
        (Some("denied"), _) => Standing::Denied { at: a.answered.unwrap_or(a.made), reason: a.reason.clone() },
        (Some("expired"), _) => Standing::Expired { at: a.until },
        (Some(_), Some(job)) if job.state == "running" => {
            Standing::Applying(job.changes.as_array().map_or(0, Vec::len))
        }
        (Some(_), Some(job)) if job.state == "done" => Standing::Done {
            at: job.ended.unwrap_or(job.started),
            seconds: (job.ended.unwrap_or(job.started) - job.started) as f64,
        },
        (Some(_), Some(job)) if job.state == "changed" => Standing::Changed,
        (Some(_), Some(job)) => Standing::Failed(job.output.lines().last().unwrap_or("it stopped").to_string()),
        (Some(_), None) => Standing::Applying(0),
    };
    let mut plan = plan;
    if let Some(job) = plan["job"].as_str().and_then(|j| s.job(j).ok().flatten()) {
        // the changes made, with their undo codes, as moi log has them
        if job.state != "running" && job.changes.as_array().is_some_and(|c| !c.is_empty()) {
            plan["changes"] = job.changes.clone();
        }
    }
    (standing, plan)
}

/// The approval page.
pub fn page(here: &Here<'_>, id: &str) -> Response {
    let s = here.store();
    let Ok(Some(a)) = s.approval(id) else {
        return Response::with(
            404,
            "text/html; charset=utf-8",
            pages::trouble(&here.look(), "Not here", "No approval has this address: it may be one of another server."),
        );
    };
    let (standing, plan) = standing(here, &a);
    let grant = s.grant(&a.grant).ok().flatten();
    let windows = if plan["window_lets_through"] == true
        && grant.as_ref().is_some_and(|g| g.level >= Level::Write)
        && plan["tier"] != "exec"
    {
        here.loaded.config.mcp.hours()
    } else {
        Vec::new()
    };
    let pin = s.secret("pin").ok().flatten().is_some();
    let view = pages::Approve { approval: &a, plan: &plan, grant: grant.as_ref(), standing, windows: &windows, pin };
    Response::html(pages::approve(&here.look(), &view))
}

/// The approval's state for its page's script: where it stands, how many changes are done.
pub fn state(here: &Here<'_>, id: &str) -> Response {
    let s = here.store();
    let Ok(Some(a)) = s.approval(id) else { return refuse(404, "no approval has this id") };
    let (standing, plan) = standing(here, &a);
    let (word, done) = match standing {
        Standing::Waiting => ("waiting", 0),
        Standing::Changed => ("changed", 0),
        Standing::Applying(n) => ("applying", n),
        Standing::Done { .. } => ("done", plan["changes"].as_array().map_or(0, Vec::len)),
        Standing::Failed(_) => ("failed", 0),
        Standing::Denied { .. } => ("denied", 0),
        Standing::Expired { .. } => ("expired", 0),
    };
    Response::json(
        200,
        &json!({ "ok": true, "state": word, "done": done, "total": plan["changes"].as_array().map_or(0, Vec::len) }),
    )
}

/// Deny, from a signed-in page: nothing changes, and the session gets the reason.
pub fn deny_form(here: &Here<'_>, id: &str) -> Response {
    if !here.signed_in() {
        return refuse(401, "sign in first: denying is yours to do");
    }
    let reason = super::app::fields(here.req)
        .get("reason")
        .map(|r| r.trim().chars().take(500).collect::<String>())
        .filter(|r| !r.is_empty());
    match deny(here, id, reason.as_deref()) {
        Ok(()) => Response::redirect(&format!("/approve/{id}")),
        Err(e) => refuse(409, &e),
    }
}

/// Deny an approval.
///
/// # Errors
/// When it was answered already, or ran out.
pub fn deny(here: &Here<'_>, id: &str, reason: Option<&str>) -> Result<(), String> {
    let s = here.store();
    let a = s.approval(id).ok().flatten().ok_or("no approval has this id")?;
    if !s.answer(id, "denied", reason, None, here.now).unwrap_or(false) {
        return Err("it was answered already, or ran out".into());
    }
    let _ = s.call(
        here.now,
        &a.grant,
        "approval",
        None,
        &format!("denied by you{}", reason.map_or(String::new(), |r| format!(": {r}"))),
        None,
    );
    Ok(())
}

/// Approve an approval with what was typed on its page: the secrets it asks for, and a write
/// window to open with it. Starts the apply; the job's id.
///
/// # Errors
/// When it was answered already, ran out, or its plan is gone.
pub fn approve(here: &Here<'_>, id: &str, form: &BTreeMap<String, String>) -> Result<String, String> {
    let s = here.store();
    let a = s.approval(id).ok().flatten().ok_or("no approval has this id")?;
    let (grant_id, mut plan_json, _) = s.plan(&a.plan).ok().flatten().ok_or("its plan is gone")?;
    let grant = s.grant(&grant_id).ok().flatten().filter(|g| g.live(here.now)).ok_or("its grant ended")?;
    let hours = form.get("window").and_then(|w| w.parse::<u64>().ok()).filter(|h| *h > 0);
    let window_secs = match hours {
        Some(h)
            if here.loaded.config.mcp.hours().contains(&h)
                && plan_json["window_lets_through"] == true
                && grant.level >= Level::Write =>
        {
            Some(i64::try_from(h * 3600).unwrap_or(3600))
        }
        Some(_) => return Err("that write window is not one moi opens for this".into()),
        None => None,
    };
    if !s.answer(id, "approved", None, window_secs, here.now).unwrap_or(false) {
        return Err("it was answered already, or ran out".into());
    }
    let secrets: BTreeMap<String, String> =
        form.iter().filter_map(|(k, v)| k.strip_prefix("secret:").map(|id| (id.to_string(), v.clone()))).collect();
    let mut window = None;
    if let Some(secs) = window_secs {
        let wid = store::random(here.host(), 9).map_err(|e| e.to_string())?;
        s.open_window(&wid, &grant.id, "writes", here.now, here.now + secs).map_err(|e| e.to_string())?;
        let _ = s.call(
            here.now,
            &grant.id,
            "window",
            None,
            &format!("you opened a write window for {} h", secs / 3600),
            None,
        );
        window = Some(wid);
    }
    let job = if plan_json["tier"] == "exec" {
        let command = plan_json["command"].as_str().unwrap_or_default().to_string();
        let place = plan_json["where"].as_str().unwrap_or("real").to_string();
        let limit = std::time::Duration::from_secs(plan_json["limit_seconds"].as_u64().unwrap_or(600));
        here.cx.jobs.exec(&grant.id, &command, &place, limit, None)
    } else {
        let plan: Plan =
            serde_json::from_value(plan_json.clone()).map_err(|e| format!("its plan does not read: {e}"))?;
        let (host, db, plan_id, approval_id, window_id) = (
            std::sync::Arc::clone(&here.cx.host),
            crate::state::StateDir::new(std::path::PathBuf::from(&here.loaded.config.state.dir)).db(),
            a.plan.clone(),
            id.to_string(),
            window.clone(),
        );
        // the server changed: the plan as it is now waits for the user, in place of the old one
        let changed: super::jobs::Ended = Box::new(move |job| {
            if job.state != "changed" {
                return;
            }
            let Ok(db) = crate::state::db::Db::open(host.as_ref(), &db) else { return };
            let s = store::Store::new(&db);
            let Ok(mut now) = serde_json::from_str::<Value>(&job.output) else { return };
            if let Ok(Some((_, old, _))) = s.plan(&plan_id) {
                for kept in ["id", "until", "secrets_asked"] {
                    now[kept] = old[kept].clone();
                }
            }
            now["remade"] = json!(true);
            let _ = s.replace_plan(&plan_id, &now);
            let _ = s.reopen(&approval_id);
            if let Some(w) = window_id {
                let _ = s.close_window(&w, "the plan it came with changed", store::now(host.as_ref()));
            }
        });
        here.cx.jobs.apply(&grant.id, plan, secrets, format!("{} ({})", grant.name, grant.app), window, Some(changed))
    };
    plan_json["job"] = json!(job);
    let _ = s.replace_plan(&a.plan, &plan_json);
    let _ = s.call(here.now, &grant.id, "approval", Some(&pages::command(&plan_json)), "approved by you", Some(&job));
    Ok(job)
}

/// Grants.
pub fn grants_page(here: &Here<'_>) -> Response {
    let s = here.store();
    let grants = s.grants(here.now).unwrap_or_default();
    let windows = s
        .windows(here.now)
        .unwrap_or_default()
        .into_iter()
        .map(|w| {
            let g = s.grant(&w.grant).ok().flatten();
            let n = s.jobs_of_window(&w.id).map_or(0, |j| j.len());
            (w, g, n)
        })
        .collect::<Vec<_>>();
    Response::html(pages::grants(&here.look(), &grants, &windows, &here.loaded.config.mcp.hours()))
}

/// End a grant: its next call is refused, a running exec is stopped.
pub fn end_grant(here: &Here<'_>, id: &str) -> Response {
    let s = here.store();
    let running: Vec<String> = s
        .running()
        .unwrap_or_default()
        .into_iter()
        .filter(|j| j.grant == id && j.kind == "exec")
        .map(|j| j.id)
        .collect();
    if s.end_grant(id, here.now).unwrap_or(false) {
        here.cx.jobs.stop(&running);
        let _ = s.call(here.now, id, "grant", None, "ended by you", None);
    }
    back(here, "/grants")
}

/// A root or write window, live.
pub fn window_page(here: &Here<'_>, grant: &str, kind: &str) -> Response {
    let s = here.store();
    let kind = if kind == "root" { "root" } else { "writes" };
    let g = s.grant(grant).ok().flatten();
    let w = s.window(grant, kind, here.now).ok().flatten().or_else(|| {
        // the latest one, ended
        s.windows(i64::MIN).ok().and_then(|all| all.into_iter().rev().find(|w| w.grant == grant && w.kind == kind))
    });
    let Some(w) = w else {
        return Response::html(pages::trouble(&here.look(), "No window", "This grant has no window open."));
    };
    let jobs = s.jobs_of_window(&w.id).unwrap_or_default();
    let more = kind == "writes" && w.until - w.opened < 12 * 3600;
    Response::html(pages::window(&here.look(), &w, g.as_ref(), &jobs, more))
}

/// A window's state for its page's script.
pub fn window_state(here: &Here<'_>, id: &str) -> Response {
    let s = here.store();
    let Ok(Some(w)) = s.window_by_id(id) else { return refuse(404, "no window has this id") };
    let jobs = s.jobs_of_window(&w.id).unwrap_or_default();
    Response::json(
        200,
        &json!({ "ok": true, "open": w.closed.is_none() && w.until > here.now, "until": w.until, "jobs": jobs }),
    )
}

/// End a window now: a change already running finishes; a root command running is stopped.
pub fn end_window(here: &Here<'_>, id: &str) -> Response {
    let s = here.store();
    if let Ok(Some(w)) = s.window_by_id(id)
        && s.close_window(id, "ended by you", here.now).unwrap_or(false)
    {
        if w.kind == "root" {
            let running: Vec<String> = s
                .jobs_of_window(id)
                .unwrap_or_default()
                .into_iter()
                .filter(|j| j.state == "running")
                .map(|j| j.id)
                .collect();
            here.cx.jobs.stop(&running);
        }
        let _ = s.call(here.now, &w.grant, "window", None, &format!("you ended the {} window", w.kind), None);
    }
    back(here, "/")
}

/// Open a root window for an exec grant on the real server, for `hours`.
///
/// # Errors
/// When the grant is not one root may be opened for, or the length is not one moi opens.
pub fn open_root(here: &Here<'_>, grant: &str, hours: u64) -> Result<String, String> {
    let s = here.store();
    let g: Grant = s.grant(grant).ok().flatten().filter(|g| g.live(here.now)).ok_or("that grant ended")?;
    if g.level != Level::Exec || g.server != "real" {
        return Err("root opens only for an exec grant on the real server".into());
    }
    if !here.loaded.config.mcp.hours().contains(&hours) {
        return Err("that length is not one moi opens".into());
    }
    if let Ok(Some(open)) = s.window(grant, "root", here.now) {
        return Ok(open.id);
    }
    let id = store::random(here.host(), 9).map_err(|e| e.to_string())?;
    let until = here.now + i64::try_from(hours * 3600).unwrap_or(3600);
    s.open_window(&id, grant, "root", here.now, until.min(g.until)).map_err(|e| e.to_string())?;
    let _ = s.call(here.now, grant, "window", None, &format!("you opened root for {hours} h"), None);
    Ok(id)
}

/// One hour more for a write window, up to 12 hours in all.
///
/// # Errors
/// When the window is closed or would be longer than 12 hours.
pub fn more(here: &Here<'_>, id: &str) -> Result<(), String> {
    let s = here.store();
    let w = s
        .window_by_id(id)
        .ok()
        .flatten()
        .filter(|w| w.closed.is_none() && w.until > here.now)
        .ok_or("that window is closed")?;
    let until = w.until + 3600;
    if until - w.opened > 12 * 3600 {
        return Err("a window is 12 hours at most".into());
    }
    s.extend_window(id, until).map_err(|e| e.to_string())?;
    let _ = s.call(here.now, &w.grant, "window", None, "you gave the write window 1 hour more", None);
    Ok(())
}

/// Back to the page the form was on, or `fallback`.
fn back(here: &Here<'_>, fallback: &str) -> Response {
    let to = here
        .req
        .header("referer")
        .and_then(|r| r.strip_prefix(&here.party.origin))
        .filter(|p| p.starts_with('/'))
        .unwrap_or(fallback)
        .to_string();
    Response::redirect(&to)
}
