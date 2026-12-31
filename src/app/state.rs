//! How the server stands, as the pages draw it: one JSON object, put together from what the daemon's
//! jobs left in moi.db and from what is asked now.
//!
//! Spec: ARCHITECTURE.md § The app (The state). The pages say what is in here and nothing else, so
//! what is not known is left out or null. No value of a secret is ever part of it.

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use serde_json::{Value, json};

use super::api::Who;
use super::apps::{self, App, State};
use super::devices;
use crate::config::{Loaded, Pages};
use crate::context::link;
use crate::docker::Docker;
use crate::host::Host;
use crate::mcp::app::{Cx, Here};
use crate::mcp::prints::{Picture, of_moment};
use crate::state::StateDir;
use crate::state::db::Db;

/// How long after a boot nothing rings, and Home counts the apps that are back.
pub const QUIET: i64 = 10 * 60;

/// What one part is made with: the configuration and moi.db, opened for it.
struct With {
    host: Arc<dyn Host>,
    loaded: Loaded,
    state: StateDir,
    db: Db,
    now: i64,
}

fn with(cx: &Cx) -> Option<With> {
    let loaded = crate::config::load(cx.host.as_ref(), &cx.paths).ok()?;
    let state = StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
    let db = state.open_db(cx.host.as_ref()).ok()?;
    let now = crate::host::unix_seconds(cx.host.now());
    Some(With { host: Arc::clone(&cx.host), loaded, state, db, now })
}

const fn seconds(n: u64) -> Duration {
    Duration::from_secs(n)
}

/// The parts of the state, each with its pace and how it is read.
const PARTS: &[(&str, Duration, super::live::Make)] = &[
    ("apps", seconds(2), part_apps),
    ("use", seconds(15), part_use),
    ("server", seconds(3), part_server),
    ("checks", seconds(20), part_checks),
    ("backups", seconds(3), part_backups),
    ("adguard", seconds(30), part_adguard),
    ("secrets", seconds(20), part_secrets),
    ("logs", seconds(3), part_logs),
    ("devbox", seconds(4), part_devbox),
    ("links", seconds(10), part_links),
];

/// Something was done to these parts, or to all where none is named: they are read again now.
pub fn fresh(cx: &Cx, touched: &[&str]) {
    let of = PARTS.iter().filter(|(name, ..)| touched.is_empty() || touched.contains(name));
    super::live::fresh(cx, &of.map(|(name, _, make)| (*name, *make)).collect::<Vec<_>>());
}

/// The whole state for whoever looks.
pub fn whole(here: &Here<'_>, who: &Who) -> Value {
    let all = here.loaded.config.app.pages == Pages::All;
    let wanted = if all { PARTS } else { &[] };
    let parts = super::live::parts(here.cx, wanted);
    let part = |name: &str| parts.get(name).map_or(Value::Null, |v| (**v).clone());
    let mut list = part("apps");
    apps::overlay(&mut list);
    let list = if list.is_array() { list } else { json!([]) };
    let server = part("server");
    let boot = starting(here, &list);
    let mut needs = approvals(here);
    if all {
        needs.extend(wrongs(here, &list, &server, boot.is_null()));
    }
    let checks = part("checks");
    let mut out = json!({
        "pages": if all { "all" } else { "mcp" },
        "host": here.party.id,
        "test": null,
        "up_since": server["up_since"],
        "looked": server["looked"],
        "boot": boot,
        "terminal_lock": here.loaded.config.app.terminal_lock * 60,
        "needs": needs,
        "doing": here.cx.live.doing(),
        "apps": list,
        "lately": server["lately"],
        "mcp": sessions(here),
        "settings": settings(here, who, &part("links")),
    });
    if all {
        out["metrics"] = metrics(here, &part("use"), &server, &checks);
        out["backups"] = part("backups");
        for (name, monitors) in
            [("backups", &checks["backups"]), ("adguard", &checks["adguard"]), ("devbox", &checks["devbox"])]
        {
            if out[name].is_null() && !matches!(name, "backups") {
                out[name] = part(name);
            }
            if out[name].is_object() {
                out[name]["checks"] = monitors.clone();
            }
        }
        out["secrets"] = part("secrets");
        out["logs"] = undoing(part("logs"));
    }
    out
}

// ------------------------------------------------------------------------------------ the parts

/// Under which names the numbers of an app are kept, from the apps as they were read last: to look at
/// every container again is a second a graph would wait for.
///
/// # Errors
/// When there is no such app, or Docker does not answer.
pub fn under(here: &Here<'_>, id: &str) -> Result<apps::Under, String> {
    let kept = super::live::parts(here.cx, &[("apps", seconds(2), part_apps)]);
    let kept = kept.get("apps").and_then(|list| list.as_array()?.iter().find(|a| a["id"] == id));
    if let Some(app) = kept.and_then(|a| serde_json::from_value(a.clone()).ok()) {
        return Ok(app);
    }
    // one that is new since then
    let app = apps::list(&here.cx.host, &here.loaded, &here.db)?.into_iter().find(|a| a.id == id);
    app.map(|a| apps::Under { id: a.id, parts: a.parts, service: a.service, monitor_id: a.monitor_id })
        .ok_or_else(|| "no app has this name".to_string())
}

/// The apps, with what each uses now.
fn part_apps(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return json!([]) };
    let mut list = match apps::list(&w.host, &w.loaded, &w.db) {
        Ok(list) => list,
        Err(_) => return json!([]),
    };
    super::metrics::share_out(&mut list, &cx.live.used(&cx.host, MINUTE));
    for app in list.iter_mut().filter(|a| a.memory.is_none()) {
        app.no.extend(["amem", "acpu"]);
    }
    json!(list)
}

/// What uses the most, apps and containers of none: by memory, and by processor.
fn part_use(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    let Ok(mut list) = apps::list(&w.host, &w.loaded, &w.db) else { return Value::Null };
    let left = super::metrics::share_out(&mut list, &cx.live.used(&cx.host, MINUTE));
    let docker = Docker::new(Arc::clone(&w.host)).with_timeout(seconds(5));
    let containers = docker.containers(false).unwrap_or_default();
    let deployers = crate::deployers::Deployers::on(w.host.as_ref(), &containers);
    let mut all: Vec<(String, f64, Option<f64>)> =
        list.into_iter().filter_map(|a| Some((a.name, a.memory?, a.cpu))).collect();
    for (name, mem, cpu) in super::metrics::rest(&left, &deployers) {
        match all.iter_mut().find(|(n, ..)| *n == name) {
            Some(row) => {
                row.1 += mem;
                row.2 = row.2.zip(cpu).map(|(a, b)| a + b).or(row.2).or(cpu);
            }
            None => all.push((name, mem, cpu)),
        }
    }
    let most = |mut rows: Vec<(String, f64)>| {
        rows.sort_by(|a, b| b.1.total_cmp(&a.1));
        rows.truncate(5);
        rows
    };
    json!({
        "memory": most(all.iter().map(|(n, m, _)| (n.clone(), *m)).collect()),
        "cpu": most(all.iter().filter_map(|(n, _, c)| Some((n.clone(), (*c)?))).collect()),
    })
}

/// How long how busy an app is is looked at over.
const MINUTE: Duration = Duration::from_secs(60);

/// The server itself: what the daemon wrote for the screen a minute ago at most.
fn part_server(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    let facts = crate::screen::read(cx.host.as_ref());
    let up = cx.host.read_to_string(Path::new("/proc/uptime")).ok();
    let up = up.and_then(|t| t.split('.').next()?.parse::<i64>().ok());
    // the start of the boot does not move by a second from look to look
    let up_since = up.map(|up| (w.now - up) / 60 * 60);
    let facts = facts.unwrap_or_default();
    let disks: Vec<Value> = facts
        .disks
        .iter()
        .filter_map(|d| {
            let used = d.used?;
            Some(json!({ "name": disk_name(&d.mount), "used": d.bytes as f64 * used as f64 / 100.0, "size": d.bytes }))
        })
        .collect();
    let mut lately: Vec<Value> = facts.lately.iter().map(|e| event(e.at, &e.what)).collect();
    lately.sort_by_key(|e| -e["at"].as_i64().unwrap_or(0));
    lately.truncate(3);
    json!({
        "up_since": up_since,
        "looked": if facts.at > 0 { facts.at } else { w.now },
        "disks": disks,
        "problems": facts.problems,
        "lately": lately,
        "limits": facts.limits,
    })
}

/// `/` is the system's disk, `/mnt/media` is Media.
fn disk_name(mount: &str) -> String {
    match mount {
        "/" => "System".into(),
        _ => crate::monitors::capital_case(mount.rsplit('/').find(|p| !p.is_empty()).unwrap_or(mount)),
    }
}

/// Something that happened, with the picture of what it was about.
fn event(at: i64, what: &str) -> Value {
    let picture = if what.contains("healed") || what.contains("restarted") || what.contains("repaired") {
        Picture::Plug
    } else if what.contains('→') || what.contains("updated") {
        Picture::Ticket
    } else {
        Picture::of_change(what)
    };
    json!({ "icon": picture.name(), "inks": of_moment(picture, at), "what": capital(what), "at": at })
}

fn capital(text: &str) -> String {
    let mut letters = text.chars();
    letters.next().map(|c| c.to_uppercase().chain(letters).collect()).unwrap_or_default()
}

/// Which monitors stand on which page, with what each watches.
const CHECKS: &[(&str, &str, &str, &str)] = &[
    ("check:resources", "metrics", "Resources", "memory, processor, heat"),
    ("check:storage", "metrics", "Storage", "every disk, its room and its health"),
    ("check:services", "metrics", "Services", "every container that should run"),
    ("check:tunnel", "metrics", "Tunnel", "your public names come in through it"),
    ("check:backup", "backups", "Backup", "made every night"),
    ("backup:drill", "backups", "Restore test", "a part is brought back, every week"),
    (crate::update::MONITOR, "metrics", "Moi Updates", "looked for every night"),
    (crate::monitors::ADGUARD, "adguard", "AdGuard DNS", "asked every minute"),
    ("devbox", "devbox", "Devbox", "answers when it is asked"),
    (crate::monitors::DEVBOX_UPDATES, "devbox", "Devbox Updates", "looked for every day"),
];

/// The checks of the server and of moi's own, as Uptime Kuma has them; where there is no Uptime Kuma, as
/// moi's own last runs have them.
fn part_checks(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    let docker = Docker::new(Arc::clone(&w.host)).with_timeout(seconds(5));
    let kuma = w.loaded.config.monitors.kuma.enabled;
    let kuma =
        kuma.then(|| crate::monitors::local_inventory(w.host.as_ref(), &w.loaded.config, &docker).ok()).flatten();
    let zone = crate::daemon::zone::load(w.host.as_ref());
    let mut out = json!({ "metrics": [], "backups": [], "adguard": [], "devbox": [] });
    for (owner, page, name, says) in CHECKS {
        let monitor =
            kuma.as_ref().and_then(|k| k.monitors.iter().find(|m| m.owner_key() == Some(owner)).map(|m| (k, m)));
        let row = match monitor {
            Some((k, m)) => {
                let share = w
                    .host
                    .real_path(Path::new(&k.db))
                    .ok()
                    .and_then(|p| crate::monitors::inventory::share_up(&p, m.id, w.now - 86_400));
                let down = m.last_status.as_deref() == Some("down");
                json!({ "name": name, "says": says, "state": if !m.active { "off" } else if down { "down" } else { "up" }, "up": share, "why": said(&w.db, owner) })
            }
            None => {
                let Some(check) = owner.strip_prefix("check:") else { continue };
                let runs = runs(&w.db, check, w.now - 86_400);
                let Some((last, why)) = runs.last() else { continue };
                let up = runs.iter().filter(|(up, _)| *up).count() as f64 / runs.len() as f64;
                json!({ "name": name, "says": says, "state": if *last { "up" } else { "down" }, "up": up, "why": short(why) })
            }
        };
        let mut row = row;
        if let Some((job, schedule)) = occasional(&w.loaded.config, owner) {
            // what happens once a night has no share of the day: it was well or not, and when
            let ran = job.and_then(|job| {
                let one = "SELECT last_run FROM schedule_runs WHERE job = ?1";
                w.db.conn().query_row(one, [job], |r| r.get::<_, i64>(0)).ok()
            });
            let last = ran.or_else(|| monitor.filter(|_| job.is_none()).and_then(|(_, m)| m.last_beat));
            row["last"] = json!(last);
            row["next"] = json!(
                schedule
                    .and_then(|s| crate::daemon::calendar::Calendar::parse(&s))
                    .and_then(|c| c.next_after(w.now, &zone))
            );
            row["seldom"] = json!(true);
        }
        if let Some(rows) = out[*page].as_array_mut() {
            rows.push(row);
        }
    }
    out
}

/// The job behind a monitor that hears of it once a night or a week, and its times.
fn occasional(config: &crate::config::Config, owner: &str) -> Option<(Option<&'static str>, Option<String>)> {
    let b = &config.backup;
    match owner {
        "check:backup" => Some((Some("backup"), b.enabled.then(|| b.schedule.clone()))),
        "backup:drill" => Some((Some("drill"), b.drill.clone().filter(|_| b.enabled))),
        crate::update::MONITOR | crate::monitors::DEVBOX_UPDATES => Some((None, None)),
        _ => None,
    }
}

fn runs(db: &Db, check: &str, from: i64) -> Vec<(bool, String)> {
    db.conn()
        .prepare("SELECT status = 'up', message FROM check_results WHERE check_name = ?1 AND at > ?2 ORDER BY at, id")
        .and_then(|mut s| {
            s.query_map((check, from), |r| Ok((r.get(0)?, r.get(1)?))).map(|rows| rows.flatten().collect())
        })
        .unwrap_or_default()
}

/// What a check that fails says is wrong.
fn said(db: &Db, owner: &str) -> Option<String> {
    let check = owner.strip_prefix("check:")?;
    runs(db, check, 0).last().filter(|(up, _)| !up).map(|(_, why)| short(why))
}

fn short(why: &str) -> String {
    let line = why.lines().next().unwrap_or_default();
    if line.chars().count() > 120 { line.chars().take(118).chain(['…']).collect() } else { line.to_string() }
}

/// The backups: the last ones, what they hold, when the next is made, and the one that runs now.
fn part_backups(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    let b = &w.loaded.config.backup;
    if !b.enabled {
        return Value::Null;
    }
    let all: Vec<(i64, bool, i64, i64)> =
        w.db.conn()
            .prepare("SELECT at, status = 'ok', bytes, IFNULL(duration_s, 0) FROM backup_runs ORDER BY id DESC LIMIT 5")
            .and_then(|mut s| {
                s.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map(|r| r.flatten().collect())
            })
            .unwrap_or_default();
    let progress = crate::backup::progress::read(w.host.as_ref(), &w.db);
    let good = all.iter().find(|r| r.1);
    let runs: Vec<Value> = all
        .iter()
        .take(4)
        .map(|(at, ok, bytes, took)| json!({ "at": at - took, "ok": ok, "size": if *bytes > 0 { Some(bytes) } else { None }, "took": took }))
        .collect();
    let away = b.offsite.enabled;
    let day = 86_400;
    let kept = if away {
        let r = &b.offsite.keep;
        [(r.daily, "day", "days"), (r.weekly, "week", "weeks"), (r.monthly, "month", "months")]
            .iter()
            .filter(|(n, ..)| *n > 0)
            .map(|(n, one, many)| if *n == 1 { format!("1 {one}") } else { format!("{n} {many}") })
            .collect::<Vec<_>>()
            .join(", ")
    } else {
        let days = b.keep_local.as_secs() / day;
        if days == 1 { "1 day".into() } else { format!("{days} days") }
    };
    let failed = match (&progress, all.first()) {
        (_, Some((_, false, ..))) => {
            let last = crate::backup::progress::failed(&w.db);
            Some(last.unwrap_or_else(|| json!({ "title": "The last backup failed", "says": "The one before it is still there.", "steps": [], "done": 0 })))
        }
        _ => None,
    };
    let zone = crate::daemon::zone::load(w.host.as_ref());
    json!({
        "last": good.map(|r| r.0 - r.3),
        "size": good.map(|r| r.2),
        "databases": crate::backup::progress::databases(&w.db),
        "away": away,
        "kept": kept,
        "next": crate::daemon::calendar::Calendar::parse(&b.schedule).and_then(|c| c.next_after(w.now, &zone)),
        "running": progress,
        "failed": failed,
        "runs": runs,
    })
}

/// AdGuard's day: what the house asked, and what was not answered.
fn part_adguard(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    if crate::house::login(w.host.as_ref(), &w.loaded).is_none() {
        return Value::Null;
    }
    let docker = Docker::new(Arc::clone(&w.host)).with_timeout(seconds(10));
    let rcx = crate::routes::Cx { host: &w.host, loaded: &w.loaded, state: &w.state, db: &w.db };
    let wrong = |title: &str, note: &str| json!({ "state": "wrong", "wrong": { "says": "It can't say how it is.", "title": title, "note": short(note), "command": "moi init adguard" } });
    let (_, client) = match crate::house::session(&rcx, &docker) {
        Ok(session) => session,
        Err(why) => return wrong("moi can't ask it", &why),
    };
    let Ok(s) = client.stats() else { return wrong("moi can't ask it", "it answered nothing") };
    json!({
        "state": "works",
        "blocked_share": if s.questions > 0 { s.blocked as f64 / s.questions as f64 } else { 0.0 },
        "blocked": s.blocked,
        "questions": s.questions,
        "answers": s.answers_ms,
        "devices": s.devices,
        "most": s.most,
        "hours": s.hours,
    })
}

/// The share AdGuard blocked in each of the last hours, the latest last.
pub fn adguard_hours(host: &Arc<dyn Host>, loaded: &Loaded, db: &Db) -> Vec<f64> {
    let state = StateDir::new(std::path::PathBuf::from(&loaded.config.state.dir));
    let docker = Docker::new(Arc::clone(host)).with_timeout(seconds(10));
    let rcx = crate::routes::Cx { host, loaded, state: &state, db };
    crate::house::session(&rcx, &docker).ok().and_then(|(_, c)| c.stats().ok()).map(|s| s.hours).unwrap_or_default()
}

/// Every secret by its name, with who uses it and whether it is refused. Never a value.
fn part_secrets(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    let entries = crate::secret::list(w.host.as_ref(), &w.loaded.paths).unwrap_or_default();
    let refused = refused(&w);
    let mut list: Vec<Value> = entries
        .iter()
        // the keys to the backups are on the recovery card, never here
        .filter(|e| !e.used_by.iter().any(|k| k.starts_with("backup.offsite.") || k.starts_with("bundle.")))
        .filter(|e| !e.used_by.is_empty())
        .map(|e| {
            let (name, kind) = words_of(&e.name, &e.used_by);
            let bad = refused.iter().find(|(key, _)| e.used_by.iter().any(|k| k.starts_with(key)));
            let state = match (&e.state, bad) {
                (_, Some(_)) => "refused",
                (crate::secret::State::Missing, _) => "refused",
                _ => "works",
            };
            json!({
                "id": e.name,
                "name": name,
                "used_by": used_words(&e.used_by),
                "state": state,
                "since": bad.map(|(_, at)| *at),
                "never": e.state == crate::secret::State::Missing,
                "replace": {
                    "title": format!("A new {kind}"),
                    "why": format!("Used for {}.", used_words(&e.used_by)),
                    "label": capital(&kind),
                    "permissions": e.used_by.iter().find_map(|k| crate::secret::howto(k)).map(|t| t.replace('`', "")).unwrap_or_default(),
                    "link": link_for(&e.used_by),
                }
            })
        })
        .collect();
    // two of one service are told apart by what they are
    let names: Vec<Value> = list.iter().map(|s| s["name"].clone()).collect();
    for s in &mut list {
        if names.iter().filter(|n| **n == s["name"]).count() > 1 {
            s["name"] = s["replace"]["label"].clone();
        }
    }
    list.sort_by_key(|s| s["state"] != "refused");
    json!({ "list": list })
}

/// Which services refused moi's login at the last look, and since when.
fn refused(w: &With) -> Vec<(&'static str, i64)> {
    let mut out = Vec::new();
    if let Some(s) = crate::cloudflare::standing(&w.db)
        && s.problems.iter().any(|p| {
            p.contains("token")
                && (p.contains("refuse") || p.contains("no longer") || p.contains("not valid") || p.contains("may not"))
        })
    {
        out.push(("cloudflare.", s.since.unwrap_or(s.at)));
    }
    if let Some(s) = crate::beszel::standing(&w.db)
        && s.waiting.iter().any(|(what, _)| what.contains("does not take moi's login"))
    {
        out.push(("beszel.", s.at));
    }
    out
}

/// What a secret is called for people, and what kind of thing it is.
fn words_of(name: &str, used: &[String]) -> (String, String) {
    let key = used.first().map(String::as_str).unwrap_or_default();
    let of = |name: &str, kind: &str| (name.to_string(), format!("{name} {kind}"));
    match key {
        "cloudflare.api_token" => of("Cloudflare", "token"),
        "beszel.password" => of("Beszel", "password"),
        k if k.starts_with("monitors.kuma.") => {
            of("Uptime Kuma", if k.ends_with("username") { "user" } else { "password" })
        }
        k if k.starts_with("adguard.") => of("AdGuard", "password"),
        k if k.starts_with("routes.npm") => of("Nginx Proxy Manager", "password"),
        k if k.starts_with("monitors.healthchecks") => of("Healthchecks.io", "ping address"),
        k if k.starts_with("context.share") => of(
            "Context links",
            if k.ends_with("endpoint") {
                "address"
            } else if k.ends_with("_id") {
                "key ID"
            } else {
                "secret key"
            },
        ),
        _ => {
            let kinds = [
                ("_api_key", "key"),
                ("_key", "key"),
                ("_token", "token"),
                ("_password", "password"),
                ("_secret", "secret"),
            ];
            let (bare, kind) =
                kinds.iter().find_map(|(end, k)| Some((name.strip_suffix(end)?, *k))).unwrap_or((name, "secret"));
            of(&crate::monitors::capital_case(bare), kind)
        }
    }
}

fn used_words(keys: &[String]) -> String {
    let mut out: Vec<&str> = Vec::new();
    for k in keys {
        let words = match k.as_str() {
            "cloudflare.api_token" => "names, tunnel, backups",
            "beszel.password" => "metrics",
            k if k.starts_with("monitors.kuma.") => "monitors",
            k if k.starts_with("monitors.healthchecks") => "the watchdog",
            k if k.starts_with("adguard.") => "names at home",
            k if k.starts_with("routes.npm") => "names",
            k if k.starts_with("context.share") => "context links",
            k if k.starts_with("checks.") => "a check",
            k => k.split('.').next().unwrap_or(k),
        };
        if !out.contains(&words) {
            out.push(words);
        }
    }
    out.join(", ")
}

/// The vendor's page that makes one, with what it must be allowed to do filled in.
fn link_for(keys: &[String]) -> Option<String> {
    keys.iter().any(|k| k == "cloudflare.api_token").then(crate::cloudflare::token::template_link)
}

/// A job in the words of the page: `check:tunnel` is "Tunnel check".
fn job_name(job: &str) -> String {
    let word = |w: &str| match w {
        "dns" | "mcp" => w.to_uppercase(),
        w => w.to_string(),
    };
    let words: Vec<String> = match job.split_once(':') {
        Some(("check", of)) => of.split(['-', '_']).map(word).chain(["check".into()]).collect(),
        _ => job.split(['-', '_', ':']).map(word).collect(),
    };
    capital(&words.join(" "))
}

/// Who did something, in the words of the page: the name of a session, `you, iPhone`, or moi itself.
#[must_use]
pub fn who(by: &str) -> String {
    let by = by.trim();
    // as the app and the sessions write it: `you, iPhone: moi apps restart`, `Claude, laptop (Claude): …`
    if let Some((name, command)) = by.split_once(": moi") {
        let _ = command;
        return name.split(" (").next().unwrap_or(name).to_string();
    }
    if by.starts_with("moi ") {
        return "you, at the terminal".into();
    }
    let job = by.trim_start_matches("the job ").trim_start_matches("the daemon's ").trim_matches('`');
    match job {
        // which job it was says nothing to anybody: why it did it stands beside it
        "" => "moi".into(),
        j if j.starts_with("job ") => "moi, by itself".into(),
        j => format!("moi, {j}"),
    }
}

/// What changed, newest first, and the jobs moi ran by itself.
fn part_logs(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    let more = cx.live.earlier();
    let zone = crate::daemon::zone::load(w.host.as_ref());
    let kept = crate::talk::stored(&w.db, None, more + 1).unwrap_or_default();
    let undos = crate::undo::list(&w.db, 2000);
    let today = zone.stamp(w.now)[..10].to_string();
    let when = |k: &crate::talk::Kept| crate::host::parse_rfc3339(&k.time).map_or(0, crate::host::unix_seconds);
    let changes: Vec<Value> = kept
        .iter()
        .take(more)
        .enumerate()
        .map(|(i, k)| {
            let (c, at) = (&k.change, when(k));
            let picture = Picture::of_change(&c.what);
            let code = c.undo.as_deref().and_then(crate::mcp::words::undo_code);
            let undone = code.as_ref().and_then(|code| undos.iter().find(|u| u.code == *code)).and_then(|u| u.done);
            json!({
                "id": code.clone().unwrap_or_else(|| format!("{at}-{i}")),
                "icon": picture.name(),
                "inks": of_moment(picture, at),
                "what": what_changed(c),
                "why": told(&c.why),
                "before": c.before.as_deref().map(told),
                "after": c.after.as_deref().map(told),
                "at": at,
                "who": who(&c.by),
                "undo": code,
                "undone": undone,
            })
        })
        .collect();
    let jobs: Vec<Value> = w
        .db
        .conn()
        .prepare("SELECT job, last_run, last_status, last_message, last_duration_ms FROM schedule_runs ORDER BY last_run DESC")
        .and_then(|mut s| {
            s.query_map([], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, Option<String>>(2)?, r.get::<_, Option<String>>(3)?, r.get::<_, Option<i64>>(4)?))
            })
            .map(|rows| rows.flatten().collect::<Vec<_>>())
        })
        .unwrap_or_default()
        .into_iter()
        .map(|(job, at, status, message, ms)| {
            let ok = !matches!(status.as_deref(), Some("failed" | "down"));
            let said = message.filter(|m| !m.is_empty()).map(|m| short(&m));
            let took = ms.map(|ms| crate::ui::duration(Duration::from_millis(u64::try_from(ms).unwrap_or(0))));
            json!({ "name": job_name(&job), "at": at, "note": said.or(took).unwrap_or_default(), "ok": ok })
        })
        .collect();
    // what ran as root in a session's window is part of the log too
    let mut changes = changes;
    for j in crate::mcp::store::Store::new(&w.db).commands(more).unwrap_or_default() {
        let who = crate::mcp::store::Store::new(&w.db)
            .grant(&j.grant)
            .ok()
            .flatten()
            .map_or_else(|| "a session".into(), |g| g.name);
        let line = j.words.lines().next().unwrap_or_default().to_string();
        changes.push(json!({ "id": j.id, "icon": "match", "inks": "g", "what": line, "why": "", "before": null, "after": null, "at": j.started, "who": format!("{who}, as root"), "undo": null, "undone": null }));
    }
    changes.sort_by_key(|c| -c["at"].as_i64().unwrap_or(0));
    changes.truncate(more);
    let count = kept.iter().filter(|k| zone.stamp(when(k)).starts_with(&today)).count();
    json!({ "today": count, "more": kept.len() > more, "changes": changes, "jobs": jobs })
}

/// The numbers of a version in what something was or is: "acme/web:latest, v1.2.3 (c72706ef0535)" has 1.2.3.
fn version(text: &str) -> Option<&str> {
    text.split([' ', ',', '(', ')', ':', '@']).map(|w| w.trim_start_matches('v')).find(|w| {
        w.starts_with(|c: char| c.is_ascii_digit())
            && w.contains('.')
            && !w.contains('/')
            && w.parse::<std::net::IpAddr>().is_err()
    })
}

/// The start of what something is now, where that says it in a few words: "paused: the hub does not ask it" says
/// "paused".
fn in_short(text: &str) -> Option<&str> {
    let end = [": ", "; ", ", ", " of ", " ("].iter().filter_map(|at| text.find(at)).min().unwrap_or(text.len());
    let short = text[..end].trim();
    (!short.is_empty() && short.chars().count() <= 32).then_some(short)
}

/// A change on one line: the thing, and what became of it.
#[must_use]
pub fn what_changed(c: &crate::talk::Change) -> String {
    let first = |t: &str| t.lines().next().unwrap_or_default().trim().to_string();
    let named = first(&c.what);
    let what = match (c.place, named.strip_prefix("system ")) {
        (crate::talk::Place::Beszel, Some(system)) => format!("{} in Beszel", capital(system)),
        _ => capital(&named),
    };
    let nothing = |t: &String| t == "-" || t == "none" || t.starts_with("none:") || t.starts_with("no ");
    let (before, after) = (c.before.as_deref().map(first), c.after.as_deref().map(first));
    match (before.filter(|b| !nothing(b)), after) {
        (None, Some(_)) => format!("{what} added"),
        (_, None) => format!("{what} removed"),
        (Some(a), Some(b)) => match (version(&a), version(&b)) {
            (Some(old), Some(new)) if old != new => format!("{what}: {old} → {new}"),
            _ if b == "shown on this device" => format!("{what} shown"),
            _ if a.chars().count() + b.chars().count() < 40 => format!("{what}: {a} → {b}"),
            _ => in_short(&b).map_or_else(|| format!("{what} changed"), |now| format!("{what}: {now}")),
        },
    }
}

/// What was and is, and why, for whoever opens a change: a few lines of each.
fn told(text: &str) -> String {
    let mut said: String = text.trim().chars().take(400).collect();
    if said.len() < text.trim().len() {
        said.push('…');
    }
    capital(&said)
}

/// The devbox, from its gateway; it is never woken for this.
fn part_devbox(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return Value::Null };
    let (host, config) = (&w.host, &w.loaded.config);
    if !crate::devbox::enabled(host.as_ref(), config) {
        return Value::Null;
    }
    crate::devbox::for_app(host, config, &w.db)
}

/// The context link of the app, and every link that is open.
fn part_links(cx: &Cx) -> Value {
    let Some(w) = with(cx) else { return json!({}) };
    let at = |t: &str| crate::host::parse_rfc3339(t).map(crate::host::unix_seconds);
    let named = |key: &str| crate::mcp::store::hash(key)[..12].to_string();
    let open: Vec<Value> = link::all_open(&w.db, w.now)
        .iter()
        .map(|a| json!({ "id": named(&a.key), "made": at(&a.created), "until": at(&a.expires) }))
        .collect();
    let ours = link::now(&w.db).zip(link::place(&w.loaded.config)).map(|(l, place)| {
        json!({
            "id": named(&l.id()),
            "address": l.address(&place),
            "open": l.open(w.now),
            // a new address was never open
            "made": (l.made > 0).then_some(l.made),
            "until": (l.until > 0).then_some(l.until),
            "read": link::read(&w.db),
        })
    });
    json!({ "open": open, "link": ours })
}

// ------------------------------------------------------------------------- what is put together

fn metrics(here: &Here<'_>, uses: &Value, server: &Value, checks: &Value) -> Value {
    let beszel = here.loaded.config.beszel.enabled;
    json!({
        "source": if beszel { "beszel" } else { "moi" },
        "warm": server["limits"]["heat"].as_u64().or(server["limits"]["temperature"].as_u64()).unwrap_or(75),
        "disks": server["disks"],
        "by_memory": uses["memory"],
        "by_cpu": uses["cpu"],
        "checks": checks["metrics"],
    })
}

/// How long the machine runs, in seconds.
pub(super) fn up_for(host: &dyn crate::host::Host) -> Option<i64> {
    host.read_to_string(Path::new("/proc/uptime")).ok()?.split('.').next()?.parse().ok()
}

/// After a boot, until every app answers and for a moment after: who is back is counted on Home.
fn starting(here: &Here<'_>, list: &Value) -> Value {
    let Some(up) = up_for(here.host()) else { return Value::Null };
    if up >= QUIET {
        here.cx.live.booted(None);
        return Value::Null;
    }
    let at = here.now - up;
    let back = list
        .as_array()
        .into_iter()
        .flatten()
        .all(|a| matches!(a["state"].as_str(), Some("up" | "stopped" | "unwatched")));
    let done = here.cx.live.booted(back.then_some(here.now));
    if done.is_some_and(|d| here.now - d > 60) {
        return Value::Null;
    }
    json!({ "at": at, "quiet_until": at + QUIET, "done": done })
}

/// The approvals that wait.
fn approvals(here: &Here<'_>) -> Vec<Value> {
    let s = here.store();
    s.waiting(here.now)
        .unwrap_or_default()
        .iter()
        .map(|a| {
            let plan = s.plan(&a.plan).ok().flatten().map_or(Value::Null, |(_, p, _)| p);
            let who = s.grant(&a.grant).ok().flatten().map_or_else(|| "A session".into(), |g| g.name);
            json!({ "id": a.id, "kind": "approval", "title": crate::mcp::words::asks(&plan), "who": who, "until": a.until })
        })
        .collect()
}

/// What is down, what is wrong, and what moi asks.
fn wrongs(here: &Here<'_>, list: &Value, server: &Value, settled: bool) -> Vec<Value> {
    let mut out = Vec::new();
    let down: Vec<&Value> = list.as_array().into_iter().flatten().filter(|a| a["state"] == "down").collect();
    if settled {
        for a in &down {
            let why = a["why"].as_str().unwrap_or("It does not answer.");
            out.push(json!({ "id": format!("down-{}", a["id"].as_str().unwrap_or_default()), "kind": "down", "app": a["id"], "title": a["name"], "since": a["since"], "why": why }));
        }
        for p in server["problems"].as_array().into_iter().flatten() {
            let what = p["what"].as_str().unwrap_or_default();
            let command = p["command"].as_str().unwrap_or_default();
            // an app that is down has its own line: a check that fails only for it says nothing more
            let same = |a: &&Value| {
                a["address"].as_str().is_some_and(|n| what.contains(n))
                    || (what.starts_with("services")
                        && down.len() == 1
                        && a["id"].as_str().is_some_and(|id| what.contains(id)))
            };
            if down.iter().any(same) {
                continue;
            }
            out.push(problem(what, command));
        }
    }
    for q in crate::clean::standing(&here.db).map(|s| s.questions).unwrap_or_default() {
        out.push(json!({ "id": q.id, "kind": "asks", "icon": "scissors", "title": q.what, "note": q.note, "yes": "Remove it", "no": "Keep it", "asks": "Remove what is left over" }));
    }
    out
}

/// A problem of the server as a row: which page tells more of it, or the command that helps.
fn problem(what: &str, command: &str) -> Value {
    let (head, note) = what.split_once(": ").unwrap_or((what, ""));
    let (title, go, icon) = match head {
        "backup" => ("The backup failed", Some("/server/backups"), Picture::Safe),
        "a backup that does not end" => ("The backup doesn't end", Some("/server/backups"), Picture::Safe),
        "resources" => ("The server is short of something", Some("/server/metrics"), Picture::Computer),
        "storage" => ("A disk needs a look", Some("/server/metrics"), Picture::Computer),
        "services" => ("Something does not run", None, Picture::Box),
        "tunnel" => ("The tunnel needs a look", None, Picture::Tunnel),
        "Cloudflare" => ("Cloudflare needs a look", None, Picture::Tunnel),
        _ => (head, None, Picture::of_change(head)),
    };
    let id = &crate::mcp::store::hash(what)[..12];
    let note = if note.is_empty() { format!("moi can say more: {command}") } else { short(note) };
    let mut out = json!({ "id": format!("wrong-{id}"), "kind": "wrong", "icon": picture_name(icon), "title": capital(title), "note": note });
    match go {
        Some(go) => out["go"] = json!(go),
        None => out["command"] = json!(command),
    }
    out
}

fn picture_name(p: Picture) -> &'static str {
    p.name()
}

/// The sessions, their windows and what they did.
fn sessions(here: &Here<'_>) -> Value {
    if !here.loaded.config.mcp.enabled {
        return json!({ "address": Value::Null, "grants": [], "windows": [], "calls": [] });
    }
    let s = here.store();
    let grants = s.grants(here.now).unwrap_or_default();
    let name = |id: &str| s.grant(id).ok().flatten().map_or_else(|| "A session".to_string(), |g| g.name);
    let windows: Vec<Value> = s
        .windows(here.now)
        .unwrap_or_default()
        .iter()
        .map(|w| {
            json!({
                "id": w.id, "grant": w.grant, "kind": if w.kind == "root" { "root" } else { "write" }, "name": name(&w.grant),
                "from": w.opened, "until": w.until, "changes": s.jobs_of_window(&w.id).map_or(0, |j| j.len()),
            })
        })
        .collect();
    let calls: Vec<Value> = s
        .calls(200)
        .unwrap_or_default()
        .iter()
        .filter(|c| !matches!(c.tool.as_str(), "moi_wait" | "moi_commands"))
        .take(60)
        .map(call)
        .collect();
    json!({
        "address": format!("{}/mcp", here.party.origin),
        "grants": grants.iter().map(|g| json!({ "id": g.id, "name": g.name, "level": g.level.name(), "until": g.until })).collect::<Vec<_>>(),
        "windows": windows,
        "calls": calls,
    })
}

/// A call of a session, or what the user did about one.
pub(super) fn call(c: &crate::mcp::store::Call) -> Value {
    let words = c.words.as_deref().unwrap_or_default();
    let picture = match c.tool.as_str() {
        "moi_read" => Picture::Loupe,
        "moi_plan" => Picture::Bulb,
        "moi_exec" => Picture::Match,
        "passkey" => Picture::Key,
        "grant" => Picture::Ticket,
        "window" if c.outcome.contains("root") => Picture::Match,
        "window" => Picture::Pencil,
        _ if words.is_empty() => Picture::Phone,
        _ => Picture::of_command(words),
    };
    let nothing = c.outcome.starts_with("refused") || c.outcome.contains("denied") || c.outcome.starts_with("ran out");
    // what the user did is said as they did it; a call of a session by its command
    let users = matches!(c.tool.as_str(), "passkey" | "grant" | "window") || words.is_empty();
    let line = words.lines().next().unwrap_or_default().to_string();
    let (said, note) = if users { (capital(&c.outcome), line) } else { (line, c.outcome.clone()) };
    json!({
        "id": format!("{}-{}", c.at, &crate::mcp::store::hash(&format!("{}{}{}", c.tool, words, c.outcome))[..6]),
        "icon": picture.name(),
        "inks": if nothing { "ghost" } else { of_moment(picture, c.at) },
        "command": said,
        "at": c.at,
        "who": if c.grant.is_empty() { "you".to_string() } else { c.who.clone() },
        "note": note,
    })
}

/// Settings, as this device sees them.
fn settings(here: &Here<'_>, who: &Who, links: &Value) -> Value {
    let s = here.store();
    let session = who.session();
    let ring = devices::all(&here.db);
    let mine = ring.iter().find(|d| Some(d.session.as_str()) == session);
    let ringing: Vec<Value> = ring
        .iter()
        .map(|d| json!({ "id": d.id, "name": d.name, "here": Some(d.session.as_str()) == session, "last": d.pushed, "rings": d.failed.is_none() }))
        .collect();
    let signed_in: Vec<Value> = devices::sessions(&here.db)
        .iter()
        .map(|d| json!({ "id": d.id(), "name": d.name(), "here": Some(d.hash.as_str()) == session, "last": d.used }))
        .collect();
    let tokens: Vec<Value> = devices::tokens(&here.db)
        .iter()
        .map(|t| json!({ "id": t.id, "name": t.name, "starts": t.starts, "last": t.used, "this": matches!(who, Who::Token { id, .. } if *id == t.id) }))
        .collect();
    let keys = s.passkeys().unwrap_or_default();
    json!({
        "version": env!("CARGO_PKG_VERSION"),
        "rings_down": mine.is_none_or(|d| d.down),
        "here_rings": mine.is_some_and(|d| d.failed.is_none()),
        "passcode": super::passcode::shape(&here.db, here.now).map(|p| json!({ "digits": p.digits, "mark": super::passcode::mark(&here.db) })),
        // told only where a device rang once and none does now: before the first, Settings offers it
        "none_rings": !ring.is_empty() && ring.iter().all(|d| d.failed.is_some()),
        "demo": here.loaded.config.app.demo,
        "ringing": ringing,
        "devices": signed_in,
        "tokens": tokens,
        "links": if links["open"].is_array() { links["open"].clone() } else { json!([]) },
        "link": links["link"],
        "passkeys": keys.iter().map(|k| json!({ "id": k.credential.id, "name": k.name, "made": k.made, "used": k.used })).collect::<Vec<_>>(),
    })
}

/// The changes that are being undone now are marked so.
fn undoing(mut logs: Value) -> Value {
    let now = super::acts::undoing();
    for c in logs["changes"].as_array_mut().into_iter().flatten() {
        if c["undo"].as_str().is_some_and(|code| now.iter().any(|n| n == code)) {
            c["undoing"] = json!(true);
        }
    }
    logs
}

/// Whether an app is down, for whoever pushes it.
#[must_use]
pub fn is_down(app: &App) -> bool {
    app.state == State::Down
}
